//! The Helm section of a cluster tab: the releases, the one that is
//! selected, and what the user does with it.
//!
//! Releases are read from Helm's Secrets, watched through the store with
//! Helm's label selector, so nothing else of the cluster's Secrets is ever
//! sent. A release is the newest of its revisions; the revisions are
//! decoded when they are first looked at and kept. Changing a release is
//! handed to the `helm` CLI, and so is installing a chart: the page that
//! installs one or upgrades a release is [`install`].
//!
//! While the Resources tab of a release shows, the objects of its manifest
//! are followed live ([`live`]).

pub mod install;
pub mod live;
pub mod run;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iced::widget::text_editor;
use plancia_core::{
    ApiCatalog, CellValue, DynamicObject, ObjKey, Query, ResourceStore, Update, WatchHandle, WatchStatus, sort,
};
use plancia_helm::cli::{self, Action as CliAction};
use plancia_helm::{DiffLine, ManifestObject, Release};
use plancia_ui::code::CodeDoc;
use plancia_ui::confirm::Confirm;
use plancia_ui::table::Sort;
use plancia_ui::toast::{self, Toasts};

/// The revisions of every release, by namespace and name: each revision
/// with its status and the Secret that holds it, the newest last.
type Revisions = BTreeMap<(String, String), Vec<(i64, String, ObjKey)>>;

/// How many unchanged lines show around a change in a comparison.
const CONTEXT: usize = 3;

/// From this size of its Secret's stored text on, a revision is decoded
/// off the UI: unpacking and parsing megabytes takes long enough to be
/// felt, and a release of a few kilobytes is read at once.
const BACKGROUND_FROM: usize = 256 * 1024;

/// From this size of its manifest on, what the side panel shows of a
/// revision is made ready off the UI: the objects of the manifest and
/// the text of the Manifest tab, which costs a second for thirty
/// thousand lines.
const BIG_MANIFEST: usize = 200 * 1024;

/// Work on a release that is done away from the UI.
#[derive(Debug, Clone)]
pub enum Reading {
    /// Decode the revision this Secret holds.
    Decode(ObjKey, Arc<DynamicObject>),
    /// Make ready what the side panel shows of a decoded revision.
    Prepare(ObjKey, Arc<Release>),
}

impl Reading {
    /// Do the work; the event is what the section then hears.
    pub fn run(self) -> Event {
        match self {
            Reading::Decode(key, secret) => Event::Decoded(key, plancia_helm::decode(&secret).map(Arc::new)),
            Reading::Prepare(key, release) => {
                let prepared = Prepared {
                    objects: plancia_helm::manifest_objects(&release.manifest),
                    manifest: CodeDoc::new(&release.manifest),
                };
                Event::Prepared(key, Handoff::new(prepared))
            }
        }
    }

    /// The revision the work is about, by its Secret.
    pub fn key(&self) -> &ObjKey {
        match self {
            Reading::Decode(key, _) | Reading::Prepare(key, _) => key,
        }
    }
}

/// What the side panel shows of a revision with a big manifest.
#[derive(Debug)]
pub struct Prepared {
    objects: Vec<ManifestObject>,
    manifest: CodeDoc,
}

/// Something handed from where it was made to the section inside an
/// event, which must be cloneable: it is taken once.
#[derive(Debug)]
pub struct Handoff<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Handoff<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Handoff<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(Some(value))))
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.0.lock().ok()?.take()
    }
}

/// One release in the list: its newest revision.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub namespace: String,
    pub name: String,
    pub revision: i64,
    pub status: String,
    pub chart: String,
    pub chart_version: String,
    pub app_version: String,
    pub updated: Option<i64>,
    /// How many revisions the cluster keeps of it.
    pub revisions: usize,
    /// Its newest revision is still being decoded: the chart and its
    /// versions are not known yet.
    pub reading: bool,
}

impl Row {
    /// What the release is worth in a column of the list, for sorting
    /// by it: the columns are Name, Namespace, Chart, Version, App
    /// version, Status, Revision and Updated.
    fn sort_key(&self, column: usize) -> CellValue {
        match column {
            0 => sort::text(&self.name),
            1 => sort::text(&self.namespace),
            2 => sort::text(&self.chart),
            3 => sort::natural(&self.chart_version),
            4 => sort::natural(&self.app_version),
            5 => sort::status(Some((plancia_helm::status_level(&self.status), &self.status))),
            6 => CellValue::Number(self.revision),
            7 => sort::time(self.updated),
            _ => CellValue::Empty,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Summary,
    Values,
    Manifest,
    History,
    Resources,
}

/// A revision of the selected release, in its history.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub revision: i64,
    pub status: String,
    pub chart_version: String,
    pub app_version: String,
    pub updated: Option<i64>,
    pub description: String,
}

/// The selected release, as the side panel shows it.
#[derive(Debug)]
pub struct Detail {
    pub namespace: String,
    pub name: String,
    pub tab: Tab,
    /// The revision shown; the newest unless one of the history is chosen.
    pub revision: i64,
    /// Show the newest revision, whichever that becomes.
    follow: bool,
    pub release: Option<Arc<Release>>,
    /// Why the revision cannot be shown, when it cannot.
    pub error: Option<String>,
    /// The revision is being read away from the UI: a big release.
    pub reading: bool,
    /// The revision a comparison was asked with, while it is decoded.
    pub comparing: Option<i64>,
    /// Show the values the chart computes with, not only the supplied ones.
    pub computed: bool,
    pub values: CodeDoc,
    pub manifest: CodeDoc,
    pub offset: f32,
    pub history: Vec<HistoryEntry>,
    pub resources: Vec<ManifestObject>,
    /// The objects of the manifest as they are in the cluster, while the
    /// Resources tab shows.
    pub live: Option<live::Live>,
    /// The revision the shown one is compared with, and the differences
    /// of the supplied values and of the manifest.
    pub compared: Option<(i64, Vec<DiffLine>, Vec<DiffLine>)>,
}

/// A question before a release is changed.
#[derive(Debug)]
pub enum Ask {
    Confirm {
        ask: Confirm,
        action: CliAction,
    },
    /// Install the chart of the page, or upgrade its release: asked on a
    /// protected cluster only, as a plain question.
    Deploy(Confirm),
    /// A small question about nothing in the cluster.
    Small(Small),
}

/// What a small question is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Small {
    /// Leave the install page and lose the values written on it.
    Leave,
    /// Take a repository out of Helm's own list, by its name.
    ForgetRepo(String),
    /// Forget the login Plancia keeps for a registry, by its host.
    ForgetRegistry(String),
}

impl Small {
    /// The title, the sentence and the action of the question.
    pub fn words(&self) -> (String, String, &'static str) {
        match self {
            Small::Leave => {
                ("Discard the values?".to_string(), crate::create_view::DISCARD_SENTENCE.to_string(), "Discard")
            }
            Small::ForgetRepo(name) => (
                format!("Remove the repository {name}?"),
                "It is removed from Helm on this computer, for the helm command in a terminal too, not only from \
                 Plancia. Releases installed from it stay as they are."
                    .to_string(),
                "Remove",
            ),
            Small::ForgetRegistry(host) => (
                format!("Remove the login for {host}?"),
                "Its password cannot be shown again. Charts of that registry cannot be fetched until a login is \
                 typed again; releases installed from it stay as they are."
                    .to_string(),
                "Remove",
            ),
        }
    }
}

/// What the user does in the Helm section.
#[derive(Debug, Clone)]
pub enum Event {
    Filter(String),
    /// The header of a column of the releases was pressed: sort by it.
    Sort(usize),
    /// The same in the Resources tab of a release.
    SortResources(usize),
    Select(usize),
    Close,
    Show(Tab),
    /// Show the supplied values, or the computed ones.
    Computed(bool),
    /// Show this revision of the release.
    Revision(i64),
    /// Compare the shown revision with this one; `None` ends it.
    Compare(Option<i64>),
    Code(text_editor::Action),
    Fold(usize),
    Scrolled(f32),
    /// Open or close a line of the Resources tab.
    Toggle(usize),
    /// The Resources tab was scrolled to this offset.
    Listed(f32),
    Wheel(f32),
    Copy(String),
    /// Ask to roll back to a revision, to uninstall, or to upgrade.
    Rollback(i64),
    Uninstall,
    /// Open the page that upgrades the release of the side panel.
    Upgrade,
    /// Open the page that installs a chart.
    Install,
    /// Something done on that page, or an answer of `helm` for it.
    Plan(install::Event),
    Cancel,
    Confirm,
    /// A revision was decoded away from the UI.
    Decoded(ObjKey, Result<Arc<Release>, String>),
    /// What the side panel shows of a big revision is ready.
    Prepared(ObjKey, Handoff<Prepared>),
    /// The `helm` command said something while it runs.
    Said(String),
    /// Something done in what Helm said: a selection, its menu.
    RunOutput(plancia_ui::output::Event),
    /// The `helm` command ended.
    Ran(String, Result<String, String>),
    /// Show the page of the command that runs, or go back to the
    /// releases while it goes on.
    ShowRun(bool),
    /// Put the page of a command that has ended away.
    CloseRun,
    /// Open or close a line of the objects the command is about.
    RunToggle(usize),
    RunListed(f32),
    DismissToast(u64),
    HoverToast(u64, bool),
}

/// What the app does after an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    Copy(String),
    Scroll(f32),
    /// Scroll what Helm said down by this many pixels.
    ScrollRun(f32),
    /// Scroll the editor of the values: to its caret, or by the wheel.
    Editor(plancia_ui::editor::Effect),
    /// Run `helm` with this action on this release; the label says what
    /// for the toast.
    Run(CliAction, cli::Target, String),
    /// Ask these of `helm` for the install page.
    Jobs(Vec<install::Job>),
    /// Keep or forget a login for Helm, then ask these of `helm`.
    Login(install::Change, Vec<install::Job>),
}

#[derive(Debug)]
pub struct Helm {
    /// The store and what the cluster serves, to follow the objects of a
    /// release.
    store: ResourceStore,
    catalog: ApiCatalog,
    query: Option<Query>,
    pub status: WatchStatus,
    secrets: HashMap<ObjKey, Arc<DynamicObject>>,
    /// The decoded revisions, by their Secret.
    decoded: HashMap<ObjKey, Result<Arc<Release>, String>>,
    /// The revisions that are being decoded away from the UI.
    asked: HashSet<ObjKey>,
    /// The revision whose side panel is being made ready, and the one
    /// that is ready and not shown yet.
    preparing: Option<ObjKey>,
    prepared: Option<(ObjKey, Prepared)>,
    /// The work to hand to a thread of its own: the app takes it after
    /// every message ([`Helm::take_reads`]).
    reads: Vec<Reading>,
    rows: Vec<Row>,
    /// The rows that show, after the namespace choice and the filter.
    shown: Vec<usize>,
    pub filter: String,
    /// The column the releases are sorted by; by namespace and name
    /// without one.
    pub sort: Option<Sort>,
    /// The column the Resources tab is sorted by, whichever release it
    /// shows; in the order of the manifest without one.
    pub resources_sort: Option<Sort>,
    pub detail: Option<Detail>,
    pub ask: Option<Ask>,
    /// The page that installs a chart or upgrades a release, while it
    /// is open: it shows in place of the list.
    pub plan: Option<install::Plan>,
    /// Whether the cluster is protected or read-only.
    pub protect: crate::protect::Protection,
    /// The logins Plancia keeps for Helm's repositories and registries,
    /// lent to the commands it runs. The app keeps this current.
    pub access: cli::Access,
    /// A `helm` command is running.
    pub running: bool,
    /// The command that runs, or the last one while its page is kept:
    /// what Helm says and how the objects of the release stand.
    pub run: Option<run::Run>,
    /// The `helm` binary, when it is installed.
    pub helm: Option<PathBuf>,
    pub toasts: Toasts,
    pub table_offset: f32,
    /// The release to open in the side panel once the list holds it, by
    /// namespace and name.
    reveal: Option<(String, String)>,
    _handle: Option<WatchHandle>,
}

impl Helm {
    /// Start watching Helm's Secrets. A cluster that does not serve
    /// Secrets (it always does) shows no releases.
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog) -> Self {
        let query = catalog.find("", "Secret").map(|kind| Query::labelled(kind.clone(), None, plancia_helm::SELECTOR));
        let handle = query.as_ref().map(|query| store.subscribe(query.clone()));
        let (objects, status) =
            query.as_ref().and_then(|query| store.snapshot(query)).unwrap_or((Vec::new(), WatchStatus::Loading));
        let mut helm = Self {
            store: store.clone(),
            catalog: catalog.clone(),
            query,
            status,
            secrets: objects.into_iter().map(|object| (ObjKey::of(&object), object)).collect(),
            decoded: HashMap::new(),
            asked: HashSet::new(),
            preparing: None,
            prepared: None,
            reads: Vec::new(),
            rows: Vec::new(),
            shown: Vec::new(),
            filter: String::new(),
            sort: None,
            resources_sort: None,
            detail: None,
            ask: None,
            plan: None,
            protect: Default::default(),
            access: Default::default(),
            running: false,
            run: None,
            helm: cli::find(),
            toasts: Toasts::default(),
            table_offset: 0.0,
            reveal: None,
            _handle: handle,
        };
        helm.rebuild(&Default::default());
        helm
    }

    /// Merge a batch from the store; `namespaces` is the cluster's choice.
    pub fn apply(&mut self, updates: &[Update], namespaces: &std::collections::BTreeSet<String>) {
        let mut changed = false;
        for update in updates.iter().filter(|update| Some(&update.query) == self.query.as_ref()) {
            for object in &update.applied {
                let key = ObjKey::of(object);
                // A revision is written once; only its labels change after.
                self.secrets.insert(key, object.clone());
            }
            for key in &update.deleted {
                self.secrets.remove(key);
                self.decoded.remove(key);
                self.asked.remove(key);
            }
            if let Some(status) = &update.status {
                self.status = status.clone();
            }
            changed = true;
        }
        if changed {
            self.rebuild(namespaces);
        }
        if let Some(live) = self.detail.as_mut().and_then(|detail| detail.live.as_mut()) {
            live.apply(updates);
        }
        if let Some(live) = self.run.as_mut().and_then(|run| run.live.as_mut()) {
            live.apply(updates);
        }
    }

    /// Whether something goes on that must outlive the section being
    /// left: a command that runs, or its page that was not put away.
    pub fn is_busy(&self) -> bool {
        self.running || self.run.is_some()
    }

    /// Start `action` on `target`: the command is followed from here on.
    fn start(&mut self, action: CliAction, target: cli::Target, label: String, now: i64) -> Effect {
        self.running = true;
        self.run = Some(run::Run::new(action.clone(), target.clone(), now));
        self.sync_run();
        Effect::Run(action, target, label)
    }

    /// The command that runs follows the objects of its release: those
    /// of the newest revision the cluster keeps, with the chart's hooks.
    /// A revision Helm stores while it works takes over; a release that
    /// is gone leaves what was followed, so an uninstall shows its
    /// objects go.
    fn sync_run(&mut self) {
        let Some(run) = &self.run else { return };
        let place = (run.target.namespace.clone(), run.target.name.clone());
        let followed = run.live.as_ref().map(|live| live.revision);
        let Some((revision, _, key)) = self.revisions().get(&place).and_then(|kept| kept.last().cloned()) else {
            return;
        };
        if followed == Some(revision) {
            return;
        }
        let Some(Ok(release)) = self.decode(&key) else { return };
        let mut objects = plancia_helm::manifest_objects(&release.manifest);
        // The hooks Helm creates around the command; one it deletes as
        // soon as it succeeded would only ever read as not there.
        for hook in &release.hooks {
            let fleeting = hook.delete_policies.iter().any(|policy| policy == "hook-succeeded");
            if !fleeting && hook.events.iter().any(|event| event != "test") {
                objects.extend(plancia_helm::manifest_objects(&hook.manifest));
            }
        }
        let Some(run) = &mut self.run else { return };
        let before = run.live.take();
        run.live = Some(live::Live::open(&self.store, &self.catalog, &place.0, revision, &objects, before));
    }

    /// Follow the objects of the revision shown while the Resources tab
    /// shows them, and let them go when it does not.
    fn sync_live(&mut self) {
        let Some(detail) = &mut self.detail else { return };
        if detail.tab != Tab::Resources || detail.release.is_none() {
            detail.live = None;
            return;
        }
        if detail.live.as_ref().is_some_and(|live| live.revision == detail.revision) {
            return;
        }
        let before = detail.live.take();
        let mut live =
            live::Live::open(&self.store, &self.catalog, &detail.namespace, detail.revision, &detail.resources, before);
        live.sort_by(self.resources_sort);
        detail.live = Some(live);
    }

    /// Put the releases that show in the order of the sorted column.
    fn arrange(&mut self) {
        let rows = &self.rows;
        crate::sorting::rows(
            &mut self.shown,
            self.sort,
            |&at, column| rows[at].sort_key(column),
            |&at| rows[at].name.clone(),
        );
    }

    /// The revision a Secret holds, decoded: at once when it is small or
    /// already known, and `None` while a big one is decoded away from
    /// the UI, which is asked for here and heard as [`Event::Decoded`].
    fn decode(&mut self, key: &ObjKey) -> Option<Result<Arc<Release>, String>> {
        if let Some(known) = self.decoded.get(key) {
            return Some(known.clone());
        }
        let Some(secret) = self.secrets.get(key) else {
            return Some(Err("the revision is gone".to_string()));
        };
        let stored = secret.data.pointer("/data/release").and_then(|text| text.as_str()).map_or(0, str::len);
        if stored >= BACKGROUND_FROM {
            if self.asked.insert(key.clone()) {
                self.reads.push(Reading::Decode(key.clone(), secret.clone()));
            }
            return None;
        }
        let decoded = plancia_helm::decode(secret).map(Arc::new);
        self.decoded.insert(key.clone(), decoded.clone());
        Some(decoded)
    }

    /// The work that is waiting to be done away from the UI. Whoever
    /// takes it runs each ([`Reading::run`]) and sends back its event.
    pub fn take_reads(&mut self) -> Vec<Reading> {
        std::mem::take(&mut self.reads)
    }

    /// The Secrets of each release, by namespace and name, newest last.
    fn revisions(&self) -> Revisions {
        let mut releases: Revisions = BTreeMap::new();
        for (key, secret) in &self.secrets {
            if let Some(revision) = plancia_helm::revision(secret) {
                let entry = releases.entry((revision.namespace, revision.name)).or_default();
                entry.push((revision.revision, revision.status, key.clone()));
            }
        }
        for revisions in releases.values_mut() {
            revisions.sort();
        }
        releases
    }

    /// The side panel for the release of `row`, on the tab the panel
    /// showed last.
    fn detail_of(&self, row: Row) -> Detail {
        Detail {
            namespace: row.namespace,
            name: row.name,
            tab: self.detail.as_ref().map_or(Tab::Summary, |detail| detail.tab),
            revision: row.revision,
            follow: true,
            release: None,
            error: None,
            reading: false,
            comparing: None,
            computed: false,
            values: CodeDoc::default(),
            manifest: CodeDoc::default(),
            offset: 0.0,
            history: Vec::new(),
            resources: Vec::new(),
            live: None,
            compared: None,
        }
    }

    /// Open the side panel on this release as soon as the list holds it:
    /// a pinned release was pressed. The filter is emptied, so that it
    /// does not hide the release.
    pub fn open_when_listed(&mut self, namespace: &str, name: &str, namespaces: &std::collections::BTreeSet<String>) {
        self.filter.clear();
        self.reveal = Some((namespace.to_string(), name.to_string()));
        self.rebuild(namespaces);
    }

    /// Make the rows again from the Secrets, and bring the side panel up
    /// to date with its release.
    pub fn rebuild(&mut self, namespaces: &std::collections::BTreeSet<String>) {
        let releases = self.revisions();
        let mut rows = Vec::with_capacity(releases.len());
        for ((namespace, name), revisions) in &releases {
            let Some((revision, status, key)) = revisions.last() else { continue };
            let read = self.decode(key);
            let reading = read.is_none();
            let newest = read.and_then(Result::ok);
            let field = |pick: fn(&Release) -> &String| newest.as_deref().map(pick).cloned().unwrap_or_default();
            rows.push(Row {
                namespace: namespace.clone(),
                name: name.clone(),
                revision: *revision,
                status: status.clone(),
                chart: field(|release| &release.chart),
                chart_version: field(|release| &release.chart_version),
                app_version: field(|release| &release.app_version),
                updated: newest.as_ref().and_then(|release| release.updated),
                revisions: revisions.len(),
                reading,
            });
        }
        self.rows = rows;
        let filter = self.filter.trim().to_lowercase();
        self.shown = (0..self.rows.len())
            .filter(|&at| {
                let row = &self.rows[at];
                (namespaces.is_empty() || namespaces.contains(&row.namespace))
                    && (filter.is_empty()
                        || [&row.name, &row.namespace, &row.chart, &row.status]
                            .iter()
                            .any(|text| text.to_lowercase().contains(&filter)))
            })
            .collect();
        self.arrange();
        // The release a pin asked for, now that it is listed.
        let wanted = self.reveal.as_ref().and_then(|(namespace, name)| {
            let mut shown = self.shown.iter().map(|&at| &self.rows[at]);
            shown.find(|row| row.namespace == *namespace && row.name == *name).cloned()
        });
        if let Some(row) = wanted {
            self.reveal = None;
            let open = self.detail.as_ref().is_some_and(|d| d.namespace == row.namespace && d.name == row.name);
            if !open {
                self.detail = Some(self.detail_of(row));
            }
        }
        self.sync_detail(&releases);
        self.sync_live();
        self.sync_run();
    }

    /// The side panel follows its release: a new revision becomes the one
    /// shown when the newest was, and the history is read again.
    fn sync_detail(&mut self, releases: &Revisions) {
        let Some(detail) = &self.detail else { return };
        let (place, shown) = ((detail.namespace.clone(), detail.name.clone()), detail.revision);
        let Some(revisions) = releases.get(&place) else {
            // Uninstalled: the panel goes with it.
            self.detail = None;
            return;
        };
        let newest = revisions.last().map_or(0, |(revision, ..)| *revision);
        let follow = self.detail.as_ref().is_some_and(|detail| detail.follow);
        // The history says more than the labels of the Secrets only
        // while its tab shows: every revision is decoded for it.
        let whole = self.detail.as_ref().is_some_and(|detail| detail.tab == Tab::History);
        let history: Vec<HistoryEntry> = revisions
            .iter()
            .rev()
            .map(|(revision, status, key)| {
                let release = if whole { self.decode(key).and_then(Result::ok) } else { None };
                HistoryEntry {
                    revision: *revision,
                    status: status.clone(),
                    chart_version: release.as_ref().map(|r| r.chart_version.clone()).unwrap_or_default(),
                    app_version: release.as_ref().map(|r| r.app_version.clone()).unwrap_or_default(),
                    updated: release.as_ref().and_then(|r| r.updated),
                    description: release.as_ref().map(|r| r.description.clone()).unwrap_or_default(),
                }
            })
            .collect();
        let target = if follow || !revisions.iter().any(|(revision, ..)| *revision == shown) { newest } else { shown };
        let key = revisions.iter().find(|(revision, ..)| *revision == target).map(|(.., key)| key.clone());
        let read = key.as_ref().map(|key| self.decode(key));
        let Some(detail) = &mut self.detail else { return };
        detail.history = history;
        detail.follow = target == newest;
        if detail.revision != target || detail.release.is_none() {
            if detail.revision != target {
                detail.compared = None;
            }
            detail.revision = target;
            match (key, read) {
                (Some(key), Some(Some(Ok(release)))) => {
                    // What a big manifest shows is made ready away from
                    // the UI, and the panel says it is being read.
                    let ready = match self.prepared.take() {
                        Some((of, prepared)) if of == key => Some(prepared),
                        other => {
                            self.prepared = other;
                            None
                        }
                    };
                    let (objects, manifest) = match ready {
                        Some(prepared) => (prepared.objects, prepared.manifest),
                        None if release.manifest.len() >= BIG_MANIFEST => {
                            detail.reading = true;
                            if self.preparing.as_ref() != Some(&key) {
                                self.preparing = Some(key.clone());
                                self.reads.push(Reading::Prepare(key, release));
                            }
                            return;
                        }
                        None => (plancia_helm::manifest_objects(&release.manifest), CodeDoc::new(&release.manifest)),
                    };
                    detail.error = None;
                    detail.reading = false;
                    detail.resources = objects;
                    detail.manifest = manifest;
                    detail.release = Some(release);
                    detail.show_values();
                }
                (_, Some(Some(Err(error)))) => {
                    detail.reading = false;
                    detail.error = Some(error);
                }
                // Being decoded: the panel waits for it.
                (_, Some(None)) => detail.reading = true,
                _ => {
                    detail.reading = false;
                    detail.error = Some("the revision is gone".to_string());
                }
            }
        }
    }

    /// The releases that show.
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    /// All the releases of the cluster.
    pub fn total(&self) -> usize {
        self.rows.len()
    }

    pub fn row(&self, position: usize) -> Option<&Row> {
        self.shown.get(position).map(|&at| &self.rows[at])
    }

    /// Whether the row at a position is the one in the side panel.
    pub fn is_selected(&self, position: usize) -> bool {
        match (&self.detail, self.row(position)) {
            (Some(detail), Some(row)) => detail.namespace == row.namespace && detail.name == row.name,
            _ => false,
        }
    }

    fn target(&self, kubeconfig: &std::path::Path, context: &str) -> Option<cli::Target> {
        let detail = self.detail.as_ref()?;
        Some(cli::Target {
            name: detail.name.clone(),
            namespace: detail.namespace.clone(),
            kubeconfig: kubeconfig.to_path_buf(),
            context: context.to_string(),
        })
    }

    /// Ask `helm` what the install page wants to know, if it is there.
    fn jobs(&self, jobs: Vec<install::Job>) -> Effect {
        if self.helm.is_none() || jobs.is_empty() { Effect::None } else { Effect::Jobs(jobs) }
    }

    /// Something done on the install page.
    fn plan_event(&mut self, event: install::Event, kubeconfig: &std::path::Path, context: &str, now: i64) -> Effect {
        let Some(plan) = &mut self.plan else { return Effect::None };
        match event {
            install::Event::Preview => {
                if plan.problem().is_some() || plan.previewing || self.helm.is_none() {
                    return Effect::None;
                }
                match write_values(plan.values.text()) {
                    Ok(path) => Effect::Jobs(vec![plan.preview_job(path, kubeconfig, context)]),
                    Err(error) => {
                        let said = format!("The values could not be written to a file: {error}");
                        self.toasts.push(toast::Kind::Failure, said, now);
                        Effect::None
                    }
                }
            }
            install::Event::Run => self.deploy(false, kubeconfig, context, now),
            // Values that were written are not dropped without a word.
            install::Event::Back if plan.is_dirty() => {
                self.ask = Some(Ask::Small(Small::Leave));
                Effect::None
            }
            // A repository is the computer's, not Plancia's: ask first.
            install::Event::RemoveRepo(name) => {
                if !plan.repo_busy {
                    self.ask = Some(Ask::Small(Small::ForgetRepo(name)));
                }
                Effect::None
            }
            // A login that is forgotten cannot be read back: ask too.
            install::Event::ForgetRegistry(host) => {
                self.ask = Some(Ask::Small(Small::ForgetRegistry(host)));
                Effect::None
            }
            // The Preview step asks Helm by itself when it has nothing
            // current to show.
            event @ (install::Event::Step(_) | install::Event::Next) => {
                let effect = plan.update(event);
                if plan.wants_preview() {
                    return self.plan_event(install::Event::Preview, kubeconfig, context, now);
                }
                match effect {
                    install::Effect::Jobs(jobs) => self.jobs(jobs),
                    _ => Effect::None,
                }
            }
            event => match plan.update(event) {
                install::Effect::None => Effect::None,
                install::Effect::Copy(text) => {
                    self.toasts.push(toast::Kind::Success, "Copied", now);
                    Effect::Copy(text)
                }
                install::Effect::Scroll(pixels) => Effect::Scroll(pixels),
                install::Effect::Editor(effect) => Effect::Editor(effect),
                install::Effect::Jobs(jobs) => self.jobs(jobs),
                install::Effect::Login(change, jobs) => Effect::Login(change, jobs),
                install::Effect::Run => self.deploy(false, kubeconfig, context, now),
                install::Effect::Close => {
                    self.plan = None;
                    Effect::None
                }
            },
        }
    }

    /// Install the chart of the page, or upgrade its release. On a
    /// protected cluster either is asked about first (`confirmed` says
    /// it was): a plain question, not the cluster's name, as for what
    /// changes the cluster without deleting. On any other cluster
    /// neither asks.
    fn deploy(&mut self, confirmed: bool, kubeconfig: &std::path::Path, context: &str, now: i64) -> Effect {
        let Some(plan) = &mut self.plan else { return Effect::None };
        if self.running || self.helm.is_none() || plan.problem().is_some() {
            return Effect::None;
        }
        let target = plan.target(kubeconfig, context);
        if self.protect.is_protected() && !confirmed {
            let sentence = match plan.is_install() {
                true => "Helm installs the chart as a new release in this protected cluster.",
                false => "Helm upgrades the release in this protected cluster to the chart and the values of the page.",
            };
            self.ask = Some(Ask::Deploy(Confirm {
                title: format!("{} {}?", plan.verb(), target.name),
                namespace: Some(target.namespace.clone()),
                cluster: context.to_string(),
                sentence: sentence.to_string(),
                objects: vec![plan.command(kubeconfig, context)],
                action: format!("{} {}", plan.verb(), target.name),
                destructive: false,
            }));
            return Effect::None;
        }
        // The values go to helm in a file only this user can read; it
        // is deleted when the command has ended.
        match write_values(plan.values.text()) {
            Ok(path) => {
                plan.failure = None;
                let (action, label) = (plan.action(path), plan.verb().to_string());
                self.start(action, target, label, now)
            }
            Err(error) => {
                let said = format!("The values could not be written to a file: {error}");
                self.toasts.push(toast::Kind::Failure, said, now);
                Effect::None
            }
        }
    }

    /// Something the user did. `namespaces` is the cluster's choice,
    /// `kubeconfig` and `context` say where the cluster is, for commands.
    pub fn update(
        &mut self,
        event: Event,
        namespaces: &std::collections::BTreeSet<String>,
        kubeconfig: &std::path::Path,
        context: &str,
        now: i64,
    ) -> Effect {
        // A read-only cluster has no rollback, uninstall or upgrade:
        // the buttons are disabled, and a key or a dev hook is told so.
        if self.protect.read_only
            && matches!(
                event,
                Event::Rollback(_)
                    | Event::Uninstall
                    | Event::Upgrade
                    | Event::Install
                    | Event::Confirm
                    | Event::Plan(install::Event::Run | install::Event::Preview)
            )
        {
            self.ask = None;
            self.toasts.push(toast::Kind::Failure, crate::protect::refusal("Helm was not run"), now);
            return Effect::None;
        }
        match event {
            Event::Filter(filter) => {
                self.filter = filter;
                self.rebuild(namespaces);
            }
            Event::Sort(column) => {
                crate::sorting::pressed(&mut self.sort, column);
                self.rebuild(namespaces);
            }
            Event::SortResources(column) => {
                crate::sorting::pressed(&mut self.resources_sort, column);
                if let Some(live) = self.detail.as_mut().and_then(|detail| detail.live.as_mut()) {
                    live.sort_by(self.resources_sort);
                }
            }
            Event::Select(position) => {
                let Some(row) = self.row(position).cloned() else { return Effect::None };
                // A press on the open release closes its panel.
                if self.is_selected(position) {
                    self.detail = None;
                    return Effect::None;
                }
                self.detail = Some(self.detail_of(row));
                self.rebuild(namespaces);
            }
            Event::Close => {
                self.detail = None;
                self.prepared = None;
            }
            Event::Show(tab) => {
                if let Some(detail) = &mut self.detail {
                    detail.tab = tab;
                    detail.offset = 0.0;
                }
                // The History tab reads every revision; the others follow.
                if tab == Tab::History {
                    self.rebuild(namespaces);
                }
                self.sync_live();
            }
            Event::Decoded(key, decoded) => {
                self.asked.remove(&key);
                // A revision that was deleted meanwhile is not kept.
                if self.secrets.contains_key(&key) {
                    self.decoded.insert(key, decoded);
                    self.rebuild(namespaces);
                    // A comparison that waited for this revision.
                    let waiting = self.detail.as_ref().and_then(|detail| detail.comparing);
                    if let Some(with) = waiting {
                        self.compare(Some(with));
                    }
                }
            }
            Event::Prepared(key, handoff) => {
                if self.preparing.as_ref() == Some(&key) {
                    self.preparing = None;
                }
                if let Some(prepared) = handoff.take() {
                    self.prepared = Some((key, prepared));
                    self.rebuild(namespaces);
                }
            }
            Event::Computed(computed) => {
                if let Some(detail) = &mut self.detail {
                    detail.computed = computed;
                    detail.show_values();
                }
            }
            Event::Revision(revision) => {
                if let Some(detail) = &mut self.detail {
                    detail.revision = revision;
                    detail.release = None;
                    // A revision that was chosen stays until another is.
                    detail.follow = false;
                }
                self.rebuild(namespaces);
            }
            Event::Compare(with) => self.compare(with),
            Event::Code(action) => {
                let Some(detail) = &mut self.detail else { return Effect::None };
                if let Some(pixels) = plancia_ui::code::scroll_delta(&action) {
                    return Effect::Scroll(pixels);
                }
                match detail.tab {
                    Tab::Manifest => detail.manifest.perform(action),
                    _ => detail.values.perform(action),
                }
            }
            Event::Fold(line) => {
                if let Some(detail) = &mut self.detail {
                    match detail.tab {
                        Tab::Manifest => detail.manifest.toggle(line),
                        _ => detail.values.toggle(line),
                    }
                }
            }
            Event::Scrolled(offset) => {
                if let Some(detail) = &mut self.detail {
                    detail.offset = offset;
                }
            }
            Event::Toggle(position) => {
                if let Some(live) = self.detail.as_mut().and_then(|detail| detail.live.as_mut()) {
                    live.toggle(position);
                }
            }
            Event::Listed(offset) => {
                if let Some(live) = self.detail.as_mut().and_then(|detail| detail.live.as_mut()) {
                    live.offset = offset;
                }
            }
            Event::Wheel(pixels) => return Effect::Scroll(pixels),
            Event::Copy(text) => {
                self.toasts.push(toast::Kind::Success, "Copied", now);
                return Effect::Copy(text);
            }
            Event::Rollback(revision) => {
                if let Some(target) = self.target(kubeconfig, context) {
                    let action = CliAction::Rollback(revision);
                    let ask = Confirm {
                        title: format!("Roll back {} to revision {revision}?", target.name),
                        namespace: Some(target.namespace.clone()),
                        cluster: context.to_string(),
                        sentence: "Helm deploys that revision again as a new one.".to_string(),
                        objects: vec![cli::command_line(&action, &target)],
                        action: format!("Roll back to revision {revision}"),
                        destructive: false,
                    };
                    self.ask = Some(Ask::Confirm { ask, action });
                }
            }
            Event::Uninstall => {
                if let Some(target) = self.target(kubeconfig, context) {
                    let action = CliAction::Uninstall;
                    let ask = Confirm {
                        title: format!("Uninstall {}?", target.name),
                        namespace: Some(target.namespace.clone()),
                        cluster: context.to_string(),
                        sentence: "Helm deletes everything the release installed. This cannot be undone.".to_string(),
                        objects: vec![cli::command_line(&action, &target)],
                        action: format!("Uninstall {}", target.name),
                        destructive: true,
                    };
                    self.ask = Some(Ask::Confirm { ask, action });
                }
            }
            Event::Upgrade => {
                if let Some(release) = self.detail.as_ref().and_then(|detail| detail.release.clone()) {
                    let (plan, jobs) = install::Plan::upgrade(release);
                    self.plan = Some(plan);
                    return self.jobs(jobs);
                }
            }
            Event::Install => {
                // In the first of the chosen namespaces, until the user
                // says another.
                let namespace = namespaces.iter().next().map_or("default", String::as_str);
                let (plan, jobs) = install::Plan::install(namespace);
                self.plan = Some(plan);
                return self.jobs(jobs);
            }
            Event::Plan(event) => return self.plan_event(event, kubeconfig, context, now),
            Event::Cancel => self.ask = None,
            Event::Confirm => {
                // Leaving the page is answered whatever helm does.
                if matches!(self.ask, Some(Ask::Small(Small::Leave))) {
                    self.ask = None;
                    self.plan = None;
                    return Effect::None;
                }
                if self.running || self.helm.is_none() {
                    return Effect::None;
                }
                match self.ask.take() {
                    Some(Ask::Confirm { action, .. }) => {
                        let Some(target) = self.target(kubeconfig, context) else { return Effect::None };
                        let label = action.verb().to_string();
                        return self.start(action, target, label, now);
                    }
                    Some(Ask::Deploy(_)) => return self.deploy(true, kubeconfig, context, now),
                    Some(Ask::Small(Small::Leave)) => self.plan = None,
                    Some(Ask::Small(Small::ForgetRepo(name))) => {
                        if let Some(plan) = &mut self.plan {
                            return match plan.update(install::Event::RemoveRepo(name)) {
                                install::Effect::Jobs(jobs) => self.jobs(jobs),
                                _ => Effect::None,
                            };
                        }
                    }
                    Some(Ask::Small(Small::ForgetRegistry(host))) => {
                        let change = install::Change::Forget(plancia_core::HelmKind::Registry, host);
                        return Effect::Login(change, Vec::new());
                    }
                    None => {}
                }
            }
            Event::Said(line) => {
                if let Some(run) = &mut self.run {
                    run.hear(line);
                }
            }
            Event::RunOutput(event) => {
                use plancia_ui::output::Effect as Did;
                let Some(run) = &mut self.run else { return Effect::None };
                match run.output.update(event) {
                    Did::None => {}
                    Did::Copy(text) => {
                        self.toasts.push(toast::Kind::Success, "Copied", now);
                        return Effect::Copy(text);
                    }
                    Did::Scroll(pixels) => return Effect::ScrollRun(pixels),
                }
            }
            Event::ShowRun(show) => {
                if let Some(run) = &mut self.run {
                    run.hidden = !show;
                }
            }
            Event::CloseRun => {
                if !self.running {
                    self.run = None;
                }
            }
            Event::RunToggle(position) => {
                if let Some(live) = self.run.as_mut().and_then(|run| run.live.as_mut()) {
                    live.toggle(position);
                }
            }
            Event::RunListed(offset) => {
                if let Some(live) = self.run.as_mut().and_then(|run| run.live.as_mut()) {
                    live.offset = offset;
                }
            }
            Event::Ran(label, result) => {
                self.running = false;
                // The page of the command stays when it failed, and
                // after an uninstall, whose objects may take their time
                // to go or be held back; otherwise it has done its part.
                let keep = match (&result, &mut self.run) {
                    (Err(_), Some(run)) => {
                        run.hidden = false;
                        true
                    }
                    (Ok(_), Some(run)) => run.is_uninstall() && !run.hidden,
                    (_, None) => false,
                };
                match &mut self.run {
                    Some(run) if keep => run.ended = Some((now, result.clone())),
                    _ => self.run = None,
                }
                // The page of an install or an upgrade closes when Helm
                // is done, on the new release, and stays with what Helm
                // said when it failed.
                if self.plan.as_ref().is_some_and(|plan| plan.verb() == label) {
                    match &result {
                        Ok(_) => {
                            if let Some(plan) = self.plan.take().filter(install::Plan::is_install) {
                                self.open_when_listed(plan.namespace.trim(), plan.name.trim(), namespaces);
                            }
                        }
                        Err(error) => {
                            if let Some(plan) = &mut self.plan {
                                plan.failure = Some(error.clone());
                            }
                        }
                    }
                }
                match result {
                    Ok(said) => {
                        let line = said.lines().next().unwrap_or_default();
                        let text = if line.is_empty() { format!("{label}: done") } else { line.to_string() };
                        self.toasts.push(toast::Kind::Success, text, now);
                    }
                    // The page of the command says it itself, in full.
                    Err(_) if self.run.is_some() => {}
                    Err(error) => {
                        let line = error.lines().next().unwrap_or_default().to_string();
                        self.toasts.push(toast::Kind::Failure, format!("{label} failed: {line}"), now);
                    }
                }
            }
            Event::DismissToast(id) => self.toasts.dismiss(id),
            Event::HoverToast(id, hovered) => self.toasts.hover(id, hovered, now),
        }
        Effect::None
    }

    /// Whether the question on screen wants the name of the cluster
    /// typed: rolling back and uninstalling on a protected cluster.
    pub fn guarded(&self) -> bool {
        self.protect.is_protected() && matches!(self.ask, Some(Ask::Confirm { .. }))
    }

    /// Compare the revision shown with another one of the release.
    fn compare(&mut self, with: Option<i64>) {
        let Some(detail) = &self.detail else { return };
        let (Some(with), Some(shown)) = (with, detail.release.clone()) else {
            if let Some(detail) = &mut self.detail {
                detail.compared = None;
            }
            return;
        };
        let place = (detail.namespace.clone(), detail.name.clone());
        let key = self.revisions().get(&place).and_then(|revisions| {
            revisions.iter().find(|(revision, ..)| *revision == with).map(|(.., key)| key.clone())
        });
        let other = match key.map(|key| self.decode(&key)) {
            Some(Some(Ok(other))) => other,
            // Being decoded: the comparison is made when it is there.
            Some(None) => {
                if let Some(detail) = &mut self.detail {
                    detail.comparing = Some(with);
                }
                return;
            }
            _ => return,
        };
        // From the older to the newer, whichever is shown.
        let (old, new) = if other.revision < shown.revision { (&other, &shown) } else { (&shown, &other) };
        let values =
            plancia_helm::diff(&plancia_helm::to_yaml(&old.values), &plancia_helm::to_yaml(&new.values), CONTEXT);
        let manifest = plancia_helm::diff(&old.manifest, &new.manifest, CONTEXT);
        if let Some(detail) = &mut self.detail {
            detail.compared = Some((with, values, manifest));
            detail.comparing = None;
        }
    }

    /// Time passed: toasts whose time is up go away.
    pub fn tick(&mut self, now: i64) {
        self.toasts.tick(now);
    }
}

impl Detail {
    /// Put the values that are asked for into the code view.
    fn show_values(&mut self) {
        let Some(release) = &self.release else { return };
        let values = if self.computed {
            plancia_helm::merged(&release.defaults, &release.values)
        } else {
            release.values.clone()
        };
        self.values.set_source(&plancia_helm::to_yaml(&values));
    }
}

/// Write the values of an upgrade to a file of their own.
fn write_values(text: &str) -> std::io::Result<PathBuf> {
    use std::io::Write;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let count = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("plancia-values-{}-{count}.yaml", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(&path)?.write_all(text.as_bytes())?;
    Ok(path)
}
