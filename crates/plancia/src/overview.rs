//! The cluster page: what it watches and what it works out from that.
//!
//! While the page shows it holds the nodes, the pods, the workloads and
//! the events of the cluster through the same store the lists use, reads
//! metrics-server and the API server's readiness checks every few
//! seconds, and keeps the figures the page draws up to date. The figures
//! themselves come from `plancia_core::status`.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use plancia_core::status::{self, Capacity, Consumer, History, PodCounts, Problem};
use plancia_core::{
    ApiCatalog, DynamicObject, Metrics, ObjKey, Query, ReadyCheck, ResourceStore, Update, WatchHandle, WatchStatus,
};

/// How often metrics-server and the readiness checks are read, in seconds.
pub const POLL_SECONDS: u64 = 15;
/// How many of each top consumer show, and how many warning events.
const TOP: usize = 5;
const WARNINGS: usize = 20;

/// The kinds the page watches: `(group, kind)`.
const WATCHED: [(&str, &str); 7] = [
    ("", "Node"),
    ("", "Pod"),
    ("apps", "Deployment"),
    ("apps", "StatefulSet"),
    ("apps", "DaemonSet"),
    ("apps", "ReplicaSet"),
    ("", "Event"),
];

#[derive(Debug)]
struct Watched {
    kind: &'static str,
    query: Query,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    status: WatchStatus,
    _handle: WatchHandle,
}

/// What came back from one reading of the cluster's state.
#[derive(Debug, Clone)]
pub struct Reading {
    pub metrics: Result<Metrics, String>,
    pub ready: Result<Vec<ReadyCheck>, String>,
}

#[derive(Debug)]
pub struct Overview {
    watched: Vec<Watched>,
    /// What metrics-server said last; `None` before the first answer.
    pub metrics: Option<Result<Metrics, String>>,
    pub ready: Option<Result<Vec<ReadyCheck>, String>>,
    pub history: History,
    /// The last day from Prometheus, when the cluster has one: what came
    /// back the last time it was asked.
    pub long: Option<Result<plancia_core::prometheus::Usage, String>>,
    /// The top consumers are ranked by memory instead of CPU.
    pub by_memory: bool,
    pub nodes: Vec<Capacity>,
    pub cluster: Capacity,
    pub pods: PodCounts,
    /// Workloads with every pod ready, and all of them.
    pub workloads: (usize, usize),
    /// What is wrong now, OOM kills first.
    pub problems: Vec<Problem>,
    /// Pods, workloads and namespaces that use the most.
    pub top: [Vec<Consumer>; 3],
    /// The pods of the namespaces chosen for the cluster, as a honeycomb.
    pub comb: crate::pods::PodComb,
    /// The namespaces the honeycomb shows; none means all.
    namespaces: BTreeSet<String>,
    dirty: bool,
}

impl Overview {
    /// Start watching what the page shows. Kinds the cluster does not
    /// serve are left out.
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog) -> Self {
        let watched = WATCHED
            .iter()
            .filter_map(|(group, kind)| {
                let query = Query::new(catalog.find(group, kind)?.clone(), None, false);
                let handle = store.subscribe(query.clone());
                let (objects, status) = store.snapshot(&query).unwrap_or((Vec::new(), WatchStatus::Loading));
                let objects = objects.into_iter().map(|object| (ObjKey::of(&object), object)).collect();
                Some(Watched { kind, query, objects, status, _handle: handle })
            })
            .collect();
        let mut overview = Self {
            watched,
            metrics: None,
            ready: None,
            history: History::default(),
            long: None,
            by_memory: false,
            nodes: Vec::new(),
            cluster: Capacity::default(),
            pods: PodCounts::default(),
            workloads: (0, 0),
            problems: Vec::new(),
            top: Default::default(),
            comb: Default::default(),
            namespaces: BTreeSet::new(),
            dirty: true,
        };
        overview.refresh(plancia_core::object::now());
        overview
    }

    /// Merge a batch from the store. The caller refreshes afterwards.
    pub fn apply(&mut self, updates: &[Update]) {
        for update in updates {
            let Some(watched) = self.watched.iter_mut().find(|watched| watched.query == update.query) else { continue };
            for object in &update.applied {
                watched.objects.insert(ObjKey::of(object), object.clone());
            }
            for key in &update.deleted {
                watched.objects.remove(key);
            }
            if let Some(status) = &update.status {
                watched.status = status.clone();
            }
            self.dirty = true;
        }
    }

    /// A reading of metrics-server and of the readiness checks arrived.
    pub fn read(&mut self, reading: Reading, now: i64) {
        self.metrics = Some(reading.metrics);
        self.ready = Some(reading.ready);
        self.dirty = true;
        self.refresh(now);
        if let Some(usage) = self.cluster.usage {
            self.history.push(now, usage);
        }
    }

    fn objects(&self, kind: &str) -> impl Iterator<Item = &DynamicObject> {
        let watched = self.watched.iter().find(|watched| watched.kind == kind);
        watched.into_iter().flat_map(|watched| watched.objects.values()).map(|object| &**object)
    }

    /// Whether the first list of a kind has arrived.
    pub fn is_live(&self, kind: &str) -> bool {
        self.watched.iter().any(|watched| watched.kind == kind && watched.status == WatchStatus::Live)
    }

    /// Why a kind cannot be read, when it cannot.
    pub fn failure(&self, kind: &str) -> Option<&str> {
        self.watched.iter().find(|watched| watched.kind == kind).and_then(|watched| match &watched.status {
            WatchStatus::Failed(error) => Some(error.as_str()),
            _ => None,
        })
    }

    /// The readings of metrics-server, when there are any.
    pub fn usage(&self) -> Option<&Metrics> {
        self.metrics.as_ref().and_then(|metrics| metrics.as_ref().ok())
    }

    /// Work the figures out again, if anything changed.
    pub fn refresh(&mut self, now: i64) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let metrics = self.usage();
        let nodes = status::node_capacities(self.objects("Node"), self.objects("Pod"), metrics);
        let cluster = status::cluster_capacity(&nodes);
        let pods = status::pod_counts(self.objects("Pod"));
        let mut problems = status::pod_problems(self.objects("Pod"), metrics);
        let mut workloads = (0, 0);
        for kind in ["Deployment", "StatefulSet", "DaemonSet"] {
            let below = status::workload_problems("apps", kind, self.objects(kind));
            let total = self.objects(kind).count();
            workloads = (workloads.0 + total - below.len(), workloads.1 + total);
            problems.extend(below);
        }
        problems.extend(status::event_problems(self.objects("Event"), now, WARNINGS));
        // By kind of trouble, then the latest first, then by name.
        problems.sort_by(|a, b| {
            a.trouble.cmp(&b.trouble).then_with(|| b.since.cmp(&a.since)).then_with(|| a.key.cmp(&b.key))
        });
        let owners = status::set_owners(self.objects("ReplicaSet"));
        let chosen = self.objects("Pod").filter(|pod| {
            self.namespaces.is_empty() || pod.metadata.namespace.as_ref().is_some_and(|ns| self.namespaces.contains(ns))
        });
        let cells = status::pod_cells(chosen, &owners);
        let top = match metrics {
            Some(metrics) => {
                let by_memory = self.by_memory;
                let by = move |usage: &plancia_core::Usage| if by_memory { usage.memory } else { usage.cpu };
                status::top_consumers(self.objects("Pod"), metrics, &owners, by, TOP)
            }
            None => Default::default(),
        };
        (self.nodes, self.cluster, self.pods, self.workloads, self.problems, self.top) =
            (nodes, cluster, pods, workloads, problems, top);
        self.comb.set(cells);
    }

    /// The namespaces chosen for the cluster changed: the honeycomb shows
    /// the pods of those.
    pub fn show_namespaces(&mut self, namespaces: &BTreeSet<String>, now: i64) {
        if self.namespaces != *namespaces {
            self.namespaces.clone_from(namespaces);
            self.dirty = true;
            self.refresh(now);
        }
    }

    /// Rank the top consumers by memory or by CPU.
    pub fn rank_by_memory(&mut self, by_memory: bool, now: i64) {
        self.by_memory = by_memory;
        self.dirty = true;
        self.refresh(now);
    }

    /// The readiness checks that fail; `None` while they are not known.
    pub fn failing_checks(&self) -> Option<Vec<&str>> {
        let checks = self.ready.as_ref()?.as_ref().ok()?;
        Some(checks.iter().filter(|check| !check.ok).map(|check| check.name.as_str()).collect())
    }
}
