//! The Automations section on screen: the library as a table with the
//! editor of the selected automation beside it, and the runs, each with
//! its terminal or with what was recorded of it. Everything is drawn with
//! `plancia-ui` widgets.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, responsive, row, scrollable, stack, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_automation::library::{Entry, Scope};
use plancia_automation::{Input, ParamType};
use plancia_core::object::age;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Table, TreeCell};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, code, detail, drawer, empty, font, input, toast, widget};

use crate::app::{App, ClusterTab, Message, TabId, table_id};
use crate::automations::{Ask, Automations, Editor, Event, RunLine, View};
use crate::browser::Action;
use crate::browser_view::panel_layout;

static COLUMNS: std::sync::OnceLock<Vec<Column>> = std::sync::OnceLock::new();

fn columns() -> Vec<Column> {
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

fn glyph() -> Icon {
    Icon::by_name("workflow").unwrap_or(Icon::Info)
}

fn mono<'a>(t: &'a plancia_ui::Theme, value: impl Into<String>, token: T) -> iced::widget::Text<'a> {
    text(value.into()).size(MONO).font(font::MONO).color(t.color(token))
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
            text(model.total().to_string()).size(MONO).font(font::MONO).color(t.color(T::TextMuted)),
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
        let columns: &'static [Column] = COLUMNS.get_or_init(columns);
        Table::new(t, columns, model.len(), move |position| {
            let Some(entry) = model.entry(position) else { return Vec::new() };
            let name = Cell::Tree(TreeCell {
                icon: Icon::by_name("workflow"),
                kind: Cow::Borrowed("Automation"),
                label: Cow::Owned(entry.name()),
                ..TreeCell::default()
            });
            let scope = Cell::Secondary(Cow::Borrowed(entry.scope.label()));
            match &entry.automation {
                Ok(automation) => {
                    let on = match automation.applies_to.as_slice() {
                        [] => "No resource".to_string(),
                        kinds => kinds.join(", "),
                    };
                    let description = if entry.overridden {
                        Cell::Status(Status::Inactive, Cow::Borrowed("This cluster has its own"))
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
                    vec![
                        name,
                        Cell::Empty,
                        Cell::Empty,
                        scope,
                        Cell::Status(Status::Error, Cow::Borrowed(error.as_str())),
                    ]
                }
            }
        })
        .selection(move |position| model.is_selected(position))
        .id(table_id())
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
        let runnable =
            parsed.is_some_and(|automation| automation.is_free()) && entry.is_some_and(Entry::is_usable) && !dirty;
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
        let text = container(code::code_editor(t, &editor.content, move |action| send(Event::Edit(action))))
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
        let list = column(lines.into_iter().map(|line| {
            let RunLine { shown, automation, target, started, outcome, succeeded } = line;
            let active = model.shown.as_ref() == Some(&shown);
            let status = match succeeded {
                None if outcome == "Running" => Status::Progress,
                None => Status::Inactive,
                Some(true) => Status::Ok,
                Some(false) => Status::Error,
            };
            let top = row![
                widget::status_dot(t, status),
                text(automation).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)).wrapping(Wrapping::None),
                Space::new().width(Length::Fill),
                text(age(now - started)).size(UI_SMALL).color(t.color(T::TextMuted)),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center);
            let under = text(format!("{}  \u{b7}  {outcome}", target.unwrap_or_else(|| "No resource".to_string())))
                .size(UI_SMALL)
                .color(t.color(T::TextSecondary))
                .wrapping(Wrapping::None);
            button(container(column![top, under].spacing(2)).clip(true).width(Length::Fill))
                .width(Length::Fill)
                .padding(Padding::from([SPACE_2, SPACE_3]))
                .style(style::segment(t, active))
                .on_press(send(Event::Open(shown)))
                .into()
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
        let again = widget::labelled_button(
            t,
            Icon::by_name("rotate-cw"),
            "Run again",
            Btn::Secondary,
            Some(send(Event::Again)),
        );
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
            let state = match (model.record_of(run), run.ended) {
                (Some(record), _) if record.succeeded() => (Status::Ok, record.outcome()),
                (Some(record), _) => (Status::Error, record.outcome()),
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
            let body: Element<'a, Message> = match &run.terminal {
                Some(terminal) => {
                    iced_term::TerminalView::show(&terminal.term).map(move |event| Message::Term(id, event))
                }
                None => widget::muted(t, "The run was stopped. Its record follows in a moment."),
            };
            return column![
                head(run.plan.automation.clone(), run.plan.place(), run.plan.command_line(), state, buttons),
                container(body).height(Length::Fill).width(Length::Fill)
            ]
            .spacing(SPACE_3)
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
            facts = facts.push(widget::chip(t, format!("{name}={value}")));
        }
        let output: Element<'a, Message> = if model.output.is_empty() {
            widget::muted(
                t,
                "Nothing was recorded of what it wrote. An interactive local command keeps the terminal to itself.",
            )
        } else {
            scrollable(container(mono(t, model.output.clone(), T::Text)).padding(SPACE_3).width(Length::Fill))
                .direction(plancia_ui::scroll::both())
                .height(Length::Fill)
                .width(Length::Fill)
                .style(style::scroll(t))
                .into()
        };
        column![
            head(record.automation.clone(), record.place.clone(), record.command.clone(), state, again),
            facts,
            container(output).height(Length::Fill).width(Length::Fill).style(style::code_frame(t)),
        ]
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
            Ask::Run { automation, target, inputs, preview } => {
                let on = match target {
                    Some(target) => format!("On {}", target.title()),
                    None => format!("In cluster {}", tab.context),
                };
                let mut body = column![text(on).size(UI).color(t.color(T::TextSecondary))].spacing(SPACE_3);
                if !automation.description.is_empty() {
                    body = body.push(text(automation.description.clone()).size(UI).color(t.color(T::Text)));
                }
                for (index, input) in inputs.iter().enumerate() {
                    body = body.push(self.automation_input(id, index, input));
                }
                let shown: Element<'a, Message> = match preview {
                    Ok((place, command)) => column![
                        text(place.clone()).size(UI_SMALL).color(t.color(T::TextSecondary)),
                        mono(t, format!("$ {command}"), T::Text),
                    ]
                    .spacing(SPACE_1)
                    .into(),
                    Err(error) => widget::banner(t, Banner::Error, crate::automations::said(error), None),
                };
                body = body.push(container(shown).padding(SPACE_3).width(Length::Fill).style(style::code_frame(t)));
                if automation.destructive {
                    let said = "This automation is marked destructive: read the command before you run it.";
                    body = body.push(widget::banner(t, Banner::Warning, said, None));
                }
                let run = preview.is_ok().then(|| send(Event::Confirm));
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
                        plancia_ui::chrome::dialog_button(t, "Run", Btn::Primary, self.dialog_ring(1), run),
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

    /// One value asked for before a run: a field, a tick or a choice.
    fn automation_input<'a>(&'a self, id: TabId, index: usize, input: &'a Input) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |value: String| Message::Automations(id, Event::Input(index, value));
        let control: Element<'a, Message> = match input.param.kind {
            ParamType::Boolean => {
                let on = input.value == "true";
                widget::checkbox(t, "", on, Some(send((!on).to_string())))
            }
            ParamType::Choice => input::select(t, input.param.choices.as_slice(), Some(input.value.clone()), send),
            _ => input::text_field(t, "", &input.value, send, Some(Message::Automations(id, Event::Confirm))),
        };
        let mut block = column![
            row![text(input.param.name.clone()).size(UI).color(t.color(T::TextSecondary)).width(120), control]
                .spacing(SPACE_3)
                .align_y(Alignment::Center)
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
