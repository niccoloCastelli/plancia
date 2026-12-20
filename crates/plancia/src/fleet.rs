//! The fleet page: how every open cluster is doing, side by side.
//!
//! While the page shows, each connected cluster's nodes and pods are held
//! through the store its lists already use (`watch::Watches`: one watch
//! per kind however many pages ask), and what its nodes use is read from
//! metrics-server every half minute. The figures are those of the cluster
//! page (`plancia_core::status`), so the two never disagree. Nothing is
//! opened towards a cluster that is not open, and everything is let go
//! when the page is left.

use std::collections::HashMap;

use plancia_core::status::{self, Health};
use plancia_core::{ApiCatalog, ConnectionState, Metrics, ResourceStore, Update, Usage};

use crate::app::TabId;
use crate::watch::Watches;

/// How often metrics-server is asked what the nodes use, in seconds.
pub const POLL_SECONDS: u64 = 30;

/// The kinds the page watches in each cluster: `(group, kind)`.
const WATCHED: [(&str, &str); 2] = [("", "Node"), ("", "Pod")];

/// Where a press on a cluster of the page leads, in that cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The cluster page.
    Overview,
    /// The list of nodes.
    Nodes,
    /// The list of pods, filtered to those that fail.
    Failing,
    /// The list of pods, filtered to those that were OOM-killed.
    OomKilled,
    /// The list of pods, filtered to those that are pending.
    Pending,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Show the page.
    Show,
    /// Time to ask metrics-server again.
    Poll,
    /// What the nodes of a cluster use, for the connection with this
    /// number.
    Polled(TabId, u64, Result<HashMap<String, Usage>, String>),
    /// Go to a view of a cluster.
    Go(TabId, Target),
}

/// One connected cluster of the page: what is watched in it and the
/// figures worked out from that.
#[derive(Debug)]
pub struct Member {
    /// The connection the watches belong to: a cluster that connects
    /// again starts over.
    pub connection: u64,
    watches: Watches,
    /// What metrics-server said last; `None` before the first answer.
    metrics: Option<Result<Metrics, String>>,
    pub health: Health,
    dirty: bool,
}

impl Member {
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog, connection: u64) -> Self {
        let mut member = Self {
            connection,
            watches: Watches::open(store, catalog, &WATCHED),
            metrics: None,
            health: Health::default(),
            dirty: true,
        };
        member.refresh();
        member
    }

    /// Merge a batch from the cluster's store.
    pub fn apply(&mut self, updates: &[Update]) {
        self.dirty |= self.watches.apply(updates);
        self.refresh();
    }

    /// An answer from metrics-server arrived.
    pub fn read(&mut self, usage: Result<HashMap<String, Usage>, String>) {
        self.metrics = Some(usage.map(|nodes| Metrics { nodes, ..Metrics::default() }));
        self.dirty = true;
        self.refresh();
    }

    fn refresh(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let metrics = self.metrics.as_ref().and_then(|metrics| metrics.as_ref().ok());
        let nodes = status::node_capacities(self.watches.objects("Node"), self.watches.objects("Pod"), metrics);
        // The pods of the whole cluster, whatever namespaces are chosen
        // for its lists.
        self.health = Health::of(&nodes, status::pod_counts(self.watches.objects("Pod")));
    }

    /// Whether the nodes and the pods have been read, or cannot be.
    fn is_settled(&self) -> bool {
        ["Node", "Pod"].iter().all(|kind| self.watches.is_live(kind) || self.watches.failure(kind).is_some())
    }

    /// Why the nodes or the pods cannot be read, when they cannot.
    fn failure(&self) -> Option<&str> {
        self.watches.failure("Node").or(self.watches.failure("Pod"))
    }

    fn metering(&self) -> Metering {
        match &self.metrics {
            None => Metering::Asked,
            Some(Ok(_)) => Metering::Read,
            Some(Err(_)) => Metering::Missing,
        }
    }
}

/// The clusters of the page, by tab.
#[derive(Debug, Default)]
pub struct Fleet {
    pub members: HashMap<TabId, Member>,
}

/// Whether what the nodes use is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metering {
    /// metrics-server was asked and has not answered yet.
    Asked,
    Read,
    /// It did not answer: the cluster has none, or it cannot be read.
    Missing,
}

/// How a cluster of the page stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// The connection failed, with the reason.
    Unreachable(String),
    Connecting,
    /// Connected; the nodes and the pods are being read.
    Reading,
    Read {
        health: Box<Health>,
        metering: Metering,
        /// Why the nodes or the pods cannot be read, when they cannot:
        /// the figures are then of what could be.
        unread: Option<String>,
    },
}

/// One cluster of the page, as it is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub id: TabId,
    /// The name the cluster goes by in the app, and its context.
    pub name: String,
    pub context: String,
    /// The version of Kubernetes, once connected.
    pub version: Option<String>,
    pub standing: Standing,
}

impl Line {
    /// The line of a cluster from the state of its connection and what
    /// the page holds of it.
    pub fn of(id: TabId, name: String, context: &str, state: &ConnectionState, member: Option<&Member>) -> Self {
        let version = match state {
            ConnectionState::Connected { version } => Some(version.clone()),
            _ => None,
        };
        let standing = match (state, member) {
            (ConnectionState::Failed { error }, _) => Standing::Unreachable(error.clone()),
            (ConnectionState::Connected { .. }, Some(member)) if member.is_settled() => Standing::Read {
                health: Box::new(member.health.clone()),
                metering: member.metering(),
                unread: member.failure().map(str::to_string),
            },
            (ConnectionState::Connected { .. }, _) => Standing::Reading,
            (ConnectionState::Connecting | ConnectionState::Disconnected, _) => Standing::Connecting,
        };
        Self { id, name, context: context.to_string(), version, standing }
    }

    /// How much is wrong, for the order of the page: a cluster that
    /// cannot be reached or read comes first, then those with something
    /// wrong, then those with pods pending and nothing wrong, then the
    /// healthy ones, then those still being read.
    fn rank(&self) -> u8 {
        match &self.standing {
            Standing::Unreachable(_) | Standing::Read { unread: Some(_), .. } => 0,
            Standing::Read { health, .. } if health.troubles() > 0 => 1,
            Standing::Read { health, .. } if health.pods.pending > 0 => 2,
            Standing::Read { .. } => 3,
            Standing::Connecting | Standing::Reading => 4,
        }
    }

    /// Whether the cluster needs a look: it cannot be reached or read, or
    /// something in it is wrong.
    pub fn has_problems(&self) -> bool {
        self.rank() < 2
    }

    fn health(&self) -> Option<&Health> {
        match &self.standing {
            Standing::Read { health, .. } => Some(health),
            _ => None,
        }
    }
}

/// Put the clusters with problems first: those that cannot be reached or
/// read, then by how many nodes are not ready, then by how many pods fail
/// or were OOM-killed, then by how many pods are pending. Among equals,
/// and among the healthy, by name, so a cluster keeps its place while
/// nothing changes.
pub fn sort(lines: &mut [Line]) {
    lines.sort_by(|a, b| {
        let troubles = |line: &Line| {
            let health = line.health().filter(|_| matches!(line.rank(), 1 | 2));
            health.map_or((0, 0, 0), |health| {
                (health.not_ready, health.pods.failing + health.pods.oom, health.pods.pending)
            })
        };
        a.rank()
            .cmp(&b.rank())
            .then_with(|| troubles(b).cmp(&troubles(a)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.context.cmp(&b.context))
    });
}

/// The clusters in a sentence, under the title: how many are open and how
/// many of them have problems.
pub fn summary(lines: &[Line]) -> String {
    let open = match lines.len() {
        1 => "1 cluster open".to_string(),
        count => format!("{count} clusters open"),
    };
    match lines.iter().filter(|line| line.has_problems()).count() {
        0 => format!("{open}, nothing wrong"),
        1 => format!("{open}, 1 with problems"),
        count => format!("{open}, {count} with problems"),
    }
}

#[cfg(test)]
mod tests {
    use plancia_core::status::PodCounts;

    use super::*;

    fn waiting(pending: usize, failing: usize) -> Health {
        Health { nodes: 3, pods: PodCounts { pending, failing, ..PodCounts::default() }, ..Health::default() }
    }

    fn health(nodes: usize, not_ready: usize, failing: usize, oom: usize) -> Health {
        Health { nodes, not_ready, pods: PodCounts { failing, oom, ..PodCounts::default() }, ..Health::default() }
    }

    fn line(name: &str, standing: Standing) -> Line {
        Line { id: TabId::from_raw(0), name: name.into(), context: name.into(), version: None, standing }
    }

    fn read(name: &str, health: Health) -> Line {
        line(name, Standing::Read { health: Box::new(health), metering: Metering::Read, unread: None })
    }

    #[test]
    fn clusters_with_problems_come_first() {
        let mut lines = vec![
            read("quiet", health(3, 0, 0, 0)),
            line("starting", Standing::Connecting),
            read("crashing", health(3, 0, 4, 0)),
            read("Alpha", health(2, 0, 0, 0)),
            line("gone", Standing::Unreachable("no route to host".into())),
            read("oom", health(3, 0, 0, 1)),
            read("node-down", health(3, 1, 0, 0)),
            line("reading", Standing::Reading),
            line(
                "forbidden",
                Standing::Read {
                    health: Box::new(health(0, 0, 0, 0)),
                    metering: Metering::Missing,
                    unread: Some("nodes is forbidden".into()),
                },
            ),
            read("both", health(3, 1, 2, 2)),
            read("queued", waiting(2, 0)),
            read("backlog", waiting(9, 0)),
            read("crashing-too", waiting(50, 4)),
        ];
        sort(&mut lines);
        let names: Vec<&str> = lines.iter().map(|line| line.name.as_str()).collect();
        assert_eq!(
            names,
            [
                // Cannot be reached or read, by name.
                "forbidden",
                "gone",
                // A node that is not ready weighs more than pods; then the count of pods.
                "both",
                "node-down",
                // Among equals in what fails, the one with more pods pending.
                "crashing-too",
                "crashing",
                "oom",
                // Pods pending and nothing wrong: after every problem, the most first.
                "backlog",
                "queued",
                // Nothing wrong, by name whatever the case.
                "Alpha",
                "quiet",
                // Not known yet.
                "reading",
                "starting",
            ]
        );
        let troubled: Vec<bool> = lines.iter().map(Line::has_problems).collect();
        assert_eq!(troubled, [true, true, true, true, true, true, true, false, false, false, false, false, false]);
        // The order holds however the clusters came in.
        let sorted = lines.clone();
        lines.reverse();
        sort(&mut lines);
        assert_eq!(lines, sorted);
    }

    #[test]
    fn the_page_says_how_many_clusters_are_open_and_how_many_have_problems() {
        let fine = || read("a", health(1, 0, 0, 0));
        let bad = || read("b", health(1, 0, 1, 0));
        assert_eq!(summary(&[fine()]), "1 cluster open, nothing wrong");
        assert_eq!(summary(&[fine(), bad()]), "2 clusters open, 1 with problems");
        assert_eq!(
            summary(&[bad(), bad(), line("c", Standing::Unreachable("x".into()))]),
            "3 clusters open, 3 with problems"
        );
        // Pods that are pending are not a problem, nor is a cluster that is
        // still connecting.
        assert_eq!(summary(&[read("p", waiting(3, 0))]), "1 cluster open, nothing wrong");
        assert_eq!(summary(&[line("c", Standing::Connecting)]), "1 cluster open, nothing wrong");
    }

    #[test]
    fn a_line_follows_the_connection_before_anything_is_read() {
        let of = |state: ConnectionState| Line::of(TabId::from_raw(1), "Dev".into(), "dev", &state, None);
        assert_eq!(of(ConnectionState::Connecting).standing, Standing::Connecting);
        let failed = of(ConnectionState::Failed { error: "timed out".into() });
        assert_eq!(failed.standing, Standing::Unreachable("timed out".into()));
        assert!(failed.has_problems());
        // Connected, and nothing held of it yet: its figures are on their way.
        let connected = of(ConnectionState::Connected { version: "v1.34.1".into() });
        assert_eq!((connected.standing.clone(), connected.version.as_deref()), (Standing::Reading, Some("v1.34.1")));
        assert_eq!((connected.name.as_str(), connected.context.as_str()), ("Dev", "dev"));
    }
}
