//! The Traffic paths view of a cluster: a tree of every Ingress and
//! route, the Services its rules send to and the pods behind them, with
//! what is broken flagged on its line and on the entry point above it.
//! Also what the side panel of a Service, an Ingress or a route says
//! about traffic. Everything is drawn with `plancia-ui` widgets.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Element, Length, Padding, Task};
use plancia_core::traffic::Target;
use plancia_ui::space::*;
use plancia_ui::style::{self, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Table, TreeCell};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, detail, empty, font, input, widget};

use crate::app::{App, ClusterTab, Message, TabId};
use crate::browser_view::status_of;
use crate::icons::{icon_of, section_icon};
use crate::section::Section;
use crate::traffic::{Event, Line, Panel, Traffic, What};

pub(crate) fn columns() -> Vec<Column> {
    vec![
        // The name, its kind after it and, on a closed entry point,
        // the badge of what is wrong behind it.
        Column::new("Name", ColumnWidth::Fill(4)).at_least(280.0),
        // Room for a problem with its reason; what is cut is whole in
        // the cell's tooltip.
        Column::new("Status", ColumnWidth::Fixed(272.0)),
        // The host takes what is free.
        Column::new("Host", ColumnWidth::Fill(6)).at_least(140.0),
        Column::new("Path", ColumnWidth::Fill(2)).at_least(70.0),
        Column::new("Port", ColumnWidth::Fixed(96.0)),
        Column::new("Namespace", ColumnWidth::Fill(2)).at_least(80.0),
        // The Gateway and listener of a route, the class of an Ingress,
        // the type of a Service, the address of a pod.
        Column::new("Detail", ColumnWidth::Fill(3)).at_least(100.0),
    ]
}

/// The id of the scrolling body of the tree of traffic paths.
pub const TRAFFIC_ID: &str = "traffic-paths";
/// The id of its filter field.
pub const TRAFFIC_FILTER_ID: &str = "traffic-filter";

/// The width of the filter field of the view.
const FILTER_WIDTH: f32 = 240.0;

fn line_icon(line: &Line) -> (Option<Icon>, Cow<'_, str>) {
    match &line.what {
        // The kinds of route and whatever else a rule may name are
        // custom resources; an Ingress and a Service are not.
        What::Kind(kind) => (icon_of(kind, !matches!(kind.as_str(), "Ingress" | "Service")), Cow::Borrowed(kind)),
        What::Pod => (icon_of("Pod", false), Cow::Borrowed("Pod")),
        What::Plain => (None, Cow::Borrowed("")),
    }
}

pub(crate) fn cells(line: &Line) -> Vec<Cell<'_>> {
    let (icon, kind) = line_icon(line);
    let name = Cell::Tree(TreeCell {
        depth: line.depth,
        toggle: line.toggle,
        icon,
        kind,
        label: Cow::Borrowed(line.name.as_str()),
        badge: None,
        // In the place of the OOM count of the other trees: the roll-up
        // on a closed entry point.
        flag: line.flag.as_deref().map(Cow::Borrowed),
        status: None,
        // A rule that sends nowhere says so in muted words.
        note: line.what == What::Plain && line.target.is_none() && line.depth == 1,
        // Entry points are of several kinds: each says its own after its
        // name, as a line of another tree says its namespace.
        aside: match (&line.what, line.depth) {
            (What::Kind(kind), 0) => Some((Cow::Borrowed(kind.as_str()), Cow::Owned(format!("Kind: {kind}")))),
            _ => None,
        },
    });
    let plain = |value: &'_ str| -> Cell<'_> {
        if value.is_empty() { Cell::Empty } else { Cell::Text(Cow::Owned(value.to_string())) }
    };
    let quiet = |value: &'_ str| -> Cell<'_> {
        if value.is_empty() { Cell::Empty } else { Cell::Secondary(Cow::Owned(value.to_string())) }
    };
    vec![
        name,
        match &line.status {
            Some((level, word)) => Cell::Status(status_of(*level), Cow::Borrowed(word.as_str())),
            None => Cell::Secondary(Cow::Borrowed("Loading\u{2026}")),
        },
        plain(&line.host),
        if line.path.is_empty() { Cell::Empty } else { Cell::Mono(Cow::Borrowed(line.path.as_str())) },
        if line.port.is_empty() { Cell::Empty } else { Cell::Mono(Cow::Borrowed(line.port.as_str())) },
        quiet(&line.namespace),
        quiet(&line.detail),
    ]
}

impl App {
    /// The page of the Traffic paths view.
    pub(crate) fn traffic_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let title = Section::TrafficPaths.label();
        let Some(model) = &tab.traffic else {
            let said: Element<'a, Message> = match (&tab.state, &tab.browser.api) {
                (_, crate::browser::Api::Loading) => widget::loading(t, "Asking the cluster which kinds it serves."),
                (plancia_core::ConnectionState::Connecting, _) => widget::muted(t, "Waiting for the connection..."),
                _ => widget::muted(t, "Not connected."),
            };
            return container(self.page_header(tab, title).push(said)).padding(SPACE_5).into();
        };
        let send = move |event| Message::Traffic(id, event);
        // What the figure counts is said: paths.
        let count = match (model.shown(), model.total, model.hidden()) {
            (_, 0, _) => String::new(),
            (_, 1, 0) => "1 path".to_string(),
            (shown, total, 0) if shown == total => format!("{total} paths"),
            (shown, total, 0) => format!("{shown} of {total} paths"),
            // Only problems is on: how many paths it hides.
            (shown, total, hidden) => format!("{shown} of {total} paths \u{b7} {hidden} hidden"),
        };
        // A neutral control: the checkbox with its words.
        let toggle = widget::checkbox(
            t,
            "Only problems",
            model.only_problems,
            Some(send(Event::OnlyProblems(!model.only_problems))),
        );
        let search = input::filter(t, "Filter the paths", &model.filter, Some(TRAFFIC_FILTER_ID), None, move |value| {
            send(Event::Filter(value))
        });
        let header = column![
            row![
                widget::title(t, title),
                text(count).size(MONO).font(font::MONO).color(t.color(T::TextMuted)).wrapping(Wrapping::None),
                Space::new().width(Length::Fill),
                toggle,
                container(search).width(FILTER_WIDTH),
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center)
            .height(CONTROL_HEIGHT),
            Space::new().height(SPACE_3),
            widget::divider_h(t),
        ];
        let mut area = column![].spacing(SPACE_3);
        if let plancia_core::ConnectionState::Failed { error } = &tab.state {
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
            area = area.push(widget::banner(t, style::Banner::Error, error.clone(), Some(retry)));
        }
        area = area.push(header);
        // What could not be read is said: a path may then look unfinished.
        for (kind, error) in model.failures() {
            let said = format!("{} could not be read: {error}", crate::section::kind_label(kind));
            area = area.push(widget::banner(t, style::Banner::Warning, widget::sentence(said), None));
        }
        let body: Element<'a, Message> = if model.len() == 0 {
            self.traffic_empty(model)
        } else {
            let grid = self.grids.get(crate::grid::GridId::Traffic);
            let selected = model.selected_position();
            let ring = self.shows_ring(crate::keys::TABLE);
            let rows = Table::new(t, grid.columns(), model.len(), move |position| {
                model.line(position).map(cells).unwrap_or_default()
            });
            grid.on(rows)
                .offset(model.offset)
                .selected(selected)
                .focused(ring)
                .ring(selected.filter(|_| ring))
                .id(TRAFFIC_ID)
                .sort(model.sort)
                .on_sort(move |column| send(Event::Sort(column)))
                .on_toggle(move |position| send(Event::Toggle(position)))
                .on_scroll(move |offset, _| send(Event::Scrolled(offset)))
                .on_select(move |position| send(Event::Press(position)))
                .view()
        };
        container(area.push(body).width(Length::Fill).height(Length::Fill))
            .padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_5, right: SPACE_5 })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// What the view says while it has no lines.
    fn traffic_empty<'a>(&'a self, model: &'a Traffic) -> Element<'a, Message> {
        let t = self.theme();
        let icon = section_icon(Section::TrafficPaths).unwrap_or(Icon::Info);
        if model.loading() {
            return widget::loading(t, "Reading the Ingresses and the routes.");
        }
        match (model.total, model.only_problems) {
            (0, _) => empty::empty(
                t,
                icon,
                "No entry points",
                "No Ingress and no Gateway API route in the namespaces chosen. Traffic reaches a cluster through \
                 one of them.",
                None,
            ),
            (_, true) if model.problems == 0 => empty::empty(
                t,
                icon,
                "No problems",
                "Every Ingress and route here sends to Services that exist and have endpoints ready.",
                None,
            ),
            _ => empty::empty(t, icon, "Nothing matches", "No path matches the filter.", None),
        }
    }

    /// Keys while the tree of traffic paths has focus: Up, Down, Home
    /// and End move the selection, Right and Left open and close the
    /// selected line, Space does either, Enter opens its object.
    pub(crate) fn key_in_traffic(&mut self, key: &iced::keyboard::Key) -> Task<Message> {
        use iced::keyboard::Key;
        use iced::keyboard::key::Named;
        let Some(tab) = self.active_tab() else { return Task::none() };
        let id = tab.id;
        let selected = tab.traffic.as_ref().and_then(Traffic::selected_position);
        let event = match (key.as_ref(), selected) {
            (Key::Named(Named::ArrowDown), _) => Event::Step(1),
            (Key::Named(Named::ArrowUp), _) => Event::Step(-1),
            (Key::Named(Named::Home), _) => Event::Step(i32::MIN / 2),
            (Key::Named(Named::End), _) => Event::Step(i32::MAX / 2),
            (Key::Named(Named::ArrowRight), Some(_)) => Event::Fold(true),
            (Key::Named(Named::ArrowLeft), Some(_)) => Event::Fold(false),
            (Key::Named(Named::Space), Some(position)) => Event::Toggle(position),
            (Key::Named(Named::Enter), Some(_)) => Event::Enter,
            _ => return Task::none(),
        };
        self.shell.focus.used_keyboard();
        self.update(Message::Traffic(id, event))
    }

    /// The section of the side panel about traffic, with its title: for
    /// a Service who sends to it, for an Ingress or a route what it
    /// sends to and how that stands.
    pub(crate) fn detail_traffic<'a>(
        &'a self,
        id: TabId,
        panel: &'a Panel,
        room: f32,
    ) -> (&'static str, Element<'a, Message>) {
        let t = self.theme();
        let mut body = column![].spacing(SPACE_3).width(Length::Fill);
        let open = |group: &str, kind: &str, key: &plancia_core::ObjKey| {
            Some(Message::OpenObject(id, group.to_string(), kind.to_string(), key.clone()))
        };
        if panel.is_service() {
            let lines = panel.reached_by.iter().map(|reach| detail::Link {
                icon: icon_of(&reach.kind, reach.kind != "Ingress"),
                kind: reach.kind.clone(),
                name: format!("{} \u{b7} {}{}", reach.key.name, if reach.tls { "https://" } else { "" }, reach.rule),
                place: reach.key.namespace.clone(),
                on_press: open(reach.group, &reach.kind, &reach.key),
            });
            if !panel.reached_by.is_empty() {
                body = body.push(detail::links(t, "Ingresses and routes", lines, room));
            } else if !panel.loading() {
                body = body.push(widget::muted(t, "No Ingress and no route sends to this Service."));
            }
        } else if let Some(entry) = &panel.path {
            let via = entry.via();
            if !via.is_empty() {
                let through = if entry.tls { format!("{via} \u{b7} TLS") } else { via };
                body = body.push(text(through).size(UI).color(t.color(T::TextSecondary)));
            }
            if entry.backends.is_empty() {
                body = body.push(widget::muted(t, "It has no rule that sends anywhere."));
            }
            // The rules that share a host and a path stand under it.
            let mut start = 0;
            while start < entry.backends.len() {
                let first = &entry.backends[start];
                let same =
                    |other: &&plancia_core::traffic::Backend| other.host == first.host && other.path == first.path;
                let end = start + entry.backends[start..].iter().take_while(same).count();
                let scheme = if first.tls { "https://" } else { "" };
                let caption = match first.path.as_str() {
                    path if path.starts_with('/') => format!("{scheme}{}{path}", first.host),
                    "" => format!("{scheme}{}", first.host),
                    path => format!("{scheme}{} \u{b7} {path}", first.host),
                };
                let lines = entry.backends[start..end].iter().map(|backend| {
                    let state = backend.state.as_ref().map(|(_, word)| word.as_str()).unwrap_or("Loading\u{2026}");
                    let port = if backend.port.is_empty() { String::new() } else { format!(":{}", backend.port) };
                    let (icon, kind, name, on_press) = match &backend.target {
                        Target::Service(key) => {
                            (icon_of("Service", false), "Service", key.name.clone(), open("", "Service", key))
                        }
                        Target::Other { group, kind, key } => {
                            (icon_of(kind, true), kind.as_str(), key.name.clone(), open(group, kind, key))
                        }
                        Target::Nothing(word) => (None, "", (*word).to_string(), None),
                    };
                    detail::Link {
                        icon,
                        kind: kind.to_string(),
                        name: format!("{name}{port}"),
                        // How it stands, where a namespace would be.
                        place: Some(state.to_string()),
                        on_press,
                    }
                });
                body = body.push(detail::links(t, caption, lines, room));
                // And in a sentence, what is wrong behind this rule.
                for problem in entry.backends[start..end].iter().flat_map(|backend| &backend.problems) {
                    body = body.push(widget::muted(t, problem.explanation()));
                }
                start = end;
            }
        }
        for (kind, error) in panel.failures() {
            let said = format!("{} could not be read: {error}", crate::section::kind_label(kind));
            body = body.push(widget::muted(t, widget::sentence(said)));
        }
        if panel.loading() {
            body = body.push(widget::muted(t, "Looking for more..."));
        }
        (if panel.is_service() { "Reached by" } else { "Traffic path" }, body.into())
    }
}
