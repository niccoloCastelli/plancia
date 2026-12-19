//! Tooltips and key caps.
//!
//! A tooltip is a small box that names what the pointer rests on: an
//! icon-only button (with its shortcut as key caps), the full text of a
//! clipped value, a cluster and its state. It never holds buttons or links.

use std::time::Duration;

use iced::widget::text::Wrapping;
use iced::widget::{container, row, text, tooltip};
use iced::{Alignment, Border, Element, Padding, Shadow, Vector};

use crate::font;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;

/// How long the pointer rests on a target before its tooltip shows.
pub const DELAY: Duration = Duration::from_millis(500);
/// The distance between a target and its tooltip.
pub const GAP: f32 = 6.0;

pub use iced::widget::tooltip::Position;

/// The surface of a tooltip: `surface-raised`, a hairline, `radius-md`
/// corners and the shadow of floating things.
fn surface(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::SurfaceRaised).into()),
        text_color: Some(theme.color(T::Text)),
        border: Border { color: theme.color(T::Border), width: BORDER_WIDTH, radius: RADIUS_MD.into() },
        shadow: Shadow { color: theme.shadow, offset: Vector::new(0.0, SHADOW_OFFSET_Y), blur_radius: SHADOW_BLUR },
        snap: true,
    }
}

/// A key as it is printed on a keyboard: mono text in a `border-strong`
/// outline. For shortcuts in tooltips, lists and empty filter fields.
pub fn key_cap<'a, M: 'a>(theme: &'a Theme, key: impl Into<String>) -> Element<'a, M> {
    container(
        text(key.into()).size(UI_SMALL).font(font::MONO).color(theme.color(T::TextSecondary)).wrapping(Wrapping::None),
    )
    .padding(Padding::from([0.0, SPACE_1]))
    .style(move |_| container::Style {
        border: Border { color: theme.color(T::BorderStrong), width: BORDER_WIDTH, radius: RADIUS_SM.into() },
        ..container::Style::default()
    })
    .into()
}

/// A shortcut such as `Ctrl+Shift+N` as a row of key caps.
pub fn key_caps<'a, M: 'a>(theme: &'a Theme, shortcut: &str) -> Element<'a, M> {
    row(shortcut.split('+').filter(|key| !key.is_empty()).map(|key| key_cap(theme, key.trim().to_string())))
        .spacing(2.0)
        .align_y(Alignment::Center)
        .into()
}

/// The box of a tooltip around any content, for the rare tooltip that is
/// more than text.
pub fn bubble<'a, M: 'a>(theme: &'a Theme, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content).padding(Padding::from([SPACE_1, SPACE_2])).style(surface(theme)).into()
}

/// `target` with a tooltip that shows `content` at `position` after
/// `delay`. The tooltip is kept inside the window.
pub fn tip_at<'a, M: 'a>(
    theme: &'a Theme,
    target: impl Into<Element<'a, M>>,
    content: impl Into<Element<'a, M>>,
    position: Position,
    delay: Duration,
) -> Element<'a, M> {
    tooltip(target, bubble(theme, content), position).gap(GAP).delay(delay).snap_within_viewport(true).into()
}

/// `target` with a text tooltip under it, after the usual delay.
pub fn tip<'a, M: 'a>(theme: &'a Theme, target: impl Into<Element<'a, M>>, label: impl Into<String>) -> Element<'a, M> {
    let label = text(label.into()).size(UI_SMALL).wrapping(Wrapping::None);
    tip_at(theme, target, label, Position::Bottom, DELAY)
}

/// `target` with a tooltip that names it and, when it has one, shows its
/// shortcut as key caps: the tooltip of an icon-only button.
pub fn tip_with_keys<'a, M: 'a>(
    theme: &'a Theme,
    target: impl Into<Element<'a, M>>,
    label: impl Into<String>,
    shortcut: Option<&str>,
) -> Element<'a, M> {
    let mut content =
        row![text(label.into()).size(UI_SMALL).wrapping(Wrapping::None)].spacing(SPACE_2).align_y(Alignment::Center);
    if let Some(shortcut) = shortcut {
        content = content.push(key_caps(theme, shortcut));
    }
    tip_at(theme, target, content, Position::Bottom, DELAY)
}
