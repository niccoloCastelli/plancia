//! One vocabulary for state.
//!
//! Every screen shows phase, health, sync and connection state through the
//! same six values, so green always means the same thing. The application
//! maps its own states onto a [`Status`] and supplies the label.

use iced::widget::canvas::{self, Frame, Geometry, LineDash, Path, Stroke};
use iced::widget::text::Wrapping;
use iced::widget::{row, text};
use iced::{Alignment, Element, Point, Rectangle, Renderer, mouse};

use crate::space::STATUS_DOT;
use crate::theme::{ColorToken, Theme};
use crate::typography::UI;

/// How something is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// Working as intended: Connected, Running, Ready, Healthy, Synced, Active.
    Ok,
    /// On its way to a settled state: Connecting, Pending, Progressing, Terminating.
    Progress,
    /// Works, but needs attention: Degraded, OutOfSync, restarts.
    Warning,
    /// Not working: Failed, CrashLoopBackOff, unreachable.
    Error,
    /// Off on purpose: Disconnected, Suspended, Completed, scaled to zero.
    Inactive,
    /// State cannot be determined.
    Unknown,
}

impl Status {
    pub const ALL: [Status; 6] =
        [Status::Ok, Status::Progress, Status::Warning, Status::Error, Status::Inactive, Status::Unknown];

    /// The colour of the status dot.
    pub const fn token(self) -> ColorToken {
        match self {
            Status::Ok => ColorToken::Success,
            Status::Progress => ColorToken::Info,
            Status::Warning => ColorToken::WarningText,
            Status::Error => ColorToken::Danger,
            Status::Inactive | Status::Unknown => ColorToken::TextMuted,
        }
    }

    /// A generic label, for when the caller has no more specific word.
    pub const fn label(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Progress => "In progress",
            Status::Warning => "Warning",
            Status::Error => "Error",
            Status::Inactive => "Inactive",
            Status::Unknown => "Unknown",
        }
    }

    /// The worse of two states, for rolling children up into a parent:
    /// Error, then Warning, Progress, Unknown, Ok, Inactive.
    pub fn worst(self, other: Status) -> Status {
        if self.severity() >= other.severity() { self } else { other }
    }

    const fn severity(self) -> u8 {
        match self {
            Status::Error => 5,
            Status::Warning => 4,
            Status::Progress => 3,
            Status::Unknown => 2,
            Status::Ok => 1,
            Status::Inactive => 0,
        }
    }
}

/// The shape of a status mark. With the colour it tells the states apart,
/// and it still does where colours are hard to see.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// A filled disc.
    Disc,
    /// A ring with a stroke this wide.
    Ring(f32),
    /// A thin dashed ring.
    Dashed,
}

impl Status {
    pub const fn shape(self) -> Shape {
        match self {
            Status::Ok | Status::Warning | Status::Error => Shape::Disc,
            Status::Progress => Shape::Ring(2.0),
            Status::Inactive => Shape::Ring(1.5),
            Status::Unknown => Shape::Dashed,
        }
    }
}

struct Mark {
    color: iced::Color,
    shape: Shape,
}

impl<M> canvas::Program<M> for Mark {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &iced::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let centre = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let radius = bounds.width.min(bounds.height) / 2.0;
        let ring = |width: f32| Path::circle(centre, radius - width / 2.0);
        match self.shape {
            Shape::Disc => frame.fill(&Path::circle(centre, radius), self.color),
            Shape::Ring(width) => {
                frame.stroke(&ring(width), Stroke::default().with_color(self.color).with_width(width))
            }
            Shape::Dashed => frame.stroke(
                &ring(1.0),
                Stroke { line_dash: LineDash { segments: &[2.0, 1.6], offset: 0 }, ..Stroke::default() }
                    .with_color(self.color)
                    .with_width(1.0),
            ),
        }
        vec![frame.into_geometry()]
    }
}

/// The mark of a status: a small shape in the status colour.
pub fn mark<'a, M: 'a>(theme: &'a Theme, status: Status) -> Element<'a, M> {
    iced::widget::canvas(Mark { color: theme.color(status.token()), shape: status.shape() })
        .width(STATUS_DOT)
        .height(STATUS_DOT)
        .into()
}

/// A status as it shows in tables and panels: its mark and a word, no
/// pill. The caller maps its own state to a [`Status`] and supplies the
/// word, e.g. the Kubernetes state itself.
pub fn status<'a, M: 'a>(theme: &'a Theme, status: Status, word: impl text::IntoFragment<'a>) -> Element<'a, M> {
    row![mark(theme, status), text(word).size(UI).color(theme.color(ColorToken::Text)).wrapping(Wrapping::None)]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worst_picks_the_more_severe_state() {
        assert_eq!(Status::Ok.worst(Status::Error), Status::Error);
        assert_eq!(Status::Warning.worst(Status::Progress), Status::Warning);
        assert_eq!(Status::Inactive.worst(Status::Ok), Status::Ok);
        assert_eq!(Status::ALL.into_iter().fold(Status::Inactive, Status::worst), Status::Error);
    }

    #[test]
    fn states_that_share_a_colour_differ_in_shape() {
        for a in Status::ALL {
            for b in Status::ALL {
                if a != b {
                    assert!(a.token() != b.token() || a.shape() != b.shape(), "{a:?} and {b:?} look the same");
                }
            }
        }
        assert_eq!(Status::Ok.shape(), Shape::Disc);
        assert_eq!(Status::Progress.shape(), Shape::Ring(2.0));
        assert_eq!(Status::Unknown.shape(), Shape::Dashed);
    }
}
