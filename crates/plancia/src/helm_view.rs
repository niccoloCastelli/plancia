//! The Helm section on screen: the releases as a table and the selected
//! one in the side panel, with its values, manifest, history and what it
//! installed. Everything is drawn with `plancia-ui` widgets.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, responsive, row, scrollable, stack, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::WatchStatus;
use plancia_core::object::age;
use plancia_helm::DiffLine;
use plancia_ui::detail;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Table, TreeCell};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, code, drawer, empty, font, input, toast, widget};

use crate::app::{App, ClusterTab, Message, TabId, table_id, yaml_id};
use crate::browser::Action;
use crate::browser_view::{panel_layout, status_of};
use crate::helm::{Ask, Detail, Event, Helm, Tab};

/// The columns of the release list.
fn columns() -> Vec<Column> {
    // Their least widths fit the page beside the left menu in a window
    // of the default size.
    vec![
        Column::new("Name", ColumnWidth::Fill(4)).at_least(140.0),
        Column::new("Namespace", ColumnWidth::Fill(3)).at_least(80.0),
        Column::new("Chart", ColumnWidth::Fill(3)).at_least(80.0),
        Column::new("Version", ColumnWidth::Fixed(88.0)),
        Column::new("App version", ColumnWidth::Fixed(96.0)),
        Column::new("Status", ColumnWidth::Fixed(110.0)),
        Column::new("Revision", ColumnWidth::Fixed(76.0)).right(),
        Column::new("Updated", ColumnWidth::Fixed(76.0)).right(),
    ]
}

impl App {
    /// The page of the Helm section.
    pub(crate) fn helm_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let Some(helm) = &tab.helm else {
            let said = match tab.state {
                plancia_core::ConnectionState::Connecting => "Waiting for the connection...",
                _ => "Not connected.",
            };
            return container(self.page_header(tab, "Helm").push(widget::muted(t, said))).padding(SPACE_5).into();
        };
        // A command that runs, or one that ended badly, is in front.
        let run = helm.run.as_ref().filter(|run| !run.hidden);
        let page: Element<'a, Message> = match &helm.detail {
            _ if run.is_some() => match run {
                Some(run) => self.helm_run_page(tab, helm, run),
                None => Space::new().into(),
            },
            // Installing a chart or upgrading a release takes the page.
            _ if helm.plan.is_some() => match &helm.plan {
                Some(plan) => self.helm_plan_page(tab, helm, plan),
                None => Space::new().into(),
            },
            Some(panel) => responsive(move |page| {
                let (width, pushes) = panel_layout(&self.drawer, page.width);
                let drawer = drawer::layer(
                    t,
                    &self.drawer,
                    page.width,
                    move |event| Message::Browse(id, Action::Drawer(event)),
                    self.helm_panel(id, helm, panel, width),
                );
                stack![self.helm_list(tab, helm, pushes.then_some(width)), drawer].into()
            })
            .into(),
            None => self.helm_list(tab, helm, None),
        };
        // Out of sight it is a strip over the page, with the way back.
        let page: Element<'a, Message> = match helm.run.as_ref().filter(|run| run.hidden) {
            Some(run) => column![self.helm_run_strip(id, run), page].into(),
            None => page,
        };
        if helm.toasts.is_empty() {
            return page;
        }
        let send = move |event| Message::Helm(id, event);
        stack![
            page,
            toast::stack(
                t,
                &helm.toasts,
                move |toast| send(Event::DismissToast(toast)),
                move |toast, hovered| send(Event::HoverToast(toast, hovered)),
                move |toast| send(Event::DismissToast(toast)),
            )
        ]
        .into()
    }

    fn helm_list<'a>(&'a self, tab: &'a ClusterTab, helm: &'a Helm, panel: Option<f32>) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let count = if helm.len() == helm.total() {
            helm.total().to_string()
        } else {
            format!("{} of {}", helm.len(), helm.total())
        };
        // Beside the side panel there is room for the word alone.
        let placeholder = if panel.is_some() { "Filter" } else { "Filter the releases" };
        let search = input::filter(t, placeholder, &helm.filter, None, None, move |value| {
            Message::Helm(id, Event::Filter(value))
        });
        let header = column![
            row![
                widget::title(t, "Releases"),
                text(count).size(MONO).font(font::MONO).color(t.color(T::TextMuted)),
                Space::new().width(Length::Fill),
                container(search).width(Length::Fill).max_width(260),
                self.helm_install_button(id, helm),
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center),
            Space::new().height(SPACE_3),
            widget::divider_h(t),
        ];
        let mut area = self.page_header_problem(tab).push(header).spacing(SPACE_3);
        if helm.helm.is_none() {
            let said = "The helm command is not installed: releases can be read, not installed, rolled back, upgraded or \
                 uninstalled.";
            area = area.push(widget::banner(t, Banner::Info, said, None));
        }
        if let WatchStatus::Failed(error) = &helm.status {
            area = area.push(widget::banner(t, Banner::Error, format!("{error}."), None));
        }
        let now = self.now;
        let body: Element<'a, Message> = if helm.len() > 0 {
            // The columns are the same on every draw; the table borrows them.
            let columns: &'static [Column] = COLUMNS.get_or_init(columns);
            Table::new(t, columns, helm.len(), move |position| {
                let Some(release) = helm.row(position) else { return Vec::new() };
                vec![
                    Cell::Text(Cow::Borrowed(release.name.as_str())),
                    Cell::Secondary(Cow::Borrowed(release.namespace.as_str())),
                    // A big release is still being decoded.
                    match release.reading {
                        true => Cell::Secondary(Cow::Borrowed("Reading\u{2026}")),
                        false => Cell::Text(Cow::Borrowed(release.chart.as_str())),
                    },
                    Cell::Mono(Cow::Borrowed(release.chart_version.as_str())),
                    Cell::Mono(Cow::Borrowed(release.app_version.as_str())),
                    Cell::Status(
                        status_of(plancia_helm::status_level(&release.status)),
                        Cow::Borrowed(release.status.as_str()),
                    ),
                    Cell::Number(Cow::Owned(release.revision.to_string())),
                    match release.updated {
                        Some(at) => Cell::Number(Cow::Owned(age(now - at))),
                        None => Cell::Empty,
                    },
                ]
            })
            .offset(helm.table_offset)
            .selection(move |position| helm.is_selected(position))
            .id(table_id())
            .sort(helm.sort)
            .on_sort(move |column| Message::Helm(id, Event::Sort(column)))
            .on_select(move |position| Message::Helm(id, Event::Select(position)))
            .on_scroll(move |offset, _| Message::HelmScrolled(id, offset))
            .view()
        } else if helm.total() > 0 {
            empty::empty(
                t,
                Icon::Search,
                "No release matches",
                "None is in the chosen namespaces or matches the filter.",
                None,
            )
        } else {
            match &helm.status {
                WatchStatus::Loading => widget::loading(t, "Reading the releases."),
                WatchStatus::Failed(_) => Space::new().into(),
                WatchStatus::Live => {
                    let icon = Icon::by_name("ship-wheel").unwrap_or(Icon::Info);
                    empty::empty(t, icon, "No releases", "Helm has installed nothing in this cluster.", None)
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

    /// The button that opens the page that installs a chart. It needs
    /// the helm command and a cluster that may be changed, and says so.
    /// It keeps its label beside an open side panel: a bare plus means
    /// Create resource elsewhere.
    fn helm_install_button<'a>(&'a self, id: TabId, helm: &'a Helm) -> Element<'a, Message> {
        let t = self.theme();
        let why = if helm.helm.is_none() {
            Some("Installing a chart needs the helm command.")
        } else if helm.protect.read_only {
            Some(crate::protect::READ_ONLY)
        } else {
            None
        };
        let press = why.is_none().then(|| Message::Helm(id, Event::Install));
        let install = widget::labelled_button(t, Some(Icon::Plus), "Install a chart", Btn::Secondary, press);
        match why {
            Some(why) => plancia_ui::tip::tip(t, install, why),
            None => install,
        }
    }

    /// The error of a failed connection with a way to retry, or nothing.
    fn page_header_problem<'a>(&'a self, tab: &'a ClusterTab) -> iced::widget::Column<'a, Message> {
        let t = self.theme();
        let mut content = column![];
        if let plancia_core::ConnectionState::Failed { error } = &tab.state {
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
            content = content.push(widget::banner(t, Banner::Error, error.clone(), Some(retry)));
        }
        content
    }

    fn helm_panel<'a>(&'a self, id: TabId, helm: &'a Helm, panel: &'a Detail, width: f32) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, event);
        let tab = |label: &'static str, which: Tab| (label, panel.tab == which, send(Event::Show(which)));
        let tabs = detail::segmented(
            t,
            [
                tab("Summary", Tab::Summary),
                tab("Values", Tab::Values),
                tab("Manifest", Tab::Manifest),
                tab("History", Tab::History),
                tab("Resources", Tab::Resources),
            ],
        );
        // Pinned, the release stays at hand in the left menu.
        let pinned = self.release_pinned(id, &panel.namespace, &panel.name);
        let pin = plancia_core::Pin::release(&panel.namespace, &panel.name);
        let pin = self.pin_button(pinned, Message::Pins(id, crate::pins::Event::Set(vec![pin], !pinned)));
        let bar = row![tabs, Space::new().width(Length::Fill), pin].align_y(Alignment::Center).height(36);
        let mut head =
            column![bar].spacing(SPACE_2).padding(Padding { top: SPACE_3, bottom: 0.0, left: SPACE_4, right: SPACE_4 });
        if let Some(error) = &panel.error {
            head = head.push(widget::banner(t, Banner::Error, widget::sentence(error.clone()), None));
        }
        let newest = panel.history.first().map_or(panel.revision, |entry| entry.revision);
        if panel.revision != newest {
            let back =
                widget::text_button(t, "Show the current one", Btn::Secondary, Some(send(Event::Revision(newest))));
            let said = format!("This is revision {}, not the current one.", panel.revision);
            head = head.push(widget::banner(t, Banner::Info, said, Some(back)));
        }
        let code_of = |doc: &'a plancia_ui::code::CodeDoc| -> Element<'a, Message> {
            container(code::code_view(
                t,
                doc,
                "yaml",
                yaml_id(),
                panel.offset,
                move |action| send(Event::Code(action)),
                move |line| send(Event::Fold(line)),
                move |offset| send(Event::Scrolled(offset)),
                move |pixels| send(Event::Wheel(pixels)),
            ))
            .padding(SPACE_4)
            .height(Length::Fill)
            .into()
        };
        let content: Element<'a, Message> = match panel.tab {
            Tab::Values | Tab::Manifest if panel.release.is_none() => self.helm_reading(panel),
            Tab::Summary => self.helm_summary(id, helm, panel),
            Tab::Values => {
                let which = detail::segmented(
                    t,
                    [
                        ("Supplied", !panel.computed, send(Event::Computed(false))),
                        ("Computed", panel.computed, send(Event::Computed(true))),
                    ],
                );
                let copy = widget::icon_button(
                    t,
                    Icon::Copy,
                    "Copy the values",
                    Some(send(Event::Copy(panel.values.source()))),
                );
                let bar = row![which, Space::new().width(Length::Fill), copy]
                    .align_y(Alignment::Center)
                    .padding(Padding { top: SPACE_3, bottom: 0.0, left: SPACE_4, right: SPACE_4 });
                column![bar, code_of(&panel.values)].into()
            }
            Tab::Manifest => code_of(&panel.manifest),
            Tab::History => self.helm_history(id, helm, panel),
            Tab::Resources => self.helm_resources(id, panel, width),
        };
        let state =
            panel.history.iter().find(|entry| entry.revision == panel.revision).map(|entry| entry.status.clone());
        let meta = detail::meta_line(
            t,
            Icon::by_name("ship-wheel"),
            "Release",
            Some(panel.namespace.clone()),
            state.map(|status| (status_of(plancia_helm::status_level(&status)), status)),
        );
        detail::side_panel(t, panel.name.clone(), meta, width, send(Event::Close), column![head, content])
    }

    /// In place of a tab while its release is read: the spinner, for a
    /// big release that is decoded away from the window, or nothing
    /// where the panel already says why it cannot be shown.
    fn helm_reading<'a>(&'a self, panel: &'a Detail) -> Element<'a, Message> {
        let t = self.theme();
        let said: Element<'a, Message> = match (&panel.error, panel.reading) {
            (Some(_), _) => Space::new().into(),
            (None, true) => widget::loading(t, "Reading the release. A big one takes a moment."),
            (None, false) => widget::loading(t, "Reading the release."),
        };
        container(said).padding(SPACE_4).into()
    }

    fn helm_summary<'a>(&'a self, id: TabId, helm: &'a Helm, panel: &'a Detail) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, event);
        let Some(release) = &panel.release else { return self.helm_reading(panel) };
        let updated = release.updated.map(|at| format!("{} ago", age(self.now - at))).unwrap_or_default();
        let fact = |label: &'static str, value: String| {
            let shown: Element<'a, Message> = text(value).size(UI).color(t.color(T::Text)).into();
            (label.to_string(), shown, None)
        };
        let facts = detail::fields(
            t,
            [
                fact("Chart", format!("{} {}", release.chart, release.chart_version)),
                fact("App version", release.app_version.clone()),
                fact("Revision", format!("{} of {} kept", release.revision, panel.history.len())),
                fact("Deployed", updated),
                fact("Helm said", release.description.clone()),
            ],
        );
        // What changes the release goes through the helm command.
        let read_only = helm.protect.read_only;
        let can = helm.helm.is_some() && !helm.running && !read_only;
        let current = panel.history.first().is_none_or(|entry| entry.revision == panel.revision);
        let mut actions = row![
            widget::text_button(t, "Upgrade\u{2026}", Btn::Secondary, (can && current).then(|| send(Event::Upgrade))),
            widget::text_button(
                t,
                "Roll back to this revision",
                Btn::Secondary,
                (can && !current).then(|| send(Event::Rollback(panel.revision)))
            ),
            widget::text_button(t, "Uninstall\u{2026}", Btn::Danger, can.then(|| send(Event::Uninstall))),
        ]
        .spacing(SPACE_2);
        if helm.running {
            actions = actions.push(widget::muted(t, "helm is running..."));
        }
        let actions: Element<'a, Message> = match read_only {
            true => column![actions, self.read_only_note()].spacing(SPACE_2).into(),
            false => actions.into(),
        };
        let mut sections = vec![detail::section(t, "Release", facts), detail::section(t, "Actions", actions)];
        if helm.helm.is_none() {
            sections.push(widget::muted(t, "Install the helm command to roll back, upgrade or uninstall."));
        }
        if !release.hooks.is_empty() {
            sections.push(detail::section(t, "Hooks", self.hooks_list(&release.hooks, false, true)));
        }
        if !release.notes.trim().is_empty() {
            let notes = text(release.notes.trim().to_string()).size(MONO).font(font::MONO).color(t.color(T::Text));
            sections.push(detail::section(t, "Notes", notes));
        }
        detail::sections(t, sections)
    }

    fn helm_history<'a>(&'a self, id: TabId, helm: &'a Helm, panel: &'a Detail) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, event);
        let can = helm.helm.is_some() && !helm.running;
        let newest = panel.history.first().map_or(panel.revision, |entry| entry.revision);
        let mut rows = column![].spacing(SPACE_2);
        for entry in &panel.history {
            let shown = entry.revision == panel.revision;
            let when = entry.updated.map(|at| format!("{} ago", age(self.now - at))).unwrap_or_default();
            let state = status_of(plancia_helm::status_level(&entry.status));
            let title = row![
                text(format!("Revision {}", entry.revision)).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)),
                plancia_ui::status::status(t, state, entry.status.clone()),
                text(format!("chart {}", entry.chart_version)).size(UI_SMALL).color(t.color(T::TextSecondary)),
                Space::new().width(Length::Fill),
                text(when).size(UI_SMALL).color(t.color(T::TextSecondary)),
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center);
            let mut buttons = row![].spacing(SPACE_1);
            if !shown {
                buttons = buttons
                    .push(widget::text_button(t, "Show", Btn::Ghost, Some(send(Event::Revision(entry.revision)))))
                    .push(widget::text_button(
                        t,
                        "Compare with the one shown",
                        Btn::Ghost,
                        Some(send(Event::Compare(Some(entry.revision)))),
                    ));
            }
            if entry.revision != newest {
                buttons = buttons.push(widget::text_button(
                    t,
                    "Roll back to it",
                    Btn::Ghost,
                    can.then(|| send(Event::Rollback(entry.revision))),
                ));
            }
            let mut block = column![title].spacing(2);
            if !entry.description.is_empty() {
                block = block.push(text(entry.description.clone()).size(UI_SMALL).color(t.color(T::TextSecondary)));
            }
            if shown {
                block = block.push(widget::muted(t, "Shown in the other tabs."));
            }
            rows = rows.push(block.push(buttons)).push(widget::divider_h(t));
        }
        let mut body = column![rows].spacing(SPACE_4);
        if let Some((with, values, manifest)) = &panel.compared {
            let (old, new) = (panel.revision.min(*with), panel.revision.max(*with));
            let title = row![
                widget::heading(t, format!("Revision {old} to revision {new}")),
                Space::new().width(Length::Fill),
                widget::text_button(t, "Close the comparison", Btn::Ghost, Some(send(Event::Compare(None)))),
            ]
            .align_y(Alignment::Center);
            body = body
                .push(title)
                .push(detail::section(t, "Supplied values", self.diff_view(values)))
                .push(detail::section(t, "Manifest", self.diff_view(manifest)));
        }
        scrollable(container(body).padding(SPACE_4).width(Length::Fill))
            .direction(plancia_ui::scroll::vertical())
            .height(Length::Fill)
            .style(style::scroll(t))
            .into()
    }

    /// The lines of a comparison, in one frame: removed lines after a
    /// minus on the soft danger ground, added ones after a plus on the
    /// soft success ground, and a quiet band where lines that are the
    /// same on both sides were left out. The look of every diff.
    pub(crate) fn diff_view<'a>(&'a self, lines: &'a [DiffLine]) -> Element<'a, Message> {
        let t = self.theme();
        if lines.is_empty() {
            return widget::muted(t, "No difference.");
        }
        let line = |mark: &'static str, content: &'a str, ground: Option<T>| -> Element<'a, Message> {
            let shown = row![
                text(mark).size(MONO).font(font::MONO).color(t.color(T::TextSecondary)).width(14),
                text(content).size(MONO).font(font::MONO).color(t.color(T::Text)).wrapping(Wrapping::Glyph),
            ];
            container(shown)
                .width(Length::Fill)
                .padding(Padding::from([1.0, SPACE_2]))
                .style(move |_| container::Style {
                    background: ground.map(|token| t.color(token).into()),
                    ..container::Style::default()
                })
                .into()
        };
        let lines = column(lines.iter().map(|change| {
            match change {
                DiffLine::Same(content) => line(" ", content, None),
                DiffLine::Removed(content) => line("-", content, Some(T::DangerSoft)),
                DiffLine::Added(content) => line("+", content, Some(T::SuccessSoft)),
                // What was left out is said, not offered: nothing opens it.
                DiffLine::Skipped(count) => {
                    let said =
                        if *count == 1 { "1 line the same".to_string() } else { format!("{count} lines the same") };
                    container(text(said).size(UI_SMALL).color(t.color(T::TextMuted)))
                        .width(Length::Fill)
                        .height(CODE_LINE_HEIGHT)
                        .align_y(Alignment::Center)
                        .padding(Padding::from([0.0, SPACE_2 + 14.0]))
                        .style(move |_| container::Style {
                            background: Some(t.color(T::BgSubtle).into()),
                            ..container::Style::default()
                        })
                        .into()
                }
            }
        }));
        container(lines)
            .width(Length::Fill)
            .padding(BORDER_WIDTH)
            .style(move |_| container::Style {
                border: iced::Border { color: t.color(T::Border), width: BORDER_WIDTH, radius: RADIUS_SM.into() },
                ..container::Style::default()
            })
            .into()
    }

    /// What the release installed: the objects of its manifest as they
    /// are in the cluster right now. A line opens into what is under it,
    /// and a press on it leads to the list of its kind, on that object.
    fn helm_resources<'a>(&'a self, id: TabId, panel: &'a Detail, width: f32) -> Element<'a, Message> {
        let t = self.theme();
        if panel.release.is_none() {
            return self.helm_reading(panel);
        }
        if panel.resources.is_empty() {
            return container(widget::muted(t, "The manifest of this revision holds no objects."))
                .padding(SPACE_4)
                .into();
        }
        let Some(live) = &panel.live else {
            return self.helm_reading(panel);
        };
        // A narrow panel leaves the kind to the icon and its tooltip, and
        // the restarts to the lists; the OOM mark shows at any width.
        let tier = usize::from(width >= RESTARTS_COLUMN_FROM) + usize::from(width >= KIND_COLUMN_FROM);
        let columns: &'static [Column] = RESOURCE_COLUMNS[tier].get_or_init(|| resource_columns(tier));
        let table = Table::new(t, columns, live.len(), move |position| {
            let Some(line) = live.line(position) else { return Vec::new() };
            let icon = match line.container {
                Some(_) => Icon::by_name("container"),
                None => crate::icons::icon_of(&line.kind, line.custom),
            };
            let badge = match line.oom {
                0 => None,
                _ if line.single => Some(Cow::Borrowed("OOM")),
                count => Some(Cow::Owned(format!("{count} OOM"))),
            };
            let name = Cell::Tree(TreeCell {
                flag: None,
                depth: line.depth,
                toggle: line.toggle,
                icon,
                kind: Cow::Borrowed(line.kind.as_str()),
                label: Cow::Borrowed(line.name.as_str()),
                badge,
                status: None,
                note: false,
                aside: None,
            });
            let mut cells = vec![
                name,
                match &line.status {
                    Some((level, word)) => Cell::Status(status_of(*level), Cow::Borrowed(word.as_str())),
                    None => Cell::Secondary(Cow::Borrowed("Loading\u{2026}")),
                },
                line.ready.as_deref().map_or(Cell::Empty, |ready| Cell::Number(Cow::Borrowed(ready))),
            ];
            if tier >= 1 {
                cells.push(line.restarts.map_or(Cell::Empty, |count| Cell::Number(Cow::Owned(count.to_string()))));
            }
            if tier >= 2 {
                cells.push(Cell::Secondary(Cow::Borrowed(line.kind.as_str())));
            }
            cells
        })
        .offset(live.offset)
        // A narrow panel shows fewer columns: the arrow only where the
        // sorted one is among them.
        .sort(live.sort.filter(|sort| sort.column < columns.len()))
        .on_sort(move |column| Message::Helm(id, Event::SortResources(column)))
        .dimmed(move |position| live.line(position).is_some_and(|line| line.missing))
        .on_toggle(move |position| Message::Helm(id, Event::Toggle(position)))
        .on_scroll(move |offset, _| Message::Helm(id, Event::Listed(offset)))
        .on_select(move |position| match live.line(position) {
            Some(line) => {
                let (group, kind, key) = line.target.clone();
                Message::Reveal(id, group, kind, key)
            }
            None => Message::Helm(id, Event::Listed(live.offset)),
        })
        .view();
        let note = widget::muted(t, "Live from the cluster. A row opens the list of its kind on that object.");
        column![
            container(note).padding(Padding { top: SPACE_3, bottom: SPACE_2, left: SPACE_4, right: SPACE_4 }),
            table
        ]
        .height(Length::Fill)
        .into()
    }

    /// The question the Helm section asks before a change, as a layer
    /// over the window.
    pub(crate) fn helm_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Helm(id, event);
        let ring = |position| self.dialog_ring(position).then_some(position);
        Some(match tab.helm.as_ref()?.ask.as_ref()? {
            Ask::Confirm { ask, .. } => plancia_ui::confirm::confirm_typed(
                t,
                ask,
                ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                send(Event::Cancel),
                send(Event::Confirm),
                self.typed_name(tab),
            ),
            Ask::Small(small) => {
                let (title, sentence, action) = small.words();
                plancia_ui::confirm::question(
                    t,
                    title,
                    sentence,
                    action,
                    true,
                    ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                    send(Event::Cancel),
                    send(Event::Confirm),
                )
            }
            Ask::Deploy(ask) => plancia_ui::confirm::confirm(
                t,
                ask,
                ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                send(Event::Cancel),
                send(Event::Confirm),
            ),
        })
    }
}

/// The panel widths from which the Resources tab has room for the
/// restarts, and for the kind in words.
const RESTARTS_COLUMN_FROM: f32 = 560.0;
const KIND_COLUMN_FROM: f32 = 700.0;

/// The columns of the Resources tab of a release: tier 0 for a narrow
/// panel, 1 with the restarts, 2 with the kind too.
pub(crate) fn resource_columns(tier: usize) -> Vec<Column> {
    let mut columns = vec![
        Column::new("Name", ColumnWidth::Fill(2)).at_least(190.0),
        Column::new("Status", ColumnWidth::Fill(1)).at_least(120.0),
        Column::new("Ready", ColumnWidth::Fixed(52.0)).right(),
    ];
    if tier >= 1 {
        columns.push(Column::new("Restarts", ColumnWidth::Fixed(72.0)).right());
    }
    if tier >= 2 {
        columns.push(Column::new("Kind", ColumnWidth::Fixed(132.0)));
    }
    columns
}

static RESOURCE_COLUMNS: [std::sync::OnceLock<Vec<Column>>; 3] =
    [std::sync::OnceLock::new(), std::sync::OnceLock::new(), std::sync::OnceLock::new()];

/// The columns of the release list, made once.
static COLUMNS: std::sync::OnceLock<Vec<Column>> = std::sync::OnceLock::new();
