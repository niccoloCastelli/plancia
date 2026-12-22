//! The Argo CD section of a cluster tab: the Applications, the one that
//! is selected, and what the user asks Argo CD to do with it.
//!
//! Applications are custom resources, watched through the store like any
//! kind; what they say is read by `plancia-argocd`. Asking for a sync, a
//! refresh, the end of an operation or a rollback is a patch of the
//! Application, which Argo CD's controller acts on.
//!
//! A patch that was taken says nothing about what the controller does
//! with it, so the section follows each thing it asked for ([`Pending`])
//! on the Application itself until the controller has done it, has
//! failed, or has shown no sign of life for too long, and says so.
//!
//! One thing is asked of Argo CD's own API server: the rendered diff of
//! the Application in the panel ([`Compared`]), what Argo CD wants of
//! each resource beside what the cluster has. It is read when the Diff
//! tab shows, and again when the Application says its state changed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use plancia_argocd::diff::{AppDiff, Change, ResourceDiff};
use plancia_argocd::server::{Known, Problem, Server};
use plancia_argocd::{Application, Resource, SyncOptions};
use plancia_core::diff::DiffLine;
use plancia_core::{
    ApiCatalog, CellValue, DynamicObject, ObjKey, Query, ResourceKind, ResourceStore, Update, WatchHandle, WatchStatus,
    sort,
};
use plancia_ui::confirm::Confirm;
use plancia_ui::table::Sort;
use plancia_ui::toast::{self, Toasts};
use serde_json::Value;

/// What the Applications are grouped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grouping {
    Project,
    /// The ApplicationSet that generated them.
    Set,
    None,
}

/// A line of the list: a group with its Applications under it, or an
/// Application, by its index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Group { name: String, count: usize, open: bool },
    App(usize),
}

/// Where an Application deploys to, as its Destination column says it.
pub fn destination(app: &Application) -> String {
    match (app.is_in_cluster(), app.destination_namespace.as_str()) {
        (true, "") => "this cluster".to_string(),
        (true, namespace) => namespace.to_string(),
        (false, "") => app.destination.clone(),
        (false, namespace) => format!("{namespace} in {}", app.destination),
    }
}

/// When Argo CD last synced an Application, or began to.
pub fn last_sync(app: &Application) -> Option<i64> {
    app.operation.as_ref().and_then(|operation| operation.finished.or(operation.started))
}

/// What an Application is worth in a column of the list, for sorting by
/// it: the columns are Name, Sync, Health, Project, Destination,
/// Revision and Last sync.
fn sort_key(app: &Application, column: usize) -> CellValue {
    match column {
        0 => sort::text(&app.name),
        1 => sort::status(Some((plancia_argocd::sync_level(&app.sync), &app.sync))),
        2 => sort::status(Some((plancia_argocd::health_level(&app.health), &app.health))),
        3 => sort::text(&app.project),
        4 => sort::text(&destination(app)),
        5 => sort::natural(&app.target_revision),
        6 => sort::time(last_sync(app)),
        _ => CellValue::Empty,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Summary,
    Resources,
    /// What Argo CD wants beside what the cluster has.
    Diff,
    History,
}

/// A resource of an Application by what names it: group, kind,
/// namespace, name.
pub type ResourceKey = (String, String, Option<String>, String);

/// The rendered diff of the Application in the panel.
#[derive(Debug, Clone, PartialEq)]
pub struct Compared {
    pub key: ObjKey,
    /// What was read last, and when.
    pub diff: Option<(AppDiff, i64)>,
    /// Why the last read gave nothing.
    pub problem: Option<Problem>,
    /// A read is on its way.
    pub reading: bool,
    /// The resources whose lines were folded away or brought out by
    /// hand: `true` for open. The others are open, but for those that
    /// are only in the cluster, whose lines say nothing a sentence does
    /// not.
    folds: BTreeMap<ResourceKey, bool>,
    /// The difference F8 went to last, among [`Compared::stops`].
    pub at: Option<usize>,
    /// The read whose answer is waited for.
    request: u64,
    /// How the Application stood when the read was asked for.
    mark: String,
}

/// A place F8 stops at: a resource of the diff, and the line a run of
/// changed lines begins at; no line for a resource whose lines are
/// folded away.
pub type Stop = (usize, Option<usize>);

impl Compared {
    /// Whether the lines of a resource show.
    pub fn is_open(&self, resource: &ResourceDiff) -> bool {
        let key = (resource.group.clone(), resource.kind.clone(), resource.namespace.clone(), resource.name.clone());
        self.folds.get(&key).copied().unwrap_or(resource.change != Change::Extra)
    }

    /// The differences from top to bottom: each run of changed lines of
    /// a resource that is open, and each folded resource once.
    pub fn stops(&self) -> Vec<Stop> {
        let Some((diff, _)) = &self.diff else { return Vec::new() };
        let mut stops = Vec::new();
        for (index, resource) in diff.resources.iter().enumerate() {
            if !self.is_open(resource) {
                stops.push((index, None));
                continue;
            }
            let mut inside = false;
            for (line, change) in resource.lines.iter().enumerate() {
                let changed = matches!(change, DiffLine::Added(_) | DiffLine::Removed(_));
                if changed && !inside {
                    stops.push((index, Some(line)));
                }
                inside = changed;
            }
        }
        stops
    }

    /// The number of the read whose answer is waited for, or was taken
    /// last.
    #[cfg(test)]
    pub fn request(&self) -> u64 {
        self.request
    }
}

/// What Argo CD's API server answered a read of the diff: the diff, and
/// what was learned on the way, for the next read.
pub type DiffAnswer = Result<(AppDiff, Server, Known), Problem>;

/// What of an Application says that its diff is no longer the one that
/// was read: what it was compared with and how it and each resource
/// came out.
fn mark(app: &Application) -> String {
    let resources: Vec<&str> = app.resources.iter().map(|resource| resource.sync.as_str()).collect();
    format!("{}|{}|{}", app.sync, app.revision, resources.join(","))
}

/// The selected Application, as the side panel shows it.
#[derive(Debug)]
pub struct Detail {
    pub key: ObjKey,
    pub tab: Tab,
    /// The resources ticked for a sync of only some: `(group, kind,
    /// namespace, name)`.
    pub picked: BTreeSet<ResourceKey>,
}

/// A question before Argo CD is asked for something.
#[derive(Debug)]
pub enum Ask {
    /// Sync: with pruning, as a dry run, all resources or the ticked ones.
    Sync {
        prune: bool,
        dry_run: bool,
        only_picked: bool,
    },
    Confirm {
        ask: Box<Confirm>,
        patch: Value,
        act: Act,
    },
    /// Sync every Application the list shows that can take it, by name:
    /// with pruning, as a dry run. `left_out` have an operation running.
    SyncAll {
        names: Vec<String>,
        left_out: usize,
        prune: bool,
        dry_run: bool,
    },
    /// Refresh every Application the list shows.
    RefreshAll(Box<Confirm>),
}

/// What Argo CD is asked to do with an Application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Sync { dry_run: bool },
    Refresh { hard: bool },
    Stop,
    Rollback(i64),
}

impl Act {
    /// What it is called in a sentence: "the sync of shop".
    fn noun(self) -> String {
        match self {
            Act::Sync { dry_run: false } => "sync".to_string(),
            Act::Sync { dry_run: true } => "dry run of the sync".to_string(),
            Act::Refresh { hard: false } => "refresh".to_string(),
            Act::Refresh { hard: true } => "hard refresh".to_string(),
            Act::Stop => "stop".to_string(),
            Act::Rollback(id) => format!("rollback to deployment {id}"),
        }
    }

    /// One word for while it goes on: the Sync column of the row.
    pub fn word(self) -> &'static str {
        match self {
            Act::Sync { .. } => "Syncing",
            Act::Refresh { .. } => "Refreshing",
            Act::Stop => "Stopping",
            Act::Rollback(_) => "Rolling back",
        }
    }

    /// While it goes on: "Syncing shop".
    fn going(self, name: &str) -> String {
        match self {
            Act::Sync { dry_run: true } => format!("Dry run of the sync of {name}"),
            Act::Refresh { hard: true } => format!("Refreshing {name} from scratch"),
            Act::Stop => format!("Stopping the operation of {name}"),
            Act::Rollback(id) => format!("Rolling {name} back to deployment {id}"),
            act => format!("{} {name}", act.word()),
        }
    }

    /// When it is done: "Synced shop".
    fn done(self, name: &str) -> String {
        match self {
            Act::Sync { dry_run: false } => format!("Synced {name}"),
            Act::Sync { dry_run: true } => format!("The dry run of the sync of {name} succeeded"),
            Act::Refresh { hard: false } => format!("Refreshed {name}"),
            Act::Refresh { hard: true } => format!("Refreshed {name} from scratch"),
            Act::Stop => format!("Stopped the operation of {name}"),
            Act::Rollback(id) => format!("Rolled {name} back to deployment {id}"),
        }
    }

    /// For all the Applications of the list at once, while it goes on:
    /// "Syncing 3 applications".
    fn doing(self, count: usize) -> String {
        match self {
            Act::Refresh { .. } => format!("Refreshing {}", applications(count)),
            Act::Sync { dry_run: true } => format!("Dry run of the sync of {}", applications(count)),
            _ => format!("Syncing {}", applications(count)),
        }
    }

    /// And when all are through: "Synced 3 applications".
    fn did(self, count: usize) -> String {
        match self {
            Act::Refresh { .. } => format!("Refreshed {}", applications(count)),
            Act::Sync { dry_run: true } => format!("The dry run of the sync succeeded for {}", applications(count)),
            _ => format!("Synced {}", applications(count)),
        }
    }

    /// Two of the same slot do not run at once on an Application: an
    /// operation (a sync or a rollback), a refresh, a stop.
    fn slot(self) -> u8 {
        match self {
            Act::Sync { .. } | Act::Rollback(_) => 0,
            Act::Refresh { .. } => 1,
            Act::Stop => 2,
        }
    }

    /// How long the controller may show nothing before the section gives
    /// up waiting, in seconds. A refresh reads the repository again.
    fn patience(self) -> i64 {
        match self {
            Act::Refresh { .. } => REFRESH_PATIENCE,
            _ => PATIENCE,
        }
    }
}

/// Seconds without a sign of the controller after which an operation or
/// a stop that was asked for is given up on.
pub const PATIENCE: i64 = 30;
/// The same for a refresh.
pub const REFRESH_PATIENCE: i64 = 60;

/// How far something that was asked for has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The patch is on its way to the API server.
    Sending,
    /// The API server took the patch; the controller has not shown that
    /// it saw it.
    Waiting,
    /// The controller is at it: the operation runs.
    Running,
}

/// Something Argo CD was asked to do and has not finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub id: u64,
    pub key: ObjKey,
    pub act: Act,
    pub stage: Stage,
    /// The toast that says it is going on.
    toast: u64,
    /// When the stage began.
    since: i64,
    /// The Application before the patch: its last operation (when it
    /// started and ended, its phase), when it was last compared, and its
    /// resource version.
    operation: (Option<i64>, Option<i64>, String),
    reconciled: Option<i64>,
    version: Option<String>,
    /// The resource version the patch left.
    written: Option<String>,
    /// The refresh annotation was seen on the Application.
    seen: bool,
    /// The [`Batch`] it is one of, which then speaks for it.
    batch: Option<u64>,
}

/// The same thing asked for every Application the list shows, with one
/// toast for all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    id: u64,
    pub act: Act,
    /// How many Applications it was asked for, and how many of them are
    /// through.
    pub total: usize,
    pub ended: usize,
    /// The ones it failed for, by name.
    pub failed: Vec<String>,
    toast: u64,
}

/// "1 application", "3 applications".
fn applications(count: usize) -> String {
    if count == 1 { "1 application".to_string() } else { format!("{count} applications") }
}

/// What the side panel says under the buttons about the last thing that
/// was asked for the Application: that it goes on, or how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub kind: toast::Kind,
    pub text: String,
}

#[derive(Debug, Clone)]
pub enum Event {
    Filter(String),
    /// The header of a column was pressed: sort by it.
    Sort(usize),
    /// The same in the Resources tab of an Application.
    SortResources(usize),
    Group(Grouping),
    /// Open or close the group at this line.
    Toggle(usize),
    /// The line at this position was pressed.
    Select(usize),
    Close,
    Show(Tab),
    /// Tick or untick a resource of the Application.
    Pick(usize),
    Sync,
    SyncPrune(bool),
    SyncDryRun(bool),
    SyncOnlyPicked(bool),
    Refresh {
        hard: bool,
    },
    Terminate,
    Rollback(i64),
    /// Sync, after a question, or refresh every Application the list
    /// shows.
    SyncAll,
    RefreshAll,
    Cancel,
    Confirm,
    /// The patch of this [`Pending`] was taken, leaving the Application
    /// at that resource version, or was refused.
    Done(u64, Result<Option<String>, String>),
    /// Read the diff of the Application in the panel again.
    Compare,
    /// The read with this number was answered.
    Compared(u64, DiffAnswer),
    /// Fold the lines of a resource of the diff away, or bring them back.
    FoldDiff(usize),
    /// Go to the next difference of the diff (`true`) or the one before.
    Step(bool),
    /// Copy the lines of a resource of the diff.
    CopyDiff(usize),
    DismissToast(u64),
    HoverToast(u64, bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    /// Patch the Application: what for (in the words of an error), and
    /// the [`Pending`] to report the answer to with [`Event::Done`].
    Patch {
        key: ObjKey,
        patch: Value,
        action: String,
        pending: u64,
    },
    /// Several patches at once.
    Patches(Vec<Effect>),
    /// Bring the difference the diff is at onto the screen.
    ShowDifference,
    /// Put a text on the clipboard.
    Copy(String),
    /// Ask Argo CD's API server for the diff of an Application, with
    /// what earlier reads learned, and answer with [`Event::Compared`].
    Compare {
        key: ObjKey,
        request: u64,
        server: Option<Server>,
        known: Known,
    },
}

#[derive(Debug)]
pub struct Argo {
    /// The kind of Applications in this cluster; `None` where Argo CD is
    /// not installed.
    pub kind: Option<ResourceKind>,
    query: Option<Query>,
    pub status: WatchStatus,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    apps: Vec<Application>,
    lines: Vec<Line>,
    pub grouping: Grouping,
    closed: BTreeSet<String>,
    pub filter: String,
    /// The column the Applications are sorted by, inside their group
    /// when they are grouped; by namespace and name without one.
    pub sort: Option<Sort>,
    /// The column the Resources tab is sorted by, whichever Application
    /// it shows; in Argo CD's order without one.
    pub resources_sort: Option<Sort>,
    pub detail: Option<Detail>,
    /// The diff of the Application in the panel, once its Diff tab was
    /// shown.
    pub compared: Option<Compared>,
    /// Where Argo CD's API server is and what reads of it learned: kept
    /// while the section is, in memory only.
    server: Option<Server>,
    known: Known,
    next_request: u64,
    pub ask: Option<Ask>,
    /// Whether the cluster is protected or read-only.
    pub protect: crate::protect::Protection,
    pub toasts: Toasts,
    /// What was asked for and is not finished, oldest first.
    pending: Vec<Pending>,
    next_pending: u64,
    batches: Vec<Batch>,
    /// The Applications the filter lets through, by index, whether their
    /// group is open or not.
    shown: Vec<usize>,
    /// How the last thing asked for each Application went.
    notes: HashMap<ObjKey, Note>,
    pub table_offset: f32,
    _handle: Option<WatchHandle>,
}

impl Argo {
    /// Start watching the Applications of the cluster, if it has any.
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog) -> Self {
        let kind = catalog.find(plancia_argocd::GROUP, "Application").cloned();
        let query = kind.as_ref().map(|kind| Query::new(kind.clone(), None, false));
        let handle = query.as_ref().map(|query| store.subscribe(query.clone()));
        let (objects, status) =
            query.as_ref().and_then(|query| store.snapshot(query)).unwrap_or((Vec::new(), WatchStatus::Loading));
        let mut argo = Self {
            kind,
            query,
            status,
            objects: objects.into_iter().map(|object| (ObjKey::of(&object), object)).collect(),
            apps: Vec::new(),
            lines: Vec::new(),
            grouping: Grouping::Project,
            closed: BTreeSet::new(),
            filter: String::new(),
            sort: None,
            resources_sort: None,
            detail: None,
            compared: None,
            server: None,
            known: Known::default(),
            next_request: 0,
            ask: None,
            protect: Default::default(),
            toasts: Toasts::default(),
            pending: Vec::new(),
            next_pending: 0,
            batches: Vec::new(),
            shown: Vec::new(),
            notes: HashMap::new(),
            table_offset: 0.0,
            _handle: handle,
        };
        argo.rebuild();
        argo
    }

    /// Merge a batch from the store, at time `now`. An Application whose
    /// diff is on screen and that changed has it read again.
    pub fn apply(&mut self, updates: &[Update], now: i64) -> Effect {
        let mut changed = false;
        for update in updates.iter().filter(|update| Some(&update.query) == self.query.as_ref()) {
            for object in &update.applied {
                self.objects.insert(ObjKey::of(object), object.clone());
            }
            for key in &update.deleted {
                self.objects.remove(key);
            }
            if let Some(status) = &update.status {
                self.status = status.clone();
            }
            changed = true;
        }
        if changed {
            self.rebuild();
            self.settle(now);
            let shows = self.detail.as_ref().is_some_and(|detail| detail.tab == Tab::Diff);
            let moved = match (&self.compared, self.selected()) {
                (Some(compared), Some(app)) => !compared.reading && compared.mark != mark(app),
                _ => false,
            };
            if shows && moved {
                return self.compare();
            }
        }
        Effect::None
    }

    /// Ask for the diff of the Application in the panel. What was read
    /// before stays on screen until the answer is there.
    fn compare(&mut self) -> Effect {
        let Some(app) = self.selected() else { return Effect::None };
        let key = ObjKey::new(Some(&app.namespace), &app.name);
        let mark = mark(app);
        let request = self.next_request;
        self.next_request += 1;
        let kept = self.compared.take().filter(|compared| compared.key == key);
        let (diff, folds) = kept.map(|compared| (compared.diff, compared.folds)).unwrap_or_default();
        self.compared =
            Some(Compared { key: key.clone(), diff, problem: None, reading: true, folds, at: None, request, mark });
        Effect::Compare { key, request, server: self.server.clone(), known: self.known.clone() }
    }

    /// The diff of the Application in the panel, if it is that one's.
    pub fn compared(&self) -> Option<&Compared> {
        let key = &self.detail.as_ref()?.key;
        self.compared.as_ref().filter(|compared| &compared.key == key)
    }

    /// Read the Applications again and lay the lines out.
    fn rebuild(&mut self) {
        let mut apps: Vec<Application> =
            self.objects.values().map(|object| plancia_argocd::application(object)).collect();
        apps.sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
        self.apps = apps;
        let filter = self.filter.trim().to_lowercase();
        let shown: Vec<usize> = (0..self.apps.len())
            .filter(|&at| {
                let app = &self.apps[at];
                filter.is_empty()
                    || [&app.name, &app.project, &app.sync, &app.health, &app.destination_namespace]
                        .iter()
                        .any(|text| text.to_lowercase().contains(&filter))
            })
            .collect();
        self.shown.clone_from(&shown);
        let shown = shown.into_iter();
        self.lines = match self.grouping {
            Grouping::None => shown.map(Line::App).collect(),
            grouping => {
                let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
                for at in shown {
                    let app = &self.apps[at];
                    let name = match grouping {
                        Grouping::Set => app.set.clone().unwrap_or_else(|| NO_SET.to_string()),
                        _ => app.project.clone(),
                    };
                    groups.entry(name).or_default().push(at);
                }
                let mut lines = Vec::new();
                for (name, members) in groups {
                    let open = !self.closed.contains(&name);
                    lines.push(Line::Group { name, count: members.len(), open });
                    if open {
                        lines.extend(members.into_iter().map(Line::App));
                    }
                }
                lines
            }
        };
        // The groups by their name, whatever the column: they have
        // nothing in the others. Their Applications by the column.
        let (apps, grouped) = (&self.apps, self.grouping != Grouping::None);
        crate::sorting::tree(
            &mut self.lines,
            self.sort,
            |line| usize::from(grouped && matches!(line, Line::App(_))),
            |line, column| match line {
                Line::Group { name, .. } if column == 0 => sort::text(name),
                Line::Group { .. } => CellValue::Empty,
                Line::App(at) => sort_key(&apps[*at], column),
            },
            |line| match line {
                Line::Group { name, .. } => name.clone(),
                Line::App(at) => apps[*at].name.clone(),
            },
        );
        // The panel goes with its Application.
        if self.detail.as_ref().is_some_and(|detail| !self.objects.contains_key(&detail.key)) {
            self.detail = None;
            self.compared = None;
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// All the Applications of the cluster.
    pub fn total(&self) -> usize {
        self.apps.len()
    }

    pub fn line(&self, position: usize) -> Option<&Line> {
        self.lines.get(position)
    }

    pub fn app(&self, index: usize) -> Option<&Application> {
        self.apps.get(index)
    }

    /// The Application in the side panel.
    pub fn selected(&self) -> Option<&Application> {
        let key = &self.detail.as_ref()?.key;
        self.apps.iter().find(|app| Some(&app.namespace) == key.namespace.as_ref() && app.name == key.name)
    }

    /// Whether the line at a position is the Application in the panel.
    pub fn is_selected(&self, position: usize) -> bool {
        match (self.lines.get(position), self.selected()) {
            (Some(Line::App(at)), Some(selected)) => std::ptr::eq(&self.apps[*at], selected),
            _ => false,
        }
    }

    /// The resources of an Application in the order the Resources tab
    /// lists them, each by its place among `app.resources`: sorted by a
    /// column (Name, Sync or Health), or as Argo CD has them.
    pub fn resources_order(&self, app: &Application) -> Vec<usize> {
        let mut order: Vec<usize> = (0..app.resources.len()).collect();
        let state = |level: fn(&str) -> plancia_core::Level, word: &str| match word {
            "" => CellValue::Empty,
            word => sort::status(Some((level(word), word))),
        };
        crate::sorting::rows(
            &mut order,
            self.resources_sort,
            |&at, column| {
                let resource = &app.resources[at];
                match column {
                    0 => sort::text(&resource.name),
                    1 => state(plancia_argocd::sync_level, &resource.sync),
                    2 => state(plancia_argocd::health_level, &resource.health),
                    _ => CellValue::Empty,
                }
            },
            |&at| app.resources[at].name.clone(),
        );
        order
    }

    /// The resources of the selected Application that are ticked.
    pub fn picked(&self) -> Vec<Resource> {
        let (Some(detail), Some(app)) = (&self.detail, self.selected()) else { return Vec::new() };
        app.resources.iter().filter(|resource| detail.picked.contains(&pick_key(resource))).cloned().collect()
    }

    /// Ask Argo CD for something on the selected Application: remember
    /// it, say that it goes on, and send the patch.
    fn patch(&mut self, patch: Value, verb: &str, act: Act, now: i64) -> Effect {
        let Some(key) = self.detail.as_ref().map(|detail| detail.key.clone()) else { return Effect::None };
        self.ask_for(key, patch, verb, act, None, now)
    }

    /// Whether something of the same slot goes on with an Application.
    fn is_taken(&self, key: &ObjKey, act: Act) -> bool {
        self.pending.iter().any(|pending| &pending.key == key && pending.act.slot() == act.slot())
    }

    /// Ask Argo CD for something on an Application, by itself or as one
    /// of a [`Batch`].
    fn ask_for(&mut self, key: ObjKey, patch: Value, verb: &str, act: Act, batch: Option<u64>, now: i64) -> Effect {
        // One of a kind at a time: its button is disabled meanwhile.
        if self.is_taken(&key, act) {
            return Effect::None;
        }
        let id = self.next_pending;
        self.next_pending += 1;
        let app = self.apps.iter().find(|app| Some(&app.namespace) == key.namespace.as_ref() && app.name == key.name);
        let operation = app.and_then(|app| app.operation.as_ref());
        let going = act.going(&key.name);
        let pending = Pending {
            id,
            key: key.clone(),
            act,
            stage: Stage::Sending,
            toast: 0,
            since: now,
            operation: operation.map_or((None, None, String::new()), stamp),
            reconciled: app.and_then(|app| app.reconciled),
            version: self.objects.get(&key).and_then(|object| object.metadata.resource_version.clone()),
            written: None,
            seen: false,
            batch,
        };
        // One of many has no toast of its own: the batch has one.
        let toast = match batch {
            Some(_) => 0,
            None => self.toasts.push(toast::Kind::Running, going.clone(), now),
        };
        self.pending.push(Pending { toast, ..pending });
        self.notes
            .insert(key.clone(), Note { kind: toast::Kind::Running, text: format!("{going}: sending the request.") });
        Effect::Patch { key: key.clone(), patch, action: format!("{verb} Application {}", key.name), pending: id }
    }

    /// Ask the same of every Application the list shows that can take it:
    /// one toast follows them all.
    fn ask_all(&mut self, act: Act, prune: bool, now: i64) -> Effect {
        let targets: Vec<ObjKey> = self.targets(act);
        if targets.is_empty() {
            let said = format!("Nothing to {}: no Application of the list can take it now", act.noun());
            self.toasts.push(toast::Kind::Failure, said, now);
            return Effect::None;
        }
        let id = self.next_pending;
        self.next_pending += 1;
        let said = act.doing(targets.len());
        let toast = self.toasts.push(toast::Kind::Running, said, now);
        self.batches.push(Batch { id, act, total: targets.len(), ended: 0, failed: Vec::new(), toast });
        let effects = targets
            .into_iter()
            .map(|key| {
                let (patch, verb) = match act {
                    Act::Refresh { hard } => (plancia_argocd::refresh_patch(hard), "refresh"),
                    Act::Sync { dry_run } => {
                        let options = SyncOptions { prune, dry_run, resources: Vec::new() };
                        (plancia_argocd::sync_patch(&options), "sync")
                    }
                    _ => unreachable!("only a sync or a refresh is asked of all"),
                };
                self.ask_for(key, patch, verb, act, Some(id), now)
            })
            .collect();
        Effect::Patches(effects)
    }

    /// The Applications of the list that something can be asked of now:
    /// not the ones where it already goes on, and for a sync not the ones
    /// with an operation running.
    fn targets(&self, act: Act) -> Vec<ObjKey> {
        let operates = matches!(act, Act::Sync { .. });
        self.shown
            .iter()
            .filter_map(|&at| self.apps.get(at))
            .filter(|app| !(operates && app.operation.as_ref().is_some_and(|operation| operation.is_running())))
            .map(|app| ObjKey::new(Some(&app.namespace), &app.name))
            .filter(|key| !self.is_taken(key, act))
            .collect()
    }

    /// How many Applications the list shows, with the filter applied.
    pub fn shown(&self) -> usize {
        self.shown.len()
    }

    /// Whether a sync, or a refresh, of all the Applications goes on.
    pub fn all_pending(&self, act: impl Fn(Act) -> bool) -> bool {
        self.batches.iter().any(|batch| act(batch.act))
    }

    /// Whether something is still followed or still to be read: the
    /// section is kept, with its watch, while the page shows another.
    pub fn is_busy(&self) -> bool {
        !self.pending.is_empty() || !self.toasts.is_empty()
    }

    /// One of a [`Batch`] is through: say how far the batch is, or how it
    /// ended when that was the last.
    fn batch_step(&mut self, id: u64, failed: Option<String>, now: i64) {
        let Some(at) = self.batches.iter().position(|batch| batch.id == id) else { return };
        let batch = &mut self.batches[at];
        batch.ended += 1;
        batch.failed.extend(failed);
        if batch.ended < batch.total {
            let said = format!("{}: {} done", batch.act.doing(batch.total), batch.ended);
            let (toast, kind) = (batch.toast, toast::Kind::Running);
            self.toasts.update(toast, kind, said, now);
            return;
        }
        let batch = self.batches.remove(at);
        self.toasts.dismiss(batch.toast);
        if batch.failed.is_empty() {
            let said = batch.act.did(batch.total);
            self.toasts.push(toast::Kind::Success, said, now);
        } else {
            // Each one says why in its side panel.
            let said = format!(
                "The {} failed for {} of {}: {}",
                batch.act.noun(),
                batch.failed.len(),
                batch.total,
                batch.failed.join(", ")
            );
            self.toasts.push(toast::Kind::Failure, said, now);
        }
    }

    /// What is going on with an Application because it was asked for
    /// here, the oldest first.
    pub fn pending(&self, key: &ObjKey) -> impl Iterator<Item = &Pending> {
        self.pending.iter().filter(move |pending| &pending.key == key)
    }

    /// Whether this was asked for the Application and is not finished:
    /// its button waits.
    pub fn is_pending(&self, key: &ObjKey, act: impl Fn(Act) -> bool) -> bool {
        self.pending(key).any(|pending| act(pending.act))
    }

    /// The word for what goes on with an Application, for its row: what
    /// was asked for here, or an operation someone else started.
    pub fn activity(&self, app: &Application) -> Option<&'static str> {
        let key = ObjKey::new(Some(&app.namespace), &app.name);
        if let Some(pending) = self.pending(&key).last() {
            return Some(pending.act.word());
        }
        match app.operation.as_ref().map(|operation| operation.phase.as_str()) {
            Some("Running") => Some("Syncing"),
            Some("Terminating") => Some("Stopping"),
            _ => None,
        }
    }

    /// What the side panel says about the last thing asked for an
    /// Application.
    pub fn note(&self, key: &ObjKey) -> Option<&Note> {
        self.notes.get(key)
    }

    /// End a [`Pending`]: its running toast becomes the outcome, which
    /// the side panel keeps.
    fn finish(&mut self, id: u64, kind: toast::Kind, text: String, now: i64) {
        self.finish_with(id, kind, text, "", now);
    }

    /// The same, with more that only the side panel has room for.
    fn finish_with(&mut self, id: u64, kind: toast::Kind, text: String, more: &str, now: i64) {
        let Some(at) = self.pending.iter().position(|pending| pending.id == id) else { return };
        let pending = self.pending.remove(at);
        match pending.batch {
            Some(batch) => {
                let failed = (kind == toast::Kind::Failure).then(|| pending.key.name.clone());
                self.batch_step(batch, failed, now);
            }
            None => {
                // A toast that was closed meanwhile comes back with the outcome.
                self.toasts.dismiss(pending.toast);
                self.toasts.push(kind, text.clone(), now);
            }
        }
        self.notes.insert(
            pending.key,
            Note { kind, text: if more.is_empty() { format!("{text}.") } else { format!("{text}{more}") } },
        );
    }

    /// Say where a [`Pending`] that goes on has got.
    fn progress(&mut self, id: u64, stage: Stage, said: String, now: i64) {
        let Some(pending) = self.pending.iter_mut().find(|pending| pending.id == id) else { return };
        if pending.stage != stage {
            pending.stage = stage;
            pending.since = now;
        }
        let note = Note { kind: toast::Kind::Running, text: said };
        if self.notes.get(&pending.key) != Some(&note) {
            self.notes.insert(pending.key.clone(), note);
        }
    }

    /// Compare what was asked for with what the Applications say now:
    /// what the controller finished is reported, and so is what it has
    /// not reacted to for too long.
    fn settle(&mut self, now: i64) {
        let stopping: BTreeSet<ObjKey> =
            self.pending.iter().filter(|pending| pending.act == Act::Stop).map(|pending| pending.key.clone()).collect();
        for pending in self.pending.clone() {
            if pending.stage == Stage::Sending {
                continue;
            }
            let name = pending.key.name.clone();
            let found = self
                .apps
                .iter()
                .find(|app| Some(&app.namespace) == pending.key.namespace.as_ref() && app.name == name)
                .cloned();
            let Some(app) = found else {
                let said = format!("{name} is gone: the {} was not followed to its end", pending.act.noun());
                self.finish(pending.id, toast::Kind::Failure, said, now);
                continue;
            };
            let version = self.objects.get(&pending.key).and_then(|object| object.metadata.resource_version.clone());
            let operation = app.operation.as_ref();
            let going = pending.act.going(&name);
            // Whether the controller finished it, and how.
            let outcome = match pending.act {
                Act::Refresh { .. } => {
                    if app.refresh.is_some() {
                        if let Some(held) = self.pending.iter_mut().find(|held| held.id == pending.id) {
                            held.seen = true;
                        }
                        None
                    } else {
                        // The controller takes the annotation away when it
                        // has compared. An Application that was not read
                        // again since the patch says nothing yet.
                        let read_again = version != pending.version && is_after(&version, &pending.written);
                        (pending.seen || app.reconciled != pending.reconciled || read_again)
                            .then(|| Ok(pending.act.done(&name)))
                    }
                }
                Act::Sync { .. } | Act::Rollback(_) => match operation {
                    // The operation before the patch is still what is there.
                    Some(operation) if stamp(operation) != pending.operation => match operation.phase.as_str() {
                        "Succeeded" => Some(Ok(pending.act.done(&name))),
                        "Failed" | "Error" => Some(Err(match operation.message.as_str() {
                            "" => format!("The {} of {name} failed", pending.act.noun()),
                            message => format!("The {} of {name} failed: {message}", pending.act.noun()),
                        })),
                        phase => {
                            let said = match operation.message.as_str() {
                                "" => format!("{going}: {phase}."),
                                message => {
                                    format!("{going}: {phase}. {}", plancia_ui::widget::sentence(message.to_string()))
                                }
                            };
                            self.progress(pending.id, Stage::Running, said, now);
                            continue;
                        }
                    },
                    _ => None,
                },
                Act::Stop => match operation {
                    Some(operation) if operation.is_running() => None,
                    _ => Some(Ok(pending.act.done(&name))),
                },
            };
            match outcome {
                Some(Ok(said)) => self.finish(pending.id, toast::Kind::Success, said, now),
                // A sync that was stopped here ended as asked: the stop says so.
                Some(Err(_)) if stopping.contains(&pending.key) => {
                    self.pending.retain(|held| held.id != pending.id);
                    match pending.batch {
                        Some(batch) => self.batch_step(batch, None, now),
                        None => self.toasts.dismiss(pending.toast),
                    }
                }
                Some(Err(said)) => self.finish(pending.id, toast::Kind::Failure, said, now),
                None if pending.stage == Stage::Waiting && now - pending.since >= pending.act.patience() => {
                    let said = format!("No response to the {} of {name}", pending.act.noun());
                    let more = format!(
                        " after {} seconds: is Argo CD's application controller running?",
                        pending.act.patience()
                    );
                    self.finish_with(pending.id, toast::Kind::Failure, said, &more, now);
                }
                None => self.progress(pending.id, Stage::Waiting, format!("{going}: waiting for Argo CD."), now),
            }
        }
    }

    /// Something the user did. `cluster` names the cluster, for questions.
    pub fn update(&mut self, event: Event, cluster: &str, now: i64) -> Effect {
        // A read-only cluster has no sync, refresh, stop or rollback: a
        // refresh too is a change to the Application. The buttons are
        // disabled, and a key or a dev hook is told so.
        let writes = matches!(
            event,
            Event::Sync
                | Event::Refresh { .. }
                | Event::Terminate
                | Event::Rollback(_)
                | Event::SyncAll
                | Event::RefreshAll
                | Event::Confirm
        );
        if self.protect.read_only && writes {
            self.ask = None;
            self.toasts.push(toast::Kind::Failure, crate::protect::refusal("Argo CD was not asked"), now);
            return Effect::None;
        }
        match event {
            Event::Filter(filter) => {
                self.filter = filter;
                self.rebuild();
            }
            Event::Sort(column) => {
                crate::sorting::pressed(&mut self.sort, column);
                self.rebuild();
            }
            Event::SortResources(column) => crate::sorting::pressed(&mut self.resources_sort, column),
            Event::Group(grouping) => {
                self.grouping = grouping;
                self.rebuild();
            }
            Event::Toggle(position) => {
                if let Some(Line::Group { name, .. }) = self.lines.get(position).cloned() {
                    if !self.closed.remove(&name) {
                        self.closed.insert(name);
                    }
                    self.rebuild();
                }
            }
            Event::Select(position) => match self.lines.get(position).cloned() {
                Some(Line::Group { .. }) => return self.update(Event::Toggle(position), cluster, now),
                Some(Line::App(at)) => {
                    // A press on the open Application closes its panel.
                    if self.is_selected(position) {
                        return self.update(Event::Close, cluster, now);
                    }
                    let app = &self.apps[at];
                    let tab = self.detail.as_ref().map_or(Tab::Summary, |detail| detail.tab);
                    self.detail = Some(Detail {
                        key: ObjKey::new(Some(&app.namespace), &app.name),
                        tab,
                        picked: BTreeSet::new(),
                    });
                    // The Diff tab stays the tab: it reads this one's.
                    if tab == Tab::Diff {
                        return self.compare();
                    }
                }
                None => {}
            },
            Event::Close => {
                // How the last thing ended was read: the panel opens
                // without it next time. The other Applications keep
                // theirs until their panel was open.
                if let Some(detail) = self.detail.take()
                    && self.notes.get(&detail.key).is_some_and(|note| note.kind != toast::Kind::Running)
                {
                    self.notes.remove(&detail.key);
                }
            }
            Event::Show(tab) => {
                if let Some(detail) = &mut self.detail {
                    detail.tab = tab;
                }
                // The diff is read when its tab shows: the first time,
                // after a failure, and when the Application has changed
                // since.
                let app = self.selected().map(mark);
                let due = match (self.compared(), app) {
                    (Some(compared), Some(now)) => {
                        !compared.reading && (compared.problem.is_some() || compared.mark != now)
                    }
                    (None, Some(_)) => true,
                    (_, None) => false,
                };
                if tab == Tab::Diff && due {
                    return self.compare();
                }
            }
            Event::Compare => {
                if self.compared().is_none_or(|compared| !compared.reading) {
                    return self.compare();
                }
            }
            Event::Compared(request, answer) => {
                let Some(compared) = self.compared.as_mut().filter(|compared| compared.request == request) else {
                    return Effect::None;
                };
                compared.reading = false;
                match answer {
                    Ok((diff, server, known)) => {
                        // What was folded by hand is forgotten with the
                        // resources that no longer differ.
                        let differs: BTreeSet<ResourceKey> = diff
                            .resources
                            .iter()
                            .map(|r| (r.group.clone(), r.kind.clone(), r.namespace.clone(), r.name.clone()))
                            .collect();
                        compared.folds.retain(|key, _| differs.contains(key));
                        compared.at = None;
                        compared.diff = Some((diff, now));
                        compared.problem = None;
                        self.server = Some(server);
                        self.known = known;
                    }
                    Err(problem) => {
                        // What a login was exchanged for is not tried again.
                        if matches!(problem, Problem::LoginRefused | Problem::LoginWanted) {
                            self.known = Known::default();
                        }
                        if problem == Problem::NoServer {
                            self.server = None;
                        }
                        compared.diff = None;
                        compared.problem = Some(problem);
                    }
                }
            }
            Event::FoldDiff(index) => {
                if let Some(compared) = &mut self.compared
                    && let Some((diff, _)) = &compared.diff
                    && let Some(r) = diff.resources.get(index)
                {
                    let open = compared.is_open(r);
                    let key = (r.group.clone(), r.kind.clone(), r.namespace.clone(), r.name.clone());
                    compared.folds.insert(key, !open);
                    compared.at = None;
                }
            }
            Event::Step(forward) => {
                let shows = self.detail.as_ref().is_some_and(|detail| detail.tab == Tab::Diff);
                let Some(compared) = self.compared.as_mut().filter(|_| shows) else { return Effect::None };
                let count = compared.stops().len();
                if count == 0 {
                    return Effect::None;
                }
                // Round and round, as F8 does in the editor.
                compared.at = Some(match (compared.at, forward) {
                    (None, true) => 0,
                    (None, false) => count - 1,
                    (Some(at), true) => (at + 1) % count,
                    (Some(at), false) => (at.min(count - 1) + count - 1) % count,
                });
                return Effect::ShowDifference;
            }
            Event::CopyDiff(index) => {
                let resource = self.compared().and_then(|compared| compared.diff.as_ref()?.0.resources.get(index));
                if let Some(resource) = resource {
                    let text = plancia_argocd::diff::as_text(resource);
                    self.toasts.push(toast::Kind::Success, format!("Copied the diff of {}", resource.name), now);
                    return Effect::Copy(text);
                }
            }
            Event::Pick(index) => {
                let key = self.selected().and_then(|app| app.resources.get(index)).map(pick_key);
                if let (Some(detail), Some(key)) = (&mut self.detail, key)
                    && !detail.picked.remove(&key)
                {
                    detail.picked.insert(key);
                }
            }
            Event::Sync => {
                if self.selected().is_some() {
                    let only_picked = !self.picked().is_empty();
                    self.ask = Some(Ask::Sync { prune: false, dry_run: false, only_picked });
                }
            }
            Event::SyncPrune(on) => {
                if let Some(Ask::Sync { prune, .. } | Ask::SyncAll { prune, .. }) = &mut self.ask {
                    *prune = on;
                }
            }
            Event::SyncDryRun(on) => {
                if let Some(Ask::Sync { dry_run, .. } | Ask::SyncAll { dry_run, .. }) = &mut self.ask {
                    *dry_run = on;
                }
            }
            Event::SyncOnlyPicked(on) => {
                if let Some(Ask::Sync { only_picked, .. }) = &mut self.ask {
                    *only_picked = on;
                }
            }
            Event::Refresh { hard } => {
                return self.patch(plancia_argocd::refresh_patch(hard), "refresh", Act::Refresh { hard }, now);
            }
            Event::Terminate => {
                let Some(app) = self.selected() else { return Effect::None };
                let ask = Confirm {
                    title: format!("Stop the operation of {}?", app.name),
                    namespace: Some(app.namespace.clone()),
                    cluster: cluster.to_string(),
                    sentence: "Argo CD stops the sync that is running. What it already applied stays.".to_string(),
                    objects: vec![app.name.clone()],
                    action: "Stop the operation".to_string(),
                    destructive: true,
                };
                self.ask =
                    Some(Ask::Confirm { ask: Box::new(ask), patch: plancia_argocd::terminate_patch(), act: Act::Stop });
            }
            Event::Rollback(id) => {
                let Some(app) = self.selected() else { return Effect::None };
                match plancia_argocd::rollback_patch(app, id) {
                    Ok(patch) => {
                        let revision =
                            app.history.iter().find(|entry| entry.id == id).map(|entry| entry.revision.clone());
                        let ask = Confirm {
                            title: format!("Roll back {} to deployment {id}?", app.name),
                            namespace: Some(app.namespace.clone()),
                            cluster: cluster.to_string(),
                            sentence: "Argo CD syncs the Application to that deployment again, without pruning."
                                .to_string(),
                            objects: vec![format!("revision {}", revision.unwrap_or_default())],
                            action: format!("Roll back to deployment {id}"),
                            destructive: false,
                        };
                        self.ask = Some(Ask::Confirm { ask: Box::new(ask), patch, act: Act::Rollback(id) });
                    }
                    Err(reason) => {
                        self.toasts.push(
                            toast::Kind::Failure,
                            plancia_ui::widget::sentence(format!("Not rolled back: {reason}")),
                            now,
                        );
                    }
                }
            }
            Event::SyncAll => {
                let targets = self.targets(Act::Sync { dry_run: false });
                if targets.is_empty() {
                    return self.ask_all(Act::Sync { dry_run: false }, false, now);
                }
                self.ask = Some(Ask::SyncAll {
                    left_out: self.shown.len() - targets.len(),
                    names: targets.into_iter().map(|key| key.name).collect(),
                    prune: false,
                    dry_run: false,
                });
            }
            Event::RefreshAll => {
                let act = Act::Refresh { hard: false };
                let targets = self.targets(act);
                if targets.is_empty() {
                    return self.ask_all(act, false, now);
                }
                let ask = Confirm {
                    title: format!("Refresh {}?", applications(targets.len())),
                    namespace: None,
                    cluster: cluster.to_string(),
                    sentence: "Argo CD compares each of them with its source again. Nothing is deployed.".to_string(),
                    objects: targets.into_iter().map(|key| key.name).collect(),
                    action: "Refresh all".to_string(),
                    destructive: false,
                };
                self.ask = Some(Ask::RefreshAll(Box::new(ask)));
            }
            Event::Cancel => self.ask = None,
            Event::Confirm => match self.ask.take() {
                Some(Ask::Sync { prune, dry_run, only_picked }) => {
                    let resources = if only_picked { self.picked() } else { Vec::new() };
                    let patch = plancia_argocd::sync_patch(&SyncOptions { prune, dry_run, resources });
                    return self.patch(patch, "sync", Act::Sync { dry_run }, now);
                }
                Some(Ask::Confirm { patch, act, .. }) => {
                    let verb = match act {
                        Act::Stop => "stop the operation of",
                        Act::Rollback(_) => "roll back",
                        _ => "change",
                    };
                    return self.patch(patch, verb, act, now);
                }
                Some(Ask::SyncAll { prune, dry_run, .. }) => {
                    return self.ask_all(Act::Sync { dry_run }, prune, now);
                }
                Some(Ask::RefreshAll(_)) => return self.ask_all(Act::Refresh { hard: false }, false, now),
                None => {}
            },
            Event::Done(id, result) => match result {
                Ok(written) => {
                    if let Some(pending) = self.pending.iter_mut().find(|pending| pending.id == id) {
                        pending.stage = Stage::Waiting;
                        pending.since = now;
                        pending.written = written;
                    }
                    // The store may already hold what the controller did.
                    self.settle(now);
                }
                // The API server refused the patch, or did not answer.
                Err(error) => self.finish(id, toast::Kind::Failure, plancia_ui::widget::sentence(error), now),
            },
            Event::DismissToast(id) => self.toasts.dismiss(id),
            Event::HoverToast(id, hovered) => self.toasts.hover(id, hovered, now),
        }
        Effect::None
    }

    /// Whether the question on screen wants the name of the cluster
    /// typed, on a protected cluster: a rollback, and a sync that prunes
    /// (of one Application or of all), unless it is a dry run. Stopping
    /// an operation does not: that is the brake.
    pub fn guarded(&self) -> bool {
        self.protect.is_protected()
            && match &self.ask {
                Some(Ask::Confirm { act, .. }) => matches!(act, Act::Rollback(_)),
                Some(Ask::Sync { prune, dry_run, .. } | Ask::SyncAll { prune, dry_run, .. }) => *prune && !*dry_run,
                Some(Ask::RefreshAll(_)) | None => false,
            }
    }

    /// Time passed: toasts whose time is up go away, and what the
    /// controller did not react to is given up on.
    pub fn tick(&mut self, now: i64) {
        self.toasts.tick(now);
        self.settle(now);
    }
}

/// Whether an Application at one resource version was read after the
/// patch that left it at another. The API server counts versions up;
/// where they are not numbers, a different one is taken to be later.
fn is_after(version: &Option<String>, written: &Option<String>) -> bool {
    let number = |version: &Option<String>| version.as_ref().and_then(|version| version.parse::<u64>().ok());
    match (number(version), number(written)) {
        (Some(version), Some(written)) => version > written,
        _ => version != written,
    }
}

/// What tells one operation of an Application from the next.
fn stamp(operation: &plancia_argocd::Operation) -> (Option<i64>, Option<i64>, String) {
    (operation.started, operation.finished, operation.phase.clone())
}

/// The name of the group of Applications no ApplicationSet generated.
pub const NO_SET: &str = "No ApplicationSet";

fn pick_key(resource: &Resource) -> ResourceKey {
    (resource.group.clone(), resource.kind.clone(), resource.namespace.clone(), resource.name.clone())
}

/// Whether a resource of the selected Application is ticked.
pub fn is_picked(detail: &Detail, resource: &Resource) -> bool {
    detail.picked.contains(&pick_key(resource))
}
