//! The state of a cluster, worked out from its objects: how full the
//! nodes are, what is wrong right now, and what uses the most.
//!
//! Everything here is a function of objects the store already holds and
//! of the readings of metrics-server; nothing talks to the cluster.

use std::collections::{BTreeSet, HashMap, VecDeque};

use kube::api::DynamicObject;
use serde_json::Value;

use crate::metrics::{Metrics, Usage};
use crate::object::{ObjKey, parse_time};
use crate::quantity::{cpu_at, memory_at};
use crate::view::{CellValue, Level, event_count, event_last_seen, pod_status};

/// CPU, memory and pods of a node, or of the whole cluster: what can be
/// allocated, what the pods ask for and may use, and what is in use.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Capacity {
    /// The node's name; empty for the cluster.
    pub name: String,
    pub ready: bool,
    pub cordoned: bool,
    /// What pods can be given: the node's `allocatable`.
    pub allocatable: Usage,
    pub requests: Usage,
    pub limits: Usage,
    /// From metrics-server; `None` without it.
    pub usage: Option<Usage>,
    pub pods: usize,
    pub pod_limit: usize,
}

fn list<'a>(value: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    value.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

fn text<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or_default()
}

/// Whether a pod still holds what it asked for: it has not finished.
fn holds_resources(pod: &DynamicObject) -> bool {
    !matches!(text(&pod.data, "/status/phase"), "Succeeded" | "Failed")
}

/// What the containers of a pod ask for and may use at most.
pub fn pod_resources(pod: &DynamicObject) -> (Usage, Usage) {
    let (mut requests, mut limits) = (Usage::default(), Usage::default());
    for container in list(&pod.data, "/spec/containers") {
        requests += Usage {
            cpu: cpu_at(container, "/resources/requests/cpu"),
            memory: memory_at(container, "/resources/requests/memory"),
        };
        limits += Usage {
            cpu: cpu_at(container, "/resources/limits/cpu"),
            memory: memory_at(container, "/resources/limits/memory"),
        };
    }
    (requests, limits)
}

/// The capacity of every node, by name, with what the pods on it ask for.
pub fn node_capacities<'a>(
    nodes: impl Iterator<Item = &'a DynamicObject>,
    pods: impl Iterator<Item = &'a DynamicObject>,
    metrics: Option<&Metrics>,
) -> Vec<Capacity> {
    let mut found: Vec<Capacity> = nodes
        .map(|node| {
            let name = node.metadata.name.clone().unwrap_or_default();
            let ready = list(&node.data, "/status/conditions").any(|c| c["type"] == "Ready" && c["status"] == "True");
            Capacity {
                ready,
                cordoned: node.data.pointer("/spec/unschedulable") == Some(&Value::Bool(true)),
                allocatable: Usage {
                    cpu: cpu_at(&node.data, "/status/allocatable/cpu"),
                    memory: memory_at(&node.data, "/status/allocatable/memory"),
                },
                pod_limit: text(&node.data, "/status/allocatable/pods").parse().unwrap_or(0),
                usage: metrics.and_then(|metrics| metrics.nodes.get(&name).copied()),
                name,
                ..Capacity::default()
            }
        })
        .collect();
    let index: HashMap<String, usize> = found.iter().enumerate().map(|(at, node)| (node.name.clone(), at)).collect();
    for pod in pods.filter(|pod| holds_resources(pod)) {
        let Some(&at) = index.get(text(&pod.data, "/spec/nodeName")) else { continue };
        let (requests, limits) = pod_resources(pod);
        found[at].requests += requests;
        found[at].limits += limits;
        found[at].pods += 1;
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The nodes added up. Usage is known only when it is for every node.
pub fn cluster_capacity(nodes: &[Capacity]) -> Capacity {
    let mut total = Capacity { ready: nodes.iter().all(|node| node.ready), ..Capacity::default() };
    let mut usage = Some(Usage::default());
    for node in nodes {
        total.allocatable += node.allocatable;
        total.requests += node.requests;
        total.limits += node.limits;
        total.pods += node.pods;
        total.pod_limit += node.pod_limit;
        usage = match (usage, node.usage) {
            (Some(mut sum), Some(used)) => {
                sum += used;
                Some(sum)
            }
            _ => None,
        };
    }
    total.usage = usage.filter(|_| !nodes.is_empty());
    total
}

/// What kind of trouble a problem is, in the order the page lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Trouble {
    OomKilled,
    CrashLoop,
    ImagePull,
    Pending,
    BelowDesired,
    Warning,
}

impl Trouble {
    pub fn title(self) -> &'static str {
        match self {
            Trouble::OomKilled => "OOM-killed",
            Trouble::CrashLoop => "Crash-looping",
            Trouble::ImagePull => "Cannot pull image",
            Trouble::Pending => "Pending",
            Trouble::BelowDesired => "Below desired replicas",
            Trouble::Warning => "Warning events",
        }
    }
}

/// Something that is wrong now, about one object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub trouble: Trouble,
    /// The API group and kind of the object, and the object.
    pub group: String,
    pub kind: String,
    pub key: ObjKey,
    /// What is wrong, in a line: the container and its numbers, the
    /// replicas, the event's message.
    pub detail: String,
    /// When it happened or was last seen, in Unix seconds.
    pub since: Option<i64>,
}

/// Whether what is in `namespace` is among the namespaces chosen for the
/// cluster. None chosen means all of them, and what has no namespace, a
/// node for one, is always among them.
pub fn in_namespaces(chosen: &BTreeSet<String>, namespace: Option<&str>) -> bool {
    chosen.is_empty() || namespace.is_none_or(|namespace| chosen.contains(namespace))
}

/// Whether a pod is pending: it was not scheduled, or none of its
/// containers was started. That is a state of its own, not a failure: the
/// pod may only be waiting for room.
pub fn pod_pending(pod: &DynamicObject) -> bool {
    text(&pod.data, "/status/phase") == "Pending"
        && matches!(pod_status(pod), CellValue::Status { label, level: Level::Progress } if label == "Pending")
}

/// Whether a pod is failing: its status is an error (`CrashLoopBackOff`,
/// `ImagePullBackOff`, `Error` and the like). A pod that is pending is
/// not ([`pod_pending`]), and OOM kills are counted on their own.
pub fn pod_failing(pod: &DynamicObject) -> bool {
    matches!(pod_status(pod), CellValue::Status { level: Level::Error, .. })
}

/// The problems of the pods: OOM kills, crash loops, images that cannot
/// be pulled, pods that stay pending. `metrics` adds what an OOM-killed
/// container uses now.
pub fn pod_problems<'a>(pods: impl Iterator<Item = &'a DynamicObject>, metrics: Option<&Metrics>) -> Vec<Problem> {
    let mut found = Vec::new();
    for pod in pods {
        let key = ObjKey::of(pod);
        let problem = |trouble, detail: String, since| Problem {
            trouble,
            group: String::new(),
            kind: "Pod".to_string(),
            key: key.clone(),
            detail,
            since,
        };
        let statuses =
            list(&pod.data, "/status/initContainerStatuses").chain(list(&pod.data, "/status/containerStatuses"));
        for status in statuses {
            let name = text(status, "/name");
            let restarts = status["restartCount"].as_i64().unwrap_or(0);
            let killed = ["/lastState/terminated", "/state/terminated"]
                .iter()
                .filter_map(|pointer| status.pointer(pointer))
                .find(|terminated| terminated["reason"] == "OOMKilled");
            if let Some(terminated) = killed {
                let spec = list(&pod.data, "/spec/containers")
                    .chain(list(&pod.data, "/spec/initContainers"))
                    .find(|container| container["name"] == name);
                let limit = spec.map_or(0, |container| memory_at(container, "/resources/limits/memory"));
                let used = metrics
                    .and_then(|metrics| metrics.containers.get(&key))
                    .and_then(|containers| containers.iter().find(|(container, _)| container == name))
                    .map(|(_, usage)| usage.memory);
                let mut detail = format!("{name}: ");
                detail.push_str(&match limit {
                    0 => "no memory limit".to_string(),
                    limit => format!("limit {}", crate::quantity::memory_text(limit)),
                });
                if let Some(used) = used {
                    detail.push_str(&format!(", now {}", crate::quantity::memory_text(used)));
                }
                detail.push_str(&format!(", {restarts} restarts"));
                let since = terminated["finishedAt"].as_str().and_then(parse_time);
                found.push(problem(Trouble::OomKilled, detail, since));
            }
            match text(status, "/state/waiting/reason") {
                "CrashLoopBackOff" => {
                    found.push(problem(Trouble::CrashLoop, format!("{name}: {restarts} restarts"), None))
                }
                reason @ ("ImagePullBackOff" | "ErrImagePull" | "InvalidImageName") => {
                    found.push(problem(Trouble::ImagePull, format!("{name}: {reason}"), None))
                }
                _ => {}
            }
        }
        if pod_pending(pod) {
            let since = pod.metadata.creation_timestamp.as_ref().map(|time| time.0.as_second());
            found.push(problem(Trouble::Pending, "not scheduled or not started".to_string(), since));
        }
    }
    found
}

/// Workloads with fewer ready pods than they want.
pub fn workload_problems<'a>(
    group: &str,
    kind: &str,
    workloads: impl Iterator<Item = &'a DynamicObject>,
) -> Vec<Problem> {
    let count =
        |object: &DynamicObject, pointer: &str| object.data.pointer(pointer).and_then(Value::as_i64).unwrap_or(0);
    workloads
        .filter_map(|workload| {
            let (ready, desired) = match kind {
                "DaemonSet" => {
                    (count(workload, "/status/numberReady"), count(workload, "/status/desiredNumberScheduled"))
                }
                _ => (
                    count(workload, "/status/readyReplicas"),
                    workload.data.pointer("/spec/replicas").and_then(Value::as_i64).unwrap_or(1),
                ),
            };
            (ready < desired).then(|| Problem {
                trouble: Trouble::BelowDesired,
                group: group.to_string(),
                kind: kind.to_string(),
                key: ObjKey::of(workload),
                detail: format!("{ready} of {desired} ready"),
                since: None,
            })
        })
        .collect()
}

/// The warning events of the last hour, the latest first, at most `most`.
pub fn event_problems<'a>(events: impl Iterator<Item = &'a DynamicObject>, now: i64, most: usize) -> Vec<Problem> {
    let mut found: Vec<Problem> = events
        .filter(|event| text(&event.data, "/type") == "Warning")
        .filter_map(|event| {
            let since = event_last_seen(event)?;
            let about = if event.data.get("regarding").is_some() { "/regarding" } else { "/involvedObject" };
            let field = |name: &str| text(&event.data, &format!("{about}/{name}")).to_string();
            let api_version = field("apiVersion");
            let group = api_version.rsplit_once('/').map_or("", |(group, _)| group).to_string();
            let message = match text(&event.data, "/message") {
                "" => text(&event.data, "/note"),
                message => message,
            };
            let times = match event_count(event) {
                i64::MIN..=1 => String::new(),
                count => format!(" (\u{d7}{count})"),
            };
            let namespace = Some(field("namespace")).filter(|namespace| !namespace.is_empty());
            (now - since <= 3600).then(|| Problem {
                trouble: Trouble::Warning,
                group,
                kind: field("kind"),
                key: ObjKey::new(namespace.as_deref(), &field("name")),
                detail: format!(
                    "{}: {}{times}",
                    text(&event.data, "/reason"),
                    message.lines().next().unwrap_or_default()
                ),
                since: Some(since),
            })
        })
        .collect();
    found.sort_by_key(|problem| std::cmp::Reverse(problem.since));
    found.truncate(most);
    found
}

/// How the pods of a cluster stand, by level, and how many were OOM-killed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PodCounts {
    pub total: usize,
    pub ok: usize,
    pub progress: usize,
    pub warning: usize,
    pub error: usize,
    pub done: usize,
    pub oom: usize,
    /// The pods that are failing ([`pod_failing`]): those in error.
    pub failing: usize,
    /// The pods that are pending ([`pod_pending`]): not scheduled, or
    /// not started.
    pub pending: usize,
}

pub fn pod_counts<'a>(pods: impl Iterator<Item = &'a DynamicObject>) -> PodCounts {
    let mut counts = PodCounts::default();
    for pod in pods {
        counts.total += 1;
        if crate::relation::oom_killed(pod) {
            counts.oom += 1;
        }
        if pod_failing(pod) {
            counts.failing += 1;
        }
        if pod_pending(pod) {
            counts.pending += 1;
        }
        match pod_status(pod) {
            CellValue::Status { level: Level::Ok, .. } => counts.ok += 1,
            CellValue::Status { level: Level::Progress, .. } => counts.progress += 1,
            CellValue::Status { level: Level::Warning | Level::Unknown, .. } => counts.warning += 1,
            CellValue::Status { level: Level::Error, .. } => counts.error += 1,
            _ => counts.done += 1,
        }
    }
    counts
}

/// How a cluster is doing, in the few figures that tell one cluster from
/// another at a glance: its nodes, the pods that fail, the OOM kills and
/// how full it is. The cluster page and the fleet page read the same.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Health {
    pub nodes: usize,
    /// Nodes whose `Ready` condition is not true.
    pub not_ready: usize,
    /// Nodes that take no new pods.
    pub cordoned: usize,
    /// The pods, of the namespaces the caller counted.
    pub pods: PodCounts,
    /// The nodes added up.
    pub capacity: Capacity,
}

impl Health {
    /// From the capacity of every node ([`node_capacities`]) and the
    /// count of the pods ([`pod_counts`]).
    pub fn of(nodes: &[Capacity], pods: PodCounts) -> Self {
        Self {
            nodes: nodes.len(),
            not_ready: nodes.iter().filter(|node| !node.ready).count(),
            cordoned: nodes.iter().filter(|node| node.cordoned).count(),
            pods,
            capacity: cluster_capacity(nodes),
        }
    }

    pub fn ready(&self) -> usize {
        self.nodes - self.not_ready
    }

    /// How much is wrong: the nodes that are not ready, the pods that
    /// fail and the pods that were OOM-killed. Nothing wrong is 0. Pods
    /// that are pending are not counted: they are said, not a failure.
    pub fn troubles(&self) -> usize {
        self.not_ready + self.pods.failing + self.pods.oom
    }
}

/// A pod as a cell of the pod honeycomb: what it is, what it belongs to
/// and how it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodCell {
    pub key: ObjKey,
    /// The workload that owns the pod, as its API group, kind and key; the
    /// pod itself when nothing owns it.
    pub workload: (String, String, ObjKey),
    pub level: Level,
    /// The pod's status in the words of its list: `Running`,
    /// `CrashLoopBackOff`.
    pub state: String,
    /// A container of the pod was OOM-killed.
    pub oom: bool,
}

/// The API group of the kinds that own pods; empty for the others, the
/// core group among them.
fn workload_group(kind: &str) -> &'static str {
    match kind {
        "Deployment" | "StatefulSet" | "DaemonSet" | "ReplicaSet" => "apps",
        "Job" | "CronJob" => "batch",
        _ => "",
    }
}

/// The pods as cells of the honeycomb, ordered by namespace, then by
/// workload, so the pods of one workload sit together. `owner_of_set` is
/// what [`set_owners`] gives; without it a Deployment's pods are grouped
/// by their ReplicaSet.
pub fn pod_cells<'a>(
    pods: impl Iterator<Item = &'a DynamicObject>,
    owner_of_set: &HashMap<ObjKey, (String, String)>,
) -> Vec<PodCell> {
    let mut cells: Vec<PodCell> = pods
        .map(|pod| {
            let (kind, key) = workload_of(pod, owner_of_set);
            let (level, state) = match pod_status(pod) {
                CellValue::Status { label, level } => (level, label),
                _ => (Level::Unknown, "Unknown".to_string()),
            };
            PodCell {
                key: ObjKey::of(pod),
                workload: (workload_group(&kind).to_string(), kind, key),
                level,
                state,
                oom: crate::relation::oom_killed(pod),
            }
        })
        .collect();
    cells.sort_by(|a, b| {
        let by =
            |cell: &'_ PodCell| (cell.key.namespace.clone(), cell.workload.2.name.clone(), cell.workload.1.clone());
        by(a).cmp(&by(b)).then_with(|| a.key.name.cmp(&b.key.name))
    });
    cells
}

/// Something that uses CPU and memory: a pod, a workload or a namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consumer {
    /// The kind of thing: `Pod`, `Deployment`, `Namespace`...
    pub kind: String,
    pub key: ObjKey,
    pub usage: Usage,
}

/// What a pod belongs to: the workload that owns it, through its
/// ReplicaSet when it has one, or the pod itself. `owner_of_set` gives the
/// owner of a ReplicaSet by namespace and name, as `(kind, name)`.
fn workload_of(pod: &DynamicObject, owner_of_set: &HashMap<ObjKey, (String, String)>) -> (String, ObjKey) {
    let namespace = pod.metadata.namespace.as_deref();
    match pod.metadata.owner_references.iter().flatten().next() {
        Some(owner) if owner.kind == "ReplicaSet" => match owner_of_set.get(&ObjKey::new(namespace, &owner.name)) {
            Some((kind, name)) => (kind.clone(), ObjKey::new(namespace, name)),
            None => ("ReplicaSet".to_string(), ObjKey::new(namespace, &owner.name)),
        },
        Some(owner) => (owner.kind.clone(), ObjKey::new(namespace, &owner.name)),
        None => ("Pod".to_string(), ObjKey::of(pod)),
    }
}

/// The owner of each ReplicaSet, for [`top_consumers`].
pub fn set_owners<'a>(sets: impl Iterator<Item = &'a DynamicObject>) -> HashMap<ObjKey, (String, String)> {
    sets.filter_map(|set| {
        let owner = set.metadata.owner_references.iter().flatten().next()?;
        Some((ObjKey::of(set), (owner.kind.clone(), owner.name.clone())))
    })
    .collect()
}

/// The pods, the workloads and the namespaces that use the most, each
/// list ranked by `by` and cut to `most`.
pub fn top_consumers<'a>(
    pods: impl Iterator<Item = &'a DynamicObject>,
    metrics: &Metrics,
    owner_of_set: &HashMap<ObjKey, (String, String)>,
    by: impl Fn(&Usage) -> i64,
    most: usize,
) -> [Vec<Consumer>; 3] {
    let mut by_pod = Vec::new();
    let mut by_workload: HashMap<(String, ObjKey), Usage> = HashMap::new();
    let mut by_namespace: HashMap<String, Usage> = HashMap::new();
    for pod in pods {
        let key = ObjKey::of(pod);
        let Some(usage) = metrics.pods.get(&key).copied() else { continue };
        *by_workload.entry(workload_of(pod, owner_of_set)).or_default() += usage;
        if let Some(namespace) = &key.namespace {
            *by_namespace.entry(namespace.clone()).or_default() += usage;
        }
        by_pod.push(Consumer { kind: "Pod".to_string(), key, usage });
    }
    let rank = |mut consumers: Vec<Consumer>| {
        consumers.sort_by(|a, b| by(&b.usage).cmp(&by(&a.usage)).then_with(|| a.key.cmp(&b.key)));
        consumers.truncate(most);
        consumers
    };
    let workloads = by_workload.into_iter().map(|((kind, key), usage)| Consumer { kind, key, usage }).collect();
    let namespaces = by_namespace
        .into_iter()
        .map(|(name, usage)| Consumer { kind: "Namespace".to_string(), key: ObjKey::new(None, &name), usage })
        .collect();
    [rank(by_pod), rank(workloads), rank(namespaces)]
}

/// What the cluster used over the time the app has been open: one sample
/// per reading of metrics-server, the oldest dropped after [`History::KEPT`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct History {
    samples: VecDeque<(i64, Usage)>,
}

impl History {
    /// An hour of readings taken every fifteen seconds.
    pub const KEPT: usize = 240;

    /// Add a reading taken at `time` (Unix seconds).
    pub fn push(&mut self, time: i64, usage: Usage) {
        if self.samples.len() == Self::KEPT {
            self.samples.pop_front();
        }
        self.samples.push_back((time, usage));
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// The readings of CPU in millicores, oldest first.
    pub fn cpu(&self) -> Vec<f32> {
        self.samples.iter().map(|(_, usage)| usage.cpu as f32).collect()
    }

    /// The readings of memory in bytes, oldest first.
    pub fn memory(&self) -> Vec<f32> {
        self.samples.iter().map(|(_, usage)| usage.memory as f32).collect()
    }

    /// How long the readings span, in seconds.
    pub fn span(&self) -> i64 {
        match (self.samples.front(), self.samples.back()) {
            (Some((first, _)), Some((last, _))) => last - first,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(value: Value) -> DynamicObject {
        serde_json::from_value(value).unwrap()
    }

    fn node(name: &str, cpu: &str, memory: &str) -> DynamicObject {
        object(json!({"metadata": {"name": name}, "status": {
            "allocatable": {"cpu": cpu, "memory": memory, "pods": "110"},
            "conditions": [{"type": "Ready", "status": "True"}]}}))
    }

    fn pod(name: &str, node: &str, owner: Option<(&str, &str)>, status: Value) -> DynamicObject {
        let owners: Vec<Value> = owner
            .iter()
            .map(|(kind, name)| json!({"apiVersion": "apps/v1", "kind": kind, "name": name, "uid": "u"}))
            .collect();
        object(json!({
            "metadata": {"name": name, "namespace": "shop", "ownerReferences": owners,
                "creationTimestamp": "2026-12-01T00:00:00Z"},
            "spec": {"nodeName": node, "containers": [{"name": "main", "resources": {
                "requests": {"cpu": "250m", "memory": "256Mi"}, "limits": {"cpu": "1", "memory": "512Mi"}}}]},
            "status": status,
        }))
    }

    fn running() -> Value {
        json!({"phase": "Running", "containerStatuses": [{"name": "main", "ready": true, "state": {"running": {}}}]})
    }

    #[test]
    fn capacity_adds_up_what_pods_ask_for_per_node_and_cluster() {
        let nodes = [node("a", "4", "8Gi"), node("b", "2", "4Gi")];
        let pods = [
            pod("web-1", "a", None, running()),
            pod("web-2", "a", None, running()),
            pod("job-1", "b", None, json!({"phase": "Succeeded"})),
            pod("api-1", "b", None, running()),
        ];
        let mut metrics = Metrics::default();
        metrics.nodes.insert("a".into(), Usage { cpu: 1200, memory: 3 << 30 });
        let capacities = node_capacities(nodes.iter(), pods.iter(), Some(&metrics));
        let a = &capacities[0];
        assert_eq!((a.name.as_str(), a.ready, a.pods, a.pod_limit), ("a", true, 2, 110));
        assert_eq!(a.allocatable, Usage { cpu: 4000, memory: 8 << 30 });
        assert_eq!(a.requests, Usage { cpu: 500, memory: 512 << 20 });
        assert_eq!(a.limits, Usage { cpu: 2000, memory: 1 << 30 });
        assert_eq!(a.usage, Some(Usage { cpu: 1200, memory: 3 << 30 }));
        // A pod that finished holds nothing; a node without a reading has no usage.
        assert_eq!((capacities[1].pods, capacities[1].usage), (1, None));
        let cluster = cluster_capacity(&capacities);
        assert_eq!(
            (cluster.allocatable.cpu, cluster.requests.cpu, cluster.pods, cluster.pod_limit),
            (6000, 750, 3, 220)
        );
        assert_eq!(cluster.usage, None, "usage is not known for every node");
        metrics.nodes.insert("b".into(), Usage { cpu: 300, memory: 1 << 30 });
        let capacities = node_capacities(nodes.iter(), pods.iter(), Some(&metrics));
        assert_eq!(cluster_capacity(&capacities).usage, Some(Usage { cpu: 1500, memory: 4 << 30 }));
    }

    #[test]
    fn problems_are_found_with_oom_kills_first() {
        let killed = json!({"phase": "Running", "containerStatuses": [{"name": "main", "ready": false, "restartCount": 7,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}},
            "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137, "finishedAt": "2026-12-19T10:00:00Z"}}}]});
        let pulling = json!({"phase": "Pending", "containerStatuses": [
            {"name": "main", "ready": false, "state": {"waiting": {"reason": "ImagePullBackOff"}}}]});
        let pods = [
            pod("ok", "a", None, running()),
            pod("stuck", "", None, json!({"phase": "Pending"})),
            pod("pull", "a", None, pulling),
            pod("oom", "a", None, killed),
        ];
        let mut metrics = Metrics::default();
        metrics
            .containers
            .insert(ObjKey::new(Some("shop"), "oom"), vec![("main".into(), Usage { cpu: 10, memory: 400 << 20 })]);
        let mut problems = pod_problems(pods.iter(), Some(&metrics));
        problems.sort_by_key(|problem| problem.trouble);
        let seen: Vec<(Trouble, &str)> = problems.iter().map(|p| (p.trouble, p.key.name.as_str())).collect();
        assert_eq!(
            seen,
            [
                (Trouble::OomKilled, "oom"),
                (Trouble::CrashLoop, "oom"),
                (Trouble::ImagePull, "pull"),
                (Trouble::Pending, "stuck")
            ]
        );
        assert_eq!(problems[0].detail, "main: limit 512 Mi, now 400 Mi, 7 restarts");
        assert_eq!(problems[0].since, parse_time("2026-12-19T10:00:00Z"));

        let web = object(json!({"metadata": {"name": "web", "namespace": "shop"}, "spec": {"replicas": 3},
            "status": {"readyReplicas": 1}}));
        let fine = object(json!({"metadata": {"name": "api", "namespace": "shop"}, "spec": {"replicas": 2},
            "status": {"readyReplicas": 2}}));
        let below = workload_problems("apps", "Deployment", [&web, &fine].into_iter());
        assert_eq!(below.len(), 1);
        assert_eq!((below[0].key.name.as_str(), below[0].detail.as_str()), ("web", "1 of 3 ready"));

        let now = parse_time("2026-12-19T12:00:00Z").unwrap();
        let event = |name: &str, kind: &str, at: &str| {
            object(json!({"metadata": {"name": name, "namespace": "shop"}, "type": kind, "reason": "BackOff",
                "message": "Back-off restarting failed container\nmore", "count": 4, "lastTimestamp": at,
                "involvedObject": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "web", "namespace": "shop"}}))
        };
        let events = [
            event("old", "Warning", "2026-12-19T09:00:00Z"),
            event("new", "Warning", "2026-12-19T11:59:00Z"),
            event("normal", "Normal", "2026-12-19T11:59:30Z"),
        ];
        let warnings = event_problems(events.iter(), now, 20);
        assert_eq!(warnings.len(), 1, "only warnings of the last hour");
        assert_eq!(warnings[0].detail, "BackOff: Back-off restarting failed container (\u{d7}4)");
        assert_eq!((warnings[0].group.as_str(), warnings[0].kind.as_str()), ("apps", "Deployment"));

        let counts = pod_counts(pods.iter());
        assert_eq!((counts.total, counts.ok, counts.progress, counts.error, counts.oom), (4, 1, 1, 2, 1));
        // Failing: the two in error. The one that is pending is on its own.
        assert_eq!((counts.failing, counts.pending), (2, 1));
    }

    #[test]
    fn a_pod_fails_when_it_is_in_error_and_pending_is_a_state_of_its_own() {
        let waiting = |reason: &str| {
            json!({"phase": "Pending", "containerStatuses": [
                {"name": "main", "ready": false, "state": {"waiting": {"reason": reason}}}]})
        };
        let died = json!({"phase": "Failed", "containerStatuses": [
            {"name": "main", "ready": false, "state": {"terminated": {"reason": "Error", "exitCode": 1}}}]});
        let failing = |status: Value| pod_failing(&pod("p", "a", None, status));
        assert!(failing(waiting("CrashLoopBackOff")));
        assert!(failing(waiting("ImagePullBackOff")));
        assert!(failing(waiting("ErrImagePull")));
        assert!(failing(died));
        // Not scheduled: pending, which is not failing.
        let late = pod("p", "a", None, json!({"phase": "Pending"}));
        assert!(pod_pending(&late) && !pod_failing(&late));
        assert!(!pod_pending(&pod("p", "a", None, waiting("ContainerCreating"))), "started: on its way");
        assert!(!pod_pending(&pod("p", "a", None, waiting("ImagePullBackOff"))), "failing, not pending");
        // On its way, running or finished: not failing.
        assert!(!failing(waiting("ContainerCreating")));
        assert!(!failing(running()));
        assert!(!failing(json!({"phase": "Succeeded"})));
        // Killed for memory and running again: an OOM kill, not a failure.
        let recovered = json!({"phase": "Running", "containerStatuses": [{"name": "main", "ready": true,
            "state": {"running": {}}, "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}}]});
        let counts = pod_counts(std::iter::once(&pod("p", "a", None, recovered)));
        assert_eq!((counts.failing, counts.oom), (0, 1));
    }

    #[test]
    fn health_counts_what_is_wrong_in_a_cluster() {
        let mut down = node("b", "2", "4Gi");
        down.data["status"]["conditions"] = json!([{"type": "Ready", "status": "False"}]);
        let mut cordoned = node("c", "2", "4Gi");
        cordoned.data["spec"] = json!({"unschedulable": true});
        let nodes = [node("a", "4", "8Gi"), down, cordoned];
        let killed = json!({"phase": "Running", "containerStatuses": [{"name": "main", "ready": false,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}},
            "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}}]});
        let pods = [
            pod("ok", "a", None, running()),
            pod("oom", "a", None, killed),
            pod("late", "", None, json!({"phase": "Pending"})),
        ];
        let capacities = node_capacities(nodes.iter(), pods.iter(), None);
        let health = Health::of(&capacities, pod_counts(pods.iter()));
        assert_eq!((health.nodes, health.ready(), health.not_ready, health.cordoned), (3, 2, 1, 1));
        assert_eq!((health.pods.failing, health.pods.oom, health.pods.pending), (1, 1, 1));
        assert_eq!(health.troubles(), 3, "the pending pod is not a trouble");
        assert_eq!((health.capacity.allocatable.cpu, health.capacity.requests.cpu), (8000, 500));
        assert_eq!(health.capacity.usage, None, "no metrics were read");
        // Nothing wrong, and nothing at all.
        let fine = Health::of(&capacities[..1], pod_counts(pods[..1].iter()));
        assert_eq!((fine.troubles(), Health::default().troubles()), (0, 0));
    }

    #[test]
    fn the_top_consumers_are_pods_workloads_and_namespaces() {
        let pods = [
            pod("web-1", "a", Some(("ReplicaSet", "web-5d")), running()),
            pod("web-2", "a", Some(("ReplicaSet", "web-5d")), running()),
            pod("db-0", "a", Some(("StatefulSet", "db")), running()),
            pod("lonely", "a", None, running()),
            pod("unmeasured", "a", None, running()),
        ];
        let set = object(json!({"metadata": {"name": "web-5d", "namespace": "shop", "ownerReferences": [
            {"apiVersion": "apps/v1", "kind": "Deployment", "name": "web", "uid": "d"}]}}));
        let owners = set_owners(std::iter::once(&set));
        let mut metrics = Metrics::default();
        for (name, cpu, memory) in [("web-1", 300, 100), ("web-2", 250, 100), ("db-0", 400, 900), ("lonely", 5, 5)] {
            metrics.pods.insert(ObjKey::new(Some("shop"), name), Usage { cpu, memory });
        }
        let [pods_by_cpu, workloads, namespaces] = top_consumers(pods.iter(), &metrics, &owners, |u| u.cpu, 3);
        let names = |list: &[Consumer]| list.iter().map(|c| format!("{} {}", c.kind, c.key.name)).collect::<Vec<_>>();
        assert_eq!(names(&pods_by_cpu), ["Pod db-0", "Pod web-1", "Pod web-2"]);
        // The pods of a Deployment count for it, through their ReplicaSet.
        assert_eq!(names(&workloads), ["Deployment web", "StatefulSet db", "Pod lonely"]);
        assert_eq!(workloads[0].usage, Usage { cpu: 550, memory: 200 });
        assert_eq!((names(&namespaces), namespaces[0].usage.cpu), (vec!["Namespace shop".to_string()], 955));
        let [by_memory, ..] = top_consumers(pods.iter(), &metrics, &owners, |u| u.memory, 1);
        assert_eq!(names(&by_memory), ["Pod db-0"]);
    }

    #[test]
    fn problems_and_top_consumers_keep_to_the_namespaces_chosen() {
        let pending = |name: &str, namespace: &str| {
            let mut pod = pod(name, "", None, json!({"phase": "Pending"}));
            pod.metadata.namespace = Some(namespace.to_string());
            pod
        };
        let pods = [pending("web", "shop"), pending("api", "billing"), pending("job", "batch")];
        let now = parse_time("2026-12-19T12:00:00Z").unwrap();
        // A warning about a node: it has no namespace.
        let pressure = object(json!({"metadata": {"name": "pressure", "namespace": "default"}, "type": "Warning",
            "reason": "NodeHasDiskPressure", "message": "disk", "lastTimestamp": "2026-12-19T11:59:00Z",
            "involvedObject": {"apiVersion": "v1", "kind": "Node", "name": "a"}}));
        let mut metrics = Metrics::default();
        for (namespace, name, cpu) in [("shop", "web", 300), ("billing", "api", 200), ("batch", "job", 100)] {
            metrics.pods.insert(ObjKey::new(Some(namespace), name), Usage { cpu, memory: cpu });
        }
        let chosen = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<BTreeSet<String>>();
        let seen = |names: &[&str]| {
            let chosen = chosen(names);
            let mut problems = pod_problems(pods.iter(), None);
            problems.extend(event_problems(std::iter::once(&pressure), now, 20));
            problems.retain(|problem| in_namespaces(&chosen, problem.key.namespace.as_deref()));
            let mut problems: Vec<String> = problems.into_iter().map(|problem| problem.key.name).collect();
            problems.sort();
            let within = pods.iter().filter(|pod| in_namespaces(&chosen, pod.metadata.namespace.as_deref()));
            let [top, _, namespaces] = top_consumers(within, &metrics, &HashMap::new(), |usage| usage.cpu, 5);
            let names = |list: Vec<Consumer>| list.into_iter().map(|consumer| consumer.key.name).collect::<Vec<_>>();
            (problems, names(top), names(namespaces))
        };
        let words = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        // None chosen is all of them.
        assert_eq!(
            seen(&[]),
            (words(&["a", "api", "job", "web"]), words(&["web", "api", "job"]), words(&["shop", "billing", "batch"]))
        );
        // One: its pods, and the node, which is in no namespace.
        assert_eq!(seen(&["billing"]), (words(&["a", "api"]), words(&["api"]), words(&["billing"])));
        // Several.
        assert_eq!(
            seen(&["batch", "shop"]),
            (words(&["a", "job", "web"]), words(&["web", "job"]), words(&["shop", "batch"]))
        );
        // A choice nothing is in leaves only what is of the whole cluster.
        assert_eq!(seen(&["empty"]), (words(&["a"]), words(&[]), words(&[])));
    }

    #[test]
    fn history_keeps_the_last_hour_of_readings() {
        let mut history = History::default();
        assert!(history.is_empty() && history.span() == 0);
        for sample in 0..History::KEPT as i64 + 10 {
            history.push(sample * 15, Usage { cpu: sample, memory: sample * 2 });
        }
        assert_eq!(history.len(), History::KEPT);
        assert_eq!((history.cpu()[0], history.memory()[0]), (10.0, 20.0));
        assert_eq!(history.span(), (History::KEPT as i64 - 1) * 15);
    }

    #[test]
    fn pod_cells_keep_the_pods_of_a_workload_together() {
        let killed = json!({"phase": "Running", "containerStatuses": [{"name": "main", "ready": false,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}},
            "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}}]});
        let mut other = pod("api-0", "a", Some(("StatefulSet", "api")), running());
        other.metadata.namespace = Some("billing".to_string());
        let pods = [
            pod("web-new-b", "a", Some(("ReplicaSet", "web-new")), killed),
            pod("lonely", "a", None, running()),
            pod("cache-0", "a", Some(("StatefulSet", "cache")), json!({"phase": "Pending"})),
            pod("web-new-a", "a", Some(("ReplicaSet", "web-new")), running()),
            other,
        ];
        let owners =
            HashMap::from([(ObjKey::new(Some("shop"), "web-new"), ("Deployment".to_string(), "web".to_string()))]);
        let cells = pod_cells(pods.iter(), &owners);
        // By namespace, then by workload, then by name.
        let names: Vec<&str> = cells.iter().map(|cell| cell.key.name.as_str()).collect();
        assert_eq!(names, ["api-0", "cache-0", "lonely", "web-new-a", "web-new-b"]);
        let web = &cells[4];
        assert_eq!(web.workload, ("apps".to_string(), "Deployment".to_string(), ObjKey::new(Some("shop"), "web")));
        assert_eq!((web.level, web.state.as_str(), web.oom), (Level::Error, "CrashLoopBackOff", true));
        assert_eq!((cells[1].level, cells[1].state.as_str(), cells[1].oom), (Level::Progress, "Pending", false));
        // A pod nothing owns is its own workload.
        assert_eq!(cells[2].workload, (String::new(), "Pod".to_string(), ObjKey::new(Some("shop"), "lonely")));
        // Without the owners of the ReplicaSets the pods group by their set.
        assert_eq!(pod_cells(pods.iter(), &HashMap::new())[4].workload.1, "ReplicaSet");
    }
}
