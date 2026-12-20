//! The pieces of a detail panel: a side panel with a header, sections,
//! label chips, a condition list, a segmented control and values that can
//! be selected. Like every widget here they take plain data.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, hover, row, scrollable, text, text_editor};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style, tip, widget};

/// A panel beside the page: a header with a close button, then `body`.
/// The header is the `title` in the heading style, cut with an ellipsis
/// when it does not fit, and under it `meta`, one line about the thing
/// (see [`meta_line`]). The panel fills the width it is given, which the
/// caller states as `width` so the title can be cut to it; a
/// [`crate::drawer`] decides that width.
pub fn side_panel<'a, M: Clone + 'a>(
    theme: &'a Theme,
    title: impl Into<String>,
    meta: impl Into<Element<'a, M>>,
    width: f32,
    on_close: M,
    body: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let title = title.into();
    let room = width - SPACE_4 - SPACE_3 - ICON_BUTTON - SPACE_2;
    // Measured with the font, not estimated: one title is cheap.
    let (shown, cut) = crate::measure::fit(&title, HEADING, font::UI_SEMIBOLD, room);
    let name: Element<'a, M> =
        text(shown).size(HEADING).font(font::UI_SEMIBOLD).color(theme.color(T::Text)).wrapping(Wrapping::None).into();
    let name = if cut { tip::tip(theme, name, title) } else { name };
    // A long namespace or status is cut at the edge, not drawn over it.
    let heading = container(column![name, meta.into()].spacing(SPACE_1)).width(Length::Fill).clip(true);
    let header = row![heading, widget::icon_button(theme, Icon::Close, "Close", Some(on_close))]
        .spacing(SPACE_3)
        .align_y(Alignment::Start)
        .padding(Padding { top: SPACE_3, bottom: SPACE_3, left: SPACE_4, right: SPACE_2 });
    container(column![header, widget::divider_h(theme), body.into()])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::side_panel(theme))
        .into()
}

/// The line under a panel's title: an icon and what kind of thing it is,
/// where it lives, and how it stands as a status mark and word.
pub fn meta_line<'a, M: 'a>(
    theme: &'a Theme,
    icon: Option<Icon>,
    kind: impl Into<String>,
    place: Option<String>,
    state: Option<(Status, String)>,
) -> Element<'a, M> {
    let secondary = |value: String| text(value).size(UI).color(theme.color(T::TextSecondary)).wrapping(Wrapping::None);
    let mut line = row![].spacing(6).align_y(Alignment::Center);
    if let Some(icon) = icon {
        line = line.push(widget::icon(theme, icon, ICON_SM, T::TextSecondary));
    }
    line = line.push(secondary(kind.into()));
    if let Some(place) = place {
        line = line.push(secondary(format!("in {place}")));
    }
    if let Some((status, word)) = state {
        line = line.push(Space::new().width(SPACE_1)).push(crate::status::status(theme, status, word));
    }
    line.into()
}

/// A titled block of a detail panel.
pub fn section<'a, M: 'a>(theme: &'a Theme, title: &str, body: impl Into<Element<'a, M>>) -> Element<'a, M> {
    column![widget::label(theme, title), body.into()].spacing(SPACE_2).width(Length::Fill).into()
}

/// The scrolling body of a detail panel: sections under each other.
pub fn sections<'a, M: 'a>(theme: &'a Theme, sections: impl IntoIterator<Item = Element<'a, M>>) -> Element<'a, M> {
    scrollable(column(sections).spacing(SPACE_5).padding(SPACE_4).width(Length::Fill))
        .direction(crate::scroll::vertical())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::scroll(theme))
        .into()
}

/// The horizontal padding inside a chip and the border on each side.
const CHIP_PADDING: f32 = 6.0;

/// The room the sections of a side panel `panel` pixels wide have for
/// their content: the panel less the padding of [`sections`] on each side.
pub fn body_width(panel: f32) -> f32 {
    (panel - 2.0 * SPACE_4).max(0.0)
}

/// The text of a chip of [`pairs`] in `width` pixels of room: whole, or
/// cut and ended with an ellipsis. The flag says it was cut.
pub fn chip_label(whole: &str, width: f32) -> (String, bool) {
    let advance = TABLE_HEADER * crate::table::MONO_ADVANCE;
    let room = (width - 2.0 * (CHIP_PADDING + BORDER_WIDTH)).max(advance);
    let (shown, cut) = crate::table::fit(whole.into(), room, advance);
    (shown.into_owned(), cut)
}

/// Key and value pairs as chips that wrap, for labels and annotations, in
/// `width` pixels of room ([`body_width`] in a side panel). A chip is never
/// wider than that: a longer one is cut with an ellipsis and shows the
/// whole text in a tooltip. With `on_copy`, pressing a chip sends the whole
/// `key=value`, uncut.
pub fn pairs<'a, M: Clone + 'a>(
    theme: &'a Theme,
    pairs: impl IntoIterator<Item = (String, String)>,
    width: f32,
    on_copy: Option<&dyn Fn(String) -> M>,
) -> Element<'a, M> {
    let chips: Vec<Element<'a, M>> = pairs
        .into_iter()
        .map(|(key, value)| {
            let whole = if value.is_empty() { key } else { format!("{key}={value}") };
            let (label, cut) = chip_label(&whole, width);
            let label = text(label).size(TABLE_HEADER).font(font::MONO).wrapping(Wrapping::None);
            let chip: Element<'a, M> = match on_copy {
                Some(on_copy) => button(label)
                    .padding(Padding::from([2.0, CHIP_PADDING]))
                    .style(style::tag_button(theme))
                    .on_press(on_copy(whole.clone()))
                    .into(),
                None => container(label).padding(Padding::from([2.0, CHIP_PADDING])).style(style::tag(theme)).into(),
            };
            if cut { tip::tip(theme, chip, whole) } else { chip }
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
                crate::status::mark(theme, condition.status),
                text(condition.name).size(UI).font(font::UI_MEDIUM).color(theme.color(T::Text)),
                text(condition.state).size(UI).color(theme.color(T::TextSecondary)),
                Space::new().width(Length::Fill),
                // Figures of one width, so ages line up down the list.
                text(condition.since).size(MONO).font(font::MONO).color(theme.color(T::TextSecondary)),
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

/// A segmented control: a few exclusive choices in a row, on a track.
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
    container(row(buttons).spacing(2)).padding(2).style(style::segment_track(theme)).into()
}

/// The mark of a condition `kind` whose status is `state` ("True",
/// "False" or "Unknown"): Ok when that is the healthy state, Warning when
/// it is not, Unknown otherwise. For the pressure and unavailability
/// conditions of a node False is the healthy state; for every other
/// condition, known or not, True is.
pub fn condition_status(kind: &str, state: &str) -> Status {
    let healthy_when_false = matches!(kind, "MemoryPressure" | "DiskPressure" | "PIDPressure" | "NetworkUnavailable");
    match (state, healthy_when_false) {
        ("True", false) | ("False", true) => Status::Ok,
        ("True", true) | ("False", false) => Status::Warning,
        _ => Status::Unknown,
    }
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

/// A two-column grid of keys and values, where a value is any element,
/// e.g. a [`selectable`] one. With a message in `on_copy`, a copy button
/// shows at the right of the row while the pointer is on it.
pub fn fields<'a, M: Clone + 'a>(
    theme: &'a Theme,
    fields: impl IntoIterator<Item = (String, Element<'a, M>, Option<M>)>,
) -> Element<'a, M> {
    let rows = fields.into_iter().map(|(label, value, on_copy)| {
        let line: Element<'a, M> = row![
            text(label).size(UI).color(theme.color(T::TextSecondary)).width(FIELD_KEY_WIDTH),
            // Room on the right for the copy button.
            container(value).width(Length::Fill).padding(Padding { right: COPY_BUTTON + SPACE_1, ..Padding::ZERO })
        ]
        .spacing(SPACE_3)
        .into();
        match on_copy {
            Some(on_copy) => {
                let copy =
                    button(container(widget::icon(theme, Icon::Copy, ICON_XS, T::TextSecondary)).center(Length::Fill))
                        .width(COPY_BUTTON)
                        .height(COPY_BUTTON)
                        .padding(0)
                        .style(style::copy_button(theme))
                        .on_press(on_copy);
                hover(line, container(copy).align_right(Length::Fill))
            }
            None => line,
        }
    });
    column(rows).spacing(6).width(Length::Fill).into()
}

/// Apply an action of a [`selectable`] value to its content, unless it
/// would change the text.
pub fn apply_read_only(content: &mut text_editor::Content, action: text_editor::Action) {
    if !action.is_edit() {
        content.perform(action);
    }
}

/// One line of [`links`]: something that can be opened from here.
#[derive(Debug, Clone)]
pub struct Link<M> {
    /// The icon of what it is, and that in words for the icon's tooltip.
    pub icon: Option<Icon>,
    pub kind: String,
    pub name: String,
    /// Where it lives (a namespace), at the right of the line.
    pub place: Option<String>,
    /// Sent when the line is pressed; without it the line is only text.
    pub on_press: Option<M>,
}

/// The height of a line of [`links`].
pub const LINK_HEIGHT: f32 = 28.0;

/// The widget id of the line of [`links`] that opens `kind` `name`, for tests.
pub fn link_id(kind: &str, name: &str) -> String {
    format!("link:{kind}:{name}")
}

/// A group of lines that each open something: a caption, then for each an
/// icon, a name and where it lives. The whole line is pressed. In `width`
/// pixels of room ([`body_width`] in a side panel); a name that does not
/// fit is cut with an ellipsis and shows whole in a tooltip.
pub fn links<'a, M: Clone + 'a>(
    theme: &'a Theme,
    caption: impl Into<String>,
    links: impl IntoIterator<Item = Link<M>>,
    width: f32,
) -> Element<'a, M> {
    let caption = text(caption.into()).size(UI_SMALL).color(theme.color(T::TextMuted)).wrapping(Wrapping::None);
    let lines = links.into_iter().map(|link| {
        let id = link_id(&link.kind, &link.name);
        let place_width =
            link.place.as_ref().map_or(0.0, |place| crate::measure::width(place, UI_SMALL, font::UI) + SPACE_2);
        let icon_width = if link.icon.is_some() { ICON_MD + SPACE_2 } else { 0.0 };
        // The place gives way to the name: at most a third of the line.
        let place_room = place_width.min(width / 3.0).ceil();
        let room = (width - 2.0 * SPACE_2 - icon_width - place_room).max(0.0);
        let (shown, cut) = crate::measure::fit(&link.name, UI, font::UI, room);
        let mut line = row![].spacing(SPACE_2).align_y(Alignment::Center);
        if let Some(icon) = link.icon {
            let glyph = widget::icon(theme, icon, ICON_MD, T::TextSecondary);
            line = line.push(if link.kind.is_empty() { glyph } else { tip::tip(theme, glyph, link.kind.clone()) });
        }
        let name: Element<'a, M> = text(shown).size(UI).color(theme.color(T::Text)).wrapping(Wrapping::None).into();
        line = line.push(if cut { tip::tip(theme, name, link.name.clone()) } else { name });
        line = line.push(Space::new().width(Length::Fill));
        if let Some(place) = link.place {
            // Cut only when it was held to less than it needs.
            let (place, _) = match place_width > place_room {
                true => crate::measure::fit(&place, UI_SMALL, font::UI, place_room - SPACE_2),
                false => (place, false),
            };
            line = line.push(text(place).size(UI_SMALL).color(theme.color(T::TextSecondary)).wrapping(Wrapping::None));
        }
        button(container(line).id(id).center_y(Length::Fill))
            .width(Length::Fill)
            .height(LINK_HEIGHT)
            .padding(Padding::from([0.0, SPACE_2]))
            .style(style::row_button(theme))
            .on_press_maybe(link.on_press)
            .into()
    });
    column![caption, column(lines).width(Length::Fill)].spacing(SPACE_1).width(Length::Fill).into()
}
