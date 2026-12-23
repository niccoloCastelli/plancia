//! The menu: a floating list of commands, used by the menus of the title
//! bar and reusable for context menus, column choosers and the like.
//!
//! - [`MenuItem`] describes a row: icon, label, shortcut, and whether it
//!   is checked, disabled or destructive. [`MenuItem::Separator`] divides
//!   groups.
//! - [`menu`] draws the rows on the menu surface.
//! - [`at`] and [`under`] make the layer that shows a menu at a point or
//!   under an anchor and closes it on a press elsewhere; [`place`] keeps a
//!   menu opened at the pointer inside the window.
//! - Keyboard: the application keeps which row is highlighted (an
//!   `Option<usize>`) and passes keys to [`handle_key`], which moves the
//!   highlight, runs a row or asks to close.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay};
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, mouse_area, opaque, pin, row, stack, text};
use iced::{
    Alignment, Background, Border, Color, Element, Event, Length, Padding, Point, Rectangle, Shadow, Size, Vector,
    touch,
};

use crate::font;
use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::widget;

/// The gap between an anchor (a field, a menu title) and its menu.
pub const ANCHOR_GAP: f32 = 4.0;
/// A menu is between these widths.
pub const MIN_WIDTH: f32 = 200.0;
pub const MAX_WIDTH: f32 = 280.0;
/// The height of a separator: a hairline with 4 px above and below.
const SEPARATOR_HEIGHT: f32 = 2.0 * SPACE_1 + BORDER_WIDTH;

/// A command of a menu.
#[derive(Debug, Clone)]
pub struct MenuAction<M> {
    pub label: String,
    pub icon: Option<Icon>,
    /// Shown at the right, e.g. `Ctrl+Q`.
    pub shortcut: Option<String>,
    /// Shows a check mark at the right: the option is on.
    pub checked: bool,
    /// Deletes or removes something: drawn in `danger-text`. Put it last,
    /// after a separator.
    pub destructive: bool,
    /// `None` shows the row disabled.
    pub on_press: Option<M>,
    /// A few words at the right in the small UI text, e.g. "All
    /// clusters": a remark about the row, not a value and not keys.
    pub note: Option<String>,
    /// The row is an option whose check mark stands in the icon slot, at
    /// the left: `Some(true)` shows it, `Some(false)` keeps the slot
    /// empty. The row then has no icon.
    pub option: Option<bool>,
}

/// One row of a menu.
#[derive(Debug, Clone)]
pub enum MenuItem<M> {
    Action(MenuAction<M>),
    Separator,
}

impl<M> MenuItem<M> {
    fn new(label: impl Into<String>, on_press: Option<M>) -> Self {
        MenuItem::Action(MenuAction {
            label: label.into(),
            icon: None,
            shortcut: None,
            checked: false,
            destructive: false,
            on_press,
            note: None,
            option: None,
        })
    }

    pub fn action(label: impl Into<String>, on_press: M) -> Self {
        Self::new(label, Some(on_press))
    }

    /// A row that shows whether an option is on.
    pub fn checked(label: impl Into<String>, checked: bool, on_press: M) -> Self {
        Self::new(label, Some(on_press)).check(checked)
    }

    pub fn disabled(label: impl Into<String>) -> Self {
        Self::new(label, None)
    }

    fn map(mut self, change: impl FnOnce(&mut MenuAction<M>)) -> Self {
        if let MenuItem::Action(action) = &mut self {
            change(action);
        }
        self
    }

    /// The same row with an icon before its label, if there is one.
    pub fn with_icon(self, icon: Option<Icon>) -> Self {
        self.map(|action| action.icon = icon)
    }

    /// The same row with its shortcut at the right, if it has one.
    pub fn with_shortcut(self, shortcut: Option<impl Into<String>>) -> Self {
        self.map(|action| action.shortcut = shortcut.map(Into::into))
    }

    pub fn check(self, checked: bool) -> Self {
        self.map(|action| action.checked = checked)
    }

    /// The same row with a few words at its right, in the small UI text.
    pub fn with_note(self, note: Option<impl Into<String>>) -> Self {
        self.map(|action| action.note = note.map(Into::into))
    }

    /// The same row as an option whose check mark stands in the icon
    /// slot at the left, shown while it is `on`.
    pub fn option(self, on: bool) -> Self {
        self.map(|action| action.option = Some(on))
    }

    /// The same row with what it does turned into another message.
    pub fn with_message<B>(self, to: impl FnOnce(M) -> B) -> MenuItem<B> {
        match self {
            MenuItem::Action(action) => MenuItem::Action(MenuAction {
                label: action.label,
                icon: action.icon,
                shortcut: action.shortcut,
                checked: action.checked,
                destructive: action.destructive,
                on_press: action.on_press.map(to),
                note: action.note,
                option: action.option,
            }),
            MenuItem::Separator => MenuItem::Separator,
        }
    }

    /// The same row as a destructive command.
    pub fn destructive(self) -> Self {
        self.map(|action| action.destructive = true)
    }

    /// Whether the row can be highlighted and run.
    pub fn is_enabled(&self) -> bool {
        matches!(self, MenuItem::Action(MenuAction { on_press: Some(_), .. }))
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            MenuItem::Action(action) => Some(&action.label),
            MenuItem::Separator => None,
        }
    }
}

/// A key a menu understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Home,
    End,
    Enter,
    Escape,
    /// A letter or digit: jump to the next row that starts with it.
    Char(char),
}

/// What a key did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuOutcome<M> {
    /// The highlight moved (or stayed): redraw.
    Moved,
    /// Run this command and close the menu.
    Run(M),
    /// Close the menu and give focus back.
    Close,
}

/// Apply `key` to a menu whose highlighted row is `highlighted`. Disabled
/// rows and separators are skipped; Up and Down wrap around.
pub fn handle_key<M: Clone>(highlighted: &mut Option<usize>, items: &[MenuItem<M>], key: MenuKey) -> MenuOutcome<M> {
    let enabled: Vec<usize> = (0..items.len()).filter(|i| items[*i].is_enabled()).collect();
    let position = highlighted.and_then(|at| enabled.iter().position(|i| *i == at));
    let pick = |n: usize| enabled.get(n).copied();
    match key {
        MenuKey::Escape => return MenuOutcome::Close,
        MenuKey::Enter => {
            return match highlighted.and_then(|at| items.get(at)) {
                Some(MenuItem::Action(MenuAction { on_press: Some(message), .. })) => MenuOutcome::Run(message.clone()),
                _ => MenuOutcome::Moved,
            };
        }
        _ if enabled.is_empty() => {}
        MenuKey::Down => *highlighted = pick(position.map_or(0, |p| (p + 1) % enabled.len())),
        MenuKey::Up => {
            *highlighted = pick(position.map_or(enabled.len() - 1, |p| (p + enabled.len() - 1) % enabled.len()))
        }
        MenuKey::Home => *highlighted = pick(0),
        MenuKey::End => *highlighted = pick(enabled.len() - 1),
        MenuKey::Char(typed) => {
            // The next enabled row after the highlight that starts with it.
            let starts = |i: &usize| {
                items[*i]
                    .label()
                    .and_then(|l| l.chars().next())
                    .is_some_and(|c| c.to_lowercase().eq(typed.to_lowercase()))
            };
            let from = position.map_or(0, |p| p + 1);
            let found = enabled.iter().cycle().skip(from).take(enabled.len()).find(|i| starts(i));
            if let Some(found) = found {
                *highlighted = Some(*found);
            }
        }
    }
    MenuOutcome::Moved
}

/// The height of a menu with these rows, padding included.
pub fn height<M>(items: &[MenuItem<M>]) -> f32 {
    let rows: f32 = items
        .iter()
        .map(|item| match item {
            MenuItem::Action(_) => MENU_ITEM_HEIGHT,
            MenuItem::Separator => SEPARATOR_HEIGHT,
        })
        .sum();
    rows + 2.0 * SPACE_1 + 2.0 * BORDER_WIDTH
}

/// Where to put a menu of `size` opened at `point` (a right click) so it
/// stays inside a window of `window` size: to the left of the point or
/// above it when there is no room to the right or below.
pub fn place(point: Point, size: Size, window: Size) -> Point {
    let x = if point.x + size.width > window.width { (point.x - size.width).max(0.0) } else { point.x };
    let y = if point.y + size.height > window.height { (point.y - size.height).max(0.0) } else { point.y };
    Point::new(x, y)
}

/// The surface of a menu: `surface-raised`, a hairline, `radius-md` corners
/// and the shadow of floating things.
pub fn surface(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::SurfaceRaised).into()),
        text_color: Some(theme.color(T::Text)),
        border: Border { color: theme.color(T::Border), width: BORDER_WIDTH, radius: RADIUS_MD.into() },
        shadow: Shadow { color: theme.shadow, offset: Vector::new(0.0, SHADOW_OFFSET_Y), blur_radius: SHADOW_BLUR },
        snap: true,
    }
}

fn with_alpha(color: Color, alpha: f32) -> Color {
    Color { a: alpha, ..color }
}

/// A row: filled with `menu-hover` under the pointer or the keyboard
/// highlight; a destructive row fills with `danger-soft` instead.
fn row_style(
    theme: &Theme,
    highlighted: bool,
    destructive: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = highlighted || matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = status == button::Status::Disabled;
        let fill = if destructive { T::DangerSoft } else { T::MenuHover };
        let label = theme.color(if destructive { T::DangerText } else { T::Text });
        button::Style {
            background: (hovered && !disabled).then(|| Background::Color(theme.color(fill))),
            text_color: if disabled { with_alpha(label, DISABLED_ALPHA) } else { label },
            border: iced::border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The widget id of the row with this label, for tests.
pub fn item_id(label: &str) -> String {
    format!("menu-item:{label}")
}

/// The rows of a menu on its surface, [`MENU_WIDTH`] wide. `highlighted`
/// is the row the keyboard is on, by index in `items`.
pub fn menu<'a, M: Clone + 'a>(
    theme: &'a Theme,
    items: impl IntoIterator<Item = MenuItem<M>>,
    highlighted: Option<usize>,
) -> Element<'a, M> {
    menu_sized(theme, items, highlighted, MENU_WIDTH)
}

/// [`menu`] at a given width, kept between [`MIN_WIDTH`] and [`MAX_WIDTH`]
/// unless it follows an anchor that is wider (a drop-down under its field).
pub fn menu_sized<'a, M: Clone + 'a>(
    theme: &'a Theme,
    items: impl IntoIterator<Item = MenuItem<M>>,
    highlighted: Option<usize>,
    width: f32,
) -> Element<'a, M> {
    let items: Vec<MenuItem<M>> = items.into_iter().collect();
    // Where some rows have icons, the others keep the slot.
    let any_icon = items
        .iter()
        .any(|item| matches!(item, MenuItem::Action(action) if action.icon.is_some() || action.option.is_some()));
    let mut list = column![].spacing(0);
    for (index, item) in items.into_iter().enumerate() {
        list = match item {
            MenuItem::Separator => {
                list.push(container(widget::divider_h(theme)).padding(Padding::from([SPACE_1, 0.0])))
            }
            MenuItem::Action(action) => {
                let enabled = action.on_press.is_some();
                let alpha = if enabled { 1.0 } else { DISABLED_ALPHA };
                let tone = |token: T| with_alpha(theme.color(token), alpha);
                let accent = if action.destructive { T::DangerText } else { T::TextSecondary };
                let mut content = row![].spacing(SPACE_2).height(Length::Fill).align_y(Alignment::Center);
                match action.icon {
                    // An option has its check mark where an icon would be.
                    _ if action.option.is_some() => {
                        let color = tone(T::Text);
                        let slot: Element<'a, M> = match action.option {
                            Some(true) => container(
                                iced::widget::svg(Icon::Check.handle())
                                    .width(ICON_SM)
                                    .height(ICON_SM)
                                    .style(move |_, _| iced::widget::svg::Style { color: Some(color) }),
                            )
                            .center_x(ICON_MD)
                            .into(),
                            _ => Space::new().width(ICON_MD).into(),
                        };
                        content = content.push(slot);
                    }
                    Some(glyph) => {
                        let color = tone(accent);
                        content = content.push(
                            iced::widget::svg(glyph.handle())
                                .width(ICON_MD)
                                .height(ICON_MD)
                                .style(move |_, _| iced::widget::svg::Style { color: Some(color) }),
                        );
                    }
                    None if any_icon => content = content.push(Space::new().width(ICON_MD)),
                    None => {}
                }
                content =
                    content.push(text(action.label.clone()).size(UI).wrapping(Wrapping::None).width(Length::Fill));
                if let Some(shortcut) = &action.shortcut {
                    // Never `text-muted` here: the row may be on its hover fill.
                    content = content.push(
                        text(shortcut.clone())
                            .size(UI_SMALL)
                            .font(font::MONO)
                            .color(tone(T::TextSecondary))
                            .wrapping(Wrapping::None),
                    );
                }
                if let Some(note) = &action.note {
                    content = content
                        .push(text(note.clone()).size(UI_SMALL).color(tone(T::TextSecondary)).wrapping(Wrapping::None));
                }
                if action.checked {
                    let color = tone(T::Text);
                    content = content.push(
                        iced::widget::svg(Icon::Check.handle())
                            .width(ICON_SM)
                            .height(ICON_SM)
                            .style(move |_, _| iced::widget::svg::Style { color: Some(color) }),
                    );
                }
                list.push(
                    button(container(content).id(item_id(&action.label)).height(Length::Fill).width(Length::Fill))
                        .width(Length::Fill)
                        .height(MENU_ITEM_HEIGHT)
                        .padding(Padding::from([0.0, SPACE_2]))
                        .style(row_style(theme, highlighted == Some(index) && enabled, action.destructive))
                        .on_press_maybe(action.on_press),
                )
            }
        };
    }
    container(list).width(width).padding(SPACE_1).style(surface(theme)).into()
}

/// A layer that catches a press anywhere and sends `on_dismiss`.
fn catcher<'a, M: Clone + 'a>(on_dismiss: M) -> Element<'a, M> {
    mouse_area(container(Space::new()).width(Length::Fill).height(Length::Fill))
        .on_press(on_dismiss.clone())
        .on_right_press(on_dismiss)
        .into()
}

/// The layer that shows `menu` with its top-left corner at `position` in
/// the window; a press anywhere else sends `on_dismiss`. For a menu opened
/// at the pointer, pass the result of [`place`].
///
/// The layer may cover a part of the window only (a list, say): a press
/// in the rest of the window sends `on_dismiss` as well, and still does
/// what it does there.
pub fn at<'a, M: Clone + 'a>(position: Point, menu: impl Into<Element<'a, M>>, on_dismiss: M) -> Element<'a, M> {
    let layer = stack![catcher(on_dismiss.clone()), pin(opaque(menu.into())).x(position.x).y(position.y)];
    Element::new(Outside { content: layer.into(), on_dismiss })
}

/// A layer that also hears the presses outside its own bounds, and sends
/// `on_dismiss` for them without taking them from what is pressed.
struct Outside<'a, M> {
    content: Element<'a, M>,
    on_dismiss: M,
}

impl<M: Clone> Widget<M, iced::Theme, iced::Renderer> for Outside<'_, M> {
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
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(_)) | Event::Touch(touch::Event::FingerPressed { .. })
        );
        // A pointer under a layer above this one has no position here:
        // that press is the upper layer's.
        if pressed && cursor.position().is_some_and(|at| !layout.bounds().contains(at)) {
            shell.publish(self.on_dismiss.clone());
        }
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

/// `body` with a menu of `items` over it, its corner at `at` counted from
/// the corner of the body and kept inside it: the context menu of a text
/// (a shell, a log, the output of a command), opened where the pointer
/// was. A press anywhere else sends `on_dismiss`.
pub fn over<'a, M: Clone + 'a>(
    theme: &'a Theme,
    body: impl Into<Element<'a, M>>,
    at: Point,
    highlighted: Option<usize>,
    items: Vec<MenuItem<M>>,
    on_dismiss: M,
) -> Element<'a, M> {
    let layer = iced::widget::responsive(move |area| {
        let size = Size::new(MENU_WIDTH, height(&items));
        self::at(place(at, size, area), menu(theme, items.clone(), highlighted), on_dismiss.clone())
    });
    // The layer has the whole room of the body, whatever is in it.
    stack![container(body).width(Length::Fill).height(Length::Fill), layer].into()
}

/// Wrap `content` so that a press of the right button in it tells where
/// it was, counted from the corner of the content: the place for a
/// context menu. The press is taken, so nothing under it acts on it.
pub fn context<'a, M: 'a>(content: impl Into<Element<'a, M>>, on_context: impl Fn(Point) -> M + 'a) -> Element<'a, M> {
    Element::new(Context { content: content.into(), on_context: Box::new(on_context), in_window: false })
}

/// [`context`] that tells where the press was in the window: for a menu
/// that is a layer over the whole window, as the one of a cluster is.
pub fn context_in_window<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    on_context: impl Fn(Point) -> M + 'a,
) -> Element<'a, M> {
    Element::new(Context { content: content.into(), on_context: Box::new(on_context), in_window: true })
}

struct Context<'a, M> {
    content: Element<'a, M>,
    on_context: Box<dyn Fn(Point) -> M + 'a>,
    /// The place is counted from the corner of the window.
    in_window: bool,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Context<'_, M> {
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
        let bounds = layout.bounds();
        if matches!(event, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)))
            && let Some(position) = cursor.position_over(bounds)
        {
            let origin = if self.in_window { Point::ORIGIN } else { bounds.position() };
            shell.publish((self.on_context)(Point::new(position.x - origin.x, position.y - origin.y)));
            shell.capture_event();
            return;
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

/// The layer that shows `menu` under `anchor` (a menu title, a field),
/// left edges aligned, [`ANCHOR_GAP`] below it. The area above the
/// anchor's bottom edge stays usable, so the anchor can be pressed again.
pub fn under<'a, M: Clone + 'a>(anchor: Rectangle, menu: impl Into<Element<'a, M>>, on_dismiss: M) -> Element<'a, M> {
    let top = anchor.y + anchor.height;
    stack![
        column![Space::new().height(top), catcher(on_dismiss)],
        pin(opaque(menu.into())).x(anchor.x).y(top + ANCHOR_GAP)
    ]
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<MenuItem<&'static str>> {
        vec![
            MenuItem::action("Import kubeconfig...", "import"),
            MenuItem::action("Reload kubeconfig", "reload"),
            MenuItem::Separator,
            MenuItem::disabled("Close cluster"),
            MenuItem::action("Settings", "settings"),
            MenuItem::Separator,
            MenuItem::action("Remove", "remove").destructive(),
        ]
    }

    #[test]
    fn arrows_skip_separators_and_disabled_rows_and_wrap() {
        let items = items();
        let mut at = None;
        assert_eq!(handle_key(&mut at, &items, MenuKey::Down), MenuOutcome::Moved);
        assert_eq!(at, Some(0), "Down from nothing is the first row");
        handle_key(&mut at, &items, MenuKey::Down);
        assert_eq!(at, Some(1));
        handle_key(&mut at, &items, MenuKey::Down);
        assert_eq!(at, Some(4), "the separator and the disabled row are skipped");
        handle_key(&mut at, &items, MenuKey::Down);
        assert_eq!(at, Some(6));
        handle_key(&mut at, &items, MenuKey::Down);
        assert_eq!(at, Some(0), "Down wraps to the top");
        handle_key(&mut at, &items, MenuKey::Up);
        assert_eq!(at, Some(6), "Up wraps to the bottom");
        handle_key(&mut at, &items, MenuKey::Home);
        assert_eq!(at, Some(0));
        handle_key(&mut at, &items, MenuKey::End);
        assert_eq!(at, Some(6));
        let mut fresh = None;
        handle_key(&mut fresh, &items, MenuKey::Up);
        assert_eq!(fresh, Some(6), "Up from nothing is the last row");
    }

    #[test]
    fn enter_runs_the_highlighted_row_and_escape_closes() {
        let items = items();
        let mut at = None;
        assert_eq!(
            handle_key(&mut at, &items, MenuKey::Enter),
            MenuOutcome::Moved,
            "nothing highlighted, nothing runs"
        );
        at = Some(1);
        assert_eq!(handle_key(&mut at, &items, MenuKey::Enter), MenuOutcome::Run("reload"));
        at = Some(3);
        assert_eq!(handle_key(&mut at, &items, MenuKey::Enter), MenuOutcome::Moved, "a disabled row does not run");
        assert_eq!(handle_key(&mut at, &items, MenuKey::Escape), MenuOutcome::Close);
    }

    #[test]
    fn a_letter_jumps_to_the_next_row_that_starts_with_it() {
        let items = items();
        let mut at = None;
        handle_key(&mut at, &items, MenuKey::Char('r'));
        assert_eq!(at, Some(1), "Reload");
        handle_key(&mut at, &items, MenuKey::Char('R'));
        assert_eq!(at, Some(6), "then Remove, whatever the case");
        handle_key(&mut at, &items, MenuKey::Char('r'));
        assert_eq!(at, Some(1), "and round again");
        handle_key(&mut at, &items, MenuKey::Char('c'));
        assert_eq!(at, Some(1), "a disabled row is not a target");
        handle_key(&mut at, &items, MenuKey::Char('z'));
        assert_eq!(at, Some(1), "no match leaves the highlight");
    }

    #[test]
    fn an_empty_or_all_disabled_menu_has_nothing_to_highlight() {
        let none: Vec<MenuItem<()>> = vec![MenuItem::disabled("Nothing"), MenuItem::Separator];
        let mut at = None;
        assert_eq!(handle_key(&mut at, &none, MenuKey::Down), MenuOutcome::Moved);
        assert_eq!(at, None);
        assert_eq!(handle_key(&mut at, &Vec::<MenuItem<()>>::new(), MenuKey::End), MenuOutcome::Moved);
    }

    #[test]
    fn height_and_placement() {
        let items = items();
        // Five rows of 28, two separators of 9, 4 of padding and the border.
        assert_eq!(height(&items), 5.0 * 28.0 + 2.0 * 9.0 + 8.0 + 2.0);
        let (size, window) = (Size::new(248.0, 168.0), Size::new(1200.0, 800.0));
        assert_eq!(place(Point::new(100.0, 100.0), size, window), Point::new(100.0, 100.0));
        assert_eq!(place(Point::new(1100.0, 100.0), size, window), Point::new(852.0, 100.0), "flips to the left");
        assert_eq!(place(Point::new(100.0, 700.0), size, window), Point::new(100.0, 532.0), "flips above");
        assert_eq!(place(Point::new(100.0, 100.0), size, Size::new(200.0, 120.0)), Point::new(0.0, 0.0));
    }
}
