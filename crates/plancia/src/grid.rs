//! The columns of every table but the resource lists, which keep theirs
//! with the kind they show: how wide the user dragged each, which one is
//! being dragged, and how far a table that no longer fits is scrolled
//! sideways. A width is kept by the table's name and the column's title,
//! for every cluster, and goes to the settings file when the drag ends.
//!
//! A table drawn by [`plancia_ui::table::Table`] gets all of it from
//! [`Grid::on`]. A list that lays its rows out itself takes its widths
//! from [`bounded`], draws its header cells with [`Grid::header`] and
//! goes under [`Grid::tracked`]: it does not scroll sideways, so a
//! column is only dragged as far as the others leave room.

use std::collections::{BTreeMap, HashMap};

use iced::Element;
use plancia_ui::Theme;
use plancia_ui::space::SPACE_3;
use plancia_ui::table::{
    Cell, Column, ColumnWidth, Edge, MAX_COLUMN, MIN_COLUMN, Resize, Sideways, Table, column_widths, dragged_width,
};

use crate::app::Message;

/// A table whose columns are kept here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GridId {
    Traffic,
    HelmReleases,
    /// The Resources tab of a release; a narrow panel shows the first
    /// few of its columns.
    HelmResources,
    /// The objects a Helm command is about.
    HelmRun,
    /// The charts found in the repositories, on the install page.
    HelmCharts,
    ArgoApps,
    /// The Resources tab of an Application.
    ArgoResources,
    Access,
    Automations,
    Forwards,
    /// The files of a container; a narrow dock shows the first few of
    /// its columns.
    Files,
    Clusters,
}

impl GridId {
    pub const ALL: [GridId; 12] = [
        GridId::Traffic,
        GridId::HelmReleases,
        GridId::HelmResources,
        GridId::HelmRun,
        GridId::HelmCharts,
        GridId::ArgoApps,
        GridId::ArgoResources,
        GridId::Access,
        GridId::Automations,
        GridId::Forwards,
        GridId::Files,
        GridId::Clusters,
    ];

    /// The name the table's widths are kept under in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            GridId::Traffic => "traffic-paths",
            GridId::HelmReleases => "helm-releases",
            GridId::HelmResources => "helm-resources",
            GridId::HelmRun => "helm-run",
            GridId::HelmCharts => "helm-charts",
            GridId::ArgoApps => "argo-applications",
            GridId::ArgoResources => "argo-resources",
            GridId::Access => "access",
            GridId::Automations => "automations",
            GridId::Forwards => "port-forwards",
            GridId::Files => "files",
            GridId::Clusters => "clusters",
        }
    }

    /// The columns as the table comes with them.
    fn columns(self) -> Vec<Column> {
        match self {
            GridId::Traffic => crate::traffic_view::columns(),
            GridId::HelmReleases => crate::helm_view::columns(),
            GridId::HelmResources => crate::helm_view::resource_columns(),
            GridId::HelmRun => crate::helm_run_view::columns(),
            GridId::HelmCharts => crate::helm_install_view::chart_columns(),
            GridId::ArgoApps => crate::argo_view::columns(),
            GridId::ArgoResources => crate::argo_view::resource_columns(),
            GridId::Access => crate::access_view::columns(),
            GridId::Automations => crate::automations_view::columns(),
            GridId::Forwards => crate::forwards_view::columns(),
            GridId::Files => crate::files_view::columns(),
            GridId::Clusters => crate::view::catalog_columns(),
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|id| *id == self).unwrap_or_default()
    }
}

/// What happened to the columns of a table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The edge of a column of a [`Table`], which scrolls sideways once
    /// its columns no longer fit.
    Resize(usize, Resize),
    /// The edge of a column of a list that does not scroll sideways:
    /// which edge it is, and the widest the column can get there.
    Bounded(usize, Edge, Resize, f32),
    Sideways(Sideways),
    /// The pointer came over the table or left it.
    Hover(bool),
}

/// The columns of one table as they stand.
#[derive(Debug, Clone)]
pub struct Grid {
    id: GridId,
    /// As the table comes with them, and with the user's widths.
    base: Vec<Column>,
    columns: Vec<Column>,
    /// The column whose edge is being dragged: where the pointer was
    /// when the drag started (known from its first move) and the width
    /// of the column then.
    resizing: Option<usize>,
    drag: Option<(Option<f32>, f32)>,
    /// How far the table is scrolled sideways, and the drag of its
    /// scrollbar.
    sideways: f32,
    sideways_drag: Option<(Option<f32>, f32)>,
    hovered: bool,
}

impl Grid {
    fn new(id: GridId) -> Self {
        let base = id.columns();
        Self {
            id,
            columns: base.clone(),
            base,
            resizing: None,
            drag: None,
            sideways: 0.0,
            sideways_drag: None,
            hovered: false,
        }
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The column whose edge is being dragged.
    #[cfg(test)]
    pub fn resizing(&self) -> Option<usize> {
        self.resizing
    }

    fn lay_out(&mut self, widths: Option<&HashMap<String, f32>>) {
        self.columns = self.base.clone();
        for column in &mut self.columns {
            if let Some(width) = widths.and_then(|widths| widths.get(&column.title)) {
                column.width = ColumnWidth::Fixed(*width);
            }
        }
    }

    /// `table` with its columns resizable and, once they do not fit,
    /// scrolling sideways under the first. A table that shows only the
    /// first few of the columns is built with that many of them.
    pub fn on<'a>(&'a self, table: Table<'a, Message>) -> Table<'a, Message> {
        let id = self.id;
        table
            .resizing(self.resizing)
            .on_resize(move |column, event| Message::Grid(id, Event::Resize(column, event)))
            .sideways(self.sideways, self.sideways_drag.is_some())
            .on_sideways(move |event| Message::Grid(id, Event::Sideways(event)))
            .hovered(self.hovered)
            .on_hover(move |hovered| Message::Grid(id, Event::Hover(hovered)))
    }

    /// The header cell of `column`, `width` wide, in a list that lays
    /// its rows out itself: `title` with the handle that resizes the
    /// column on its `edge`. `room` is the widest the column can get,
    /// from [`room`].
    pub fn header<'a>(
        &self,
        theme: &'a Theme,
        title: impl Into<Element<'a, Message>>,
        column: usize,
        width: f32,
        edge: Edge,
        room: f32,
    ) -> Element<'a, Message> {
        let id = self.id;
        let send = move |event| Message::Grid(id, Event::Bounded(column, edge, event, room));
        plancia_ui::table::resizable(
            theme,
            title,
            width,
            edge,
            self.resizing == Some(column),
            send(Resize::Grab(width)),
            send(Resize::Fit),
        )
    }

    /// `content`, a list that lays its rows out itself, which follows
    /// the pointer while one of its columns is dragged. `edge` and
    /// `room` are those of the column being dragged.
    pub fn tracked<'a>(
        &self,
        content: impl Into<Element<'a, Message>>,
        edge: impl Fn(usize) -> (Edge, f32),
    ) -> Element<'a, Message> {
        let id = self.id;
        match self.resizing {
            Some(column) => {
                let (edge, room) = edge(column);
                let send = move |event| Message::Grid(id, Event::Bounded(column, edge, event, room));
                plancia_ui::table::resize_tracker(content, send(Resize::Drop), move |x| send(Resize::Drag(x)))
            }
            None => content.into(),
        }
    }
}

/// The room `columns` have in a row `inner` pixels wide that keeps
/// `gap` pixels between two of them.
fn free(columns: &[Column], inner: f32, gap: f32) -> f32 {
    inner - columns.len().saturating_sub(1) as f32 * gap
}

/// The widths of `columns` in a row `inner` pixels wide, with `gap`
/// pixels between two of them, in a list that does not scroll sideways:
/// when they are too wide for it (the window got narrower since one was
/// dragged) each gives up its share, down to the narrowest a column
/// gets.
pub fn bounded(columns: &[Column], inner: f32, gap: f32) -> Vec<f32> {
    let free = free(columns, inner, gap).max(0.0);
    // The table's own sharing, which counts its padding and its gaps.
    let total = free + 2.0 * SPACE_3 + columns.len().saturating_sub(1) as f32 * SPACE_3;
    let mut widths = column_widths(columns, total);
    let sum: f32 = widths.iter().sum();
    if sum > free + 0.5 && sum > 0.0 {
        // What the columns at their narrowest leave is shared out by how
        // much each has above it.
        let least: f32 = widths.iter().map(|width| width.min(MIN_COLUMN)).sum();
        let share = ((free - least) / (sum - least).max(1.0)).clamp(0.0, 1.0);
        for width in &mut widths {
            let floor = width.min(MIN_COLUMN);
            *width = floor + (*width - floor) * share;
        }
    }
    widths
}

/// The widest `column` of `columns` can be dragged in a row `inner`
/// pixels wide with `gap` pixels between two columns: what the others
/// leave, the fixed ones at their width and the sharing ones at their
/// least.
pub fn room(columns: &[Column], column: usize, inner: f32, gap: f32) -> f32 {
    let others: f32 = columns
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != column)
        .map(|(_, other)| match other.width {
            ColumnWidth::Fixed(width) => width,
            ColumnWidth::Fill(_) => other.min,
        })
        .sum();
    (free(columns, inner, gap) - others).clamp(MIN_COLUMN, MAX_COLUMN)
}

/// The columns of every table kept here.
#[derive(Debug, Clone)]
pub struct Grids {
    grids: Vec<Grid>,
    /// The widths the user set, by the table's name and the column's
    /// title.
    widths: HashMap<&'static str, HashMap<String, f32>>,
    /// Whether Shift is held: the wheel then moves a table sideways.
    pub shift: bool,
}

impl Default for Grids {
    fn default() -> Self {
        Self::open(&BTreeMap::new())
    }
}

impl Grids {
    /// The tables with the widths kept in the settings file.
    pub fn open(kept: &BTreeMap<String, BTreeMap<String, u16>>) -> Self {
        let mut grids: Vec<Grid> = GridId::ALL.into_iter().map(Grid::new).collect();
        let mut widths: HashMap<&'static str, HashMap<String, f32>> = HashMap::new();
        for grid in &mut grids {
            let Some(kept) = kept.get(grid.id.key()).filter(|kept| !kept.is_empty()) else { continue };
            let set: HashMap<String, f32> = kept
                .iter()
                .map(|(title, width)| (title.clone(), f32::from(*width).clamp(MIN_COLUMN, MAX_COLUMN)))
                .collect();
            grid.lay_out(Some(&set));
            widths.insert(grid.id.key(), set);
        }
        Self { grids, widths, shift: false }
    }

    pub fn get(&self, id: GridId) -> &Grid {
        &self.grids[id.index()]
    }

    /// The widths of a table as the settings file keeps them.
    pub fn kept(&self, id: GridId) -> BTreeMap<String, u16> {
        self.widths
            .get(id.key())
            .map(|widths| widths.iter().map(|(title, width)| (title.clone(), width.round() as u16)).collect())
            .unwrap_or_default()
    }

    /// Something happened to the columns of a table. `fit` gives the
    /// width that shows a column's content whole, for a double click on
    /// its edge. Returns whether the widths are to be written to the
    /// settings file: once a drag is over, not on every move.
    pub fn update(&mut self, id: GridId, event: Event, fit: impl FnOnce(usize) -> Option<f32>) -> bool {
        let shift = self.shift;
        let grid = &mut self.grids[id.index()];
        let (column, edge, event, room) = match event {
            Event::Hover(hovered) => {
                grid.hovered = hovered;
                return false;
            }
            Event::Sideways(event) => {
                grid.sideways = event.apply(grid.sideways, shift, &mut grid.sideways_drag);
                return false;
            }
            Event::Resize(column, event) => (column, Edge::Right, event, MAX_COLUMN),
            Event::Bounded(column, edge, event, room) => (column, edge, event, room.max(MIN_COLUMN)),
        };
        let Some(title) = grid.columns.get(column).map(|column| column.title.clone()) else { return false };
        let width = match event {
            Resize::Grab(width) => {
                grid.resizing = Some(column);
                grid.drag = Some((None, width));
                return false;
            }
            Resize::Drop => {
                grid.resizing = None;
                return grid.drag.take().is_some();
            }
            Resize::Drag(x) => match &mut grid.drag {
                Some((anchor, start)) => {
                    let anchor = *anchor.get_or_insert(x);
                    // A column held to the right grows as its left edge
                    // is pulled left.
                    let x = match edge {
                        Edge::Right => x,
                        Edge::Left => 2.0 * anchor - x,
                    };
                    dragged_width(*start, anchor, x).min(room)
                }
                None => return false,
            },
            Resize::Fit => {
                grid.resizing = None;
                grid.drag = None;
                match fit(column) {
                    Some(width) => width.min(room),
                    None => return false,
                }
            }
        };
        let widths = self.widths.entry(id.key()).or_default();
        widths.insert(title, width);
        grid.lay_out(Some(widths));
        matches!(event, Resize::Fit)
    }
}

/// The width that shows `column` of a table whole: its title and the
/// widest of its cells, out of the cells of every row.
fn fitted<'c>(grid: &Grid, column: usize, rows: impl Iterator<Item = Vec<Cell<'c>>>) -> Option<f32> {
    let title = grid.columns().get(column)?;
    let cells = rows.filter_map(|mut row| (column < row.len()).then(|| row.swap_remove(column)));
    Some(plancia_ui::table::fitted_width(&title.title, title.align, cells))
}

impl crate::app::App {
    /// The width that fits `column` of a table to what the table holds
    /// now, in the cluster on screen: `None` when it holds nothing.
    pub(crate) fn grid_fit(&self, id: GridId, column: usize) -> Option<f32> {
        use std::borrow::Cow;
        let grid = self.grids.get(id);
        let text = |value: &str| Cell::Text(Cow::Owned(value.to_string()));
        if id == GridId::Clusters {
            let rows = self.catalog.entries().iter().map(|entry| {
                // The name the cluster was given, then its context.
                let given = self.settings.cluster_name(&entry.source, &entry.context);
                let name = match given {
                    Some(given) => format!("{given}  {}", entry.context),
                    None => entry.context.clone(),
                };
                let current = if entry.is_current { "  current  " } else { "" };
                vec![
                    text(&format!("{name}{current}")),
                    text(&entry.cluster),
                    Cell::Mono(Cow::Owned(entry.server.clone().unwrap_or_else(|| "not defined".into()))),
                    text(entry.namespace.as_deref().unwrap_or("-")),
                    text(&plancia_core::display_path(&entry.source)),
                    Cell::Status(
                        plancia_ui::Status::Inactive,
                        Cow::Borrowed(crate::view::connection_status(&entry.state).1),
                    ),
                ]
            });
            return fitted(grid, column, rows);
        }
        let tab = self.active_tab()?;
        let now = self.now;
        match id {
            GridId::Clusters => None,
            GridId::Traffic => {
                let model = tab.traffic.as_ref()?;
                fitted(grid, column, (0..model.len()).filter_map(|at| model.line(at).map(crate::traffic_view::cells)))
            }
            GridId::HelmReleases => {
                let helm = tab.helm.as_ref()?;
                fitted(grid, column, (0..helm.len()).map(|at| crate::helm_view::release_cells(helm, at, now)))
            }
            GridId::HelmResources => {
                let live = tab.helm.as_ref()?.detail.as_ref()?.live.as_ref()?;
                // Every column, whichever the panel has room for.
                let tier = grid.columns().len() - crate::helm_view::RESOURCE_COLUMNS;
                fitted(grid, column, (0..live.len()).map(|at| crate::helm_view::resource_cells(live, at, tier)))
            }
            GridId::HelmRun => {
                let run = tab.helm.as_ref()?.run.as_ref()?;
                let live = run.live.as_ref()?;
                fitted(grid, column, (0..live.len()).map(|at| crate::helm_run_view::object_cells(run, live, at)))
            }
            GridId::HelmCharts => {
                let found = tab.helm.as_ref()?.plan.as_ref()?.found.as_ref()?.as_ref().ok()?;
                let rows = found.iter().take(crate::helm_install_view::FOUND_SHOWN).map(|chart| {
                    vec![text(&chart.name), Cell::Mono(Cow::Borrowed(chart.version.as_str())), text(&chart.description)]
                });
                fitted(grid, column, rows)
            }
            GridId::ArgoApps => {
                let argo = tab.argo.as_ref()?;
                fitted(grid, column, (0..argo.len()).map(|at| crate::argo_view::app_cells(argo, at, now)))
            }
            GridId::ArgoResources => {
                let app = tab.argo.as_ref()?.selected()?;
                let state = |word: &str| Cell::Status(plancia_ui::Status::Inactive, Cow::Owned(word.to_string()));
                // The name takes what the others leave: it is not fitted.
                let rows = app
                    .resources
                    .iter()
                    .map(|resource| vec![Cell::Empty, state(&resource.sync), state(&resource.health)]);
                fitted(grid, column, rows).filter(|_| column > 0)
            }
            GridId::Access => fitted(grid, column, tab.access.lines.iter().map(crate::access_view::cells)),
            GridId::Automations => {
                let model = &tab.automations;
                fitted(grid, column, (0..model.len()).map(|at| crate::automations_view::library_cells(model, at)))
            }
            GridId::Forwards => {
                fitted(grid, column, tab.forwards.listed().into_iter().map(crate::forwards_view::cells))
            }
            GridId::Files => {
                let files = tab.dock.active_tab()?.files()?;
                let entries = &files.listing.as_ref()?.entries;
                // The name takes what the others leave: it is not fitted.
                let rows = entries.iter().map(|entry| {
                    vec![
                        Cell::Empty,
                        text(&crate::files_view::size(entry)),
                        Cell::Mono(Cow::Borrowed(entry.mode.as_str())),
                        text(&crate::files_view::modified(entry)),
                    ]
                });
                // A cell of these keeps a gap to the edge at its right.
                fitted(grid, column, rows).filter(|_| column > 0)
            }
        }
    }
}
