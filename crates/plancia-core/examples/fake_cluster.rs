//! A pretend cluster for trying Plancia without a real one, and for the
//! large-list checks: the fake API server of the tests, filled with pods.
//!
//! ```text
//! cargo run -p plancia-core --example fake_cluster -- --pods 5000 --churn 50
//! ```
//!
//! It prints the kubeconfig to use, then serves until interrupted. With
//! `--churn N`, N pods change every second, like a rollout that never ends.

#[path = "../tests/support/fake_apiserver.rs"]
mod fake_apiserver;

use std::time::Duration;

use fake_apiserver::{Behaviour, FakeApiServer, sample_pod};
use serde_json::json;

fn value<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> T {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pods: usize = value(&args, "--pods", 5000);
    let churn: usize = value(&args, "--churn", 0);
    let port: u16 = value(&args, "--port", 0);

    let namespaces = ["batch", "payments", "platform", "search", "shop"].map(|name| (name, "Active"));
    let behaviour = Behaviour::with_namespaces(&namespaces)
        .with_pods(pods)
        .with_object(
            "nodes",
            json!({"metadata": {"name": "node-00"}, "status": {"nodeInfo": {"kubeletVersion": "v1.34.1"}}}),
        )
        .with_object("widgets", json!({"metadata": {"name": "first", "namespace": "shop"}, "spec": {"size": 3}}));
    let server = FakeApiServer::start_on(behaviour, port).await;
    println!("Serving {pods} pods at {}", server.url);
    println!("KUBECONFIG={}", server.kubeconfig().display());
    println!("Run:  KUBECONFIG={} cargo run --release -- --context fake", server.kubeconfig().display());

    let changes = async {
        let mut round = 0usize;
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tick.tick().await;
            // A tenth of the per-second churn on every tick.
            for step in 0..churn.div_ceil(10).min(pods) {
                let index = (round * 7919 + step * 104_729) % pods.max(1);
                let mut pod = sample_pod(index);
                pod["status"]["containerStatuses"][0]["restartCount"] = json!(round % 100);
                pod["metadata"]["labels"]["round"] = json!(round.to_string());
                server.apply("pods", pod);
            }
            round += 1;
        }
    };
    tokio::select! {
        _ = changes, if churn > 0 => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}
