//! Application chrome: the window's own title bar with menus and window
//! buttons, drop-down and pop-up menus, dialogs, and the cluster rail.
//!
//! The title bar replaces the desktop's decorations, so the window needs
//! three things from the application: a drag when the bar is pressed, the
//! minimise, maximise and close actions, and [`resize_edges`] laid over
//! the whole window. Overlays ([`menu_dropdown`], [`popup_menu`],
//! [`modal`]) are layers for an `iced::widget::stack` above the content.

use iced::widget::text::Wrapping;
use iced::widget::{
    Space, button, column, container, mouse_area, opaque, pin, row, scrollable, stack, svg, text, tooltip,
};
use iced::{Alignment, Element, Length, Padding};

use crate::font;
use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::style;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::widget;

/// One row of a menu.
#[derive(Debug, Clone)]
pub enum MenuItem<M> {
    Action {
        label: String,
        /// Shown before the label.
        icon: Option<Icon>,
        /// Shows a check mark before the label.
        checked: bool,
        /// `None` shows the row disabled.
        on_press: Option<M>,
    },
    Separator,
}

impl<M> MenuItem<M> {
    pub fn action(label: impl Into<String>, on_press: M) -> Self {
        MenuItem::Action { label: label.into(), icon: None, checked: false, on_press: Some(on_press) }
    }

    /// A row that shows whether an option is on.
    pub fn checked(label: impl Into<String>, checked: bool, on_press: M) -> Self {
        MenuItem::Action { label: label.into(), icon: None, checked, on_press: Some(on_press) }
    }

    pub fn disabled(label: impl Into<String>) -> Self {
        MenuItem::Action { label: label.into(), icon: None, checked: false, on_press: None }
    }

    /// The same row with an icon before its label, if there is one.
    pub fn with_icon(mut self, glyph: Option<Icon>) -> Self {
        if let MenuItem::Action { icon, .. } = &mut self {
            *icon = glyph;
        }
        self
    }
}

/// Width of a menu title in the bar, fixed so its drop-down can be placed
/// under it without measuring text.
pub fn menu_title_width(label: &str) -> f32 {
    label.chars().count() as f32 * 7.5 + 2.0 * SPACE_3
}

/// The horizontal position of the drop-down of the menu at `index`.
pub fn menu_x(labels: &[&str], index: usize) -> f32 {
    SPACE_1 + labels.iter().take(index).map(|l| menu_title_width(l)).sum::<f32>()
}

/// The rows of a menu on a floating surface.
pub fn menu_list<'a, M: Clone + 'a>(theme: &'a Theme, items: impl IntoIterator<Item = MenuItem<M>>) -> Element<'a, M> {
    let items: Vec<MenuItem<M>> = items.into_iter().collect();
    // Where some rows have icons, the others keep the slot.
    let any_icon = items.iter().any(|item| matches!(item, MenuItem::Action { icon: Some(_), .. }));
    let any_check = items.iter().any(|item| matches!(item, MenuItem::Action { checked: true, .. }));
    let mut list = column![].spacing(0);
    for item in items {
        list = match item {
            MenuItem::Separator => {
                list.push(container(widget::divider_h(theme)).padding(Padding::from([SPACE_1, 0.0])))
            }
            MenuItem::Action { label, icon, checked, on_press } => {
                let mut content = row![].spacing(SPACE_2).height(Length::Fill).align_y(Alignment::Center);
                // The check mark has its own column only in a menu that
                // has checked rows; otherwise the icons start the row.
                if checked {
                    content = content.push(widget::icon(theme, Icon::Check, ICON_SM, T::Text));
                } else if any_check || !any_icon {
                    content = content.push(Space::new().width(ICON_SM));
                }
                let token = if on_press.is_some() { T::TextSecondary } else { T::TextMuted };
                match icon {
                    Some(glyph) => content = content.push(widget::icon(theme, glyph, ICON_MD, token)),
                    None if any_icon => content = content.push(Space::new().width(ICON_MD)),
                    None => {}
                }
                let content = content.push(text(label).size(UI).wrapping(Wrapping::None).width(Length::Fill));
                list.push(
                    button(content)
                        .width(Length::Fill)
                        .height(MENU_ITEM_HEIGHT)
                        .padding(Padding::from([0.0, SPACE_2]))
                        .style(style::menu_item(theme))
                        .on_press_maybe(on_press),
                )
            }
        };
    }
    container(list).width(MENU_WIDTH).padding(SPACE_1).style(style::popover(theme, RADIUS_MD)).into()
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
    let mut bar = row![].spacing(0).align_y(Alignment::Center);
    for (index, label) in menus.iter().enumerate() {
        let title = button(text(label.to_string()).size(UI).height(Length::Fill).align_y(Alignment::Center).center())
            .padding(Padding::from([0.0, SPACE_3]))
            .width(menu_title_width(label))
            .height(TITLE_BAR_HEIGHT - SPACE_2)
            .style(style::menu_title(theme, open == Some(index)))
            .on_press(on_open(index));
        // While a menu is open, moving over another title opens that one.
        bar = bar.push(mouse_area(title).on_enter(on_hover(index)));
    }

    let caption = text(title.into()).size(UI).color(theme.color(T::TextMuted)).wrapping(Wrapping::None);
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
                let glyph = svg(glyph.handle()).width(ICON_SM).height(ICON_SM).style(style::window_glyph(theme, close));
                button(container(glyph).id(id).center(Length::Fill))
                    .width(WINDOW_BUTTON_WIDTH)
                    .height(TITLE_BAR_HEIGHT)
                    .padding(0)
                    .style(style::window_button(theme, close))
                    .on_press(on_press)
            };
            let maximize = if controls.maximized { Icon::Restore } else { Icon::Maximize };
            bar = bar
                .push(window_button(Icon::Minus, MINIMIZE_ID, controls.on_minimize, false))
                .push(window_button(maximize, MAXIMIZE_ID, controls.on_toggle_maximize, false))
                .push(window_button(Icon::Close, CLOSE_ID, controls.on_close, true));
        }
    }
    column![
        container(bar.padding(Padding { left: SPACE_1, ..Padding::ZERO }))
            .width(Length::Fill)
            .height(TITLE_BAR_HEIGHT)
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
    let top = TITLE_BAR_HEIGHT + BORDER_WIDTH;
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
            scrollable(container(body.into()).padding(SPACE_4)).style(style::scroll(theme)),
        ]
        .width(Length::Fill),
    )
    .width(width)
    .style(style::dialog(theme))
    .into()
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

/// One cluster in the [`rail`].
#[derive(Debug, Clone)]
pub struct RailItem<M> {
    /// Shown in the tooltip; its initials and colour make the avatar.
    pub name: String,
    /// The state dot on the avatar. `None` for a cluster that is not open,
    /// whose avatar is dimmed.
    pub status: Option<Status>,
    /// The cluster on screen.
    pub active: bool,
    pub on_press: M,
    /// A right click, for a menu ([`rail_menu_y`] places it).
    pub on_menu: Option<M>,
}

/// The widget id of the avatar of the cluster with this name, for tests.
pub fn rail_item_id(name: &str) -> String {
    format!("rail:{name}")
}

/// The widget id of the rail's home button, for tests.
pub const RAIL_HOME_ID: &str = "rail-home";

const RAIL_GAP: f32 = SPACE_2;
const RAIL_HOME_HEIGHT: f32 = AVATAR + 2.0 * RAIL_GAP + BORDER_WIDTH;

/// The vertical position, from the top of the rail, of the avatar at
/// `index`: where to put its pop-up menu.
pub fn rail_menu_y(index: usize) -> f32 {
    RAIL_GAP + RAIL_HOME_HEIGHT + index as f32 * (AVATAR + RAIL_GAP)
}

/// The cluster rail: a narrow strip with a home button and one avatar per
/// cluster. Hovering an avatar shows the cluster's name.
pub fn rail<'a, M: Clone + 'a>(
    theme: &'a Theme,
    home_tip: &str,
    home_active: bool,
    on_home: M,
    items: impl IntoIterator<Item = RailItem<M>>,
) -> Element<'a, M> {
    let tip = |content: Element<'a, M>, label: String| -> Element<'a, M> {
        tooltip(
            content,
            container(text(label).size(UI_SMALL).wrapping(Wrapping::None))
                .padding(Padding::from([SPACE_1, SPACE_2]))
                .style(style::popover(theme, RADIUS_SM)),
            tooltip::Position::Right,
        )
        .gap(SPACE_1)
        .into()
    };
    let slot = |active: bool, content: Element<'a, M>| -> Element<'a, M> {
        let marker = container(Space::new())
            .width(RAIL_MARKER)
            .height(AVATAR - 2.0 * SPACE_2)
            .style(style::accent_line(theme, active));
        row![marker, Space::new().width((RAIL_WIDTH - AVATAR) / 2.0 - RAIL_MARKER), content]
            .align_y(Alignment::Center)
            .into()
    };

    let home = button(
        container(widget::icon(theme, Icon::Clusters, RAIL_ICON, T::TextSecondary))
            .id(RAIL_HOME_ID)
            .center(Length::Fill),
    )
    .width(AVATAR)
    .height(AVATAR)
    .padding(0)
    .style(style::rail_button(theme, home_active))
    .on_press(on_home);
    let mut list = column![
        slot(home_active, tip(home.into(), home_tip.to_string())),
        container(widget::divider_h(theme)).padding(Padding::from([0.0, SPACE_2])),
    ]
    .spacing(RAIL_GAP);

    for item in items {
        let face = container(text(initials(&item.name)).size(UI).font(font::UI_SEMIBOLD).wrapping(Wrapping::None))
            .id(rail_item_id(&item.name))
            .center(Length::Fill)
            .style(style::avatar(&item.name, item.status.is_none()));
        let mut avatar = stack![face].width(AVATAR).height(AVATAR);
        if let Some(status) = item.status {
            let dot =
                container(Space::new()).width(BADGE_DOT).height(BADGE_DOT).style(style::ringed_dot(theme, status));
            // Overhang the corner a little, like a notification badge.
            avatar = avatar.push(pin(dot).x(AVATAR - BADGE_DOT + 2.0).y(AVATAR - BADGE_DOT + 2.0));
        }
        let pressable = button(avatar).padding(0).style(style::bare(theme)).on_press(item.on_press);
        let pressable: Element<'a, M> = match item.on_menu {
            Some(on_menu) => mouse_area(pressable).on_right_press(on_menu).into(),
            None => pressable.into(),
        };
        list = list.push(slot(item.active, tip(pressable, item.name)));
    }

    container(scrollable(list.padding(Padding::from([RAIL_GAP, 0.0])).width(RAIL_WIDTH)).style(style::scroll(theme)))
        .width(RAIL_WIDTH)
        .height(Length::Fill)
        .style(style::chrome(theme))
        .into()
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
    fn menus_line_up_under_their_titles() {
        let labels = ["File", "View", "Help"];
        assert_eq!(menu_x(&labels, 0), SPACE_1);
        assert_eq!(menu_x(&labels, 1), SPACE_1 + menu_title_width("File"));
        assert_eq!(menu_x(&labels, 2), menu_x(&labels, 1) + menu_title_width("View"));
        assert!(rail_menu_y(1) - rail_menu_y(0) == AVATAR + SPACE_2);
    }
}
