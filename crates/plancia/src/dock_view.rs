//! The dock on screen: the strip of tabs with its controls, and the shell
//! or the log of the tab in front. Drawn with `plancia_ui::dock` and the
//! tab strip of `plancia_ui::widget`; this file only decides what goes in
//! them.

use iced::widget::{Space, column, container, responsive, row, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_ui::dock::Mode;
use plancia_ui::space::*;
use plancia_ui::style::{Banner, Btn};
use plancia_ui::typography::*;
use plancia_ui::widget::{self, Tab};
use plancia_ui::{ColorToken as T, Icon, input};

use crate::app::{App, ClusterTab, Message, TabId};
use crate::browser::logs::Logs;
use crate::dock::{Content, DockId, Event};
use crate::keys;

/// The widget id of the search field of the log on screen.
pub const LOG_SEARCH_ID: &str = "log-search";

/// The key of a tab of the dock in the ids of its widgets
/// (`plancia_ui::widget::tab_id`, `tab_close_id`), for tests.
pub fn tab_key(id: DockId) -> String {
    format!("dock:{id}")
}

impl App {
    /// `page` with the dock of the cluster under it, when it has tabs.
    /// The page is built by `page` for the room it gets.
    pub(crate) fn with_dock<'a>(
        &'a self,
        tab: &'a ClusterTab,
        page: impl Fn() -> Element<'a, Message> + 'a,
    ) -> Element<'a, Message> {
        if tab.dock.is_empty() {
            return page();
        }
        let t = self.theme();
        let id = tab.id;
        responsive(move |size| {
            let mode = tab.dock.mode;
            // A maximised dock shows no page: none is built.
            let above: Element<'a, Message> = if mode == Mode::Maximised { Space::new().into() } else { page() };
            let content: Element<'a, Message> =
                if mode == Mode::Collapsed { Space::new().into() } else { self.dock_content(tab) };
            plancia_ui::dock::dock(
                t,
                &self.dock,
                mode,
                size.height,
                move |event| Message::Dock(id, Event::Edge(event)),
                above,
                self.dock_strip(tab),
                content,
            )
        })
        .into()
    }

    /// The strip: a tab for each shell and log, then collapse and maximise.
    /// A press anywhere in the dock gives it the keyboard focus the regions
    /// share, also a press a terminal keeps to itself.
    fn dock_strip<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let ring = self.shows_ring(keys::DOCK);
        let tabs = tab.dock.tabs.iter().map(|open| {
            let active = tab.dock.active == Some(open.id);
            let icon = if open.is_shell() { Icon::Terminal } else { Icon::ScrollText };
            Tab::new(open.title.clone(), active, Message::Dock(id, Event::Select(open.id)))
                .key(tab_key(open.id))
                .icon(Some(icon))
                .focused(active && ring)
                .on_close(Some(Message::Dock(id, Event::Close(open.id))))
        });
        let controls = plancia_ui::dock::controls(t, tab.dock.mode, move |mode| Message::Dock(id, Event::Mode(mode)));
        plancia_ui::dock::pressed(widget::tab_bar(t, tabs, Some(controls)), Message::Dock(id, Event::Pressed))
    }

    /// What the tab in front holds.
    fn dock_content<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let Some(open) = tab.dock.active_tab() else { return Space::new().into() };
        let dock = open.id;
        let content: Element<'a, Message> = match &open.content {
            Content::Logs(logs) => self.dock_logs(id, dock, logs),
            Content::Shell { pod, container: name, terminal } => {
                let place = match &pod.namespace {
                    Some(namespace) => format!("A shell in container {name} of pod {} in {namespace}.", pod.name),
                    None => format!("A shell in container {name} of pod {}.", pod.name),
                };
                let mut head = row![widget::muted(t, place), Space::new().width(Length::Fill)]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center)
                    .height(CONTROL_HEIGHT);
                if terminal.as_ref().is_none_or(|terminal| terminal.ended) {
                    if terminal.is_some() {
                        head = head.push(widget::muted(t, "The shell ended."));
                    }
                    head = head.push(widget::text_button(
                        t,
                        "Open again",
                        Btn::Secondary,
                        Some(Message::Dock(id, Event::Reopen(dock))),
                    ));
                }
                let body: Element<'a, Message> = match terminal {
                    Some(terminal) => {
                        iced_term::TerminalView::show(&terminal.term).map(move |event| Message::Term(id, event))
                    }
                    None => widget::muted(t, "The terminal could not be started."),
                };
                column![head, container(body).height(Length::Fill).width(Length::Fill)]
                    .spacing(SPACE_2)
                    .padding(Padding { top: SPACE_2, bottom: SPACE_3, left: SPACE_4, right: SPACE_4 })
                    .height(Length::Fill)
                    .into()
            }
        };
        plancia_ui::dock::pressed(content, Message::Dock(id, Event::Pressed))
    }

    /// A log: its controls in one line, what is being read, then the lines.
    fn dock_logs<'a>(&'a self, id: TabId, dock: DockId, logs: &'a Logs) -> Element<'a, Message> {
        use crate::browser::logs::Event as Log;
        let t = self.theme();
        let log = move |event| Message::Dock(id, Event::Logs(dock, event));
        let search = input::filter(t, "Search the log", &logs.search, Some(LOG_SEARCH_ID), None, move |value| {
            log(Log::Search(value))
        });
        let from = match logs.sources.as_slice() {
            [only] => only.container.clone(),
            several => format!("{} containers", several.len()),
        };
        let lines = if logs.len() == logs.total() {
            format!("{} lines", logs.total())
        } else {
            format!("{} of {} lines", logs.len(), logs.total())
        };
        let state = match (logs.previous, logs.ended) {
            (true, _) => "the previous run",
            (false, true) => "ended",
            (false, false) => "live",
        };
        let said = text(format!("{from}, {state} \u{b7} {lines}"))
            .size(UI_SMALL)
            .color(t.color(T::TextSecondary))
            .wrapping(iced::widget::text::Wrapping::None);
        let toggle = |label: &'static str, on: bool, event: Log| {
            widget::text_button(t, label, if on { Btn::Secondary } else { Btn::Ghost }, Some(log(event)))
        };
        let controls = row![
            container(search).width(260),
            said,
            Space::new().width(Length::Fill),
            toggle("Follow", logs.follow, Log::Follow(!logs.follow)),
            toggle("Previous", logs.previous, Log::Previous(!logs.previous)),
            toggle("Times", logs.timestamps, Log::Timestamps(!logs.timestamps)),
            toggle("Wrap", logs.wrap, Log::Wrap(!logs.wrap)),
            widget::icon_button(t, Icon::Copy, "Copy the lines shown", Some(log(Log::Copy))),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
        let mut head = column![controls].spacing(SPACE_2);
        if logs.left_out > 0 {
            let note = format!("{} more containers are not read: open one of the pods for its own.", logs.left_out);
            head = head.push(widget::muted(t, note));
        }
        if let Some(error) = logs.failures.first() {
            head = head.push(widget::banner(t, Banner::Error, widget::sentence(error.clone()), None));
        }
        let view = plancia_ui::log::log_view(
            t,
            logs.len(),
            move |position| logs.shown(position).expect("a line in view"),
            logs.longest,
            logs.wrap,
            logs.offset,
            crate::app::log_id(),
            move |scrolled| log(Log::Scrolled(scrolled)),
            // The text is selected with the pointer; the log keeps what is selected.
            Some(plancia_ui::log::Selecting {
                range: Box::new(move |position| logs.selected_in(position)),
                dragging: logs.dragging,
                on_pick: Box::new(move |pick| log(Log::Pick(pick))),
                on_release: log(Log::Release),
                sideways: logs.sideways,
                reach: logs.reach(),
                scrolling: logs.scrolling,
                on_scrolling: Box::new(move |speed| log(Log::Edge(speed))),
            }),
        );
        column![head, view]
            .spacing(SPACE_2)
            .padding(Padding { top: SPACE_2, bottom: SPACE_3, left: SPACE_4, right: SPACE_4 })
            .height(Length::Fill)
            .into()
    }
}
