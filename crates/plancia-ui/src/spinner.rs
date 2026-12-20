//! The spinner: the `loader-circle` icon, turning. It says that something
//! is being waited for: a list that loads, a request that is out, an
//! operation that runs.
//!
//! [`crate::widget::icon`] draws it wherever the icon is asked for, so
//! every spinner of the app turns. It turns by itself: while it is on
//! screen it asks for the next frame and draws the icon at the angle of
//! that moment. Nothing of the application is rebuilt for it, and nothing
//! is asked for once it is gone.

use std::sync::OnceLock;
use std::time::Instant;

use iced::advanced::svg::{Renderer as _, Svg};
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer};
use iced::{Color, Element, Event, Length, Radians, Rectangle, Size, window};

use crate::icon::Icon;

/// How long one turn takes, in milliseconds.
pub const TURN_MILLIS: u128 = 1000;

/// The angle of every spinner `elapsed` milliseconds after the first was
/// drawn: a whole turn, clockwise, every [`TURN_MILLIS`].
pub fn angle_after(elapsed: u128) -> Radians {
    Radians((elapsed % TURN_MILLIS) as f32 / TURN_MILLIS as f32 * std::f32::consts::TAU)
}

/// The angle now. All spinners turn together.
fn angle() -> Radians {
    static START: OnceLock<Instant> = OnceLock::new();
    angle_after(START.get_or_init(Instant::now).elapsed().as_millis())
}

/// A spinner of this size and colour.
pub fn spinner<'a, M: 'a>(size: f32, color: Color) -> Element<'a, M> {
    Element::new(Spinner { size, color })
}

struct Spinner {
    size: f32,
    color: Color,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Spinner {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.resolve(self.size, self.size, Size::new(self.size, self.size)))
    }

    fn update(
        &mut self,
        _tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        // Each frame asks for the next, for as long as it can be seen.
        if matches!(event, Event::Window(window::Event::RedrawRequested(_))) && layout.bounds().intersects(viewport) {
            shell.request_redraw();
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(visible) = bounds.intersection(viewport) else { return };
        let icon = Svg::new(Icon::LoaderCircle.handle()).color(self.color).rotation(angle());
        renderer.draw_svg(icon, bounds, visible);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spinner_makes_a_whole_turn_every_second() {
        assert_eq!(angle_after(0).0, 0.0);
        assert!((angle_after(250).0 - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((angle_after(500).0 - std::f32::consts::PI).abs() < 1e-5);
        assert_eq!(angle_after(1000).0, 0.0, "and starts again");
        assert_eq!(angle_after(3250).0, angle_after(250).0);
    }
}
