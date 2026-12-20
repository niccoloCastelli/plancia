//! What metrics-server knows: the CPU and memory nodes and pods use right
//! now, and the API server's own readiness checks.
//!
//! The metrics API cannot be watched, so these are read when asked. A
//! cluster without metrics-server answers with an error, and the cluster
//! page then shows capacity and requests alone.

use std::collections::HashMap;

use kube::api::{Api, DynamicObject, ListParams};
use kube::discovery::ApiResource;

use crate::object::ObjKey;
use crate::quantity::{cpu_at, memory_at};
use crate::session::{ClusterSession, SessionError, bounded, classify};

/// CPU in millicores and memory in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    pub cpu: i64,
    pub memory: i64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        self.cpu += other.cpu;
        self.memory += other.memory;
    }
}

/// What nodes and pods use, read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Metrics {
    /// By node name.
    pub nodes: HashMap<String, Usage>,
    /// By pod, the sum of its containers.
    pub pods: HashMap<ObjKey, Usage>,
    /// By pod, each container by name.
    pub containers: HashMap<ObjKey, Vec<(String, Usage)>>,
}

/// One of the API server's readiness checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyCheck {
    pub name: String,
    pub ok: bool,
}

fn metrics_resource(kind: &str, plural: &str) -> ApiResource {
    ApiResource {
        group: "metrics.k8s.io".into(),
        version: "v1beta1".into(),
        api_version: "metrics.k8s.io/v1beta1".into(),
        kind: kind.into(),
        plural: plural.into(),
    }
}

/// The usage a `NodeMetrics` or a container of a `PodMetrics` reports.
fn usage_of(value: &serde_json::Value) -> Usage {
    Usage { cpu: cpu_at(value, "/usage/cpu"), memory: memory_at(value, "/usage/memory") }
}

/// Read a list of `PodMetrics` objects into `metrics`.
pub fn read_pod_metrics(metrics: &mut Metrics, items: &[DynamicObject]) {
    for item in items {
        let key = ObjKey::of(item);
        let containers: Vec<(String, Usage)> = item
            .data
            .get("containers")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .map(|container| (container["name"].as_str().unwrap_or_default().to_string(), usage_of(container)))
            .collect();
        let mut total = Usage::default();
        for (_, usage) in &containers {
            total += *usage;
        }
        metrics.pods.insert(key.clone(), total);
        metrics.containers.insert(key, containers);
    }
}

impl ClusterSession {
    /// What nodes and pods use now, from metrics-server. An error when
    /// the cluster has none or it cannot be read.
    pub async fn metrics(&self) -> Result<Metrics, SessionError> {
        let limit = self.options.request_timeout;
        let action = "read the metrics of the cluster";
        let nodes: Api<DynamicObject> = Api::all_with(self.client.clone(), &metrics_resource("NodeMetrics", "nodes"));
        let pods: Api<DynamicObject> = Api::all_with(self.client.clone(), &metrics_resource("PodMetrics", "pods"));
        let params = ListParams::default();
        let (nodes, pods) =
            bounded(&self.server, limit, async { tokio::join!(nodes.list(&params), pods.list(&params)) }).await?;
        let nodes = nodes.map_err(|err| classify(err, &self.server, action))?;
        let pods = pods.map_err(|err| classify(err, &self.server, action))?;
        let mut metrics = Metrics::default();
        for node in &nodes.items {
            metrics.nodes.insert(node.metadata.name.clone().unwrap_or_default(), usage_of(&node.data));
        }
        read_pod_metrics(&mut metrics, &pods.items);
        Ok(metrics)
    }

    /// What the nodes use now, from metrics-server, by node name: the
    /// part of [`ClusterSession::metrics`] that says how full the cluster
    /// is, without the reading of every pod.
    pub async fn node_metrics(&self) -> Result<HashMap<String, Usage>, SessionError> {
        let nodes: Api<DynamicObject> = Api::all_with(self.client.clone(), &metrics_resource("NodeMetrics", "nodes"));
        let params = ListParams::default();
        let nodes = bounded(&self.server, self.options.request_timeout, nodes.list(&params))
            .await?
            .map_err(|err| classify(err, &self.server, "read the metrics of the nodes"))?;
        Ok(nodes
            .items
            .iter()
            .map(|node| (node.metadata.name.clone().unwrap_or_default(), usage_of(&node.data)))
            .collect())
    }

    /// The readiness checks of the API server (`/readyz?verbose`). An API
    /// server that is not ready answers with an error that names the
    /// checks that failed.
    pub async fn ready_checks(&self) -> Result<Vec<ReadyCheck>, SessionError> {
        let request = http::Request::get("/readyz?verbose").body(Vec::new()).map_err(|err| SessionError::Other {
            action: "ask the API server whether it is ready".into(),
            message: err.to_string(),
        })?;
        let text = bounded(&self.server, self.options.request_timeout, self.client.request_text(request))
            .await?
            .map_err(|err| classify(err, &self.server, "ask the API server whether it is ready"))?;
        Ok(parse_ready_checks(&text))
    }
}

/// The lines of `/readyz?verbose`: `[+]etcd ok`, `[-]informer-sync failed: reason withheld`.
pub fn parse_ready_checks(text: &str) -> Vec<ReadyCheck> {
    text.lines()
        .filter_map(|line| {
            let (ok, rest) = match (line.strip_prefix("[+]"), line.strip_prefix("[-]")) {
                (Some(rest), _) => (true, rest),
                (_, Some(rest)) => (false, rest),
                _ => return None,
            };
            Some(ReadyCheck { name: rest.split_whitespace().next()?.to_string(), ok })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn readiness_checks_and_pod_metrics_are_read() {
        let checks = parse_ready_checks(
            "[+]ping ok\n[+]etcd ok\n[-]informer-sync failed: reason withheld\nreadyz check failed\n",
        );
        let seen: Vec<(&str, bool)> = checks.iter().map(|check| (check.name.as_str(), check.ok)).collect();
        assert_eq!(seen, [("ping", true), ("etcd", true), ("informer-sync", false)]);

        let item: DynamicObject = serde_json::from_value(json!({
            "metadata": {"name": "web-1", "namespace": "shop"},
            "containers": [
                {"name": "main", "usage": {"cpu": "12345678n", "memory": "64Mi"}},
                {"name": "proxy", "usage": {"cpu": "3m", "memory": "8192Ki"}},
            ],
        }))
        .unwrap();
        let mut metrics = Metrics::default();
        read_pod_metrics(&mut metrics, &[item]);
        let key = ObjKey::new(Some("shop"), "web-1");
        assert_eq!(metrics.pods[&key], Usage { cpu: 15, memory: 72 * 1024 * 1024 });
        assert_eq!(metrics.containers[&key][0], ("main".to_string(), Usage { cpu: 12, memory: 64 * 1024 * 1024 }));
    }
}
