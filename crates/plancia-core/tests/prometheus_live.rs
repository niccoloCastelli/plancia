//! History from a real Prometheus. Runs only when
//! `PLANCIA_PROMETHEUS_CONTEXT` names a context of the kubeconfig in use
//! whose cluster runs Prometheus, or `PLANCIA_PROMETHEUS` gives where it
//! is (an address, or `namespace/service:port`). It only reads: it lists
//! the Services and sends range queries.
//!
//! A Prometheus at an address that wants a login gets the one in
//! `PLANCIA_PROMETHEUS_USER` and `PLANCIA_PROMETHEUS_PASSWORD`, or the
//! token in `PLANCIA_PROMETHEUS_TOKEN`; the test then also checks that a
//! wrong login and none are refused.

use plancia_core::prometheus::{Login, Range, Secret, Source, Subject, latest_and_peak};
use plancia_core::{Catalog, ClusterSession, ConnectOptions};

#[tokio::test]
async fn live_prometheus_is_found_and_gives_a_day_of_history() {
    let Ok(context) = std::env::var("PLANCIA_PROMETHEUS_CONTEXT") else { return };
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let source = match std::env::var("PLANCIA_PROMETHEUS") {
        Ok(given) => Source::parse(&given).expect("an address or namespace/service:port"),
        Err(_) => session.find_prometheus().await.expect("the Services").expect("a Prometheus in the cluster"),
    };
    let login = match (std::env::var("PLANCIA_PROMETHEUS_USER"), std::env::var("PLANCIA_PROMETHEUS_TOKEN")) {
        (Ok(username), _) => {
            let password = std::env::var("PLANCIA_PROMETHEUS_PASSWORD").unwrap_or_default();
            Login::Basic { username, password: Secret::new(password) }
        }
        (_, Ok(token)) => Login::Bearer { token: Secret::new(token) },
        _ => Login::None,
    };
    let login = &login;
    let now = plancia_core::object::now();
    let usage =
        session.usage_history(&source, login, &Subject::Cluster, Range::Day, now).await.expect("the cluster's history");
    let (cores, _) = latest_and_peak(&usage.cpu).expect("CPU readings");
    let (bytes, _) = latest_and_peak(&usage.memory).expect("memory readings");
    assert!(cores > 0.0 && bytes > 1e6, "{cores} cores, {bytes} bytes");
    // Whether the day is full depends on how long Prometheus has run;
    // say what was found.
    println!("{} readings over {} h", usage.cpu.len(), usage.span() / 3600);
    for range in Range::ALL {
        let usage = session.usage_history(&source, login, &Subject::Cluster, range, now).await.expect("a range");
        assert!(usage.span() <= range.seconds() && !usage.cpu.is_empty(), "{range:?}");
        println!("{}: {} readings over {} min", range.label(), usage.cpu.len(), usage.span() / 60);
    }
    // A Prometheus that wants a login refuses a wrong one and none.
    if *login != Login::None {
        let wrong = Login::Basic { username: "plancia-test".into(), password: Secret::new("not the password") };
        let refused = session.prometheus_range(&source, &wrong, "up", now - 60, now, 15).await.unwrap_err();
        assert_eq!(refused, "Prometheus refused the login");
        let asked = session.prometheus_range(&source, &Login::None, "up", now - 60, now, 15).await.unwrap_err();
        assert!(asked.starts_with("Prometheus asks for a login"), "{asked}");
    }

    // A node, the pods of a workload and one pod have histories too.
    // `PLANCIA_PROMETHEUS_WORKLOAD` names a Deployment as `namespace/name`.
    let nodes: kube::Api<k8s_openapi::api::core::v1::Node> = kube::Api::all(session.client().clone());
    let node = nodes.list(&Default::default()).await.expect("the nodes").items.remove(0).metadata.name.unwrap();
    let of_node =
        session.usage_history(&source, login, &Subject::Node(node.clone()), Range::Day, now).await.expect("a node");
    assert!(latest_and_peak(&of_node.memory).is_some_and(|(bytes, _)| bytes > 1e6), "node {node}: {of_node:?}");
    if let Ok(workload) = std::env::var("PLANCIA_PROMETHEUS_WORKLOAD") {
        let (namespace, name) = workload.split_once('/').expect("namespace/name");
        let key = plancia_core::ObjKey::new(Some(namespace), name);
        let subject = Subject::of("apps", "Deployment", &key).unwrap();
        let of_workload = session.usage_history(&source, login, &subject, Range::Day, now).await.expect("a workload");
        assert!(latest_and_peak(&of_workload.cpu).is_some(), "{workload}: {of_workload:?}");
        // Less than the whole cluster uses.
        assert!(of_workload.memory.last().unwrap().1 < bytes);
    }

    // A query Prometheus refuses comes back as its own words.
    let refused = session.prometheus_range(&source, login, "sum(", now - 60, now, 15).await.unwrap_err();
    assert!(refused.to_lowercase().contains("pars"), "{refused}");
    // And a place where it is not is said plainly.
    let missing = Source::parse("default/prometheus-is-not-here:9090").unwrap();
    assert!(session.prometheus_range(&missing, login, "up", now - 60, now, 15).await.is_err());
}
