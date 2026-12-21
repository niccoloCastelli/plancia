//! Access checks against a real cluster. Runs only when
//! `PLANCIA_ACCESS_CONTEXT` names a context of the kubeconfig in use. It
//! only reads: the RBAC objects and the service accounts, and it asks
//! access reviews, which store nothing.
//!
//! For every service account (or those of `PLANCIA_ACCESS_ACCOUNTS`, as
//! `namespace/name,...`) what Plancia works out from the roles is set
//! beside what the API server answers, for a spread of questions. On a
//! cluster whose only authorizer for service accounts is RBAC the two
//! agree on every one; a difference is printed and fails the test.
//! `PLANCIA_ACCESS_PRINT=namespace/name` prints the outline of one.

use plancia_core::access::{self, Query, Subject};
use plancia_core::{Catalog, ClusterSession, ConnectOptions};

fn questions(namespace: &str) -> Vec<Query> {
    let resources = [
        ("", "pods", ""),
        ("", "pods", "exec"),
        ("", "pods", "log"),
        ("", "secrets", ""),
        ("", "configmaps", ""),
        ("", "services", ""),
        ("", "nodes", ""),
        ("", "namespaces", ""),
        ("", "events", ""),
        ("", "serviceaccounts", ""),
        ("apps", "deployments", ""),
        ("apps", "deployments", "scale"),
        ("batch", "jobs", ""),
        ("coordination.k8s.io", "leases", ""),
        ("rbac.authorization.k8s.io", "clusterroles", ""),
        ("apiextensions.k8s.io", "customresourcedefinitions", ""),
    ];
    let verbs = ["get", "list", "watch", "create", "update", "patch", "delete"];
    let mut questions = Vec::new();
    for place in [namespace, "kube-system", ""] {
        for (group, resource, subresource) in resources {
            for verb in verbs {
                questions.push(Query {
                    verb: verb.to_string(),
                    group: group.to_string(),
                    resource: resource.to_string(),
                    subresource: subresource.to_string(),
                    namespace: place.to_string(),
                    ..Query::default()
                });
            }
        }
    }
    for path in ["/healthz", "/version", "/metrics", "/api"] {
        questions.push(Query { verb: "get".to_string(), path: path.to_string(), ..Query::default() });
    }
    questions
}

#[tokio::test]
async fn what_the_roles_say_is_what_the_api_server_answers() {
    let Ok(context) = std::env::var("PLANCIA_ACCESS_CONTEXT") else { return };
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let rbac = session.rbac().await;
    assert!(rbac.unread.is_empty(), "the RBAC objects could not all be read: {:?}", rbac.unread);
    println!("{} roles, {} bindings", rbac.roles.len(), rbac.bindings.len());
    let me = session.whoami().await.expect("who the kubeconfig is");
    println!("the kubeconfig is in {} groups", me.groups.len());

    let mut accounts = session.service_accounts().await.expect("the service accounts");
    if let Ok(only) = std::env::var("PLANCIA_ACCESS_ACCOUNTS") {
        let only: Vec<&str> = only.split(',').collect();
        accounts.retain(|(namespace, name)| only.contains(&format!("{namespace}/{name}").as_str()));
    }
    let print = std::env::var("PLANCIA_ACCESS_PRINT").unwrap_or_default();
    let (mut asked, mut allowed, mut differences) = (0, 0, Vec::new());
    for (namespace, name) in &accounts {
        let subject = Subject::ServiceAccount { namespace: namespace.clone(), name: name.clone() };
        let who = subject.who();
        let resolved = access::resolve(&rbac, &who);
        if print == format!("{namespace}/{name}") {
            for group in access::outline(&resolved) {
                println!("{}", group.scope.label());
                for missing in &group.missing {
                    println!("  {} ({:?}) through {}", missing.role.label(), missing.why, missing.binding.label());
                }
                for entry in &group.entries {
                    let risk = entry.risk.map(|risk| format!("  [{}]", risk.word)).unwrap_or_default();
                    println!("  {} [{}] {:?}{risk}", entry.what.label(), entry.verbs.join(","), entry.names);
                    for source in &entry.sources {
                        println!("      {}", source.label());
                    }
                }
            }
        }
        for query in questions(namespace) {
            let local = !resolved.allowing(&query).is_empty();
            let verdict = session.can(Some(&who), &query).await.expect("an access review");
            asked += 1;
            allowed += usize::from(verdict.allowed);
            if local != verdict.allowed {
                differences.push(format!(
                    "{namespace}/{name}: {}: the roles say {local}, the server {} ({})",
                    query.sentence(),
                    verdict.allowed,
                    verdict.reason
                ));
            }
        }
    }
    println!("{} service accounts, {asked} questions, {allowed} allowed", accounts.len());
    assert!(asked > 0, "no service account was asked about");
    assert!(differences.is_empty(), "{} differences:\n{}", differences.len(), differences.join("\n"));
}
