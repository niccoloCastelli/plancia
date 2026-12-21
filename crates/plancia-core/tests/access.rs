//! Access checks against the fake API server: reading the RBAC objects,
//! and the reviews, which a read-only cluster still answers.

#[path = "support/fake_apiserver.rs"]
mod fake_apiserver;

use fake_apiserver::{Behaviour, CONTEXT, FakeApiServer};
use plancia_core::access::{self, Part, Query, Scope, Subject, Why};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, Gate, SessionError};
use serde_json::json;

async fn connect(server: &FakeApiServer) -> ClusterSession {
    let catalog = Catalog::from_paths(&[server.kubeconfig()]);
    ClusterSession::connect(&catalog, CONTEXT, ConnectOptions::default()).await.unwrap()
}

const WEB: &str = "system:serviceaccount:shop:web";

fn cluster() -> Behaviour {
    let account = |namespace: &str, name: &str| json!({"metadata": {"name": name, "namespace": namespace}});
    Behaviour::with_namespaces(&[("shop", "Active"), ("other", "Active")])
        .with_rbac()
        .with_object("serviceaccounts", account("shop", "web"))
        .with_object("serviceaccounts", account("shop", "default"))
        .with_object("serviceaccounts", account("other", "default"))
        .with_object(
            "clusterroles",
            json!({"metadata": {"name": "view"}, "rules": [
                {"apiGroups": [""], "resources": ["pods", "services"], "verbs": ["get", "list", "watch"]}]}),
        )
        .with_object(
            "roles",
            json!({"metadata": {"name": "secret-reader", "namespace": "shop"}, "rules": [
                {"apiGroups": [""], "resources": ["secrets"], "verbs": ["get"]}]}),
        )
        .with_object(
            "rolebindings",
            json!({"metadata": {"name": "web-view", "namespace": "shop"},
                "roleRef": {"apiGroup": access::RBAC, "kind": "ClusterRole", "name": "view"},
                "subjects": [{"kind": "ServiceAccount", "name": "web", "namespace": "shop"}]}),
        )
        .with_object(
            "rolebindings",
            json!({"metadata": {"name": "web-secrets", "namespace": "shop"},
                "roleRef": {"apiGroup": access::RBAC, "kind": "Role", "name": "secret-reader"},
                "subjects": [{"kind": "ServiceAccount", "name": "web"}]}),
        )
        .with_object(
            "clusterrolebindings",
            json!({"metadata": {"name": "ghost"},
                "roleRef": {"apiGroup": access::RBAC, "kind": "ClusterRole", "name": "gone"},
                "subjects": [{"kind": "Group", "name": "system:serviceaccounts"}]}),
        )
        .permit(WEB, "get", "pods", "shop")
        .permit("system:serviceaccounts:shop", "create", "pods/exec", "shop")
        .permit("tester", "list", "deployments.apps", "")
        .permit("system:masters", "get", "/healthz", "")
        .with_identity("tester", &["system:masters", "system:authenticated"])
}

fn web() -> Subject {
    Subject::ServiceAccount { namespace: "shop".into(), name: "web".into() }
}

fn get_pods(namespace: &str) -> Query {
    Query { verb: "get".into(), resource: "pods".into(), namespace: namespace.into(), ..Query::default() }
}

#[tokio::test]
async fn the_rbac_of_a_cluster_is_read_and_resolved_for_a_service_account() {
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let rbac = session.rbac().await;
    assert!(rbac.unread.is_empty(), "{:?}", rbac.unread);
    assert_eq!((rbac.roles.len(), rbac.bindings.len()), (2, 3));
    let accounts = session.service_accounts().await.unwrap();
    let pair = |namespace: &str, name: &str| (namespace.to_string(), name.to_string());
    assert_eq!(accounts, [pair("other", "default"), pair("shop", "default"), pair("shop", "web")]);

    let resolved = access::resolve(&rbac, &web().who());
    assert_eq!(resolved.grants.len(), 2);
    assert_eq!(resolved.missing.len(), 1);
    assert_eq!(resolved.missing[0].why, Why::Dangling);
    let groups = access::outline(&resolved);
    assert_eq!(groups[0].scope, Scope::Cluster);
    let shop: Vec<String> = groups[1].entries.iter().map(|entry| entry.what.label()).collect();
    assert_eq!(shop, ["pods", "secrets", "services"]);
    assert_eq!(groups[1].entries[1].risk.map(|risk| risk.word), Some("Reads secrets"));
    assert_eq!(resolved.allowing(&get_pods("shop")).len(), 1);
}

#[tokio::test]
async fn a_list_that_may_not_be_read_is_named_and_the_rest_still_comes() {
    let mut behaviour = cluster();
    behaviour.forbid = vec!["clusterroles".into(), "rolebindings".into(), "serviceaccounts".into()];
    let server = FakeApiServer::start(behaviour).await;
    let session = connect(&server).await;
    let rbac = session.rbac().await;
    let parts: Vec<Part> = rbac.unread.iter().map(|(part, _)| *part).collect();
    assert_eq!(parts, [Part::ClusterRoles, Part::RoleBindings]);
    assert!(rbac.unread[0].1.starts_with("not allowed to list cluster roles (403 Forbidden)"), "{}", rbac.unread[0].1);
    assert!(!rbac.is_blind());
    // What could be read is there: the Role and the ClusterRoleBinding.
    assert_eq!((rbac.roles.len(), rbac.bindings.len()), (1, 1));
    // Its role may exist: the list it is in was not read.
    let resolved = access::resolve(&rbac, &web().who());
    assert_eq!(resolved.missing[0].why, Why::Unread);
    assert!(matches!(session.service_accounts().await, Err(SessionError::Forbidden { .. })));
    // The question to the server needs none of that.
    assert!(session.can(Some(&web().who()), &get_pods("shop")).await.unwrap().allowed);
}

#[tokio::test]
async fn the_server_answers_one_question_about_a_subject_or_about_oneself() {
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let who = web().who();

    let yes = session.can(Some(&who), &get_pods("shop")).await.unwrap();
    assert!(yes.allowed);
    assert_eq!(yes.reason, format!("RBAC: allowed by a rule for {WEB}"));
    let no = session.can(Some(&who), &get_pods("other")).await.unwrap();
    assert!(!no.allowed && !no.denied && no.reason.is_empty());
    // Through a group the service account is in without being named.
    let exec = Query { verb: "create".into(), subresource: "exec".into(), ..get_pods("shop") };
    assert!(session.can(Some(&who), &exec).await.unwrap().allowed);

    // What was sent: the user, its implicit groups, and the question.
    let sent = &server.reviews()[2];
    assert_eq!(sent["spec"]["user"], WEB);
    assert_eq!(
        sent["spec"]["groups"],
        json!(["system:serviceaccounts", "system:serviceaccounts:shop", "system:authenticated"])
    );
    assert_eq!(
        sent["spec"]["resourceAttributes"],
        json!({"namespace": "shop", "resource": "pods", "subresource": "exec", "verb": "create"})
    );
    // A group on its own is asked about with no user.
    let masters = Subject::Group("system:masters".into()).who();
    let health = Query { verb: "get".into(), path: "/healthz".into(), ..Query::default() };
    assert!(session.can(Some(&masters), &health).await.unwrap().allowed);
    let sent = &server.reviews()[3];
    assert!(sent["spec"].get("user").is_none());
    assert_eq!(sent["spec"]["nonResourceAttributes"], json!({"path": "/healthz", "verb": "get"}));

    // Oneself: who the credentials are, one question, and the rules.
    let me = session.whoami().await.unwrap();
    assert_eq!((me.user.as_str(), me.groups.len()), ("tester", 2));
    let deployments =
        Query { verb: "list".into(), group: "apps".into(), resource: "deployments".into(), ..Query::default() };
    assert!(session.can(None, &deployments).await.unwrap().allowed);
    assert!(!session.can(None, &get_pods("shop")).await.unwrap().allowed);
    let own = session.own_rules("shop").await.unwrap();
    assert_eq!(own.rules.len(), 1);
    assert_eq!(
        (own.rules[0].groups.clone(), own.rules[0].resources.clone()),
        (vec!["apps".to_string()], vec!["deployments".to_string()])
    );
    assert!(!own.incomplete);
}

/// The reviews are sent with the verb of a write, and are none: the
/// server answers and keeps nothing. They are the one such request a
/// read-only cluster still sends ([`Gate::allow_review`]), while every
/// write is refused before it leaves.
#[tokio::test]
async fn a_read_only_cluster_still_answers_access_reviews() {
    let server = FakeApiServer::start(cluster().writable()).await;
    let gate = Gate::default();
    let session = connect(&server).await.behind(gate.clone());
    gate.set_read_only(true);

    assert!(session.can(Some(&web().who()), &get_pods("shop")).await.unwrap().allowed);
    assert!(session.can(None, &get_pods("shop")).await.is_ok());
    assert_eq!(session.whoami().await.unwrap().user, "tester");
    assert_eq!(session.own_rules("shop").await.unwrap().rules.len(), 1);
    assert_eq!(server.reviews().len(), 4);
    // Nothing was stored by them: the only requests that are not reads
    // are the four reviews.
    let posts: Vec<String> = server.requests().into_iter().filter(|request| !request.starts_with("GET ")).collect();
    assert_eq!(
        posts,
        [
            "POST /apis/authorization.k8s.io/v1/subjectaccessreviews?",
            "POST /apis/authorization.k8s.io/v1/selfsubjectaccessreviews?",
            "POST /apis/authentication.k8s.io/v1/selfsubjectreviews?",
            "POST /apis/authorization.k8s.io/v1/selfsubjectrulesreviews?",
        ]
    );
    // A real write is still refused, and never reaches the server.
    let pods = plancia_core::ResourceKind::new("", "v1", "Pod", "pods", true);
    let key = plancia_core::ObjKey::new(Some("shop"), "web-a");
    let refused = session.operate(&plancia_core::Operation::Delete, &pods, &key).await.unwrap_err();
    assert!(matches!(refused, SessionError::ReadOnly { .. }), "{refused:?}");
    assert!(!server.requests().iter().any(|request| request.starts_with("DELETE ")));
}

/// A cluster older than SelfSubjectReview: who one is stays unknown, and
/// the questions still work.
#[tokio::test]
async fn a_cluster_without_self_subject_review_says_so() {
    let mut behaviour = cluster();
    behaviour.identity = None;
    let server = FakeApiServer::start(behaviour).await;
    let session = connect(&server).await;
    assert!(matches!(session.whoami().await, Err(SessionError::Api { code: 404, .. })));
    assert!(session.can(None, &get_pods("shop")).await.is_ok());
}
