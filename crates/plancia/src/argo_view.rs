//! The Argo CD section on screen: the Applications as a table, grouped,
//! and the selected one in the side panel with its resources, its
//! operation and its history. Everything is drawn with `plancia-ui`
//! widgets.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, responsive, row, scrollable, stack, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_argocd::{Application, health_level, phase_level, sync_level};
use plancia_core::WatchStatus;
use plancia_core::object::age;
use plancia_ui::detail;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Table, TreeCell};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, drawer, empty, font, input, toast, widget};

use crate::app::{App, ClusterTab, Message, TabId, table_id};
use crate::argo::{Act, Argo, Ask, Detail, Event, Grouping, Line, Tab, is_picked};
use crate::browser::Action;
use crate::browser_view::{panel_layout, status_of};

/// The columns of the list of Applications, made once. Their least
/// widths fit the page beside the left menu in a window of the default
/// size.
pub(crate) fn columns() -> Vec<Column> {
    vec![
        Column::new("Name", ColumnWidth::Fill(5)).at_least(190.0),
        Column::new("Sync", ColumnWidth::Fixed(110.0)),
        Column::new("Health", ColumnWidth::Fixed(116.0)),
        Column::new("Project", ColumnWidth::Fill(2)).at_least(70.0),
        Column::new("Destination", ColumnWidth::Fill(3)).at_least(90.0),
        Column::new("Revision", ColumnWidth::Fixed(96.0)),
        Column::new("Last sync", ColumnWidth::Fixed(84.0)).right(),
    ]
}

/// Where an Application deploys to, as far as Plancia can go there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// The cluster on screen.
    Here,
    /// Another cluster that is connected in a tab: the tab, and the
    /// context it shows.
    Tab(TabId, String),
    /// A cluster that is not connected here: nothing is opened for it.
    Elsewhere,
}

/// A button that waits for its own request: the spinner before its
/// label, and no press.
fn action<'a>(
    t: &'a plancia_ui::Theme,
    label: &'static str,
    kind: Btn,
    waits: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    if waits {
        widget::labelled_button(t, Some(Icon::LoaderCircle), label, kind, None)
    } else {
        widget::text_button(t, label, kind, on_press)
    }
}

/// The columns of the Resources tab of an Application: the name takes
/// what the Sync and Health columns leave.
pub(crate) fn resource_columns() -> Vec<Column> {
    vec![
        Column::new("Name", ColumnWidth::Fill(1)).at_least(120.0),
        Column::new("Sync", ColumnWidth::Fixed(104.0)),
        Column::new("Health", ColumnWidth::Fixed(112.0)),
    ]
}
/// The most lines of one resource the Diff tab draws.
const DIFF_LINES: usize = 400;
/// The heights of the Diff tab's parts, which F8 scrolls by: a line of
/// a diff, the line a resource stands on, and the gaps.
const DIFF_LINE: f32 = 20.0;
const DIFF_HEAD: f32 = ROW_HEIGHT - SPACE_1;
const DIFF_GAP: f32 = SPACE_3;
const DIFF_INNER_GAP: f32 = SPACE_1;
/// The frame around the lines of a resource, and the room inside it.
const DIFF_FRAME: f32 = 1.0;

/// The scrollable of the Diff tab.
pub(crate) fn diff_scroll_id() -> iced::widget::Id {
    iced::widget::Id::new("argo-diff")
}

/// How tall the part under a resource's line is: its lines in their
/// frame and the note of what was left out, or the sentence that stands
/// for them while they are folded away.
fn diff_body_height(compared: &crate::argo::Compared, resource: &plancia_argocd::diff::ResourceDiff) -> f32 {
    if !compared.is_open(resource) {
        return DIFF_INNER_GAP + DIFF_LINE;
    }
    let shown = resource.lines.len().min(DIFF_LINES);
    let more = if resource.lines.len() > DIFF_LINES { DIFF_INNER_GAP + DIFF_LINE } else { 0.0 };
    DIFF_INNER_GAP + shown as f32 * DIFF_LINE + 2.0 * DIFF_FRAME + more
}

/// How far down the Diff tab's scrollable a stop of F8 is, with a line
/// of what is above it kept in sight.
pub(crate) fn diff_offset(compared: &crate::argo::Compared, (index, line): crate::argo::Stop) -> f32 {
    let Some((diff, _)) = &compared.diff else { return 0.0 };
    let above: f32 = diff.resources[..index.min(diff.resources.len())]
        .iter()
        .map(|resource| DIFF_HEAD + diff_body_height(compared, resource) + DIFF_GAP)
        .sum();
    match line {
        None => above,
        Some(line) => {
            let inside = DIFF_HEAD + DIFF_INNER_GAP + DIFF_FRAME + line.min(DIFF_LINES) as f32 * DIFF_LINE;
            (above + inside - DIFF_LINE).max(0.0)
        }
    }
}

/// The worse of an Application's two states, for the one mark its
/// panel has: an Application that is healthy and out of sync is marked
/// as out of sync, as its row in the list is.
fn worse(sync: plancia_core::Level, health: plancia_core::Level) -> plancia_core::Level {
    use plancia_core::Level;
    let rank = |level: Level| match level {
        Level::Error => 5,
        Level::Warning => 4,
        Level::Unknown => 3,
        Level::Progress => 2,
        Level::Ok => 1,
        _ => 0,
    };
    if rank(sync) > rank(health) { sync } else { health }
}

/// The cells of a line of the list of Applications.
pub(crate) fn app_cells(argo: &Argo, position: usize, now: i64) -> Vec<Cell<'_>> {
    match argo.line(position) {
        Some(Line::Group { name, count, open }) => vec![
            Cell::Tree(TreeCell {
                flag: None,
                toggle: Some(*open),
                label: Cow::Owned(format!("{name} ({count})")),
                ..TreeCell::default()
            }),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
        ],
        Some(Line::App(at)) => {
            let Some(app) = argo.app(*at) else { return Vec::new() };
            let destination = crate::argo::destination(app);
            let last = crate::argo::last_sync(app);
            vec![
                Cell::Tree(TreeCell {
                    flag: None,
                    depth: u8::from(argo.grouping != Grouping::None),
                    icon: Icon::by_name("refresh-ccw-dot"),
                    kind: Cow::Borrowed("Application"),
                    label: Cow::Borrowed(app.name.as_str()),
                    ..TreeCell::default()
                }),
                // What goes on with it comes before how it compares.
                match argo.activity(app) {
                    Some(word) => Cell::Status(Status::Progress, Cow::Borrowed(word)),
                    None => Cell::Status(status_of(sync_level(&app.sync)), Cow::Borrowed(app.sync.as_str())),
                },
                Cell::Status(status_of(health_level(&app.health)), Cow::Borrowed(app.health.as_str())),
                Cell::Secondary(Cow::Borrowed(app.project.as_str())),
                Cell::Text(Cow::Owned(destination)),
                Cell::Mono(Cow::Borrowed(app.target_revision.as_str())),
                match last {
                    Some(at) => Cell::Number(Cow::Owned(age(now - at))),
                    None => Cell::Empty,
                },
            ]
        }
        None => Vec::new(),
    }
}

impl App {
    /// Where an Application of a tab deploys to. The cluster Argo CD runs
    /// in is the one on screen; any other is looked for among the
    /// clusters that are connected, by the address of its API server and
    /// by its name (the kubeconfig's cluster or context).
    pub(crate) fn argo_place(&self, id: TabId, app: &Application) -> Place {
        if app.is_in_cluster() {
            return Place::Here;
        }
        let found = self.tabs.iter().filter(|tab| tab.state.is_connected()).find(|tab| {
            self.catalog.get(&tab.context).is_some_and(|entry| {
                let server = entry.server.as_deref().unwrap_or_default();
                plancia_argocd::same_server(&app.destination_server, server)
                    || (!app.destination_name.is_empty()
                        && (app.destination_name == entry.cluster || app.destination_name == entry.context))
            })
        });
        match found {
            Some(tab) if tab.id == id => Place::Here,
            Some(tab) => Place::Tab(tab.id, tab.context.clone()),
            None => Place::Elsewhere,
        }
    }

    /// The page of the Argo CD section.
    pub(crate) fn argo_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let Some(argo) = &tab.argo else {
            let said = match tab.state {
                plancia_core::ConnectionState::Connecting => "Waiting for the connection...",
                _ => "Not connected.",
            };
            return container(self.page_header(tab, "Argo CD").push(widget::muted(t, said))).padding(SPACE_5).into();
        };
        let page: Element<'a, Message> = match (&argo.detail, argo.selected()) {
            (Some(panel), Some(app)) => responsive(move |page| {
                let (width, pushes) = panel_layout(&self.drawer, page.width);
                let drawer = drawer::layer(
                    t,
                    &self.drawer,
                    page.width,
                    move |event| Message::Browse(id, Action::Drawer(event)),
                    self.argo_panel(id, argo, panel, app, width),
                );
                stack![self.argo_list(tab, argo, pushes.then_some(width)), drawer].into()
            })
            .into(),
            _ => self.argo_list(tab, argo, None),
        };
        match self.argo_toasts(tab) {
            Some(toasts) => stack![page, toasts].into(),
            None => page,
        }
    }

    /// The toasts of the Argo CD section, as a layer: over its own page,
    /// and over the page of any other section while something that was
    /// asked for is still followed or its outcome still to be read.
    pub(crate) fn argo_toasts<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let argo = tab.argo.as_ref().filter(|argo| !argo.toasts.is_empty())?;
        let id = tab.id;
        let send = move |event| Message::Argo(id, event);
        Some(toast::stack(
            self.theme(),
            &argo.toasts,
            move |toast| send(Event::DismissToast(toast)),
            move |toast, hovered| send(Event::HoverToast(toast, hovered)),
            move |toast| send(Event::DismissToast(toast)),
        ))
    }

    fn argo_list<'a>(&'a self, tab: &'a ClusterTab, argo: &'a Argo, panel: Option<f32>) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Argo(id, event);
        let search = input::filter(t, "Filter the applications", &argo.filter, None, None, move |value| {
            send(Event::Filter(value))
        });
        let group = |label: &'static str, which: Grouping| (label, argo.grouping == which, send(Event::Group(which)));
        let grouping = detail::segmented(
            t,
            [
                group("By project", Grouping::Project),
                group("By ApplicationSet", Grouping::Set),
                group("Flat", Grouping::None),
            ],
        );
        let header = column![
            row![
                widget::title(t, "Applications"),
                text(argo.total().to_string()).size(MONO).font(font::MONO).color(t.color(T::TextMuted)),
                Space::new().width(Length::Fill),
                grouping,
                container(search).width(220),
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center),
            Space::new().height(SPACE_3),
            widget::divider_h(t),
        ];
        // The same for every Application the list shows: all of them, or
        // the ones the filter lets through.
        let (shown, total) = (argo.shown(), argo.total());
        let syncing = argo.all_pending(|act| matches!(act, Act::Sync { .. }));
        let refreshing = argo.all_pending(|act| matches!(act, Act::Refresh { .. }));
        let scope = match (shown, total) {
            (0, _) => String::new(),
            (shown, total) if shown == total => format!("All {total} applications."),
            (shown, total) => format!("The {shown} of {total} applications the filter shows."),
        };
        let read_only = argo.protect.read_only;
        let can = shown > 0 && !read_only;
        let all = row![
            action(t, "Sync all\u{2026}", Btn::Secondary, syncing, can.then(|| send(Event::SyncAll))),
            action(t, "Refresh all\u{2026}", Btn::Secondary, refreshing, can.then(|| send(Event::RefreshAll))),
            if read_only { self.read_only_note() } else { widget::muted(t, scope) },
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
        let mut area = column![header].spacing(SPACE_3);
        if argo.kind.is_some() && total > 0 {
            area = area.push(all);
        }
        if let plancia_core::ConnectionState::Failed { error } = &tab.state {
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
            area = area.push(widget::banner(t, Banner::Error, error.clone(), Some(retry)));
        }
        if let WatchStatus::Failed(error) = &argo.status {
            area = area.push(widget::banner(t, Banner::Error, format!("{error}."), None));
        }
        let now = self.now;
        let icon = Icon::by_name("refresh-ccw-dot").unwrap_or(Icon::Info);
        let body: Element<'a, Message> = if argo.kind.is_none() {
            empty::empty(t, icon, "Argo CD is not here", "This cluster does not serve Argo CD's Applications.", None)
        } else if argo.len() > 0 {
            let grid = self.grids.get(crate::grid::GridId::ArgoApps);
            grid.on(Table::new(t, grid.columns(), argo.len(), move |position| app_cells(argo, position, now)))
                .offset(argo.table_offset)
                .selection(move |position| argo.is_selected(position))
                .id(table_id())
                .sort(argo.sort)
                .on_sort(move |column| send(Event::Sort(column)))
                .on_select(move |position| send(Event::Select(position)))
                .on_toggle(move |position| send(Event::Toggle(position)))
                .on_scroll(move |offset, _| Message::ArgoScrolled(id, offset))
                .view()
        } else if argo.total() > 0 {
            empty::empty(t, Icon::Search, "No application matches", "None matches the filter.", None)
        } else {
            match &argo.status {
                WatchStatus::Loading => widget::loading(t, "Reading the applications."),
                WatchStatus::Failed(_) => Space::new().into(),
                WatchStatus::Live => {
                    empty::empty(t, icon, "No applications", "Argo CD manages nothing here yet.", None)
                }
            }
        };
        let right = panel.map_or(SPACE_5, |width| width + SPACE_4);
        container(area.push(body).width(Length::Fill).height(Length::Fill))
            .padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_5, right })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn argo_panel<'a>(
        &'a self,
        id: TabId,
        argo: &'a Argo,
        panel: &'a Detail,
        app: &'a Application,
        width: f32,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Argo(id, event);
        let tab = |label: &'static str, which: Tab| (label, panel.tab == which, send(Event::Show(which)));
        let tabs = detail::segmented(
            t,
            [
                tab("Summary", Tab::Summary),
                tab("Resources", Tab::Resources),
                tab("Diff", Tab::Diff),
                tab("History", Tab::History),
            ],
        );
        let running = app.operation.as_ref().is_some_and(|operation| operation.is_running());
        // A button whose request is out waits, with a spinner, until
        // Argo CD has done it or has not answered for too long.
        let key = &panel.key;
        let operating = argo.is_pending(key, |act| matches!(act, Act::Sync { .. } | Act::Rollback(_)));
        let syncing = argo.is_pending(key, |act| matches!(act, Act::Sync { .. }));
        let refreshing = argo.is_pending(key, |act| matches!(act, Act::Refresh { .. }));
        let stopping = argo.is_pending(key, |act| act == Act::Stop);
        let read_only = argo.protect.read_only;
        let refresh = |hard| (!refreshing && !read_only).then(|| send(Event::Refresh { hard }));
        let can_sync = !running && !operating && !read_only;
        let actions = row![
            action(t, "Sync\u{2026}", Btn::Primary, syncing, can_sync.then(|| send(Event::Sync))),
            action(
                t,
                "Refresh",
                Btn::Secondary,
                argo.is_pending(key, |act| act == Act::Refresh { hard: false }),
                refresh(false)
            ),
            action(
                t,
                "Hard refresh",
                Btn::Ghost,
                argo.is_pending(key, |act| act == Act::Refresh { hard: true }),
                refresh(true)
            ),
            action(
                t,
                "Stop",
                Btn::Ghost,
                stopping,
                (running && !stopping && !read_only).then(|| send(Event::Terminate))
            ),
        ]
        .spacing(SPACE_2);
        let mut head = column![row![tabs].height(36), actions].spacing(SPACE_2);
        if read_only {
            head = head.push(self.read_only_note());
        }
        // What goes on, or how the last thing asked for ended.
        let said = match (argo.note(key), &app.operation) {
            (Some(note), _) => Some((note.kind, note.text.clone())),
            // An operation someone else started.
            (None, Some(operation)) if operation.is_running() => Some((
                toast::Kind::Running,
                match operation.message.as_str() {
                    "" => format!("An operation is {}.", operation.phase.to_lowercase()),
                    message => format!("An operation is {}: {message}", operation.phase.to_lowercase()),
                },
            )),
            _ => None,
        };
        if let Some((kind, said)) = said {
            let (glyph, token) = match kind {
                toast::Kind::Running => (Icon::LoaderCircle, T::Info),
                toast::Kind::Success => (Icon::CircleCheck, T::Success),
                toast::Kind::Failure => (Icon::CircleAlert, T::Danger),
            };
            head = head.push(
                row![
                    widget::icon(t, glyph, ICON_SM, token),
                    text(said).size(UI_SMALL).color(t.color(T::TextSecondary)).width(Length::Fill),
                ]
                .spacing(SPACE_2),
            );
        }
        let head = head.padding(Padding { top: SPACE_3, bottom: 0.0, left: SPACE_4, right: SPACE_4 });
        let content: Element<'a, Message> = match panel.tab {
            Tab::Summary => self.argo_summary(id, app),
            Tab::Resources => self.argo_resources(id, argo, panel, app),
            Tab::Diff => self.argo_diff(id, argo, width),
            Tab::History => self.argo_history(id, argo, panel, app),
        };
        let meta = detail::meta_line(
            t,
            Icon::by_name("refresh-ccw-dot"),
            "Application",
            Some(app.namespace.clone()),
            Some((
                status_of(worse(sync_level(&app.sync), health_level(&app.health))),
                format!("{}, {}", app.sync, app.health),
            )),
        );
        detail::side_panel(t, app.name.clone(), meta, width, send(Event::Close), column![head, content])
    }

    fn argo_summary<'a>(&'a self, id: TabId, app: &'a Application) -> Element<'a, Message> {
        let t = self.theme();
        let ago = |at: i64| format!("{} ago", age(self.now - at));
        let fact = |label: &'static str, value: String| {
            let shown: Element<'a, Message> = text(value).size(UI).color(t.color(T::Text)).into();
            (label.to_string(), shown, None)
        };
        // A cluster that is connected in another tab is a way there; one
        // that is not is only named.
        let namespace = app.destination_namespace.as_str();
        let destination: (String, Element<'a, Message>, Option<Message>) = match self.argo_place(id, app) {
            Place::Here => fact("Destination", format!("{namespace} in this cluster")),
            Place::Elsewhere => fact("Destination", format!("{namespace} in {}", app.destination)),
            Place::Tab(there, context) => {
                let label = if namespace.is_empty() { context } else { format!("{namespace} in {context}") };
                let link =
                    button(text(label).size(UI)).padding(0).style(style::link(t)).on_press(Message::SelectTab(there));
                ("Destination".to_string(), link.into(), None)
            }
        };
        let facts = detail::fields(
            t,
            [
                fact("Project", app.project.clone()),
                fact("Repository", app.repository.clone()),
                fact("Path or chart", app.path.clone()),
                fact("Follows", app.target_revision.clone()),
                fact("Compared with", app.revision.clone()),
                destination,
                fact("Automated sync", if app.automated { "On" } else { "Off" }.to_string()),
                fact("Generated by", app.set.clone().unwrap_or_else(|| "nothing".to_string())),
                fact("Compared", app.reconciled.map(ago).unwrap_or_default()),
            ],
        );
        let mut sections = vec![detail::section(t, "Application", facts)];
        if let Some(operation) = &app.operation {
            let when = match (operation.started, operation.finished) {
                (_, Some(finished)) => format!("ended {}", ago(finished)),
                (Some(started), None) => format!("started {}", ago(started)),
                _ => String::new(),
            };
            let mut body = column![
                row![
                    plancia_ui::status::status(t, status_of(phase_level(&operation.phase)), operation.phase.clone()),
                    text(when).size(UI_SMALL).color(t.color(T::TextSecondary)),
                ]
                .spacing(SPACE_3)
                .align_y(Alignment::Center)
            ]
            .spacing(SPACE_1);
            if !operation.revision.is_empty() {
                body = body.push(
                    text(format!("to revision {}", operation.revision)).size(UI_SMALL).color(t.color(T::TextSecondary)),
                );
            }
            if !operation.message.is_empty() {
                body = body.push(text(operation.message.clone()).size(UI).color(t.color(T::Text)));
            }
            sections.push(detail::section(t, "Last operation", body));
        }
        if !app.conditions.is_empty() {
            let conditions = column(app.conditions.iter().map(|(kind, message)| {
                column![
                    text(kind.clone()).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)),
                    text(message.clone()).size(UI_SMALL).color(t.color(T::TextSecondary)),
                ]
                .spacing(2)
                .into()
            }))
            .spacing(SPACE_2);
            sections.push(detail::section(t, "Conditions", conditions));
        }
        detail::sections(t, sections)
    }

    /// The resources the Application manages, each with whether it is in
    /// sync and healthy. Ticked ones can be synced on their own.
    fn argo_resources<'a>(
        &'a self,
        id: TabId,
        argo: &'a Argo,
        panel: &'a Detail,
        app: &'a Application,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Argo(id, event);
        if app.resources.is_empty() {
            return container(widget::muted(t, "Argo CD lists no resources for this Application."))
                .padding(SPACE_4)
                .into();
        }
        let picked = argo.picked().len();
        let mut note = match picked {
            0 => "Tick resources to sync only those.".to_string(),
            count => format!("{count} ticked: Sync offers to sync only those."),
        };
        // Where the resources are: in the cluster of a tab, their names
        // open them there.
        let place = self.argo_place(id, app);
        let there = match &place {
            Place::Here => Some(id),
            Place::Tab(there, context) => {
                note = format!("{note} They are in {context}: a name opens it there.");
                Some(*there)
            }
            Place::Elsewhere => None,
        };
        // In the order of the sorted column; a tick still names the
        // resource by its place in Argo CD's list.
        let rows = move |widths: &[f32]| {
            let (name_width, sync_width, health_width) = (widths[0], widths[1], widths[2]);
            argo.resources_order(app).into_iter().map(move |index| {
                let resource = &app.resources[index];
                let tick = widget::checkbox(t, "", is_picked(panel, resource), Some(send(Event::Pick(index))));
                let name: Element<'a, Message> = if let Some(there) = there {
                    // In a cluster that is open: the name opens the list of
                    // its kind on it, in that cluster's tab.
                    let namespace = resource
                        .namespace
                        .clone()
                        .or(Some(app.destination_namespace.clone()).filter(|n| !n.is_empty()));
                    let key = plancia_core::ObjKey::new(namespace.as_deref(), &resource.name);
                    button(text(resource.name.clone()).size(UI).wrapping(Wrapping::None))
                        .padding(0)
                        .style(style::link(t))
                        .on_press(Message::Reveal(there, resource.group.clone(), resource.kind.clone(), key))
                        .into()
                } else {
                    text(resource.name.clone()).size(UI).color(t.color(T::Text)).wrapping(Wrapping::None).into()
                };
                let mut line = row![tick].spacing(SPACE_2).align_y(Alignment::Center);
                if let Some(icon) = crate::icons::icon_of(&resource.kind, false) {
                    line = line.push(plancia_ui::tip::tip(
                        t,
                        widget::icon(t, icon, ICON_MD, T::TextSecondary),
                        resource.kind.clone(),
                    ));
                }
                line = line.push(container(name).width(Length::Fill).clip(true));
                let mut line = row![container(line).width(name_width)].spacing(SPACE_2).align_y(Alignment::Center);
                // Each state in its column, under its title.
                let state = |word: &str, level: plancia_core::Level, width: f32| -> Element<'a, Message> {
                    if word.is_empty() {
                        return Space::new().width(width).into();
                    }
                    container(plancia_ui::status::status(t, status_of(level), word.to_string()))
                        .width(width)
                        .clip(true)
                        .into()
                };
                line = line.push(state(&resource.sync, sync_level(&resource.sync), sync_width)).push(state(
                    &resource.health,
                    health_level(&resource.health),
                    health_width,
                ));
                let mut block = column![line.height(ROW_HEIGHT - SPACE_1)];
                if !resource.message.is_empty() {
                    block = block.push(
                        container(text(resource.message.clone()).size(UI_SMALL).color(t.color(T::TextSecondary)))
                            .padding(Padding { left: SPACE_5, ..Padding::ZERO }),
                    );
                }
                block.into()
            })
        };
        // The titles sort as those of every table do: the same button,
        // the same arrow.
        let title = move |index: usize, label: &str| {
            let sorted = argo.resources_sort.filter(|sort| sort.column == index).map(|sort| sort.descending);
            plancia_ui::table::header_title(
                t,
                label,
                plancia_ui::table::Align::Left,
                sorted,
                false,
                Some(send(Event::SortResources(index))),
            )
        };
        let grid = self.grids.get(crate::grid::GridId::ArgoResources);
        iced::widget::responsive(move |size| {
            use plancia_ui::table::Edge;
            let inner = size.width - 2.0 * SPACE_4;
            let columns = grid.columns();
            let widths = crate::grid::bounded(columns, inner, SPACE_2);
            let room = |column| crate::grid::room(columns, column, inner, SPACE_2);
            // The name takes what is left, so the edge between two
            // columns resizes the one at its right.
            let head = row![
                container(title(0, "Name")).width(widths[0]),
                grid.header(t, title(1, "Sync"), 1, widths[1], Edge::Left, room(1)),
                grid.header(t, title(2, "Health"), 2, widths[2], Edge::Left, room(2)),
            ]
            .spacing(SPACE_2)
            .height(TABLE_HEADER_HEIGHT);
            let top = column![widget::muted(t, note.clone()), column![head, widget::divider_h(t)]].spacing(SPACE_3);
            let list: Element<'a, Message> = column![
                container(top).padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_4, right: SPACE_4 }),
                scrollable(
                    container(column(rows(&widths)))
                        .padding(Padding { top: SPACE_2, bottom: SPACE_4, left: SPACE_4, right: SPACE_4 })
                        .width(Length::Fill),
                )
                .direction(plancia_ui::scroll::vertical())
                .height(Length::Fill)
                .style(style::scroll(t)),
            ]
            .height(Length::Fill)
            .into();
            grid.tracked(list, |column| (Edge::Left, room(column)))
        })
        .into()
    }

    /// What Argo CD wants of each resource of the Application beside what
    /// the cluster has: the resources that differ, each with its lines.
    fn argo_diff<'a>(&'a self, id: TabId, argo: &'a Argo, width: f32) -> Element<'a, Message> {
        use plancia_argocd::server::Problem;
        use plancia_core::diff::DiffLine;
        let t = self.theme();
        let send = move |event| Message::Argo(id, event);
        let padded = |content: Element<'a, Message>| -> Element<'a, Message> {
            container(content).padding(SPACE_4).width(Length::Fill).into()
        };
        let Some(compared) = argo.compared() else {
            return padded(widget::loading(t, "Asking Argo CD for the diff."));
        };
        let again =
            |label: &'static str| action(t, label, Btn::Secondary, compared.reading, Some(send(Event::Compare)));
        if let Some(problem) = &compared.problem {
            let context = self.tabs.iter().find(|tab| tab.id == id).map(|tab| tab.context.clone()).unwrap_or_default();
            let title = |said: &'static str| text(said).size(UI).font(font::UI_SEMIBOLD).color(t.color(T::Text));
            let advice = |said: &'static str| text(said).size(UI).color(t.color(T::TextSecondary)).center();
            let block = |glyph: Icon, said: &'static str, more: &'static str, button: Element<'a, Message>| {
                column![
                    widget::icon(t, glyph, 24.0, T::TextMuted),
                    title(said),
                    advice(more),
                    Space::new().height(SPACE_1),
                    button
                ]
                .spacing(SPACE_1)
                .padding(Padding::from([SPACE_5, 0.0]))
                .width(Length::Fill)
                .align_x(Alignment::Center)
            };
            let settings = || {
                let open = Message::Shell(crate::shell::Msg::Cluster(crate::clusters::ClusterMsg::Edit(
                    context.clone(),
                    true,
                )));
                widget::labelled_button(t, Some(Icon::Settings), "Cluster settings", Btn::Secondary, Some(open))
            };
            return padded(match problem {
                Problem::LoginWanted => block(
                    Icon::Lock,
                    "Argo CD asks for a login.",
                    "The diff is read from Argo CD's own API server. Give a login in this cluster's settings.",
                    settings(),
                )
                .into(),
                Problem::LoginRefused => block(
                    Icon::Lock,
                    "Argo CD refused the login.",
                    "Check the login of Argo CD in this cluster's settings.",
                    settings(),
                )
                .into(),
                Problem::NoServer => block(
                    Icon::Search,
                    "Argo CD's API server was not found.",
                    "The diff is read from it. It is looked for among the Services of the cluster, by the label \
                     app.kubernetes.io/name=argocd-server.",
                    again("Look again"),
                )
                .into(),
                Problem::Denied => column![
                    widget::banner(
                        t,
                        Banner::Error,
                        "The Argo CD account of this cluster's login may not read this Application.",
                        None
                    ),
                    again("Read again"),
                ]
                .spacing(SPACE_3)
                .into(),
                Problem::Other(said) => column![
                    widget::banner(t, Banner::Error, widget::sentence(format!("{said}.")), None),
                    again("Read again"),
                ]
                .spacing(SPACE_3)
                .into(),
            });
        }
        let Some((diff, read)) = &compared.diff else {
            return padded(widget::loading(t, "Asking Argo CD for the diff."));
        };
        let count = |count: usize| if count == 1 { "1 resource".to_string() } else { format!("{count} resources") };
        let said = match (diff.resources.len(), diff.compared) {
            (0, 0) => "Argo CD compares no resources for this Application.".to_string(),
            // Argo CD's verdict is older than what it holds now.
            (0, _) if argo.selected().is_some_and(|app| app.sync == "OutOfSync") => {
                "Nothing differs. Refresh to have Argo CD compare again.".to_string()
            }
            (0, all) => format!(
                "No difference: {} as Argo CD wants.",
                match all {
                    1 => "the 1 resource is".to_string(),
                    all => format!("all {all} resources are"),
                }
            ),
            (differ, all) => format!("{differ} of {} differ.", count(all)),
        };
        let when = match self.now - read {
            seconds if seconds < 5 => "read just now".to_string(),
            seconds => format!("read {} ago", age(seconds)),
        };
        // Where F8 is, once it was pressed.
        let stops = compared.stops();
        let place =
            compared.at.filter(|at| *at < stops.len()).map(|at| format!("Difference {} of {}", at + 1, stops.len()));
        let mut top = column![
            row![
                text(said).size(UI).color(t.color(T::Text)).width(Length::Fill),
                text(when).size(UI_SMALL).color(t.color(T::TextSecondary)),
                action(t, "Read again", Btn::Ghost, compared.reading, Some(send(Event::Compare))),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .height(ROW_HEIGHT),
        ]
        .spacing(SPACE_1);
        if !diff.resources.is_empty() {
            let legend = "After a minus, what the cluster has; after a plus, what a sync brings.";
            top = top.push(text(legend).size(UI_SMALL).color(t.color(T::TextSecondary)));
        }
        if let Some(place) = place {
            top = top.push(text(place).size(UI_SMALL).color(t.color(T::TextSecondary)));
        }
        // The lines are as wide as the longest of them, and at least as
        // the panel: they scroll sideways and do not break.
        // A hair less than the room there is, so that lines that fit
        // bring no scrollbar.
        let room = (width - 2.0 * SPACE_4 - 2.0 * DIFF_FRAME).floor() - 1.0;
        let advance = MONO * 0.6;
        let line = move |mark: &'static str, content: &'a str, ground: Option<T>, wide: f32| -> Element<'a, Message> {
            let shown = row![
                text(mark).size(MONO).font(font::MONO).color(t.color(T::TextSecondary)).width(14),
                text(content).size(MONO).font(font::MONO).color(t.color(T::Text)).wrapping(Wrapping::None),
            ]
            .align_y(Alignment::Center);
            container(shown)
                .width(wide)
                .height(DIFF_LINE)
                .padding(Padding::from([0.0, SPACE_2]))
                .style(move |_| container::Style {
                    background: ground.map(|token| t.color(token).into()),
                    ..container::Style::default()
                })
                .into()
        };
        // Each resource under a line of its own, which folds its lines away.
        let mut blocks = column![].spacing(DIFF_GAP);
        for (index, resource) in diff.resources.iter().enumerate() {
            let open = compared.is_open(resource);
            let chevron = if open { Icon::ChevronDown } else { Icon::ChevronRight };
            let tip = if open { "Fold the lines away" } else { "Show the lines" };
            let fold = widget::icon_button(t, chevron, tip, Some(send(Event::FoldDiff(index))));
            let mut head = row![fold].spacing(SPACE_2).align_y(Alignment::Center);
            if let Some(icon) = crate::icons::icon_of(&resource.kind, false) {
                head = head.push(plancia_ui::tip::tip(
                    t,
                    widget::icon(t, icon, ICON_MD, T::TextSecondary),
                    resource.kind.clone(),
                ));
            }
            let kind = match resource.namespace.as_deref() {
                Some(namespace) => format!("{} in {namespace}", resource.kind),
                None => resource.kind.clone(),
            };
            head = head
                .push(
                    text(resource.name.clone())
                        .size(UI)
                        .font(font::UI_MEDIUM)
                        .color(t.color(T::Text))
                        .wrapping(Wrapping::None),
                )
                .push(
                    container(text(kind).size(UI_SMALL).color(t.color(T::TextSecondary)).wrapping(Wrapping::None))
                        .width(Length::Fill)
                        .clip(true),
                )
                .push(text(resource.change.words()).size(UI_SMALL).color(t.color(T::TextSecondary)))
                .push(
                    // Only the sides that have lines: "+8", not "+8 -0".
                    text(match (resource.added, resource.removed) {
                        (added, 0) => format!("+{added}"),
                        (0, removed) => format!("\u{2212}{removed}"),
                        (added, removed) => format!("+{added} \u{2212}{removed}"),
                    })
                    .size(MONO)
                    .font(font::MONO)
                    .color(t.color(T::TextSecondary)),
                )
                .push(widget::icon_button(
                    t,
                    Icon::Copy,
                    format!("Copy the diff of {}", resource.name),
                    Some(send(Event::CopyDiff(index))),
                ));
            let mut block = column![head.height(DIFF_HEAD)].spacing(DIFF_INNER_GAP);
            if open {
                // A resource of thousands of lines shows its first ones.
                let shown = &resource.lines[..resource.lines.len().min(DIFF_LINES)];
                let longest = shown
                    .iter()
                    .map(|line| match line {
                        DiffLine::Same(text) | DiffLine::Removed(text) | DiffLine::Added(text) => text.chars().count(),
                        DiffLine::Skipped(_) => 0,
                    })
                    .max()
                    .unwrap_or(0);
                let wide = (longest as f32 * advance + 14.0 + 2.0 * SPACE_2).ceil().max(room);
                let lines = column(shown.iter().map(|change| match change {
                    DiffLine::Same(content) => line(" ", content, None, wide),
                    DiffLine::Removed(content) => line("-", content, Some(T::DangerSoft), wide),
                    DiffLine::Added(content) => line("+", content, Some(T::SuccessSoft), wide),
                    // What was left out is said, not offered: nothing opens it.
                    DiffLine::Skipped(count) => {
                        let said =
                            if *count == 1 { "1 line the same".to_string() } else { format!("{count} lines the same") };
                        container(text(said).size(UI_SMALL).color(t.color(T::TextMuted)))
                            .width(wide)
                            .height(DIFF_LINE)
                            .align_y(Alignment::Center)
                            .padding(Padding::from([0.0, SPACE_2 + 14.0]))
                            .style(move |_| container::Style {
                                background: Some(t.color(T::BgSubtle).into()),
                                ..container::Style::default()
                            })
                            .into()
                    }
                }));
                // One frame for every resource; the grounds of the
                // lines stay inside it.
                let sideways = scrollable(lines).direction(plancia_ui::scroll::horizontal()).style(style::scroll(t));
                let framed =
                    container(sideways).width(Length::Fill).padding(DIFF_FRAME).style(move |_| container::Style {
                        border: iced::Border { color: t.color(T::Border), width: DIFF_FRAME, radius: RADIUS_SM.into() },
                        ..container::Style::default()
                    });
                block = block.push(framed);
                if resource.lines.len() > DIFF_LINES {
                    let more = resource.lines.len() - DIFF_LINES;
                    block = block.push(
                        container(widget::muted(t, format!("And {more} more lines, not shown.")))
                            .height(DIFF_LINE)
                            .align_y(Alignment::Center),
                    );
                }
            } else {
                // In place of the lines: what a sync does about it.
                block = block.push(
                    container(text(resource.change.sentence()).size(UI_SMALL).color(t.color(T::TextSecondary)))
                        .height(DIFF_LINE)
                        .align_y(Alignment::Center)
                        .padding(Padding { left: SPACE_5 + SPACE_2, ..Padding::ZERO }),
                );
            }
            blocks = blocks.push(block);
        }
        column![
            container(top).padding(Padding { top: SPACE_3, bottom: SPACE_2, left: SPACE_4, right: SPACE_4 }),
            scrollable(
                container(blocks)
                    .padding(Padding { top: 0.0, bottom: SPACE_4, left: SPACE_4, right: SPACE_4 })
                    .width(Length::Fill),
            )
            .id(diff_scroll_id())
            .direction(plancia_ui::scroll::vertical())
            .height(Length::Fill)
            .style(style::scroll(t)),
        ]
        .height(Length::Fill)
        .into()
    }

    fn argo_history<'a>(
        &'a self,
        id: TabId,
        argo: &'a Argo,
        panel: &'a Detail,
        app: &'a Application,
    ) -> Element<'a, Message> {
        let t = self.theme();
        if app.history.is_empty() {
            return container(widget::muted(t, "Nothing was deployed yet.")).padding(SPACE_4).into();
        }
        let current = app.history.first().map(|entry| entry.id);
        // No rollback while an operation runs or one was asked for.
        let busy = app.operation.as_ref().is_some_and(|operation| operation.is_running())
            || argo.is_pending(&panel.key, |act| matches!(act, Act::Sync { .. } | Act::Rollback(_)));
        let mut rows = column![].spacing(SPACE_2);
        if app.automated {
            rows = rows.push(widget::muted(
                t,
                "Automated sync is on: Argo CD would undo a rollback at once, so none is offered.",
            ));
        }
        for entry in &app.history {
            let when = entry.deployed.map(|at| format!("{} ago", age(self.now - at))).unwrap_or_default();
            let mut line = row![
                text(format!("Deployment {}", entry.id)).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)),
                text(entry.revision.clone()).size(MONO).font(font::MONO).color(t.color(T::TextSecondary)),
                Space::new().width(Length::Fill),
                text(when).size(UI_SMALL).color(t.color(T::TextSecondary)),
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center);
            if Some(entry.id) == current {
                line = line.push(widget::muted(t, "current"));
            } else {
                line = line.push(action(
                    t,
                    "Roll back to it",
                    Btn::Ghost,
                    argo.is_pending(&panel.key, |act| act == Act::Rollback(entry.id)),
                    (!app.automated && !busy && !argo.protect.read_only)
                        .then(|| Message::Argo(id, Event::Rollback(entry.id))),
                ));
            }
            rows = rows.push(line.height(ROW_HEIGHT)).push(widget::divider_h(t));
        }
        scrollable(container(rows).padding(SPACE_4).width(Length::Fill))
            .direction(plancia_ui::scroll::vertical())
            .height(Length::Fill)
            .style(style::scroll(t))
            .into()
    }

    /// The question the Argo CD section asks before a change, as a layer
    /// over the window.
    pub(crate) fn argo_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Argo(id, event);
        let ring = |position| self.dialog_ring(position).then_some(position);
        let argo = tab.argo.as_ref()?;
        Some(match argo.ask.as_ref()? {
            Ask::Confirm { ask, .. } | Ask::RefreshAll(ask) => plancia_ui::confirm::confirm_typed(
                t,
                ask,
                ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                send(Event::Cancel),
                send(Event::Confirm),
                self.typed_name(tab),
            ),
            Ask::Sync { prune, dry_run, only_picked } => {
                let app = argo.selected()?;
                let picked = argo.picked().len();
                let mut body = column![
                    text(format!("{} in {}", app.name, app.namespace))
                        .size(MONO)
                        .font(font::MONO)
                        .color(t.color(T::Text)),
                    text(format!("To {}, which it follows.", app.target_revision))
                        .size(UI)
                        .color(t.color(T::TextSecondary)),
                ]
                .spacing(SPACE_3);
                if picked > 0 {
                    body = body.push(widget::checkbox(
                        t,
                        format!("Only the {picked} ticked resources"),
                        *only_picked,
                        Some(send(Event::SyncOnlyPicked(!only_picked))),
                    ));
                } else {
                    body = body.push(widget::muted(t, format!("All {} resources.", app.resources.len())));
                }
                let body = body.push(self.argo_sync_options(tab, *prune, *dry_run, "Sync"));
                plancia_ui::chrome::modal(
                    t,
                    plancia_ui::chrome::dialog(t, "Sync Application", 460.0, body, send(Event::Cancel)),
                    send(Event::Cancel),
                )
            }
            Ask::SyncAll { names, left_out, prune, dry_run } => {
                // The first few by name, the rest counted.
                let listed = plancia_ui::confirm::MAX_LISTED;
                let mut list = column(
                    names
                        .iter()
                        .take(listed)
                        .map(|name| text(name.as_str()).size(MONO).font(font::MONO).color(t.color(T::Text)).into()),
                )
                .spacing(2);
                if names.len() > listed {
                    list = list.push(widget::muted(t, format!("and {} more", names.len() - listed)));
                }
                let mut said = format!("In {}. Each is synced to the revision it follows.", tab.context);
                if *left_out > 0 {
                    said.push_str(&format!(" {left_out} with an operation running are left out."));
                }
                let body = column![list, text(said).size(UI).color(t.color(T::TextSecondary))]
                    .spacing(SPACE_3)
                    .push(self.argo_sync_options(tab, *prune, *dry_run, "Sync all"));
                let title = match names.len() {
                    1 => "Sync 1 application".to_string(),
                    count => format!("Sync {count} applications"),
                };
                plancia_ui::chrome::modal(
                    t,
                    plancia_ui::chrome::dialog(t, &title, 460.0, body, send(Event::Cancel)),
                    send(Event::Cancel),
                )
            }
        })
    }

    /// What a sync can do beyond applying, and the buttons of its
    /// question: the same for one Application and for all.
    fn argo_sync_options<'a>(
        &'a self,
        tab: &'a ClusterTab,
        prune: bool,
        dry_run: bool,
        action: &'static str,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Argo(id, event);
        // On a protected cluster a sync that prunes wants the cluster's
        // name: the field comes with the tick, and goes with a dry run.
        let typed = self.typed_name(tab);
        let ready = typed.as_ref().is_none_or(plancia_ui::confirm::Typed::is_ready);
        let mut options = column![
            widget::checkbox(
                t,
                "Prune: delete what is no longer in the source",
                prune,
                Some(send(Event::SyncPrune(!prune))),
            ),
            widget::checkbox(
                t,
                "Dry run: go through the motions, change nothing",
                dry_run,
                Some(send(Event::SyncDryRun(!dry_run))),
            ),
        ]
        .spacing(SPACE_3);
        if let Some(typed) = typed {
            options = options.push(plancia_ui::confirm::typed_name(t, typed, send(Event::Confirm)));
        }
        options
            .push(
                row![
                    Space::new().width(Length::Fill),
                    plancia_ui::chrome::dialog_button(
                        t,
                        "Cancel",
                        Btn::Secondary,
                        self.dialog_ring(0),
                        Some(send(Event::Cancel))
                    ),
                    plancia_ui::chrome::dialog_button(
                        t,
                        action,
                        Btn::Primary,
                        self.dialog_ring(1),
                        ready.then(|| send(Event::Confirm))
                    ),
                ]
                .spacing(SPACE_2),
            )
            .into()
    }
}
