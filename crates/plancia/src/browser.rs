//! The resource browser of one cluster tab: the kinds the cluster serves,
//! the list on screen and the detail of the selected row.
//!
//! This is the model only. It turns the store's batches into table rows,
//! keeps them filtered and sorted, and says what the detail panel shows;
//! `app` starts the tasks and `view` draws it.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use iced::keyboard;
use iced::widget::text_editor;
use plancia_core::object::{self, Summary, age};
use plancia_core::{
    ApiCatalog, CellValue, DynamicObject, Level, ListView, ObjKey, Operation, PrinterColumn, ResourceKind,
    ResourceStore, Schema, Scope, Size, Update, WatchHandle, WatchStatus, yaml,
};
use plancia_ui::code::CodeDoc;
use plancia_ui::editor::{self, Editor};
use plancia_ui::space::SPACE_3;
use plancia_ui::table::{Align, Column, ColumnWidth, Sort};
use plancia_ui::toast::{self, Toasts};
use plancia_ui::{drawer, picker};

use crate::section::Section;

pub mod logs;
mod related;
pub mod secret;
mod tree;

pub use related::Related;

#[cfg(test)]
pub use tree::EVERYWHERE_NOTE;
pub use tree::{LineId, LineRef, NOTE};

impl List {
    /// How the object of a line stands, in the words of its own kind.
    pub fn status_of(&self, line: &LineRef<'_>) -> Option<(Level, String)> {
        self.view_of(line.kind).and_then(|view| row_status(view, &view.cells(line.object)))
    }
}

/// What the cluster serves, once asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Api {
    NotLoaded,
    Loading,
    Loaded(ApiCatalog),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailTab {
    Summary,
    Yaml,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailState {
    /// The list only has metadata; the whole object is being read.
    Loading,
    Ready,
    Failed(String),
}

/// The label of the property that holds the creation time.
pub const CREATED: &str = "Created";

/// One property of the selected object: a label and a value that can be
/// selected and copied.
#[derive(Debug)]
pub struct Property {
    pub label: &'static str,
    pub value: text_editor::Content,
    /// Show the value in the monospace font.
    pub mono: bool,
}

/// Where an edit of an object's YAML stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditState {
    /// The object is being read whole, to edit its latest version.
    Loading,
    Editing,
    /// The server is asked whether it would accept the text.
    Checking,
    /// It would: nothing was changed yet.
    Checked,
    Applying,
    /// The text is not valid YAML, or the server refused it.
    Failed(String),
}

/// The YAML of the selected object while it is being edited.
#[derive(Debug)]
pub struct Edit {
    pub editor: Editor,
    pub state: EditState,
    /// The fields of the object's kind, once the cluster has said them:
    /// the editor checks the text against them and offers them.
    schema: Option<Arc<Schema>>,
}

/// What the user does with the YAML editor.
#[derive(Debug, Clone)]
pub enum EditEvent {
    Begin,
    Cancel,
    /// Something done in the editor: typing, a key, the wheel.
    Editor(editor::Event),
    /// Ask the server to check the text without storing it.
    Validate,
    Apply,
}

/// One entry of the data of a ConfigMap or a Secret.
#[derive(Debug)]
pub struct DataEntry {
    pub key: String,
    pub value: text_editor::Content,
    /// A value of a Secret that is not text, in words: "Binary, 2 bytes".
    pub binary: Option<String>,
}

/// The selected object, as the detail panel shows it.
#[derive(Debug)]
pub struct Detail {
    /// The kind of the object: the list's, or that of a line under a row.
    pub kind: ResourceKind,
    pub key: ObjKey,
    /// The list holds only a part of the object (its metadata, or what is
    /// kept of a kind that comes in thousands): the whole is read from the
    /// cluster.
    partial: bool,
    pub tab: DetailTab,
    pub state: DetailState,
    pub summary: Summary,
    /// How the object stands, in the words of its list: the first status
    /// cell of its row.
    pub status: Option<(Level, String)>,
    /// The properties of `summary`, as selectable text.
    pub properties: Vec<Property>,
    pub yaml: CodeDoc,
    /// The vertical scroll offset of the YAML view.
    pub yaml_offset: f32,
    /// The resource version `summary` and `yaml` were made from.
    version: Option<String>,
    /// The object was deleted while the panel was open.
    pub deleted: bool,
    /// The YAML being edited, while it is.
    pub edit: Option<Edit>,
    /// The ports the containers of a pod declare, as `(container, name,
    /// port, protocol)`: what can be forwarded.
    pub ports: Vec<(String, String, u16, String)>,
    /// The container a shell opens in: the selected one, or the pod's
    /// first that is not an init container. `None` for what is not a pod.
    pub shell_in: Option<String>,
    /// The service account the Access view can be asked about, as
    /// `(namespace, name)`: the object itself, or the one a pod runs as
    /// once the whole pod was read.
    pub account: Option<(String, String)>,
    /// The containers whose logs can be read: none for an object without
    /// pods, which then has no Logs action.
    pub log_sources: Vec<logs::Source>,
    /// The panel is about one container of a pod: its name.
    container: Option<String>,
    /// How many containers the pod has; 0 for what is not a pod.
    containers: usize,
    /// The events about the object: not asked yet, or what came back.
    pub events: Option<Result<Vec<plancia_core::ObjectEvent>, String>>,
    /// What the object used over the last day, from Prometheus: not
    /// asked (the cluster has none, or no history is kept of the kind),
    /// asked, or what came back.
    pub usage: Option<Result<plancia_core::prometheus::Usage, String>>,
    pub usage_asked: bool,
    /// When the events were last asked for, in Unix seconds.
    events_asked: i64,
    /// The version of the object they were asked for.
    events_version: Option<String>,
    /// The data of a ConfigMap or a Secret, and whether a Secret's values
    /// show: they are hidden until asked for.
    pub data: Vec<DataEntry>,
    pub revealed: bool,
    /// The keys of a Secret whose values show one by one.
    pub shown: BTreeSet<String>,
    /// The values of a Secret while they are edited.
    pub secret: Option<secret::SecretEdit>,
    /// The pods of a node, as a honeycomb: for a row of the list of nodes.
    pub pods: Option<crate::pods::PodComb>,
    /// What the object owns, names and is used by.
    pub related: Related,
    /// What traffic has to do with the object: who sends to a Service,
    /// what an Ingress or a route sends to. `None` for other kinds.
    pub traffic: Option<crate::traffic::Panel>,
    /// What the kind of the object has to say about it, in groups: when
    /// a certificate ends, what an autoscaler measures.
    pub facts: Vec<plancia_core::facts::Group>,
}

impl Detail {
    /// The logs of the object, for a tab of the dock: its name and the
    /// containers to read. `None` for an object without pods.
    pub fn logs_tab(&self) -> Option<(String, Vec<logs::Source>)> {
        let title = crate::dock::title(&self.key.name, self.container.as_deref(), self.containers);
        (!self.log_sources.is_empty()).then(|| (title, self.log_sources.clone()))
    }

    /// A shell in the pod, for a tab of the dock: its name, the pod and
    /// the container. `None` for what is not a pod.
    pub fn shell_tab(&self) -> Option<(String, ObjKey, String)> {
        let container = self.shell_in.clone()?;
        let title = crate::dock::title(&self.key.name, Some(&container), self.containers);
        Some((title, self.key.clone(), container))
    }

    /// Whether the object is a node: it has a shell of its own kind.
    pub fn is_node(&self) -> bool {
        self.kind.is("", "Node")
    }

    /// Whether the object is a Secret: its values are not shown in passing.
    pub fn is_secret(&self) -> bool {
        self.kind.is("", "Secret")
    }

    /// Whether the YAML of the object or the values of a Secret are being
    /// edited: the panel then stays on its object.
    pub fn is_editing(&self) -> bool {
        self.edit.is_some() || self.secret.is_some()
    }

    /// Whether the value of the entry at this position of the data shows.
    pub fn shows(&self, at: usize) -> bool {
        !self.is_secret() || self.revealed || self.data.get(at).is_some_and(|entry| self.shown.contains(&entry.key))
    }

    fn new(kind: ResourceKind, key: ObjKey, tab: DetailTab) -> Self {
        Self {
            kind,
            partial: false,
            key,
            tab,
            state: DetailState::Loading,
            summary: Summary::default(),
            status: None,
            properties: Vec::new(),
            yaml: CodeDoc::default(),
            yaml_offset: 0.0,
            version: None,
            deleted: false,
            edit: None,
            shell_in: None,
            account: None,
            ports: Vec::new(),
            log_sources: Vec::new(),
            container: None,
            containers: 0,
            events: None,
            usage: None,
            usage_asked: false,
            events_asked: 0,
            events_version: None,
            data: Vec::new(),
            revealed: false,
            shown: BTreeSet::new(),
            secret: None,
            pods: None,
            related: Related::default(),
            traffic: None,
            facts: Vec::new(),
        }
    }

    /// Show `object` of `kind`. Does nothing when it is the version
    /// already shown, so a selection survives unrelated batches; a new
    /// version keeps the folded blocks of the YAML.
    pub fn show(&mut self, object: &DynamicObject, now: i64) {
        let kind = &self.kind.clone();
        self.state = DetailState::Ready;
        self.deleted = false;
        if self.version.is_some() && self.version == object.metadata.resource_version {
            return;
        }
        self.version = object.metadata.resource_version.clone();
        self.summarise(kind, object, now);
        self.facts = plancia_core::facts::facts(kind, object, now);
        self.related.show(object);
        if let Some(traffic) = &mut self.traffic {
            traffic.show(object);
        }
        self.yaml.set_source(&yaml::to_yaml(object));
        if kind.is("", "Pod") {
            self.ports = plancia_core::forward::container_ports(object);
            // The list keeps a part of a pod only: the account is known
            // when the whole pod arrives.
            let account = object.data.pointer("/spec/serviceAccountName").and_then(serde_json::Value::as_str);
            self.account = self.key.namespace.clone().zip(account.map(str::to_string));
        }
        if kind.is("", "ServiceAccount") {
            self.account = self.key.namespace.clone().map(|namespace| (namespace, self.key.name.clone()));
        }
        if kind.is("", "Service") {
            self.ports = plancia_core::forward::service_ports(object);
        }
        if kind.is("", "Secret") {
            // Decoded; what is not text is said by its size.
            self.data = plancia_core::secret::entries(object)
                .into_iter()
                .map(|(key, value)| {
                    let binary = value.is_binary().then(|| value.size_words());
                    let text = match &value {
                        plancia_core::secret::Value::Text(text) => text.as_str(),
                        plancia_core::secret::Value::Binary(_) => "",
                    };
                    DataEntry { key, value: text_editor::Content::with_text(text), binary }
                })
                .collect();
            self.shown.retain(|key| self.data.iter().any(|entry| &entry.key == key));
        }
        if kind.is("", "ConfigMap") {
            self.data = yaml::data_entries(object, false)
                .into_iter()
                .map(|(key, value)| DataEntry { key, value: text_editor::Content::with_text(&value), binary: None })
                .collect();
        }
    }

    /// The summary and its properties, from whatever of the object is known.
    fn summarise(&mut self, kind: &ResourceKind, object: &DynamicObject, now: i64) {
        let summary = object::summary(object);
        let ago = |at: i64| format!("{} ago", age(now - at));
        let mut properties = vec![("Name", summary.name.clone(), true)];
        if let Some(namespace) = &summary.namespace {
            properties.push(("Namespace", namespace.clone(), true));
        }
        properties.push(("Kind", format!("{} ({})", kind.kind, kind.api_version()), false));
        if let Some(created) = summary.created {
            // The view adds how long ago that was, which changes by the second.
            let _ = created;
            let stamp = object.metadata.creation_timestamp.as_ref().map(|t| t.0.to_string()).unwrap_or_default();
            properties.push((CREATED, stamp, true));
        }
        if let Some(since) = summary.deleting_since {
            properties.push(("Deletion requested", ago(since), false));
        }
        if !summary.owners.is_empty() {
            let owners: Vec<String> = summary.owners.iter().map(|o| format!("{}/{}", o.kind, o.name)).collect();
            properties.push(("Controlled by", owners.join(", "), true));
        }
        if !summary.finalizers.is_empty() {
            properties.push(("Finalizers", summary.finalizers.join(", "), true));
        }
        properties.push(("UID", summary.uid.clone(), true));
        properties.push(("Resource version", summary.resource_version.clone(), true));
        self.properties = properties
            .into_iter()
            .map(|(label, value, mono)| Property { label, value: text_editor::Content::with_text(&value), mono })
            .collect();
        self.summary = summary;
    }
}

/// What the filter of a list of pods is set to by its OOM-killed button:
/// it matches the pods with a container that was OOM-killed.
pub const OOM_FILTER: &str = "OOMKilled";

/// What the filter of a list of pods is set to when the fleet page leads
/// to the pods that fail (`plancia_core::status::pod_failing`): it matches
/// those in error, not those that are pending.
pub const FAILING_FILTER: &str = "Failing";

/// And to the pods that are pending (`plancia_core::status::pod_pending`):
/// the word their status shows.
pub const PENDING_FILTER: &str = "Pending";

/// The shortest time between two readings of an object's events, in seconds.
const EVENTS_EVERY: i64 = 5;

/// How long a list loads before it shows as loading: a quick list should
/// not flash a skeleton.
pub const LOADING_DELAY: std::time::Duration = std::time::Duration::from_millis(200);

/// One row of the list.
#[derive(Debug)]
pub struct Row {
    pub key: ObjKey,
    pub object: Arc<DynamicObject>,
    pub cells: Vec<CellValue>,
    /// Pods under the row (or the row itself) with an OOM-killed container.
    pub oom: usize,
    /// The row's text in lower case, for the filter.
    haystack: String,
}

/// How an object stands, from the cells of its row: its own status cell,
/// or failing that the roll-up of its pods.
pub fn row_status(view: &ListView, cells: &[CellValue]) -> Option<(Level, String)> {
    let rollup = view.rollup_column();
    // What a Service's endpoints say counts when it is a warning; while
    // they are fine the roll-up of its pods says more.
    let endpoints = view.endpoints_column();
    let status = |(index, cell): (usize, &CellValue)| match cell {
        CellValue::Status { level, .. } if Some(index) == endpoints && level.severity() < Level::Warning.severity() => {
            None
        }
        CellValue::Status { label, level } if Some(index) != rollup => Some((*level, label.clone())),
        _ => None,
    };
    cells.iter().enumerate().find_map(status).or_else(|| match rollup.and_then(|column| cells.get(column)) {
        Some(CellValue::Status { label, level }) => Some((*level, label.clone())),
        _ => None,
    })
}

/// The list on screen: one kind, live, in the chosen namespaces.
#[derive(Debug)]
pub struct List {
    pub kind: ResourceKind,
    pub view: ListView,
    /// The columns shown, as the table draws them, and for each its index
    /// among the columns of `view`.
    pub columns: Vec<Column>,
    pub shown: Vec<usize>,
    /// The shown column whose edge is being dragged: where the drag
    /// started (known from its first move) and the width it had.
    pub resizing: Option<usize>,
    drag: Option<(Option<f32>, f32)>,
    /// The shown column whose header is being dragged to another place,
    /// and the gap it would be dropped in: before the shown column of
    /// that number, or after the last.
    pub reordering: Option<(usize, usize)>,
    /// The watches that feed the list, and what to keep of them.
    pub scope: Scope,
    /// The worst of the watches: failed, else loading, else live.
    pub status: WatchStatus,
    pub sort: Option<Sort>,
    /// The table's vertical scroll offset, and the height of what shows.
    pub offset: f32,
    pub viewport: f32,
    /// The selected lines. One whose object is gone selects nothing.
    pub selection: BTreeSet<LineId>,
    /// The line the keyboard is on: the last one pressed or moved to.
    pub current: Option<LineId>,
    /// Where a range selection starts: the last line pressed without Shift.
    anchor: Option<LineId>,
    rows: Vec<Row>,
    index: HashMap<ObjKey, usize>,
    /// The rows that pass the filter, in display order.
    order: Vec<u32>,
    /// What the table shows: the rows in order and, under each open one,
    /// its children. A display position is an index here.
    lines: Vec<tree::Line>,
    /// The lines that are open.
    expanded: BTreeSet<LineId>,
    /// The kinds that can appear under the rows; the first is the list's.
    slots: Vec<tree::Slot>,
    /// The namespaces chosen when the list opened.
    namespaces: BTreeSet<String>,
    /// Children that wait to join because the pointer is on the table,
    /// and whether one that went away is still shown.
    held: usize,
    stale: bool,
    /// Something the roll-ups are made from changed.
    rollup_dirty: bool,
    filter: String,
    /// The status of each watch of `scope`, in its order.
    statuses: Vec<WatchStatus>,
    /// How many of the watches are reading their list again after a
    /// refresh. The rows stay while they do.
    refreshing: usize,
    /// When the list was opened, to show it as loading only after a moment.
    opened: std::time::Instant,
    /// The pointer is over the table: rows must not move.
    hovered: bool,
    /// How far the table is scrolled sideways, and the drag of its
    /// sideways scrollbar in progress.
    pub sideways: f32,
    sideways_drag: Option<(Option<f32>, f32)>,
    /// Rows deleted while the pointer was on the table; they stay, dimmed.
    gone: BTreeSet<ObjKey>,
    /// Rows added by the batch being applied.
    fresh: Vec<ObjKey>,
    /// How many new rows wait to join because the pointer is on the table.
    waiting: usize,
    /// Keep the watches running; dropping the list releases them.
    _handles: Vec<WatchHandle>,
}

/// The status of a list fed by several watches.
fn combined(statuses: &[WatchStatus]) -> WatchStatus {
    if let Some(failed) = statuses.iter().find(|s| matches!(s, WatchStatus::Failed(_))) {
        return failed.clone();
    }
    if statuses.contains(&WatchStatus::Loading) { WatchStatus::Loading } else { WatchStatus::Live }
}

/// A saved view, by where it is kept, its kind and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewRef {
    /// A view of every cluster, not of this one alone.
    pub global: bool,
    /// The kind it lists, as `kubectl` names it.
    pub kind: String,
    pub name: String,
}

/// What a row of the views menu does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewChoice {
    /// Arrange the list as this view says.
    Apply(ViewRef),
    /// Keep the list as it is now under a new name.
    SaveAs,
    /// Keep the list as it is now in the view that was applied.
    Update,
    Rename,
    /// Make the applied view one of every cluster, or of this one alone.
    Global(bool),
    Delete,
}

/// What a row of the More actions menu of the view header does: one of
/// the header's icon buttons that the page had no room for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreChoice {
    Create,
    Columns,
    Refresh,
}

/// What reading the list again is called, on its button of the view
/// header and in More actions.
pub const REFRESH: &str = "Refresh";

/// The buttons of the view header that can move into More actions, in
/// the order they stand; the last gives way first.
pub const HEADER_ACTIONS: [MoreChoice; 3] = [MoreChoice::Create, MoreChoice::Columns, MoreChoice::Refresh];

/// The rows of the views menu that do not name a view.
pub const SAVE_VIEW_AS: &str = "Save as new view\u{2026}";
pub const SAVE_VIEW: &str = "Save changes";
pub const RENAME_VIEW: &str = "Rename\u{2026}";
pub const VIEW_EVERYWHERE: &str = "In every cluster";
pub const DELETE_VIEW: &str = "Delete view\u{2026}";
pub const NO_VIEWS: &str = "No saved views of this kind";
/// What the menu says beside a view of every cluster.
pub const EVERY_CLUSTER: &str = "All clusters";

/// The last row of the column chooser.
pub const RESET_COLUMNS: &str = "Reset columns";

/// What a row of the column chooser does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChooserChoice {
    /// Show or hide the column at this index of the view.
    Toggle(usize),
    /// Back to the columns as the kind comes with them.
    Reset,
}

/// What the user made of the columns of a kind: widths set by dragging,
/// columns hidden in the chooser and the order the headers were dragged
/// into, by column title.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColumnLayout {
    pub widths: HashMap<String, f32>,
    pub hidden: BTreeSet<String>,
    /// The columns after the name in the order they show, hidden ones
    /// among them, so that one shown again is where it was. Empty for
    /// the order the kind comes with.
    pub order: Vec<String>,
}

impl ColumnLayout {
    /// The layout as the settings file keeps it.
    pub fn to_settings(&self) -> plancia_core::ColumnSettings {
        plancia_core::ColumnSettings {
            hidden: self.hidden.iter().cloned().collect(),
            widths: self.widths.iter().map(|(title, width)| (title.clone(), width.round() as u16)).collect(),
            order: self.order.clone(),
        }
    }

    pub fn from_settings(kept: &plancia_core::ColumnSettings) -> Self {
        Self {
            hidden: kept.hidden.iter().cloned().collect(),
            widths: kept.widths.iter().map(|(title, width)| (title.clone(), f32::from(*width))).collect(),
            order: kept.order.clone(),
        }
    }

    /// The columns of `view` in the order they show, by their index in
    /// the view, hidden ones among them. The name is always first.
    fn arranged(&self, view: &ListView) -> Vec<usize> {
        let titles: Vec<&str> = view.columns.iter().map(|column| column.title.as_str()).collect();
        plancia_core::settings::arranged_columns(&titles, &self.order)
    }

    /// Move the column of `view` at index `column` to stand right before
    /// the column at index `before`, or last when there is none. The
    /// name does not move, and nothing goes before it.
    fn move_column(&mut self, view: &ListView, column: usize, before: Option<usize>) {
        if column == 0 || before == Some(0) || before == Some(column) {
            return;
        }
        let mut arranged = self.arranged(view);
        arranged.retain(|&index| index != column);
        let at = before.and_then(|before| arranged.iter().position(|&index| index == before)).unwrap_or(arranged.len());
        arranged.insert(at.max(1), column);
        // The order the kind comes with is not an order to keep.
        self.order = if arranged.iter().copied().eq(0..arranged.len()) {
            Vec::new()
        } else {
            arranged[1..].iter().map(|&index| view.columns[index].title.clone()).collect()
        };
    }
}

/// The columns of `view` to show under `layout`: for each, its index in
/// the view and how the table draws it. The first column, the name, is
/// always shown.
/// The width of a status column, before the user resizes it.
fn status_column(problems: bool) -> f32 {
    // With a count before the word when it is about pods: "1 CrashLoopBackOff".
    plancia_ui::table::width_for(if problems { 19 } else { 17 }, Align::Left) + plancia_ui::space::STATUS_DOT + 6.0
}

/// The width of the column that rolls up the pods under a row.
fn rollup_column() -> f32 {
    plancia_ui::table::width_for(20, Align::Left) + plancia_ui::space::STATUS_DOT + 6.0
}

/// For a column that shares the free room: the least it gets, and the
/// width it takes once the table scrolls sideways anyway. The name (which
/// stays in place then), a large column (a namespace) and a medium one.
/// With these minimums the list of pods fits a window of the default size
/// beside the default left menu.
const NAME_COLUMN: (f32, f32) = (160.0, 220.0);
const LARGE_COLUMN: (f32, f32) = (76.0, 150.0);
const MEDIUM_COLUMN: (f32, f32) = (64.0, 130.0);

/// The width of a small column of numbers and of one of short words
/// ("1/1", "True"), before the user resizes it.
const SMALL_COLUMN: f32 = 76.0;
const SMALL_TEXT_COLUMN: f32 = 64.0;

/// The room the name column of a tree adds for what stands before a
/// name, and how much of it the least width of a name makes up for. A row
/// of the list has only its chevron there ([`TREE_CHEVRON`]), so its name
/// has the rest; the lines under it also have their indent and an icon.
const TREE_CHROME: f32 = 44.0;
const TREE_NAME_SPARE: f32 = 30.0;

/// The room the chevron takes before the name of a row of the list.
const TREE_CHEVRON: f32 = plancia_ui::space::FOLD_MARKER + plancia_ui::space::NAV_GAP;

fn table_columns(view: &ListView, layout: &ColumnLayout, tree: bool) -> Vec<(usize, Column)> {
    // In a tree the chevron, and under a row the icon, stand before the name.
    let chrome = if tree { TREE_CHROME } else { 0.0 };
    layout
        .arranged(view)
        .into_iter()
        .map(|index| (index, &view.columns[index]))
        .filter(|(index, column)| *index == 0 || !layout.hidden.contains(&column.title))
        .map(|(index, column)| {
            let width = match (layout.widths.get(&column.title), column.size) {
                (Some(width), _) => ColumnWidth::Fixed(*width),
                // A number keeps a gap to the line at its right.
                (None, Size::Small) if column.numeric => ColumnWidth::Fixed(SMALL_COLUMN + SPACE_3),
                (None, Size::Small) => ColumnWidth::Fixed(SMALL_TEXT_COLUMN),
                // A status is never squeezed: its mark and 17 characters,
                // enough for "ContainerCreating".
                (None, _) if column.title == "Status" => {
                    ColumnWidth::Fixed(status_column(view.problems_in == Some(index)))
                }
                // A roll-up shows its count and the start of what is wrong;
                // the rest is in the tooltip, so the nodes fit the window.
                (None, _) if matches!(column.source, plancia_core::view::Source::Rollup) => {
                    ColumnWidth::Fixed(rollup_column())
                }
                // Room for "No manual endpoints".
                (None, _) if matches!(column.source, plancia_core::view::Source::Endpoints) => {
                    ColumnWidth::Fixed(status_column(true))
                }
                (None, Size::Medium) => ColumnWidth::Fill(2),
                (None, Size::Large) => ColumnWidth::Fill(3),
                // The name gets the most of what the fixed columns leave.
                (None, Size::Fill) => ColumnWidth::Fill(6),
            };
            let table_column = Column::new(column.title.clone(), width);
            // A column that shares the free room keeps at least its
            // smallest useful width; a table too narrow for all of them
            // scrolls sideways under the name.
            let (least, roomy) = match column.size {
                // The least a name keeps grows by what the pods' columns
                // leave free in a window of the default size.
                _ if index == 0 => (NAME_COLUMN.0 + chrome.min(TREE_NAME_SPARE), NAME_COLUMN.1 + chrome),
                Size::Large => LARGE_COLUMN,
                _ => MEDIUM_COLUMN,
            };
            let table_column = table_column.at_least(least).roomy(roomy);
            (index, if column.numeric { table_column.right() } else { table_column })
        })
        .collect()
}

impl List {
    /// Start using the list of `kind` in the chosen namespaces: subscribes
    /// in `store` and takes what it already holds, which is everything
    /// when the watches were still running from an earlier visit.
    fn open(
        store: &ResourceStore,
        catalog: &ApiCatalog,
        kind: ResourceKind,
        namespaces: &BTreeSet<String>,
        printer: &[PrinterColumn],
        filter: &str,
        layout: &ColumnLayout,
    ) -> Self {
        let view = ListView::for_kind(&kind, printer);
        let scope = Scope::new(&kind, namespaces, view.metadata_only);
        let slots = Self::make_slots(&kind, &view, catalog);
        let handles: Vec<WatchHandle> = scope.queries.iter().map(|query| store.subscribe(query.clone())).collect();
        let tree = slots[0].is_pod() || !plancia_core::relation::relations(&kind).is_empty();
        let (shown, columns) = table_columns(&view, layout, tree).into_iter().unzip();
        let mut list = Self {
            columns,
            shown,
            resizing: None,
            drag: None,
            reordering: None,
            kind,
            sort: view.default_sort.map(|column| Sort { column, descending: false }),
            view,
            status: WatchStatus::Loading,
            offset: 0.0,
            viewport: 600.0,
            selection: BTreeSet::new(),
            current: None,
            anchor: None,
            rows: Vec::new(),
            index: HashMap::new(),
            order: Vec::new(),
            lines: Vec::new(),
            expanded: BTreeSet::new(),
            slots,
            namespaces: namespaces.clone(),
            held: 0,
            stale: false,
            rollup_dirty: true,
            filter: filter.trim().to_lowercase(),
            statuses: Vec::new(),
            refreshing: 0,
            opened: std::time::Instant::now(),
            hovered: false,
            sideways: 0.0,
            sideways_drag: None,
            gone: BTreeSet::new(),
            fresh: Vec::new(),
            waiting: 0,
            _handles: handles,
            scope,
        };
        for query in list.scope.queries.clone() {
            let (objects, status) = store.snapshot(&query).unwrap_or((Vec::new(), WatchStatus::Loading));
            list.statuses.push(status);
            for object in objects {
                list.upsert(object);
            }
        }
        list.status = combined(&list.statuses);
        list.sync_watches(store);
        list.settle();
        list.reorder();
        list
    }

    /// Whether the list holds only a part of the objects of `kind`: their
    /// metadata, or what is kept of a kind that comes in thousands.
    fn is_partial(&self, kind: &ResourceKind) -> bool {
        plancia_core::slim::applies(kind) || self.view_of(kind).is_none_or(|view| view.metadata_only)
    }

    fn upsert(&mut self, object: Arc<DynamicObject>) {
        if !self.scope.keeps(object.metadata.namespace.as_deref()) {
            return;
        }
        self.gone.remove(&ObjKey::of(&object));
        let key = ObjKey::of(&object);
        let cells = self.view.cells(&object);
        let haystack = cells.iter().map(CellValue::text).collect::<Vec<_>>().join(" ").to_lowercase();
        let oom = usize::from(self.slots[0].is_pod() && plancia_core::relation::oom_killed(&object));
        // So that the filter finds the pods that were OOM-killed.
        let haystack = if oom > 0 { format!("{haystack} {}", OOM_FILTER.to_lowercase()) } else { haystack };
        // And the pods that fail, whatever their status says.
        let failing = self.slots[0].is_pod() && plancia_core::status::pod_failing(&object);
        let haystack = if failing { format!("{haystack} {}", FAILING_FILTER.to_lowercase()) } else { haystack };
        let mut row = Row { key: key.clone(), object, cells, oom, haystack };
        self.rollup_dirty = true;
        match self.index.get(&key) {
            Some(&at) => {
                // The roll-up is not read from the object: it stays until
                // the next one is made.
                for column in self.view.rollup_column().into_iter().chain(self.view.endpoints_column()) {
                    row.cells[column] = std::mem::replace(&mut self.rows[at].cells[column], CellValue::Empty);
                }
                if self.view.rollup_column().is_some() {
                    row.oom = self.rows[at].oom;
                }
                self.rows[at] = row
            }
            None => {
                self.index.insert(key.clone(), self.rows.len());
                self.rows.push(row);
                self.fresh.push(key);
            }
        }
    }

    fn remove(&mut self, key: &ObjKey) {
        let Some(at) = self.index.remove(key) else { return };
        self.rows.swap_remove(at);
        if let Some(moved) = self.rows.get(at) {
            self.index.insert(moved.key.clone(), at);
        }
    }

    /// Merge one batch of changes, if it is from one of this list's
    /// watches. The caller reorders afterwards.
    fn apply(&mut self, update: &Update) -> bool {
        let related = self.apply_related(update);
        let Some(at) = self.scope.queries.iter().position(|query| *query == update.query) else { return related };
        for object in &update.applied {
            self.upsert(object.clone());
        }
        for key in &update.deleted {
            // Under the pointer a deleted row stays where it is, dimmed,
            // so nothing moves; it goes when the list is next put in order.
            if self.hovered && self.index.contains_key(key) {
                self.gone.insert(key.clone());
            } else {
                self.remove(key);
            }
        }
        if let Some(status) = &update.status {
            self.statuses[at] = status.clone();
            self.status = combined(&self.statuses);
        }
        if update.listed {
            self.refreshing = self.refreshing.saturating_sub(1);
        }
        true
    }

    /// Show the columns as `layout` says.
    fn lay_out(&mut self, layout: &ColumnLayout) {
        (self.shown, self.columns) = table_columns(&self.view, layout, self.is_tree()).into_iter().unzip();
    }

    /// Sort the list as a saved view says: by the column of that title,
    /// or not at all. A column the list does not have leaves the sort
    /// the list came with.
    fn sort_as(&mut self, sort: Option<&plancia_core::SavedSort>) {
        match sort {
            None => self.sort = None,
            Some(sort) => {
                let Some(column) = self.view.columns.iter().position(|column| column.title == sort.column) else {
                    return;
                };
                self.sort = Some(Sort { column, descending: sort.descending });
            }
        }
        self.reorder();
    }

    /// The sort as the table shows it: by a shown column, or none when the
    /// sorted column is hidden.
    pub fn shown_sort(&self) -> Option<Sort> {
        let sort = self.sort?;
        let column = self.shown.iter().position(|&index| index == sort.column)?;
        Some(Sort { column, descending: sort.descending })
    }

    /// The width that fits the content of a column of the view: its title
    /// and the longest text in it.
    fn fitted_width(&self, column: usize, now: i64) -> f32 {
        let title = self.view.columns[column].title.chars().count() + 3;
        let longest = self
            .rows
            .iter()
            .map(|row| match &row.cells[column] {
                CellValue::Time(at) => age(now - at).chars().count(),
                // A status has its mark before the word.
                cell @ CellValue::Status { .. } => cell.text().chars().count() + 3,
                cell => cell.text().chars().count(),
            })
            .max()
            .unwrap_or(0);
        let align = if self.view.columns[column].numeric { Align::Right } else { Align::Left };
        // The name of a row of a tree has a chevron before it.
        let tree = if column == 0 && self.is_tree() { TREE_CHEVRON } else { 0.0 };
        plancia_ui::table::width_for(title.max(longest) + 1, align) + tree
    }

    /// Recompute which rows show and in what order: the filter, then the
    /// sorted column, with namespace and name breaking ties (and ordering
    /// an unsorted list).
    fn reorder(&mut self) {
        for key in std::mem::take(&mut self.gone) {
            self.remove(&key);
        }
        self.fresh.clear();
        self.waiting = 0;
        let mut order: Vec<u32> = (0..self.rows.len() as u32)
            .filter(|&i| self.filter.is_empty() || self.rows[i as usize].haystack.contains(&self.filter))
            .collect();
        order.sort_by(|&a, &b| self.compare(a, b));
        self.order = order;
        self.rebuild(false);
    }

    /// Make the lines again from the rows in order and the open lines.
    fn rebuild(&mut self, frozen: bool) {
        (self.lines, self.held, self.stale) = self.build_lines(frozen);
    }

    /// The order of two rows: by the sorted column, then by namespace and
    /// name, which also orders an unsorted list.
    fn compare(&self, a: u32, b: u32) -> std::cmp::Ordering {
        let (a, b) = (&self.rows[a as usize], &self.rows[b as usize]);
        match self.sort {
            Some(Sort { column, descending }) => {
                let by_cell = a.cells[column].sort_cmp(&b.cells[column]);
                let by_cell = if descending { by_cell.reverse() } else { by_cell };
                by_cell.then_with(|| a.key.cmp(&b.key))
            }
            None => a.key.cmp(&b.key),
        }
    }

    /// After a batch of changes. With the pointer away the list is simply
    /// put in order again. Under the pointer nothing may move: changed
    /// rows were updated in place, deleted ones stay dimmed, and a new row
    /// joins at its place only if that is below what shows; otherwise it
    /// waits, and the table says how many do.
    fn after_batch(&mut self) {
        self.settle();
        if !self.hovered {
            return self.reorder();
        }
        let below = ((self.offset + self.viewport) / plancia_ui::space::ROW_HEIGHT).ceil() as usize;
        for key in std::mem::take(&mut self.fresh) {
            let Some(&at) = self.index.get(&key) else { continue };
            if !self.filter.is_empty() && !self.rows[at].haystack.contains(&self.filter) {
                continue;
            }
            let at = at as u32;
            let position = self.order.partition_point(|&other| self.compare(other, at).is_lt());
            // Where the row would show: at the line of the row it goes before.
            let line = match self.order.get(position) {
                Some(&next) => self.lines.iter().position(|line| matches!(line, tree::Line::Top(top) if *top == next)),
                None => None,
            };
            if line.unwrap_or(self.lines.len()) >= below {
                self.order.insert(position, at);
            } else {
                self.waiting += 1;
            }
        }
        self.rebuild(true);
    }

    /// The pointer came over the table or left it. When it leaves, the
    /// rows that waited join and the deleted ones go.
    /// Whether the sideways scrollbar of the table is being dragged.
    pub fn is_dragged_sideways(&self) -> bool {
        self.sideways_drag.is_some()
    }

    /// Whether the pointer is over the table.
    pub fn is_hovered(&self) -> bool {
        self.hovered
    }

    fn hover(&mut self, hovered: bool) {
        self.hovered = hovered;
        if !hovered && (self.waiting > 0 || self.held > 0 || self.stale || !self.gone.is_empty()) {
            self.reorder();
        }
    }

    /// The number of objects per namespace, when this list is of a
    /// namespaced kind and watches every namespace; `None` otherwise,
    /// since then the other namespaces are not being watched.
    pub fn namespace_counts(&self) -> Option<HashMap<&str, usize>> {
        let all = self.scope.queries.iter().all(|query| query.namespace.is_none()) && self.scope.only.is_none();
        if !self.kind.namespaced || !all {
            return None;
        }
        let mut counts = HashMap::new();
        for row in self.rows.iter().filter(|row| !self.gone.contains(&row.key)) {
            if let Some(namespace) = &row.key.namespace {
                *counts.entry(namespace.as_str()).or_insert(0) += 1;
            }
        }
        Some(counts)
    }

    /// How many new rows wait to join the list because the pointer is on it.
    pub fn waiting(&self) -> usize {
        self.waiting + self.held
    }

    /// Whether the line at a display position was deleted and only stays
    /// until the list is put in order again.
    pub fn is_gone(&self, position: usize) -> bool {
        match self.lines.get(position) {
            Some(tree::Line::Top(at)) => self.gone.contains(&self.rows[*at as usize].key),
            Some(tree::Line::Child(child)) => child.gone,
            None => false,
        }
    }

    /// The first list has been loading for longer than [`LOADING_DELAY`]:
    /// time to say so.
    pub fn loading_long(&self) -> bool {
        self.status == WatchStatus::Loading && self.opened.elapsed() >= LOADING_DELAY
    }

    /// The list is being read again after a refresh.
    pub fn is_refreshing(&self) -> bool {
        self.refreshing > 0
    }

    /// The number of lines shown: the rows after the filter, and what is
    /// open under them.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// The number of rows of the list shown, after the filter: the lines
    /// without what is open under them.
    pub fn rows_shown(&self) -> usize {
        self.order.len()
    }

    /// The number of objects, before the filter.
    pub fn total(&self) -> usize {
        self.rows.len() - self.gone.len()
    }

    /// The row of the list at a display position; `None` for a line
    /// under a row.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn row(&self, position: usize) -> Option<&Row> {
        match self.lines.get(position)? {
            tree::Line::Top(at) => Some(&self.rows[*at as usize]),
            tree::Line::Child(_) => None,
        }
    }

    /// The display position of a line, if it shows.
    pub fn position_of(&self, id: &LineId) -> Option<usize> {
        if id.is_top() {
            let at = *self.index.get(id.key())? as u32;
            return self.lines.iter().position(|line| matches!(line, tree::Line::Top(top) if *top == at));
        }
        self.lines.iter().position(|line| matches!(line, tree::Line::Child(child) if child.id == *id))
    }

    /// Whether the line at a display position is selected.
    pub fn is_selected(&self, position: usize) -> bool {
        !self.selection.is_empty() && self.line_id(position).is_some_and(|id| self.selection.contains(&id))
    }

    /// The objects of the rows that pass the filter, in display order.
    pub fn shown_keys(&self) -> impl Iterator<Item = &ObjKey> {
        self.order.iter().filter_map(|row| self.rows.get(*row as usize)).map(|row| &row.key)
    }

    /// The selected lines that stand for an object, in display order.
    pub fn selected_rows(&self) -> Vec<LineRef<'_>> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        // The rows of the list are looked up by key, so that a selection
        // of thousands costs one pass.
        let tops: std::collections::HashMap<&ObjKey, &LineId> =
            self.selection.iter().filter(|id| id.is_top()).map(|id| (id.key(), id)).collect();
        self.lines
            .iter()
            .filter_map(|line| match line {
                tree::Line::Top(at) => tops.get(&self.rows[*at as usize].key).copied(),
                tree::Line::Child(child) => self.selection.get(&child.id),
            })
            .filter_map(|id| self.resolve(id))
            .collect()
    }

    /// The one selected line, if exactly one is and it stands for an object.
    pub fn only_selected(&self) -> Option<LineRef<'_>> {
        let mut found = self.selection.iter().filter_map(|id| self.resolve(id));
        match (found.next(), found.next()) {
            (Some(line), None) => Some(line),
            _ => None,
        }
    }

    /// The display position the keyboard is on.
    pub fn current_position(&self) -> Option<usize> {
        self.position_of(self.current.as_ref()?)
    }

    /// Select the lines from the anchor to `position`, in display order.
    fn select_range(&mut self, position: usize, add: bool) {
        let from = self.anchor.as_ref().and_then(|id| self.position_of(id)).unwrap_or(position);
        let (first, last) = (from.min(position), from.max(position));
        if !add {
            self.selection.clear();
        }
        for at in first..=last {
            if let Some(id) = self.line_id(at).filter(|id| id.slot() != NOTE) {
                self.selection.insert(id);
            }
        }
    }

    /// Whether the current row is outside what shows, for tests.
    #[cfg(test)]
    pub fn offset_for_test(&self) -> Option<f32> {
        self.current_position().and_then(|position| self.offset_showing(position))
    }

    /// The scroll offset that brings the row at `position` into view, if
    /// it is not already.
    fn offset_showing(&self, position: usize) -> Option<f32> {
        let row = plancia_ui::space::ROW_HEIGHT;
        let (top, bottom) = (position as f32 * row, (position + 1) as f32 * row);
        if top < self.offset {
            Some(top)
        } else if bottom > self.offset + self.viewport {
            Some(bottom - self.viewport)
        } else {
            None
        }
    }
}

fn fold(detail: &mut Detail, fold: bool) -> Effect {
    detail.yaml.fold_at_caret(fold);
    Effect::None
}

/// The slash alone, or Ctrl+F: the keys that focus the filter of a list.
fn is_filter_key(key: &keyboard::Key, modifiers: keyboard::Modifiers) -> bool {
    match key.as_ref() {
        keyboard::Key::Character("/") => !modifiers.command() && !modifiers.alt(),
        keyboard::Key::Character("f" | "F") => modifiers.command() && !modifiers.shift() && !modifiers.alt(),
        _ => false,
    }
}

/// Where the keyboard should go next, as the view sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusWant {
    /// Back to the table, with the ring if it was showing.
    Table,
    /// A row was pressed.
    TableByPointer,
    /// The side panel, opened with the keyboard.
    Panel,
    /// Something in the side panel was pressed.
    PanelByPointer,
    /// The filter or another control of the view header.
    Header,
}

/// A command of the context menu of the list. They come in a fixed order:
/// copying, changing, and deleting last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    CopyName,
    CopyKubectl,
    /// Open the logs of the selected object in a tab of the dock.
    Logs,
    /// Open a shell in the selected pod or container in a tab of the dock.
    Shell,
    /// Open the files of the selected pod or container in a tab of the dock.
    Files,
    /// Ask, then open a shell on the selected node in a tab of the dock.
    NodeShell,
    /// Show what the selected service account may do, in the Access view.
    CheckAccess,
    /// Ask for a number of replicas, then scale.
    Scale,
    /// Run the automation at this position of the tab's automations on
    /// the selected object.
    Automate(u16),
    /// Pin the selected objects to the left menu, or take their pins off.
    Pin(bool),
    /// Change the selected objects, after asking where that is called for.
    Do(Operation),
}

impl Command {
    /// Whether it changes the cluster, or can: a shell and an automation
    /// do whatever is typed or written in them. A read-only cluster has
    /// none of these.
    pub fn writes(self) -> bool {
        matches!(self, Command::Shell | Command::NodeShell | Command::Scale | Command::Automate(_) | Command::Do(_))
    }
}

/// An object an operation acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub kind: ResourceKind,
    pub key: ObjKey,
}

/// A question to the user before something is changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Go ahead with `operation` on `targets`?
    Confirm { ask: plancia_ui::confirm::Confirm, operation: Operation, targets: Vec<Target> },
    /// How many replicas? `text` is what is typed.
    Scale { target: Target, current: i32, text: String },
    /// Send the edited YAML of the object in the side panel? Asked on a
    /// protected cluster only.
    Apply { ask: plancia_ui::confirm::Confirm },
    /// Open a root shell on this node, through a privileged pod? Asked
    /// on every cluster.
    NodeShell { ask: plancia_ui::confirm::Confirm, node: String },
    /// Copy these files of this computer into this directory of a
    /// container, for the files tab of this number of the dock? Asked
    /// where a name is already there, and on a protected cluster.
    Upload {
        ask: plancia_ui::confirm::Confirm,
        dock: crate::dock::DockId,
        dir: String,
        sources: Vec<std::path::PathBuf>,
    },
    /// Save the edited values of the Secret in the side panel? Asked on
    /// a protected cluster only.
    SaveSecret { ask: plancia_ui::confirm::Confirm },
    /// Drop the unsaved changes to the values of the Secret of this
    /// name? Asked when the panel is about to leave it.
    DiscardSecret { name: String },
}

/// The widget id of the field of the scale dialog.
pub const SCALE_ID: &str = "scale-replicas";

/// What the user does with a question.
#[derive(Debug, Clone, PartialEq)]
pub enum AskEvent {
    Cancel,
    Confirm,
    /// The replicas typed into the scale dialog.
    Input(String),
}

/// How an operation on one object went: the sentence of what was done, or
/// of why it could not be.
pub type Outcome = (Target, Result<String, String>);

/// The row of a menu that pins what is selected, and the one that takes
/// the pins off.
pub const PIN: &str = "Pin";
pub const UNPIN: &str = "Unpin";

/// The context menu of the list while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenu {
    /// Where it opened, in the list's own coordinates.
    pub at: iced::Point,
    /// The row the keyboard is on in the menu.
    pub highlighted: Option<usize>,
}

/// What the app has to do after a change to the browser.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    /// Read the printer columns of this custom kind, then open it.
    LoadColumns(ResourceKind),
    /// A new list is on screen: scroll the table to the top.
    ListOpened,
    /// Read the selected object in full.
    Fetch(ResourceKind, ObjKey),
    /// Put this text on the clipboard.
    Copy(String),
    /// Scroll the YAML view down by this many pixels.
    ScrollYaml(f32),
    /// Scroll the table to this offset.
    ScrollTable(f32),
    /// The namespace picker opened: give its search field the keyboard.
    FocusPicker,
    /// Give the keyboard to the list's text filter.
    FocusFilter,
    /// Give the keyboard to the field of the scale dialog.
    FocusScale,
    /// Read this object whole, to edit its YAML.
    FetchForEdit(ResourceKind, ObjKey),
    /// Send this YAML for the object: as a dry run, or to apply it.
    ApplyYaml(ResourceKind, ObjKey, String, bool),
    /// Read this Secret whole, to edit its values.
    FetchSecret(ResourceKind, ObjKey),
    /// Send this change of the values of a Secret.
    SaveSecret(ResourceKind, ObjKey, plancia_core::secret::Sealed),
    /// Give the keyboard to the widget of this id.
    Focus(String),
    /// Give the keyboard to the YAML editor.
    FocusEditor,
    /// Scroll the YAML editor: to its caret, or by the wheel.
    Editor(editor::Effect),
    /// Forward a local port to this port of the pod or Service; the
    /// text is the name the port was declared with.
    Forward(plancia_core::forward::Target, u16, String),
    /// Show what this service account, by namespace and name, may do,
    /// in the Access view.
    CheckAccess(String, String),
    /// Open a tab of the dock with this name on the logs of these containers.
    OpenLogs(String, Vec<logs::Source>),
    /// Open a tab of the dock with this name on a shell in this container
    /// of this pod.
    OpenShell(String, ObjKey, String),
    /// Open a tab of the dock with this name on the files of this
    /// container of this pod.
    OpenFiles(String, ObjKey, String),
    /// Open a tab of the dock on a shell on this node.
    NodeShell(String),
    /// Start the upload that was asked about, in the files tab of this
    /// number: these files into this directory.
    Upload(crate::dock::DockId, String, Vec<std::path::PathBuf>),
    /// Change these objects in the cluster.
    Operate(Vec<Target>, Operation),
    /// Run the automation of this name on these objects.
    Automate(String, Vec<plancia_automation::Target>),
    /// Pin these objects to the left menu, or take their pins off.
    Pin(Vec<Target>, bool),
    /// A row of the views menu was chosen with the keyboard.
    View(ViewChoice),
    /// Open the dialog that creates resources.
    Create,
}

/// Something the user did in the browser of a cluster tab, beyond what
/// has a message of its own: the namespace picker, the detail drawer and
/// its text, and copying.
#[derive(Debug, Clone)]
pub enum Action {
    /// The namespace picker of the cluster.
    Namespaces(picker::Event),
    /// Show these namespaces and no others; none means all of them.
    ShowNamespaces(Vec<String>),
    /// A key for a pop-up of the view or one of its own shortcuts.
    Key(keyboard::Key, keyboard::Modifiers),
    /// A key pressed while the table has focus.
    TableKey(keyboard::Key, keyboard::Modifiers),
    /// The modifiers held changed; a press on a row reads them.
    Modifiers(keyboard::Modifiers),
    /// The table scrolled to this offset, showing this much height.
    TableScrolled(f32, f32),
    /// The pointer moved over the table, to this point of the list.
    Pointer(iced::Point),
    /// The row at this display position was pressed with the right button.
    Context(usize),
    /// The chevron of the line at this display position was pressed.
    Toggle(usize),
    CloseContext,
    /// A command of the context menu was chosen.
    Run(Command),
    /// The question on screen was answered, or typed into.
    Ask(AskEvent),
    ClearSelection,
    /// The edge of a shown column of the table.
    Resize(usize, plancia_ui::table::Resize),
    /// The header of a shown column is dragged to another place.
    Reorder(plancia_ui::table::Reorder),
    /// Columns as the kind comes with them: all shown, in their own
    /// order and widths.
    ResetColumns,
    /// Open or close the column chooser.
    Chooser(bool),
    /// The pointer came over the table or left it.
    TableHover(bool),
    /// The wheel or the sideways scrollbar moved the table sideways.
    Sideways(plancia_ui::table::Sideways),
    /// Let the new rows that wait join the list now.
    ShowNew,
    /// Show or hide a column, by its index among the columns of the view.
    ToggleColumn(usize),
    /// The edge of the detail drawer.
    Drawer(drawer::Event),
    /// A cursor or selection action in the YAML view.
    Yaml(text_editor::Action),
    /// Fold or unfold the block that starts at this line of the YAML.
    Fold(usize),
    /// Fold every top-level block of the YAML, or unfold everything.
    FoldAll(bool),
    /// The YAML view scrolled to this vertical offset.
    YamlScrolled(f32),
    /// The wheel turned by this many pixels over the YAML's gutter.
    YamlWheel(f32),
    /// A cursor or selection action in the value of a property.
    Property(usize, text_editor::Action),
    /// Read the list on screen from the cluster again.
    Refresh,
    /// A moment after a list opened: time to draw it again, as loading if
    /// it still is.
    Woke,
    /// Empty the text filter.
    ClearFilter,
    /// Copy the whole YAML.
    CopyYaml,
    /// The YAML editor of the side panel.
    Edit(EditEvent),
    /// Show what the service account in the side panel, or the one its
    /// pod runs as, may do: go to the Access view.
    CheckAccess,
    /// Open the logs of the object in the side panel in the dock.
    OpenLogs,
    /// Open a shell in the pod of the side panel in the dock.
    OpenShell,
    /// Open the files of the pod of the side panel in the dock.
    OpenFiles,
    /// Ask, then open a shell on the node of the side panel in the dock.
    OpenNodeShell,
    /// Forward a local port to this port of the pod or Service in the
    /// side panel.
    Forward(u16),
    /// Show or hide the values of the Secret in the side panel.
    Reveal(bool),
    /// One value of the Secret in the side panel, or the edit of them.
    Secret(secret::Event),
    /// A cursor or selection action in a value of the data section.
    Data(usize, text_editor::Action),
    /// Copy a value of the data section.
    CopyData(usize),
    /// Copy the value of a property of the selected object.
    CopyProperty(usize),
    /// A toast was dismissed.
    DismissToast(u64),
    /// The pointer came onto a toast or left it.
    HoverToast(u64, bool),
    /// Copy this text (a label, an annotation).
    Copy(String),
    /// Pin the object in the side panel to the left menu, or take its
    /// pin off.
    Pin,
    /// Open the More actions menu of the view header, which holds this
    /// many of the header's buttons, or close it.
    More(Option<usize>),
    /// A row of that menu was chosen.
    MoreRun(MoreChoice),
}

#[derive(Debug)]
pub struct Browser {
    /// The automations that can run in this cluster, which the menu of a
    /// row offers for the objects they apply to. The Automations section
    /// keeps them up to date.
    pub recipes: Vec<plancia_automation::Automation>,
    pub api: Api,
    pub store: Option<ResourceStore>,
    /// The namespaces chosen for this cluster; none means all. Every list
    /// of a namespaced kind is limited to them; cluster-scoped kinds
    /// ignore the choice.
    pub namespaces: BTreeSet<String>,
    /// The namespace picker: open or not, its search text.
    pub picker: picker::State,
    /// The names the picker offers, taken when it opens.
    pub namespace_names: Vec<String>,
    /// Where the keyboard should go after what just happened; the app
    /// takes it and moves the focus it shares with the shell.
    pub focus_want: Option<FocusWant>,
    /// The modifiers held, for Ctrl and Shift presses on rows.
    pub modifiers: keyboard::Modifiers,
    /// The side panel is wanted: a row was pressed or Enter was.
    pub panel_open: bool,
    /// The object to select and open in the side panel once the list
    /// holds it: what a cell of a honeycomb was pressed for.
    reveal: Option<ObjKey>,
    /// The tab the side panel showed last.
    detail_tab: DetailTab,
    /// The context menu of the list, while it is open.
    pub context: Option<ContextMenu>,
    /// The question asked before a change, while it waits for an answer.
    pub ask: Option<Ask>,
    /// The column chooser while it is open: the row the keyboard is on.
    pub chooser: Option<Option<usize>>,
    /// The columns as the user arranged them, by kind (`pods`,
    /// `deployments.apps`). Kept while the app runs.
    pub layouts: HashMap<String, ColumnLayout>,
    /// The namespace choice or a column layout changed and should be
    /// written to the settings file; the app takes the flag.
    pub unsaved: bool,
    /// Where the pointer is over the list.
    pointer: iced::Point,
    /// The context of the cluster, for kubectl commands.
    pub context_name: String,
    /// Whether the cluster is protected or read-only.
    pub protect: crate::protect::Protection,
    /// Notes about what just happened, e.g. "Copied".
    pub toasts: Toasts,
    /// The text filter, as typed.
    pub filter: String,
    pub list: Option<List>,
    pub detail: Option<Detail>,
    /// A custom kind whose printer columns are being read before its list opens.
    pub opening: Option<ResourceKind>,
    /// The kind each section showed last.
    chosen: HashMap<Section, ResourceKind>,
    /// Printer columns of the custom kinds opened so far.
    printer: HashMap<ResourceKind, Vec<PrinterColumn>>,
    /// The saved views this cluster has, its own first; `true` marks a
    /// view of every cluster. The app keeps them in step with the
    /// settings.
    pub views: Vec<(bool, plancia_core::SavedView)>,
    /// The views menu while it is open: the row the keyboard is on.
    pub views_menu: Option<Option<usize>>,
    /// The More actions menu of the view header while it is open: how
    /// many of the header's buttons it holds, and the row the keyboard
    /// is on.
    pub more_menu: Option<(usize, Option<usize>)>,
    /// The view the list on screen was arranged by.
    pub applied: Option<ViewRef>,
    /// What the list of this kind is to be sorted by as soon as it
    /// opens: the sort of the view being applied.
    view_sort: Option<(String, Option<plancia_core::SavedSort>)>,
    /// The objects pinned in this cluster. The app keeps them in step
    /// with the settings.
    pub pins: Vec<plancia_core::Pin>,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            recipes: Vec::new(),
            api: Api::NotLoaded,
            store: None,
            namespaces: BTreeSet::new(),
            picker: picker::State::default(),
            namespace_names: Vec::new(),
            focus_want: None,
            modifiers: keyboard::Modifiers::default(),
            panel_open: false,
            reveal: None,
            detail_tab: DetailTab::Summary,
            context: None,
            ask: None,
            chooser: None,
            layouts: HashMap::new(),
            unsaved: false,
            pointer: iced::Point::ORIGIN,
            context_name: String::new(),
            protect: Default::default(),
            toasts: Toasts::default(),
            filter: String::new(),
            list: None,
            detail: None,
            opening: None,
            chosen: HashMap::new(),
            printer: HashMap::new(),
            views: Vec::new(),
            views_menu: None,
            more_menu: None,
            applied: None,
            view_sort: None,
            pins: Vec::new(),
        }
    }
}

impl Browser {
    pub fn catalog(&self) -> Option<&ApiCatalog> {
        match &self.api {
            Api::Loaded(catalog) => Some(catalog),
            _ => None,
        }
    }

    /// The kind on screen or about to be.
    pub fn current_kind(&self) -> Option<&ResourceKind> {
        self.opening.as_ref().or(self.list.as_ref().map(|l| &l.kind))
    }

    /// The connection is gone or being opened again: forget what came from
    /// it, keep the filters and the kind each section showed.
    pub fn disconnect(&mut self) {
        self.leave();
        self.api = Api::NotLoaded;
        self.store = None;
    }

    /// Stop showing a list. Its watch stops after the store's grace period.
    pub fn leave(&mut self) {
        self.reveal = None;
        self.list = None;
        self.detail = None;
        self.panel_open = false;
        self.context = None;
        self.ask = None;
        self.chooser = None;
        self.views_menu = None;
        self.more_menu = None;
        self.opening = None;
    }

    /// Show `section`: the kind it showed last, or its first one.
    pub fn enter(&mut self, section: Section) -> Effect {
        self.leave();
        if !section.browses() {
            return Effect::None;
        }
        let Some(catalog) = self.catalog() else { return Effect::None };
        let groups = section.kinds(catalog);
        let offered = |kind: &ResourceKind| groups.iter().any(|g| g.kinds.iter().any(|(_, k)| k == kind));
        let kind = match self.chosen.get(&section).filter(|k| offered(k)) {
            Some(kind) => Some(kind.clone()),
            None => groups.first().and_then(|g| g.kinds.first()).map(|(_, kind)| kind.clone()),
        };
        match kind {
            Some(kind) => self.open(section, kind),
            None => Effect::None,
        }
    }

    /// Show the list of `kind` in `section`.
    pub fn open(&mut self, section: Section, kind: ResourceKind) -> Effect {
        self.leave();
        self.chosen.insert(section, kind.clone());
        // A view goes with the list of its kind: on another kind's list
        // none is applied.
        let id = kind.id();
        if self.applied.as_ref().is_some_and(|applied| applied.kind != id) {
            self.applied = None;
        }
        if self.view_sort.as_ref().is_some_and(|(of, _)| *of != id) {
            self.view_sort = None;
        }
        let (Some(store), Api::Loaded(catalog)) = (&self.store, &self.api) else { return Effect::None };
        if kind.custom && !self.printer.contains_key(&kind) {
            self.opening = Some(kind.clone());
            return Effect::LoadColumns(kind);
        }
        let printer = self.printer.get(&kind).map(Vec::as_slice).unwrap_or_default();
        let layout = self.layouts.get(&id).cloned().unwrap_or_default();
        let mut list = List::open(store, catalog, kind, &self.namespaces, printer, &self.filter, &layout);
        if let Some((_, sort)) = self.view_sort.take() {
            list.sort_as(sort.as_ref());
        }
        self.list = Some(list);
        Effect::ListOpened
    }

    /// The saved views of the kind on screen, as the menu lists them.
    pub fn views_here(&self) -> impl Iterator<Item = (ViewRef, &plancia_core::SavedView)> {
        let kind = self.list.as_ref().map(|list| list.kind.id());
        self.views
            .iter()
            .filter(move |(_, view)| Some(&view.kind) == kind.as_ref())
            .map(|(global, view)| (ViewRef { global: *global, kind: view.kind.clone(), name: view.name.clone() }, view))
    }

    /// The view the list on screen was arranged by, if it is still kept.
    pub fn applied_view(&self) -> Option<(ViewRef, &plancia_core::SavedView)> {
        let applied = self.applied.as_ref()?;
        self.views_here().find(|(view, _)| view == applied)
    }

    /// The list on screen as a view would keep it, without a name: its
    /// kind, the namespaces chosen (for a kind that has namespaces), the
    /// filter, the columns and the sort.
    pub fn capture_view(&self) -> Option<plancia_core::SavedView> {
        let list = self.list.as_ref()?;
        let id = list.kind.id();
        let sort = list.sort.and_then(|sort| {
            let column = list.view.columns.get(sort.column)?.title.clone();
            Some(plancia_core::SavedSort { column, descending: sort.descending })
        });
        Some(plancia_core::SavedView {
            name: String::new(),
            namespaces: if list.kind.namespaced { self.namespaces.iter().cloned().collect() } else { Vec::new() },
            filter: self.filter.trim().to_string(),
            columns: self.layouts.get(&id).map(ColumnLayout::to_settings).unwrap_or_default(),
            sort,
            kind: id,
        })
    }

    /// Whether the list on screen is no longer as the applied view says.
    /// `existing` are the namespaces of the cluster, when they are known:
    /// a namespace of the view that the cluster does not have was left
    /// out when the view was applied, and is no difference. Neither is a
    /// sort by a column the list does not have.
    pub fn view_modified(&self, existing: Option<&[String]>) -> bool {
        let (Some((_, view)), Some(now), Some(list)) = (self.applied_view(), self.capture_view(), &self.list) else {
            return false;
        };
        let mut wanted = view.clone();
        if !list.kind.namespaced {
            wanted.namespaces.clear();
        } else if let Some(existing) = existing {
            wanted.namespaces = view.namespaces_in(existing).0;
        }
        // The list keeps its namespaces in order.
        wanted.namespaces.sort();
        let sorts = wanted.sort.as_ref().is_none_or(|sort| list.view.columns.iter().any(|c| c.title == sort.column));
        if !sorts {
            wanted.sort.clone_from(&now.sort);
        }
        !wanted.same_arrangement(&now)
    }

    /// Arrange the list of `kind` as `view` says and show it: the
    /// namespaces, the filter, the columns and the sort in one step.
    /// `existing` are the namespaces of the cluster, when they are known:
    /// the ones of the view that are not among them are left out, and
    /// the sentence returned says which.
    pub fn apply_view(
        &mut self,
        section: Section,
        kind: ResourceKind,
        global: bool,
        view: &plancia_core::SavedView,
        existing: Option<&[String]>,
    ) -> (Effect, Option<String>) {
        let mut note = None;
        if kind.namespaced {
            let (kept, missing) = match existing {
                Some(existing) => view.namespaces_in(existing),
                None => (view.namespaces.clone(), Vec::new()),
            };
            if !missing.is_empty() {
                let names = missing.join(", ");
                let shown = if kept.is_empty() { "all namespaces" } else { "the others" };
                note = Some(match missing.len() {
                    1 => format!("This cluster has no namespace {names}: the view shows {shown}"),
                    _ => format!("This cluster does not have the namespaces {names}: the view shows {shown}"),
                });
            }
            self.namespaces = kept.into_iter().collect();
        }
        self.filter.clone_from(&view.filter);
        let id = kind.id();
        self.layouts.insert(id.clone(), ColumnLayout::from_settings(&view.columns));
        // The namespaces and the columns are what the settings keep.
        self.unsaved = true;
        self.view_sort = Some((id.clone(), view.sort.clone()));
        self.applied = Some(ViewRef { global, kind: id, name: view.name.clone() });
        (self.open(section, kind), note)
    }

    /// The rows of the views menu: the saved views of the kind on
    /// screen, the applied one checked, then what can be done with the
    /// list as it is and with the applied view.
    pub fn view_menu_items(&self, existing: Option<&[String]>) -> Vec<plancia_ui::menu::MenuItem<ViewChoice>> {
        use plancia_ui::Icon;
        use plancia_ui::menu::MenuItem;
        let mut items: Vec<MenuItem<ViewChoice>> = self
            .views_here()
            .map(|(view, _)| {
                // The applied one has its check in the icon slot, where
                // "In every cluster" has its own.
                let applied = self.applied.as_ref() == Some(&view);
                let everywhere = view.global.then_some(EVERY_CLUSTER);
                MenuItem::action(view.name.clone(), ViewChoice::Apply(view)).option(applied).with_note(everywhere)
            })
            .collect();
        if items.is_empty() {
            items.push(MenuItem::disabled(NO_VIEWS));
        }
        items.push(MenuItem::Separator);
        // What acts on the applied view is always there, and disabled
        // while no view is applied; Save changes also while the list is
        // as the view says.
        let applied = self.applied_view().map(|(view, _)| view);
        let when = |enabled: bool, label: &str, choice: ViewChoice| match enabled {
            true => MenuItem::action(label, choice),
            false => MenuItem::disabled(label),
        };
        let global = applied.as_ref().is_some_and(|view| view.global);
        items.push(when(self.view_modified(existing), SAVE_VIEW, ViewChoice::Update).with_icon(Some(Icon::Save)));
        items.push(MenuItem::action(SAVE_VIEW_AS, ViewChoice::SaveAs).with_icon(Some(Icon::Plus)));
        items.push(when(applied.is_some(), RENAME_VIEW, ViewChoice::Rename).with_icon(Some(Icon::Pencil)));
        items.push(when(applied.is_some(), VIEW_EVERYWHERE, ViewChoice::Global(!global)).option(global));
        items.push(MenuItem::Separator);
        items
            .push(when(applied.is_some(), DELETE_VIEW, ViewChoice::Delete).with_icon(Some(Icon::Trash2)).destructive());
        items
    }

    /// The rows of the More actions menu: the last `hidden` buttons of
    /// the view header, in the order they stand there.
    pub fn more_items(&self, hidden: usize) -> Vec<plancia_ui::menu::MenuItem<MoreChoice>> {
        use plancia_ui::Icon;
        use plancia_ui::menu::MenuItem;
        let refreshing = self.list.as_ref().is_some_and(List::is_refreshing);
        HEADER_ACTIONS[HEADER_ACTIONS.len().saturating_sub(hidden)..]
            .iter()
            .map(|choice| {
                let (label, icon, enabled) = match choice {
                    // Nothing is created in a read-only cluster.
                    MoreChoice::Create => (crate::create_view::TITLE, Icon::Plus, !self.protect.read_only),
                    MoreChoice::Columns => ("Choose columns", Icon::Columns3, true),
                    MoreChoice::Refresh => (REFRESH, Icon::Refresh, !refreshing),
                };
                match enabled {
                    true => MenuItem::action(label, *choice),
                    false => MenuItem::disabled(label),
                }
                .with_icon(Some(icon))
            })
            .collect()
    }

    /// A row of the More actions menu was chosen: do what its button
    /// of the view header does.
    fn run_more(&mut self, choice: MoreChoice) -> Effect {
        self.more_menu = None;
        match choice {
            MoreChoice::Create if self.protect.read_only => Effect::None,
            MoreChoice::Create => Effect::Create,
            MoreChoice::Columns => {
                self.chooser = Some(None);
                Effect::None
            }
            MoreChoice::Refresh => {
                if let (Some(store), Some(list)) = (&self.store, &mut self.list) {
                    for query in &list.scope.queries {
                        store.refresh(query);
                    }
                    list.refreshing = list.scope.queries.len();
                }
                Effect::None
            }
        }
    }

    /// Whether this object is pinned to the left menu.
    pub fn is_pinned(&self, kind: &ResourceKind, key: &ObjKey) -> bool {
        self.pins.iter().any(|pin| pin.is(&kind.group, &kind.kind, key.namespace.as_deref(), &key.name))
    }

    /// The printer columns of a custom kind arrived (empty when they could
    /// not be read: the list then shows name and age).
    pub fn columns_loaded(&mut self, section: Section, kind: ResourceKind, columns: Vec<PrinterColumn>) -> Effect {
        self.printer.insert(kind.clone(), columns);
        if self.opening.as_ref() == Some(&kind) { self.open(section, kind) } else { Effect::None }
    }

    /// The namespace choice changed. The list of a namespaced kind is
    /// opened again in the new scope; a cluster-scoped one stays as it is.
    fn namespaces_changed(&mut self, section: Section) -> Effect {
        match self.current_kind().cloned() {
            Some(kind) if kind.namespaced => self.open(section, kind),
            _ => Effect::None,
        }
    }

    /// The namespaces the cluster has are known: a chosen one that is not
    /// among them (it was deleted since the choice was kept) is dropped.
    pub fn keep_namespaces(&mut self, section: Section, existing: &[String]) -> Effect {
        let before = self.namespaces.len();
        self.namespaces.retain(|chosen| existing.contains(chosen));
        if self.namespaces.len() == before {
            return Effect::None;
        }
        self.unsaved = true;
        self.namespaces_changed(section)
    }

    /// How many objects of `kind` there are in the chosen namespaces, if
    /// the store is watching that kind right now (the list on screen, or
    /// one left less than the grace period ago). Kinds that are not
    /// watched have no count: counting them would mean watching them.
    pub fn count(&self, kind: &ResourceKind) -> Option<usize> {
        if let Some(list) = self.list.as_ref().filter(|list| &list.kind == kind) {
            return (list.status == WatchStatus::Live).then(|| list.total());
        }
        let store = self.store.as_ref()?;
        // Either kind of watch will do for counting.
        let chosen = [true, false].into_iter().find_map(|metadata_only| {
            let scope = Scope::new(kind, &self.namespaces, metadata_only);
            let mut total = 0;
            for query in &scope.queries {
                match store.count(query, |namespace| scope.keeps(namespace))? {
                    (count, WatchStatus::Live) => total += count,
                    _ => return None,
                }
            }
            Some(total)
        });
        // A kind watched in every namespace beside the choice (the routes
        // under an open Gateway) is counted from that watch, in the
        // chosen namespaces: the count is of what its list would show.
        chosen.or_else(|| {
            [true, false].into_iter().find_map(|metadata_only| {
                let everywhere = plancia_core::Query::new(kind.clone(), None, metadata_only);
                let keeps = |namespace: Option<&str>| {
                    self.namespaces.is_empty() || namespace.is_none_or(|namespace| self.namespaces.contains(namespace))
                };
                match store.count(&everywhere, keeps)? {
                    (count, WatchStatus::Live) => Some(count),
                    _ => None,
                }
            })
        })
    }

    /// Something the user did. `names` are the cluster's namespaces, for
    /// the picker; `now` is the time in Unix seconds.
    pub fn act(&mut self, section: Section, action: Action, names: Vec<String>, now: i64) -> Effect {
        // Copying a cell is done from the table; everything else here is
        // the picker or the drawer taking the keyboard.
        let keeps_focus = matches!(
            action,
            Action::Key(..)
                | Action::TableKey(..)
                | Action::Namespaces(_)
                | Action::Modifiers(_)
                | Action::TableScrolled(..)
                | Action::Pointer(_)
                | Action::Context(_)
                | Action::Toggle(_)
                | Action::CloseContext
                | Action::Run(_)
                | Action::Ask(_)
                | Action::ClearSelection
                | Action::Resize(..)
                | Action::Reorder(_)
                | Action::ResetColumns
                | Action::TableHover(_)
                | Action::Sideways(_)
                | Action::ShowNew
                | Action::Chooser(_)
                | Action::ToggleColumn(_)
                | Action::YamlScrolled(_)
                | Action::OpenLogs
                | Action::OpenShell
                | Action::OpenFiles
                | Action::OpenNodeShell
                | Action::Woke
                | Action::Refresh
                | Action::DismissToast(_)
                | Action::HoverToast(..)
        );
        if !keeps_focus {
            // The rest is pressed in the side panel when there is one.
            self.focus_want = Some(if self.detail.is_some() { FocusWant::PanelByPointer } else { FocusWant::Header });
        }
        match action {
            Action::Namespaces(event) => {
                let opening = event == picker::Event::Open && !self.picker.open;
                if opening {
                    self.namespace_names = names;
                }
                let changed = self.picker.update(event, &self.namespace_names, &mut self.namespaces);
                self.unsaved |= changed;
                match (changed, opening) {
                    (true, _) => self.namespaces_changed(section),
                    (false, true) => Effect::FocusPicker,
                    (false, false) => Effect::None,
                }
            }
            Action::ShowNamespaces(chosen) => {
                let chosen: BTreeSet<String> = chosen.into_iter().collect();
                if chosen == self.namespaces {
                    return Effect::None;
                }
                self.namespaces = chosen;
                self.unsaved = true;
                self.namespaces_changed(section)
            }
            Action::Key(key, modifiers) => self.key(key, modifiers, names, now),
            Action::TableKey(key, modifiers) => self.table_key(key, modifiers, now),
            Action::Modifiers(modifiers) => {
                self.modifiers = modifiers;
                Effect::None
            }
            Action::TableScrolled(offset, height) => {
                if let Some(list) = &mut self.list {
                    list.offset = offset;
                    list.viewport = height;
                }
                Effect::None
            }
            Action::Pointer(point) => {
                self.pointer = point;
                Effect::None
            }
            Action::Context(position) => {
                // A row outside the selection is selected first; inside a
                // selection of several the menu is about all of them.
                if let Some(list) = &mut self.list
                    && let Some(key) = list.line_id(position).filter(|id| id.slot() != NOTE)
                {
                    if !list.selection.contains(&key) {
                        list.selection = BTreeSet::from([key.clone()]);
                        list.anchor = Some(key.clone());
                    }
                    list.current = Some(key);
                    self.focus_want = Some(FocusWant::TableByPointer);
                    self.views_menu = None;
                    self.context = Some(ContextMenu { at: self.pointer, highlighted: None });
                }
                self.sync_detail(now)
            }
            Action::Toggle(position) => {
                self.toggle(position);
                self.focus_want = Some(FocusWant::TableByPointer);
                Effect::None
            }
            Action::CloseContext => {
                self.context = None;
                Effect::None
            }
            Action::Run(command) => self.run(command, now),
            Action::Ask(event) => self.answer(event),
            Action::Resize(column, event) => {
                self.resize(column, event, now);
                Effect::None
            }
            Action::Reorder(event) => {
                self.reorder_columns(event);
                Effect::None
            }
            Action::ResetColumns => {
                self.reset_columns();
                Effect::None
            }
            Action::Sideways(event) => {
                let shift = self.modifiers.shift();
                if let Some(list) = &mut self.list {
                    list.sideways = event.apply(list.sideways, shift, &mut list.sideways_drag);
                }
                Effect::None
            }
            Action::TableHover(hovered) => {
                if let Some(list) = &mut self.list {
                    list.hover(hovered);
                }
                Effect::None
            }
            Action::ShowNew => {
                if let Some(list) = &mut self.list {
                    list.reorder();
                }
                Effect::None
            }
            Action::Chooser(open) => {
                self.chooser = open.then_some(None);
                self.context = None;
                self.views_menu = None;
                Effect::None
            }
            Action::ToggleColumn(column) => {
                self.toggle_column(column);
                Effect::None
            }
            Action::ClearSelection => {
                if let Some(list) = &mut self.list {
                    list.selection.clear();
                }
                self.sync_detail(now)
            }
            Action::Drawer(_) => Effect::None,
            Action::Yaml(action) => {
                let Some(detail) = &mut self.detail else { return Effect::None };
                match plancia_ui::code::scroll_delta(&action) {
                    Some(pixels) => Effect::ScrollYaml(pixels),
                    None => {
                        detail.yaml.perform(action);
                        Effect::None
                    }
                }
            }
            Action::Fold(line) => {
                if let Some(detail) = &mut self.detail {
                    detail.yaml.toggle(line);
                }
                Effect::None
            }
            Action::FoldAll(fold) => {
                if let Some(detail) = &mut self.detail {
                    detail.yaml.fold_all(fold);
                }
                Effect::None
            }
            Action::YamlScrolled(offset) => {
                if let Some(detail) = &mut self.detail {
                    detail.yaml_offset = offset;
                }
                Effect::None
            }
            Action::YamlWheel(pixels) => Effect::ScrollYaml(pixels),
            Action::Property(index, action) => {
                if let Some(property) = self.detail.as_mut().and_then(|d| d.properties.get_mut(index)) {
                    plancia_ui::detail::apply_read_only(&mut property.value, action);
                }
                Effect::None
            }
            Action::Woke => Effect::None,
            Action::Refresh => {
                if let (Some(store), Some(list)) = (&self.store, &mut self.list) {
                    for query in &list.scope.queries {
                        store.refresh(query);
                    }
                    list.refreshing = list.scope.queries.len();
                }
                Effect::None
            }
            Action::ClearFilter => {
                self.set_filter(String::new());
                Effect::None
            }
            Action::Edit(event) => self.edit(event, now),
            Action::Forward(port) => {
                let target = self.detail.as_ref().filter(|detail| detail.kind.group.is_empty()).and_then(|detail| {
                    let target = plancia_core::forward::Target::of(&detail.kind.kind, &detail.key)?;
                    let name = detail.ports.iter().find(|declared| declared.2 == port)?.1.clone();
                    Some((target, name))
                });
                match target {
                    Some((target, name)) => Effect::Forward(target, port, name),
                    None => Effect::None,
                }
            }
            Action::CheckAccess => match self.detail.as_ref().and_then(|detail| detail.account.clone()) {
                Some((namespace, name)) => Effect::CheckAccess(namespace, name),
                None => Effect::None,
            },
            Action::OpenLogs => match self.detail.as_ref().and_then(Detail::logs_tab) {
                Some((title, sources)) => Effect::OpenLogs(title, sources),
                None => Effect::None,
            },
            Action::OpenShell if self.protect.read_only => self.refuse("No shell was opened", now),
            Action::OpenShell => match self.detail.as_ref().and_then(Detail::shell_tab) {
                Some((title, pod, container)) => Effect::OpenShell(title, pod, container),
                None => Effect::None,
            },
            Action::OpenFiles => match self.detail.as_ref().and_then(Detail::shell_tab) {
                Some((title, pod, container)) => Effect::OpenFiles(title, pod, container),
                None => Effect::None,
            },
            Action::OpenNodeShell if self.protect.read_only => self.refuse("No shell was opened", now),
            Action::OpenNodeShell => match self.detail.as_ref().filter(|detail| detail.is_node()) {
                Some(detail) => {
                    let node = detail.key.name.clone();
                    self.ask_node_shell(node)
                }
                None => Effect::None,
            },
            Action::Reveal(revealed) => {
                if let Some(detail) = &mut self.detail {
                    detail.revealed = revealed;
                    detail.shown.clear();
                }
                Effect::None
            }
            Action::Secret(event) => self.secret(event, now),
            Action::Data(index, action) => {
                if let Some(entry) = self.detail.as_mut().and_then(|d| d.data.get_mut(index)) {
                    plancia_ui::detail::apply_read_only(&mut entry.value, action);
                }
                Effect::None
            }
            Action::CopyData(index) => match self.detail.as_ref().and_then(|d| d.data.get(index)) {
                // Bytes that are not text have nothing to put on a clipboard.
                Some(entry) if entry.binary.is_some() => Effect::None,
                // A Secret's value is copied as it is, to the last newline.
                Some(entry) if self.detail.as_ref().is_some_and(Detail::is_secret) => {
                    self.copy(&entry.key.clone(), entry.value.text(), now)
                }
                Some(entry) => {
                    let value = entry.value.text().trim_end_matches('\n').to_string();
                    self.copy(&entry.key.clone(), value, now)
                }
                None => Effect::None,
            },
            Action::CopyYaml => match self.detail.as_ref().map(|d| d.yaml.source()) {
                Some(yaml) => self.copy("the YAML", yaml, now),
                None => Effect::None,
            },
            Action::CopyProperty(index) => match self.detail.as_ref().and_then(|d| d.properties.get(index)) {
                Some(property) => {
                    let value = property.value.text().trim_end().to_string();
                    self.copy(&property.label.to_lowercase(), value, now)
                }
                None => Effect::None,
            },
            Action::DismissToast(id) => {
                self.toasts.dismiss(id);
                Effect::None
            }
            Action::HoverToast(id, hovered) => {
                self.toasts.hover(id, hovered, now);
                Effect::None
            }
            Action::Copy(text) => self.copy(&text.clone(), text, now),
            Action::More(hidden) => {
                self.close_popups();
                self.more_menu = hidden.map(|hidden| (hidden, None));
                Effect::None
            }
            Action::MoreRun(choice) => self.run_more(choice),
            Action::Pin => match &self.detail {
                Some(detail) => {
                    let pinned = self.is_pinned(&detail.kind, &detail.key);
                    Effect::Pin(vec![Target { kind: detail.kind.clone(), key: detail.key.clone() }], !pinned)
                }
                None => Effect::None,
            },
        }
    }

    fn copy(&mut self, what: &str, text: String, now: i64) -> Effect {
        let what = if what.chars().count() > 32 {
            format!("{}\u{2026}", what.chars().take(31).collect::<String>())
        } else {
            what.to_string()
        };
        self.toasts.push(toast::Kind::Success, format!("Copied {what}"), now);
        Effect::Copy(text)
    }

    /// Time passed: toasts whose time is up go away.
    pub fn tick(&mut self, now: i64) {
        self.toasts.tick(now);
    }

    pub fn set_filter(&mut self, filter: String) {
        self.focus_want = Some(FocusWant::Header);
        if let Some(list) = &mut self.list {
            list.filter = filter.trim().to_lowercase();
            list.reorder();
        }
        self.filter = filter;
    }

    /// The header of the shown column at `column` was pressed.
    pub fn sort_by(&mut self, column: usize) {
        if let Some(list) = &mut self.list
            && let Some(&column) = list.shown.get(column)
        {
            list.sort = Sort::toggled(list.sort, column);
            list.reorder();
        }
    }

    /// The rows of the column chooser: every column of the list in the
    /// order they show, checked when shown, then the way back to the
    /// columns as the kind comes with them. The name cannot be hidden.
    pub fn chooser_items(&self) -> Vec<plancia_ui::menu::MenuItem<ChooserChoice>> {
        use plancia_ui::menu::MenuItem;
        let Some(list) = &self.list else { return Vec::new() };
        let layout = self.layouts.get(&list.kind.id());
        let arranged =
            layout.map_or_else(|| (0..list.view.columns.len()).collect(), |layout| layout.arranged(&list.view));
        let mut items: Vec<MenuItem<ChooserChoice>> = arranged
            .into_iter()
            .map(|index| (index, &list.view.columns[index]))
            .map(|(index, column)| match index {
                0 => MenuItem::disabled(column.title.clone()).check(true),
                _ => MenuItem::checked(column.title.clone(), list.shown.contains(&index), ChooserChoice::Toggle(index)),
            })
            .collect();
        items.push(MenuItem::Separator);
        // Nothing to reset: the row is there and does nothing.
        items.push(if layout.is_some_and(|layout| *layout != ColumnLayout::default()) {
            MenuItem::action(RESET_COLUMNS, ChooserChoice::Reset)
        } else {
            MenuItem::disabled(RESET_COLUMNS)
        });
        items
    }

    /// The header of a shown column is dragged over a gap between
    /// columns, dropped there, or the drag is given up.
    fn reorder_columns(&mut self, event: plancia_ui::table::Reorder) {
        use plancia_ui::table::{Reorder, moved};
        let Some(list) = &mut self.list else { return };
        match event {
            Reorder::Over { column, gap } => {
                list.reordering = (column > 0 && column < list.shown.len()).then_some((column, gap));
            }
            Reorder::Cancel => list.reordering = None,
            Reorder::Drop => {
                let Some((column, gap)) = list.reordering.take() else { return };
                if moved(column, gap).is_none() {
                    return;
                }
                let layout = self.layouts.entry(list.kind.id()).or_default();
                layout.move_column(&list.view, list.shown[column], list.shown.get(gap).copied());
                list.lay_out(layout);
                self.unsaved = true;
            }
        }
    }

    /// Put the columns of the list back as its kind comes with them:
    /// every column shown, at its own width and in its own place.
    fn reset_columns(&mut self) {
        let Some(list) = &mut self.list else { return };
        // Kept, empty, so that the settings file forgets the kind too.
        let layout = self.layouts.entry(list.kind.id()).or_default();
        *layout = ColumnLayout::default();
        list.reordering = None;
        list.lay_out(layout);
        self.unsaved = true;
    }

    /// Show or hide a column of the list, by its index in the view.
    fn toggle_column(&mut self, column: usize) {
        let Some(list) = &mut self.list else { return };
        let Some(title) = list.view.columns.get(column).map(|c| c.title.clone()).filter(|_| column > 0) else {
            return;
        };
        let layout = self.layouts.entry(list.kind.id()).or_default();
        if !layout.hidden.remove(&title) {
            layout.hidden.insert(title);
        }
        list.lay_out(layout);
        self.unsaved = true;
    }

    /// The edge of a shown column was grabbed, dragged, dropped or
    /// double-clicked.
    fn resize(&mut self, shown: usize, event: plancia_ui::table::Resize, now: i64) {
        use plancia_ui::table::{Resize, dragged_width};
        let Some(list) = &mut self.list else { return };
        let Some(&column) = list.shown.get(shown) else { return };
        let title = list.view.columns[column].title.clone();
        let width = match event {
            Resize::Grab(width) => {
                list.resizing = Some(shown);
                list.drag = Some((None, width));
                return;
            }
            Resize::Drop => {
                list.resizing = None;
                list.drag = None;
                // The width is kept once the drag is over, not on every move.
                self.unsaved = true;
                return;
            }
            Resize::Drag(x) => match &mut list.drag {
                Some((anchor, start)) => dragged_width(*start, *anchor.get_or_insert(x), x),
                None => return,
            },
            Resize::Fit => {
                list.resizing = None;
                list.drag = None;
                self.unsaved = true;
                list.fitted_width(column, now)
            }
        };
        let layout = self.layouts.entry(list.kind.id()).or_default();
        layout.widths.insert(title, width);
        list.lay_out(layout);
    }

    /// The row at a display position was pressed. Alone it selects that
    /// row and opens the side panel, or closes it if it shows that row
    /// already; with Ctrl it adds or removes the row;
    /// with Shift it selects the range from the last row pressed.
    pub fn select(&mut self, position: usize, now: i64) -> Effect {
        let Some(list) = &mut self.list else { return Effect::None };
        // A line that only says something cannot be selected.
        let Some(key) = list.line_id(position).filter(|id| id.slot() != NOTE) else { return Effect::None };
        let (ctrl, shift) = (self.modifiers.command(), self.modifiers.shift());
        if shift {
            list.select_range(position, ctrl);
        } else if ctrl {
            if !list.selection.remove(&key) {
                list.selection.insert(key.clone());
            }
            list.anchor = Some(key.clone());
        } else {
            // A press on the row whose panel is open closes the panel;
            // the row stays selected, and another press opens it again.
            let open_here =
                self.panel_open && self.detail.is_some() && list.selection.len() == 1 && list.selection.contains(&key);
            list.selection = BTreeSet::from([key.clone()]);
            list.anchor = Some(key.clone());
            self.panel_open = !open_here;
            if open_here && let Some(detail) = self.detail.take() {
                self.detail_tab = detail.tab;
            }
        }
        list.current = Some(key);
        self.focus_want = Some(FocusWant::TableByPointer);
        self.context = None;
        self.sync_detail(now)
    }

    /// Make the side panel show what the selection calls for: the one
    /// selected object while the panel is wanted, nothing otherwise (a
    /// selection of several is summarised from the list).
    fn sync_detail(&mut self, now: i64) -> Effect {
        let Some(list) = &self.list else {
            self.detail = None;
            return Effect::None;
        };
        // While its YAML or its values are being edited the panel stays
        // on its object.
        if self.detail.as_ref().is_some_and(Detail::is_editing) {
            return Effect::None;
        }
        let Some(line) = list.only_selected().filter(|_| self.panel_open) else {
            if let Some(detail) = self.detail.take() {
                self.detail_tab = detail.tab;
            }
            return Effect::None;
        };
        if self.detail.as_ref().is_some_and(|detail| detail.key == *line.key && detail.kind == *line.kind) {
            return Effect::None;
        }
        let tab = self.detail.as_ref().map_or(self.detail_tab, |d| d.tab);
        let mut detail = Detail::new(line.kind.clone(), line.key.clone(), tab);
        if let (Some(store), Api::Loaded(catalog)) = (&self.store, &self.api) {
            detail.related = Related::open(store, catalog, line.kind, line.key.namespace.as_deref());
            if crate::traffic::Panel::applies(line.kind) {
                let namespace = line.key.namespace.as_deref();
                detail.traffic = Some(crate::traffic::Panel::open(store, catalog, line.kind, namespace));
            }
        }
        detail.partial = list.is_partial(line.kind);
        detail.log_sources = list.log_sources(&line);
        if line.kind.is("", "Pod") {
            let containers = plancia_core::relation::containers(line.object);
            let first = containers.iter().find(|container| !container.init).or(containers.first());
            detail.shell_in = line.container.map(str::to_string).or(first.map(|container| container.name.clone()));
            detail.container = line.container.map(str::to_string);
            detail.containers = containers.len();
        }
        detail.status = list.view_of(line.kind).and_then(|view| row_status(view, &view.cells(line.object)));
        let effect = if detail.partial {
            // Show what the list knows while the whole object is read.
            detail.summarise(line.kind, line.object, now);
            detail.related.show(line.object);
            if let Some(traffic) = &mut detail.traffic {
                traffic.show(line.object);
            }
            Effect::Fetch(line.kind.clone(), line.key.clone())
        } else {
            detail.show(line.object, now);
            Effect::None
        };
        if line.top && line.kind.is("", "Node") {
            detail.pods = Some(Default::default());
        }
        self.detail = Some(detail);
        self.sync_pods();
        effect
    }

    /// Keep the honeycomb of the node in the side panel on the pods the
    /// list holds for it: those of the namespaces chosen.
    fn sync_pods(&mut self) {
        let (Some(list), Some(detail)) = (&self.list, &mut self.detail) else { return };
        if let Some(pods) = &mut detail.pods {
            let on_node = list.pods_of_row(&detail.key);
            pods.set(plancia_core::status::pod_cells(on_node.into_iter(), &HashMap::new()));
        }
    }

    /// Select this object and open the side panel on it as soon as the
    /// list on screen holds it.
    pub fn open_when_listed(&mut self, key: ObjKey, now: i64) -> Effect {
        self.reveal = Some(key);
        self.settle_reveal(now)
    }

    fn settle_reveal(&mut self, now: i64) -> Effect {
        let Some(list) = &mut self.list else { return Effect::None };
        let Some(key) = self.reveal.take_if(|key| list.index.contains_key(key)) else { return Effect::None };
        let line = LineId::top(key);
        list.selection = BTreeSet::from([line.clone()]);
        list.anchor = Some(line.clone());
        list.current = Some(line);
        self.panel_open = true;
        self.sync_detail(now)
    }

    /// Open or close the line at a display position, and watch what its
    /// children need.
    fn toggle(&mut self, position: usize) {
        let (Some(list), Some(store)) = (&mut self.list, &self.store) else { return };
        if list.toggle_at(position).is_none() {
            return;
        }
        let Some(id) = list.line_id(position) else { return };
        list.toggle(id);
        list.sync_watches(store);
        list.settle();
        let frozen = list.hovered;
        list.rebuild(frozen);
        self.context = None;
    }

    /// The objects the selected lines stand for, each once.
    pub fn targets(&self) -> Vec<Target> {
        let mut targets: Vec<Target> = Vec::new();
        for line in self.list.iter().flat_map(|list| list.selected_rows()) {
            if !targets.iter().any(|t| t.kind == *line.kind && t.key == *line.key) {
                targets.push(Target { kind: line.kind.clone(), key: line.key.clone() });
            }
        }
        targets
    }

    /// The operations that apply to everything selected, in menu order.
    /// One that turns a state around (pause, suspend, cordon) is offered
    /// in the direction the first object calls for.
    fn operations(&self) -> Vec<Operation> {
        let Some(list) = &self.list else { return Vec::new() };
        let lines = list.selected_rows();
        let Some(first) = lines.first() else { return Vec::new() };
        let held = plancia_core::ops::is_held(first.object);
        [
            Operation::Restart,
            Operation::Pause(!held),
            Operation::Reconcile(false),
            Operation::Reconcile(true),
            Operation::Suspend(!held),
            Operation::Trigger,
            Operation::Renew,
            Operation::HoldScaling(!held),
            Operation::Cordon(!held),
            Operation::Drain,
        ]
        .into_iter()
        .filter(|operation| lines.iter().all(|line| operation.applies_to(line.kind)))
        .collect()
    }

    /// The selected objects as an automation sees them, in the order of
    /// the list: kind, name, labels and, for a pod, its containers. An
    /// object selected on two lines of the tree counts once.
    pub fn automation_targets(&self) -> Vec<plancia_automation::Target> {
        let mut targets: Vec<plancia_automation::Target> = Vec::new();
        for line in self.list.iter().flat_map(|list| list.selected_rows()) {
            let containers = match line.kind.is("", "Pod") {
                true => line.object.data["spec"]["containers"]
                    .as_array()
                    .map(|containers| {
                        containers.iter().filter_map(|c| c["name"].as_str().map(str::to_string)).collect()
                    })
                    .unwrap_or_default(),
                false => Vec::new(),
            };
            let target = plancia_automation::Target {
                kind: line.kind.kind.clone(),
                name: line.key.name.clone(),
                namespace: line.key.namespace.clone(),
                labels: line.object.metadata.labels.clone().unwrap_or_default(),
                containers,
            };
            let same = |held: &plancia_automation::Target| {
                held.kind == target.kind && held.name == target.name && held.namespace == target.namespace
            };
            if !targets.iter().any(same) {
                targets.push(target);
            }
        }
        targets
    }

    /// The rows of the context menu, in their fixed order.
    pub fn context_items(&self) -> Vec<plancia_ui::menu::MenuItem<Command>> {
        use plancia_ui::Icon;
        use plancia_ui::menu::MenuItem;
        let targets = self.targets();
        let several = self.list.as_ref().is_some_and(|list| list.selection.len() > 1);
        let name = if several { "Copy names" } else { "Copy name" };
        let mut items = vec![
            MenuItem::action(name, Command::CopyName).with_icon(Some(Icon::Copy)),
            MenuItem::action("Copy as kubectl command", Command::CopyKubectl).with_icon(Icon::by_name("terminal")),
        ];
        if targets.is_empty() {
            return items;
        }
        // Pinning keeps the objects at hand in the left menu. It changes
        // nothing in the cluster, so a read-only cluster has it too.
        let pinned = targets.iter().all(|target| self.is_pinned(&target.kind, &target.key));
        items.push(match pinned {
            true => MenuItem::action(UNPIN, Command::Pin(false)).with_icon(crate::icons::unpin()),
            false => MenuItem::action(PIN, Command::Pin(true)).with_icon(Some(Icon::Pin)),
        });
        items.push(MenuItem::Separator);
        let has_logs = self
            .list
            .as_ref()
            .is_some_and(|list| list.only_selected().is_some_and(|line| !list.log_sources(&line).is_empty()));
        if has_logs {
            items.push(MenuItem::action("Logs", Command::Logs).with_icon(Icon::by_name("scroll-text")));
        }
        let is_pod = self.list.as_ref().is_some_and(|list| list.only_selected().is_some_and(|l| l.kind.is("", "Pod")));
        if is_pod && has_logs {
            items.push(MenuItem::action("Shell", Command::Shell).with_icon(Icon::by_name("terminal")));
            items.push(MenuItem::action("Files", Command::Files).with_icon(Some(crate::files_view::tab_icon())));
        }
        let is_node =
            self.list.as_ref().is_some_and(|list| list.only_selected().is_some_and(|l| l.kind.is("", "Node")));
        if is_node {
            items.push(
                MenuItem::action("Shell on node\u{2026}", Command::NodeShell).with_icon(Icon::by_name("terminal")),
            );
        }
        if let [only] = targets.as_slice()
            && only.kind.is("", "ServiceAccount")
        {
            let icon = Icon::by_name(crate::icons::action::CHECK_ACCESS);
            items.push(MenuItem::action("Check access", Command::CheckAccess).with_icon(icon));
        }
        if let [only] = targets.as_slice()
            && Operation::Scale(0).applies_to(&only.kind)
        {
            items.push(MenuItem::action("Scale\u{2026}", Command::Scale).with_icon(Icon::by_name("chevrons-up-down")));
        }
        for operation in self.operations() {
            let icon = match operation {
                Operation::Restart => "rotate-cw",
                Operation::Renew => "calendar-sync",
                Operation::Reconcile(_) => "refresh-cw",
                Operation::Pause(true) | Operation::Suspend(true) | Operation::HoldScaling(true) => "pause",
                Operation::Pause(false)
                | Operation::Suspend(false)
                | Operation::HoldScaling(false)
                | Operation::Trigger
                | Operation::Cordon(false) => "play",
                Operation::Cordon(true) => "ban",
                Operation::Drain => "drain",
                _ => "",
            };
            items.push(MenuItem::action(operation.verb(), Command::Do(operation)).with_icon(Icon::by_name(icon)));
        }
        // The automations that apply to everything selected. On several
        // objects each gets a run of its own.
        let chosen = self.automation_targets();
        let applying = self.recipes.iter().enumerate().filter(|(_, recipe)| recipe.applies_to_all(&chosen));
        for (count, (at, recipe)) in applying.enumerate() {
            if count == 0 && !matches!(items.last(), Some(MenuItem::Separator)) {
                items.push(MenuItem::Separator);
            }
            // Three dots where it asks something first, as it always
            // does on several objects.
            let label = match recipe.destructive || !recipe.params.is_empty() || chosen.len() > 1 {
                true => format!("{}\u{2026}", recipe.name),
                false => recipe.name.clone(),
            };
            items.push(MenuItem::action(label, Command::Automate(at as u16)).with_icon(Icon::by_name("workflow")));
        }
        if !matches!(items.last(), Some(MenuItem::Separator)) {
            items.push(MenuItem::Separator);
        }
        let delete = MenuItem::action("Delete", Command::Do(Operation::Delete))
            .with_icon(Icon::by_name("trash-2"))
            .with_shortcut(Some("Del"))
            .destructive();
        items.push(delete);
        if self.protect.read_only {
            // What would change the cluster stays in its place, disabled,
            // and the last row says why.
            for item in &mut items {
                if let MenuItem::Action(action) = item
                    && action.on_press.is_some_and(Command::writes)
                {
                    action.on_press = None;
                }
            }
            items.push(MenuItem::Separator);
            items.push(MenuItem::disabled(crate::protect::READ_ONLY_ROW).with_icon(Some(Icon::Lock)));
        }
        items
    }

    /// Whether the question on screen wants the name of the cluster
    /// typed, on a protected cluster: what deletes (a delete, a drain,
    /// which evicts) and applying edited YAML, which can change anything.
    /// The other questions are plain ones: a restart and a certificate's
    /// renewal, which ask everywhere, and cordoning and scaling to zero,
    /// which ask only on a protected cluster.
    pub fn guarded(&self) -> bool {
        self.protect.is_protected()
            && match &self.ask {
                Some(Ask::Confirm { operation, .. }) => matches!(operation, Operation::Delete | Operation::Drain),
                // A root shell on a node can change anything on it.
                Some(Ask::Apply { .. } | Ask::SaveSecret { .. } | Ask::NodeShell { .. }) => true,
                Some(Ask::Scale { .. } | Ask::DiscardSecret { .. } | Ask::Upload { .. }) | None => false,
            }
    }

    /// Ask before a shell is opened on `node`: it is root there, and it
    /// starts a privileged pod.
    fn ask_node_shell(&mut self, node: String) -> Effect {
        let ask = plancia_ui::confirm::Confirm {
            title: format!("Open a shell on node {node}?"),
            namespace: None,
            cluster: self.context_name.clone(),
            sentence: "The shell is root on the node and can change anything on it. It runs through a privileged \
                       pod that Plancia starts on the node and deletes when the shell ends."
                .to_string(),
            // The title names the node: no list repeats it.
            objects: Vec::new(),
            action: "Open root shell".to_string(),
            destructive: false,
        };
        self.ask = Some(Ask::NodeShell { ask, node });
        Effect::None
    }

    /// Files of this computer were chosen to be copied into `dir` of a
    /// container, for the files tab `dock`. Where names are already
    /// there (`replaced`), and on a protected cluster, a question is put
    /// first; else the upload starts at once.
    pub fn ask_upload(
        &mut self,
        dock: crate::dock::DockId,
        place: &plancia_core::files::Place,
        dir: String,
        sources: Vec<std::path::PathBuf>,
        replaced: &[String],
        now: i64,
    ) -> Effect {
        if self.protect.read_only {
            return self.refuse("Nothing was uploaded", now);
        }
        if replaced.is_empty() && !self.protect.is_protected() {
            return Effect::Upload(dock, dir, sources);
        }
        let names: Vec<String> =
            sources.iter().filter_map(|source| plancia_core::files::tar::carried_name(source)).collect();
        let what = match names.as_slice() {
            [only] => only.clone(),
            several => format!("{} items", several.len()),
        };
        let sentence = match replaced {
            [] => format!("They are copied into container {} of pod {}.", place.container, place.pod.name),
            [only] => format!("{only} is already there and is replaced."),
            several => format!("{} of them are already there and are replaced: {}.", several.len(), several.join(", ")),
        };
        let ask = plancia_ui::confirm::Confirm {
            title: format!("Upload {what} to {dir}?"),
            namespace: place.pod.namespace.clone(),
            cluster: self.context_name.clone(),
            sentence,
            objects: names,
            action: if replaced.is_empty() { "Upload".to_string() } else { "Upload and replace".to_string() },
            // Not the bin of a delete: the button says what it does.
            destructive: false,
        };
        self.ask = Some(Ask::Upload { ask, dock, dir, sources });
        Effect::None
    }

    /// Say that the cluster is read-only and that `what` was not done.
    fn refuse(&mut self, what: &str, now: i64) -> Effect {
        self.toasts.push(toast::Kind::Failure, crate::protect::refusal(what), now);
        Effect::None
    }

    /// The question to ask before `operation` runs on `targets`.
    fn confirmation(&self, operation: Operation, targets: &[Target]) -> plancia_ui::confirm::Confirm {
        let same_kind = targets.windows(2).all(|pair| pair[0].kind == pair[1].kind);
        let first = &targets[0];
        let what = match targets {
            [only] => format!("{} {}", only.kind.kind, only.key.name),
            _ if same_kind => format!("{} {}", targets.len(), first.kind.plural),
            _ => format!("{} resources", targets.len()),
        };
        let namespace =
            first.key.namespace.clone().filter(|ns| targets.iter().all(|t| t.key.namespace.as_ref() == Some(ns)));
        // Without one namespace for all, each name says where it is.
        let objects = targets
            .iter()
            .map(|target| if namespace.is_some() { target.key.name.clone() } else { target.key.to_string() })
            .collect();
        // Scaling asks only when it stops everything, and says so.
        let (verb, sentence) = match operation {
            Operation::Scale(0) => ("Scale to zero", "Every pod is stopped until it is scaled up again."),
            Operation::Cordon(true) => ("Cordon", "No new pod is scheduled on the node. The pods on it stay."),
            // What it means for the kind, where the selection is of one.
            _ if same_kind => (operation.verb(), operation.sentence_on(&first.kind)),
            _ => (operation.verb(), operation.sentence()),
        };
        plancia_ui::confirm::Confirm {
            title: format!("{verb} {what}?"),
            namespace,
            cluster: self.context_name.clone(),
            sentence: sentence.to_string(),
            objects,
            action: format!("{verb} {what}"),
            destructive: matches!(operation, Operation::Delete | Operation::Drain | Operation::Scale(0)),
        }
    }

    /// The question on screen was answered.
    fn answer(&mut self, event: AskEvent) -> Effect {
        match (event, self.ask.take()) {
            (AskEvent::Input(text), Some(Ask::Scale { target, current, .. })) => {
                // Digits only: a count of replicas.
                let text = text.chars().filter(char::is_ascii_digit).take(5).collect();
                self.ask = Some(Ask::Scale { target, current, text });
                Effect::None
            }
            (AskEvent::Confirm, Some(Ask::Confirm { operation, targets, .. })) => Effect::Operate(targets, operation),
            (AskEvent::Confirm, Some(Ask::Apply { .. })) => self.send_yaml(false),
            (AskEvent::Confirm, Some(Ask::NodeShell { node, .. })) => Effect::NodeShell(node),
            (AskEvent::Confirm, Some(Ask::Upload { dock, dir, sources, .. })) => Effect::Upload(dock, dir, sources),
            (AskEvent::Confirm, Some(Ask::SaveSecret { .. })) => self.send_secret(),
            (AskEvent::Confirm, Some(Ask::DiscardSecret { .. })) => {
                self.drop_secret_edit();
                Effect::None
            }
            (AskEvent::Confirm, Some(Ask::Scale { target, current, text })) => match text.parse::<i32>() {
                // On a protected cluster stopping every pod is asked
                // about once more.
                Ok(0) if current != 0 && self.protect.is_protected() => {
                    let targets = vec![target];
                    let ask = self.confirmation(Operation::Scale(0), &targets);
                    self.ask = Some(Ask::Confirm { ask, operation: Operation::Scale(0), targets });
                    Effect::None
                }
                Ok(replicas) if replicas != current => Effect::Operate(vec![target], Operation::Scale(replicas)),
                Ok(_) => Effect::None,
                Err(_) => {
                    self.ask = Some(Ask::Scale { target, current, text });
                    Effect::None
                }
            },
            (AskEvent::Input(_), ask) => {
                self.ask = ask;
                Effect::None
            }
            (AskEvent::Cancel, _) | (AskEvent::Confirm, None) => Effect::None,
        }
    }

    /// The YAML editor of the side panel.
    fn edit(&mut self, event: EditEvent, now: i64) -> Effect {
        let Some(detail) = &mut self.detail else { return Effect::None };
        let target = (detail.kind.clone(), detail.key.clone());
        // Nothing of a read-only cluster is edited or sent. An editor
        // that was open when it became read-only can still be left.
        if self.protect.read_only && matches!(event, EditEvent::Begin | EditEvent::Apply) {
            let what = if matches!(event, EditEvent::Begin) { "Not edited" } else { "Not applied" };
            self.toasts.push(toast::Kind::Failure, crate::protect::refusal(what), now);
            return Effect::None;
        }
        match (event, &mut detail.edit) {
            (EditEvent::Begin, None) if !detail.deleted && detail.secret.is_none() => {
                // The latest version is read whole: what the list holds may
                // be a part, and a Secret's values are hidden in the view.
                detail.edit = Some(Edit { editor: Editor::default(), state: EditState::Loading, schema: None });
                detail.tab = DetailTab::Yaml;
                Effect::FetchForEdit(target.0, target.1)
            }
            (EditEvent::Cancel, _) => {
                detail.edit = None;
                Effect::None
            }
            (EditEvent::Editor(event), Some(edit)) if edit.state != EditState::Loading => {
                let outcome = edit.editor.update(event);
                // A change makes an earlier answer of the server stale.
                if outcome.edited && edit.state != EditState::Applying {
                    edit.state = EditState::Editing;
                }
                // Ctrl+S is Apply, when Apply can be pressed.
                if outcome.save && !edit.editor.has_errors() {
                    return self.edit(EditEvent::Apply, now);
                }
                Effect::Editor(outcome.effect)
            }
            (event @ (EditEvent::Validate | EditEvent::Apply), Some(edit))
                if !matches!(edit.state, EditState::Loading | EditState::Checking | EditState::Applying) =>
            {
                let dry_run = matches!(event, EditEvent::Validate);
                // On a protected cluster the edited YAML is sent only
                // after a question with the cluster's name. A dry run
                // stores nothing and is not asked about.
                if !dry_run && self.protect.is_protected() {
                    let what = format!("{} {}", target.0.kind, target.1.name);
                    self.ask = Some(Ask::Apply {
                        ask: plancia_ui::confirm::Confirm {
                            title: format!("Apply the edited YAML of {what}?"),
                            namespace: target.1.namespace.clone(),
                            cluster: self.context_name.clone(),
                            sentence: "The object in the cluster is replaced by what the editor holds.".to_string(),
                            objects: vec![target.1.name.clone()],
                            action: format!("Apply to {what}"),
                            destructive: false,
                        },
                    });
                    return Effect::None;
                }
                self.send_yaml(dry_run)
            }
            _ => Effect::None,
        }
    }

    /// Send the YAML in the editor of the side panel: as a dry run, or to
    /// be stored.
    fn send_yaml(&mut self, dry_run: bool) -> Effect {
        let Some(detail) = &mut self.detail else { return Effect::None };
        let Some(edit) = detail
            .edit
            .as_mut()
            .filter(|edit| !matches!(edit.state, EditState::Loading | EditState::Checking | EditState::Applying))
        else {
            return Effect::None;
        };
        edit.state = if dry_run { EditState::Checking } else { EditState::Applying };
        // What is on its way to be stored is not changed under it.
        edit.editor.lock(!dry_run);
        Effect::ApplyYaml(detail.kind.clone(), detail.key.clone(), edit.editor.text().to_string(), dry_run)
    }

    /// The whole object arrived for editing.
    pub fn edit_loaded(
        &mut self,
        kind: &ResourceKind,
        key: &ObjKey,
        result: Result<Arc<DynamicObject>, String>,
    ) -> Effect {
        let Some(detail) = self.detail.as_mut().filter(|d| &d.kind == kind && &d.key == key) else {
            return Effect::None;
        };
        let Some(edit) = detail.edit.as_mut().filter(|edit| edit.state == EditState::Loading) else {
            return Effect::None;
        };
        match result {
            Ok(object) => {
                let assist = crate::assist::Yaml::of(edit.schema.clone());
                edit.editor = Editor::with_assist(&yaml::to_yaml_whole(&object), assist);
                edit.state = EditState::Editing;
                Effect::FocusEditor
            }
            Err(error) => {
                edit.state = EditState::Failed(error);
                Effect::None
            }
        }
    }

    /// The cluster said which fields the kind of the edited object has,
    /// or that it does not say.
    pub fn schema_loaded(&mut self, kind: &ResourceKind, key: &ObjKey, schema: Option<Arc<Schema>>) {
        let Some(detail) = self.detail.as_mut().filter(|d| &d.kind == kind && &d.key == key) else { return };
        let Some(edit) = &mut detail.edit else { return };
        edit.schema = schema.clone();
        if edit.state != EditState::Loading {
            edit.editor.set_assist(Some(Box::new(crate::assist::Yaml::of(schema))));
        }
    }

    /// The editor of the YAML being edited, if one is open.
    pub fn editor(&self) -> Option<&Editor> {
        self.detail.as_ref().and_then(|detail| detail.edit.as_ref()).map(|edit| &edit.editor)
    }

    /// The server answered a dry run or an apply of the edited YAML.
    pub fn applied(
        &mut self,
        kind: &ResourceKind,
        key: &ObjKey,
        dry_run: bool,
        result: Result<Arc<DynamicObject>, String>,
        now: i64,
    ) -> Effect {
        let Some(detail) = self.detail.as_mut().filter(|d| &d.kind == kind && &d.key == key) else {
            return Effect::None;
        };
        let Some(edit) = &mut detail.edit else { return Effect::None };
        match result {
            Ok(_) if dry_run => edit.state = EditState::Checked,
            Ok(object) => {
                detail.edit = None;
                detail.show(&object, now);
                self.toasts.push(toast::Kind::Success, format!("Applied {}", key.name), now);
            }
            Err(error) => {
                edit.editor.lock(false);
                // The fields the server names are marked on their lines.
                let remarks = plancia_core::assist::refusals(edit.editor.text(), &error)
                    .into_iter()
                    .map(|finding| editor::Problem {
                        line: finding.line,
                        severity: editor::Severity::Error,
                        message: finding.message,
                    })
                    .collect();
                edit.state = EditState::Failed(error);
                return Effect::Editor(edit.editor.remark(remarks));
            }
        }
        Effect::None
    }

    /// The values of the Secret in the side panel: showing one, and the
    /// edit of them all.
    fn secret(&mut self, event: secret::Event, now: i64) -> Effect {
        use secret::{Event, Outcome, SecretEdit, State};
        let Some(detail) = self.detail.as_mut().filter(|detail| detail.is_secret()) else { return Effect::None };
        let target = (detail.kind.clone(), detail.key.clone());
        // Nothing of a read-only cluster is edited or sent. An edit that
        // was open when it became read-only can still be left.
        if self.protect.read_only && matches!(event, Event::Begin | Event::Save | Event::Reload) {
            let what = if matches!(event, Event::Save) { "Not saved" } else { "Not edited" };
            self.toasts.push(toast::Kind::Failure, crate::protect::refusal(what), now);
            return Effect::None;
        }
        match (event, &mut detail.secret) {
            (Event::Show(at, shown), _) => {
                if let Some(entry) = detail.data.get(at) {
                    let key = entry.key.clone();
                    if shown {
                        detail.shown.insert(key);
                    } else if detail.revealed {
                        // Hiding one of all: the others stay.
                        detail.revealed = false;
                        detail.shown = detail.data.iter().map(|entry| entry.key.clone()).collect();
                        detail.shown.remove(&key);
                    } else {
                        detail.shown.remove(&key);
                    }
                }
                Effect::None
            }
            (Event::Begin, None) if !detail.deleted && detail.edit.is_none() => {
                // The latest version is read whole: the edit is worked
                // out against it and saved against its version.
                detail.secret = Some(SecretEdit::loading());
                detail.tab = DetailTab::Summary;
                Effect::FetchSecret(target.0, target.1)
            }
            (Event::Reload, Some(edit)) if edit.state == State::Conflict => {
                *edit = SecretEdit::loading();
                Effect::FetchSecret(target.0, target.1)
            }
            (Event::Cancel, Some(edit)) if edit.state != State::Saving => {
                detail.secret = None;
                Effect::None
            }
            (Event::Add, Some(edit)) => match edit.add() {
                Some(row) => Effect::Focus(secret::key_id(row)),
                None => Effect::None,
            },
            (Event::Remove(row), Some(edit)) => {
                edit.remove(row, true);
                Effect::None
            }
            (Event::Restore(row), Some(edit)) => {
                edit.remove(row, false);
                Effect::None
            }
            (Event::Key(row, key), Some(edit)) => {
                edit.rename(row, key);
                Effect::None
            }
            (Event::Value(row, action), Some(edit)) => {
                edit.type_in(row, action);
                Effect::None
            }
            (Event::Reveal(row, shown), Some(edit)) => {
                edit.reveal(row, shown);
                Effect::None
            }
            (Event::Save, Some(edit)) if edit.is_open() => match edit.seal() {
                Outcome::Invalid => {
                    edit.state = State::Editing;
                    Effect::None
                }
                Outcome::Unchanged => {
                    detail.secret = None;
                    self.toasts.push(toast::Kind::Success, format!("Nothing changed in {}", target.1.name), now);
                    Effect::None
                }
                Outcome::Change(sealed) => {
                    edit.hold(sealed.clone());
                    // On a protected cluster the values are sent only
                    // after a question with the cluster's name.
                    if self.protect.is_protected() {
                        let (set, removed) = sealed.counts();
                        let plural = |count: usize, one: &str, many: &str| match count {
                            1 => format!("1 {one}"),
                            count => format!("{count} {many}"),
                        };
                        let sentence = match (set, removed) {
                            (set, 0) => format!("{} set.", plural(set, "value is", "values are")),
                            (0, removed) => format!("{} removed.", plural(removed, "key is", "keys are")),
                            (set, removed) => format!(
                                "{} set and {} removed.",
                                plural(set, "value is", "values are"),
                                plural(removed, "key is", "keys are")
                            ),
                        };
                        let what = format!("Secret {}", target.1.name);
                        self.ask = Some(Ask::SaveSecret {
                            ask: plancia_ui::confirm::Confirm {
                                title: format!("Save the values of {what}?"),
                                namespace: target.1.namespace.clone(),
                                cluster: self.context_name.clone(),
                                sentence,
                                objects: vec![target.1.name.clone()],
                                action: format!("Save {what}"),
                                destructive: false,
                            },
                        });
                        return Effect::None;
                    }
                    self.send_secret()
                }
            },
            _ => Effect::None,
        }
    }

    /// The name of the Secret whose values are being edited with changes
    /// that are not saved: leaving it now would lose them.
    pub fn secret_unsaved(&self) -> Option<&str> {
        let detail = self.detail.as_ref()?;
        detail.secret.as_ref().filter(|edit| edit.is_changed()).map(|_| detail.key.name.as_str())
    }

    /// Whether the values of a Secret are being edited at all.
    pub fn secret_editing(&self) -> bool {
        self.detail.as_ref().is_some_and(|detail| detail.secret.is_some())
    }

    /// Leave the edit of a Secret's values, with whatever was typed.
    pub fn drop_secret_edit(&mut self) {
        if let Some(detail) = &mut self.detail {
            detail.secret = None;
        }
    }

    /// Hide the values of a Secret that show: the window is going away.
    pub fn hide_secret_values(&mut self) {
        if let Some(detail) = &mut self.detail {
            detail.revealed = false;
            detail.shown.clear();
            if let Some(edit) = &mut detail.secret {
                edit.hide_all();
            }
        }
    }

    /// Send the change of the Secret's values that was worked out.
    fn send_secret(&mut self) -> Effect {
        let Some(detail) = &mut self.detail else { return Effect::None };
        let Some(edit) = detail.secret.as_mut().filter(|edit| edit.is_open()) else { return Effect::None };
        let Some(sealed) = edit.take_held() else { return Effect::None };
        edit.state = secret::State::Saving;
        Effect::SaveSecret(detail.kind.clone(), detail.key.clone(), sealed)
    }

    /// The whole Secret arrived for editing.
    pub fn secret_loaded(&mut self, kind: &ResourceKind, key: &ObjKey, result: Result<Arc<DynamicObject>, String>) {
        let Some(detail) = self.detail.as_mut().filter(|d| &d.kind == kind && &d.key == key) else { return };
        let (revealed, shown) = (detail.revealed, detail.shown.clone());
        let Some(edit) = detail.secret.as_mut().filter(|edit| edit.state == secret::State::Loading) else { return };
        let loaded = result.and_then(|object| edit.load(object, |key| revealed || shown.contains(key)));
        if let Err(error) = loaded {
            edit.state = secret::State::Failed(plancia_ui::widget::sentence(error));
        }
    }

    /// The server answered the change of a Secret's values.
    pub fn secret_saved(
        &mut self,
        kind: &ResourceKind,
        key: &ObjKey,
        result: Result<Arc<DynamicObject>, plancia_core::SessionError>,
        now: i64,
    ) {
        let Some(detail) = self.detail.as_mut().filter(|d| &d.kind == kind && &d.key == key) else { return };
        let Some(edit) = detail.secret.as_mut().filter(|edit| edit.state == secret::State::Saving) else { return };
        match result {
            Ok(object) => {
                detail.secret = None;
                detail.show(&object, now);
                self.toasts.push(toast::Kind::Success, format!("Saved the values of {}", key.name), now);
            }
            // The Secret is not the one the edit started from.
            Err(plancia_core::SessionError::Api { code: 409, .. }) => edit.state = secret::State::Conflict,
            Err(error) => edit.state = secret::State::Failed(plancia_ui::widget::sentence(error.to_string())),
        }
    }

    /// The editor of the YAML being edited, to change it.
    pub fn editor_mut(&mut self) -> Option<&mut Editor> {
        self.detail.as_mut().and_then(|detail| detail.edit.as_mut()).map(|edit| &mut edit.editor)
    }

    /// The operations asked for came back: say how they went.
    pub fn operated(&mut self, operation: Operation, outcomes: &[Outcome], now: i64) {
        let failed: Vec<&Outcome> = outcomes.iter().filter(|(_, result)| result.is_err()).collect();
        let done = outcomes.len() - failed.len();
        if let [(target, Ok(said))] = outcomes {
            // One object: its name, and what the server did with it.
            let said = if said == &operation.done() { format!("{said} {}", target.key.name) } else { said.clone() };
            self.toasts.push(toast::Kind::Success, said, now);
        } else if done > 0 {
            self.toasts.push(toast::Kind::Success, format!("{} {done} objects", operation.done()), now);
        }
        if let Some((target, Err(error))) = failed.first() {
            let more = match failed.len() {
                1 => String::new(),
                count => format!(" (and {} more)", count - 1),
            };
            let _ = target;
            self.toasts.push(
                toast::Kind::Failure,
                format!("{}{more}", plancia_ui::widget::sentence(error.clone())),
                now,
            );
        }
    }

    /// The read-only `kubectl get` for the selected rows, with the context
    /// and the namespace spelled out: one line per namespace.
    pub fn kubectl_command(&self) -> Option<String> {
        let list = self.list.as_ref()?;
        // One line per kind and namespace; a container stands for its pod.
        let mut groups: Vec<(&ResourceKind, Option<&str>, Vec<&str>)> = Vec::new();
        for line in list.selected_rows() {
            let namespace = line.key.namespace.as_deref();
            match groups.iter_mut().find(|(kind, ns, _)| *kind == line.kind && *ns == namespace) {
                Some((_, _, names)) if names.contains(&line.key.name.as_str()) => {}
                Some((_, _, names)) => names.push(&line.key.name),
                None => groups.push((line.kind, namespace, vec![&line.key.name])),
            }
        }
        let lines: Vec<String> = groups
            .into_iter()
            .map(|(kind, namespace, names)| {
                let scope = namespace.map(|ns| format!(" -n {ns}")).unwrap_or_default();
                format!("kubectl --context {} get {} {}{scope}", self.context_name, kind.id(), names.join(" "))
            })
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    fn run(&mut self, command: Command, now: i64) -> Effect {
        self.context = None;
        // A key or the command palette may ask for what the menu disables.
        if self.protect.read_only && command.writes() {
            let what = match command {
                Command::Shell | Command::NodeShell => "No shell was opened".to_string(),
                Command::Automate(_) => "The automation was not run".to_string(),
                Command::Scale => "Not scaled".to_string(),
                Command::Do(operation) => format!("{} was not done", operation.verb()),
                _ => String::new(),
            };
            return self.refuse(&what, now);
        }
        let Some(list) = &self.list else { return Effect::None };
        match command {
            // Logs and shells open in the dock; the side panel stays as it is.
            Command::Logs => {
                let Some(line) = list.only_selected() else { return Effect::None };
                let sources = list.log_sources(&line);
                if sources.is_empty() {
                    return Effect::None;
                }
                let containers = plancia_core::relation::containers(line.object).len();
                let pod = line.kind.is("", "Pod");
                let title = crate::dock::title(&line.key.name, line.container.filter(|_| pod), containers);
                Effect::OpenLogs(title, sources)
            }
            Command::CheckAccess => {
                let account = list.only_selected().filter(|line| line.kind.is("", "ServiceAccount"));
                match account.and_then(|line| line.key.namespace.clone().map(|ns| (ns, line.key.name.clone()))) {
                    Some((namespace, name)) => Effect::CheckAccess(namespace, name),
                    None => Effect::None,
                }
            }
            Command::Shell => {
                let Some(line) = list.only_selected().filter(|line| line.kind.is("", "Pod")) else {
                    return Effect::None;
                };
                let containers = plancia_core::relation::containers(line.object);
                let first = containers.iter().find(|container| !container.init).or(containers.first());
                let Some(container) = line.container.map(str::to_string).or(first.map(|c| c.name.clone())) else {
                    return Effect::None;
                };
                let title = crate::dock::title(&line.key.name, Some(&container), containers.len());
                Effect::OpenShell(title, line.key.clone(), container)
            }
            Command::Files => {
                let Some(line) = list.only_selected().filter(|line| line.kind.is("", "Pod")) else {
                    return Effect::None;
                };
                let containers = plancia_core::relation::containers(line.object);
                let first = containers.iter().find(|container| !container.init).or(containers.first());
                let Some(container) = line.container.map(str::to_string).or(first.map(|c| c.name.clone())) else {
                    return Effect::None;
                };
                let title = crate::dock::title(&line.key.name, Some(&container), containers.len());
                Effect::OpenFiles(title, line.key.clone(), container)
            }
            Command::NodeShell => {
                let Some(node) =
                    list.only_selected().filter(|line| line.kind.is("", "Node")).map(|line| line.key.name.clone())
                else {
                    return Effect::None;
                };
                self.ask_node_shell(node)
            }
            Command::Automate(at) => match (self.recipes.get(at as usize), self.automation_targets()) {
                (Some(recipe), targets) if recipe.applies_to_all(&targets) => {
                    Effect::Automate(recipe.name.clone(), targets)
                }
                _ => Effect::None,
            },
            Command::Scale => {
                let Some(line) = list.only_selected() else { return Effect::None };
                // A slim object may not say how many it has: start from 1.
                let current = plancia_core::ops::replicas(line.object).unwrap_or(1);
                let target = Target { kind: line.kind.clone(), key: line.key.clone() };
                self.ask = Some(Ask::Scale { target, current, text: current.to_string() });
                Effect::FocusScale
            }
            Command::Do(operation) => {
                let targets: Vec<Target> =
                    self.targets().into_iter().filter(|target| operation.applies_to(&target.kind)).collect();
                if targets.is_empty() {
                    return Effect::None;
                }
                // A protected cluster also asks before a node is cordoned.
                let cordon = operation == Operation::Cordon(true) && self.protect.is_protected();
                if operation.needs_confirmation() || cordon {
                    let ask = self.confirmation(operation, &targets);
                    self.ask = Some(Ask::Confirm { ask, operation, targets });
                    Effect::None
                } else {
                    Effect::Operate(targets, operation)
                }
            }
            Command::CopyName => {
                let names: Vec<&str> = list.selected_rows().iter().map(|line| line.name).collect();
                let what = match names.as_slice() {
                    [] => return Effect::None,
                    [name] => name.to_string(),
                    several => format!("{} names", several.len()),
                };
                let text = names.join("\n");
                self.copy(&what, text, now)
            }
            Command::CopyKubectl => match self.kubectl_command() {
                Some(command) => self.copy("the kubectl command", command, now),
                None => Effect::None,
            },
            Command::Pin(pin) => match self.targets() {
                targets if targets.is_empty() => Effect::None,
                targets => Effect::Pin(targets, pin),
            },
        }
    }

    /// A key no widget used. It goes to whatever is open on top: the
    /// namespace picker, the context menu, else the table when it has the
    /// keyboard.
    fn key(&mut self, key: keyboard::Key, modifiers: keyboard::Modifiers, names: Vec<String>, now: i64) -> Effect {
        use keyboard::Key;
        use keyboard::key::Named;
        // Ctrl+Shift+N opens the namespace checklist from anywhere, also
        // over another pop-up of the view, which closes.
        if modifiers.command() && modifiers.shift() && matches!(key.as_ref(), Key::Character("n" | "N")) {
            self.close_popups();
            self.namespace_names = names;
            self.picker.update(picker::Event::Open, &self.namespace_names, &mut self.namespaces);
            return Effect::FocusPicker;
        }
        // Ctrl+Shift+B opens the saved views of the list, or closes them.
        if modifiers.command() && modifiers.shift() && matches!(key.as_ref(), Key::Character("b" | "B")) {
            let open = self.views_menu.is_none() && self.list.is_some();
            self.close_popups();
            self.views_menu = open.then_some(None);
            self.focus_want = Some(FocusWant::Header);
            return Effect::None;
        }
        // The slash, or Ctrl+F, goes to the filter of the list.
        if !self.popup_open() && self.list.is_some() && is_filter_key(&key, modifiers) {
            self.focus_want = Some(FocusWant::Header);
            return Effect::FocusFilter;
        }
        if self.picker.open {
            let event = match key.as_ref() {
                Key::Named(Named::ArrowDown) => picker::Event::Move(1),
                Key::Named(Named::ArrowUp) => picker::Event::Move(-1),
                Key::Named(Named::Escape) => picker::Event::Close,
                _ => return Effect::None,
            };
            self.picker.update(event, &self.namespace_names, &mut self.namespaces);
            return Effect::None;
        }
        if let Some((hidden, highlighted)) = self.more_menu {
            use plancia_ui::menu::{MenuKey, MenuOutcome, handle_key};
            let menu_key = match key.as_ref() {
                Key::Named(Named::ArrowDown) => MenuKey::Down,
                Key::Named(Named::ArrowUp) => MenuKey::Up,
                Key::Named(Named::Home) => MenuKey::Home,
                Key::Named(Named::End) => MenuKey::End,
                Key::Named(Named::Enter) => MenuKey::Enter,
                Key::Named(Named::Escape) => MenuKey::Escape,
                _ => return Effect::None,
            };
            let mut highlighted = highlighted;
            return match handle_key(&mut highlighted, &self.more_items(hidden), menu_key) {
                MenuOutcome::Moved => {
                    self.more_menu = Some((hidden, highlighted));
                    Effect::None
                }
                MenuOutcome::Run(choice) => self.run_more(choice),
                MenuOutcome::Close => {
                    self.more_menu = None;
                    Effect::None
                }
            };
        }
        if let Some(highlighted) = self.views_menu {
            use plancia_ui::menu::{MenuKey, MenuOutcome, handle_key};
            let menu_key = match key.as_ref() {
                Key::Named(Named::ArrowDown) => MenuKey::Down,
                Key::Named(Named::ArrowUp) => MenuKey::Up,
                Key::Named(Named::Home) => MenuKey::Home,
                Key::Named(Named::End) => MenuKey::End,
                Key::Named(Named::Enter) => MenuKey::Enter,
                Key::Named(Named::Escape) => MenuKey::Escape,
                _ => return Effect::None,
            };
            let mut highlighted = highlighted;
            let existing = Some(names.as_slice()).filter(|names| !names.is_empty());
            return match handle_key(&mut highlighted, &self.view_menu_items(existing), menu_key) {
                MenuOutcome::Moved => {
                    self.views_menu = Some(highlighted);
                    Effect::None
                }
                MenuOutcome::Run(choice) => {
                    self.views_menu = None;
                    Effect::View(choice)
                }
                MenuOutcome::Close => {
                    self.views_menu = None;
                    Effect::None
                }
            };
        }
        if let Some(highlighted) = self.chooser {
            use plancia_ui::menu::{MenuKey, MenuOutcome, handle_key};
            let menu_key = match key.as_ref() {
                Key::Named(Named::ArrowDown) => MenuKey::Down,
                Key::Named(Named::ArrowUp) => MenuKey::Up,
                Key::Named(Named::Home) => MenuKey::Home,
                Key::Named(Named::End) => MenuKey::End,
                Key::Named(Named::Enter | Named::Space) => MenuKey::Enter,
                Key::Named(Named::Escape) => MenuKey::Escape,
                _ => return Effect::None,
            };
            let mut highlighted = highlighted;
            match handle_key(&mut highlighted, &self.chooser_items(), menu_key) {
                MenuOutcome::Moved => self.chooser = Some(highlighted),
                // A checkbox menu stays open: several columns can be set.
                MenuOutcome::Run(ChooserChoice::Toggle(column)) => {
                    self.toggle_column(column);
                    self.chooser = Some(highlighted);
                }
                MenuOutcome::Run(ChooserChoice::Reset) => {
                    self.reset_columns();
                    self.chooser = Some(highlighted);
                }
                MenuOutcome::Close => self.chooser = None,
            }
            return Effect::None;
        }
        if let Some(menu) = &mut self.context {
            use plancia_ui::menu::{MenuKey, MenuOutcome, handle_key};
            let menu_key = match key.as_ref() {
                Key::Named(Named::ArrowDown) => MenuKey::Down,
                Key::Named(Named::ArrowUp) => MenuKey::Up,
                Key::Named(Named::Home) => MenuKey::Home,
                Key::Named(Named::End) => MenuKey::End,
                Key::Named(Named::Enter) => MenuKey::Enter,
                Key::Named(Named::Escape) => MenuKey::Escape,
                // A letter alone jumps to a row; with Ctrl, Cmd or Alt it
                // is a shortcut, not a letter.
                Key::Character(c) if !modifiers.command() && !modifiers.alt() => match c.chars().next() {
                    Some(letter) => MenuKey::Char(letter),
                    None => return Effect::None,
                },
                _ => return Effect::None,
            };
            let mut highlighted = menu.highlighted;
            let outcome = handle_key(&mut highlighted, &self.context_items(), menu_key);
            if let Some(menu) = &mut self.context {
                menu.highlighted = highlighted;
            }
            return match outcome {
                MenuOutcome::Moved => Effect::None,
                MenuOutcome::Run(command) => self.run(command, now),
                MenuOutcome::Close => {
                    self.context = None;
                    Effect::None
                }
            };
        }
        // Ctrl+Shift+[ folds and Ctrl+Shift+] unfolds the YAML block at the caret.
        if modifiers.command()
            && modifiers.shift()
            && let Some(detail) = self.detail.as_mut().filter(|detail| detail.tab == DetailTab::Yaml)
        {
            match key.as_ref() {
                Key::Character("[" | "{") => return fold(detail, true),
                Key::Character("]" | "}") => return fold(detail, false),
                _ => {}
            }
        }
        // Escape does not throw an edit away: Cancel does.
        if matches!(key.as_ref(), Key::Named(Named::Escape)) && self.detail.as_ref().is_some_and(Detail::is_editing) {
            return Effect::None;
        }
        if matches!(key.as_ref(), Key::Named(Named::Escape)) {
            // Escape closes the side panel and the row has the keyboard
            // again; with no panel it clears the selection.
            if self.panel_open && self.list.as_ref().is_some_and(|l| !l.selection.is_empty()) {
                self.close_detail();
            } else if let Some(list) = &mut self.list {
                list.selection.clear();
            }
            return self.sync_detail(now);
        }
        Effect::None
    }

    /// Whether a pop-up of the view is open: the namespace list, the
    /// column chooser or the menu of a row. It has the keys while it is.
    pub fn popup_open(&self) -> bool {
        self.picker.open
            || self.chooser.is_some()
            || self.context.is_some()
            || self.views_menu.is_some()
            || self.more_menu.is_some()
    }

    /// Close every pop-up of the view, e.g. before a shortcut of the app
    /// acts behind it.
    pub fn close_popups(&mut self) {
        if self.picker.open {
            self.picker.update(picker::Event::Close, &self.namespace_names, &mut self.namespaces);
        }
        self.chooser = None;
        self.context = None;
        self.views_menu = None;
        self.more_menu = None;
    }

    /// Whether [`Action::Key`] is for this key: a pop-up is open, or it is
    /// a shortcut of the view. `captured` when a text field took the key.
    pub fn takes_key(&self, key: &keyboard::Key, modifiers: keyboard::Modifiers, captured: bool) -> bool {
        use keyboard::Key;
        use keyboard::key::Named;
        let chord = modifiers.command() && modifiers.shift();
        match key.as_ref() {
            Key::Character("n" | "N") if chord => true,
            Key::Character("b" | "B") if chord => self.list.is_some(),
            Key::Character("[" | "{" | "]" | "}") if chord => {
                self.detail.as_ref().is_some_and(|detail| detail.tab == DetailTab::Yaml)
            }
            // A shortcut of the app still works over a pop-up.
            _ if self.popup_open() => !modifiers.command(),
            _ if is_filter_key(key, modifiers) => !captured && self.list.is_some(),
            Key::Named(Named::Escape) => {
                !captured && (self.detail.is_some() || self.list.as_ref().is_some_and(|l| !l.selection.is_empty()))
            }
            _ => false,
        }
    }

    /// A key pressed while the table has focus.
    fn table_key(&mut self, key: keyboard::Key, modifiers: keyboard::Modifiers, now: i64) -> Effect {
        use keyboard::Key;
        use keyboard::key::Named;
        let Some(list) = &mut self.list else { return Effect::None };
        let last = list.len().saturating_sub(1);
        let here = list.current_position();
        let mut target = match key.as_ref() {
            Key::Named(Named::ArrowDown) => Some(here.map_or(0, |at| (at + 1).min(last))),
            Key::Named(Named::ArrowUp) => Some(here.map_or(0, |at| at.saturating_sub(1))),
            Key::Named(Named::Home) => Some(0),
            Key::Named(Named::End) => Some(last),
            _ => None,
        };
        // In a tree, Right opens a closed line or goes to its first child;
        // Left closes an open one or goes to the line it is under.
        match (key.as_ref(), here) {
            (Key::Named(Named::ArrowRight), Some(at)) => match list.toggle_at(at) {
                Some(false) => {
                    self.toggle(at);
                    return Effect::None;
                }
                Some(true) => target = Some((at + 1).min(last)),
                None => return Effect::None,
            },
            (Key::Named(Named::ArrowLeft), Some(at)) => match list.toggle_at(at) {
                Some(true) => {
                    self.toggle(at);
                    return Effect::None;
                }
                _ => match list.line_id(at).and_then(|id| id.parent()).and_then(|id| list.position_of(&id)) {
                    Some(parent) => target = Some(parent),
                    None => return Effect::None,
                },
            },
            _ => {}
        }
        // A line that only says something is passed over.
        if let Some(position) = target
            && list.line_id(position).is_some_and(|id| id.slot() == NOTE)
        {
            let up = matches!(key.as_ref(), Key::Named(Named::ArrowUp | Named::End));
            target = if up { position.checked_sub(1) } else { Some(position + 1).filter(|next| *next <= last) };
        }
        if let Some(position) = target.filter(|_| list.len() > 0) {
            // The arrows move the selection; they do not open the panel,
            // but an open panel follows.
            let Some(key) = list.line_id(position) else { return Effect::None };
            if modifiers.shift() {
                list.select_range(position, false);
            } else {
                list.selection = BTreeSet::from([key.clone()]);
                list.anchor = Some(key.clone());
            }
            list.current = Some(key);
            let scroll = list.offset_showing(position);
            let effect = self.sync_detail(now);
            return match (effect, scroll) {
                (Effect::None, Some(offset)) => Effect::ScrollTable(offset),
                (effect, _) => effect,
            };
        }
        match key.as_ref() {
            Key::Named(Named::Enter) if !list.selection.is_empty() => {
                // Enter opens the panel and the keyboard goes with it.
                self.panel_open = true;
                self.focus_want = Some(FocusWant::Panel);
                self.sync_detail(now)
            }
            // Delete asks before it deletes what is selected.
            Key::Named(Named::Delete) if !list.selection.is_empty() => self.run(Command::Do(Operation::Delete), now),
            Key::Character("a") if modifiers.command() => {
                let all: BTreeSet<LineId> =
                    (0..list.len()).filter_map(|at| list.line_id(at)).filter(|id| id.slot() != NOTE).collect();
                list.selection = all;
                self.sync_detail(now)
            }
            Key::Named(Named::ContextMenu) | Key::Named(Named::F10)
                if matches!(key.as_ref(), Key::Named(Named::ContextMenu)) || modifiers.shift() =>
            {
                // The menu opens at the current row.
                let Some(position) = here else { return Effect::None };
                let y = plancia_ui::space::TABLE_HEADER_HEIGHT
                    + (position as f32 + 1.0) * plancia_ui::space::ROW_HEIGHT
                    - list.offset;
                self.context = Some(ContextMenu { at: iced::Point::new(160.0, y), highlighted: Some(0) });
                Effect::None
            }
            _ => Effect::None,
        }
    }

    /// Close the side panel. The selection stays, and the table has the
    /// keyboard again.
    pub fn close_detail(&mut self) {
        if self.detail.as_ref().is_some_and(Detail::is_editing) {
            return;
        }
        if let Some(detail) = self.detail.take() {
            self.detail_tab = detail.tab;
        }
        self.panel_open = false;
        self.focus_want = Some(FocusWant::Table);
    }

    /// The object the side panel shows and should read again: the list
    /// holds a part of it, in a newer version than the panel has.
    #[cfg(test)]
    pub fn stale_detail(&self) -> Option<(ResourceKind, ObjKey)> {
        let (detail, list) = (self.detail.as_ref()?, self.list.as_ref()?);
        let held = list.find(&detail.kind, &detail.key)?;
        let stale = detail.partial && !detail.deleted && detail.version != held.metadata.resource_version;
        stale.then(|| (detail.kind.clone(), detail.key.clone()))
    }

    /// Show a tab of the side panel.
    pub fn show_tab(&mut self, tab: DetailTab) {
        if let Some(detail) = &mut self.detail {
            detail.tab = tab;
        }
    }

    /// The object whose events the side panel should read now, if any: a
    /// panel that just opened, or whose object changed, but not more often
    /// than every few seconds. Events are not kept for an Event itself.
    pub fn events_due(&mut self, now: i64) -> Option<(ResourceKind, ObjKey)> {
        let detail = self.detail.as_mut()?;
        if detail.kind.kind == "Event" || now - detail.events_asked < EVENTS_EVERY {
            return None;
        }
        if detail.events.is_some() && detail.events_version == detail.version {
            return None;
        }
        detail.events_asked = now;
        detail.events_version.clone_from(&detail.version);
        Some((detail.kind.clone(), detail.key.clone()))
    }

    /// The object in the side panel whose history Prometheus should be
    /// asked for: once for each object, for the kinds that use something.
    pub fn usage_due(&mut self) -> Option<(ResourceKind, ObjKey, plancia_core::prometheus::Subject)> {
        let detail = self.detail.as_mut().filter(|detail| !detail.usage_asked)?;
        let subject = plancia_core::prometheus::Subject::of(&detail.kind.group, &detail.kind.kind, &detail.key)?;
        detail.usage_asked = true;
        Some((detail.kind.clone(), detail.key.clone(), subject))
    }

    /// The history of the object in the side panel is to be read again:
    /// the range changed, or where Prometheus is. What it shows stays
    /// until the new one arrives.
    pub fn usage_again(&mut self) {
        if let Some(detail) = &mut self.detail {
            detail.usage_asked = false;
        }
    }

    /// The history of the object in the side panel arrived.
    pub fn usage_loaded(
        &mut self,
        kind: &ResourceKind,
        key: &ObjKey,
        result: Result<plancia_core::prometheus::Usage, String>,
    ) {
        if let Some(detail) = self.detail.as_mut().filter(|d| &d.kind == kind && &d.key == key) {
            detail.usage = Some(result);
        }
    }

    /// The events of the object in the side panel arrived.
    pub fn events_loaded(
        &mut self,
        kind: &ResourceKind,
        key: &ObjKey,
        result: Result<Vec<plancia_core::ObjectEvent>, String>,
    ) {
        if let Some(detail) = self.detail.as_mut().filter(|d| &d.kind == kind && &d.key == key) {
            detail.events = Some(result);
        }
    }

    /// The whole object the detail panel asked for arrived.
    pub fn fetched(&mut self, kind: &ResourceKind, key: &ObjKey, result: Result<Arc<DynamicObject>, String>, now: i64) {
        let Some(detail) = self.detail.as_mut().filter(|d| &d.kind == kind && &d.key == key) else { return };
        match result {
            Ok(object) => detail.show(&object, now),
            Err(error) => detail.state = DetailState::Failed(error),
        }
    }

    /// Merge a batch from the store into the list on screen, and keep the
    /// detail panel on the latest version of its object.
    pub fn apply(&mut self, updates: &[Update], now: i64) -> Effect {
        let Some(list) = &mut self.list else { return Effect::None };
        let mut effect = Effect::None;
        let mut changed = false;
        for update in updates {
            // What the Related section of the side panel is made from.
            if let Some(detail) = &mut self.detail {
                detail.related.apply(update);
                if let Some(traffic) = &mut detail.traffic {
                    traffic.apply(std::slice::from_ref(update));
                }
            }
            if !list.apply(update) {
                continue;
            }
            changed = true;
            let Some(detail) = self.detail.as_mut().filter(|detail| detail.kind == update.query.kind) else {
                continue;
            };
            if update.deleted.contains(&detail.key) {
                detail.deleted = true;
            }
            if let Some(object) = update.applied.iter().find(|o| ObjKey::of(o) == detail.key) {
                detail.status = list.view_of(&detail.kind).and_then(|view| row_status(view, &view.cells(object)));
                if detail.partial {
                    if detail.version != object.metadata.resource_version {
                        effect = Effect::Fetch(detail.kind.clone(), detail.key.clone());
                    }
                } else {
                    detail.show(object, now);
                }
            }
        }
        if changed {
            list.after_batch();
            self.sync_pods();
            // What a honeycomb cell asked to open may have just arrived.
            match self.settle_reveal(now) {
                Effect::None => {}
                opened => effect = opened,
            }
        }
        effect
    }
}
