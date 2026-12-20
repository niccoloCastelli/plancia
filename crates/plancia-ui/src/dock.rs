//! A dock: a panel along the bottom of a page, under a strip of tabs, that
//! can be made taller or lower by dragging its top edge, collapsed to the
//! strip, or maximised over the page.
//!
//! The application keeps a [`State`] (the height survives closing and
//! opening the dock) and a [`Mode`], forwards the [`Event`]s the edge sends
//! to [`State::update`], and builds the whole with [`dock`]: the page, and
//! under it the strip (a [`crate::widget::tab_bar`] with [`controls`] at
//! its right) and the content of the active tab.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::{Space, button, column, container, mouse_area, row, stack};
use iced::{Element, Event as IcedEvent, Length, Rectangle, Size, Vector};

use crate::icon::Icon;
use crate::space::*;
use crate::style::{self, Btn};
use crate::theme::{ColorToken as T, Theme};
use crate::widget;

/// How much of the dock shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// The page above, the dock at its height below.
    #[default]
    Open,
    /// Only the strip of tabs.
    Collapsed,
    /// The dock takes the whole area; the page is not shown.
    Maximised,
}

/// What the pointer or the keyboard did to a dock's top edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The pointer is over the edge, or left it.
    Hover(bool),
    /// The edge was pressed: a drag starts.
    Grab,
    /// The pointer moved to this y while dragging.
    Drag(f32),
    /// The button was released.
    Drop,
    /// The edge was double-clicked: back to the default height.
    Reset,
    /// The keyboard moved the edge: taller by this much, lower if negative.
    Step(f32),
}

/// The height of a dock and the drag in progress, if any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    /// The height the user asked for; [`State::height_in`] fits it.
    height: f32,
    hovered: bool,
    /// The y where the drag started (known from its first move) and the
    /// height at that moment.
    drag: Option<(Option<f32>, f32)>,
}

impl Default for State {
    fn default() -> Self {
        Self { height: DOCK_HEIGHT, hovered: false, drag: None }
    }
}

/// The tallest a dock may be in an area `room` pixels tall: whatever
/// leaves [`DOCK_PAGE_MIN`] to the page; but at least its minimum, in an
/// area too low for both.
pub fn max_height(room: f32) -> f32 {
    (room - DOCK_PAGE_MIN).max(DOCK_MIN_HEIGHT)
}

impl State {
    /// A dock of this height, as it was kept from an earlier run; never
    /// lower than the minimum. An area caps it when it is drawn.
    pub fn with_height(height: f32) -> Self {
        Self { height: height.max(DOCK_MIN_HEIGHT), ..Self::default() }
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn is_hovered(&self) -> bool {
        self.hovered
    }

    /// The height asked for, before fitting it to an area.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// The height to draw in an area `room` pixels tall, strip included.
    pub fn height_in(&self, room: f32) -> f32 {
        self.height.clamp(DOCK_MIN_HEIGHT, max_height(room))
    }

    /// Apply an event. `room` is the height of the area the page and the
    /// dock share, which bounds the height.
    pub fn update(&mut self, event: Event, room: f32) {
        match event {
            Event::Hover(hovered) => self.hovered = hovered,
            Event::Grab => self.drag = Some((None, self.height_in(room))),
            Event::Drag(y) => {
                if let Some((anchor, start)) = &mut self.drag {
                    // The edge is on top: moving up makes the dock taller.
                    let anchor = *anchor.get_or_insert(y);
                    self.height = (*start + anchor - y).clamp(DOCK_MIN_HEIGHT, max_height(room));
                }
            }
            Event::Drop => self.drag = None,
            Event::Reset => {
                self.height = DOCK_HEIGHT;
                self.drag = None;
            }
            Event::Step(by) => {
                self.height = (self.height_in(room) + by).clamp(DOCK_MIN_HEIGHT, max_height(room));
            }
        }
    }
}

/// The widget ids of the resize edge and of the two buttons of
/// [`controls`], for tests.
pub const HANDLE_ID: &str = "dock-resize";
pub const COLLAPSE_ID: &str = "dock-collapse";
pub const MAXIMISE_ID: &str = "dock-maximise";

/// The two buttons at the right of a dock's strip: collapse to the strip
/// or expand again, and maximise or restore. `on_mode` wraps the mode a
/// press asks for.
pub fn controls<'a, M: Clone + 'a>(theme: &'a Theme, mode: Mode, on_mode: impl Fn(Mode) -> M) -> Element<'a, M> {
    let control = |glyph: Icon, tip: &'static str, id: &'static str, to: Mode| {
        let b = button(container(widget::icon(theme, glyph, ICON_MD, T::TextSecondary)).id(id).center(Length::Fill))
            .width(CONTROL_HEIGHT)
            .height(CONTROL_HEIGHT)
            .padding(0)
            .style(style::btn(theme, Btn::Ghost))
            .on_press(on_mode(to));
        crate::tip::tip(theme, b, tip)
    };
    let collapse = match mode {
        Mode::Collapsed => control(Icon::ChevronUp, "Expand the dock", COLLAPSE_ID, Mode::Open),
        _ => control(Icon::ChevronDown, "Collapse the dock to its tabs", COLLAPSE_ID, Mode::Collapsed),
    };
    let maximise = match mode {
        Mode::Maximised => control(Icon::WindowRestore, "Restore the dock", MAXIMISE_ID, Mode::Open),
        _ => control(Icon::Maximize, "Maximise the dock", MAXIMISE_ID, Mode::Maximised),
    };
    row![collapse, maximise].spacing(SPACE_1).into()
}

/// `page` with the dock under it, in an area `room` pixels tall: `strip`
/// (the tabs) and, unless the dock is collapsed, `content` (the active
/// tab) below it. A maximised dock takes the whole area and `page` is not
/// shown. `on_event` wraps what the top edge reports.
#[allow(clippy::too_many_arguments)]
pub fn dock<'a, M: Clone + 'a>(
    theme: &'a Theme,
    state: &State,
    mode: Mode,
    room: f32,
    on_event: impl Fn(Event) -> M + 'a,
    page: impl Into<Element<'a, M>>,
    strip: impl Into<Element<'a, M>>,
    content: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let fill = |element: Element<'a, M>| container(element).width(Length::Fill).height(Length::Fill);
    match mode {
        Mode::Maximised => column![strip.into(), fill(content.into())].into(),
        Mode::Collapsed => column![fill(page.into()), widget::divider_h(theme), strip.into()].into(),
        Mode::Open => {
            let active = state.is_hovered() || state.is_dragging();
            // The line is the dock's top border; it thickens under the pointer.
            let line = container(Space::new())
                .width(Length::Fill)
                .height(if active { 2.0 } else { BORDER_WIDTH })
                .style(style::resize_line(theme, state.is_hovered(), state.is_dragging()));
            let edge = mouse_area(container(line).id(HANDLE_ID).width(Length::Fill).height(DOCK_HANDLE))
                .interaction(mouse::Interaction::ResizingVertically)
                .on_enter(on_event(Event::Hover(true)))
                .on_exit(on_event(Event::Hover(false)))
                .on_press(on_event(Event::Grab))
                .on_double_click(on_event(Event::Reset));
            let body = column![Space::new().height(BORDER_WIDTH), strip.into(), fill(content.into())];
            // The edge lies over the top of the strip: it takes no room.
            let docked = stack![body, column![edge]].width(Length::Fill).height(state.height_in(room));
            let whole = column![fill(page.into()), docked];
            if !state.is_dragging() {
                return whole.into();
            }
            // While dragging, the whole area follows the pointer, so the
            // drag goes on when the pointer leaves the edge.
            let tracker = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
                .interaction(mouse::Interaction::ResizingVertically)
                .on_release(on_event(Event::Drop))
                .on_move(move |point| on_event(Event::Drag(point.y)));
            stack![whole, tracker].into()
        }
    }
}

/// Wrap `content` so that the application hears a press of the left
/// button anywhere in it, also one a widget inside took for itself (a
/// terminal, a text field): the way to know that the pointer gave the
/// keyboard to something in there.
pub fn pressed<'a, M: Clone + 'a>(content: impl Into<Element<'a, M>>, on_press: M) -> Element<'a, M> {
    Element::new(Pressed { content: content.into(), on_press })
}

struct Pressed<'a, M> {
    content: Element<'a, M>,
    on_press: M,
}

impl<M: Clone> Widget<M, iced::Theme, iced::Renderer> for Pressed<'_, M> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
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
        self.content.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &IcedEvent,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        if matches!(event, IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)))
            && cursor.is_over(layout.bounds())
        {
            shell.publish(self.on_press.clone());
        }
        self.content.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_height_stays_between_its_limits() {
        // Whatever leaves 160 px to the page above.
        assert_eq!(max_height(760.0), 600.0);
        // An area too low for both keeps the dock at its minimum.
        assert_eq!(max_height(200.0), DOCK_MIN_HEIGHT);

        let mut state = State::default();
        assert_eq!(state.height_in(760.0), DOCK_HEIGHT);
        assert_eq!(state.height_in(400.0), 240.0, "fitted to the area without forgetting the height");
        assert_eq!(state.height(), DOCK_HEIGHT);

        // Dragging up makes it taller, by the distance from where the drag began.
        state.update(Event::Grab, 760.0);
        assert!(state.is_dragging());
        state.update(Event::Drag(480.0), 760.0);
        assert_eq!(state.height(), DOCK_HEIGHT, "the first move only sets the anchor");
        state.update(Event::Drag(380.0), 760.0);
        assert_eq!(state.height(), DOCK_HEIGHT + 100.0);
        state.update(Event::Drag(-500.0), 760.0);
        assert_eq!(state.height(), 600.0, "the page above keeps its minimum");
        state.update(Event::Drag(2000.0), 760.0);
        assert_eq!(state.height(), DOCK_MIN_HEIGHT, "no lower than the minimum");
        state.update(Event::Drop, 760.0);
        assert!(!state.is_dragging());

        // A move without a grab does nothing; the keys step; a double click resets.
        state.update(Event::Drag(100.0), 760.0);
        assert_eq!(state.height(), DOCK_MIN_HEIGHT);
        state.update(Event::Step(DOCK_KEY_STEP), 760.0);
        assert_eq!(state.height(), DOCK_MIN_HEIGHT + DOCK_KEY_STEP);
        state.update(Event::Step(-1000.0), 760.0);
        assert_eq!(state.height(), DOCK_MIN_HEIGHT);
        state.update(Event::Reset, 760.0);
        assert_eq!(state.height(), DOCK_HEIGHT);
        state.update(Event::Hover(true), 760.0);
        assert!(state.is_hovered());

        // A height kept from an earlier run: never under the minimum, and
        // fitted to the area it is drawn in.
        assert_eq!(State::with_height(40.0).height(), DOCK_MIN_HEIGHT);
        let tall = State::with_height(2000.0);
        assert_eq!((tall.height(), tall.height_in(760.0)), (2000.0, 600.0));
    }
}
