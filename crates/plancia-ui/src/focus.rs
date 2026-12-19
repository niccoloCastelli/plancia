//! Keyboard focus: which region of the window has it, and the ring that
//! shows it.
//!
//! iced has no focus for buttons, rows or tiles, so focus is application
//! state. A window is made of regions (the cluster bar, the left menu, a
//! table, ...). [`Focus`] knows their order and which one is current; Tab
//! and F6 move between regions, and inside a region the arrow keys move.
//! Each region keeps its own "current item" and asks [`Focus::shows_ring`]
//! whether to draw the ring on it.
//!
//! The ring shows for keyboard focus only: moving focus with the keyboard
//! turns it on, a pointer press turns it off. Text fields are the
//! exception; they always show it while focused.
//!
//! A region registers itself by having its id in the order given to
//! [`Focus::new`] (or [`Focus::set_order`], when regions come and go), and
//! takes part by:
//! - wrapping its current item in [`ring`] (or [`ring_inside`] for a row of
//!   a table or tree) with `focus.shows_ring(MY_REGION)`;
//! - calling [`Focus::pointer`] with its id when it is pressed;
//! - handling the keys it is sent while `focus.is_current(MY_REGION)`.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay};
use iced::{Border, Color, Element, Event, Length, Rectangle, Size, Vector};

use crate::space::{FOCUS_RING_OFFSET, FOCUS_RING_WIDTH};
use crate::theme::{ColorToken as T, Theme};

/// The name of a region of the window that can hold keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Region(pub &'static str);

/// Which region has keyboard focus, and whether to show it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Focus {
    order: Vec<Region>,
    current: Option<Region>,
    /// Whether focus last moved by keyboard: only then is the ring drawn.
    keyboard: bool,
    /// Where focus was before each pop-up, menu or dialog that is open.
    saved: Vec<(Option<Region>, bool)>,
}

impl Focus {
    /// Regions in reading order: the order Tab and F6 follow.
    pub fn new(order: impl IntoIterator<Item = Region>) -> Self {
        Self { order: order.into_iter().collect(), ..Self::default() }
    }

    /// Replace the regions, e.g. when a side panel opens or closes. Focus
    /// stays where it is if its region is still there.
    pub fn set_order(&mut self, order: impl IntoIterator<Item = Region>) {
        self.order = order.into_iter().collect();
        if self.current.is_some_and(|region| !self.order.contains(&region)) {
            self.current = None;
        }
    }

    pub fn order(&self) -> &[Region] {
        &self.order
    }

    pub fn current(&self) -> Option<Region> {
        self.current
    }

    /// Whether `region` has focus, shown or not: it gets the keys.
    pub fn is_current(&self, region: Region) -> bool {
        self.current == Some(region)
    }

    /// Whether `region` should draw the focus ring on its current item.
    pub fn shows_ring(&self, region: Region) -> bool {
        self.keyboard && self.current == Some(region)
    }

    /// Tab or F6: focus the next region, the first one after the last.
    pub fn forward(&mut self) -> Option<Region> {
        self.step(1)
    }

    /// Shift+Tab or Shift+F6.
    pub fn back(&mut self) -> Option<Region> {
        self.step(-1)
    }

    fn step(&mut self, by: isize) -> Option<Region> {
        // Inside a pop-up, focus stays in it.
        if self.order.is_empty() || !self.saved.is_empty() {
            return self.current;
        }
        let count = self.order.len() as isize;
        let at = self.current.and_then(|region| self.order.iter().position(|r| *r == region));
        let next = match at {
            Some(at) => (at as isize + by).rem_euclid(count),
            None if by > 0 => 0,
            None => count - 1,
        };
        self.current = Some(self.order[next as usize]);
        self.keyboard = true;
        self.current
    }

    /// Give `region` keyboard focus, with the ring (a shortcut did it).
    pub fn keyboard(&mut self, region: Region) {
        self.current = Some(region);
        self.keyboard = true;
    }

    /// `region` was pressed with the pointer: it has focus, without a ring.
    pub fn pointer(&mut self, region: Region) {
        self.current = Some(region);
        self.keyboard = false;
    }

    /// A key that acts inside the current region was used: show the ring.
    pub fn used_keyboard(&mut self) {
        if self.current.is_some() {
            self.keyboard = true;
        }
    }

    /// A pop-up, menu or dialog opened: focus moves into it, and where it
    /// was is remembered for [`Focus::leave`].
    pub fn enter(&mut self, popup: Region) {
        self.saved.push((self.current, self.keyboard));
        self.current = Some(popup);
    }

    /// The pop-up closed: focus goes back to where it was.
    pub fn leave(&mut self) {
        if let Some((region, keyboard)) = self.saved.pop() {
            self.current = region.filter(|r| self.order.contains(r) || self.saved.iter().any(|(s, _)| *s == Some(*r)));
            self.keyboard = keyboard;
        }
    }

    /// Whether a pop-up, menu or dialog holds focus.
    pub fn in_popup(&self) -> bool {
        !self.saved.is_empty()
    }
}

/// Where the ring is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    /// One pixel outside the control's edge.
    Outside,
    /// Just inside the edge, for rows that fill their container.
    Inside,
}

/// `content` with the focus ring around it while `focused`: a 2 px outline
/// in `focus-ring`, 1 px outside the edge, following `radius`. It takes no
/// room in the layout.
pub fn ring<'a, M: 'a>(
    theme: &'a Theme,
    content: impl Into<Element<'a, M>>,
    focused: bool,
    radius: f32,
) -> Element<'a, M> {
    Element::new(Ring {
        content: content.into(),
        color: theme.color(T::FocusRing),
        focused,
        radius,
        placement: Placement::Outside,
    })
}

/// [`ring`] drawn inside the edge, for a row of a table or tree.
pub fn ring_inside<'a, M: 'a>(
    theme: &'a Theme,
    content: impl Into<Element<'a, M>>,
    focused: bool,
    radius: f32,
) -> Element<'a, M> {
    Element::new(Ring {
        content: content.into(),
        color: theme.color(T::FocusRing),
        focused,
        radius,
        placement: Placement::Inside,
    })
}

/// The rectangle and corner radius of the ring around `bounds`, for custom
/// widgets that draw their own.
pub fn ring_quad(bounds: Rectangle, radius: f32, inside: bool) -> (Rectangle, f32) {
    if inside {
        (bounds, radius)
    } else {
        let grow = FOCUS_RING_WIDTH + FOCUS_RING_OFFSET;
        (bounds.expand(grow), radius + grow)
    }
}

struct Ring<'a, M> {
    content: Element<'a, M>,
    color: Color,
    focused: bool,
    radius: f32,
    placement: Placement,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Ring<'_, M> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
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
        if !self.focused {
            return;
        }
        use iced::advanced::Renderer as _;
        let (bounds, radius) = ring_quad(layout.bounds(), self.radius, self.placement == Placement::Inside);
        // Its own layer, so the ring lies over the neighbours it overlaps.
        renderer.with_layer(bounds, |renderer| {
            renderer.fill_quad(
                Quad {
                    bounds,
                    border: Border { color: self.color, width: FOCUS_RING_WIDTH, radius: radius.into() },
                    ..Quad::default()
                },
                Color::TRANSPARENT,
            );
        });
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
    use super::*;

    const BAR: Region = Region("cluster-bar");
    const MENU: Region = Region("left-menu");
    const TABLE: Region = Region("table");
    const PANEL: Region = Region("side-panel");

    #[test]
    fn tab_moves_through_regions_in_order_and_wraps() {
        let mut focus = Focus::new([BAR, MENU, TABLE]);
        assert_eq!(focus.current(), None);
        assert_eq!(focus.forward(), Some(BAR));
        assert_eq!(focus.forward(), Some(MENU));
        assert_eq!(focus.forward(), Some(TABLE));
        assert_eq!(focus.forward(), Some(BAR), "after the last comes the first");
        assert_eq!(focus.back(), Some(TABLE));
        let mut fresh = Focus::new([BAR, MENU, TABLE]);
        assert_eq!(fresh.back(), Some(TABLE), "backwards from nowhere starts at the end");
    }

    #[test]
    fn the_ring_shows_for_keyboard_focus_only() {
        let mut focus = Focus::new([BAR, MENU, TABLE]);
        focus.pointer(MENU);
        assert!(focus.is_current(MENU), "a pressed region has focus and gets the keys");
        assert!(!focus.shows_ring(MENU), "but shows no ring after a pointer press");

        // An arrow key inside the region brings the ring.
        focus.used_keyboard();
        assert!(focus.shows_ring(MENU));
        assert!(!focus.shows_ring(TABLE), "only the current region shows it");

        // Tab moves it; a click takes it away again.
        focus.forward();
        assert!(focus.shows_ring(TABLE) && !focus.shows_ring(MENU));
        focus.pointer(TABLE);
        assert!(!focus.shows_ring(TABLE));
        focus.keyboard(BAR);
        assert!(focus.shows_ring(BAR));
    }

    #[test]
    fn a_popup_takes_focus_and_gives_it_back() {
        const POPUP: Region = Region("menu");
        let mut focus = Focus::new([BAR, MENU, TABLE]);
        focus.keyboard(TABLE);
        focus.enter(POPUP);
        assert!(focus.in_popup() && focus.is_current(POPUP));
        assert_eq!(focus.forward(), Some(POPUP), "Tab does not leave an open pop-up");
        focus.leave();
        assert!(!focus.in_popup());
        assert!(focus.shows_ring(TABLE), "focus returns to where it was, ring included");

        // A pop-up opened with the pointer returns focus without a ring.
        focus.pointer(MENU);
        focus.enter(POPUP);
        focus.used_keyboard();
        focus.leave();
        assert!(focus.is_current(MENU) && !focus.shows_ring(MENU));
    }

    #[test]
    fn regions_can_come_and_go() {
        let mut focus = Focus::new([BAR, MENU, TABLE]);
        focus.keyboard(TABLE);
        focus.set_order([BAR, MENU, TABLE, PANEL]);
        assert!(focus.is_current(TABLE), "focus stays when its region is still there");
        assert_eq!(focus.forward(), Some(PANEL));
        focus.set_order([BAR, MENU, TABLE]);
        assert_eq!(focus.current(), None, "a region that left cannot keep focus");
        assert_eq!(focus.forward(), Some(BAR));
    }

    #[test]
    fn the_ring_sits_one_pixel_outside_or_exactly_inside() {
        let bounds = Rectangle { x: 10.0, y: 20.0, width: 100.0, height: 28.0 };
        let (outside, radius) = ring_quad(bounds, 6.0, false);
        assert_eq!(outside, Rectangle { x: 7.0, y: 17.0, width: 106.0, height: 34.0 });
        assert_eq!(radius, 9.0, "the ring follows the corner, further out");
        assert_eq!(ring_quad(bounds, 4.0, true), (bounds, 4.0));
    }
}
