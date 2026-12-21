//! The Data section of a Secret in the side panel: its keys with their
//! values hidden until asked for, and the edit of them, decoded.

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, row, text, text_input};
use iced::{Alignment, Element, Length, Padding};
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, detail, font, input, widget};

use crate::app::{App, Message, TabId};
use crate::browser::secret::{Draft, Event, SecretEdit, State, key_id};
use crate::browser::{Action, Detail};

/// What stands for a value that is hidden.
const DOTS: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// The labels of the buttons, for the views and the tests.
pub const SHOW_ALL: &str = "Show all";
pub const HIDE_ALL: &str = "Hide all";
pub const EDIT_VALUES: &str = "Edit values";
pub const ADD_KEY: &str = "Add key";
pub const REMOVED: &str = "Removed when saved";
pub const UNDO: &str = "Undo";
/// Under a value whose last character is a line break.
pub const ENDS_WITH_BREAK: &str = "Ends with a line break";
/// The question before unsaved changes are dropped: its sentence and
/// its button. Its title is "Discard the changes to Secret NAME?".
pub const DISCARD_SENTENCE: &str = "They were not saved.";
pub const DISCARD: &str = "Discard";
pub const LOAD_LATEST: &str = "Load the latest";
pub const CONFLICT: &str = "This Secret changed in the cluster while it was edited here, so nothing was saved. Load the latest to start over from it.";

impl App {
    /// The Data section of the Secret in the side panel.
    pub(crate) fn detail_secret<'a>(&'a self, id: TabId, panel: &'a Detail, read_only: bool) -> Element<'a, Message> {
        match &panel.secret {
            Some(edit) => self.secret_edit(id, edit),
            None => self.secret_values(id, panel, read_only),
        }
    }

    /// The keys and, one by one or all together, their values.
    fn secret_values<'a>(&'a self, id: TabId, panel: &'a Detail, read_only: bool) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Browse(id, Action::Secret(event));
        let rows = panel.data.iter().enumerate().map(|(at, entry)| {
            let shown = panel.shows(at);
            // The key and the value sit on the line of the row's buttons.
            let key = iced::widget::container(
                text(entry.key.as_str()).size(UI).color(t.color(T::TextSecondary)).wrapping(Wrapping::WordOrGlyph),
            )
            .width(FIELD_KEY_WIDTH)
            .padding(Padding::from([5.0, 0.0]));
            let (value, buttons): (Element<'a, Message>, Element<'a, Message>) = match &entry.binary {
                // Bytes that are not text: their size is all there is to show.
                Some(size) => (widget::muted(t, size.clone()), Space::new().width(2.0 * ICON_BUTTON + SPACE_1).into()),
                None => {
                    let value: Element<'a, Message> = if shown {
                        let value = detail::selectable(t, &entry.value, true, move |action| {
                            Message::Browse(id, Action::Data(at, action))
                        });
                        // A last line break is easy to miss, and often
                        // not meant: it is said.
                        if entry.value.text().ends_with('\n') {
                            column![value, text(ENDS_WITH_BREAK).size(UI_SMALL).color(t.color(T::TextSecondary))]
                                .spacing(2)
                                .into()
                        } else {
                            value
                        }
                    } else {
                        text(DOTS).size(UI).color(t.color(T::TextMuted)).into()
                    };
                    let (glyph, tip) = if shown {
                        (Icon::EyeOff, format!("Hide the value of {}", entry.key))
                    } else {
                        (Icon::Eye, format!("Show the value of {}", entry.key))
                    };
                    let buttons = row![
                        widget::icon_button(t, glyph, tip, Some(send(Event::Show(at, !shown)))),
                        widget::icon_button(
                            t,
                            Icon::Copy,
                            format!("Copy the value of {}", entry.key),
                            Some(Message::Browse(id, Action::CopyData(at))),
                        ),
                    ]
                    .spacing(SPACE_1);
                    (value, buttons.into())
                }
            };
            row![key, iced::widget::container(value).width(Length::Fill).padding(Padding::from([5.0, 0.0])), buttons]
                .spacing(SPACE_3)
                .align_y(Alignment::Start)
                .into()
        });
        let mut body = column(rows).spacing(SPACE_1).width(Length::Fill);
        if panel.data.is_empty() {
            body = body.push(widget::muted(t, "This Secret has no data."));
        }
        let texts = panel.data.iter().filter(|entry| entry.binary.is_none()).count();
        let all = (0..panel.data.len()).filter(|at| panel.data[*at].binary.is_none()).all(|at| panel.shows(at));
        let mut bar = row![].spacing(SPACE_2).align_y(Alignment::Center);
        if texts > 0 {
            let (glyph, label) = if all { (Icon::EyeOff, HIDE_ALL) } else { (Icon::Eye, SHOW_ALL) };
            bar = bar.push(widget::labelled_button(
                t,
                Some(glyph),
                label,
                Btn::Ghost,
                Some(Message::Browse(id, Action::Reveal(!all))),
            ));
        }
        bar = bar.push(Space::new().width(Length::Fill));
        let edit = widget::labelled_button(
            t,
            Some(Icon::Pencil),
            EDIT_VALUES,
            Btn::Secondary,
            (!read_only && !panel.deleted && panel.edit.is_none()).then(|| send(Event::Begin)),
        );
        // A read-only cluster says why the button is off.
        bar = bar.push(if read_only { plancia_ui::tip::tip(t, edit, crate::protect::READ_ONLY) } else { edit });
        column![body, bar].spacing(SPACE_3).into()
    }

    /// The values being edited: a key and a field for each.
    fn secret_edit<'a>(&'a self, id: TabId, edit: &'a SecretEdit) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Browse(id, Action::Secret(event));
        let open = edit.is_open();
        let mut body = column![].spacing(SPACE_3).width(Length::Fill);
        match &edit.state {
            State::Loading => return widget::loading(t, "Reading the latest version..."),
            State::Failed(error) if edit.rows.is_empty() && !open => {
                // It could not be read, or cannot be edited at all.
                return column![
                    widget::banner(t, Banner::Error, error.clone(), None),
                    row![
                        Space::new().width(Length::Fill),
                        widget::text_button(t, "Close", Btn::Secondary, Some(send(Event::Cancel)))
                    ],
                ]
                .spacing(SPACE_3)
                .into();
            }
            State::Failed(error) => body = body.push(widget::banner(t, Banner::Error, error.clone(), None)),
            State::Conflict => {
                let reload = widget::text_button(t, LOAD_LATEST, Btn::Secondary, Some(send(Event::Reload)));
                body = body.push(widget::banner(t, Banner::Warning, CONFLICT, Some(reload)));
            }
            State::Editing | State::Saving => {}
        }
        if let Some(owner) = &edit.owner {
            // What made the Secret may make it again.
            let said = format!("{owner} owns this Secret and may write its values again over what is saved here.");
            body = body.push(widget::banner(t, Banner::Warning, said, None));
        }
        for entry in &edit.rows {
            let row_id = entry.id;
            if entry.removed {
                // The key stays in its place, struck out, until Save.
                let struck: iced::widget::text::Rich<'a, (), Message> =
                    iced::widget::rich_text([iced::widget::span(entry.key.as_str())
                        .strikethrough(true)
                        .color(t.color(T::TextMuted))
                        .font(font::MONO)
                        .size(MONO)]);
                body = body.push(
                    row![
                        iced::widget::container(struck).width(Length::Fill).padding(Padding::from([5.0, SPACE_2])),
                        widget::muted(t, REMOVED),
                        widget::labelled_button(
                            t,
                            Some(Icon::Undo),
                            UNDO,
                            Btn::Ghost,
                            open.then(|| send(Event::Restore(row_id)))
                        ),
                    ]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center),
                );
                continue;
            }
            let mut key = text_input("key", &entry.key)
                .id(key_id(row_id))
                .size(MONO)
                .font(font::MONO)
                .padding(Padding::from([5.0, SPACE_2]))
                .width(Length::Fill)
                .style(style::field(t, entry.problem.is_some()));
            if open {
                key = key.on_input(move |value| send(Event::Key(row_id, value)));
            }
            let mut head = row![key].spacing(SPACE_1).align_y(Alignment::Center);
            // A row that was added has no eye until there is something
            // in its value to hide.
            let hides = match &entry.value {
                Draft::Text { original: None, content, .. } => !content.text().is_empty(),
                Draft::Text { .. } => true,
                Draft::Binary(_) => false,
            };
            if hides {
                let (glyph, tip) =
                    if entry.shown { (Icon::EyeOff, "Hide the value") } else { (Icon::Eye, "Show the value") };
                head = head.push(widget::icon_button(t, glyph, tip, Some(send(Event::Reveal(row_id, !entry.shown)))));
            } else {
                head = head.push(Space::new().width(ICON_BUTTON));
            }
            head = head.push(widget::icon_button(
                t,
                Icon::Trash2,
                "Remove the key when the edit is saved",
                open.then(|| send(Event::Remove(row_id))),
            ));
            let value: Element<'a, Message> = match &entry.value {
                Draft::Binary(_) => {
                    widget::muted(t, format!("{}: not text, kept as it is.", entry.binary().unwrap_or_default()))
                }
                Draft::Text { content, .. } if entry.shown => {
                    input::text_area(t, content, "value", 1, move |action| send(Event::Value(row_id, action)))
                }
                Draft::Text { .. } => text(DOTS).size(UI).color(t.color(T::TextMuted)).into(),
            };
            // What is wrong with the key is said right under it.
            let mut block = column![head].spacing(SPACE_1);
            if let Some(problem) = &entry.problem {
                block = block.push(text(problem.as_str()).size(UI_SMALL).color(t.color(T::DangerText)));
            }
            block = block.push(value);
            if entry.ends_with_break() {
                block = block.push(text(ENDS_WITH_BREAK).size(UI_SMALL).color(t.color(T::TextSecondary)));
            }
            body = body.push(block);
        }
        if edit.rows.iter().all(|row| row.removed) {
            body = body.push(widget::muted(t, "No keys are left. Saving now removes every value of the Secret."));
        }
        let saving = edit.state == State::Saving;
        let mut bar =
            row![widget::labelled_button(t, Some(Icon::Plus), ADD_KEY, Btn::Ghost, open.then(|| send(Event::Add)))]
                .spacing(SPACE_2)
                .align_y(Alignment::Center);
        if saving {
            bar = bar.push(widget::loading(t, "Saving..."));
        }
        bar = bar
            .push(Space::new().width(Length::Fill))
            .push(widget::text_button(t, "Cancel", Btn::Ghost, (!saving).then(|| send(Event::Cancel))))
            .push(widget::labelled_button(
                t,
                Some(Icon::Save),
                "Save",
                Btn::Primary,
                // Off, with the look of a disabled button, while a key is
                // wrong or nothing differs from the Secret.
                edit.can_save().then(|| send(Event::Save)),
            ));
        body.push(bar).into()
    }
}
