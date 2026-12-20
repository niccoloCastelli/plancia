//! Port-forwards: a local port whose connections are carried to a port of
//! a pod through the API server, as `kubectl port-forward` does.

use std::sync::Arc;

use k8s_openapi::api::core::v1::Pod;
use kube::api::Api;
use tokio::net::TcpListener;
use tokio::task::AbortHandle;

use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError};

/// A running port-forward. Cloning shares it; it stops when the last
/// clone is dropped.
#[derive(Debug, Clone)]
pub struct Forward {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    pod: ObjKey,
    port: u16,
    local: u16,
    task: Option<AbortHandle>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl PartialEq for Forward {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Forward {
    /// A forward that carries nothing, for tests of what shows them.
    pub fn idle(pod: ObjKey, port: u16, local: u16) -> Self {
        Self { inner: Arc::new(Inner { pod, port, local, task: None }) }
    }

    pub fn pod(&self) -> &ObjKey {
        &self.inner.pod
    }

    /// The port of the pod.
    pub fn port(&self) -> u16 {
        self.inner.port
    }

    /// The port on this machine.
    pub fn local(&self) -> u16 {
        self.inner.local
    }

    /// Where to connect: `localhost:41234`.
    pub fn address(&self) -> String {
        format!("localhost:{}", self.inner.local)
    }
}

impl ClusterSession {
    /// Listen on a local port (`local`, or any free one for 0) and carry
    /// every connection to `port` of the pod. Only this machine can
    /// connect. The forward lasts until it is dropped; a connection that
    /// cannot reach the pod is closed, and the next one tries again.
    pub async fn forward(&self, pod: &ObjKey, port: u16, local: u16) -> Result<Forward, SessionError> {
        let action = format!("forward a port to {pod}");
        let listener = TcpListener::bind(("127.0.0.1", local)).await.map_err(|err| SessionError::Other {
            action: action.clone(),
            message: format!("the local port {local} cannot be used: {err}"),
        })?;
        let local =
            listener.local_addr().map_err(|err| SessionError::Other { action, message: err.to_string() })?.port();
        let api: Api<Pod> = match &pod.namespace {
            Some(namespace) => Api::namespaced(self.client.clone(), namespace),
            None => Api::default_namespaced(self.client.clone()),
        };
        let name = pod.name.clone();
        let task = self.runtime.spawn(async move {
            while let Ok((mut connection, _)) = listener.accept().await {
                let (api, name) = (api.clone(), name.clone());
                tokio::spawn(async move {
                    let Ok(mut forwarder) = api.portforward(&name, &[port]).await else { return };
                    let Some(mut upstream) = forwarder.take_stream(port) else { return };
                    let _ = tokio::io::copy_bidirectional(&mut connection, &mut upstream).await;
                    drop(upstream);
                    let _ = forwarder.join().await;
                });
            }
        });
        Ok(Forward { inner: Arc::new(Inner { pod: pod.clone(), port, local, task: Some(task.abort_handle()) }) })
    }
}

/// The ports the containers of a pod declare, as `(container, name,
/// port, protocol)`. A pod listens on what it likes; these are the ones
/// it says it does.
pub fn container_ports(pod: &kube::api::DynamicObject) -> Vec<(String, String, u16, String)> {
    let text = |value: &serde_json::Value, key: &str| value[key].as_str().unwrap_or_default().to_string();
    let containers = pod.data.pointer("/spec/containers").and_then(serde_json::Value::as_array);
    containers
        .into_iter()
        .flatten()
        .flat_map(|container| {
            let name = text(container, "name");
            let ports = container["ports"].as_array().cloned().unwrap_or_default();
            ports.into_iter().filter_map(move |port| {
                let number = u16::try_from(port["containerPort"].as_u64()?).ok()?;
                let protocol = port["protocol"].as_str().unwrap_or("TCP").to_string();
                Some((name.clone(), text(&port, "name"), number, protocol))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declared_ports_of_a_pod_are_listed() {
        let pod: kube::api::DynamicObject = serde_json::from_value(serde_json::json!({
            "metadata": {"name": "web"},
            "spec": {"containers": [
                {"name": "main", "ports": [{"containerPort": 8080, "name": "http"}, {"containerPort": 53, "protocol": "UDP"}]},
                {"name": "sidecar"},
            ]},
        }))
        .unwrap();
        assert_eq!(
            container_ports(&pod),
            [
                ("main".to_string(), "http".to_string(), 8080, "TCP".to_string()),
                ("main".to_string(), String::new(), 53, "UDP".to_string()),
            ]
        );
        let forward = Forward::idle(ObjKey::new(Some("shop"), "web"), 8080, 41234);
        assert_eq!((forward.address().as_str(), forward.port()), ("localhost:41234", 8080));
        assert!(forward == forward.clone() && forward != Forward::idle(ObjKey::new(Some("shop"), "web"), 8080, 41234));
    }
}
