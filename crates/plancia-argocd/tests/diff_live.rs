//! The rendered diff against a real Argo CD: its API server is found in
//! the cluster, reached through the Kubernetes API server, logged in to,
//! and asked for the resources of one Application. It only reads.
//!
//! Runs when `PLANCIA_ARGO_DIFF_CONTEXT` names a context of the
//! kubeconfig in use and `PLANCIA_ARGO_APP` an Application as
//! `namespace/name`. The login is `PLANCIA_ARGO_TOKEN`, or
//! `PLANCIA_ARGO_USER` and `PLANCIA_ARGO_PASSWORD`; without one the
//! test expects Argo CD to ask for it. `PLANCIA_ARGO_DIFFERS=<count>`
//! is how many resources are expected to differ.

use plancia_argocd::diff::{CONTEXT, compare};
use plancia_argocd::server::{Known, Login, Problem, Secret, find, managed_resources};
use plancia_core::{Catalog, ClusterSession, ConnectOptions};

#[tokio::test]
async fn live_the_diff_of_an_application_is_read_from_argo_cd() {
    let Ok(context) = std::env::var("PLANCIA_ARGO_DIFF_CONTEXT") else { return };
    let app = std::env::var("PLANCIA_ARGO_APP").expect("PLANCIA_ARGO_APP=namespace/name");
    let (namespace, name) = app.split_once('/').expect("PLANCIA_ARGO_APP=namespace/name");
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let login = match (var("PLANCIA_ARGO_TOKEN"), var("PLANCIA_ARGO_USER")) {
        (Some(token), _) => Login::Bearer { token: Secret::new(token) },
        (None, Some(username)) => {
            Login::Basic { username, password: Secret::new(var("PLANCIA_ARGO_PASSWORD").unwrap_or_default()) }
        }
        (None, None) => Login::None,
    };
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let server = find(&session, namespace).await.expect("Argo CD's API server");
    println!("Argo CD's API server: {}", server.label());

    let read = managed_resources(&session, &server, &login, Known::default(), namespace, name).await;
    if login == Login::None {
        assert_eq!(read.map(|(managed, _)| managed.len()), Err(Problem::LoginWanted));
        // A login that is wrong is refused, not taken for none.
        let wrong = Login::Bearer { token: Secret::new("not-a-token") };
        let refused = managed_resources(&session, &server, &wrong, Known::default(), namespace, name).await;
        assert_eq!(refused.map(|(managed, _)| managed.len()), Err(Problem::LoginRefused));
        return;
    }
    let (managed, known) = read.expect("the managed resources");
    let diff = compare(&managed, CONTEXT);
    println!("{} resources compared, {} differ", diff.compared, diff.resources.len());
    for resource in &diff.resources {
        println!(
            "  {} {}: {}, +{} -{}",
            resource.kind,
            resource.name,
            resource.change.words(),
            resource.added,
            resource.removed
        );
    }
    if let Some(expected) = var("PLANCIA_ARGO_DIFFERS") {
        assert_eq!(diff.resources.len().to_string(), expected);
    }
    // What was learned serves the next read.
    let again = managed_resources(&session, &server, &login, known, namespace, name).await.expect("a second read");
    assert_eq!(again.0, managed);
    // An Application that is not there reads as one the account may not read.
    let missing = managed_resources(&session, &server, &login, again.1, namespace, "plancia-not-there").await;
    assert_eq!(missing.map(|(managed, _)| managed.len()), Err(Problem::Denied));
}
