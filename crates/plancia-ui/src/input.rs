//! Inputs: a search field, a plain text field and a drop-down.

use std::borrow::Borrow;

use iced::widget::text::Wrapping;
use iced::widget::{container, pick_list, stack, text_editor, text_input};
use iced::{Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{style, widget};

/// The size of the icon inside a search field.
const SEARCH_ICON: f32 = 14.0;

/// A single-line field with a search icon inside it, at the left.
pub fn search<'a, M: Clone + 'a>(
    theme: &'a Theme,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + 'a,
) -> Element<'a, M> {
    filter(theme, placeholder, value, None, None, on_input)
}

/// A search field that a shortcut focuses: `id` is the widget id to give
/// the focus to, and `key` the shortcut, shown as a key cap at the right
/// of the field while it is empty.
pub fn filter<'a, M: Clone + 'a>(
    theme: &'a Theme,
    placeholder: &str,
    value: &str,
    id: Option<&'static str>,
    key: Option<&str>,
    on_input: impl Fn(String) -> M + 'a,
) -> Element<'a, M> {
    // The text starts after the icon, which lies over the field and lets
    // every press through to it.
    let field = text_input(placeholder, value)
        .size(UI)
        .padding(Padding { top: 5.0, bottom: 5.0, left: SPACE_2 + SEARCH_ICON + SPACE_2, right: SPACE_2 })
        .width(Length::Fill)
        .style(style::text_field(theme))
        .on_input(on_input);
    let field = match id {
        Some(id) => field.id(id),
        None => field,
    };
    let icon = container(widget::icon(theme, Icon::Search, SEARCH_ICON, T::TextSecondary))
        .padding(Padding { left: SPACE_2, ..Padding::ZERO })
        .center_y(Length::Fill);
    match key.filter(|_| value.is_empty()) {
        Some(key) => {
            let cap = container(crate::tip::key_cap(theme, key))
                .padding(Padding { right: SPACE_2, ..Padding::ZERO })
                .align_right(Length::Fill)
                .center_y(Length::Fill);
            stack![field, icon, cap].into()
        }
        None => stack![field, icon].into(),
    }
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

/// A field for text of several lines, in the code font: as tall as its
/// text, from `min_lines` up. The application keeps the `content` and
/// performs every action on it.
pub fn text_area<'a, M: Clone + 'a>(
    theme: &'a Theme,
    content: &'a text_editor::Content,
    placeholder: &'a str,
    min_lines: usize,
    on_action: impl Fn(text_editor::Action) -> M + 'a,
) -> Element<'a, M> {
    text_editor(content)
        .placeholder(placeholder)
        .font(crate::font::MONO)
        .size(MONO)
        .padding(Padding::from([5.0, SPACE_2]))
        .height(Length::Shrink)
        .min_height(min_lines as f32 * MONO * 1.3 + 10.0)
        .wrapping(Wrapping::WordOrGlyph)
        .on_action(on_action)
        .style(style::text_area(theme))
        .into()
}

/// A drop-down that says what it is for while nothing is chosen, at a
/// width of its own, so that it is as wide before the first choice as
/// after it.
pub fn select_sized<'a, O, L, M>(
    theme: &'a Theme,
    options: L,
    selected: Option<O>,
    placeholder: &str,
    width: f32,
    on_select: impl Fn(O) -> M + 'a,
) -> Element<'a, M>
where
    O: ToString + PartialEq + Clone + 'a,
    L: Borrow<[O]> + 'a,
    M: Clone + 'a,
{
    pick_list(options, selected, on_select)
        .placeholder(placeholder)
        .width(width)
        .text_size(UI)
        .padding(Padding::from([5.0, SPACE_2]))
        .style(style::select(theme))
        .menu_style(style::select_menu(theme))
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
