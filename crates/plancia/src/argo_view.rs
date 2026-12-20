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
use plancia_ui::{ColorToken as T, Icon, drawer, empty, font, input, toast, widget};

use crate::app::{App, ClusterTab, Message, TabId, table_id};
use crate::argo::{Argo, Ask, Detail, Event, Grouping, Line, Tab, is_picked};
use crate::browser::Action;
use crate::browser_view::{panel_layout, status_of};

/// The columns of the list of Applications, made once. Their least
/// widths fit the page beside the left menu in a window of the default
/// size.
static COLUMNS: std::sync::OnceLock<Vec<Column>> = std::sync::OnceLock::new();

fn columns() -> Vec<Column> {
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

impl App {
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
        if argo.toasts.is_empty() {
            return page;
        }
        let send = move |event| Message::Argo(id, event);
        stack![
            page,
            toast::stack(
                t,
                &argo.toasts,
                move |toast| send(Event::DismissToast(toast)),
                move |toast, hovered| send(Event::HoverToast(toast, hovered)),
                move |toast| send(Event::DismissToast(toast)),
            )
        ]
        .into()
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
        let mut area = column![header].spacing(SPACE_3);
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
            let columns: &'static [Column] = COLUMNS.get_or_init(columns);
            let grouped = argo.grouping != Grouping::None;
            Table::new(t, columns, argo.len(), move |position| match argo.line(position) {
                Some(Line::Group { name, count, open }) => vec![
                    Cell::Tree(TreeCell {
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
                    let destination = match (app.is_in_cluster(), app.destination_namespace.as_str()) {
                        (true, "") => "this cluster".to_string(),
                        (true, namespace) => namespace.to_string(),
                        (false, "") => app.destination.clone(),
                        (false, namespace) => format!("{namespace} in {}", app.destination),
                    };
                    let last = app.operation.as_ref().and_then(|operation| operation.finished.or(operation.started));
                    vec![
                        Cell::Tree(TreeCell {
                            depth: u8::from(grouped),
                            icon: Icon::by_name("refresh-ccw-dot"),
                            kind: Cow::Borrowed("Application"),
                            label: Cow::Borrowed(app.name.as_str()),
                            ..TreeCell::default()
                        }),
                        Cell::Status(status_of(sync_level(&app.sync)), Cow::Borrowed(app.sync.as_str())),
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
            })
            .offset(argo.table_offset)
            .selection(move |position| argo.is_selected(position))
            .id(table_id())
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
            [tab("Summary", Tab::Summary), tab("Resources", Tab::Resources), tab("History", Tab::History)],
        );
        let running = app.operation.as_ref().is_some_and(|operation| operation.is_running());
        let actions = row![
            widget::text_button(t, "Sync\u{2026}", Btn::Primary, (!running).then(|| send(Event::Sync))),
            widget::text_button(t, "Refresh", Btn::Secondary, Some(send(Event::Refresh { hard: false }))),
            widget::text_button(t, "Hard refresh", Btn::Ghost, Some(send(Event::Refresh { hard: true }))),
            widget::text_button(t, "Stop", Btn::Ghost, running.then(|| send(Event::Terminate))),
        ]
        .spacing(SPACE_2);
        let head = column![row![tabs].height(36), actions].spacing(SPACE_2).padding(Padding {
            top: SPACE_3,
            bottom: 0.0,
            left: SPACE_4,
            right: SPACE_4,
        });
        let content: Element<'a, Message> = match panel.tab {
            Tab::Summary => self.argo_summary(app),
            Tab::Resources => self.argo_resources(id, argo, panel, app),
            Tab::History => self.argo_history(id, app),
        };
        let meta = detail::meta_line(
            t,
            Icon::by_name("refresh-ccw-dot"),
            "Application",
            Some(app.namespace.clone()),
            Some((status_of(health_level(&app.health)), format!("{}, {}", app.sync, app.health))),
        );
        detail::side_panel(t, app.name.clone(), meta, width, send(Event::Close), column![head, content])
    }

    fn argo_summary<'a>(&'a self, app: &'a Application) -> Element<'a, Message> {
        let t = self.theme();
        let ago = |at: i64| format!("{} ago", age(self.now - at));
        let fact = |label: &'static str, value: String| {
            let shown: Element<'a, Message> = text(value).size(UI).color(t.color(T::Text)).into();
            (label.to_string(), shown, None)
        };
        let destination = match (app.is_in_cluster(), app.destination_namespace.as_str()) {
            (true, namespace) => format!("{namespace} in this cluster"),
            (false, namespace) => format!("{namespace} in {}", app.destination),
        };
        let facts = detail::fields(
            t,
            [
                fact("Project", app.project.clone()),
                fact("Repository", app.repository.clone()),
                fact("Path or chart", app.path.clone()),
                fact("Follows", app.target_revision.clone()),
                fact("Compared with", app.revision.clone()),
                fact("Destination", destination),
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
        let note = match picked {
            0 => "Tick resources to sync only those.".to_string(),
            count => format!("{count} ticked: Sync offers to sync only those."),
        };
        let rows = app.resources.iter().enumerate().map(|(index, resource)| {
            let tick = widget::checkbox(t, "", is_picked(panel, resource), Some(send(Event::Pick(index))));
            let name: Element<'a, Message> = if app.is_in_cluster() {
                // In this cluster: the name opens the list of its kind on it.
                let namespace =
                    resource.namespace.clone().or(Some(app.destination_namespace.clone()).filter(|n| !n.is_empty()));
                let key = plancia_core::ObjKey::new(namespace.as_deref(), &resource.name);
                button(text(resource.name.clone()).size(UI).wrapping(Wrapping::None))
                    .padding(0)
                    .style(style::link(t))
                    .on_press(Message::Reveal(id, resource.group.clone(), resource.kind.clone(), key))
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
            if !resource.sync.is_empty() {
                line = line.push(plancia_ui::status::status(
                    t,
                    status_of(sync_level(&resource.sync)),
                    resource.sync.clone(),
                ));
            }
            if !resource.health.is_empty() {
                line = line.push(plancia_ui::status::status(
                    t,
                    status_of(health_level(&resource.health)),
                    resource.health.clone(),
                ));
            }
            let mut block = column![line.height(ROW_HEIGHT - SPACE_1)];
            if !resource.message.is_empty() {
                block = block.push(
                    container(text(resource.message.clone()).size(UI_SMALL).color(t.color(T::TextSecondary)))
                        .padding(Padding { left: SPACE_5, ..Padding::ZERO }),
                );
            }
            block.into()
        });
        scrollable(
            container(column![widget::muted(t, note), column(rows)].spacing(SPACE_3))
                .padding(SPACE_4)
                .width(Length::Fill),
        )
        .direction(plancia_ui::scroll::vertical())
        .height(Length::Fill)
        .style(style::scroll(t))
        .into()
    }

    fn argo_history<'a>(&'a self, id: TabId, app: &'a Application) -> Element<'a, Message> {
        let t = self.theme();
        if app.history.is_empty() {
            return container(widget::muted(t, "Nothing was deployed yet.")).padding(SPACE_4).into();
        }
        let current = app.history.first().map(|entry| entry.id);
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
                line = line.push(widget::text_button(
                    t,
                    "Roll back to it",
                    Btn::Ghost,
                    (!app.automated).then(|| Message::Argo(id, Event::Rollback(entry.id))),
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
            Ask::Confirm { ask, .. } => plancia_ui::confirm::confirm(
                t,
                ask,
                ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                send(Event::Cancel),
                send(Event::Confirm),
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
                body = body
                    .push(widget::checkbox(
                        t,
                        "Prune: delete what is no longer in the source",
                        *prune,
                        Some(send(Event::SyncPrune(!prune))),
                    ))
                    .push(widget::checkbox(
                        t,
                        "Dry run: go through the motions, change nothing",
                        *dry_run,
                        Some(send(Event::SyncDryRun(!dry_run))),
                    ))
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
                                "Sync",
                                Btn::Primary,
                                self.dialog_ring(1),
                                Some(send(Event::Confirm))
                            ),
                        ]
                        .spacing(SPACE_2),
                    );
                plancia_ui::chrome::modal(
                    t,
                    plancia_ui::chrome::dialog(t, "Sync Application", 460.0, body, send(Event::Cancel)),
                    send(Event::Cancel),
                )
            }
        })
    }
}
