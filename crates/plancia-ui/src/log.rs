//! The log viewer: lines in the monospace face, one per row, as many as
//! there are without costing more than the ones in view.
//!
//! Like the table it keeps no state: the application holds the scroll
//! offset it reports and hands it back. Lines are not wrapped and the view
//! scrolls sideways, unless `wrap` is set: then the last
//! [`WRAPPED_LINES`] lines are laid out whole, since wrapped lines have
//! no height that is known before they are drawn.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Id, Space, column, container, responsive, row, scrollable, text};
use iced::{Element, Length, Padding};

use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style};

/// How many of the last lines show while lines are wrapped.
pub const WRAPPED_LINES: usize = 500;
/// Lines built above and below the visible ones.
const OVERSCAN: usize = 10;
/// The advance of a character of the monospace face, as a share of its size.
const ADVANCE: f32 = 0.6;

/// One line of a log, as it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Line<'a> {
    /// The time of day the line was written, when times show.
    pub clock: Option<&'a str>,
    /// Where the line comes from, when several logs are read together.
    pub source: Option<Cow<'a, str>>,
    pub text: &'a str,
}

/// What a scroll of the view reports: the vertical offset, the height of
/// what shows, and whether the end of the log is in view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scrolled {
    pub offset: f32,
    pub viewport: f32,
    pub at_end: bool,
}

/// The lines to build for a viewport `height` pixels tall scrolled down by
/// `offset`, out of `lines`.
pub fn visible(offset: f32, height: f32, lines: usize) -> std::ops::Range<usize> {
    let total = lines as f32 * CODE_LINE_HEIGHT;
    let offset = offset.clamp(0.0, (total - height).max(0.0));
    let first = (offset / CODE_LINE_HEIGHT).floor() as usize;
    let count = (height / CODE_LINE_HEIGHT).ceil() as usize + 1;
    first.saturating_sub(OVERSCAN).min(lines)..(first + count + OVERSCAN).min(lines)
}

/// A view of `lines` lines. `line` returns one of them and is only called
/// for those in view; `longest` is the length in characters of the longest
/// line, source and time included, which sets how far the view scrolls
/// sideways. `id` names the scrolling body, so the application can keep it
/// at the end while it follows the log.
#[allow(clippy::too_many_arguments)]
pub fn log_view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    lines: usize,
    line: impl Fn(usize) -> Line<'a> + 'a,
    longest: usize,
    wrap: bool,
    offset: f32,
    id: Id,
    on_scroll: impl Fn(Scrolled) -> M + Clone + 'a,
) -> Element<'a, M> {
    let draw = move |at: usize, wrap: bool| -> Element<'a, M> {
        let Line { clock, source, text: content } = line(at);
        let mono = |value: Cow<'a, str>, token: T| {
            text(value).size(MONO).font(font::MONO).color(theme.color(token)).wrapping(Wrapping::None)
        };
        let mut parts = row![].spacing(SPACE_2);
        if let Some(clock) = clock {
            parts = parts.push(mono(Cow::Borrowed(clock), T::TextMuted));
        }
        if let Some(source) = source {
            parts = parts.push(mono(source, T::AccentText));
        }
        let body = mono(Cow::Borrowed(content), T::Text);
        if wrap {
            parts.push(body.wrapping(Wrapping::WordOrGlyph).width(Length::Fill)).into()
        } else {
            parts.push(body).height(CODE_LINE_HEIGHT).into()
        }
    };
    let padding = Padding::from([SPACE_2, SPACE_3]);
    let body = responsive(move |size| {
        let on_scroll = on_scroll.clone();
        let report = move |viewport: scrollable::Viewport| {
            let (offset, height) = (viewport.absolute_offset().y, viewport.bounds().height);
            on_scroll(Scrolled {
                offset,
                viewport: height,
                at_end: offset + height >= viewport.content_bounds().height - 2.0,
            })
        };
        if wrap {
            let first = lines.saturating_sub(WRAPPED_LINES);
            let content =
                column((first..lines).map(|at| draw(at, true))).spacing(2).padding(padding).width(Length::Fill);
            return scrollable(content)
                .id(id.clone())
                .direction(crate::scroll::vertical())
                .width(Length::Fill)
                .height(Length::Fill)
                .on_scroll(report)
                .style(style::scroll(theme))
                .into();
        }
        let range = visible(offset, size.height, lines);
        let above = range.start as f32 * CODE_LINE_HEIGHT;
        let below = (lines - range.end) as f32 * CODE_LINE_HEIGHT;
        let mut content = column![Space::new().height(above)];
        for at in range {
            content = content.push(draw(at, false));
        }
        let width = (longest as f32 * MONO * ADVANCE + 2.0 * SPACE_3).max(size.width);
        let content = container(content.push(Space::new().height(below))).padding(padding).width(width);
        scrollable(content)
            .id(id.clone())
            .direction(crate::scroll::both())
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(report)
            .style(style::scroll(theme))
            .into()
    });
    container(body).width(Length::Fill).height(Length::Fill).style(style::code_frame(theme)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_lines_in_view_are_built() {
        // 10,000 lines of 18 px in 360 px: 20 in view, one more, ten on each side.
        assert_eq!(visible(0.0, 360.0, 10_000), 0..31);
        assert_eq!(visible(18.0 * 5000.0, 360.0, 10_000), 4990..5031);
        // At the end, and with an offset left from a longer log.
        assert_eq!(visible(1.0e9, 360.0, 10_000), 9970..10_000);
        assert_eq!(visible(0.0, 360.0, 3), 0..3);
        assert_eq!(visible(50.0, 360.0, 0), 0..0);
    }
}
