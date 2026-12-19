//! The pieces of a detail panel: a side panel with a header, sections,
//! label chips, a condition list, a segmented control and values that can
//! be selected. Like every widget here they take plain data.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, text, text_editor};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style, widget};

/// A panel beside the page: a title row with a close button, then `body`.
/// It fills the width it is given; a [`crate::drawer`] decides that width.
pub fn side_panel<'a, M: Clone + 'a>(
    theme: &'a Theme,
    eyebrow: &str,
    title: impl Into<String>,
    on_close: M,
    body: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let heading = column![
        widget::eyebrow(theme, eyebrow),
        text(title.into()).size(HEADING).font(font::UI_SEMIBOLD).color(theme.color(T::Text)),
    ]
    .spacing(2)
    .width(Length::Fill);
    let header = row![heading, widget::icon_button(theme, Icon::Close, "Close", Some(on_close))]
        .spacing(SPACE_3)
        .align_y(Alignment::Center)
        .padding(Padding { top: SPACE_3, bottom: SPACE_3, left: SPACE_4, right: SPACE_2 });
    container(column![header, widget::divider_h(theme), body.into()])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::side_panel(theme))
        .into()
}

/// A titled block of a detail panel.
pub fn section<'a, M: 'a>(theme: &'a Theme, title: &str, body: impl Into<Element<'a, M>>) -> Element<'a, M> {
    column![widget::eyebrow(theme, title), body.into()].spacing(SPACE_2).width(Length::Fill).into()
}

/// The scrolling body of a detail panel: sections under each other.
pub fn sections<'a, M: 'a>(theme: &'a Theme, sections: impl IntoIterator<Item = Element<'a, M>>) -> Element<'a, M> {
    scrollable(column(sections).spacing(SPACE_5).padding(SPACE_4).width(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::scroll(theme))
        .into()
}

/// Key and value pairs as chips that wrap, for labels and annotations.
/// A chip longer than `max_chars` characters is cut, so it fits the panel.
/// With `on_copy`, pressing a chip sends the whole `key=value`, uncut.
pub fn pairs<'a, M: Clone + 'a>(
    theme: &'a Theme,
    pairs: impl IntoIterator<Item = (String, String)>,
    max_chars: usize,
    on_copy: Option<&dyn Fn(String) -> M>,
) -> Element<'a, M> {
    let chips: Vec<Element<'a, M>> = pairs
        .into_iter()
        .map(|(key, value)| {
            let whole = if value.is_empty() { key } else { format!("{key}={value}") };
            let label = if whole.chars().count() > max_chars {
                format!("{}...", whole.chars().take(max_chars.saturating_sub(3)).collect::<String>())
            } else {
                whole.clone()
            };
            let label = text(label).size(UI_SMALL).font(font::MONO).wrapping(Wrapping::None);
            match on_copy {
                Some(on_copy) => button(label)
                    .padding(Padding::from([2.0, 6.0]))
                    .style(style::tag_button(theme))
                    .on_press(on_copy(whole))
                    .into(),
                None => container(label).padding(Padding::from([2.0, 6.0])).style(style::tag(theme)).into(),
            }
        })
        .collect();
    if chips.is_empty() {
        return widget::muted(theme, "None");
    }
    row(chips).spacing(SPACE_1).wrap().vertical_spacing(SPACE_1).into()
}

/// One line of a [`conditions`] list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionRow {
    /// The condition, e.g. `Ready`.
    pub name: String,
    pub status: Status,
    /// `True`, `False` or `Unknown`, as the object says it.
    pub state: String,
    /// Reason and message; may be empty.
    pub detail: String,
    /// How long ago it last changed; may be empty.
    pub since: String,
}

/// The conditions of an object, one per line.
pub fn conditions<'a, M: 'a>(theme: &'a Theme, rows: impl IntoIterator<Item = ConditionRow>) -> Element<'a, M> {
    let lines: Vec<Element<'a, M>> = rows
        .into_iter()
        .map(|condition| {
            let head = row![
                widget::status_dot(theme, condition.status),
                text(condition.name).size(UI).font(font::UI_MEDIUM).color(theme.color(T::Text)),
                text(condition.state).size(UI).color(theme.color(T::TextSecondary)),
                Space::new().width(Length::Fill),
                text(condition.since).size(UI_SMALL).color(theme.color(T::TextMuted)),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center);
            if condition.detail.is_empty() {
                head.into()
            } else {
                column![
                    head,
                    container(text(condition.detail).size(UI_SMALL).color(theme.color(T::TextSecondary)))
                        .padding(Padding { left: STATUS_DOT + SPACE_2, ..Padding::ZERO }),
                ]
                .spacing(2)
                .into()
            }
        })
        .collect();
    if lines.is_empty() {
        return widget::muted(theme, "None");
    }
    column(lines).spacing(SPACE_2).width(Length::Fill).into()
}

/// A segmented control: a few exclusive choices in a row.
pub fn segmented<'a, M: Clone + 'a>(
    theme: &'a Theme,
    options: impl IntoIterator<Item = (&'a str, bool, M)>,
) -> Element<'a, M> {
    let buttons = options.into_iter().map(|(label, active, on_press)| {
        let weight = if active { font::UI_SEMIBOLD } else { font::UI_MEDIUM };
        button(text(label).size(UI).font(weight).wrapping(Wrapping::None))
            .padding(Padding::from([SPACE_1, SPACE_3]))
            .style(style::segment(theme, active))
            .on_press(on_press)
            .into()
    });
    row(buttons).spacing(SPACE_1).wrap().vertical_spacing(SPACE_1).into()
}

/// A value that can be selected and copied but not edited. The
/// application keeps the `content` and passes every action to
/// [`apply_read_only`].
pub fn selectable<'a, M: Clone + 'a>(
    theme: &'a Theme,
    content: &'a text_editor::Content,
    mono: bool,
    on_action: impl Fn(text_editor::Action) -> M + 'a,
) -> Element<'a, M> {
    let (face, size) = if mono { (font::MONO, MONO) } else { (font::UI, UI) };
    text_editor(content)
        .font(face)
        .size(size)
        .padding(0)
        .height(Length::Shrink)
        .wrapping(Wrapping::WordOrGlyph)
        .on_action(on_action)
        .style(style::selectable(theme))
        .into()
}

/// A two-column grid of labels and values, where a value is any element,
/// e.g. a [`selectable`] one.
pub fn fields<'a, M: 'a>(
    theme: &'a Theme,
    fields: impl IntoIterator<Item = (String, Element<'a, M>)>,
) -> Element<'a, M> {
    let rows = fields.into_iter().map(|(label, value)| {
        row![text(label).size(UI).color(theme.color(T::TextSecondary)).width(160), container(value).width(Length::Fill)]
            .spacing(SPACE_3)
            .into()
    });
    column(rows).spacing(SPACE_2).width(Length::Fill).into()
}

/// Apply an action of a [`selectable`] value to its content, unless it
/// would change the text.
pub fn apply_read_only(content: &mut text_editor::Content, action: text_editor::Action) {
    if !action.is_edit() {
        content.perform(action);
    }
}
