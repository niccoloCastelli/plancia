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
use plancia_ui::table::{Column, ColumnWidth, Sort};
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
    pub columns: Vec<Column>,
    /// The watches that feed the list, and what to keep of them.
    pub scope: Scope,
    /// The worst of the watches: failed, else loading, else live.
    pub status: WatchStatus,
    pub sort: Option<Sort>,
    /// The table's vertical scroll offset.
    pub offset: f32,
    pub selected: Option<ObjKey>,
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

fn table_columns(view: &ListView) -> Vec<Column> {
    view.columns
        .iter()
        .map(|column| {
            let width = match column.size {
                Size::Small => ColumnWidth::Fixed(76.0),
                Size::Medium => ColumnWidth::Fill(2),
                Size::Large => ColumnWidth::Fill(3),
                Size::Fill => ColumnWidth::Fill(4),
            };
            let table_column = Column::new(column.title.clone(), width);
            if column.numeric { table_column.right() } else { table_column }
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
    ) -> Self {
        let view = ListView::for_kind(&kind, printer);
        let scope = Scope::new(&kind, namespaces, view.metadata_only);
        let handles: Vec<WatchHandle> = scope.queries.iter().map(|query| store.subscribe(query.clone())).collect();
        let mut list = Self {
            columns: table_columns(&view),
            kind,
            view,
            status: WatchStatus::Loading,
            sort: None,
            offset: 0.0,
            selected: None,
            rows: Vec::new(),
            index: HashMap::new(),
            order: Vec::new(),
            filter: filter.trim().to_lowercase(),
            statuses: Vec::new(),
            refreshing: 0,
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
        let key = ObjKey::of(&object);
        let cells = self.view.cells(&object);
        let haystack = cells.iter().map(CellValue::text).collect::<Vec<_>>().join(" ").to_lowercase();
        let row = Row { key: key.clone(), object, cells, haystack };
        match self.index.get(&key) {
            Some(&at) => self.rows[at] = row,
            None => {
                self.index.insert(key, self.rows.len());
                self.rows.push(row);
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
            self.remove(key);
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

    /// Recompute which rows show and in what order: the filter, then the
    /// sorted column, with namespace and name breaking ties (and ordering
    /// an unsorted list).
    fn reorder(&mut self) {
        let mut order: Vec<u32> = (0..self.rows.len() as u32)
            .filter(|&i| self.filter.is_empty() || self.rows[i as usize].haystack.contains(&self.filter))
            .collect();
        let rows = &self.rows;
        match self.sort {
            Some(Sort { column, descending }) => order.sort_by(|&a, &b| {
                let (a, b) = (&rows[a as usize], &rows[b as usize]);
                let by_cell = a.cells[column].sort_cmp(&b.cells[column]);
                let by_cell = if descending { by_cell.reverse() } else { by_cell };
                by_cell.then_with(|| a.key.cmp(&b.key))
            }),
            None => order.sort_by(|&a, &b| rows[a as usize].key.cmp(&rows[b as usize].key)),
        }
        self.order = order;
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
        self.rows.len()
    }

    /// The row at a display position.
    pub fn row(&self, position: usize) -> Option<&Row> {
        self.order.get(position).map(|&i| &self.rows[i as usize])
    }

    /// The display position of the selected row, if the filter shows it.
    pub fn selected_position(&self) -> Option<usize> {
        let at = *self.index.get(self.selected.as_ref()?)? as u32;
        self.order.iter().position(|&i| i == at)
    }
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
    /// The namespace picker opened: give its search field the keyboard.
    FocusPicker,
}

/// Something the user did in the browser of a cluster tab, beyond what
/// has a message of its own: the namespace picker, the detail drawer and
/// its text, and copying.
#[derive(Debug, Clone)]
pub enum Action {
    /// The namespace picker of the cluster.
    Namespaces(picker::Event),
    /// A key was pressed while the namespace picker was open.
    Key(keyboard::Key),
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
    /// Copy the text of a cell: the row's display position and the column.
    CopyCell(usize, usize),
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
    /// The table has the keyboard: the last thing used was a row, not the
    /// filter field, the drawer or the picker.
    pub table_focused: bool,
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
            table_focused: true,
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
        self.list = Some(List::open(store, kind, &self.namespaces, printer, &self.filter));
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
            Action::CopyCell(..)
                | Action::Key(_)
                | Action::YamlScrolled(_)
                | Action::Refresh
                | Action::DismissToast(_)
                | Action::HoverToast(..)
        );
        if !keeps_focus {
            self.table_focused = false;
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
            Action::Key(key) => {
                use keyboard::key::Named;
                let event = match key.as_ref() {
                    keyboard::Key::Named(Named::ArrowDown) => picker::Event::Move(1),
                    keyboard::Key::Named(Named::ArrowUp) => picker::Event::Move(-1),
                    keyboard::Key::Named(Named::Escape) => picker::Event::Close,
                    _ => return Effect::None,
                };
                if self.picker.open {
                    self.picker.update(event, &self.namespace_names, &mut self.namespaces);
                } else if event == picker::Event::Close && self.detail.is_some() {
                    // Escape closes the drawer and the row has the keyboard again.
                    self.close_detail();
                }
                Effect::None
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
            Action::CopyCell(position, column) => {
                let cell = self.list.as_ref().and_then(|l| l.row(position)).and_then(|row| row.cells.get(column));
                let text = match cell {
                    Some(CellValue::Time(at)) => age(now - at),
                    Some(cell) => cell.text(),
                    None => String::new(),
                };
                if text.is_empty() { Effect::None } else { self.copy(&text.clone(), text, now) }
            }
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
        self.table_focused = false;
        if let Some(list) = &mut self.list {
            list.filter = filter.trim().to_lowercase();
            list.reorder();
        }
        self.filter = filter;
    }

    /// The header of `column` was pressed.
    pub fn sort_by(&mut self, column: usize) {
        if let Some(list) = &mut self.list
            && column < list.columns.len()
        {
            list.sort = Sort::toggled(list.sort, column);
            list.reorder();
        }
    }

    /// The row at a display position was pressed.
    pub fn select(&mut self, position: usize, now: i64) -> Effect {
        let Some(list) = &mut self.list else { return Effect::None };
        let Some(row) = list.row(position) else { return Effect::None };
        let (key, object, status) = (row.key.clone(), row.object.clone(), row.status());
        list.selected = Some(key.clone());
        self.table_focused = true;
        let tab = self.detail.as_ref().map_or(DetailTab::Summary, |d| d.tab);
        let mut detail = Detail::new(key.clone(), tab);
        detail.status = status;
        let effect = if list.view.metadata_only {
            // Show what the list knows while the whole object is read.
            detail.summarise(&list.kind, &object, now);
            Effect::Fetch(list.kind.clone(), key)
        } else {
            detail.show(&list.kind, &object, now);
            Effect::None
        };
        self.detail = Some(detail);
        effect
    }

    pub fn close_detail(&mut self) {
        self.detail = None;
        self.table_focused = true;
        if let Some(list) = &mut self.list {
            list.selected = None;
        }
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
            list.reorder();
        }
        effect
    }
}
