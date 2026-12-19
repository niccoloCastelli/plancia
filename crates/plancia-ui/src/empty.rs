//! The empty state: what a view says when it has nothing to show.
//!
//! It states the fact in one line, explains in one sentence, and offers at
//! most one way on. An empty state is for "nothing exists" and "a filter
//! hides it"; when something could not be loaded the view shows an error
//! banner with Retry instead.

use iced::widget::{column, container, text};
use iced::{Alignment, Element, Length};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::widget;

/// Side of the icon of an empty state.
pub const EMPTY_ICON: f32 = 28.0;

/// An empty state, centred in the room it is given. `action` is at most
/// one secondary button, e.g. "Clear the filter".
pub fn empty<'a, M: 'a>(
    theme: &'a Theme,
    icon: Icon,
    heading: impl Into<String>,
    sentence: impl Into<String>,
    action: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let mut content = column![
        widget::icon(theme, icon, EMPTY_ICON, T::TextMuted),
        widget::heading(theme, heading),
        text(sentence.into()).size(UI).color(theme.color(T::TextSecondary)).center(),
    ]
    .spacing(SPACE_2)
    .align_x(Alignment::Center)
    .max_width(420);
    if let Some(action) = action {
        content = content.push(container(action).padding(iced::Padding { top: SPACE_1, ..iced::Padding::ZERO }));
    }
    container(content).center(Length::Fill).padding(SPACE_6).into()
}
