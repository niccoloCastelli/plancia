//! The layout of a form in a dialog: sections of labelled controls.
//!
//! One layout for every settings dialog, so that they read alike. A label
//! stands above its control, never at its left; a line of help or of
//! warning stands under it. The distances are the ones the design system
//! gives, and are constants here so that tests can name them:
//!
//! - a label [`LABEL_GAP`] above its control;
//! - help [`HELP_GAP`] under its control, [`HELP_GAP_SEGMENTED`] under a
//!   segmented control, whose track would otherwise crowd it;
//! - the fields of a section [`FIELD_GAP`] apart, the sections
//!   [`SECTION_GAP`] apart, a section's title [`TITLE_GAP`] above what it
//!   holds.
//!
//! The padding of the body and the header with its close button are the
//! dialog's ([`chrome::dialog`](crate::chrome::dialog)).

use iced::widget::{Space, column, row, text};
use iced::{Element, Length};

use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::UI;
use crate::widget;

/// Between a label and its control.
pub const LABEL_GAP: f32 = SPACE_1;
/// Between a control and the help under it.
pub const HELP_GAP: f32 = SPACE_1;
/// Between a segmented control and the help under it.
pub const HELP_GAP_SEGMENTED: f32 = SPACE_3;
/// Between the fields of a section.
pub const FIELD_GAP: f32 = SPACE_3;
/// Between sections.
pub const SECTION_GAP: f32 = SPACE_4;
/// Between the title of a section and what it holds.
pub const TITLE_GAP: f32 = SPACE_2;

/// A control of a form with what stands around it.
pub struct Field<'a, M> {
    label: Option<String>,
    control: Element<'a, M>,
    help: Vec<Element<'a, M>>,
    help_gap: f32,
}

impl<'a, M: 'a> Field<'a, M> {
    /// A control under its label.
    pub fn new(label: impl Into<String>, control: impl Into<Element<'a, M>>) -> Self {
        Self { label: Some(label.into()), control: control.into(), help: Vec::new(), help_gap: HELP_GAP }
    }

    /// A control that the title of its section already names.
    pub fn bare(control: impl Into<Element<'a, M>>) -> Self {
        Self { label: None, control: control.into(), help: Vec::new(), help_gap: HELP_GAP }
    }

    /// The control is a segmented control: help keeps further from it.
    pub fn segmented(mut self) -> Self {
        self.help_gap = HELP_GAP_SEGMENTED;
        self
    }

    /// A line of help under the control. Several stand under each other.
    pub fn help(mut self, theme: &'a Theme, said: impl Into<String>) -> Self {
        self.help.push(widget::muted(theme, said));
        self
    }

    /// Something else under the control: a warning, what was found.
    pub fn note(mut self, note: impl Into<Element<'a, M>>) -> Self {
        self.help.push(note.into());
        self
    }

    pub fn view(self, theme: &'a Theme) -> Element<'a, M> {
        let mut block = column![].width(Length::Fill);
        if let Some(label) = self.label {
            block = block.push(text(label).size(UI).color(theme.color(T::TextSecondary)));
            block = block.push(Space::new().height(LABEL_GAP));
        }
        block = block.push(self.control);
        for (at, help) in self.help.into_iter().enumerate() {
            block = block.push(Space::new().height(if at == 0 { self.help_gap } else { HELP_GAP }));
            block = block.push(help);
        }
        block.into()
    }
}

/// Fields under each other, as far apart as the fields of a section are.
pub fn fields<'a, M: 'a>(fields: impl IntoIterator<Item = Element<'a, M>>) -> Element<'a, M> {
    column(fields).spacing(FIELD_GAP).width(Length::Fill).into()
}

/// A section: its title in the label style, then its fields.
pub fn section<'a, M: 'a>(
    theme: &'a Theme,
    title: &str,
    held: impl IntoIterator<Item = Element<'a, M>>,
) -> Element<'a, M> {
    column![widget::label(theme, title), fields(held)].spacing(TITLE_GAP).width(Length::Fill).into()
}

/// The body of a form: its sections, and whatever closes it (the row of
/// buttons), under each other.
pub fn body<'a, M: 'a>(sections: impl IntoIterator<Item = Element<'a, M>>) -> Element<'a, M> {
    column(sections).spacing(SECTION_GAP).width(Length::Fill).into()
}

/// The buttons of a form: at the right of the last row.
pub fn actions<'a, M: 'a>(buttons: impl IntoIterator<Item = Element<'a, M>>) -> Element<'a, M> {
    let mut actions = row![Space::new().width(Length::Fill)].spacing(SPACE_2);
    for button in buttons {
        actions = actions.push(button);
    }
    actions.into()
}
