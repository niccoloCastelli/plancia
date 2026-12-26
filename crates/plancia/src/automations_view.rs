//! The Automations section on screen: the library as a table with the
//! editor of the selected automation beside it, and the runs, each with
//! its terminal or with what was recorded of it. Everything is drawn with
//! `plancia-ui` widgets.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, responsive, row, scrollable, stack, text, text_editor};
use iced::{Alignment, Element, Length, Padding};
use plancia_automation::batch::State;
use plancia_automation::library::{Entry, Scope};
use plancia_automation::{Input, ParamType, Target};
use plancia_core::object::age;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Table, TreeCell};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, detail, drawer, empty, font, input, toast, widget};

use crate::app::{App, ClusterTab, Message, TabId, table_id};
use crate::automations::{Ask, Automations, Editor, Event, LineKind, RunLine, Shown, View};
use crate::browser::Action;
use crate::browser_view::panel_layout;

pub(crate) fn columns() -> Vec<Column> {
    vec![
        Column::new("Name", ColumnWidth::Fill(4)).at_least(180.0),
        Column::new("Runs", ColumnWidth::Fixed(132.0)),
        Column::new("On", ColumnWidth::Fill(2)).at_least(80.0),
        Column::new("Available in", ColumnWidth::Fixed(112.0)),
        Column::new("Description", ColumnWidth::Fill(5)).at_least(120.0),
    ]
}

/// The width of the list of runs.
const RUNS_WIDTH: f32 = 300.0;

/// The room a line of a batch has after its mark: the list without its
/// margin at the right, the line's indent and padding, the mark and the
/// gap after it.
const MEMBER_ROOM: f32 = RUNS_WIDTH - SPACE_3 - SPACE_4 - 2.0 * SPACE_3 - STATUS_DOT - SPACE_2;

fn glyph() -> Icon {
    Icon::by_name("workflow").unwrap_or(Icon::Info)
}

/// How a run stands, in the vocabulary of every screen.
fn run_status(state: State) -> Status {
    match state {
        State::Waiting | State::Stopped => Status::Inactive,
        State::Running => Status::Progress,
        State::Succeeded => Status::Ok,
        State::Failed => Status::Error,
    }
}

/// "3 Pods", "2 Pods and 1 Deployment": what a selection is made of.
fn kinds_of(targets: &[Target]) -> String {
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for target in targets {
        match kinds.iter_mut().find(|(kind, _)| *kind == target.kind) {
            Some((_, count)) => *count += 1,
            None => kinds.push((&target.kind, 1)),
        }
    }
    let said: Vec<String> = kinds.iter().map(|(kind, count)| crate::automations::counted(*count, kind)).collect();
    match said.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => said.join(""),
    }
}

/// How many resources of a selection a question names before it counts.
const NAMED: usize = 8;

/// How many lines a field of several lines shows before anything is
/// typed; it grows with its text.
const TEXT_LINES: usize = 5;

/// A value on a chip: its first line, cut where it gets long, so that a
/// query of twenty lines stays a chip.
fn brief(value: &str) -> String {
    const ROOM: usize = 48;
    let first = value.lines().next().unwrap_or_default();
    let cut: String = first.chars().take(ROOM).collect();
    if cut.len() < first.len() || value.lines().nth(1).is_some() { format!("{cut}…") } else { cut }
}

fn mono<'a>(t: &'a plancia_ui::Theme, value: impl Into<String>, token: T) -> iced::widget::Text<'a> {
    text(value.into()).size(MONO).font(font::MONO).color(t.color(token))
}

/// The cells of a line of the library.
pub(crate) fn library_cells(model: &Automations, position: usize) -> Vec<Cell<'_>> {
    let Some(entry) = model.entry(position) else { return Vec::new() };
    let name = Cell::Tree(TreeCell {
        flag: None,
        icon: Icon::by_name("workflow"),
        kind: Cow::Borrowed("Automation"),
        label: Cow::Owned(entry.name()),
        ..TreeCell::default()
    });
    let scope = Cell::Secondary(Cow::Borrowed(entry.scope.label()));
    match &entry.automation {
        Ok(automation) => {
            let on = crate::automations::applies_words(automation);
            let description = if entry.overridden {
                Cell::Status(Status::Inactive, Cow::Borrowed(crate::automations::OVERRIDDEN))
            } else {
                Cell::Secondary(Cow::Borrowed(automation.description.as_str()))
            };
            vec![
                name,
                Cell::Text(Cow::Borrowed(automation.mode.label())),
                Cell::Text(Cow::Owned(on)),
                scope,
                description,
            ]
        }
        Err(error) => {
            vec![name, Cell::Empty, Cell::Empty, scope, Cell::Status(Status::Error, Cow::Borrowed(error.as_str()))]
        }
    }
}

impl App {
    /// The page of the Automations section.
    pub(crate) fn automations_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let model = &tab.automations;
        let send = move |event| Message::Automations(id, event);
        let page: Element<'a, Message> = match (model.view, &model.editor) {
            (View::Runs, _) => container(
                column![self.automation_head(id, model, false), self.automation_runs(id, model)].height(Length::Fill),
            )
            .padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_5, right: SPACE_5 })
            .into(),
            (View::Library, Some(editor)) => responsive(move |page| {
                let (width, pushes) = panel_layout(&self.drawer, page.width);
                let panel = drawer::layer(
                    t,
                    &self.drawer,
                    page.width,
                    move |event| Message::Browse(id, Action::Drawer(event)),
                    self.automation_editor(id, model, editor, width),
                );
                let right = if pushes { width + SPACE_4 } else { SPACE_5 };
                let list = container(column![self.automation_head(id, model, true), self.automation_list(id, model)])
                    .padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_5, right });
                stack![list, panel].into()
            })
            .into(),
            (View::Library, None) => {
                container(column![self.automation_head(id, model, false), self.automation_list(id, model)])
                    .padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_5, right: SPACE_5 })
                    .into()
            }
        };
        if model.toasts.is_empty() {
            return page;
        }
        stack![
            page,
            toast::stack(
                t,
                &model.toasts,
                move |toast| send(Event::DismissToast(toast)),
                move |toast, hovered| send(Event::HoverToast(toast, hovered)),
                move |toast| send(Event::DismissToast(toast)),
            )
        ]
        .into()
    }

    /// The header of the page. `narrow` beside the side panel, where
    /// only what starts something new has room.
    fn automation_head<'a>(&'a self, id: TabId, model: &'a Automations, narrow: bool) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Automations(id, event);
        let view = |label: &'static str, which: View| (label, model.view == which, send(Event::Show(which)));
        let mut header = row![
            widget::title(t, "Automations"),
            // The count is of what the view lists: automations, or runs.
            text(
                match model.view {
                    View::Library => model.total(),
                    View::Runs => model.run_count(),
                }
                .to_string()
            )
            .size(MONO)
            .font(font::MONO)
            .color(t.color(T::TextMuted)),
            Space::new().width(Length::Fill),
            detail::segmented(t, [view("Library", View::Library), view("Runs", View::Runs)]),
        ]
        .spacing(SPACE_3)
        .align_y(Alignment::Center);
        if model.view == View::Library {
            if !narrow {
                let search = input::filter(t, "Filter the automations", &model.filter, None, None, move |value| {
                    send(Event::Filter(value))
                });
                header = header.push(container(search).width(200));
            }
            header = header.push(widget::labelled_button(
                t,
                Icon::by_name("plus"),
                "New",
                Btn::Primary,
                Some(send(Event::New)),
            ));
            if !narrow {
                header = header.push(widget::text_button(t, "Paste", Btn::Secondary, Some(send(Event::Paste)))).push(
                    widget::icon_button(
                        t,
                        Icon::by_name("refresh-cw").unwrap_or(Icon::Info),
                        "Read the folder again",
                        Some(send(Event::Reload)),
                    ),
                );
            }
        }
        column![header, Space::new().height(SPACE_3), widget::divider_h(t), Space::new().height(SPACE_3)].into()
    }

    fn automation_list<'a>(&'a self, id: TabId, model: &'a Automations) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Automations(id, event);
        if !model.has_folder() {
            return empty::empty(
                t,
                glyph(),
                "Nowhere to keep automations",
                "Plancia found no settings folder to keep them in.",
                None,
            );
        }
        if model.total() == 0 {
            let new = widget::labelled_button(t, Icon::by_name("plus"), "New", Btn::Primary, Some(send(Event::New)));
            return empty::empty(
                t,
                glyph(),
                "No automations yet",
                "An automation is a saved command that runs on a resource: in a container, in a temporary pod, \
                 in a debug container, or on this computer.",
                Some(new),
            );
        }
        if model.len() == 0 {
            return empty::empty(t, Icon::Search, "No automation matches", "None matches the filter.", None);
        }
        let grid = self.grids.get(crate::grid::GridId::Automations);
        grid.on(Table::new(t, grid.columns(), model.len(), move |position| library_cells(model, position)))
            .selection(move |position| model.is_selected(position))
            .id(table_id())
            .offset(model.offset)
            .on_scroll(move |offset, _| send(Event::Scrolled(offset)))
            .sort(model.sort)
            .on_sort(move |column| send(Event::Sort(column)))
            .on_select(move |position| send(Event::Select(position)))
            .view()
    }

    /// The side panel: the selected automation, or a new one, as YAML.
    fn automation_editor<'a>(
        &'a self,
        id: TabId,
        model: &'a Automations,
        editor: &'a Editor,
        width: f32,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Automations(id, event);
        let entry: Option<&Entry> = model.selected();
        let dirty = editor.is_dirty();
        let parsed = entry.and_then(|entry| entry.automation.as_ref().ok());
        let read_only = model.protect.read_only;
        let runnable = parsed.is_some_and(|automation| automation.is_free())
            && entry.is_some_and(Entry::is_usable)
            && !dirty
            && !read_only;
        let saved = entry.is_some();
        let actions = row![
            widget::labelled_button(t, Icon::by_name("play"), "Run", Btn::Primary, runnable.then(|| send(Event::Run))),
            widget::text_button(
                t,
                "Save",
                Btn::Secondary,
                (dirty && editor.error.is_none()).then(|| send(Event::Save))
            ),
            widget::text_button(t, "Revert", Btn::Ghost, dirty.then(|| send(Event::Revert))),
        ]
        .spacing(SPACE_2);
        let more = row![
            widget::text_button(t, "Copy to\u{2026}", Btn::Secondary, (saved && !dirty).then(|| send(Event::AskCopy))),
            widget::text_button(t, "Copy YAML", Btn::Secondary, Some(send(Event::CopyYaml))),
            Space::new().width(Length::Fill),
            widget::text_button(t, "Delete", Btn::Danger, saved.then(|| send(Event::AskDelete))),
        ]
        .spacing(SPACE_2);
        let mut head = column![actions, more].spacing(SPACE_2).padding(Padding {
            top: SPACE_3,
            bottom: 0.0,
            left: SPACE_4,
            right: SPACE_4,
        });
        // Automations can still be written and kept; none runs.
        if read_only {
            head = head.push(self.read_only_note());
        }
        if let Some(error) = &editor.error {
            head = head.push(widget::banner(t, Banner::Error, crate::automations::said(error), None));
        } else if entry.is_some_and(|entry| entry.overridden) {
            let said = "This cluster has its own automation of this name, which runs instead of this one.";
            head = head.push(widget::banner(t, Banner::Info, said, None));
        } else if let Some(automation) = parsed.filter(|automation| !automation.is_free()) {
            let kinds = automation.applies_to.join(", ");
            head =
                head.push(widget::muted(t, format!("It runs from the menu of a {kinds}: right-click one in a list.")));
        }
        let text = container(plancia_ui::editor::view(t, &editor.code, move |event| send(Event::Edit(event))))
            .padding(SPACE_4)
            .height(Length::Fill);
        let body = column![head, text];
        let (title, place) = match entry {
            Some(entry) => (entry.name(), editor.scope.label().to_string()),
            None => ("New automation".to_string(), "This cluster, once saved".to_string()),
        };
        let state = match (&editor.error, dirty) {
            (Some(_), _) => Some((Status::Error, "Not valid".to_string())),
            (None, true) => Some((Status::Warning, "Not saved".to_string())),
            (None, false) => None,
        };
        let meta = detail::meta_line(t, Icon::by_name("workflow"), format!("Automation. {place}"), None, state);
        detail::side_panel(t, title, meta, width, send(Event::Close), body)
    }

    /// The Runs view: the runs on the left, the selected one on the right.
    fn automation_runs<'a>(&'a self, id: TabId, model: &'a Automations) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Automations(id, event);
        let lines = model.run_lines();
        if lines.is_empty() {
            return empty::empty(
                t,
                Icon::by_name("history").unwrap_or(Icon::Info),
                "No runs yet",
                "Run an automation from the library, or from the menu of a resource in a list.",
                None,
            );
        }
        let now = self.now;
        // The resources of a batch show under it only while it, or one
        // of them, is what the right side shows: the others are a line.
        let open = model.open_batch();
        let lines = lines.into_iter().filter(|line| line.kind != LineKind::Member || line.batch == open);
        let list = column(lines.map(|line| {
            let RunLine { shown, kind, automation, target, started, outcome, state, member, stopping, .. } = line;
            let active = model.shown.as_ref() == Some(&shown);
            let target = target.unwrap_or_else(|| "No resource".to_string());
            let small =
                |value: String| text(value).size(UI_SMALL).color(t.color(T::TextSecondary)).wrapping(Wrapping::None);
            let status = if stopping { Status::Progress } else { run_status(state) };
            // A resource of a batch is one line under the batch's head:
            // the automation and the kind are said there.
            let (body, indent): (Element<'a, Message>, f32) = match kind {
                LineKind::Member => {
                    // A long reason is read in the run itself.
                    let outcome = if outcome.chars().count() > 16 { state.label().to_string() } else { outcome };
                    let (namespace, name) = member.unwrap_or((None, target));
                    // The name has the room the rest leaves, and is cut
                    // at its end, on a whole letter, when it is longer.
                    let wide = |value: &str| plancia_ui::measure::width(value, UI_SMALL, font::UI).ceil();
                    let mut room = MEMBER_ROOM - wide(&outcome) - SPACE_2;
                    let mut line =
                        row![plancia_ui::status::mark(t, status)].spacing(SPACE_2).align_y(Alignment::Center);
                    if let Some(namespace) = namespace {
                        room -= wide(&namespace) + SPACE_2;
                        line = line
                            .push(text(namespace).size(UI_SMALL).color(t.color(T::TextMuted)).wrapping(Wrapping::None));
                    }
                    let (fitted, cut) = plancia_ui::measure::fit(&name, UI_SMALL, font::UI, room.max(24.0));
                    let shown_name: Element<'a, Message> = match cut {
                        true => plancia_ui::tip::tip(t, small(fitted), name),
                        false => small(fitted).into(),
                    };
                    line = line.push(container(shown_name).width(Length::Fill)).push(small(outcome));
                    (line.into(), SPACE_4)
                }
                LineKind::Run | LineKind::Batch(_) => {
                    let top = row![
                        plancia_ui::status::mark(t, status),
                        text(automation)
                            .size(UI)
                            .font(font::UI_MEDIUM)
                            .color(t.color(T::Text))
                            .wrapping(Wrapping::None),
                        Space::new().width(Length::Fill),
                        text(age(now - started)).size(UI_SMALL).color(t.color(T::TextMuted)),
                    ]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center);
                    (column![top, small(format!("{target}  \u{b7}  {outcome}"))].spacing(2).into(), 0.0)
                }
            };
            let line = button(container(body).clip(true).width(Length::Fill))
                .width(Length::Fill)
                .padding(Padding::from([if indent > 0.0 { SPACE_1 } else { SPACE_2 }, SPACE_3]))
                .style(style::segment(t, active))
                .on_press(send(Event::Open(shown)));
            container(line).padding(Padding { left: indent, ..Padding::ZERO }).into()
        }))
        .spacing(2);
        let list = scrollable(container(list).padding(Padding { right: SPACE_3, ..Padding::ZERO }))
            .direction(plancia_ui::scroll::vertical())
            .height(Length::Fill)
            .style(style::scroll(t));
        row![
            container(list).width(RUNS_WIDTH).padding(Padding { top: SPACE_3, ..Padding::ZERO }),
            widget::divider_v(t),
            container(self.automation_run(id, model)).padding(Padding { top: SPACE_3, left: SPACE_4, ..Padding::ZERO }),
        ]
        .height(Length::Fill)
        .into()
    }

    /// The run on screen: its terminal while this tab has it, else what
    /// was recorded.
    fn automation_run<'a>(&'a self, id: TabId, model: &'a Automations) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Automations(id, event);
        let again = self.run_again(id, model, true);
        let head =
            |name: String, place: String, command: String, state: (Status, String), buttons: Element<'a, Message>| {
                column![
                    row![
                        widget::heading(t, name),
                        plancia_ui::status::status(t, state.0, state.1),
                        Space::new().width(Length::Fill),
                        buttons
                    ]
                    .spacing(SPACE_3)
                    .align_y(Alignment::Center),
                    text(place).size(UI).color(t.color(T::TextSecondary)),
                    mono(t, format!("$ {command}"), T::Text),
                ]
                .spacing(SPACE_1)
            };
        if let Some(run) = model.live() {
            // Between Stop and the end the run is stopping: Stop is
            // disabled, as it is once the run has ended.
            let state = match (model.record_of(run), run.ended) {
                (Some(record), _) if record.succeeded() => (Status::Ok, record.outcome()),
                (Some(record), _) => (Status::Error, record.outcome()),
                (None, _) if model.is_stopping(run) => (Status::Progress, "Stopping".to_string()),
                (None, true) => (Status::Inactive, "Ended".to_string()),
                (None, false) => (Status::Progress, "Running".to_string()),
            };
            let stop = widget::labelled_button(
                t,
                Icon::by_name("square"),
                "Stop",
                Btn::Secondary,
                (!run.ended).then(|| send(Event::Stop(run.id))),
            );
            let buttons = row![stop, again].spacing(SPACE_2).into();
            // While its menu is open the terminal takes no keys: the
            // arrows and Enter are the menu's.
            let menu = model.menu.as_ref().filter(|menu| menu.tab == run.id);
            let body: Element<'a, Message> = match &run.terminal {
                Some(terminal) => {
                    let shown = iced_term::TerminalView::show_with(&terminal.term, menu.is_some())
                        .map(move |event| Message::Term(id, event));
                    match menu {
                        Some(menu) => {
                            let run = run.id;
                            let items = model
                                .term_menu_items()
                                .into_iter()
                                .map(|item| item.with_message(|command| send(Event::Term(run, command))))
                                .collect();
                            let close = send(Event::CloseTermMenu);
                            plancia_ui::menu::over(t, shown, menu.at, menu.highlighted, items, close)
                        }
                        None => shown,
                    }
                }
                // Without its terminal a run was stopped: what it recorded
                // follows while it is stopping, and takes this place.
                None if model.is_stopping(run) => {
                    widget::muted(t, "The run was stopped. Its record follows in a moment.")
                }
                None if run.ended => widget::muted(t, "The run was stopped. It recorded nothing of how it ended."),
                None => widget::muted(t, "This run has no terminal to show."),
            };
            return column![
                head(run.plan.automation.clone(), run.plan.place(), run.plan.command_line(), state, buttons),
                container(body).height(Length::Fill).width(Length::Fill)
            ]
            .spacing(SPACE_3)
            .into();
        }
        if let Some((head, members)) = model.shown_batch() {
            return self.automation_batch(id, model, head, members);
        }
        if let Some((batch, item, state)) = model.unstarted() {
            let said: Element<'a, Message> = match (&item.outcome, state) {
                (Some(outcome), State::Failed) => {
                    widget::banner(t, Banner::Error, crate::automations::said(outcome), None)
                }
                (_, State::Waiting) => widget::muted(
                    t,
                    format!("It waits for its turn: {} run at a time. It starts when one ends.", batch.state.limit()),
                ),
                _ => widget::muted(t, "It was given up before it started."),
            };
            return column![
                row![
                    widget::heading(t, batch.automation.clone()),
                    plancia_ui::status::status(t, run_status(state), state.label())
                ]
                .spacing(SPACE_3)
                .align_y(Alignment::Center),
                text(format!("On {}", item.target)).size(UI).color(t.color(T::TextSecondary)),
                said,
            ]
            .spacing(SPACE_2)
            .into();
        }
        let Some(record) = model.past() else {
            return widget::muted(t, "Choose a run on the left.");
        };
        let state = (if record.succeeded() { Status::Ok } else { Status::Error }, record.outcome());
        let took = record.ended.map(|ended| format!(", took {}", age(ended - record.started))).unwrap_or_default();
        let when = text(format!("Started {} ago{took}", age(self.now - record.started)))
            .size(UI_SMALL)
            .color(t.color(T::TextSecondary));
        let mut facts = row![when].spacing(SPACE_3).align_y(Alignment::Center);
        for (name, value) in &record.params {
            facts = facts.push(widget::chip(t, format!("{name}={}", brief(value))));
        }
        let output: Element<'a, Message> = if model.output.is_empty() {
            widget::muted(
                t,
                "Nothing was recorded of what it wrote. An interactive local command keeps the terminal to itself.",
            )
        } else {
            // The text can be selected and copied, with the keys and
            // with the menu of a right click.
            plancia_ui::output::view(t, &model.output, crate::app::output_id(), false, move |event| {
                send(Event::Output(event))
            })
        };
        column![
            head(record.automation.clone(), record.place.clone(), record.command.clone(), state, again),
            facts,
            container(output).height(Length::Fill).width(Length::Fill).style(style::code_frame(t)),
        ]
        .spacing(SPACE_3)
        .into()
    }

    /// The Run again button of what is on screen. A run recorded without
    /// its resource cannot be run again from here: the button is
    /// disabled and says why when the pointer rests on it.
    fn run_again<'a>(&'a self, id: TabId, model: &'a Automations, ready: bool) -> Element<'a, Message> {
        let t = self.theme();
        let recorded = model.again().is_ok();
        let read_only = model.protect.read_only;
        let press = (ready && recorded && !read_only).then_some(Message::Automations(id, Event::Again));
        let button = widget::labelled_button(t, Icon::by_name("rotate-cw"), "Run again", Btn::Secondary, press);
        match (read_only, recorded) {
            (true, _) => plancia_ui::tip::tip(t, button, crate::protect::READ_ONLY),
            (false, true) => button,
            (false, false) => plancia_ui::tip::tip(t, button, crate::automations::NO_RESOURCE_TIP),
        }
    }

    /// An automation started on several resources: how the whole stands,
    /// and each resource with its state, which opens its run.
    fn automation_batch<'a>(
        &'a self,
        id: TabId,
        model: &'a Automations,
        head: RunLine,
        members: Vec<RunLine>,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Automations(id, event);
        let Shown::Batch(batch) = &head.shown else { return widget::muted(t, "Choose a run on the left.") };
        let running = model.batch(batch).is_some_and(|batch| !batch.state.is_done());
        let word = match head.state {
            _ if head.stopping => "Stopping",
            State::Running => "Running",
            State::Succeeded => "All succeeded",
            State::Failed => "Some failed",
            State::Stopped | State::Waiting => "Stopped",
        };
        let stop = widget::labelled_button(
            t,
            Icon::by_name("square"),
            "Stop all",
            Btn::Secondary,
            running.then(|| send(Event::StopBatch(batch.clone()))),
        );
        let top = row![
            widget::heading(t, head.automation.clone()),
            plancia_ui::status::status(t, if head.stopping { Status::Progress } else { run_status(head.state) }, word,),
            Space::new().width(Length::Fill),
            stop,
            self.run_again(id, model, !running),
        ]
        .spacing(SPACE_3)
        .align_y(Alignment::Center);
        let on = head.target.clone().unwrap_or_else(|| format!("{} resources", members.len()));
        let mut said = format!("On {on}: {}.", head.outcome);
        if running {
            said.push_str(&format!(" Up to {} run at a time; one that fails does not stop the others.", model.limit));
        }
        let lines = column(members.into_iter().map(|line| {
            let target =
                text(line.target.unwrap_or_default()).size(UI).color(t.color(T::Text)).wrapping(Wrapping::None);
            let outcome = text(line.outcome).size(UI).color(t.color(T::TextSecondary)).wrapping(Wrapping::None);
            let status = if line.stopping { Status::Progress } else { run_status(line.state) };
            let line_row = row![
                plancia_ui::status::mark(t, status),
                container(target).clip(true).width(Length::FillPortion(3)),
                container(outcome).clip(true).width(Length::FillPortion(2)),
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center);
            button(container(line_row).clip(true).width(Length::Fill))
                .width(Length::Fill)
                .padding(Padding::from([SPACE_2, SPACE_3]))
                .style(style::segment(t, false))
                .on_press(send(Event::Open(line.shown)))
                .into()
        }))
        .spacing(2);
        let list = scrollable(container(lines).padding(Padding { right: SPACE_3, ..Padding::ZERO }))
            .direction(plancia_ui::scroll::vertical())
            .height(Length::Fill)
            .style(style::scroll(t));
        column![top, text(said).size(UI).color(t.color(T::TextSecondary)), widget::divider_h(t), list]
            .spacing(SPACE_3)
            .into()
    }

    /// The question the Automations section asks, as a layer over the
    /// window.
    pub(crate) fn automations_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Automations(id, event);
        let ring = |position| self.dialog_ring(position).then_some(position);
        let model = &tab.automations;
        Some(match model.ask.as_ref()? {
            Ask::Delete { ask, .. } => plancia_ui::confirm::confirm(
                t,
                ask,
                ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                send(Event::Cancel),
                send(Event::Confirm),
            ),
            Ask::CopyTo { name, .. } => {
                let here = model.selected().map(|entry| entry.scope.clone());
                let mut places = column![].spacing(SPACE_1);
                let place = |label: String, scope: Scope| {
                    button(text(label).size(UI).color(t.color(T::Text)).wrapping(Wrapping::None))
                        .width(Length::Fill)
                        .padding(Padding::from([SPACE_2, SPACE_3]))
                        .style(style::btn(t, Btn::Ghost))
                        .on_press(send(Event::CopyTo(scope)))
                };
                if here != Some(Scope::Global) {
                    places = places.push(place("Every cluster (make it global)".to_string(), Scope::Global));
                }
                for entry in self.catalog.entries() {
                    let scope = Scope::Cluster(entry.context.clone());
                    if here.as_ref() == Some(&scope) {
                        continue;
                    }
                    let name = self.settings.cluster_name(&entry.source, &entry.context).unwrap_or(&entry.context);
                    let label = match entry.context == tab.context {
                        true => format!("{name} (this cluster)"),
                        false => name.to_string(),
                    };
                    places = places.push(place(label, scope));
                }
                let body = column![
                    widget::muted(t, "The copy is a file of its own: changing one does not change the other."),
                    places,
                    row![
                        Space::new().width(Length::Fill),
                        plancia_ui::chrome::dialog_button(
                            t,
                            "Cancel",
                            Btn::Secondary,
                            self.dialog_ring(0),
                            Some(send(Event::Cancel))
                        ),
                    ],
                ]
                .spacing(SPACE_3);
                plancia_ui::chrome::modal(
                    t,
                    plancia_ui::chrome::dialog(t, format!("Copy {name} to"), 420.0, body, send(Event::Cancel)),
                    send(Event::Cancel),
                )
            }
            Ask::Run { automation, targets, inputs, areas, offered, preview } => {
                let several = targets.len() > 1;
                let on = match targets.as_slice() {
                    [] => format!("In cluster {}", tab.context),
                    [target] => format!("On {}", target.title()),
                    targets => format!("On {}, each with a run of its own", kinds_of(targets)),
                };
                let mut body = column![text(on).size(UI).color(t.color(T::TextSecondary))].spacing(SPACE_3);
                if several {
                    // The resources by name, as the confirmation of an
                    // operation lists them: eight, then a count.
                    let mut names: Vec<String> = targets.iter().take(NAMED).map(Target::title).collect();
                    if targets.len() > NAMED {
                        names.push(format!("and {} more", targets.len() - NAMED));
                    }
                    body = body.push(mono(t, names.join("\n"), T::Text));
                }
                if !automation.description.is_empty() {
                    body = body.push(text(automation.description.clone()).size(UI).color(t.color(T::Text)));
                }
                for (index, input) in inputs.iter().enumerate() {
                    body = body.push(self.automation_input(id, index, input, areas.get(&index)));
                }
                if several && !offered.is_empty() {
                    let said = "A value left as it is offered is worked out for each resource; one you change is the \
                                same for all.";
                    body = body.push(widget::muted(t, said));
                }
                let shown: Element<'a, Message> = match preview {
                    Ok((place, command)) => {
                        let place = match targets.first() {
                            Some(first) if several => format!("{place} (the first, {})", first.title()),
                            _ => place.clone(),
                        };
                        column![
                            text(place).size(UI_SMALL).color(t.color(T::TextSecondary)),
                            mono(t, format!("$ {command}"), T::Text),
                        ]
                        .spacing(SPACE_1)
                        .into()
                    }
                    Err(error) => widget::banner(t, Banner::Error, crate::automations::said(error), None),
                };
                body = body.push(container(shown).padding(SPACE_3).width(Length::Fill).style(style::code_frame(t)));
                if automation.destructive {
                    let said = "This automation is marked destructive: read the command before you run it.";
                    body = body.push(widget::banner(t, Banner::Warning, said, None));
                }
                if several {
                    let said = format!("Up to {} run at a time. One that fails does not stop the others.", model.limit);
                    body = body.push(widget::muted(t, said));
                }
                let run = preview.is_ok().then(|| send(Event::Confirm));
                let label = if several { format!("Run on {}", targets.len()) } else { "Run".to_string() };
                body = body.push(
                    row![
                        Space::new().width(Length::Fill),
                        plancia_ui::chrome::dialog_button(
                            t,
                            "Cancel",
                            Btn::Secondary,
                            self.dialog_ring(0),
                            Some(send(Event::Cancel))
                        ),
                        plancia_ui::chrome::dialog_button(t, label, Btn::Primary, self.dialog_ring(1), run),
                    ]
                    .spacing(SPACE_2),
                );
                plancia_ui::chrome::modal(
                    t,
                    plancia_ui::chrome::dialog(t, format!("Run {}", automation.name), 520.0, body, send(Event::Cancel)),
                    send(Event::Cancel),
                )
            }
        })
    }

    /// One value asked for before a run: a field, a field of several
    /// lines (`area`), a tick or a choice.
    fn automation_input<'a>(
        &'a self,
        id: TabId,
        index: usize,
        input: &'a Input,
        area: Option<&'a text_editor::Content>,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |value: String| Message::Automations(id, Event::Input(index, value));
        let control: Element<'a, Message> = match (input.param.kind, area) {
            // Enter starts a new line here; the Run button runs.
            (ParamType::Text, Some(area)) => input::text_area(t, area, "", TEXT_LINES, move |action| {
                Message::Automations(id, Event::Area(index, action))
            }),
            (ParamType::Boolean, _) => {
                let on = input.value == "true";
                widget::checkbox(t, "", on, Some(send((!on).to_string())))
            }
            (ParamType::Choice, _) => input::select(t, input.param.choices.as_slice(), Some(input.value.clone()), send),
            _ => input::text_field(t, "", &input.value, send, Some(Message::Automations(id, Event::Confirm))),
        };
        let mut block = column![
            row![text(input.param.name.clone()).size(UI).color(t.color(T::TextSecondary)).width(120), control]
                .spacing(SPACE_3)
                .align_y(if area.is_some() { Alignment::Start } else { Alignment::Center })
        ]
        .spacing(2);
        if !input.param.description.is_empty() {
            block = block.push(
                container(widget::muted(t, input.param.description.clone()))
                    .padding(Padding { left: 120.0 + SPACE_3, ..Padding::ZERO }),
            );
        }
        block.into()
    }
}
