//! The write operations against the fake API server.

#[path = "support/fake_apiserver.rs"]
mod fake_apiserver;

use fake_apiserver::{Behaviour, CONTEXT, FakeApiServer};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, ObjKey, Operation, ResourceKind, SessionError};
use serde_json::json;

async fn connect(server: &FakeApiServer) -> ClusterSession {
    let catalog = Catalog::from_paths(&[server.kubeconfig()]);
    ClusterSession::connect(&catalog, CONTEXT, ConnectOptions::default()).await.unwrap()
}

fn cluster() -> Behaviour {
    Behaviour::with_namespaces(&[("shop", "Active")])
        .writable()
        .with_object(
            "deployments",
            json!({"metadata": {"name": "web", "namespace": "shop"}, "spec": {"replicas": 2,
                "template": {"metadata": {"labels": {"app": "web"}}}}}),
        )
        .with_object(
            "cronjobs",
            json!({"metadata": {"name": "backup", "namespace": "shop", "uid": "cj"}, "spec": {"schedule": "0 3 * * *",
                "jobTemplate": {"spec": {"template": {"spec": {"containers": [{"name": "run"}]}}}}}}),
        )
        .with_object("nodes", json!({"metadata": {"name": "node-00"}, "spec": {}}))
        .with_object(
            "pods",
            json!({"metadata": {"name": "web-a", "namespace": "shop"}, "spec": {"nodeName": "node-00"},
                "status": {"phase": "Running"}}),
        )
        .with_object(
            "pods",
            json!({"metadata": {"name": "agent", "namespace": "shop", "ownerReferences": [
                {"apiVersion": "apps/v1", "kind": "DaemonSet", "name": "agent", "uid": "ds"}]},
                "spec": {"nodeName": "node-00"}, "status": {"phase": "Running"}}),
        )
        .with_object(
            "configmaps",
            json!({"metadata": {"name": "settings", "namespace": "shop"}, "data": {"mode": "slow"}}),
        )
}

fn kind(group: &str, kind: &str, plural: &str, namespaced: bool) -> ResourceKind {
    ResourceKind::new(group, "v1", kind, plural, namespaced)
}

#[tokio::test]
async fn workloads_are_scaled_restarted_paused_and_deleted() {
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let deployments = kind("apps", "Deployment", "deployments", true);
    let web = ObjKey::new(Some("shop"), "web");
    let held = || server.object("deployments", Some("shop"), "web").unwrap();

    assert_eq!(session.operate(&Operation::Scale(5), &deployments, &web).await.unwrap(), "Scaled to 5");
    assert_eq!(held()["spec"]["replicas"], 5);
    session.operate(&Operation::Restart, &deployments, &web).await.unwrap();
    let template = &held()["spec"]["template"]["metadata"];
    assert!(template["annotations"]["kubectl.kubernetes.io/restartedAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(template["labels"]["app"], "web", "a merge patch leaves the rest alone");
    session.operate(&Operation::Pause(true), &deployments, &web).await.unwrap();
    assert_eq!(held()["spec"]["paused"], true);
    session.operate(&Operation::Pause(false), &deployments, &web).await.unwrap();
    assert_eq!(held()["spec"]["paused"], false);

    session.operate(&Operation::Delete, &deployments, &web).await.unwrap();
    assert!(server.object("deployments", Some("shop"), "web").is_none());
    // What is gone says so, in words.
    let again = session.operate(&Operation::Delete, &deployments, &web).await.unwrap_err();
    assert!(matches!(&again, SessionError::Api { code: 404, .. }), "{again:?}");
    assert!(again.to_string().contains("delete Deployment shop/web"), "{again}");
}

#[tokio::test]
async fn a_cron_job_is_triggered_and_a_node_cordoned_and_drained() {
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let cron = kind("batch", "CronJob", "cronjobs", true);
    let backup = ObjKey::new(Some("shop"), "backup");
    let said = session.operate(&Operation::Trigger, &cron, &backup).await.unwrap();
    let name = said.strip_prefix("Started job ").expect("the name of the job");
    let job = server.object("jobs", Some("shop"), name).expect("the job exists");
    assert_eq!(job["metadata"]["ownerReferences"][0]["uid"], "cj");
    assert_eq!(job["spec"]["template"]["spec"]["containers"][0]["name"], "run");
    session.operate(&Operation::Suspend(true), &cron, &backup).await.unwrap();
    assert_eq!(server.object("cronjobs", Some("shop"), "backup").unwrap()["spec"]["suspend"], true);

    let nodes = kind("", "Node", "nodes", false);
    let node = ObjKey::new(None, "node-00");
    session.operate(&Operation::Cordon(true), &nodes, &node).await.unwrap();
    assert_eq!(server.object("nodes", None, "node-00").unwrap()["spec"]["unschedulable"], true);
    session.operate(&Operation::Cordon(false), &nodes, &node).await.unwrap();
    // A drain cordons, evicts the pods, and leaves those of a DaemonSet.
    let said = session.operate(&Operation::Drain, &nodes, &node).await.unwrap();
    assert_eq!(said, "Drained: 1 pods evicted");
    assert_eq!(server.object("nodes", None, "node-00").unwrap()["spec"]["unschedulable"], true);
    assert!(server.object("pods", Some("shop"), "web-a").is_none());
    assert!(server.object("pods", Some("shop"), "agent").is_some());
}

#[tokio::test]
async fn edited_yaml_is_checked_by_the_server_then_applied() {
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let maps = kind("", "ConfigMap", "configmaps", true);
    let key = ObjKey::new(Some("shop"), "settings");
    let read = session.fetch(&maps, &key).await.unwrap();
    let yaml = plancia_core::yaml::to_yaml(&read).replace("mode: slow", "mode: fast");

    // A dry run answers as if applied and stores nothing.
    let checked = session.apply_yaml(&maps, &key, &yaml, true).await.unwrap();
    assert_eq!(checked.data["data"]["mode"], "fast");
    assert_eq!(server.object("configmaps", Some("shop"), "settings").unwrap()["data"]["mode"], "slow");
    let applied = session.apply_yaml(&maps, &key, &yaml, false).await.unwrap();
    assert_eq!(applied.data["data"]["mode"], "fast");
    assert_eq!(server.object("configmaps", Some("shop"), "settings").unwrap()["data"]["mode"], "fast");

    // The text was read from a version that is no longer the latest: the
    // server refuses it rather than overwrite what changed meanwhile.
    let stale = session.apply_yaml(&maps, &key, &yaml, false).await.unwrap_err();
    assert!(matches!(&stale, SessionError::Api { code: 409, .. }), "{stale:?}");
    // Mistakes in the text are caught before anything is sent.
    let broken = session.apply_yaml(&maps, &key, "data: [unclosed", false).await.unwrap_err();
    assert!(broken.to_string().contains("the YAML is not valid"), "{broken}");
    let renamed = yaml.replace("name: settings", "name: other");
    let refused = session.apply_yaml(&maps, &key, &renamed, false).await.unwrap_err();
    assert!(refused.to_string().contains("cannot be changed"), "{refused}");

    // A server that only reads answers a write with an error, in words.
    let reader = FakeApiServer::start(Behaviour { writable: false, ..cluster() }).await;
    let refused = connect(&reader).await.operate(&Operation::Delete, &maps, &key).await.unwrap_err();
    assert!(matches!(refused, SessionError::Api { code: 405, .. }), "{refused:?}");
}

#[tokio::test]
async fn a_log_is_read_from_its_tail_and_followed() {
    use futures::StreamExt;
    use plancia_core::{LogOptions, LogRange};
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let pod = ObjKey::new(Some("shop"), "web-a");
    for line in ["one", "two", "three"] {
        server.log("web-a/main", line);
    }
    server.log("web-a/main/previous", "died here");

    // Without following, the last lines and the end.
    let options = LogOptions { follow: false, previous: false, range: LogRange::Tail(2) };
    let lines: Vec<String> = session.logs(&pod, "main", &options).map(|line| line.unwrap().text).collect().await;
    assert_eq!(lines, ["two", "three"]);
    // The previous run has its own log.
    let options = LogOptions { follow: false, previous: true, range: LogRange::default() };
    let lines: Vec<_> = session.logs(&pod, "main", &options).map(|line| line.unwrap()).collect().await;
    assert_eq!((lines[0].text.as_str(), lines[0].clock()), ("died here", "10:00:00"));

    // Following: what is there, then every line as it is written.
    let mut stream = session.logs(&pod, "main", &LogOptions::default());
    for expected in ["one", "two", "three"] {
        assert_eq!(stream.next().await.unwrap().unwrap().text, expected);
    }
    server.log("web-a/main", "four");
    let next = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next()).await.unwrap();
    assert_eq!(next.unwrap().unwrap().text, "four");
}

#[tokio::test]
async fn a_log_is_read_for_a_range_of_time() {
    use futures::StreamExt;
    use plancia_core::{LogOptions, LogRange};
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let pod = ObjKey::new(Some("shop"), "web-a");
    for (time, line) in [
        ("2026-12-01T09:59:59.900000000Z", "early"),
        ("2026-12-01T10:00:00.000000000Z", "start"),
        ("2026-12-01T10:02:30.500000000Z", "middle"),
        ("2026-12-01T10:05:00.999999999Z", "end"),
        ("2026-12-01T10:05:01.000000000Z", "late"),
        ("2026-12-01T10:05:02.000000000Z", "later"),
    ] {
        server.log_at("web-a/main", time, line);
    }
    let read = async |range: LogRange| -> Vec<String> {
        let options = LogOptions { follow: true, previous: false, range };
        let lines = session.logs(&pod, "main", &options).map(|line| line.unwrap().text);
        tokio::time::timeout(std::time::Duration::from_secs(5), lines.collect()).await.expect("the log ends")
    };
    let at = |time: &str| Some(time.to_string());

    // Between two moments: from the first on, up to the last second of
    // the second, and the stream ends there though it was to follow.
    let between = LogRange::Between { from: at("2026-12-01T10:00:00Z"), to: at("2026-12-01T10:05:00Z") };
    assert_eq!(read(between).await, ["start", "middle", "end"]);
    let query = server.log_queries().pop().unwrap();
    assert!(query.contains("sinceTime=2026-12-01T10%3A00%3A00Z"), "{query}");
    assert!(!query.contains("follow") && !query.contains("tailLines"), "{query}");
    // Only an end: from the start of the container.
    assert_eq!(read(LogRange::Between { from: None, to: at("2026-12-01T10:00:00Z") }).await, ["early", "start"]);

    // The last minutes and everything are asked of the server as such.
    let ask = |range: LogRange| {
        let options = LogOptions { follow: false, previous: false, range };
        let stream = session.logs(&pod, "main", &options);
        async move {
            let lines: Vec<_> = stream.collect().await;
            lines.len()
        }
    };
    assert_eq!(ask(LogRange::Last(900)).await, 6);
    let query = server.log_queries().pop().unwrap();
    assert!(query.contains("sinceSeconds=900") && !query.contains("tailLines"), "{query}");
    assert_eq!(ask(LogRange::Everything).await, 6);
    let query = server.log_queries().pop().unwrap();
    assert!(!query.contains("since") && !query.contains("tailLines"), "{query}");
    assert_eq!(ask(LogRange::Tail(2)).await, 2);
    assert!(server.log_queries().pop().unwrap().contains("tailLines=2"));

    // Only a start: followed, like any log.
    let options =
        LogOptions { range: LogRange::Between { from: at("2026-12-01T10:05:01Z"), to: None }, ..LogOptions::default() };
    let mut stream = session.logs(&pod, "main", &options);
    for expected in ["late", "later"] {
        assert_eq!(stream.next().await.unwrap().unwrap().text, expected);
    }
    assert!(server.log_queries().pop().unwrap().contains("follow=true"));
    server.log_at("web-a/main", "2026-12-01T10:06:00.000000000Z", "new");
    let next = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next()).await.unwrap();
    assert_eq!(next.unwrap().unwrap().text, "new");
}
