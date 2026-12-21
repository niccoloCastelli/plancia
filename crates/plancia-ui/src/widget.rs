//! The reusable widgets. Each is a function from a [`Theme`] and plain data
//! to an [`Element`], generic over the application's message type.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, stack, svg, text};
use iced::{Alignment, Element, Length, Padding};

use crate::font;
use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::style::{self, Banner, Btn};
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;

/// An icon in one token colour. The spinner, `loader-circle`, turns.
pub fn icon<'a, M: 'a>(theme: &'a Theme, icon: Icon, size: f32, token: T) -> Element<'a, M> {
    if icon == Icon::LoaderCircle {
        return crate::spinner::spinner(size, theme.color(token));
    }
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

/// A badge that marks what is on screen: an icon and a word, 20 px tall.
/// `danger` makes it an outline in the danger colours, for a protected
/// cluster; without it is the neutral chip, for a read-only one.
pub fn badge<'a, M: 'a>(theme: &'a Theme, glyph: Icon, label: impl Into<String>, danger: bool) -> Element<'a, M> {
    let (mark, word) = if danger { (T::Danger, T::DangerText) } else { (T::TextSecondary, T::TextSecondary) };
    let content = row![
        icon(theme, glyph, ICON_XS, mark),
        text(label.into()).size(TABLE_HEADER).font(font::UI_SEMIBOLD).color(theme.color(word)).wrapping(Wrapping::None),
    ]
    .spacing(SPACE_1)
    .align_y(Alignment::Center);
    let ground = container(content).padding(Padding::from([0.0, 6.0])).center_y(20);
    if danger { ground.style(style::danger_chip(theme)).into() } else { ground.style(style::chip(theme)).into() }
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

/// The height of a [`progress`] bar.
pub const PROGRESS_HEIGHT: f32 = 4.0;

/// How much of a [`progress`] bar is filled: the fraction kept between
/// nothing and all, and a whole bar for what is not a number.
pub fn progress_fill(fraction: f32) -> f32 {
    if fraction.is_nan() { 1.0 } else { fraction.clamp(0.0, 1.0) }
}

/// A progress bar: a 4 px track in the border colour with the part
/// done in `success`, the fill a gauge has for a value in its normal
/// range. `fraction` goes from 0 to 1. For work whose whole is not
/// known use the spinner instead.
pub fn progress<'a, M: 'a>(theme: &'a Theme, fraction: f32) -> Element<'a, M> {
    let done = (progress_fill(fraction) * 1000.0).round() as u16;
    let part = |token: T, share: u16| {
        container(Space::new()).width(Length::FillPortion(share)).height(PROGRESS_HEIGHT).style(move |_| {
            container::Style {
                background: Some(theme.color(token).into()),
                border: iced::border::rounded(RADIUS_FULL),
                ..Default::default()
            }
        })
    };
    let mut bar = row![].width(Length::Fill).height(PROGRESS_HEIGHT);
    if done > 0 {
        bar = bar.push(part(T::Success, done));
    }
    if done < 1000 {
        bar = bar.push(part(T::Border, 1000 - done));
    }
    bar.into()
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
            // A disabled button has the secondary look, its icon too.
            Btn::Primary | Btn::Danger if !enabled => T::Text,
            Btn::Primary => T::OnAccent,
            Btn::Danger => T::DangerText,
            Btn::Secondary => T::Text,
            Btn::Ghost => T::TextSecondary,
        };
        let alpha = if enabled { 1.0 } else { DISABLED_ALPHA };
        let hovered = if kind == Btn::Danger { T::OnDanger } else { token };
        content = content.push(if glyph == Icon::LoaderCircle {
            // A button that waits: the spinner, turning, in the label's colour.
            crate::spinner::spinner(ICON_MD, iced::Color { a: alpha, ..theme.color(token) })
        } else {
            Element::from(svg(glyph.handle()).width(ICON_MD).height(ICON_MD).style(move |_, status| svg::Style {
                color: Some(iced::Color {
                    a: alpha,
                    ..theme.color(if status == svg::Status::Hovered { hovered } else { token })
                }),
            }))
        });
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
    /// Names the tab's widgets ([`tab_id`], [`tab_close_id`]); the label
    /// unless [`Tab::key`] sets another, for tabs that share a label.
    pub key: String,
    /// A 16 px icon before the label: what kind of thing the tab holds.
    pub icon: Option<Icon>,
    /// A status dot before the label.
    pub status: Option<Status>,
    pub active: bool,
    /// The tab wears the keyboard focus ring.
    pub focused: bool,
    pub on_select: M,
    /// Shows a close button when set.
    pub on_close: Option<M>,
}

impl<M> Tab<M> {
    pub fn new(label: impl Into<String>, active: bool, on_select: M) -> Self {
        let label = label.into();
        Self { key: label.clone(), label, icon: None, status: None, active, focused: false, on_select, on_close: None }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    pub fn icon(mut self, icon: Option<Icon>) -> Self {
        self.icon = icon;
        self
    }

    pub fn status(mut self, status: Option<Status>) -> Self {
        self.status = status;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn on_close(mut self, on_close: Option<M>) -> Self {
        self.on_close = on_close;
        self
    }
}

/// The widget id of the tab with this key, for tests.
pub fn tab_id(key: &str) -> String {
    format!("tab:{key}")
}

/// The widget id of the close button of the tab with this key, for tests.
pub fn tab_close_id(key: &str) -> String {
    format!("tab-close:{key}")
}

/// The most characters of a label a tab shows when `count` tabs share the
/// strip: the more tabs, the shorter, so that a dozen still fit.
pub fn tab_label_room(count: usize) -> usize {
    (168 / count.max(1)).clamp(10, 36)
}

/// `label` cut in the middle to `room` characters, and whether it was cut.
/// Names of pods differ at their ends, so both ends stay.
pub fn tab_label(label: &str, room: usize) -> (String, bool) {
    let count = label.chars().count();
    if count <= room.max(3) {
        return (label.to_string(), false);
    }
    let keep = room.max(3) - 1;
    let (head, tail) = (keep.div_ceil(2), keep / 2);
    let start: String = label.chars().take(head).collect();
    let end: String = label.chars().skip(count - tail).collect();
    (format!("{start}\u{2026}{end}"), true)
}

/// A strip of tabs with an optional trailing element on the right. The
/// strip is `tab-height` tall on `bg-subtle` with a hairline under it. The
/// active tab takes `bg`, so it joins the content below, with a 2 px
/// accent line on its top edge; the others are `text-secondary` and fill
/// with `chrome-hover` under the pointer. A tab shows its icon, its name
/// (cut in the middle when the strip is crowded, whole in a tooltip) and a
/// 20 px close button.
pub fn tab_bar<'a, M: Clone + 'a>(
    theme: &'a Theme,
    tabs: impl IntoIterator<Item = Tab<M>>,
    trailing: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let tabs: Vec<Tab<M>> = tabs.into_iter().collect();
    let room = tab_label_room(tabs.len());
    let mut strip = row![].height(Length::Fill);
    for tab in tabs {
        let token = if tab.active { T::Text } else { T::TextSecondary };
        let mut label = row![].spacing(SPACE_2).align_y(Alignment::Center);
        if let Some(glyph) = tab.icon {
            label = label.push(icon(theme, glyph, ICON_MD, token));
        }
        if let Some(status) = tab.status {
            label = label.push(status_dot(theme, status));
        }
        let weight = if tab.active { font::UI_MEDIUM } else { font::UI };
        let (shown, cut) = tab_label(&tab.label, room);
        label = label.push(text(shown).size(UI).font(weight).wrapping(Wrapping::None));
        // The close button lies over the tab, not in it, so the whole tab
        // fills under the pointer; the label leaves it its room.
        let right = if tab.on_close.is_some() { SPACE_1 + TAB_CLOSE + SPACE_2 } else { SPACE_3 };
        let select = button(container(label).id(tab_id(&tab.key)).center_y(Length::Fill))
            .height(Length::Fill)
            .padding(Padding { top: 0.0, bottom: 0.0, left: SPACE_3, right })
            .style(style::tab(theme, tab.active))
            .on_press(tab.on_select);
        let select: Element<'a, M> =
            if cut { crate::tip::tip(theme, select, tab.label.clone()) } else { select.into() };
        let body: Element<'a, M> = match tab.on_close {
            Some(on_close) => {
                let close = button(
                    container(icon(theme, Icon::Close, ICON_XS, T::TextSecondary))
                        .id(tab_close_id(&tab.key))
                        .center(Length::Fill),
                )
                .width(TAB_CLOSE)
                .height(TAB_CLOSE)
                .padding(0)
                .style(style::btn(theme, Btn::Ghost))
                .on_press(on_close);
                let close = container(close)
                    .align_right(Length::Fill)
                    .center_y(Length::Fill)
                    .padding(Padding { right: SPACE_2, ..Padding::ZERO });
                stack![select, close].height(Length::Fill).into()
            }
            None => select,
        };
        let accent =
            container(Space::new()).width(Length::Fill).height(TAB_ACCENT).style(style::accent_line(theme, tab.active));
        // Under the active tab the strip's hairline gives way to `bg`.
        let join =
            container(Space::new()).width(Length::Fill).height(BORDER_WIDTH).style(style::tab_join(theme, tab.active));
        let whole = column![accent, body, join].width(Length::Shrink).height(Length::Fill);
        strip = strip.push(crate::focus::ring(theme, whole, tab.focused, 0.0));
        strip = strip.push(container(divider_v(theme)).padding(Padding { bottom: BORDER_WIDTH, ..Padding::ZERO }));
    }
    strip = strip.push(Space::new().width(Length::Fill));
    if let Some(trailing) = trailing {
        strip = strip.push(container(trailing).center_y(Length::Fill).padding(Padding {
            left: SPACE_2,
            right: SPACE_2,
            bottom: BORDER_WIDTH,
            top: 0.0,
        }));
    }
    // The hairline runs under the whole strip; the tabs lie over it.
    let line = column![Space::new().height(Length::Fill), divider_h(theme)];
    container(stack![line, container(strip).clip(true)])
        .width(Length::Fill)
        .height(TAB_HEIGHT + BORDER_WIDTH)
        .style(style::chrome(theme))
        .into()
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
