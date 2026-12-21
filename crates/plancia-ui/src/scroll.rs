//! Scrollbars: one place for their size and for when they show.
//!
//! In iced the width of a scrollbar belongs to the scrollable's direction,
//! not to its style, so a scrollable takes both from here:
//!
//! ```ignore
//! scrollable(content).direction(scroll::vertical()).style(scroll::style(theme))
//! ```
//!
//! The bar is 8 px wide with no track and a fully rounded thumb. The thumb
//! shows only while the pointer is over the scrolling area (so also while
//! the wheel scrolls it) or while it is dragged, and never when the content
//! fits. A widget that draws its own scrollbar follows the same rules
//! through [`WIDTH`], [`MIN_THUMB`], [`thumb`] and [`thumb_color`].

use iced::Color;
use iced::widget::scrollable::{self, Direction, Scrollbar};

use crate::space::RADIUS_FULL;
use crate::theme::{ColorToken as T, Theme};

/// Width of a scrollbar and of its thumb.
pub const WIDTH: f32 = crate::space::SCROLLBAR_WIDTH;
/// The shortest a thumb gets, however long the content. iced's own
/// scrollable does not take a minimum (its thumb goes down to 2 px); this
/// is for the widgets that draw their scrollbar themselves.
pub const MIN_THUMB: f32 = 24.0;

fn bar() -> Scrollbar {
    Scrollbar::new().width(WIDTH).scroller_width(WIDTH)
}

/// Scrolls up and down.
pub fn vertical() -> Direction {
    Direction::Vertical(bar())
}

/// Scrolls sideways.
pub fn horizontal() -> Direction {
    Direction::Horizontal(bar())
}

/// Scrolls both ways.
pub fn both() -> Direction {
    Direction::Both { vertical: bar(), horizontal: bar() }
}

/// How visible a scrollbar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// The pointer is elsewhere, or the content fits: nothing is drawn.
    Hidden,
    /// The pointer is over the scrolling area.
    Resting,
    /// The pointer is over the bar, or drags its thumb.
    Active,
}

/// The colour of a thumb, or `None` when it is not drawn.
pub fn thumb_color(theme: &Theme, show: Show) -> Option<Color> {
    match show {
        Show::Hidden => None,
        Show::Resting => Some(theme.color(T::BorderStrong)),
        Show::Active => Some(theme.color(T::TextMuted)),
    }
}

/// Where the thumb sits in a track of `track` px, for `content` px of
/// content seen through `viewport` px and scrolled by `offset`: its start
/// and its length. `None` when the content fits and there is no thumb.
pub fn thumb(viewport: f32, content: f32, offset: f32, track: f32) -> Option<(f32, f32)> {
    if content <= viewport || viewport <= 0.0 || track <= 0.0 {
        return None;
    }
    let length = (track * viewport / content).max(MIN_THUMB).min(track);
    let travelled = (offset / (content - viewport)).clamp(0.0, 1.0);
    Some(((track - length) * travelled, length))
}

/// The style of every scrollable: no track, a rounded thumb drawn as
/// [`Show`] says.
pub fn style(theme: &Theme) -> impl Fn(&iced::Theme, scrollable::Status) -> scrollable::Style + '_ {
    use scrollable::Status;
    move |base, status| {
        let mut style = scrollable::default(base, status);
        // (over the bar or dragging it, content fits) for each direction.
        let (over, vertical, horizontal) = match status {
            Status::Active { .. } => (false, (false, true), (false, true)),
            Status::Hovered {
                is_horizontal_scrollbar_hovered,
                is_vertical_scrollbar_hovered,
                is_horizontal_scrollbar_disabled,
                is_vertical_scrollbar_disabled,
            } => (
                true,
                (is_vertical_scrollbar_hovered, is_vertical_scrollbar_disabled),
                (is_horizontal_scrollbar_hovered, is_horizontal_scrollbar_disabled),
            ),
            Status::Dragged {
                is_horizontal_scrollbar_dragged,
                is_vertical_scrollbar_dragged,
                is_horizontal_scrollbar_disabled,
                is_vertical_scrollbar_disabled,
            } => (
                true,
                (is_vertical_scrollbar_dragged, is_vertical_scrollbar_disabled),
                (is_horizontal_scrollbar_dragged, is_horizontal_scrollbar_disabled),
            ),
        };
        let show = |(active, fits): (bool, bool)| match (over && !fits, active) {
            (false, _) => Show::Hidden,
            (true, false) => Show::Resting,
            (true, true) => Show::Active,
        };
        for (rail, state) in [(&mut style.vertical_rail, vertical), (&mut style.horizontal_rail, horizontal)] {
            rail.background = None;
            rail.border = iced::border::rounded(RADIUS_FULL);
            rail.scroller.background = thumb_color(theme, show(state)).unwrap_or(Color::TRANSPARENT).into();
            rail.scroller.border = iced::border::rounded(RADIUS_FULL);
        }
        style
    }
}

/// [`style`] for a short list whose scrolling would otherwise go
/// unnoticed: the thumb also shows while the pointer is elsewhere,
/// whenever there is more than fits.
pub fn style_shown(theme: &Theme) -> impl Fn(&iced::Theme, scrollable::Status) -> scrollable::Style + '_ {
    let usual = style(theme);
    move |base, status| {
        let mut style = usual(base, status);
        if let scrollable::Status::Active { is_vertical_scrollbar_disabled: false, .. } = status {
            style.vertical_rail.scroller.background =
                thumb_color(theme, Show::Resting).unwrap_or(Color::TRANSPARENT).into();
        }
        style
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_has_a_minimum_length_and_stays_in_its_track() {
        // Content that fits has no thumb.
        assert_eq!(thumb(400.0, 400.0, 0.0, 400.0), None);
        assert_eq!(thumb(400.0, 100.0, 0.0, 400.0), None);
        // Half the content in view: half the track.
        assert_eq!(thumb(400.0, 800.0, 0.0, 400.0), Some((0.0, 200.0)));
        assert_eq!(thumb(400.0, 800.0, 400.0, 400.0), Some((200.0, 200.0)));
        // A very long list keeps a thumb that can be grabbed, and its end
        // meets the end of the track.
        let (start, length) = thumb(400.0, 400_000.0, 399_600.0, 400.0).unwrap();
        assert_eq!(length, MIN_THUMB);
        assert_eq!(start + length, 400.0);
        // A scroll past either end is held.
        assert_eq!(thumb(400.0, 800.0, -50.0, 400.0), Some((0.0, 200.0)));
        assert_eq!(thumb(400.0, 800.0, 9_999.0, 400.0), Some((200.0, 200.0)));
        // A track shorter than the minimum is filled.
        assert_eq!(thumb(10.0, 1_000.0, 0.0, 10.0), Some((0.0, 10.0)));
    }

    #[test]
    fn the_thumb_shows_only_under_the_pointer_and_when_there_is_something_to_scroll() {
        use scrollable::Status;
        for theme in [Theme::dark(), Theme::light()] {
            let base = iced::Theme::Dark;
            let paint = |status| {
                let style = style(theme)(&base, status);
                (style.vertical_rail.scroller.background, style.horizontal_rail.scroller.background)
            };
            let hidden = iced::Background::Color(Color::TRANSPARENT);
            let resting = iced::Background::Color(theme.color(T::BorderStrong));
            let active = iced::Background::Color(theme.color(T::TextMuted));
            let away =
                Status::Active { is_horizontal_scrollbar_disabled: false, is_vertical_scrollbar_disabled: false };
            assert_eq!(paint(away), (hidden, hidden));
            let over = |on_bar, fits| Status::Hovered {
                is_horizontal_scrollbar_hovered: false,
                is_vertical_scrollbar_hovered: on_bar,
                is_horizontal_scrollbar_disabled: true,
                is_vertical_scrollbar_disabled: fits,
            };
            assert_eq!(paint(over(false, false)), (resting, hidden));
            assert_eq!(paint(over(true, false)), (active, hidden));
            assert_eq!(paint(over(false, true)), (hidden, hidden), "content that fits has no thumb");
            let dragged = Status::Dragged {
                is_horizontal_scrollbar_dragged: false,
                is_vertical_scrollbar_dragged: true,
                is_horizontal_scrollbar_disabled: false,
                is_vertical_scrollbar_disabled: false,
            };
            assert_eq!(paint(dragged), (active, resting));
            // No track in any state.
            assert!(style(theme)(&base, dragged).vertical_rail.background.is_none());
        }
    }
}
