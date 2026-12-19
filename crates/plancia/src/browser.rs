//! The resource browser of one cluster tab: the kinds the cluster serves,
//! the list on screen and the detail of the selected row.
//!
//! This is the model only. It turns the store's batches into table rows,
//! keeps them filtered and sorted, and says what the detail panel shows;
//! `app` starts the tasks and `view` draws it.

use std::collections::HashMap;
use std::sync::Arc;

use iced::widget::text_editor;
use plancia_core::object::{self, Summary};
use plancia_core::{
    ApiCatalog, CellValue, DynamicObject, ListView, ObjKey, PrinterColumn, Query, ResourceKind, ResourceStore, Size,
    Update, WatchHandle, WatchStatus, yaml,
};
use plancia_ui::table::{Column, ColumnWidth, Sort};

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

/// The selected object, as the detail panel shows it.
#[derive(Debug)]
pub struct Detail {
    pub key: ObjKey,
    pub tab: DetailTab,
    pub state: DetailState,
    pub summary: Summary,
    pub yaml: text_editor::Content,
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
            yaml: text_editor::Content::new(),
            version: None,
            deleted: false,
        }
    }

    /// Show `object`. Does nothing when it is the version already shown, so
    /// a selection in the YAML survives unrelated batches.
    pub fn show(&mut self, object: &DynamicObject) {
        self.state = DetailState::Ready;
        self.deleted = false;
        if self.version.is_some() && self.version == object.metadata.resource_version {
            return;
        }
        self.version = object.metadata.resource_version.clone();
        self.summary = object::summary(object);
        self.yaml = text_editor::Content::with_text(&yaml::to_yaml(object));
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

/// The list on screen: one kind, live.
#[derive(Debug)]
pub struct List {
    pub kind: ResourceKind,
    pub view: ListView,
    pub columns: Vec<Column>,
    pub query: Query,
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
    /// Keeps the watch running; dropping the list releases it.
    _handle: WatchHandle,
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
            Column::new(column.title.clone(), width)
        })
        .collect()
}

impl List {
    /// Start using the list of `kind`: subscribes in `store` and takes
    /// what it already holds, which is everything when the watch was still
    /// running from an earlier visit.
    fn open(
        store: &ResourceStore,
        kind: ResourceKind,
        namespace: Option<String>,
        printer: &[PrinterColumn],
        filter: &str,
    ) -> Self {
        let view = ListView::for_kind(&kind, printer);
        let query = Query::new(kind.clone(), namespace, view.metadata_only);
        let handle = store.subscribe(query.clone());
        let (objects, status) = store.snapshot(&query).unwrap_or((Vec::new(), WatchStatus::Loading));
        let mut list = Self {
            columns: table_columns(&view),
            kind,
            view,
            query,
            status,
            sort: None,
            offset: 0.0,
            selected: None,
            rows: Vec::with_capacity(objects.len()),
            index: HashMap::with_capacity(objects.len()),
            order: Vec::new(),
            filter: filter.trim().to_lowercase(),
            _handle: handle,
        };
        for object in objects {
            list.upsert(object);
        }
        list.reorder();
        list
    }

    fn upsert(&mut self, object: Arc<DynamicObject>) {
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

    /// Merge one batch of changes. The caller reorders afterwards.
    fn apply(&mut self, update: &Update) {
        for object in &update.applied {
            self.upsert(object.clone());
        }
        for key in &update.deleted {
            self.remove(key);
        }
        if let Some(status) = &update.status {
            self.status = status.clone();
        }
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Read the printer columns of this custom kind, then open it.
    LoadColumns(ResourceKind),
    /// A new list is on screen: scroll the table to the top.
    ListOpened,
    /// Read the selected object in full.
    Fetch(ResourceKind, ObjKey),
}

#[derive(Debug)]
pub struct Browser {
    pub api: Api,
    pub store: Option<ResourceStore>,
    /// The namespace filter; `None` for all namespaces.
    pub namespace: Option<String>,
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
            namespace: None,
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
        self.list = Some(List::open(store, kind, self.namespace.clone(), printer, &self.filter));
        Effect::ListOpened
    }

    /// The printer columns of a custom kind arrived (empty when they could
    /// not be read: the list then shows name and age).
    pub fn columns_loaded(&mut self, section: Section, kind: ResourceKind, columns: Vec<PrinterColumn>) -> Effect {
        self.printer.insert(kind.clone(), columns);
        if self.opening.as_ref() == Some(&kind) { self.open(section, kind) } else { Effect::None }
    }

    /// Change the namespace filter. A list of a namespaced kind is opened
    /// again in the new scope, so the server filters, not the app.
    pub fn set_namespace(&mut self, section: Section, namespace: Option<String>) -> Effect {
        if self.namespace == namespace {
            return Effect::None;
        }
        self.namespace = namespace;
        match self.current_kind().cloned() {
            Some(kind) if kind.namespaced => self.open(section, kind),
            _ => Effect::None,
        }
    }

    pub fn set_filter(&mut self, filter: String) {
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
    pub fn select(&mut self, position: usize) -> Effect {
        let Some(list) = &mut self.list else { return Effect::None };
        let Some(row) = list.row(position) else { return Effect::None };
        let (key, object) = (row.key.clone(), row.object.clone());
        list.selected = Some(key.clone());
        let tab = self.detail.as_ref().map_or(DetailTab::Summary, |d| d.tab);
        let mut detail = Detail::new(key.clone(), tab);
        let effect = if list.view.metadata_only {
            // Show what the list knows while the whole object is read.
            detail.summary = object::summary(&object);
            Effect::Fetch(list.kind.clone(), key)
        } else {
            detail.show(&object);
            Effect::None
        };
        self.detail = Some(detail);
        effect
    }

    pub fn close_detail(&mut self) {
        self.detail = None;
        if let Some(list) = &mut self.list {
            list.selected = None;
        }
    }

    /// The whole object the detail panel asked for arrived.
    pub fn fetched(&mut self, kind: &ResourceKind, key: &ObjKey, result: Result<Arc<DynamicObject>, String>) {
        let on_screen = self.list.as_ref().is_some_and(|l| &l.kind == kind);
        let Some(detail) = self.detail.as_mut().filter(|d| on_screen && &d.key == key) else { return };
        match result {
            Ok(object) => detail.show(&object),
            Err(error) => detail.state = DetailState::Failed(error),
        }
    }

    /// Merge a batch from the store into the list on screen, and keep the
    /// detail panel on the latest version of its object.
    pub fn apply(&mut self, updates: &[Update]) -> Effect {
        let Some(list) = &mut self.list else { return Effect::None };
        let mut effect = Effect::None;
        let mut changed = false;
        for update in updates {
            if update.query != list.query {
                continue;
            }
            list.apply(update);
            changed = true;
            let Some(detail) = &mut self.detail else { continue };
            if update.deleted.contains(&detail.key) {
                detail.deleted = true;
            }
            if let Some(object) = update.applied.iter().find(|o| ObjKey::of(o) == detail.key) {
                if list.view.metadata_only {
                    if detail.version != object.metadata.resource_version {
                        effect = Effect::Fetch(list.kind.clone(), detail.key.clone());
                    }
                } else {
                    detail.show(object);
                }
            }
        }
        if changed {
            list.reorder();
        }
        effect
    }
}
