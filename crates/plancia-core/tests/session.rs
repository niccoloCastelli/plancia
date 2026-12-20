//! Sessions without a cluster: the failures a user meets before any server
//! answers, and the happy path against a fake API server.

#[path = "support/fake_apiserver.rs"]
mod fake_apiserver;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fake_apiserver::{Behaviour, FakeApiServer};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, NamespaceInfo, NamespacePhase, SessionError};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn quick() -> ConnectOptions {
    ConnectOptions { connect_timeout: Duration::from_secs(2), request_timeout: Duration::from_secs(4) }
}

#[tokio::test]
async fn unknown_context_is_reported_by_name() {
    let catalog = Catalog::from_paths(&[fixture("first.yaml")]);
    let err = ClusterSession::connect(&catalog, "nope", quick()).await.unwrap_err();
    assert_eq!(err, SessionError::UnknownContext("nope".into()));
    assert_eq!(err.to_string(), "context \"nope\" is not in the kubeconfig");
}

#[tokio::test]
async fn context_without_its_cluster_is_a_config_error() {
    let catalog = Catalog::from_paths(&[fixture("second.yaml")]);
    let err = ClusterSession::connect(&catalog, "orphan", quick()).await.unwrap_err();
    let SessionError::Config { context, message } = &err else { panic!("{err:?}") };
    assert_eq!(context, "orphan");
    assert!(message.contains("does-not-exist"), "{message}");
}

#[tokio::test]
async fn closed_port_fails_fast_with_a_clear_message() {
    let catalog = Catalog::from_paths(&[fixture("closed-port.yaml")]);
    let started = Instant::now();
    let err = ClusterSession::connect(&catalog, "closed", quick()).await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(4), "took {:?}", started.elapsed());
    let SessionError::Unreachable { server, message } = &err else { panic!("{err:?}") };
    assert_eq!(server, "https://127.0.0.1:1");
    assert!(message.to_lowercase().contains("refused"), "{message}");
    let text = err.to_string();
    assert!(text.starts_with("cannot reach https://127.0.0.1:1: "), "{text}");
    assert!(!text.contains("placeholder-token"), "{text}");
}

#[tokio::test]
async fn silent_server_hits_the_request_timeout() {
    // A listener that accepts and then says nothing: the TCP connection
    // opens, the TLS handshake never completes.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    let text = std::fs::read_to_string(fixture("closed-port.yaml"))
        .unwrap()
        .replace("127.0.0.1:1", &format!("127.0.0.1:{port}"));
    std::fs::write(&path, text).unwrap();
    let catalog = Catalog::from_paths(&[path]);

    let options = ConnectOptions { connect_timeout: Duration::from_secs(1), request_timeout: Duration::from_secs(1) };
    let started = Instant::now();
    let err = ClusterSession::connect(&catalog, "closed", options).await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(3), "took {:?}", started.elapsed());
    assert!(matches!(err, SessionError::Timeout { .. } | SessionError::Unreachable { .. }), "{err:?}");
    server.abort();
}

#[tokio::test]
async fn connects_and_lists_namespaces_sorted() {
    let server = FakeApiServer::start(Behaviour::with_namespaces(&[
        ("kube-system", "Active"),
        ("default", "Active"),
        ("old-project", "Terminating"),
        ("odd", "SomethingNew"),
    ]))
    .await;
    let catalog = Catalog::from_paths(&[server.kubeconfig()]);
    let session = ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, quick()).await.unwrap();
    assert_eq!(session.context(), "fake");
    assert_eq!(session.server(), server.url);
    assert_eq!(session.version().git_version, fake_apiserver::VERSION);
    assert_eq!(session.version().platform, "linux/amd64");
    assert_eq!(session.version().to_string(), fake_apiserver::VERSION);
    assert!(!format!("{session:?}").contains("placeholder-token"));

    let ns = |name: &str, phase| NamespaceInfo { name: name.to_string(), phase };
    assert_eq!(
        session.namespaces().await.unwrap(),
        [
            ns("default", NamespacePhase::Active),
            ns("kube-system", NamespacePhase::Active),
            ns("odd", NamespacePhase::Unknown),
            ns("old-project", NamespacePhase::Terminating),
        ]
    );
}

#[tokio::test]
async fn rejected_credentials_are_named_as_such() {
    let server = FakeApiServer::start(Behaviour { reject_credentials: true, ..Behaviour::default() }).await;
    let catalog = Catalog::from_paths(&[server.kubeconfig()]);
    let err = ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, quick()).await.unwrap_err();
    assert!(matches!(err, SessionError::Unauthorized { .. }), "{err:?}");
    assert!(err.to_string().starts_with("the server rejected the credentials"), "{err}");
}

#[tokio::test]
async fn forbidden_namespace_list_keeps_the_session() {
    let server = FakeApiServer::start(Behaviour { forbid_namespaces: true, ..Behaviour::default() }).await;
    let catalog = Catalog::from_paths(&[server.kubeconfig()]);
    let session = ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, quick()).await.unwrap();
    let err = session.namespaces().await.unwrap_err();
    let SessionError::Forbidden { action, .. } = &err else { panic!("{err:?}") };
    assert_eq!(action, "list namespaces");
    assert!(err.to_string().starts_with("not allowed to list namespaces (403 Forbidden): "), "{err}");
}

/// The fields of a kind come from the OpenAPI document of its group and
/// version; a server that has none says so without an error.
#[tokio::test]
async fn the_fields_of_a_kind_are_read_from_the_cluster() {
    use plancia_core::ResourceKind;
    use plancia_core::schema::Step;
    let document = serde_json::json!({"components": {"schemas": {"io.k8s.api.apps.v1.Deployment": {
        "type": "object",
        "properties": {
            "metadata": {"type": "object"},
            "spec": {"type": "object", "properties": {"replicas": {"type": "integer"}}},
        },
        "x-kubernetes-group-version-kind": [{"group": "apps", "kind": "Deployment", "version": "v1"}],
    }}}});
    let server = FakeApiServer::start(Behaviour::default().with_openapi("apis/apps/v1", document)).await;
    let catalog = Catalog::from_paths(&[server.kubeconfig()]);
    let session = ClusterSession::connect(&catalog, "fake", quick()).await.expect("connect");
    let deployment = ResourceKind::new("apps", "v1", "Deployment", "deployments", true);
    let schema = session.schema(&deployment).await.expect("an answer").expect("a schema");
    assert_eq!(schema.title, "Deployment, apps/v1");
    assert!(schema.at(&[Step::Key("spec".into()), Step::Key("replicas".into())]).is_some());
    assert!(server.requests().iter().any(|request| request.contains("/openapi/v3/apis/apps/v1")));
    // A kind the document does not hold, and a group without a document.
    let stateful = ResourceKind::new("apps", "v1", "StatefulSet", "statefulsets", true);
    assert_eq!(session.schema(&stateful).await.expect("an answer"), None);
    let pod = ResourceKind::new("", "v1", "Pod", "pods", true);
    assert_eq!(session.schema(&pod).await.expect("an answer"), None);
}
