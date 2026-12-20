//! The reusable widgets. Each is a function from a [`Theme`] and plain data
//! to an [`Element`], generic over the application's message type.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, svg, text};
use iced::{Alignment, Element, Length, Padding};

use crate::font;
use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::style::{self, Banner, Btn};
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;

/// An icon in one token colour.
pub fn icon<'a, M: 'a>(theme: &'a Theme, icon: Icon, size: f32, token: T) -> Element<'a, M> {
    svg(icon.handle()).width(size).height(size).style(style::icon(theme, token)).into()
}

/// The coloured dot of a [`Status`].
pub fn status_dot<'a, M: 'a>(theme: &'a Theme, status: Status) -> Element<'a, M> {
    container(Space::new()).width(STATUS_DOT).height(STATUS_DOT).style(style::status_dot(theme, status)).into()
}

/// A small chip for a short tag, e.g. "current".
pub fn chip<'a, M: 'a>(theme: &'a Theme, label: impl Into<String>) -> Element<'a, M> {
    container(text(label.into()).size(TABLE_HEADER).font(font::UI_SEMIBOLD).wrapping(Wrapping::None))
        .padding(Padding::from([1.0, 6.0]))
        .style(style::chip(theme))
        .into()
}

/// A page title.
pub fn title<'a, M: 'a>(theme: &'a Theme, label: impl Into<String>) -> Element<'a, M> {
    text(label.into()).size(TITLE).font(font::UI_SEMIBOLD).color(theme.color(T::Text)).into()
}

/// A card or section heading.
pub fn heading<'a, M: 'a>(theme: &'a Theme, label: impl Into<String>) -> Element<'a, M> {
    text(label.into()).size(HEADING).font(font::UI_SEMIBOLD).color(theme.color(T::Text)).into()
}

/// A caption or section title: 12 px semibold in `text-secondary`, written
/// as given (sentence case).
pub fn label<'a, M: 'a>(theme: &'a Theme, label: impl Into<String>) -> Element<'a, M> {
    text(label.into())
        .size(LABEL)
        .font(font::UI_SEMIBOLD)
        .color(theme.color(T::TextSecondary))
        .wrapping(Wrapping::None)
        .into()
}

/// The header of a table column: 11 px semibold uppercase in `text-muted`.
/// For table columns only; captions use [`label`].
pub fn table_header<'a, M: 'a>(theme: &'a Theme, label: &str) -> Element<'a, M> {
    text(label.to_uppercase())
        .size(TABLE_HEADER)
        .font(font::UI_SEMIBOLD)
        .color(theme.color(T::TextMuted))
        .wrapping(Wrapping::None)
        .into()
}

/// Secondary text.
pub fn muted<'a, M: 'a>(theme: &'a Theme, label: impl Into<String>) -> Element<'a, M> {
    text(label.into()).size(UI).color(theme.color(T::TextSecondary)).into()
}

/// A horizontal 1 px divider.
pub fn divider_h<'a, M: 'a>(theme: &'a Theme) -> Element<'a, M> {
    container(Space::new()).width(Length::Fill).height(BORDER_WIDTH).style(style::divider(theme)).into()
}

/// A vertical 1 px divider.
pub fn divider_v<'a, M: 'a>(theme: &'a Theme) -> Element<'a, M> {
    container(Space::new()).width(BORDER_WIDTH).height(Length::Fill).style(style::divider(theme)).into()
}

/// A text button.
pub fn text_button<'a, M: Clone + 'a>(
    theme: &'a Theme,
    label: impl Into<String>,
    kind: Btn,
    on_press: Option<M>,
) -> Element<'a, M> {
    // A destructive button always carries the bin before its label.
    let glyph = (kind == Btn::Danger).then_some(Icon::Trash2);
    labelled_button(theme, glyph, label, kind, on_press)
}

/// A button with a 16 px icon before its label: 28 px tall, `space-3` at
/// the sides. The icon takes the label's colour, hover included.
pub fn labelled_button<'a, M: Clone + 'a>(
    theme: &'a Theme,
    glyph: Option<Icon>,
    label: impl Into<String>,
    kind: Btn,
    on_press: Option<M>,
) -> Element<'a, M> {
    let weight = if matches!(kind, Btn::Primary | Btn::Danger) { font::UI_SEMIBOLD } else { font::UI_MEDIUM };
    let enabled = on_press.is_some();
    let mut content = row![].spacing(SPACE_2).align_y(Alignment::Center);
    if let Some(glyph) = glyph {
        // The colour the label has at rest; a filled button's label does
        // not change on hover, and the quiet Delete's icon follows it.
        let token = match kind {
            Btn::Primary => T::OnAccent,
            Btn::Danger => T::DangerText,
            Btn::Secondary => T::Text,
            Btn::Ghost => T::TextSecondary,
        };
        let alpha = if enabled { 1.0 } else { DISABLED_ALPHA };
        let hovered = if kind == Btn::Danger { T::OnDanger } else { token };
        content = content.push(svg(glyph.handle()).width(ICON_MD).height(ICON_MD).style(move |_, status| svg::Style {
            color: Some(iced::Color {
                a: alpha,
                ..theme.color(if status == svg::Status::Hovered { hovered } else { token })
            }),
        }));
    }
    content = content.push(text(label.into()).size(UI).font(weight).wrapping(Wrapping::None));
    button(container(content).center_y(Length::Fill))
        .height(CONTROL_HEIGHT)
        .padding(Padding::from([0.0, SPACE_3]))
        .style(style::btn(theme, kind))
        .on_press_maybe(on_press)
        .into()
}

/// A square icon button with a tooltip.
pub fn icon_button<'a, M: Clone + 'a>(
    theme: &'a Theme,
    glyph: Icon,
    tip: impl Into<String>,
    on_press: Option<M>,
) -> Element<'a, M> {
    icon_button_with_keys(theme, glyph, tip, None, on_press)
}

/// [`icon_button`] whose tooltip also shows the button's shortcut as key
/// caps.
pub fn icon_button_with_keys<'a, M: Clone + 'a>(
    theme: &'a Theme,
    glyph: Icon,
    tip: impl Into<String>,
    shortcut: Option<&str>,
    on_press: Option<M>,
) -> Element<'a, M> {
    let b = button(container(icon(theme, glyph, ICON_MD, T::TextSecondary)).center(Length::Fill))
        .width(CONTROL_HEIGHT)
        .height(CONTROL_HEIGHT)
        .padding(0)
        .style(style::btn(theme, Btn::Ghost))
        .on_press_maybe(on_press);
    crate::tip::tip_with_keys(theme, b, tip, shortcut)
}

/// A checkbox with its label: the box is checked or not, and a press on
/// either sends `on_toggle`. Without a message it shows disabled.
pub fn checkbox<'a, M: Clone + 'a>(
    theme: &'a Theme,
    label: impl Into<String>,
    checked: bool,
    on_toggle: Option<M>,
) -> Element<'a, M> {
    let mark: Element<'a, M> = if checked { icon(theme, Icon::Check, ICON_XS, T::Bg) } else { Space::new().into() };
    let square = container(mark).center(CHECKBOX).style(style::checkbox(theme, checked));
    let label = label.into();
    let mut content = row![square].spacing(SPACE_2).align_y(Alignment::Center);
    if !label.is_empty() {
        content = content.push(text(label).size(UI).color(theme.color(T::Text)).wrapping(Wrapping::None));
    }
    button(content).padding(Padding::from([2.0, 0.0])).style(style::link(theme)).on_press_maybe(on_toggle).into()
}

/// A bordered panel with a heading row and a body.
pub fn card<'a, M: 'a>(
    theme: &'a Theme,
    header: impl Into<Element<'a, M>>,
    body: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    container(
        column![
            container(header.into()).padding(Padding::from([SPACE_3, SPACE_4])),
            divider_h(theme),
            container(body.into()).padding(Padding::from([SPACE_3, SPACE_4])),
        ]
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .style(style::card(theme))
    .into()
}

/// A message strip: information, a warning or an error, with optional
/// actions on the right.
/// A sentence that says what is being waited for, after a spinner.
pub fn loading<'a, M: 'a>(theme: &'a Theme, sentence: impl Into<String>) -> Element<'a, M> {
    row![
        icon(theme, Icon::LoaderCircle, ICON_SM, T::TextSecondary),
        text(sentence.into()).size(UI).color(theme.color(T::TextSecondary)),
    ]
    .spacing(SPACE_2)
    .align_y(Alignment::Center)
    .into()
}

/// `message` starting with a capital letter, as a sentence does: errors
/// from the API server and from libraries start in lower case.
pub fn sentence(message: String) -> String {
    let mut chars = message.chars();
    match chars.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
        _ => message,
    }
}

pub fn banner<'a, M: 'a>(
    theme: &'a Theme,
    kind: Banner,
    message: impl Into<String>,
    actions: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let (glyph, token) = match kind {
        Banner::Info => (Icon::Info, T::Info),
        Banner::Warning => (Icon::TriangleAlert, T::Warning),
        Banner::Error => (Icon::CircleAlert, T::Danger),
        Banner::Success => (Icon::CircleCheck, T::Success),
    };
    let mut content =
        row![icon(theme, glyph, 16.0, token), text(sentence(message.into())).size(UI).width(Length::Fill),]
            .spacing(SPACE_2)
            .align_y(Alignment::Center);
    if let Some(actions) = actions {
        content = content.push(actions);
    }
    container(content)
        .width(Length::Fill)
        .padding(Padding::from([SPACE_2, SPACE_3]))
        .style(style::banner(theme, kind))
        .into()
}

/// An empty state: what belongs here and why there is nothing yet.
pub fn placeholder<'a, M: 'a>(
    theme: &'a Theme,
    heading_text: impl Into<String>,
    detail: impl Into<String>,
) -> Element<'a, M> {
    container(
        column![
            heading(theme, heading_text),
            text(detail.into()).size(UI).color(theme.color(T::TextSecondary)).center(),
        ]
        .spacing(SPACE_2)
        .align_x(Alignment::Center)
        .max_width(420),
    )
    .center(Length::Fill)
    .into()
}

/// One row of a [`key_value`] grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub label: String,
    pub value: String,
    /// Show the value in the monospace font (names, URLs, versions).
    pub mono: bool,
}

impl Field {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self { label: label.into(), value: value.into(), mono: false }
    }

    pub fn mono(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self { label: label.into(), value: value.into(), mono: true }
    }
}

/// A two-column grid of labels and values.
pub fn key_value<'a, M: 'a>(theme: &'a Theme, fields: impl IntoIterator<Item = Field>) -> Element<'a, M> {
    let rows = fields.into_iter().map(|field| {
        let value = text(field.value).color(theme.color(T::Text)).width(Length::Fill).wrapping(Wrapping::WordOrGlyph);
        let value = if field.mono { value.size(MONO).font(font::MONO) } else { value.size(UI) };
        row![text(field.label).size(UI).color(theme.color(T::TextSecondary)).width(160), value]
            .spacing(SPACE_3)
            .align_y(Alignment::Center)
            .into()
    });
    column(rows).spacing(SPACE_2).width(Length::Fill).into()
}

/// One tab of a [`tab_bar`].
#[derive(Debug, Clone)]
pub struct Tab<M> {
    pub label: String,
    /// A status dot before the label.
    pub status: Option<Status>,
    pub active: bool,
    pub on_select: M,
    /// Shows a close button when set.
    pub on_close: Option<M>,
}

/// The widget id of the close button of the tab with this label, for tests.
pub fn tab_close_id(label: &str) -> String {
    format!("tab-close:{label}")
}

/// A strip of tabs with an optional trailing element on the right.
pub fn tab_bar<'a, M: Clone + 'a>(
    theme: &'a Theme,
    tabs: impl IntoIterator<Item = Tab<M>>,
    trailing: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let mut strip = row![].height(TAB_HEIGHT).align_y(Alignment::Center);
    for tab in tabs {
        let mut label = row![].spacing(SPACE_2).align_y(Alignment::Center);
        if let Some(status) = tab.status {
            label = label.push(status_dot(theme, status));
        }
        let weight = if tab.active { font::UI_SEMIBOLD } else { font::UI_MEDIUM };
        label = label.push(text(tab.label.clone()).size(UI).font(weight).wrapping(Wrapping::None));
        let closable = tab.on_close.is_some();
        let select = button(container(label).center_y(Length::Fill))
            .height(Length::Fill)
            .padding(Padding { top: 0.0, bottom: 0.0, left: SPACE_3, right: if closable { SPACE_1 } else { SPACE_3 } })
            .style(style::tab(theme, tab.active))
            .on_press(tab.on_select);
        let mut body = row![select].align_y(Alignment::Center);
        if let Some(on_close) = tab.on_close {
            let close = button(
                container(icon(theme, Icon::Close, 12.0, T::TextSecondary))
                    .id(tab_close_id(&tab.label))
                    .center(Length::Fill),
            )
            .width(20)
            .height(20)
            .padding(0)
            .style(style::btn(theme, Btn::Ghost))
            .on_press(on_close);
            body = body.push(close).push(Space::new().width(SPACE_2));
        }
        let surface = container(body).height(Length::Fill).style(style::tab_surface(theme, tab.active));
        let line = container(Space::new()).width(Length::Fill).height(2).style(style::accent_line(theme, tab.active));
        strip = strip.push(column![surface, line].width(Length::Shrink));
        strip = strip.push(divider_v(theme));
    }
    strip = strip.push(Space::new().width(Length::Fill));
    if let Some(trailing) = trailing {
        strip = strip.push(container(trailing).padding(Padding::from([0.0, SPACE_2])));
    }
    column![container(strip).width(Length::Fill).style(style::chrome(theme)), divider_h(theme)].into()
}

/// One row of a [`nav_list`].
#[derive(Debug, Clone)]
pub struct NavItem<M> {
    pub label: String,
    /// Shown before the label. Icons show only when every item has one,
    /// so a half-iconed list never appears.
    pub icon: Option<Icon>,
    pub selected: bool,
    pub on_press: M,
}

/// A vertical navigation list (the sidebar).
pub fn nav_list<'a, M: Clone + 'a>(theme: &'a Theme, items: impl IntoIterator<Item = NavItem<M>>) -> Element<'a, M> {
    let items: Vec<NavItem<M>> = items.into_iter().collect();
    let with_icons = items.iter().all(|item| item.icon.is_some());
    let rows = items.into_iter().map(|item| {
        let weight = if item.selected { font::UI_SEMIBOLD } else { font::UI };
        let mut content = row![].spacing(SPACE_2).align_y(Alignment::Center);
        if let Some(glyph) = item.icon.filter(|_| with_icons) {
            // The colour of the label at rest.
            let token = if item.selected { T::Text } else { T::TextSecondary };
            content = content.push(icon(theme, glyph, ICON_MD, token));
        }
        content = content.push(text(item.label).size(UI).font(weight).wrapping(Wrapping::None));
        button(container(content).center_y(Length::Fill).padding(Padding::from([0.0, SPACE_3])))
            .width(Length::Fill)
            .height(NAV_ITEM_HEIGHT)
            .padding(0)
            .style(style::nav_item(theme, item.selected))
            .on_press(item.on_press)
            .into()
    });
    scrollable(column(rows).spacing(2).padding(SPACE_2).width(Length::Fill))
        .direction(crate::scroll::vertical())
        .height(Length::Fill)
        .style(style::scroll(theme))
        .into()
}
