//! The dock on screen: the strip of tabs with its controls, and the shell
//! or the log of the tab in front. Drawn with `plancia_ui::dock` and the
//! tab strip of `plancia_ui::widget`; this file only decides what goes in
//! them.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, responsive, row, scrollable, stack, text, text_input};
use iced::{Alignment, Border, Element, Length, Padding};
use plancia_ui::dock::Mode;
use plancia_ui::menu::{self, MenuItem};
use plancia_ui::space::*;
use plancia_ui::style::{Banner, Btn};
use plancia_ui::typography::*;
use plancia_ui::widget::{self, Tab};
use plancia_ui::{ColorToken as T, Icon, Theme, font, input, style};

use crate::app::{App, ClusterTab, Message, TabId};
use crate::browser::logs::{Event as Log, HighlightEdit, Logs, Panel};
use crate::dock::{Content, DockId, Event};
use crate::keys;

/// The widget id of the search field of the log on screen.
pub const LOG_SEARCH_ID: &str = "log-search";
/// The widget ids of the fields of the column beside the log on screen:
/// the start and the end of a range, the name of a search to save. The
/// pattern of a highlight is [`highlight_id`].
pub const LOG_FROM_ID: &str = "log-range-from";
pub const LOG_TO_ID: &str = "log-range-to";
pub const LOG_SEARCH_NAME_ID: &str = "log-search-name";

/// The widget id of the pattern field of the highlight at this place.
pub fn highlight_id(at: usize) -> String {
    format!("log-highlight:{at}")
}

/// The width of the column beside the lines of a log.
const PANEL_WIDTH: f32 = 300.0;
/// The room the controls of a log take in one line beside the search
/// field, and how narrow and how wide that field is. In a dock too
/// narrow for the field at its narrowest, the controls go on to a
/// second line.
const CONTROLS_WIDTH: f32 = 730.0;
const SEARCH_MIN_WIDTH: f32 = 160.0;
const SEARCH_WIDTH: f32 = 260.0;
/// The most fields listed in the column, the most values under a field
/// and the most characters of a value on its button.
const FIELDS_LISTED: usize = 60;
const VALUES_LISTED: usize = 8;
const VALUE_LETTERS: usize = 30;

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
                if mode == Mode::Collapsed { Space::new().into() } else { self.dock_content(tab, size.width) };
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
            let icon = match &open.content {
                Content::Shell { .. } => Icon::Terminal,
                Content::NodeShell { .. } => Icon::Server,
                Content::Logs(_) => Icon::ScrollText,
                Content::Files(_) => crate::files_view::tab_icon(),
                Content::Create => Icon::Plus,
            };
            Tab::new(open.title.clone(), active, Message::Dock(id, Event::Select(open.id)))
                .key(tab_key(open.id))
                .icon(Some(icon))
                .focused(active && ring)
                .on_close(Some(Message::Dock(id, Event::Close(open.id))))
        });
        let controls = plancia_ui::dock::controls(t, tab.dock.mode, move |mode| Message::Dock(id, Event::Mode(mode)));
        plancia_ui::dock::pressed(widget::tab_bar(t, tabs, Some(controls)), Message::Dock(id, Event::Pressed))
    }

    /// What the tab in front holds, in a dock `width` wide.
    fn dock_content<'a>(&'a self, tab: &'a ClusterTab, width: f32) -> Element<'a, Message> {
        let id = tab.id;
        let Some(open) = tab.dock.active_tab() else { return Space::new().into() };
        let dock = open.id;
        let content: Element<'a, Message> = match &open.content {
            Content::Logs(logs) => self.dock_logs(id, dock, logs, width),
            Content::Create => self.create_panel(tab, width),
            Content::Shell { pod, container: name, terminal } => {
                let place = match &pod.namespace {
                    Some(namespace) => format!("A shell in container {name} of pod {} in {namespace}.", pod.name),
                    None => format!("A shell in container {name} of pod {}.", pod.name),
                };
                self.dock_shell(id, dock, place, terminal.as_deref())
            }
            Content::NodeShell { node, terminal } => {
                let place = format!("A root shell on node {node}, through a pod that is deleted when the shell ends.");
                self.dock_shell(id, dock, place, terminal.as_deref())
            }
            Content::Files(files) => self.dock_files(id, dock, files, tab.browser.protect.read_only, width),
        };
        plancia_ui::dock::pressed(content, Message::Dock(id, Event::Pressed))
    }

    /// A shell: where it is, its terminal, and a way to open it again
    /// once it ended.
    fn dock_shell<'a>(
        &'a self,
        id: TabId,
        dock: DockId,
        place: String,
        terminal: Option<&'a crate::dock::Terminal>,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let mut head = row![widget::muted(t, place), Space::new().width(Length::Fill)]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .height(CONTROL_HEIGHT);
        if terminal.is_none_or(|terminal| terminal.ended) {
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
        // While its menu is open the terminal takes no keys: the arrows
        // and Enter are the menu's.
        let menu_open = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .is_some_and(|tab| tab.dock.menu.as_ref().is_some_and(|menu| menu.tab == dock));
        let body: Element<'a, Message> = match terminal {
            Some(terminal) => {
                iced_term::TerminalView::show_with(&terminal.term, menu_open).map(move |event| Message::Term(id, event))
            }
            None => widget::muted(t, "The terminal could not be started."),
        };
        let body = self.under_text_menu(id, dock, body);
        column![head, container(body).height(Length::Fill).width(Length::Fill)]
            .spacing(SPACE_2)
            .padding(Padding { top: SPACE_2, bottom: SPACE_3, left: SPACE_4, right: SPACE_4 })
            .height(Length::Fill)
            .into()
    }

    /// `body`, the terminal of a shell or the lines of a log, with the
    /// context menu of its tab over it while that is open: where the
    /// pointer was, kept inside the body.
    fn under_text_menu<'a>(&'a self, id: TabId, dock: DockId, body: Element<'a, Message>) -> Element<'a, Message> {
        let t = self.theme();
        let menu = self.tabs.iter().find(|tab| tab.id == id).and_then(|tab| {
            let menu = tab.dock.menu.as_ref().filter(|menu| menu.tab == dock)?;
            Some((menu.at, menu.highlighted, tab.dock.menu_items()))
        });
        let Some((at, highlighted, items)) = menu else { return body };
        let items: Vec<MenuItem<Message>> = items
            .into_iter()
            .map(|item| item.with_message(|command| Message::Dock(id, Event::Run(dock, command))))
            .collect();
        let close = Message::Dock(id, Event::CloseMenu);
        let layer = responsive(move |area| {
            let size = iced::Size::new(MENU_WIDTH, menu::height(&items));
            let place = menu::place(at, size, area);
            menu::at(place, menu::menu(t, items.clone(), highlighted), close.clone())
        });
        // The layer has the whole room of the body, whatever is in it.
        stack![container(body).width(Length::Fill).height(Length::Fill), layer].into()
    }

    /// A log: its controls, what is wrong if something is, the lines with
    /// the column beside them when one is open, and a line that says
    /// what is read and what of it shows.
    fn dock_logs<'a>(&'a self, id: TabId, dock: DockId, logs: &'a Logs, width: f32) -> Element<'a, Message> {
        let t = self.theme();
        let log = move |event| Message::Dock(id, Event::Logs(dock, event));
        let marker = &self.log_marker;
        let view = plancia_ui::log::log_view(
            t,
            logs.len(),
            move |position| logs.shown(position, marker).expect("a line in view"),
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
                // The right button: the menu of the log, at the pointer.
                on_context: Some(Box::new(move |at| Message::Dock(id, Event::Menu(dock, at, false)))),
            }),
        );
        let view = self.under_text_menu(id, dock, view);
        let lines: Element<'a, Message> = match logs.panel {
            Some(panel) => row![view, self.log_panel(id, dock, logs, panel)].spacing(SPACE_2).into(),
            None => view,
        };
        let mut head = column![log_controls(t, logs, width - 2.0 * SPACE_4, log)].spacing(SPACE_2);
        if let Some(error) = &logs.search_error {
            head = head.push(text(error.clone()).size(UI_SMALL).color(t.color(T::DangerText)));
        }
        if logs.left_out > 0 {
            let note = format!("{} more containers are not read: open one of the pods for its own.", logs.left_out);
            head = head.push(widget::muted(t, note));
        }
        if let Some(error) = logs.failures.first() {
            head = head.push(widget::banner(t, Banner::Error, widget::sentence(error.clone()), None));
        }
        let said = text(log_status(logs))
            .size(UI_SMALL)
            .color(t.color(T::TextSecondary))
            .wrapping(Wrapping::None)
            .height(CODE_LINE_HEIGHT);
        column![head, container(lines).height(Length::Fill), said]
            .spacing(SPACE_1)
            .padding(Padding { top: SPACE_2, bottom: SPACE_1, left: SPACE_4, right: SPACE_4 })
            .height(Length::Fill)
            .into()
    }

    /// The column beside the lines of a log: its title, a button that
    /// closes it, and what it is about, which scrolls.
    fn log_panel<'a>(&'a self, id: TabId, dock: DockId, logs: &'a Logs, panel: Panel) -> Element<'a, Message> {
        let t = self.theme();
        let log = move |event| Message::Dock(id, Event::Logs(dock, event));
        let title = row![
            text(panel.title()).size(UI).font(font::UI_SEMIBOLD).color(t.color(T::Text)).width(Length::Fill),
            widget::icon_button(t, Icon::Close, "Close", Some(log(Log::ClosePanel))),
        ]
        .align_y(Alignment::Center);
        let body = match panel {
            Panel::Range => range_panel(t, logs, log),
            Panel::Fields => fields_panel(t, logs, log),
            Panel::Highlights => highlights_panel(t, &self.settings.log_highlights, log),
            Panel::Searches => searches_panel(t, logs, &self.settings.log_searches, log),
        };
        let body = scrollable(container(body).padding(Padding { right: SPACE_3, ..Padding::ZERO }))
            .direction(plancia_ui::scroll::vertical())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::scroll(t));
        container(column![title, body].spacing(SPACE_2))
            .padding(Padding { top: SPACE_1, bottom: SPACE_2, left: SPACE_3, right: SPACE_1 })
            .width(PANEL_WIDTH)
            .height(Length::Fill)
            .style(style::card(t))
            .into()
    }
}

/// What a log reads and what of it shows, in a line under it: "main,
/// live · 120 of 500 lines · Last 15 minutes · JSON · 2 field filters".
pub fn log_status(logs: &Logs) -> String {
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
    let mut said = format!("{from}, {state} \u{b7} {lines} \u{b7} {}", logs.range.label(&logs.zone));
    if logs.json {
        said.push_str(" \u{b7} JSON");
        match logs.filters.len() {
            0 => {}
            1 => said.push_str(" \u{b7} 1 field filter"),
            several => said.push_str(&format!(" \u{b7} {several} field filters")),
        }
    }
    said
}

/// The controls of a log: the search, the columns that open beside the
/// lines, how the lines are read and shown, and what is done with them.
/// In a view too narrow for one line they go on to a second.
fn log_controls<'a>(
    t: &'a Theme,
    logs: &'a Logs,
    width: f32,
    log: impl Fn(Log) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let search = input::filter(t, "Search the log", &logs.search, Some(LOG_SEARCH_ID), None, move |value| {
        log(Log::Search(value))
    });
    let toggle = |label: &'static str, on: bool, event: Log| {
        widget::text_button(t, label, if on { Btn::Secondary } else { Btn::Ghost }, Some(log(event)))
    };
    let opens = |label: &'static str, panel: Panel| toggle(label, logs.panel == Some(panel), Log::Panel(panel));
    let columns = [
        opens("Searches", Panel::Searches),
        opens("Range", Panel::Range),
        toggle("JSON", logs.json, Log::Json(!logs.json)),
        opens("Fields", Panel::Fields),
        opens("Highlights", Panel::Highlights),
    ];
    let shows = [
        toggle("Follow", logs.follow, Log::Follow(!logs.follow)),
        toggle("Previous", logs.previous, Log::Previous(!logs.previous)),
        toggle("Times", logs.timestamps, Log::Timestamps(!logs.timestamps)),
        toggle("Wrap", logs.wrap, Log::Wrap(!logs.wrap)),
        widget::icon_button(t, Icon::Copy, "Copy the lines shown", Some(log(Log::Copy))),
        widget::icon_button(t, Icon::Download, "Save the lines shown to a file", Some(log(Log::Export))),
    ];
    if width >= CONTROLS_WIDTH + SEARCH_MIN_WIDTH {
        // The search field gives way first.
        let room = (width - CONTROLS_WIDTH).min(SEARCH_WIDTH);
        let mut controls = row![container(search).width(room)].spacing(SPACE_2).align_y(Alignment::Center);
        controls = columns.into_iter().fold(controls, |controls, control| controls.push(control));
        controls = controls.push(Space::new().width(Length::Fill));
        shows.into_iter().fold(controls, |controls, control| controls.push(control)).into()
    } else {
        let controls = row![container(search).width(SEARCH_WIDTH)].spacing(SPACE_2).align_y(Alignment::Center);
        let controls = columns.into_iter().chain(shows).fold(controls, |controls, control| controls.push(control));
        controls.wrap().vertical_spacing(SPACE_1).into()
    }
}

/// A caption in a column: small, in the secondary colour, wrapped.
fn caption<'a>(t: &'a Theme, said: impl Into<String>) -> Element<'a, Message> {
    text(said.into()).size(UI_SMALL).color(t.color(T::TextSecondary)).into()
}

/// A field of a column, with the `danger-border` line when what is in
/// it cannot be used.
fn panel_field<'a>(
    t: &'a Theme,
    id: impl Into<iced::widget::Id>,
    placeholder: &str,
    value: &str,
    invalid: bool,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Option<Message>,
) -> Element<'a, Message> {
    text_input(placeholder, value)
        .id(id)
        .size(UI)
        .padding(Padding::from([5.0, SPACE_2]))
        .width(Length::Fill)
        .style(style::field(t, invalid))
        .on_input(on_input)
        .on_submit_maybe(on_submit)
        .into()
}

/// The range of a log: the ready-made ones, then the two moments of one
/// that is typed.
fn range_panel<'a>(t: &'a Theme, logs: &'a Logs, log: impl Fn(Log) -> Message + Copy + 'a) -> Element<'a, Message> {
    use plancia_core::LogRange;
    let mut list = row![].spacing(SPACE_1);
    for range in LogRange::PRESETS {
        let kind = if logs.range == range { Btn::Secondary } else { Btn::Ghost };
        list = list.push(widget::text_button(t, range.label(&logs.zone), kind, Some(log(Log::Range(range)))));
    }
    let typed = matches!(logs.range, LogRange::Between { .. });
    let invalid = logs.range_error.is_some();
    let moments = row![
        panel_field(
            t,
            LOG_FROM_ID,
            "From",
            &logs.range_from,
            invalid,
            move |v| log(Log::RangeFrom(v)),
            Some(log(Log::RangeApply)),
        ),
        panel_field(
            t,
            LOG_TO_ID,
            "To, or now",
            &logs.range_to,
            invalid,
            move |v| log(Log::RangeTo(v)),
            Some(log(Log::RangeApply)),
        ),
    ]
    .spacing(SPACE_1);
    let mut between = column![widget::label(t, "Between"), moments].spacing(SPACE_2);
    if let Some(error) = &logs.range_error {
        between = between.push(text(error.clone()).size(UI_SMALL).color(t.color(T::DangerText)));
    }
    let apply = if typed { Btn::Secondary } else { Btn::Ghost };
    between = between.push(widget::text_button(t, "Read this range", apply, Some(log(Log::RangeApply))));
    if typed {
        between = between.push(caption(t, format!("{}.", logs.range.label(&logs.zone))));
    }
    between = between.push(caption(
        t,
        "Write a time as 10:05, with the day before it if it is not today: 2026-12-01 10:05. Times are those of \
         this computer's clock, as in the log. With an end the log is not followed. At most 10,000 lines are kept, \
         the newest.",
    ));
    column![list.wrap().vertical_spacing(SPACE_1), widget::divider_h(t), between].spacing(SPACE_2).into()
}

/// The fields of the JSON lines of a log: the filters that are on, then
/// each field with a box that shows it in the lines and, opened, its
/// values, which filter when pressed.
fn fields_panel<'a>(t: &'a Theme, logs: &'a Logs, log: impl Fn(Log) -> Message + Copy + 'a) -> Element<'a, Message> {
    use plancia_core::FieldFilter;
    let mut body = column![].spacing(SPACE_2);
    if logs.fields.lines == 0 {
        let said = match logs.total() {
            0 => "No lines read yet.".to_string(),
            1 => "The line read is not a JSON object.".to_string(),
            total => format!("None of the {total} lines read is a JSON object."),
        };
        return body.push(caption(t, said)).into();
    }
    body = body.push(caption(t, format!("{} of {} lines are JSON objects.", logs.fields.lines, logs.total())));
    if !logs.filters.is_empty() {
        let mut chips = row![].spacing(SPACE_1);
        for filter in &logs.filters {
            let label = format!("{}={}", filter.field, cut(&filter.value, VALUE_LETTERS));
            let chip = row![
                text(label).size(UI_SMALL).font(font::MONO).wrapping(Wrapping::None),
                widget::icon(t, Icon::Close, ICON_XS, T::TextSecondary),
            ]
            .spacing(SPACE_1)
            .align_y(Alignment::Center);
            chips = chips.push(
                button(chip)
                    .padding(Padding::from([2.0, SPACE_2]))
                    .style(style::tag_button(t))
                    .on_press(log(Log::Filter(filter.clone()))),
            );
        }
        body = body.push(chips.wrap().vertical_spacing(SPACE_1));
        if logs.filters.len() > 1 {
            body = body.push(widget::text_button(t, "Remove the filters", Btn::Ghost, Some(log(Log::ClearFilters))));
        }
        body = body.push(widget::divider_h(t));
    }
    let fields = logs.fields.list();
    let more = fields.len().saturating_sub(FIELDS_LISTED);
    for (name, field) in fields.into_iter().take(FIELDS_LISTED) {
        let open = logs.opened.contains(name);
        let chevron = if open { Icon::ChevronDown } else { Icon::ChevronRight };
        let tip = if open { "Hide the values" } else { "Show the values" };
        let shown = !logs.hidden.contains(name);
        body = body.push(
            row![
                widget::icon_button(t, chevron, tip, Some(log(Log::FieldOpen(name.to_string())))),
                widget::checkbox(
                    t,
                    cut(name, VALUE_LETTERS),
                    shown,
                    Some(log(Log::FieldShown(name.to_string(), !shown)))
                ),
                Space::new().width(Length::Fill),
                text(field.count.to_string()).size(UI_SMALL).color(t.color(T::TextMuted)),
            ]
            .spacing(SPACE_1)
            .align_y(Alignment::Center),
        );
        if !open {
            continue;
        }
        let mut values =
            column![].spacing(SPACE_1).padding(Padding { left: CONTROL_HEIGHT + SPACE_1, ..Padding::ZERO });
        for (value, count) in field.top(VALUES_LISTED) {
            let filter = FieldFilter { field: name.to_string(), value: value.to_string() };
            let on = logs.filters.contains(&filter);
            let shown = if value.is_empty() { "(empty)".to_string() } else { cut(value, VALUE_LETTERS) };
            let label = row![
                text(shown).size(UI_SMALL).font(font::MONO).wrapping(Wrapping::None).width(Length::Fill),
                text(count.to_string()).size(UI_SMALL),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center);
            values = values.push(
                button(label)
                    .width(Length::Fill)
                    .padding(Padding::from([2.0, SPACE_2]))
                    .style(if on {
                        Box::new(style::btn(t, Btn::Secondary)) as ButtonStyle<'a>
                    } else {
                        Box::new(style::tag_button(t))
                    })
                    .on_press(log(Log::Filter(filter))),
            );
        }
        if field.more || field.distinct() > VALUES_LISTED {
            values = values.push(caption(t, "It has more values than these."));
        }
        body = body.push(values);
    }
    if more > 0 {
        body = body.push(caption(t, format!("{more} more fields are not listed.")));
    }
    body.push(caption(
        t,
        "A box shows the field in the lines. A value filters on it: values of one field are alternatives, fields \
         must all match.",
    ))
    .into()
}

/// The style of a button, chosen while the view is built.
type ButtonStyle<'a> = Box<dyn Fn(&iced::Theme, button::Status) -> button::Style + 'a>;

/// The highlights: each rule with its colour, what it looks for and
/// whether it takes the whole line.
fn highlights_panel<'a>(
    t: &'a Theme,
    rules: &'a [plancia_core::Highlight],
    log: impl Fn(Log) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let edit = move |edit| log(Log::Highlight(edit));
    let mut body = column![].spacing(SPACE_2);
    if rules.is_empty() {
        body = body.push(caption(t, "No highlights yet."));
    }
    for (at, rule) in rules.iter().enumerate() {
        let problem = plancia_core::Pattern::parse(&rule.pattern).err();
        let fill = t.color(crate::browser::logs::ground(rule.colour));
        let line = t.color(T::BorderStrong);
        let swatch = button(Space::new())
            .width(CONTROL_HEIGHT)
            .height(CONTROL_HEIGHT)
            .style(move |_, _| button::Style {
                background: Some(fill.into()),
                border: Border { color: line, width: 1.0, radius: RADIUS_MD.into() },
                ..button::Style::default()
            })
            .on_press(edit(HighlightEdit::Colour(at)));
        let swatch =
            plancia_ui::tip::tip(t, swatch, format!("Colour: {}. Press for the next one.", rule.colour.name()));
        body = body.push(
            row![
                swatch,
                panel_field(
                    t,
                    highlight_id(at),
                    "Text or /expression/",
                    &rule.pattern,
                    problem.is_some(),
                    move |value| edit(HighlightEdit::Pattern(at, value)),
                    None,
                ),
                widget::icon_button(t, Icon::Trash2, "Remove this highlight", Some(edit(HighlightEdit::Remove(at)))),
            ]
            .spacing(SPACE_1)
            .align_y(Alignment::Center),
        );
        let whole = widget::checkbox(t, "The whole line", rule.line, Some(edit(HighlightEdit::Line(at, !rule.line))));
        let mut under =
            column![whole].spacing(SPACE_1).padding(Padding { left: CONTROL_HEIGHT + SPACE_1, ..Padding::ZERO });
        if let Some(problem) = problem {
            under = under.push(text(problem).size(UI_SMALL).color(t.color(T::DangerText)));
        }
        body = body.push(under);
    }
    let room = rules.len() < crate::browser::logs::MAX_HIGHLIGHTS;
    body = body.push(widget::labelled_button(
        t,
        Some(Icon::Plus),
        "Add a highlight",
        Btn::Secondary,
        room.then(|| edit(HighlightEdit::Add)),
    ));
    body.push(caption(
        t,
        "Plain text is found whatever its case. Between slashes it is a regular expression: /timeout|refused/. \
         Where two rules want the same text, the first has it. The highlights are the same for every log.",
    ))
    .into()
}

/// The saved searches: a name for the search that is on, then the ones
/// kept, each applied with a press.
fn searches_panel<'a>(
    t: &'a Theme,
    logs: &'a Logs,
    saved: &'a [plancia_core::SavedSearch],
    log: impl Fn(Log) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let current = logs.search_to_save();
    let save = current.is_some().then(|| log(Log::SaveSearch));
    let mut body = column![
        row![
            panel_field(
                t,
                LOG_SEARCH_NAME_ID,
                "Name",
                &logs.search_name,
                false,
                move |v| log(Log::SearchName(v)),
                save.clone()
            ),
            widget::text_button(t, "Save", Btn::Secondary, save),
        ]
        .spacing(SPACE_1)
        .align_y(Alignment::Center),
    ]
    .spacing(SPACE_2);
    body = body.push(caption(
        t,
        match &current {
            Some(search) => format!("Saves the search that is on: {}.", search.summary()),
            None => "Type a search or set a field filter, then save it under a name.".to_string(),
        },
    ));
    body = body.push(widget::divider_h(t));
    if saved.is_empty() {
        body = body.push(caption(t, "No saved searches yet."));
    }
    for search in saved {
        let on = search.text == logs.search && search.filters == logs.active_filters();
        let label = column![
            text(search.name.clone()).size(UI).font(font::UI_MEDIUM).wrapping(Wrapping::None),
            text(cut(&search.summary(), 36)).size(UI_SMALL).font(font::MONO).wrapping(Wrapping::None),
        ];
        body = body.push(
            row![
                button(label)
                    .width(Length::Fill)
                    .padding(Padding::from([SPACE_1, SPACE_2]))
                    .style(style::btn(t, if on { Btn::Secondary } else { Btn::Ghost }))
                    .on_press(log(Log::ApplySearch(search.clone()))),
                widget::icon_button(
                    t,
                    Icon::Trash2,
                    "Remove this saved search",
                    Some(log(Log::RemoveSearch(search.name.clone())))
                ),
            ]
            .spacing(SPACE_1)
            .align_y(Alignment::Center),
        );
    }
    body.push(caption(t, "The saved searches are the same for every log.")).into()
}

/// A text cut to so many characters, with an ellipsis when it was longer.
fn cut(whole: &str, letters: usize) -> String {
    if whole.chars().count() <= letters {
        return whole.to_string();
    }
    let mut cut: String = whole.chars().take(letters.saturating_sub(1)).collect();
    cut.push('\u{2026}');
    cut
}
