//! Inputs: a search field, a plain text field and a drop-down.

use std::borrow::Borrow;

use iced::widget::{pick_list, row, text_input};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{style, widget};

/// A single-line field with a search icon.
pub fn search<'a, M: Clone + 'a>(
    theme: &'a Theme,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + 'a,
) -> Element<'a, M> {
    row![
        widget::icon(theme, Icon::Search, 14.0, T::TextMuted),
        text_input(placeholder, value)
            .size(UI)
            .padding(Padding::from([5.0, SPACE_2]))
            .width(Length::Fill)
            .style(style::text_field(theme))
            .on_input(on_input),
    ]
    .spacing(SPACE_2)
    .align_y(Alignment::Center)
    .into()
}

/// A plain single-line field. `on_submit` is sent when Enter is pressed.
pub fn text_field<'a, M: Clone + 'a>(
    theme: &'a Theme,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + 'a,
    on_submit: Option<M>,
) -> Element<'a, M> {
    text_input(placeholder, value)
        .size(UI)
        .padding(Padding::from([5.0, SPACE_2]))
        .width(Length::Fill)
        .style(style::text_field(theme))
        .on_input(on_input)
        .on_submit_maybe(on_submit)
        .into()
}

/// A drop-down for one of `options`.
pub fn select<'a, O, L, M>(
    theme: &'a Theme,
    options: L,
    selected: Option<O>,
    on_select: impl Fn(O) -> M + 'a,
) -> Element<'a, M>
where
    O: ToString + PartialEq + Clone + 'a,
    L: Borrow<[O]> + 'a,
    M: Clone + 'a,
{
    pick_list(options, selected, on_select)
        .text_size(UI)
        .padding(Padding::from([5.0, SPACE_2]))
        .style(style::select(theme))
        .menu_style(style::select_menu(theme))
        .into()
}
