//! The pieces of a detail panel: a side panel with a header, sections,
//! label chips, a condition list, a segmented control and a read-only
//! code view. Like every widget here they take plain data.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, text, text_editor};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::theme::{ColorToken as T, Theme, ThemeKind};
use crate::typography::*;
use crate::{font, style, widget};

/// A panel beside the page: a title row with a close button, then `body`.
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
        .width(SIDE_PANEL_WIDTH)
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
pub fn pairs<'a, M: 'a>(
    theme: &'a Theme,
    pairs: impl IntoIterator<Item = (String, String)>,
    max_chars: usize,
) -> Element<'a, M> {
    let chips: Vec<Element<'a, M>> = pairs
        .into_iter()
        .map(|(key, value)| {
            let label = if value.is_empty() { key } else { format!("{key}={value}") };
            let label = if label.chars().count() > max_chars {
                format!("{}...", label.chars().take(max_chars.saturating_sub(3)).collect::<String>())
            } else {
                label
            };
            container(text(label).size(UI_SMALL).font(font::MONO).wrapping(Wrapping::None))
                .padding(Padding::from([2.0, 6.0]))
                .style(style::tag(theme))
                .into()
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

/// A read-only, syntax-highlighted view of `content`, e.g. YAML. The text
/// can be selected and copied; pass every action to
/// [`apply_read_only`] so edits are dropped.
pub fn code_view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    content: &'a text_editor::Content,
    syntax: &str,
    on_action: impl Fn(text_editor::Action) -> M + 'a,
) -> Element<'a, M> {
    let highlight = match theme.kind {
        ThemeKind::Dark => iced::highlighter::Theme::Base16Ocean,
        ThemeKind::Light => iced::highlighter::Theme::InspiredGitHub,
    };
    text_editor(content)
        .font(font::MONO)
        .size(MONO)
        .height(Length::Fill)
        .padding(SPACE_3)
        .wrapping(Wrapping::None)
        .on_action(on_action)
        .highlight(syntax, highlight)
        .style(style::code(theme))
        .into()
}

/// Apply an action of a [`code_view`] to its content, unless it would
/// change the text.
pub fn apply_read_only(content: &mut text_editor::Content, action: text_editor::Action) {
    if !action.is_edit() {
        content.perform(action);
    }
}
