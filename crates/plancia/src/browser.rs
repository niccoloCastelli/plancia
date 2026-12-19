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
    ApiCatalog, CellValue, DynamicObject, Level, ListView, ObjKey, PrinterColumn, ResourceKind, ResourceStore, Scope,
    Size, Update, WatchHandle, WatchStatus, yaml,
};
use plancia_ui::code::CodeDoc;
use plancia_ui::space::SPACE_3;
use plancia_ui::table::{Align, Column, ColumnWidth, Sort};
use plancia_ui::toast::{self, Toasts};
use plancia_ui::{drawer, picker};

use crate::section::Section;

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

/// The selected object, as the detail panel shows it.
#[derive(Debug)]
pub struct Detail {
    pub key: ObjKey,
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
}

impl Detail {
    fn new(key: ObjKey, tab: DetailTab) -> Self {
        Self {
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
        }
    }

    /// Show `object` of `kind`. Does nothing when it is the version
    /// already shown, so a selection survives unrelated batches; a new
    /// version keeps the folded blocks of the YAML.
    pub fn show(&mut self, kind: &ResourceKind, object: &DynamicObject, now: i64) {
        self.state = DetailState::Ready;
        self.deleted = false;
        if self.version.is_some() && self.version == object.metadata.resource_version {
            return;
        }
        self.version = object.metadata.resource_version.clone();
        self.summarise(kind, object, now);
        self.yaml.set_source(&yaml::to_yaml(object));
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

/// How long a list loads before it shows as loading: a quick list should
/// not flash a skeleton.
pub const LOADING_DELAY: std::time::Duration = std::time::Duration::from_millis(200);

/// One row of the list.
#[derive(Debug)]
pub struct Row {
    pub key: ObjKey,
    pub object: Arc<DynamicObject>,
    pub cells: Vec<CellValue>,
    /// The row's text in lower case, for the filter.
    haystack: String,
}

impl Row {
    /// How the object stands: its first status cell.
    pub fn status(&self) -> Option<(Level, String)> {
        self.cells.iter().find_map(|cell| match cell {
            CellValue::Status { label, level } => Some((*level, label.clone())),
            _ => None,
        })
    }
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
    /// The watches that feed the list, and what to keep of them.
    pub scope: Scope,
    /// The worst of the watches: failed, else loading, else live.
    pub status: WatchStatus,
    pub sort: Option<Sort>,
    /// The table's vertical scroll offset, and the height of what shows.
    pub offset: f32,
    pub viewport: f32,
    /// The selected rows. A key whose object is gone selects nothing.
    pub selection: BTreeSet<ObjKey>,
    /// The row the keyboard is on: the last one pressed or moved to.
    pub current: Option<ObjKey>,
    /// Where a range selection starts: the last row pressed without Shift.
    anchor: Option<ObjKey>,
    rows: Vec<Row>,
    index: HashMap<ObjKey, usize>,
    /// The rows that pass the filter, in display order.
    order: Vec<u32>,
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

/// What the user made of the columns of a kind: widths set by dragging
/// and columns hidden in the chooser, by column title.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColumnLayout {
    pub widths: HashMap<String, f32>,
    pub hidden: BTreeSet<String>,
}

/// The columns of `view` to show under `layout`: for each, its index in
/// the view and how the table draws it. The first column, the name, is
/// always shown.
/// The width of a status column, before the user resizes it.
fn status_column() -> f32 {
    plancia_ui::table::width_for(18, Align::Left) + plancia_ui::space::STATUS_DOT + 6.0
}

/// For a column that shares the free room: the least it gets, and the
/// width it takes once the table scrolls sideways anyway. The name (which
/// stays in place then), a large column (a namespace) and a medium one.
/// With these minimums the list of pods fits a window of the default size
/// beside the default left menu.
const NAME_COLUMN: (f32, f32) = (160.0, 220.0);
const LARGE_COLUMN: (f32, f32) = (76.0, 150.0);
const MEDIUM_COLUMN: (f32, f32) = (64.0, 130.0);

/// The width of a small column, before the user resizes it.
const SMALL_COLUMN: f32 = 76.0;

fn table_columns(view: &ListView, layout: &ColumnLayout) -> Vec<(usize, Column)> {
    view.columns
        .iter()
        .enumerate()
        .filter(|(index, column)| *index == 0 || !layout.hidden.contains(&column.title))
        .map(|(index, column)| {
            let width = match (layout.widths.get(&column.title), column.size) {
                (Some(width), _) => ColumnWidth::Fixed(*width),
                // A number keeps a gap to the line at its right.
                (None, Size::Small) if column.numeric => ColumnWidth::Fixed(SMALL_COLUMN + SPACE_3),
                (None, Size::Small) => ColumnWidth::Fixed(SMALL_COLUMN),
                // A status is never squeezed: its mark and about 18
                // characters, enough for "ContainerCreating".
                (None, _) if column.title == "Status" => ColumnWidth::Fixed(status_column()),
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
                _ if index == 0 => NAME_COLUMN,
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
        kind: ResourceKind,
        namespaces: &BTreeSet<String>,
        printer: &[PrinterColumn],
        filter: &str,
        layout: &ColumnLayout,
    ) -> Self {
        let view = ListView::for_kind(&kind, printer);
        let scope = Scope::new(&kind, namespaces, view.metadata_only);
        let handles: Vec<WatchHandle> = scope.queries.iter().map(|query| store.subscribe(query.clone())).collect();
        let (shown, columns) = table_columns(&view, layout).into_iter().unzip();
        let mut list = Self {
            columns,
            shown,
            resizing: None,
            drag: None,
            kind,
            view,
            status: WatchStatus::Loading,
            sort: None,
            offset: 0.0,
            viewport: 600.0,
            selection: BTreeSet::new(),
            current: None,
            anchor: None,
            rows: Vec::new(),
            index: HashMap::new(),
            order: Vec::new(),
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
        list.reorder();
        list
    }

    fn upsert(&mut self, object: Arc<DynamicObject>) {
        if !self.scope.keeps(object.metadata.namespace.as_deref()) {
            return;
        }
        self.gone.remove(&ObjKey::of(&object));
        let key = ObjKey::of(&object);
        let cells = self.view.cells(&object);
        let haystack = cells.iter().map(CellValue::text).collect::<Vec<_>>().join(" ").to_lowercase();
        let row = Row { key: key.clone(), object, cells, haystack };
        match self.index.get(&key) {
            Some(&at) => self.rows[at] = row,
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
        let Some(at) = self.scope.queries.iter().position(|query| *query == update.query) else { return false };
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
        (self.shown, self.columns) = table_columns(&self.view, layout).into_iter().unzip();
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
        plancia_ui::table::width_for(title.max(longest) + 1, align)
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
            if position >= below {
                self.order.insert(position, at);
            } else {
                self.waiting += 1;
            }
        }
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
        if !hovered && (self.waiting > 0 || !self.gone.is_empty()) {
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
        self.waiting
    }

    /// Whether the row at a display position was deleted and only stays
    /// until the list is put in order again.
    pub fn is_gone(&self, position: usize) -> bool {
        self.row(position).is_some_and(|row| self.gone.contains(&row.key))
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

    /// The number of rows shown, after the filter.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// The number of objects, before the filter.
    pub fn total(&self) -> usize {
        self.rows.len() - self.gone.len()
    }

    /// The row at a display position.
    pub fn row(&self, position: usize) -> Option<&Row> {
        self.order.get(position).map(|&i| &self.rows[i as usize])
    }

    /// The display position of a row, if the filter shows it.
    pub fn position_of(&self, key: &ObjKey) -> Option<usize> {
        let at = *self.index.get(key)? as u32;
        self.order.iter().position(|&i| i == at)
    }

    /// Whether the row at a display position is selected.
    pub fn is_selected(&self, position: usize) -> bool {
        self.row(position).is_some_and(|row| self.selection.contains(&row.key))
    }

    /// The selected rows that exist, in display order.
    pub fn selected_rows(&self) -> Vec<&Row> {
        self.order.iter().map(|&i| &self.rows[i as usize]).filter(|row| self.selection.contains(&row.key)).collect()
    }

    /// The one selected row, if exactly one is.
    pub fn only_selected(&self) -> Option<&Row> {
        let mut keys = self.selection.iter().filter_map(|key| self.index.get(key));
        match (keys.next(), keys.next()) {
            (Some(&at), None) => Some(&self.rows[at]),
            _ => None,
        }
    }

    /// The display position the keyboard is on.
    pub fn current_position(&self) -> Option<usize> {
        self.position_of(self.current.as_ref()?)
    }

    /// Select the rows from the anchor to `position`, in display order.
    fn select_range(&mut self, position: usize, add: bool) {
        let from = self.anchor.as_ref().and_then(|key| self.position_of(key)).unwrap_or(position);
        let (first, last) = (from.min(position), from.max(position));
        if !add {
            self.selection.clear();
        }
        for at in first..=last {
            if let Some(row) = self.row(at) {
                self.selection.insert(row.key.clone());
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
/// opening, copying, changing, and deleting last; only copying exists yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    CopyName,
    CopyKubectl,
}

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
}

/// Something the user did in the browser of a cluster tab, beyond what
/// has a message of its own: the namespace picker, the detail drawer and
/// its text, and copying.
#[derive(Debug, Clone)]
pub enum Action {
    /// The namespace picker of the cluster.
    Namespaces(picker::Event),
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
    CloseContext,
    /// A command of the context menu was chosen.
    Run(Command),
    ClearSelection,
    /// The edge of a shown column of the table.
    Resize(usize, plancia_ui::table::Resize),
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
    /// Copy the value of a property of the selected object.
    CopyProperty(usize),
    /// A toast was dismissed.
    DismissToast(u64),
    /// The pointer came onto a toast or left it.
    HoverToast(u64, bool),
    /// Copy this text (a label, an annotation).
    Copy(String),
}

#[derive(Debug)]
pub struct Browser {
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
    /// The tab the side panel showed last.
    detail_tab: DetailTab,
    /// The context menu of the list, while it is open.
    pub context: Option<ContextMenu>,
    /// The column chooser while it is open: the row the keyboard is on.
    pub chooser: Option<Option<usize>>,
    /// The columns as the user arranged them, by kind (`pods`,
    /// `deployments.apps`). Kept while the app runs.
    pub layouts: HashMap<String, ColumnLayout>,
    /// Where the pointer is over the list.
    pointer: iced::Point,
    /// The context of the cluster, for kubectl commands.
    pub context_name: String,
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
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            api: Api::NotLoaded,
            store: None,
            namespaces: BTreeSet::new(),
            picker: picker::State::default(),
            namespace_names: Vec::new(),
            focus_want: None,
            modifiers: keyboard::Modifiers::default(),
            panel_open: false,
            detail_tab: DetailTab::Summary,
            context: None,
            chooser: None,
            layouts: HashMap::new(),
            pointer: iced::Point::ORIGIN,
            context_name: String::new(),
            toasts: Toasts::default(),
            filter: String::new(),
            list: None,
            detail: None,
            opening: None,
            chosen: HashMap::new(),
            printer: HashMap::new(),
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
        self.list = None;
        self.detail = None;
        self.panel_open = false;
        self.context = None;
        self.chooser = None;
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
        let Some(store) = &self.store else { return Effect::None };
        if kind.custom && !self.printer.contains_key(&kind) {
            self.opening = Some(kind.clone());
            return Effect::LoadColumns(kind);
        }
        let printer = self.printer.get(&kind).map(Vec::as_slice).unwrap_or_default();
        let layout = self.layouts.get(&kind.id()).cloned().unwrap_or_default();
        self.list = Some(List::open(store, kind, &self.namespaces, printer, &self.filter, &layout));
        Effect::ListOpened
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
        [true, false].into_iter().find_map(|metadata_only| {
            let scope = Scope::new(kind, &self.namespaces, metadata_only);
            let mut total = 0;
            for query in &scope.queries {
                match store.count(query, |namespace| scope.keeps(namespace))? {
                    (count, WatchStatus::Live) => total += count,
                    _ => return None,
                }
            }
            Some(total)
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
                | Action::CloseContext
                | Action::Run(_)
                | Action::ClearSelection
                | Action::Resize(..)
                | Action::TableHover(_)
                | Action::Sideways(_)
                | Action::ShowNew
                | Action::Chooser(_)
                | Action::ToggleColumn(_)
                | Action::YamlScrolled(_)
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
                match (changed, opening) {
                    (true, _) => self.namespaces_changed(section),
                    (false, true) => Effect::FocusPicker,
                    (false, false) => Effect::None,
                }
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
                    && let Some(key) = list.row(position).map(|row| row.key.clone())
                {
                    if !list.selection.contains(&key) {
                        list.selection = BTreeSet::from([key.clone()]);
                        list.anchor = Some(key.clone());
                    }
                    list.current = Some(key);
                    self.focus_want = Some(FocusWant::TableByPointer);
                    self.context = Some(ContextMenu { at: self.pointer, highlighted: None });
                }
                self.sync_detail(now)
            }
            Action::CloseContext => {
                self.context = None;
                Effect::None
            }
            Action::Run(command) => self.run(command, now),
            Action::Resize(column, event) => {
                self.resize(column, event, now);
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

    /// The rows of the column chooser: every column of the list in order,
    /// checked when shown. The name cannot be hidden.
    pub fn chooser_items(&self) -> Vec<plancia_ui::menu::MenuItem<usize>> {
        use plancia_ui::menu::MenuItem;
        let Some(list) = &self.list else { return Vec::new() };
        list.view
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| match index {
                0 => MenuItem::disabled(column.title.clone()).check(true),
                _ => MenuItem::checked(column.title.clone(), list.shown.contains(&index), index),
            })
            .collect()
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
                return;
            }
            Resize::Drag(x) => match &mut list.drag {
                Some((anchor, start)) => dragged_width(*start, *anchor.get_or_insert(x), x),
                None => return,
            },
            Resize::Fit => {
                list.resizing = None;
                list.drag = None;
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
        let Some(key) = list.row(position).map(|row| row.key.clone()) else { return Effect::None };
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
            let open_here = self.panel_open && self.detail.as_ref().is_some_and(|detail| detail.key == key);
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
        let Some(row) = list.only_selected().filter(|_| self.panel_open) else {
            if let Some(detail) = self.detail.take() {
                self.detail_tab = detail.tab;
            }
            return Effect::None;
        };
        if self.detail.as_ref().is_some_and(|detail| detail.key == row.key) {
            return Effect::None;
        }
        let tab = self.detail.as_ref().map_or(self.detail_tab, |d| d.tab);
        let mut detail = Detail::new(row.key.clone(), tab);
        detail.status = row.status();
        let effect = if list.view.metadata_only {
            // Show what the list knows while the whole object is read.
            detail.summarise(&list.kind, &row.object, now);
            Effect::Fetch(list.kind.clone(), row.key.clone())
        } else {
            detail.show(&list.kind, &row.object, now);
            Effect::None
        };
        self.detail = Some(detail);
        effect
    }

    /// The rows of the context menu, in their fixed order.
    pub fn context_items(&self) -> Vec<plancia_ui::menu::MenuItem<Command>> {
        use plancia_ui::Icon;
        use plancia_ui::menu::MenuItem;
        let several = self.list.as_ref().is_some_and(|list| list.selected_rows().len() > 1);
        let name = if several { "Copy names" } else { "Copy name" };
        vec![
            MenuItem::action(name, Command::CopyName).with_icon(Some(Icon::Copy)),
            MenuItem::action("Copy as kubectl command", Command::CopyKubectl).with_icon(Icon::by_name("terminal")),
        ]
    }

    /// The read-only `kubectl get` for the selected rows, with the context
    /// and the namespace spelled out: one line per namespace.
    pub fn kubectl_command(&self) -> Option<String> {
        let list = self.list.as_ref()?;
        let mut by_namespace: Vec<(Option<&str>, Vec<&str>)> = Vec::new();
        for row in list.selected_rows() {
            let namespace = row.key.namespace.as_deref();
            match by_namespace.iter_mut().find(|(ns, _)| *ns == namespace) {
                Some((_, names)) => names.push(&row.key.name),
                None => by_namespace.push((namespace, vec![&row.key.name])),
            }
        }
        let lines: Vec<String> = by_namespace
            .into_iter()
            .map(|(namespace, names)| {
                let scope = namespace.map(|ns| format!(" -n {ns}")).unwrap_or_default();
                format!("kubectl --context {} get {} {}{scope}", self.context_name, list.kind.id(), names.join(" "))
            })
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    fn run(&mut self, command: Command, now: i64) -> Effect {
        self.context = None;
        let Some(list) = &self.list else { return Effect::None };
        match command {
            Command::CopyName => {
                let names: Vec<&str> = list.selected_rows().iter().map(|row| row.key.name.as_str()).collect();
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
                MenuOutcome::Run(column) => {
                    self.toggle_column(column);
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
        self.picker.open || self.chooser.is_some() || self.context.is_some()
    }

    /// Close every pop-up of the view, e.g. before a shortcut of the app
    /// acts behind it.
    pub fn close_popups(&mut self) {
        if self.picker.open {
            self.picker.update(picker::Event::Close, &self.namespace_names, &mut self.namespaces);
        }
        self.chooser = None;
        self.context = None;
    }

    /// Whether [`Action::Key`] is for this key: a pop-up is open, or it is
    /// a shortcut of the view. `captured` when a text field took the key.
    pub fn takes_key(&self, key: &keyboard::Key, modifiers: keyboard::Modifiers, captured: bool) -> bool {
        use keyboard::Key;
        use keyboard::key::Named;
        let chord = modifiers.command() && modifiers.shift();
        match key.as_ref() {
            Key::Character("n" | "N") if chord => true,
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
        let target = match key.as_ref() {
            Key::Named(Named::ArrowDown) => Some(here.map_or(0, |at| (at + 1).min(last))),
            Key::Named(Named::ArrowUp) => Some(here.map_or(0, |at| at.saturating_sub(1))),
            Key::Named(Named::Home) => Some(0),
            Key::Named(Named::End) => Some(last),
            _ => None,
        };
        if let Some(position) = target.filter(|_| list.len() > 0) {
            // The arrows move the selection; they do not open the panel,
            // but an open panel follows.
            let Some(key) = list.row(position).map(|row| row.key.clone()) else { return Effect::None };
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
            Key::Character("a") if modifiers.command() => {
                let all: BTreeSet<ObjKey> =
                    (0..list.len()).filter_map(|at| list.row(at)).map(|row| row.key.clone()).collect();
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
        if let Some(detail) = self.detail.take() {
            self.detail_tab = detail.tab;
        }
        self.panel_open = false;
        self.focus_want = Some(FocusWant::Table);
    }

    /// The whole object the detail panel asked for arrived.
    pub fn fetched(&mut self, kind: &ResourceKind, key: &ObjKey, result: Result<Arc<DynamicObject>, String>, now: i64) {
        let on_screen = self.list.as_ref().is_some_and(|l| &l.kind == kind);
        let Some(detail) = self.detail.as_mut().filter(|d| on_screen && &d.key == key) else { return };
        match result {
            Ok(object) => detail.show(kind, &object, now),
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
            if !list.apply(update) {
                continue;
            }
            changed = true;
            let Some(detail) = &mut self.detail else { continue };
            if update.deleted.contains(&detail.key) {
                detail.deleted = true;
            }
            if let Some(object) = update.applied.iter().find(|o| ObjKey::of(o) == detail.key) {
                detail.status = list.index.get(&detail.key).and_then(|&at| list.rows[at].status());
                if list.view.metadata_only {
                    if detail.version != object.metadata.resource_version {
                        effect = Effect::Fetch(list.kind.clone(), detail.key.clone());
                    }
                } else {
                    detail.show(&list.kind, object, now);
                }
            }
        }
        if changed {
            list.after_batch();
        }
        effect
    }
}
