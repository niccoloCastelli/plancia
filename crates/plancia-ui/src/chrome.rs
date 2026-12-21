//! Application chrome: the window's own title bar with menus and window
//! buttons, drop-down and pop-up menus, dialogs, and the cluster rail.
//!
//! The title bar replaces the desktop's decorations, so the window needs
//! three things from the application: a drag when the bar is pressed, the
//! minimise, maximise and close actions, and [`resize_edges`] laid over
//! the whole window. Overlays ([`menu_dropdown`], [`popup_menu`],
//! [`modal`]) are layers for an `iced::widget::stack` above the content.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, mouse_area, opaque, pin, row, scrollable, stack, svg, text};
use iced::{Alignment, Element, Length, Padding};

use crate::font;
use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::style;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::widget;

pub use crate::menu::MenuItem;

/// Width of a menu title in the bar, fixed so its drop-down can be placed
/// under it without measuring text.
pub fn menu_title_width(label: &str) -> f32 {
    label.chars().count() as f32 * 7.5 + 2.0 * SPACE_3
}

/// Where the menu titles start: after the mark.
const MENUS_LEFT: f32 = SPACE_1 + SPACE_1 + ICON_MD + SPACE_2;

/// The horizontal position of the drop-down of the menu at `index`.
pub fn menu_x(labels: &[&str], index: usize) -> f32 {
    MENUS_LEFT + labels.iter().take(index).map(|l| menu_title_width(l)).sum::<f32>()
}

/// The rows of a menu on its floating surface ([`crate::menu::menu`]).
pub fn menu_list<'a, M: Clone + 'a>(theme: &'a Theme, items: impl IntoIterator<Item = MenuItem<M>>) -> Element<'a, M> {
    crate::menu::menu(theme, items, None)
}

/// What the window buttons and the bar itself do. Without these the bar
/// is a plain menu bar under the desktop's own title bar.
#[derive(Debug, Clone)]
pub struct WindowControls<M> {
    pub maximized: bool,
    /// The bar was pressed: start moving the window.
    pub on_drag: M,
    /// The maximise button, or a double click on the bar.
    pub on_toggle_maximize: M,
    pub on_minimize: M,
    pub on_close: M,
}

/// A menu title in the bar: flat, `chrome-hover` under the pointer, the
/// neutral `selected` fill while its menu is open.
fn menu_title_style(theme: &Theme, open: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = if open {
            Some(T::Selected)
        } else if hovered {
            Some(T::ChromeHover)
        } else {
            None
        };
        button::Style {
            background: fill.map(|token| theme.color(token).into()),
            text_color: theme.color(if open || hovered { T::Text } else { T::TextSecondary }),
            border: iced::border::rounded(RADIUS_SM),
            shadow: iced::Shadow::default(),
            snap: true,
        }
    }
}

/// Minimise, maximise and close: square and flat, `chrome-hover` under the
/// pointer; close fills with `danger-fill`.
fn window_button_style(theme: &Theme, close: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = match (hovered, close) {
            (false, _) => None,
            (true, true) => Some(T::DangerFill),
            (true, false) => Some(T::ChromeHover),
        };
        button::Style {
            background: fill.map(|token| theme.color(token).into()),
            text_color: theme.color(T::TextSecondary),
            border: iced::border::rounded(0),
            shadow: iced::Shadow::default(),
            snap: true,
        }
    }
}

/// The widget ids of the window buttons, for tests.
pub const MINIMIZE_ID: &str = "window-minimize";
pub const MAXIMIZE_ID: &str = "window-maximize";
pub const CLOSE_ID: &str = "window-close";

/// The title bar: menu titles on the left, the window title in the middle
/// (it is also the handle to move the window), `trailing` and the window
/// buttons on the right.
#[allow(clippy::too_many_arguments)]
pub fn title_bar<'a, M: Clone + 'a>(
    theme: &'a Theme,
    menus: &[&str],
    open: Option<usize>,
    on_open: impl Fn(usize) -> M,
    on_hover: impl Fn(usize) -> M,
    title: impl Into<String>,
    trailing: Option<Element<'a, M>>,
    controls: Option<WindowControls<M>>,
) -> Element<'a, M> {
    // The mark, in the colours for this theme's ground.
    let on_light = theme.kind == crate::theme::ThemeKind::Light;
    let mark = container(svg(crate::icon::mark(on_light)).width(ICON_MD).height(ICON_MD)).padding(Padding {
        left: SPACE_1,
        right: SPACE_2,
        ..Padding::ZERO
    });
    let mut bar = row![mark].spacing(0).align_y(Alignment::Center);
    for (index, label) in menus.iter().enumerate() {
        let title = button(text(label.to_string()).size(UI).height(Length::Fill).align_y(Alignment::Center).center())
            .padding(Padding::from([0.0, SPACE_3]))
            .width(menu_title_width(label))
            .height(TITLE_BAR - SPACE_2)
            .style(menu_title_style(theme, open == Some(index)))
            .on_press(on_open(index));
        // While a menu is open, moving over another title opens that one.
        bar = bar.push(mouse_area(title).on_enter(on_hover(index)));
    }

    let caption = text(title.into()).size(UI).color(theme.color(T::TextSecondary)).wrapping(Wrapping::None);
    let middle = container(caption).center(Length::Fill).clip(true);
    let trailing = trailing.map(|t| container(t).padding(Padding::from([0.0, SPACE_2])));
    match controls {
        None => {
            bar = bar.push(middle);
            bar = bar.push(trailing);
        }
        Some(controls) => {
            let grip =
                mouse_area(middle).on_press(controls.on_drag).on_double_click(controls.on_toggle_maximize.clone());
            bar = bar.push(grip);
            bar = bar.push(trailing);
            let window_button = |glyph: Icon, id: &'static str, on_press: M, close: bool| {
                let glyph = svg(glyph.handle()).width(ICON_SM).height(ICON_SM).style(move |_, status| svg::Style {
                    color: Some(theme.color(match status {
                        svg::Status::Hovered if close => T::OnDanger,
                        svg::Status::Hovered => T::Text,
                        svg::Status::Idle => T::TextSecondary,
                    })),
                });
                button(container(glyph).id(id).center(Length::Fill))
                    .width(WINDOW_BUTTON_WIDTH)
                    .height(TITLE_BAR)
                    .padding(0)
                    .style(window_button_style(theme, close))
                    .on_press(on_press)
            };
            let maximize = if controls.maximized { Icon::WindowRestore } else { Icon::Square };
            bar = bar
                .push(window_button(Icon::Minus, MINIMIZE_ID, controls.on_minimize, false))
                .push(window_button(maximize, MAXIMIZE_ID, controls.on_toggle_maximize, false))
                .push(window_button(Icon::Close, CLOSE_ID, controls.on_close, true));
        }
    }
    column![
        container(bar.padding(Padding { left: SPACE_1, ..Padding::ZERO }))
            .width(Length::Fill)
            .height(TITLE_BAR)
            .style(style::chrome(theme)),
        widget::divider_h(theme),
    ]
    .into()
}

/// A layer that catches a press anywhere and sends `on_dismiss`.
fn catcher<'a, M: Clone + 'a>(on_dismiss: M) -> Element<'a, M> {
    mouse_area(container(Space::new()).width(Length::Fill).height(Length::Fill))
        .on_press(on_dismiss.clone())
        .on_right_press(on_dismiss)
        .into()
}

/// The layer for an open title-bar menu: its rows under the title at
/// `x` ([`menu_x`]), and a press anywhere else sends `on_dismiss`. The
/// title bar itself stays usable, so another title can be pressed.
pub fn menu_dropdown<'a, M: Clone + 'a>(
    theme: &'a Theme,
    x: f32,
    items: impl IntoIterator<Item = MenuItem<M>>,
    on_dismiss: M,
) -> Element<'a, M> {
    let top = TITLE_BAR + BORDER_WIDTH;
    stack![column![Space::new().height(top), catcher(on_dismiss)], pin(opaque(menu_list(theme, items))).x(x).y(top)]
        .into()
}

/// The layer for a pop-up menu at a position in the window; a press
/// anywhere else sends `on_dismiss`.
pub fn popup_menu<'a, M: Clone + 'a>(
    theme: &'a Theme,
    x: f32,
    y: f32,
    items: impl IntoIterator<Item = MenuItem<M>>,
    on_dismiss: M,
) -> Element<'a, M> {
    stack![catcher(on_dismiss), pin(opaque(menu_list(theme, items))).x(x).y(y)].into()
}

/// The layer for a dialog: `card` centred over a dimmed backdrop; a press
/// on the backdrop sends `on_dismiss`.
pub fn modal<'a, M: Clone + 'a>(theme: &'a Theme, card: impl Into<Element<'a, M>>, on_dismiss: M) -> Element<'a, M> {
    let backdrop =
        mouse_area(container(Space::new()).width(Length::Fill).height(Length::Fill).style(style::scrim(theme)))
            .on_press(on_dismiss);
    stack![backdrop, container(opaque(card.into())).center(Length::Fill).padding(SPACE_5)].into()
}

/// The widget id of a dialog's close button, for tests.
pub const DIALOG_CLOSE_ID: &str = "dialog-close";

/// A dialog surface: a title with a close button, then `body`.
pub fn dialog<'a, M: Clone + 'a>(
    theme: &'a Theme,
    title: impl Into<String>,
    width: f32,
    body: impl Into<Element<'a, M>>,
    on_close: M,
) -> Element<'a, M> {
    let close = button(
        container(widget::icon(theme, Icon::Close, ICON_SM, T::TextSecondary)).id(DIALOG_CLOSE_ID).center(Length::Fill),
    )
    .width(ICON_BUTTON)
    .height(ICON_BUTTON)
    .padding(0)
    .style(style::btn(theme, style::Btn::Ghost))
    .on_press(on_close);
    let header =
        row![widget::heading(theme, title), Space::new().width(Length::Fill), close].align_y(Alignment::Center);
    container(
        column![
            container(header).padding(Padding { top: SPACE_3, right: SPACE_3, bottom: SPACE_3, left: SPACE_4 }),
            widget::divider_h(theme),
            scrollable(container(body.into()).padding(SPACE_4))
                .direction(crate::scroll::vertical())
                .style(style::scroll(theme)),
        ]
        .width(Length::Fill),
    )
    .width(width)
    .style(style::dialog(theme))
    .into()
}

/// A dialog surface that takes the room the window leaves it, up to
/// `max_width` by `max_height`: a title with a close button, then `body`,
/// which fills the rest and decides itself what in it gives way. For a
/// dialog built around something that can use any height, such as an
/// editor; [`dialog`] is as tall as what it holds.
pub fn dialog_filling<'a, M: Clone + 'a>(
    theme: &'a Theme,
    title: impl Into<String>,
    max_width: f32,
    max_height: f32,
    body: impl Into<Element<'a, M>>,
    on_close: M,
) -> Element<'a, M> {
    let close = button(
        container(widget::icon(theme, Icon::Close, ICON_SM, T::TextSecondary)).id(DIALOG_CLOSE_ID).center(Length::Fill),
    )
    .width(ICON_BUTTON)
    .height(ICON_BUTTON)
    .padding(0)
    .style(style::btn(theme, style::Btn::Ghost))
    .on_press(on_close);
    let header =
        row![widget::heading(theme, title), Space::new().width(Length::Fill), close].align_y(Alignment::Center);
    container(
        column![
            container(header).padding(Padding { top: SPACE_3, right: SPACE_3, bottom: SPACE_3, left: SPACE_4 }),
            widget::divider_h(theme),
            container(body.into()).padding(SPACE_4).width(Length::Fill).height(Length::Fill),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .max_width(max_width)
    .max_height(max_height)
    .style(style::dialog(theme))
    .into()
}

/// A key the buttons of a dialog understand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKey {
    Left,
    Right,
    Enter,
    Escape,
}

/// What a key did in a dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogOutcome {
    /// Focus moved to another button, or stayed.
    Moved,
    /// Run the button at this position.
    Activate(usize),
    /// Close the dialog without doing anything.
    Cancel,
}

/// Apply `key` to the row of `buttons` at the bottom of a dialog, where
/// `focused` is the position of the button that has focus, left to right.
/// Tab cannot walk a dialog's controls, so Left and Right move between its
/// buttons (they stop at the ends), Enter runs the focused one and Escape
/// cancels.
///
/// Start `focused` on the Cancel (or Close) button when the dialog opens.
/// Enter then never runs a destructive action unless the user moved to it.
pub fn dialog_key(focused: &mut usize, buttons: usize, key: DialogKey) -> DialogOutcome {
    if buttons == 0 {
        return if key == DialogKey::Escape { DialogOutcome::Cancel } else { DialogOutcome::Moved };
    }
    *focused = (*focused).min(buttons - 1);
    match key {
        DialogKey::Left => *focused = focused.saturating_sub(1),
        DialogKey::Right => *focused = (*focused + 1).min(buttons - 1),
        DialogKey::Enter => return DialogOutcome::Activate(*focused),
        DialogKey::Escape => return DialogOutcome::Cancel,
    }
    DialogOutcome::Moved
}

/// A button of a dialog's bottom row, with the focus ring when it is the
/// focused one and the dialog is being used with the keyboard.
pub fn dialog_button<'a, M: Clone + 'a>(
    theme: &'a Theme,
    label: impl Into<String>,
    kind: style::Btn,
    ring: bool,
    on_press: Option<M>,
) -> Element<'a, M> {
    crate::focus::ring(theme, widget::text_button(theme, label, kind, on_press), ring, RADIUS_MD)
}

/// Without desktop decorations the window needs its own resize handles:
/// thin strips along the edges and larger corners, laid over everything
/// else. Leave this layer out while the window is maximised.
pub fn resize_edges<'a, M: Clone + 'a>(on_resize: impl Fn(iced::window::Direction) -> M) -> Element<'a, M> {
    use iced::mouse::Interaction as I;
    use iced::window::Direction as D;
    const EDGE: f32 = SPACE_1;
    const CORNER: f32 = SPACE_3;
    let handle = |w: Length, h: Length, direction: D, cursor: I| -> Element<'a, M> {
        mouse_area(container(Space::new()).width(w).height(h)).on_press(on_resize(direction)).interaction(cursor).into()
    };
    let top = row![
        handle(Length::Fixed(CORNER), Length::Fixed(EDGE), D::NorthWest, I::ResizingDiagonallyDown),
        handle(Length::Fill, Length::Fixed(EDGE), D::North, I::ResizingVertically),
        handle(Length::Fixed(CORNER), Length::Fixed(EDGE), D::NorthEast, I::ResizingDiagonallyUp),
    ];
    let bottom = row![
        handle(Length::Fixed(CORNER), Length::Fixed(EDGE), D::SouthWest, I::ResizingDiagonallyUp),
        handle(Length::Fill, Length::Fixed(EDGE), D::South, I::ResizingVertically),
        handle(Length::Fixed(CORNER), Length::Fixed(EDGE), D::SouthEast, I::ResizingDiagonallyDown),
    ];
    let middle = row![
        handle(Length::Fixed(EDGE), Length::Fill, D::West, I::ResizingHorizontally),
        Space::new().width(Length::Fill).height(Length::Fill),
        handle(Length::Fixed(EDGE), Length::Fill, D::East, I::ResizingHorizontally),
    ]
    .height(Length::Fill);
    column![top, middle, bottom].width(Length::Fill).height(Length::Fill).into()
}

/// Up to two letters that stand for a name: the first letters of its first
/// two words (`magma-dev` gives `MD`), or its first two letters when it is
/// one word (`production` gives `PR`).
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let letters: String = match words.as_slice() {
        [] => "?".to_string(),
        [one] => one.chars().take(2).collect(),
        [first, second, ..] => first.chars().take(1).chain(second.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

/// The words for a protected and for a read-only cluster, wherever a
/// cluster is marked: its tile's tooltip, the badges of the title bar.
pub const PROTECTED: &str = "Protected";
pub const READ_ONLY: &str = "Read-only";

/// The shield or the lock on a tile's corner, and the ring in the bar's
/// colour around it; together they are the side of its disc.
pub const GUARD_ICON: f32 = ICON_XS;
pub const GUARD_RING: f32 = 2.0;
const GUARD_MARK: f32 = GUARD_ICON + 2.0 * GUARD_RING;

/// One cluster in the cluster bar.
#[derive(Debug, Clone)]
pub struct ClusterTile<M> {
    /// What identifies the cluster, for the tile's widget id
    /// ([`rail_item_id`]): the context name, whatever the tile is called.
    pub id: String,
    /// The full name, for the tooltip; its initials make the tile.
    pub name: String,
    /// The letters on the tile, when the cluster has a short name of its
    /// own; the initials of `name` otherwise.
    pub short: Option<String>,
    /// Favourites come first, above a divider.
    pub favourite: bool,
    /// The connection state mark on the tile's corner, and its word for
    /// the tooltip ("Connected", "Not connected", ...).
    pub status: Status,
    pub state: String,
    /// The cluster on screen: neutral selected fill and the accent line.
    pub active: bool,
    /// Marked as protected (production): the tile is drawn in the danger
    /// colours with a shield on its corner, and the tooltip says so.
    pub protected: bool,
    /// Read-only in the app: a lock on the tile's corner, in place of
    /// the shield if the cluster is protected too, and a word in the
    /// tooltip.
    pub read_only: bool,
    /// Its shortcut, e.g. `Ctrl+1`, shown in the tooltip.
    pub shortcut: Option<String>,
    pub on_press: M,
    /// A right click, for a menu ([`cluster_menu_y`] places it).
    pub on_menu: Option<M>,
}

/// One cluster in the [`rail`]. The older, smaller description of a
/// tile; [`ClusterTile`] has the rest.
#[derive(Debug, Clone)]
pub struct RailItem<M> {
    /// Shown in the tooltip; its initials make the tile.
    pub name: String,
    /// The state mark on the tile. `None` for a cluster that is not open.
    pub status: Option<Status>,
    /// The cluster on screen.
    pub active: bool,
    pub on_press: M,
    /// A right click, for a menu ([`rail_menu_y`] places it).
    pub on_menu: Option<M>,
}

/// The widget id of the tile of the cluster with this name, for tests.
pub fn rail_item_id(name: &str) -> String {
    format!("rail:{name}")
}

/// The widget ids of the bar's own buttons, for tests.
pub const RAIL_HOME_ID: &str = "rail-home";
pub const RAIL_FLEET_ID: &str = "rail-fleet";
pub const RAIL_ADD_ID: &str = "rail-add";
pub const RAIL_SETTINGS_ID: &str = "rail-settings";

/// What the buttons of the cluster bar that are not clusters do.
#[derive(Debug, Clone)]
pub struct ClusterBarActions<M> {
    /// The catalog button at the top; `home_active` while it is on screen.
    pub on_home: M,
    pub home_active: bool,
    /// The fleet button under it, with its shortcut for the tooltip;
    /// `fleet_active` while the fleet page is on screen. The application's
    /// bar always has it: [`cluster_list_top`] counts on it.
    pub on_fleet: Option<M>,
    pub fleet_active: bool,
    pub fleet_shortcut: Option<String>,
    /// "Add cluster", under the tiles.
    pub on_add: Option<M>,
    /// Settings, at the bottom, with its shortcut for the tooltip.
    pub on_settings: Option<M>,
    pub settings_shortcut: Option<String>,
    /// The tiles were scrolled this far, in pixels from the top: the
    /// offset to take off [`cluster_menu_y`].
    pub on_scroll: Option<fn(f32) -> M>,
}

/// The height of the divider between favourites and the other clusters.
const CLUSTER_DIVIDER: f32 = 24.0;

/// The widget id of the scrolling list of tiles.
pub const CLUSTER_LIST_ID: &str = "cluster-list";

/// Where the scrolling list of tiles starts, from the top of the bar:
/// under the catalog button, the fleet button and their divider, which
/// stay put.
pub fn cluster_list_top() -> f32 {
    header_height(2)
}

/// The height of the top of the bar with this many buttons above the
/// divider.
fn header_height(buttons: usize) -> f32 {
    SPACE_2 + buttons as f32 * (CLUSTER_TILE + CLUSTER_TILE_GAP) + BORDER_WIDTH + CLUSTER_TILE_GAP
}

/// The height of the bottom of the bar, which stays put under the tiles:
/// the Add and Settings buttons, for those of the two that are there.
pub fn cluster_bar_footer(buttons: usize) -> f32 {
    match buttons {
        0 => 0.0,
        n => 2.0 * SPACE_2 + n as f32 * CLUSTER_TILE + (n - 1) as f32 * CLUSTER_TILE_GAP,
    }
}

/// How far the list of tiles should be scrolled so that the tile at
/// `index` is whole inside a list `viewport` px tall that is scrolled by
/// `offset` now. `None` when it already is.
pub fn cluster_scroll_to(index: usize, favourites: usize, total: usize, viewport: f32, offset: f32) -> Option<f32> {
    let top = cluster_menu_y(index, favourites, total) - cluster_list_top();
    let bottom = top + CLUSTER_TILE + SPACE_2;
    if top < offset {
        Some(top.max(0.0))
    } else if bottom > offset + viewport {
        Some((bottom - viewport).max(0.0))
    } else {
        None
    }
}

/// The vertical position, from the top of the bar, of the tile at `index`
/// (in the order given, favourites first) while the list is not scrolled:
/// where to put its pop-up menu. `favourites` is how many of the tiles are
/// favourites.
pub fn cluster_menu_y(index: usize, favourites: usize, total: usize) -> f32 {
    let step = CLUSTER_TILE + CLUSTER_TILE_GAP;
    let home = cluster_list_top();
    let divider = if favourites > 0 && favourites < total && index >= favourites {
        CLUSTER_DIVIDER + CLUSTER_TILE_GAP
    } else {
        0.0
    };
    home + index as f32 * step + divider
}

/// [`cluster_menu_y`] for the older [`rail`], whose tiles have no divider
/// and which has no fleet button above them.
pub fn rail_menu_y(index: usize) -> f32 {
    cluster_menu_y(index, 0, 0) - header_height(2) + header_height(1)
}

/// How a tile or button of the bar is drawn in a state: its fill, the
/// colour of its letters and of its line (`None` is no fill, no line).
///
/// `surface` with a `border-strong` line at rest, `chrome-hover` under
/// the pointer, the neutral `selected` fill for the cluster on screen.
/// Buttons that are not clusters have no line. A protected cluster keeps
/// its `danger-border` line and `danger-text` letters in every state,
/// over `danger-soft` at rest and over the same `chrome-hover` and
/// `selected` fills as any other tile.
pub fn tile_look(active: bool, hovered: bool, outlined: bool, protected: bool) -> (Option<T>, T, Option<T>) {
    let fill = if active {
        Some(T::Selected)
    } else if hovered {
        Some(T::ChromeHover)
    } else if protected {
        Some(T::DangerSoft)
    } else if outlined {
        Some(T::Surface)
    } else {
        None
    };
    let (text, line) = match (protected, outlined) {
        (true, _) => (T::DangerText, Some(T::DangerBorder)),
        (false, outlined) => {
            (if active || hovered { T::Text } else { T::TextSecondary }, outlined.then_some(T::BorderStrong))
        }
    };
    (fill, text, line)
}

/// What stands on the corner of a cluster's tile: a shield for a
/// protected cluster, a lock for a read-only one. One that is both shows
/// the lock, the stricter of the two, and its tile stays in the danger
/// colours, which the lock takes too.
pub fn guard_icon(protected: bool, read_only: bool) -> Option<(Icon, T)> {
    match (protected, read_only) {
        (true, true) => Some((Icon::Lock, T::Danger)),
        (true, false) => Some((Icon::Shield, T::Danger)),
        (false, true) => Some((Icon::Lock, T::TextSecondary)),
        (false, false) => None,
    }
}

fn tile_style(
    theme: &Theme,
    active: bool,
    outlined: bool,
    protected: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (fill, text, line) = tile_look(active, hovered, outlined, protected);
        button::Style {
            background: fill.map(|token| theme.color(token).into()),
            text_color: theme.color(text),
            border: iced::Border {
                color: line.map_or(iced::Color::TRANSPARENT, |token| theme.color(token)),
                width: BORDER_WIDTH,
                radius: RADIUS_MD.into(),
            },
            shadow: iced::Shadow::default(),
            snap: true,
        }
    }
}

/// The cluster bar: the catalog button, then the favourite clusters, a
/// divider and the other clusters in a list that scrolls when it is too
/// long, and the Add and Settings buttons, which stay at the bottom. A
/// tile shows the cluster's two-letter short name and its connection
/// state; hovering shows the full name, the state and the shortcut at once.
/// `cursor` is the tile that wears the focus ring, while the bar has
/// keyboard focus.
pub fn cluster_bar<'a, M: Clone + 'a>(
    theme: &'a Theme,
    actions: ClusterBarActions<M>,
    tiles: impl IntoIterator<Item = ClusterTile<M>>,
    cursor: Option<usize>,
) -> Element<'a, M> {
    // The accent line on the bar's left edge beside the current tile.
    let slot = |active: bool, content: Element<'a, M>| -> Element<'a, M> {
        let marker =
            container(Space::new()).width(2).height(CLUSTER_TILE - SPACE_2).style(style::accent_line(theme, active));
        row![marker, Space::new().width((CLUSTER_BAR_WIDTH - CLUSTER_TILE) / 2.0 - 2.0), content]
            .align_y(Alignment::Center)
            .into()
    };
    let glyph_button = |glyph: Icon, id: &'static str, active: bool, on_press: Option<M>| {
        button(container(widget::icon(theme, glyph, RAIL_ICON, T::TextSecondary)).id(id).center(Length::Fill))
            .width(CLUSTER_TILE)
            .height(CLUSTER_TILE)
            .padding(0)
            .style(tile_style(theme, active, false, false))
            .on_press_maybe(on_press)
    };

    let home = glyph_button(Icon::LayoutGrid, RAIL_HOME_ID, actions.home_active, Some(actions.on_home));
    let mut header = column![slot(
        actions.home_active,
        crate::tip::tip_at(
            theme,
            home,
            text("Clusters").size(UI_SMALL).wrapping(Wrapping::None),
            crate::tip::Position::Right,
            std::time::Duration::ZERO,
        )
    )]
    .spacing(CLUSTER_TILE_GAP)
    .padding(Padding { top: SPACE_2, bottom: CLUSTER_TILE_GAP, ..Padding::ZERO });
    // The fleet: every open cluster side by side.
    if actions.on_fleet.is_some() {
        let fleet = glyph_button(Icon::HeartPulse, RAIL_FLEET_ID, actions.fleet_active, actions.on_fleet);
        let mut tip =
            row![text("Fleet").size(UI_SMALL).wrapping(Wrapping::None)].spacing(SPACE_2).align_y(Alignment::Center);
        if let Some(shortcut) = &actions.fleet_shortcut {
            tip = tip.push(crate::tip::key_caps(theme, shortcut));
        }
        header = header.push(slot(
            actions.fleet_active,
            crate::tip::tip_at(theme, fleet, tip, crate::tip::Position::Right, std::time::Duration::ZERO),
        ));
    }
    let header = header.push(container(widget::divider_h(theme)).padding(Padding::from([0.0, SPACE_2])));
    let mut list = column![].spacing(CLUSTER_TILE_GAP);

    let tiles: Vec<ClusterTile<M>> = tiles.into_iter().collect();
    let favourites = tiles.iter().filter(|tile| tile.favourite).count();
    let total = tiles.len();
    for (index, tile) in tiles.into_iter().enumerate() {
        if index == favourites && favourites > 0 && favourites < total {
            // The divider between favourites and the rest.
            list = list.push(
                container(container(widget::divider_h(theme)).padding(Padding::from([0.0, SPACE_3])))
                    .center_y(CLUSTER_DIVIDER),
            );
        }
        let letters = tile.short.clone().unwrap_or_else(|| initials(&tile.name));
        let face = container(text(letters).size(UI_SMALL).font(font::UI_SEMIBOLD).wrapping(Wrapping::None))
            .id(rail_item_id(&tile.id))
            .center(Length::Fill);
        // The state mark overhangs the bottom-right corner, with a ring in
        // the bar's colour.
        let dot =
            container(Space::new()).width(BADGE_DOT).height(BADGE_DOT).style(style::ringed_dot(theme, tile.status));
        let mut content = stack![face, pin(dot).x(CLUSTER_TILE - BADGE_DOT + 3.0).y(CLUSTER_TILE - BADGE_DOT + 3.0)]
            .width(CLUSTER_TILE)
            .height(CLUSTER_TILE);
        // What guards the cluster sits in the top-right corner (the tile
        // clips what overhangs it by more than its ring), on a disc in
        // the bar's colour.
        let guard = guard_icon(tile.protected, tile.read_only);
        if let Some((glyph, token)) = guard {
            let mark = container(widget::icon(theme, glyph, GUARD_ICON, token))
                .center(GUARD_MARK)
                .style(style::guard_mark(theme));
            // The ring overhangs the tile, the icon stays within it.
            content = content.push(pin(mark).x(CLUSTER_TILE - GUARD_MARK + GUARD_RING).y(-GUARD_RING));
        }
        let pressable = button(content)
            .width(CLUSTER_TILE)
            .height(CLUSTER_TILE)
            .padding(0)
            .clip(false)
            .style(tile_style(theme, tile.active, true, tile.protected))
            .on_press(tile.on_press);
        let pressable: Element<'a, M> = match tile.on_menu {
            Some(on_menu) => mouse_area(pressable).on_right_press(on_menu).into(),
            None => pressable.into(),
        };
        let ringed = crate::focus::ring(theme, pressable, cursor == Some(index), RADIUS_MD);
        // The tooltip: the full name, the state as mark and word, the shortcut.
        let mut tip = row![
            text(tile.name).size(UI_SMALL).wrapping(Wrapping::None),
            widget::status_dot(theme, tile.status),
            text(tile.state).size(UI_SMALL).color(theme.color(T::TextSecondary)).wrapping(Wrapping::None),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
        if tile.protected {
            tip = tip.push(
                text(PROTECTED)
                    .size(UI_SMALL)
                    .font(font::UI_SEMIBOLD)
                    .color(theme.color(T::Danger))
                    .wrapping(Wrapping::None),
            );
        }
        if tile.read_only {
            tip =
                tip.push(text(READ_ONLY).size(UI_SMALL).color(theme.color(T::TextSecondary)).wrapping(Wrapping::None));
        }
        if let Some(shortcut) = &tile.shortcut {
            tip = tip.push(crate::tip::key_caps(theme, shortcut));
        }
        list = list.push(slot(
            tile.active,
            crate::tip::tip_at(theme, ringed, tip, crate::tip::Position::Right, std::time::Duration::ZERO),
        ));
    }
    let mut tiles = scrollable(list.padding(Padding { bottom: SPACE_2, ..Padding::ZERO }).width(CLUSTER_BAR_WIDTH))
        .id(CLUSTER_LIST_ID)
        .height(Length::Fill)
        .direction(crate::scroll::vertical())
        .style(style::scroll(theme));
    if let Some(on_scroll) = actions.on_scroll {
        tiles = tiles.on_scroll(move |viewport| on_scroll(viewport.absolute_offset().y));
    }

    // Add and Settings stay at the bottom, whatever the list does.
    let mut footer = column![].spacing(CLUSTER_TILE_GAP).padding(Padding::from([SPACE_2, 0.0]));
    let mut footed = false;
    if actions.on_add.is_some() {
        let add = glyph_button(Icon::Plus, RAIL_ADD_ID, false, actions.on_add);
        footer = footer.push(slot(false, crate::tip::tip_with_keys(theme, add, "Add cluster", None)));
        footed = true;
    }
    if actions.on_settings.is_some() {
        let settings = glyph_button(Icon::Settings, RAIL_SETTINGS_ID, false, actions.on_settings);
        let tipped = crate::tip::tip_at(
            theme,
            settings,
            {
                let mut content = row![text("Settings").size(UI_SMALL).wrapping(Wrapping::None)]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center);
                if let Some(shortcut) = &actions.settings_shortcut {
                    content = content.push(crate::tip::key_caps(theme, shortcut));
                }
                content
            },
            crate::tip::Position::Right,
            crate::tip::DELAY,
        );
        footer = footer.push(slot(false, tipped));
        footed = true;
    }
    let mut bar = column![header, tiles];
    if footed {
        bar = bar.push(footer);
    }
    container(bar).width(CLUSTER_BAR_WIDTH).height(Length::Fill).style(style::chrome(theme)).into()
}

/// The cluster bar with the smaller description of its tiles: no
/// favourites divider, no Add or Settings buttons. [`cluster_bar`] has the
/// rest.
pub fn rail<'a, M: Clone + 'a>(
    theme: &'a Theme,
    _home_tip: &str,
    home_active: bool,
    on_home: M,
    items: impl IntoIterator<Item = RailItem<M>>,
) -> Element<'a, M> {
    let tiles = items.into_iter().map(|item| ClusterTile {
        id: item.name.clone(),
        short: None,
        name: item.name,
        favourite: false,
        status: item.status.unwrap_or(Status::Inactive),
        state: match item.status {
            Some(status) => status.label().to_string(),
            None => "Not connected".to_string(),
        },
        active: item.active,
        protected: false,
        read_only: false,
        shortcut: None,
        on_press: item.on_press,
        on_menu: item.on_menu,
    });
    let actions = ClusterBarActions {
        on_home,
        home_active,
        on_fleet: None,
        fleet_active: false,
        fleet_shortcut: None,
        on_add: None,
        on_settings: None,
        settings_shortcut: None,
        on_scroll: None,
    };
    cluster_bar(theme, actions, tiles, None)
}

/// A star toggle: filled when `on`.
pub fn star<'a, M: Clone + 'a>(theme: &'a Theme, id: impl Into<String>, on: bool, on_press: M) -> Element<'a, M> {
    let glyph = svg(if on { Icon::StarFilled } else { Icon::Star }.handle())
        .width(ICON_MD)
        .height(ICON_MD)
        .style(style::star(theme, on));
    button(container(glyph).id(id.into()).center(Length::Fill))
        .width(ICON_BUTTON)
        .height(ICON_BUTTON)
        .padding(0)
        .style(style::btn(theme, style::Btn::Ghost))
        .on_press(on_press)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_come_from_the_first_two_words() {
        assert_eq!(initials("magma-dev"), "MD");
        assert_eq!(initials("production"), "PR");
        assert_eq!(initials("gke_project_europe-west1_main"), "GP");
        assert_eq!(initials("k"), "K");
        assert_eq!(initials("admin@lab"), "AL");
        assert_eq!(initials("--"), "?");
        assert_eq!(initials(""), "?");
        assert_eq!(initials("élan vital"), "ÉV");
    }

    #[test]
    fn dialog_buttons_are_walked_with_left_and_right() {
        // [Delete, Cancel]: focus starts on Cancel, the second button.
        let mut focused = 1;
        assert_eq!(dialog_key(&mut focused, 2, DialogKey::Enter), DialogOutcome::Activate(1), "Enter is Cancel");
        assert_eq!(dialog_key(&mut focused, 2, DialogKey::Right), DialogOutcome::Moved);
        assert_eq!(focused, 1, "Right stops at the last button");
        assert_eq!(dialog_key(&mut focused, 2, DialogKey::Left), DialogOutcome::Moved);
        assert_eq!(focused, 0);
        assert_eq!(dialog_key(&mut focused, 2, DialogKey::Left), DialogOutcome::Moved);
        assert_eq!(focused, 0, "Left stops at the first");
        assert_eq!(
            dialog_key(&mut focused, 2, DialogKey::Enter),
            DialogOutcome::Activate(0),
            "only after moving there"
        );
        assert_eq!(dialog_key(&mut focused, 2, DialogKey::Escape), DialogOutcome::Cancel);
        // A position past the end is brought back; no buttons, nothing to run.
        let mut stale = 7;
        assert_eq!(dialog_key(&mut stale, 2, DialogKey::Enter), DialogOutcome::Activate(1));
        let mut none = 0;
        assert_eq!(dialog_key(&mut none, 0, DialogKey::Enter), DialogOutcome::Moved);
        assert_eq!(dialog_key(&mut none, 0, DialogKey::Escape), DialogOutcome::Cancel);
    }

    #[test]
    fn menus_line_up_under_their_titles() {
        let labels = ["File", "View", "Help"];
        assert_eq!(menu_x(&labels, 0), MENUS_LEFT);
        assert_eq!(menu_x(&labels, 1), MENUS_LEFT + menu_title_width("File"));
        assert_eq!(menu_x(&labels, 2), menu_x(&labels, 1) + menu_title_width("View"));
        assert_eq!(rail_menu_y(1) - rail_menu_y(0), CLUSTER_TILE + CLUSTER_TILE_GAP);
        // Past the favourites there is the divider.
        assert_eq!(cluster_menu_y(1, 1, 3) - cluster_menu_y(0, 1, 3), CLUSTER_TILE + 2.0 * CLUSTER_TILE_GAP + 24.0);
        assert_eq!(
            cluster_menu_y(1, 2, 2) - cluster_menu_y(0, 2, 2),
            CLUSTER_TILE + CLUSTER_TILE_GAP,
            "no divider when all are favourites"
        );
    }

    #[test]
    fn a_protected_tile_keeps_its_line_and_letters_over_the_usual_fills() {
        let danger = (T::DangerText, Some(T::DangerBorder));
        let look = |active, hovered| {
            let (fill, text, line) = tile_look(active, hovered, true, true);
            (fill, (text, line))
        };
        // At rest its own ground; open and under the pointer the fills
        // every tile has, so the open cluster reads as open.
        assert_eq!(look(false, false), (Some(T::DangerSoft), danger));
        assert_eq!(look(false, true), (Some(T::ChromeHover), danger));
        assert_eq!(look(true, false), (Some(T::Selected), danger));
        assert_eq!(look(true, true), (Some(T::Selected), danger));
        // The other tiles are as they were.
        assert_eq!(tile_look(false, false, true, false), (Some(T::Surface), T::TextSecondary, Some(T::BorderStrong)));
        assert_eq!(tile_look(true, false, true, false), (Some(T::Selected), T::Text, Some(T::BorderStrong)));
        assert_eq!(tile_look(false, true, false, false), (Some(T::ChromeHover), T::Text, None));
        assert_eq!(tile_look(false, false, false, false), (None, T::TextSecondary, None));
    }

    #[test]
    fn the_corner_of_a_tile_shows_a_shield_or_the_lock() {
        assert_eq!(guard_icon(true, false), Some((Icon::Shield, T::Danger)));
        assert_eq!(guard_icon(false, true), Some((Icon::Lock, T::TextSecondary)));
        // Both: the lock, on a tile that stays in the danger colours.
        assert_eq!(guard_icon(true, true), Some((Icon::Lock, T::Danger)));
        assert_eq!(guard_icon(false, false), None);
    }
}
