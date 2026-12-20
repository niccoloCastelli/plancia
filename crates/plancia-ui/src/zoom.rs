//! Zoom: everything in the window larger or smaller together.
//!
//! The level is a percentage and moves through [`LEVELS`]. The window is
//! drawn at [`factor`] times its normal scale, so widgets keep their sizes
//! in whole pixels and never know about it. [`wheel`] makes the wheel
//! change the level while Ctrl is held (Cmd on macOS).

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::{Element, Event, Length, Rectangle, Size, Vector, keyboard, mouse, window};

/// The levels a zoom command moves through, in percent.
pub const LEVELS: [u16; 9] = [75, 80, 90, 100, 110, 125, 150, 175, 200];

/// The level a window starts at.
pub const DEFAULT: u16 = 100;

/// How far a touchpad has to scroll, in pixels, for one step.
const PIXELS_A_STEP: f32 = 60.0;

/// A level as it may be used: whatever a settings file says is brought
/// between the smallest and the largest level.
pub fn level(percent: u16) -> u16 {
    percent.clamp(LEVELS[0], LEVELS[LEVELS.len() - 1])
}

/// The next level up, if there is one.
pub fn larger(percent: u16) -> Option<u16> {
    let now = level(percent);
    LEVELS.into_iter().find(|step| *step > now)
}

/// The next level down, if there is one.
pub fn smaller(percent: u16) -> Option<u16> {
    let now = level(percent);
    LEVELS.into_iter().rev().find(|step| *step < now)
}

/// What the window's scale is multiplied by at this level.
pub fn factor(percent: u16) -> f32 {
    f32::from(level(percent)) / 100.0
}

/// Wrap `content`, usually the whole window, so that turning the wheel
/// with Ctrl held (Cmd on macOS) asks for a step of zoom, `true` for
/// larger, and does not scroll what is under the pointer.
pub fn wheel<'a, M: 'a>(content: impl Into<Element<'a, M>>, on_turn: impl Fn(bool) -> M + 'a) -> Element<'a, M> {
    Element::new(Wheel { content: content.into(), on_turn: Box::new(on_turn) })
}

struct Wheel<'a, M> {
    content: Element<'a, M>,
    on_turn: Box<dyn Fn(bool) -> M + 'a>,
}

/// What the wrapper remembers between events.
#[derive(Default)]
struct Held {
    /// Whether the command key is down.
    command: bool,
    /// Pixels scrolled by a touchpad that did not make a step yet.
    turned: f32,
}

impl Held {
    /// The steps a turn of the wheel asks for: one for each notch of a
    /// mouse wheel, one for every [`PIXELS_A_STEP`] of a touchpad.
    fn steps(&mut self, delta: mouse::ScrollDelta) -> Option<bool> {
        match delta {
            mouse::ScrollDelta::Lines { y, .. } => (y != 0.0).then_some(y > 0.0),
            mouse::ScrollDelta::Pixels { y, .. } => {
                self.turned += y;
                if self.turned.abs() < PIXELS_A_STEP {
                    return None;
                }
                let up = self.turned > 0.0;
                self.turned = 0.0;
                Some(up)
            }
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Wheel<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Held>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Held::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let held = tree.state.downcast_mut::<Held>();
        match event {
            Event::Keyboard(
                keyboard::Event::ModifiersChanged(modifiers)
                | keyboard::Event::KeyPressed { modifiers, .. }
                | keyboard::Event::KeyReleased { modifiers, .. },
            ) => {
                held.command = modifiers.command();
                if !held.command {
                    held.turned = 0.0;
                }
            }
            // A key released while another window had the keyboard is
            // never reported.
            Event::Window(window::Event::Unfocused) => *held = Held::default(),
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if held.command => {
                if let Some(up) = held.steps(*delta) {
                    shell.publish((self.on_turn)(up));
                }
                shell.capture_event();
                return;
            }
            _ => {}
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::{Space, scrollable};
    use iced_test::Simulator;

    use super::*;

    #[test]
    fn the_levels_step_up_and_down_and_stop_at_the_ends() {
        assert_eq!(larger(100), Some(110));
        assert_eq!(smaller(100), Some(90));
        assert_eq!(larger(175), Some(200));
        assert_eq!(larger(200), None);
        assert_eq!(smaller(75), None);
        // A level between two steps, as a hand-edited file may have.
        assert_eq!(larger(120), Some(125));
        assert_eq!(smaller(120), Some(110));
        // Up and then down comes back, from every level.
        for step in LEVELS {
            if let Some(up) = larger(step) {
                assert_eq!(smaller(up), Some(step));
            }
        }
        assert!(LEVELS.contains(&DEFAULT));
    }

    #[test]
    fn a_level_out_of_range_is_brought_back() {
        assert_eq!(level(0), 75);
        assert_eq!(level(1000), 200);
        assert_eq!(factor(0), 0.75);
        assert_eq!(factor(125), 1.25);
        assert_eq!(factor(100), 1.0);
        assert_eq!(larger(0), Some(80));
        assert_eq!(smaller(1000), Some(175));
    }

    #[test]
    fn a_touchpad_steps_once_for_a_stretch_of_scrolling() {
        let mut held = Held::default();
        let pixels = |y| mouse::ScrollDelta::Pixels { x: 0.0, y };
        assert_eq!(held.steps(pixels(25.0)), None);
        assert_eq!(held.steps(pixels(25.0)), None);
        assert_eq!(held.steps(pixels(25.0)), Some(true));
        assert_eq!(held.steps(pixels(-30.0)), None);
        assert_eq!(held.steps(pixels(-40.0)), Some(false));
        let lines = |y| mouse::ScrollDelta::Lines { x: 0.0, y };
        assert_eq!(held.steps(lines(1.0)), Some(true));
        assert_eq!(held.steps(lines(-3.0)), Some(false));
        assert_eq!(held.steps(lines(0.0)), None);
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Said {
        Zoom(bool),
        Scrolled,
    }

    fn page<'a>() -> Element<'a, Said> {
        let tall = Space::new().width(Length::Fill).height(2000.0);
        wheel(scrollable(tall).on_scroll(|_| Said::Scrolled).height(Length::Fill), Said::Zoom)
    }

    fn turn(y: f32) -> Event {
        Event::Mouse(mouse::Event::WheelScrolled { delta: mouse::ScrollDelta::Lines { x: 0.0, y } })
    }

    fn modifiers(modifiers: keyboard::Modifiers) -> Event {
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers))
    }

    #[test]
    fn the_wheel_zooms_while_ctrl_is_held_and_scrolls_otherwise() {
        let mut ui = Simulator::with_size(iced::Settings::default(), Size::new(400.0, 300.0), page());
        ui.point_at(iced::Point::new(200.0, 150.0));

        // Without Ctrl the page scrolls.
        let _ = ui.simulate([turn(-1.0)]);
        // With it the wheel zooms and the page stays where it is.
        let _ = ui.simulate([modifiers(keyboard::Modifiers::COMMAND), turn(1.0), turn(-1.0)]);
        // Once it is released the wheel scrolls again.
        let _ = ui.simulate([modifiers(keyboard::Modifiers::empty()), turn(-1.0)]);
        // Ctrl held when the window loses the keyboard is forgotten.
        let _ =
            ui.simulate([modifiers(keyboard::Modifiers::COMMAND), Event::Window(window::Event::Unfocused), turn(-1.0)]);

        let said: Vec<Said> = ui.into_messages().collect();
        assert_eq!(said, [Said::Scrolled, Said::Zoom(true), Said::Zoom(false), Said::Scrolled, Said::Scrolled]);
    }
}
