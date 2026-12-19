//! A drawer: a panel that lies over the right of a page and can be made
//! wider or narrower by dragging its left edge.
//!
//! The application keeps a [`State`] (the width survives closing and
//! opening the drawer), forwards the [`Event`]s the drawer sends to
//! [`State::update`], and puts [`layer`] as the top layer of a stack over
//! the page. Everything under the drawer is shielded from the pointer: a
//! click in the drawer is, to the page below, a click somewhere else.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::{Space, container, mouse_area, row, stack};
use iced::{Element, Event as IcedEvent, Length, Rectangle, Size, Vector};

use crate::space::*;
use crate::style;
use crate::theme::Theme;

/// What the pointer did to a drawer's edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The pointer is over the edge, or left it.
    Hover(bool),
    /// The edge was pressed: a drag starts.
    Grab,
    /// The pointer moved to this x while dragging.
    Drag(f32),
    /// The button was released.
    Drop,
    /// The edge was double-clicked: back to the default width.
    Reset,
    /// The keyboard moved the edge: wider by this much, narrower if negative.
    Step(f32),
}

/// The width of a drawer and the drag in progress, if any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    /// The width the user asked for; [`State::width_in`] fits it to a page.
    width: f32,
    hovered: bool,
    /// The x where the drag started (known from its first move) and the
    /// width at that moment.
    drag: Option<(Option<f32>, f32)>,
}

impl Default for State {
    fn default() -> Self {
        Self { width: SIDE_PANEL_WIDTH, hovered: false, drag: None }
    }
}

/// The widest a drawer may be over a page `page` pixels wide: 70 % of it,
/// and never so wide that less than [`SIDE_PANEL_PAGE_MIN`] of the page
/// shows; but at least the minimum width, on a page too narrow for both.
pub fn max_width(page: f32) -> f32 {
    (page * SIDE_PANEL_MAX_SHARE).min(page - SIDE_PANEL_PAGE_MIN).max(SIDE_PANEL_MIN_WIDTH)
}

impl State {
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn is_hovered(&self) -> bool {
        self.hovered
    }

    /// The width asked for, before fitting it to a page.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// The width to draw over a page `page` pixels wide.
    pub fn width_in(&self, page: f32) -> f32 {
        self.width.clamp(SIDE_PANEL_MIN_WIDTH, max_width(page))
    }

    /// Apply an event. `page` is the width of the page the drawer lies
    /// over, which bounds the width while dragging.
    pub fn update(&mut self, event: Event, page: f32) {
        match event {
            Event::Hover(hovered) => self.hovered = hovered,
            Event::Grab => self.drag = Some((None, self.width_in(page))),
            Event::Drag(x) => {
                if let Some((anchor, start)) = &mut self.drag {
                    // The edge is on the left: moving left widens.
                    let anchor = *anchor.get_or_insert(x);
                    self.width = (*start + anchor - x).clamp(SIDE_PANEL_MIN_WIDTH, max_width(page));
                }
            }
            Event::Drop => self.drag = None,
            Event::Reset => {
                self.width = SIDE_PANEL_WIDTH;
                self.drag = None;
            }
            Event::Step(by) => {
                self.width = (self.width_in(page) + by).clamp(SIDE_PANEL_MIN_WIDTH, max_width(page));
            }
        }
    }
}

/// The drawer as a layer for a stack over the page: `content` on the
/// right, `state.width_in(page)` wide, with the resize edge on its left.
/// `on_event` wraps what the edge reports.
pub fn layer<'a, M: Clone + 'a>(
    theme: &'a Theme,
    state: &State,
    page: f32,
    on_event: impl Fn(Event) -> M + 'a,
    content: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let active = state.is_hovered() || state.is_dragging();
    // The line is the drawer's border; it thickens under the pointer.
    let line = container(Space::new())
        .width(if active { 2.0 } else { BORDER_WIDTH })
        .height(Length::Fill)
        .style(style::resize_line(theme, state.is_hovered(), state.is_dragging()));
    let edge =
        mouse_area(container(line).width(RESIZE_HANDLE_WIDTH).height(Length::Fill).align_right(RESIZE_HANDLE_WIDTH))
            .interaction(mouse::Interaction::ResizingHorizontally)
            .on_enter(on_event(Event::Hover(true)))
            .on_exit(on_event(Event::Hover(false)))
            .on_press(on_event(Event::Grab))
            .on_double_click(on_event(Event::Reset));
    let panel = container(content).width(state.width_in(page)).height(Length::Fill);
    let drawer = row![Space::new().width(Length::Fill), edge, shield(panel)].height(Length::Fill);
    if !state.is_dragging() {
        return drawer.into();
    }
    // While dragging, the whole page follows the pointer, so the drag
    // goes on when the pointer leaves the edge.
    let tracker = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
        .interaction(mouse::Interaction::ResizingHorizontally)
        .on_release(on_event(Event::Drop))
        .on_move(move |point| on_event(Event::Drag(point.x)));
    stack![drawer, tracker].into()
}

/// Wrap `content` so that the pointer over it does not reach the layers
/// below it in a stack. Unlike `iced::widget::opaque` a press is not
/// swallowed: the layers below still hear it, as a press outside
/// themselves, so a text field there gives up the keyboard focus.
pub fn shield<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    Element::new(Shield { content: content.into() })
}

struct Shield<'a, M> {
    content: Element<'a, M>,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Shield<'_, M> {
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
        let interaction = self.content.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer);
        // Any interaction but `None` tells a stack that this layer has the
        // pointer, and the layers below then see it as away.
        if interaction == mouse::Interaction::None && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Idle
        } else {
            interaction
        }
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
    fn the_width_stays_between_its_limits() {
        // 70 % of a wide page; on a narrower one, whatever leaves 480 px.
        assert_eq!(max_width(2000.0), 1400.0);
        assert_eq!(max_width(1000.0), 520.0);
        // A page too narrow for both keeps the drawer at its minimum.
        assert_eq!(max_width(700.0), SIDE_PANEL_MIN_WIDTH);

        let mut state = State::default();
        assert_eq!(state.width_in(2000.0), SIDE_PANEL_WIDTH);
        assert_eq!(state.width_in(900.0), 420.0, "fitted to the page without forgetting the width");
        assert_eq!(state.width(), SIDE_PANEL_WIDTH);

        // Dragging left widens, by the distance from where the drag began.
        state.update(Event::Grab, 2000.0);
        assert!(state.is_dragging());
        state.update(Event::Drag(1500.0), 2000.0);
        assert_eq!(state.width(), SIDE_PANEL_WIDTH, "the first move only sets the anchor");
        state.update(Event::Drag(1400.0), 2000.0);
        assert_eq!(state.width(), SIDE_PANEL_WIDTH + 100.0);
        state.update(Event::Drag(0.0), 2000.0);
        assert_eq!(state.width(), 1400.0, "no wider than the maximum");
        state.update(Event::Drag(1990.0), 2000.0);
        assert_eq!(state.width(), SIDE_PANEL_MIN_WIDTH, "no narrower than the minimum");
        state.update(Event::Drop, 2000.0);
        assert!(!state.is_dragging());

        // A move without a grab does nothing; a double click resets.
        state.update(Event::Drag(100.0), 2000.0);
        assert_eq!(state.width(), SIDE_PANEL_MIN_WIDTH);
        state.update(Event::Reset, 2000.0);
        assert_eq!(state.width(), SIDE_PANEL_WIDTH);
        state.update(Event::Hover(true), 2000.0);
        assert!(state.is_hovered());
    }
}
