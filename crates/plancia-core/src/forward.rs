//! Port-forwards: a local port whose connections are carried to a port of
//! a pod through the API server, as `kubectl port-forward` does.
//!
//! A forward leads to a [`Target`]: a pod by name, or a Service, for
//! which a ready pod is looked up when the forward starts. The local
//! port is taken once and kept; behind it the forward looks after
//! itself. When its pod goes away it says so ([`Status::Retrying`]),
//! waits ([`Backoff`]) and looks for a pod again, and connections made
//! meanwhile are closed at once rather than left waiting.
//!
//! A forward the user wants kept is a [`SavedForward`], stored per
//! cluster in the settings file.

use std::sync::Arc;
use std::time::Duration;

use futures::Stream;
use k8s_openapi::api::core::v1::{Pod, Service};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use kube::Client;
use kube::api::{Api, ListParams};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};

use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, describe};

/// What kind of object a forward leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    #[default]
    Pod,
    Service,
}

impl TargetKind {
    /// The kind as Kubernetes writes it.
    pub fn word(self) -> &'static str {
        match self {
            TargetKind::Pod => "Pod",
            TargetKind::Service => "Service",
        }
    }
}

/// Where a forward leads: a pod, or a Service whose pod is chosen when
/// the forward starts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Target {
    #[serde(default)]
    pub kind: TargetKind,
    pub namespace: String,
    pub name: String,
}

impl Target {
    pub fn pod(namespace: impl Into<String>, name: impl Into<String>) -> Self {
        Self { kind: TargetKind::Pod, namespace: namespace.into(), name: name.into() }
    }

    pub fn service(namespace: impl Into<String>, name: impl Into<String>) -> Self {
        Self { kind: TargetKind::Service, namespace: namespace.into(), name: name.into() }
    }

    /// The target of the object with this key, for the kinds that can be
    /// forwarded to.
    pub fn of(kind: &str, key: &ObjKey) -> Option<Self> {
        let kind = match kind {
            "Pod" => TargetKind::Pod,
            "Service" => TargetKind::Service,
            _ => return None,
        };
        Some(Self { kind, namespace: key.namespace.clone().unwrap_or_default(), name: key.name.clone() })
    }

    pub fn key(&self) -> ObjKey {
        ObjKey::new(Some(self.namespace.as_str()), self.name.as_str())
    }
}

impl std::fmt::Display for Target {
    /// `shop/web-0` for a pod, `svc/shop/web` for a Service.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            TargetKind::Pod => write!(f, "{}/{}", self.namespace, self.name),
            TargetKind::Service => write!(f, "svc/{}/{}", self.namespace, self.name),
        }
    }
}

/// How a browser is to talk to what a forward leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    #[default]
    Http,
    Https,
}

impl Scheme {
    pub fn word(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
        }
    }

    /// The address a browser opens for this local port.
    pub fn url(self, local: u16) -> String {
        format!("{}://localhost:{local}", self.word())
    }
}

/// The scheme a port most likely speaks, from its number and the name it
/// was declared with: 443 and the ports that end in it (8443, 6443, ...)
/// and any port whose name says `https` are HTTPS, the rest HTTP.
pub fn default_scheme(port: u16, name: &str) -> Scheme {
    if name.to_ascii_lowercase().contains("https") || port % 1000 == 443 { Scheme::Https } else { Scheme::Http }
}

fn yes() -> bool {
    true
}

/// A port-forward the user wants kept for a cluster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedForward {
    #[serde(flatten)]
    pub target: Target,
    /// The port of the pod, or of the Service.
    pub port: u16,
    /// The port on this machine; without one, any free port is taken each
    /// time the forward starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<u16>,
    /// What the user calls it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// What "Open in browser" speaks.
    #[serde(default)]
    pub scheme: Scheme,
    /// Whether it starts by itself when the cluster connects.
    #[serde(default = "yes")]
    pub autostart: bool,
}

impl SavedForward {
    /// A forward to `port` of `target` on any free local port, with the
    /// scheme the port's number and `name` suggest.
    pub fn new(target: Target, port: u16, name: &str) -> Self {
        Self { target, port, local: None, label: String::new(), scheme: default_scheme(port, name), autostart: true }
    }

    /// Whether this is the forward to the same port of the same target.
    pub fn is(&self, target: &Target, port: u16) -> bool {
        self.target == *target && self.port == port
    }
}

/// How a running forward stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The local port is taken; the pod is being looked for.
    Starting,
    /// Connections are carried to this pod.
    Active { pod: String },
    /// There is no pod to carry to now, for this reason; it is looked
    /// for again after a wait. `attempt` counts the tries in a row.
    Retrying { reason: String, attempt: u32 },
}

/// How long a forward waits before it looks for a pod again: one second,
/// then twice as long each time, thirty seconds at most. A forward that
/// carried for a while starts over from one second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Backoff {
    attempt: u32,
}

impl Backoff {
    pub const FIRST: Duration = Duration::from_secs(1);
    pub const LONGEST: Duration = Duration::from_secs(30);
    /// A forward that had its pod for this long was working: what comes
    /// after is a new problem, not the old one again.
    pub const STEADY: Duration = Duration::from_secs(10);

    /// The wait before the next try.
    pub fn next_wait(&mut self) -> Duration {
        let wait = Self::FIRST.saturating_mul(1u32 << self.attempt.min(16)).min(Self::LONGEST);
        self.attempt = self.attempt.saturating_add(1);
        wait
    }

    /// How many tries were made in a row.
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// The forward had a pod for `lasted`.
    pub fn served(&mut self, lasted: Duration) {
        if lasted >= Self::STEADY {
            self.attempt = 0;
        }
    }
}

/// How often a forward makes sure its pod is still there.
const CHECK_EVERY: Duration = Duration::from_secs(10);

/// A running port-forward. Cloning shares it; it stops when the last
/// clone is dropped.
#[derive(Debug, Clone)]
pub struct Forward {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    target: Target,
    port: u16,
    local: u16,
    task: Option<AbortHandle>,
    status: watch::Receiver<Status>,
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
    pub fn idle(target: Target, port: u16, local: u16) -> Self {
        let (_, status) = watch::channel(Status::Active { pod: target.name.clone() });
        Self { inner: Arc::new(Inner { target, port, local, task: None, status }) }
    }

    pub fn target(&self) -> &Target {
        &self.inner.target
    }

    /// The port of the pod or of the Service.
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

    /// How it stands now.
    pub fn status(&self) -> Status {
        self.inner.status.borrow().clone()
    }

    /// Every change of its status from now on. Ends when the forward
    /// stops.
    pub fn updates(&self) -> impl Stream<Item = Status> + Send + 'static + use<> {
        futures::stream::unfold(self.inner.status.clone(), |mut status| async move {
            status.changed().await.ok()?;
            let now = status.borrow_and_update().clone();
            Some((now, status))
        })
    }
}

impl ClusterSession {
    /// Listen on a local port (`local`, or any free one for 0) and carry
    /// every connection to `port` of the pod. See [`Self::forward_to`].
    pub async fn forward(&self, pod: &ObjKey, port: u16, local: u16) -> Result<Forward, SessionError> {
        let target = Target::pod(pod.namespace.clone().unwrap_or_default(), pod.name.clone());
        self.forward_to(&target, port, local).await
    }

    /// Listen on a local port (`local`, or any free one for 0) and carry
    /// every connection to `port` of the target. Only this machine can
    /// connect. A local port that is taken is an error: no other port is
    /// tried in its place. The forward lasts until it is dropped, and
    /// follows its pod: see the module.
    pub async fn forward_to(&self, target: &Target, port: u16, local: u16) -> Result<Forward, SessionError> {
        let action = format!("forward a port to {target}");
        let listener = TcpListener::bind(("127.0.0.1", local))
            .await
            .map_err(|err| SessionError::Other { action: action.clone(), message: bind_problem(local, &err) })?;
        let local =
            listener.local_addr().map_err(|err| SessionError::Other { action, message: err.to_string() })?.port();
        let (said, status) = watch::channel(Status::Starting);
        let task = self.runtime.spawn(carry(self.client.clone(), target.clone(), port, listener, said));
        Ok(Forward {
            inner: Arc::new(Inner { target: target.clone(), port, local, task: Some(task.abort_handle()), status }),
        })
    }
}

/// One connection to a port of a pod, carried through the API server
/// like a forward's, with no port opened on this machine. It ends when
/// it is dropped.
pub type Tunnel = tokio::io::DuplexStream;

/// A Service that was looked for by its labels: where it is and the
/// ports it has, as `(name, port)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundService {
    pub namespace: String,
    pub name: String,
    pub ports: Vec<(String, u16)>,
}

impl ClusterSession {
    /// Open one connection to `port` of the target: of the pod, or of a
    /// ready pod of the Service. Nothing listens on this machine, so no
    /// other program can use the way in.
    pub async fn tunnel(&self, target: &Target, port: u16) -> Result<Tunnel, SessionError> {
        let action = format!("connect to {target}");
        let failed = |message: String| SessionError::Other { action: action.clone(), message };
        let opened = async {
            let (pod, pod_port) = resolve(&self.client, target, port).await?;
            let api: Api<Pod> = Api::namespaced(self.client.clone(), &target.namespace);
            let mut forwarder = api
                .portforward(&pod, &[pod_port])
                .await
                .map_err(|err| describe(&err, &format!("reach the pod {pod}")))?;
            let stream =
                forwarder.take_stream(pod_port).ok_or_else(|| format!("the pod {pod} gave no connection"))?;
            // The forwarder lives as long as the connection is used.
            self.runtime.spawn(async move {
                let _ = forwarder.join().await;
            });
            Ok::<_, String>(stream)
        };
        crate::session::bounded(&self.server, self.options.request_timeout, opened).await?.map_err(failed)
    }

    /// The Services of every namespace that carry these labels
    /// (`app=web,tier=a`).
    pub async fn services_labelled(&self, labels: &str) -> Result<Vec<FoundService>, SessionError> {
        let services: Api<Service> = Api::all(self.client.clone());
        let action = format!("look for the Services labelled {labels}");
        let listed = crate::session::bounded(
            &self.server,
            self.options.request_timeout,
            services.list(&ListParams::default().labels(labels)),
        )
        .await?
        .map_err(|err| crate::session::classify(err, &self.server, &action))?;
        Ok(listed
            .items
            .into_iter()
            .map(|service| FoundService {
                namespace: service.metadata.namespace.unwrap_or_default(),
                name: service.metadata.name.unwrap_or_default(),
                ports: service
                    .spec
                    .and_then(|spec| spec.ports)
                    .into_iter()
                    .flatten()
                    .filter_map(|port| Some((port.name.unwrap_or_default(), u16::try_from(port.port).ok()?)))
                    .collect(),
            })
            .collect())
    }
}

/// Why a local port could not be listened on, in words.
pub fn bind_problem(local: u16, err: &std::io::Error) -> String {
    match err.kind() {
        std::io::ErrorKind::AddrInUse => format!("the local port {local} is already in use"),
        std::io::ErrorKind::PermissionDenied => format!("this user may not listen on the local port {local}"),
        _ => format!("the local port {local} cannot be used: {err}"),
    }
}

/// The life of a forward: find the pod, carry to it for as long as it is
/// there, wait, and start over.
async fn carry(client: Client, target: Target, port: u16, listener: TcpListener, said: watch::Sender<Status>) {
    let mut backoff = Backoff::default();
    loop {
        let reason = match resolve(&client, &target, port).await {
            Ok((pod, pod_port)) => {
                said.send_replace(Status::Active { pod: pod.clone() });
                let since = tokio::time::Instant::now();
                let reason = serve(&client, &target, &pod, pod_port, &listener).await;
                backoff.served(since.elapsed());
                reason
            }
            Err(reason) => reason,
        };
        let wait = backoff.next_wait();
        said.send_replace(Status::Retrying { reason, attempt: backoff.attempt() });
        // Whoever connects while there is no pod is turned away at once.
        let sleep = tokio::time::sleep(wait);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => break,
                refused = listener.accept() => drop(refused),
            }
        }
    }
}

/// Carry connections to `pod` until it stops being the pod to carry to;
/// returns why.
async fn serve(client: &Client, target: &Target, pod: &str, pod_port: u16, listener: &TcpListener) -> String {
    let api: Api<Pod> = Api::namespaced(client.clone(), &target.namespace);
    let (broken, mut breaks) = mpsc::channel::<String>(1);
    let mut connections = JoinSet::new();
    let mut check = tokio::time::interval(CHECK_EVERY);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    check.tick().await;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((mut connection, _)) = accepted else { continue };
                let (api, name, broken) = (api.clone(), pod.to_string(), broken.clone());
                connections.spawn(async move {
                    let mut forwarder = match api.portforward(&name, &[pod_port]).await {
                        Ok(forwarder) => forwarder,
                        Err(err) => {
                            let _ = broken.try_send(describe(&err, &format!("reach the pod {name}")));
                            return;
                        }
                    };
                    let Some(mut upstream) = forwarder.take_stream(pod_port) else { return };
                    let _ = tokio::io::copy_bidirectional(&mut connection, &mut upstream).await;
                    drop(upstream);
                    let _ = forwarder.join().await;
                });
            }
            Some(reason) = breaks.recv() => return reason,
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
            _ = check.tick() => {
                match api.get_opt(pod).await {
                    Ok(None) => return format!("the pod {pod} is gone"),
                    Ok(Some(found)) => {
                        if let Some(reason) = unfit(&found, target.kind) {
                            return format!("the pod {pod} {reason}");
                        }
                    }
                    // The cluster did not answer: the pod may well be there.
                    Err(_) => {}
                }
            }
        }
    }
}

/// The pod to carry to and the port of it, or why there is none now.
async fn resolve(client: &Client, target: &Target, port: u16) -> Result<(String, u16), String> {
    let pods: Api<Pod> = Api::namespaced(client.clone(), &target.namespace);
    match target.kind {
        TargetKind::Pod => {
            let action = format!("read the pod {}", target.name);
            let pod = pods.get_opt(&target.name).await.map_err(|err| describe(&err, &action))?;
            let pod = pod.ok_or_else(|| format!("the pod {} is not there", target.name))?;
            match unfit(&pod, TargetKind::Pod) {
                Some(reason) => Err(format!("the pod {} {reason}", target.name)),
                None => Ok((target.name.clone(), port)),
            }
        }
        TargetKind::Service => {
            let services: Api<Service> = Api::namespaced(client.clone(), &target.namespace);
            let action = format!("read the Service {}", target.name);
            let service = services.get_opt(&target.name).await.map_err(|err| describe(&err, &action))?;
            let service = service.ok_or_else(|| format!("the Service {} is not there", target.name))?;
            let selector = selector(&service)
                .ok_or_else(|| format!("the Service {} has no selector, so no pod to forward to", target.name))?;
            let action = format!("list the pods of the Service {}", target.name);
            let found =
                pods.list(&ListParams::default().labels(&selector)).await.map_err(|err| describe(&err, &action))?;
            let pod = found
                .items
                .iter()
                .find(|pod| unfit(pod, TargetKind::Service).is_none())
                .ok_or_else(|| format!("no pod of the Service {} is ready", target.name))?;
            let name = pod.metadata.name.clone().unwrap_or_default();
            Ok((name, pod_port(&service, port, pod)?))
        }
    }
}

/// Why a pod cannot be carried to, as the end of "the pod web-0 ...";
/// `None` when it can. A pod asked for by name only has to run; one
/// chosen for a Service has to be ready as well, since another may be.
pub fn unfit(pod: &Pod, kind: TargetKind) -> Option<String> {
    if pod.metadata.deletion_timestamp.is_some() {
        return Some("is being deleted".to_string());
    }
    let status = pod.status.as_ref();
    let phase = status.and_then(|status| status.phase.as_deref()).unwrap_or("Unknown");
    if phase != "Running" {
        return Some(format!("is not running ({phase})"));
    }
    let ready = status
        .and_then(|status| status.conditions.as_ref())
        .is_some_and(|conditions| conditions.iter().any(|c| c.type_ == "Ready" && c.status == "True"));
    (kind == TargetKind::Service && !ready).then(|| "is not ready".to_string())
}

/// The label selector of a Service as the API takes it (`app=web,tier=a`);
/// `None` for a Service without one.
pub fn selector(service: &Service) -> Option<String> {
    let labels = service.spec.as_ref()?.selector.as_ref().filter(|labels| !labels.is_empty())?;
    Some(labels.iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join(","))
}

/// The port of `pod` that port `port` of the Service leads to: its
/// target port, looked up among the pod's declared ports when it is a
/// name.
pub fn pod_port(service: &Service, port: u16, pod: &Pod) -> Result<u16, String> {
    let name = service.metadata.name.as_deref().unwrap_or_default();
    let ports = service.spec.as_ref().and_then(|spec| spec.ports.as_ref());
    let found = ports
        .and_then(|ports| ports.iter().find(|p| p.port == i32::from(port)))
        .ok_or_else(|| format!("the Service {name} has no port {port}"))?;
    match &found.target_port {
        None => Ok(port),
        Some(IntOrString::Int(number)) => {
            u16::try_from(*number).map_err(|_| format!("the Service {name} leads to port {number}, which is no port"))
        }
        Some(IntOrString::String(named)) => {
            let containers = pod.spec.as_ref().map(|spec| spec.containers.as_slice()).unwrap_or_default();
            let declared = containers.iter().flat_map(|container| container.ports.iter().flatten());
            let number = declared.into_iter().find(|p| p.name.as_deref() == Some(named)).map(|p| p.container_port);
            let pod = pod.metadata.name.as_deref().unwrap_or_default();
            number
                .and_then(|number| u16::try_from(number).ok())
                .ok_or_else(|| format!("the pod {pod} has no port named {named}"))
        }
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

/// The ports of a Service, in the shape of [`container_ports`] with no
/// container: `("", name, port, protocol)`.
pub fn service_ports(service: &kube::api::DynamicObject) -> Vec<(String, String, u16, String)> {
    let ports = service.data.pointer("/spec/ports").and_then(serde_json::Value::as_array);
    ports
        .into_iter()
        .flatten()
        .filter_map(|port| {
            let number = u16::try_from(port["port"].as_u64()?).ok()?;
            let name = port["name"].as_str().unwrap_or_default().to_string();
            let protocol = port["protocol"].as_str().unwrap_or("TCP").to_string();
            Some((String::new(), name, number, protocol))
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
        let target = Target::pod("shop", "web");
        let forward = Forward::idle(target.clone(), 8080, 41234);
        assert_eq!((forward.address().as_str(), forward.port()), ("localhost:41234", 8080));
        assert_eq!(forward.status(), Status::Active { pod: "web".to_string() });
        assert!(forward == forward.clone() && forward != Forward::idle(target, 8080, 41234));
    }

    #[test]
    fn the_ports_of_a_service_are_listed() {
        let service: kube::api::DynamicObject = serde_json::from_value(serde_json::json!({
            "metadata": {"name": "web"},
            "spec": {"ports": [{"port": 443, "name": "https", "targetPort": "tls"}, {"port": 53, "protocol": "UDP"}]},
        }))
        .unwrap();
        assert_eq!(
            service_ports(&service),
            [
                (String::new(), "https".to_string(), 443, "TCP".to_string()),
                (String::new(), String::new(), 53, "UDP".to_string()),
            ]
        );
    }

    #[test]
    fn the_scheme_follows_the_port_and_its_name() {
        assert_eq!(default_scheme(80, ""), Scheme::Http);
        assert_eq!(default_scheme(8080, "http"), Scheme::Http);
        assert_eq!(default_scheme(3000, "web"), Scheme::Http);
        assert_eq!(default_scheme(443, ""), Scheme::Https);
        assert_eq!(default_scheme(8443, "admin"), Scheme::Https);
        assert_eq!(default_scheme(6443, ""), Scheme::Https);
        assert_eq!(default_scheme(9000, "https"), Scheme::Https);
        assert_eq!(default_scheme(9000, "HTTPS-metrics"), Scheme::Https);
        // 4430 and 1443x are not "ends in 443".
        assert_eq!(default_scheme(4430, ""), Scheme::Http);
        assert_eq!(Scheme::Https.url(8443), "https://localhost:8443");
        assert_eq!(Scheme::Http.url(41234), "http://localhost:41234");
        // A new saved forward takes the scheme its port suggests.
        let saved = SavedForward::new(Target::service("shop", "web"), 443, "");
        assert_eq!((saved.scheme, saved.local, saved.autostart), (Scheme::Https, None, true));
    }

    #[test]
    fn the_wait_doubles_up_to_a_limit_and_starts_over_after_a_steady_run() {
        let mut backoff = Backoff::default();
        let waits: Vec<u64> = (0..7).map(|_| backoff.next_wait().as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30]);
        assert_eq!(backoff.attempt(), 7);
        // A pod that was lost again at once is the same problem: the
        // wait stays long.
        backoff.served(Duration::from_secs(2));
        assert_eq!(backoff.next_wait().as_secs(), 30);
        // One that carried for a while starts over.
        backoff.served(Backoff::STEADY);
        assert_eq!((backoff.attempt(), backoff.next_wait().as_secs()), (0, 1));
        // Many tries never overflow.
        let mut long = Backoff::default();
        for _ in 0..100 {
            assert!(long.next_wait() <= Backoff::LONGEST);
        }
    }

    fn pod(value: serde_json::Value) -> Pod {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_pod_is_carried_to_when_it_runs_and_for_a_service_when_it_is_ready() {
        let running = pod(serde_json::json!({"metadata": {"name": "web-0"}, "status": {"phase": "Running"}}));
        let ready = pod(serde_json::json!({
            "metadata": {"name": "web-0"},
            "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}]},
        }));
        let pending = pod(serde_json::json!({"metadata": {"name": "web-0"}, "status": {"phase": "Pending"}}));
        let leaving = pod(serde_json::json!({
            "metadata": {"name": "web-0", "deletionTimestamp": "2026-12-20T10:00:00Z"},
            "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}]},
        }));
        assert_eq!(unfit(&running, TargetKind::Pod), None);
        assert_eq!(unfit(&running, TargetKind::Service).as_deref(), Some("is not ready"));
        assert_eq!(unfit(&ready, TargetKind::Service), None);
        assert_eq!(unfit(&pending, TargetKind::Pod).as_deref(), Some("is not running (Pending)"));
        assert_eq!(unfit(&leaving, TargetKind::Service).as_deref(), Some("is being deleted"));
    }

    #[test]
    fn a_service_port_leads_to_a_port_of_the_pod() {
        let service: Service = serde_json::from_value(serde_json::json!({
            "metadata": {"name": "web"},
            "spec": {
                "selector": {"app": "web", "tier": "front"},
                "ports": [
                    {"port": 80, "targetPort": 8080},
                    {"port": 443, "targetPort": "tls"},
                    {"port": 9090},
                    {"port": 81, "targetPort": "nowhere"},
                ],
            },
        }))
        .unwrap();
        let pod = pod(serde_json::json!({
            "metadata": {"name": "web-0"},
            "spec": {"containers": [{"name": "main", "ports": [{"containerPort": 8443, "name": "tls"}]}]},
        }));
        assert_eq!(selector(&service).as_deref(), Some("app=web,tier=front"));
        assert_eq!(pod_port(&service, 80, &pod), Ok(8080));
        assert_eq!(pod_port(&service, 443, &pod), Ok(8443));
        assert_eq!(pod_port(&service, 9090, &pod), Ok(9090));
        assert_eq!(pod_port(&service, 81, &pod), Err("the pod web-0 has no port named nowhere".to_string()));
        assert_eq!(pod_port(&service, 1234, &pod), Err("the Service web has no port 1234".to_string()));
        let headless: Service =
            serde_json::from_value(serde_json::json!({"metadata": {"name": "ext"}, "spec": {}})).unwrap();
        assert_eq!(selector(&headless), None);
    }

    #[test]
    fn a_taken_local_port_is_said_plainly() {
        let taken = std::io::Error::from(std::io::ErrorKind::AddrInUse);
        assert_eq!(bind_problem(8080, &taken), "the local port 8080 is already in use");
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(bind_problem(80, &denied), "this user may not listen on the local port 80");
    }

    #[test]
    fn targets_are_written_as_kubectl_would() {
        assert_eq!(Target::pod("shop", "web-0").to_string(), "shop/web-0");
        assert_eq!(Target::service("shop", "web").to_string(), "svc/shop/web");
        let key = ObjKey::new(Some("shop"), "web");
        assert_eq!(Target::of("Service", &key), Some(Target::service("shop", "web")));
        assert_eq!(Target::of("Deployment", &key), None);
        assert_eq!(Target::service("shop", "web").key(), key);
    }
}
