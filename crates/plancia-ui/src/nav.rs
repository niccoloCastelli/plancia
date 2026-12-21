//! The accordion navigation of a sidebar: top-level items, and groups that
//! open to show their own items.
//!
//! Several groups can be open at once; which ones is the caller's state.
//! A closed group that holds the selected item is highlighted itself, so
//! the selection never disappears from view.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, hover, mouse_area, row, scrollable, stack, text};
use iced::{Alignment, Background, Element, Length, Padding, Shadow, border};

use crate::focus;
use crate::font;
use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::style;
use crate::theme::{ColorToken as T, Theme};
use crate::tip;
use crate::typography::*;
use crate::widget;

/// Something to go to: a top-level entry, or an entry inside a group.
#[derive(Debug, Clone)]
pub struct NavLeaf<M> {
    pub label: String,
    pub icon: Option<Icon>,
    /// A number shown at the right, e.g. how many objects the entry lists.
    /// The application supplies it; the widget only shows it.
    pub count: Option<usize>,
    pub selected: bool,
    pub on_press: M,
    /// A few words after the label, in the secondary colour: where the
    /// thing is, e.g. the namespace of a pinned object. It gives way to
    /// the label: it is cut first.
    pub detail: Option<String>,
    /// How the thing stands, as a mark at the right end of the row.
    pub status: Option<Status>,
    /// The thing is not there (a pinned object that was deleted): the
    /// icon and the label are drawn muted.
    pub dim: bool,
    /// What the tooltip of the row says. Without it a row has a tooltip
    /// only when its label was cut: the whole label.
    pub tip: Option<String>,
    /// Sent when the row is pressed with the right button: the
    /// application shows the row's menu.
    pub on_menu: Option<M>,
    /// The words after the label are never cut: the label gives way to
    /// them. For words that tell two entries of the same label apart.
    pub detail_whole: bool,
    /// The icon is drawn small, centred in the slot of the others: for
    /// a mark such as a chevron, which is no icon of a thing.
    pub small_icon: bool,
}

impl<M> NavLeaf<M> {
    pub fn new(label: impl Into<String>, icon: Option<Icon>, selected: bool, on_press: M) -> Self {
        Self {
            label: label.into(),
            icon,
            count: None,
            selected,
            on_press,
            detail: None,
            status: None,
            dim: false,
            tip: None,
            on_menu: None,
            detail_whole: false,
            small_icon: false,
        }
    }

    /// The same entry with its words after the label kept whole: the
    /// label is cut for them.
    pub fn with_whole_detail(mut self) -> Self {
        self.detail_whole = true;
        self
    }

    /// The same entry with its icon drawn small, as a mark.
    pub fn with_small_icon(mut self) -> Self {
        self.small_icon = true;
        self
    }

    /// The same entry with a menu of its own, asked for with the right
    /// button.
    pub fn with_menu(mut self, on_menu: M) -> Self {
        self.on_menu = Some(on_menu);
        self
    }

    /// The same entry with a few words after its label.
    pub fn with_detail(mut self, detail: Option<String>) -> Self {
        self.detail = detail.filter(|detail| !detail.is_empty());
        self
    }

    /// The same entry with a status mark at its right end.
    pub fn with_status(mut self, status: Option<Status>) -> Self {
        self.status = status;
        self
    }

    /// The same entry drawn muted: what it leads to is not there.
    pub fn dimmed(mut self, dim: bool) -> Self {
        self.dim = dim;
        self
    }

    /// The same entry with this tooltip.
    pub fn with_tip(mut self, tip: impl Into<String>) -> Self {
        self.tip = Some(tip.into());
        self
    }
}

/// The most room the words after a label take, as a share of the row.
const DETAIL_SHARE: f32 = 0.4;

/// What a group holds: entries, headings between them, and groups of
/// its own, one level deep, that open and close like it does.
#[derive(Debug, Clone)]
pub enum NavChild<M> {
    Heading(String),
    Item(NavLeaf<M>),
    /// A group inside the group. Its children are entries; a group
    /// inside it is not drawn.
    Group(NavGroup<M>),
}

/// A group that opens and closes.
#[derive(Debug, Clone)]
pub struct NavGroup<M> {
    pub label: String,
    pub icon: Option<Icon>,
    pub open: bool,
    pub on_toggle: M,
    pub children: Vec<NavChild<M>>,
    /// A number shown at the right of a group inside a group, e.g. how
    /// many entries it holds.
    pub count: Option<usize>,
}

impl<M> NavGroup<M> {
    /// Whether the selected entry is somewhere inside.
    pub fn holds_selection(&self) -> bool {
        self.children.iter().any(|child| match child {
            NavChild::Item(item) => item.selected,
            NavChild::Group(group) => group.holds_selection(),
            NavChild::Heading(_) => false,
        })
    }
}

#[derive(Debug, Clone)]
pub enum NavNode<M> {
    Item(NavLeaf<M>),
    Group(NavGroup<M>),
}

/// The widget id of the row of the group with this label, for tests.
pub fn group_id(label: &str) -> String {
    format!("nav-group:{label}")
}

/// The widget id of the icon of the entry with this label in a collapsed
/// sidebar, for tests.
pub fn collapsed_id(label: &str) -> String {
    format!("nav-icon:{label}")
}

/// A row of the menu on `bg-subtle`: `text-secondary` at rest, `text` on
/// `chrome-hover` under the pointer, and the neutral `selected` fill with
/// `text` for the current item.
fn row_style(
    theme: &Theme,
    selected: bool,
    group: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    leaf_style(theme, selected, group, false)
}

/// [`row_style`] for an entry that may be `dim`: its label is
/// `text-muted` at rest and `text-secondary` on the hover fill, where
/// `text-muted` is not allowed.
fn leaf_style(
    theme: &Theme,
    selected: bool,
    group: bool,
    dim: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if selected {
            Some(theme.color(T::Selected))
        } else if hovered {
            Some(theme.color(T::ChromeHover))
        } else {
            None
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color: theme.color(match (dim, selected || hovered || group) {
                (true, true) => T::TextSecondary,
                (true, false) => T::TextMuted,
                (false, true) => T::Text,
                (false, false) => T::TextSecondary,
            }),
            border: border::rounded(RADIUS_MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// `keep_slot` leaves room for an icon the item does not have, so its
/// label lines up with its neighbours that have one.
/// A label in `room` pixels: whole, or cut and ended with an ellipsis,
/// then with its whole text for a tooltip. Without a known room it is
/// left whole.
fn fitted(label: String, font: iced::Font, room: Option<f32>) -> (String, Option<String>) {
    match room.map(|room| crate::measure::fit(&label, UI, font, room.max(0.0))) {
        Some((shown, true)) => (shown, Some(label)),
        _ => (label, None),
    }
}

/// `row` with the whole label in a tooltip beside it, when it was cut.
fn named<'a, M: 'a>(theme: &'a Theme, row: Element<'a, M>, whole: Option<String>) -> Element<'a, M> {
    match whole {
        Some(whole) => tip::tip_at(
            theme,
            row,
            text(whole).size(UI_SMALL).wrapping(Wrapping::None),
            tip::Position::Right,
            tip::DELAY,
        ),
        None => row,
    }
}

fn leaf<'a, M: Clone + 'a>(
    theme: &'a Theme,
    item: NavLeaf<M>,
    indent: f32,
    keep_slot: bool,
    ring: bool,
    width: Option<f32>,
) -> Element<'a, M> {
    let weight = if item.selected { font::UI_MEDIUM } else { font::UI };
    let count = item.count.map(|count| count.to_string());
    let mark = if item.status.is_some() { STATUS_DOT + NAV_GAP } else { 0.0 };
    // What is left for the label between the icon and the count.
    let room = width.map(|width| {
        let icon = if item.icon.is_some() || keep_slot { ICON_MD + NAV_GAP } else { 0.0 };
        let count = count.as_deref().map_or(0.0, |count| crate::measure::width(count, UI_SMALL, font::UI) + NAV_GAP);
        width - 2.0 * SPACE_2 - indent - SPACE_2 - icon - count - mark
    });
    // The words after the label take what they need, up to their share
    // of the row; the label has the rest.
    let detail = item.detail.map(|detail| match room {
        Some(room) => {
            let share = if item.detail_whole { 1.0 } else { DETAIL_SHARE };
            let most = (room * share).max(0.0);
            let (shown, _) = crate::measure::fit(&detail, UI_SMALL, font::UI, most);
            let taken = crate::measure::width(&shown, UI_SMALL, font::UI) + NAV_GAP;
            (shown, taken)
        }
        None => (detail, 0.0),
    });
    let room = room.map(|room| room - detail.as_ref().map_or(0.0, |(_, taken)| *taken));
    let (label, whole) = fitted(item.label, weight, room);
    let whole = item.tip.or(whole);
    let mut content = row![].spacing(NAV_GAP).align_y(Alignment::Center);
    if let Some(glyph) = item.icon {
        // The colour of the label at rest.
        // A dim entry keeps it: `text-muted` is not for a hover fill.
        let token = if item.selected && !item.dim { T::Text } else { T::TextSecondary };
        content = content.push(match item.small_icon {
            true => container(widget::icon(theme, glyph, ICON_SM, token)).center_x(ICON_MD).into(),
            false => widget::icon(theme, glyph, ICON_MD, token),
        });
    } else if keep_slot {
        content = content.push(Space::new().width(ICON_MD));
    }
    // The label takes the colour of the row's style: a dim one is muted
    // at rest and secondary under the pointer.
    let name = text(label).size(UI).font(weight).wrapping(Wrapping::None);
    content = content.push(container(name).width(Length::Fill).clip(true));
    if let Some((detail, _)) = detail {
        content =
            content.push(text(detail).size(UI_SMALL).color(theme.color(T::TextSecondary)).wrapping(Wrapping::None));
    }
    if let Some(count) = count {
        // Never `text-muted`: the row may be on its hover or selected fill.
        let token = if item.selected { T::Text } else { T::TextSecondary };
        content = content.push(text(count).size(UI_SMALL).color(theme.color(token)).wrapping(Wrapping::None));
    }
    if let Some(status) = item.status {
        content = content.push(crate::status::mark(theme, status));
    }
    let row = button(container(content).center_y(Length::Fill).padding(Padding {
        left: indent,
        right: SPACE_2,
        ..Padding::ZERO
    }))
    .width(Length::Fill)
    .height(NAV_ITEM_HEIGHT)
    .padding(0)
    .style(leaf_style(theme, item.selected, false, item.dim))
    .on_press(item.on_press);
    let row = focus::ring_inside(theme, row, ring, RADIUS_MD);
    let row: Element<'a, M> = match item.on_menu {
        Some(on_menu) => mouse_area(row).on_right_press(on_menu).into(),
        None => row,
    };
    named(theme, row, whole)
}

/// A row of the accordion as the keyboard sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Item,
    /// A group row, open or closed; `parent` is the row of the group it
    /// is in, for a group inside a group.
    Group {
        open: bool,
        parent: Option<usize>,
    },
    /// An item inside the group whose row is at this index.
    Child {
        group: usize,
    },
}

/// The rows the keyboard can be on, top to bottom, with what Enter does.
fn rows<M: Clone>(nodes: &[NavNode<M>]) -> Vec<(RowKind, M)> {
    let mut rows = Vec::new();
    for node in nodes {
        match node {
            NavNode::Item(item) => rows.push((RowKind::Item, item.on_press.clone())),
            NavNode::Group(group) => {
                let at = rows.len();
                rows.push((RowKind::Group { open: group.open, parent: None }, group.on_toggle.clone()));
                if !group.open {
                    continue;
                }
                for child in &group.children {
                    match child {
                        NavChild::Item(item) => rows.push((RowKind::Child { group: at }, item.on_press.clone())),
                        NavChild::Group(inner) => {
                            let inner_at = rows.len();
                            let kind = RowKind::Group { open: inner.open, parent: Some(at) };
                            rows.push((kind, inner.on_toggle.clone()));
                            if inner.open {
                                for child in &inner.children {
                                    if let NavChild::Item(item) = child {
                                        rows.push((RowKind::Child { group: inner_at }, item.on_press.clone()));
                                    }
                                }
                            }
                        }
                        NavChild::Heading(_) => {}
                    }
                }
            }
        }
    }
    rows
}

/// The index, among the rows the keyboard can be on, of the selected
/// item; of its group's row when the group is closed.
pub fn selected_row<M: Clone>(nodes: &[NavNode<M>]) -> Option<usize> {
    let mut index = 0;
    for node in nodes {
        match node {
            NavNode::Item(item) => {
                if item.selected {
                    return Some(index);
                }
                index += 1;
            }
            NavNode::Group(group) => {
                let row = index;
                index += 1;
                if !group.open {
                    if group.holds_selection() {
                        return Some(row);
                    }
                    continue;
                }
                for child in &group.children {
                    match child {
                        NavChild::Item(item) => {
                            if item.selected {
                                return Some(index);
                            }
                            index += 1;
                        }
                        NavChild::Group(inner) => {
                            let inner_row = index;
                            index += 1;
                            for child in &inner.children {
                                if let NavChild::Item(item) = child {
                                    if item.selected {
                                        return Some(if inner.open { index } else { inner_row });
                                    }
                                    if inner.open {
                                        index += 1;
                                    }
                                }
                            }
                        }
                        NavChild::Heading(_) => {}
                    }
                }
            }
        }
    }
    None
}

/// A key the accordion understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
}

/// Apply `key` to the accordion whose keyboard row is `cursor` (an index
/// among the visible rows). Up and Down move through visible rows; Right
/// opens a closed group; Left closes an open group, or moves to the group
/// an item or a closed inner group is in; Enter opens the view of an item
/// or toggles a group. Returns the message to send, if the key does more
/// than move.
pub fn handle_key<M: Clone>(cursor: &mut Option<usize>, nodes: &[NavNode<M>], key: NavKey) -> Option<M> {
    let rows = rows(nodes);
    if rows.is_empty() {
        *cursor = None;
        return None;
    }
    let last = rows.len() - 1;
    let Some(at) = cursor.map(|at| at.min(last)) else {
        // The first key lands on the selected row, or the first one.
        *cursor = Some(selected_row(nodes).unwrap_or(0).min(last));
        return None;
    };
    *cursor = Some(at);
    let (kind, message) = &rows[at];
    match (key, kind) {
        (NavKey::Down, _) => *cursor = Some((at + 1).min(last)),
        (NavKey::Up, _) => *cursor = Some(at.saturating_sub(1)),
        (NavKey::Enter, _) => return Some(message.clone()),
        (NavKey::Right, RowKind::Group { open: false, .. }) => return Some(message.clone()),
        (NavKey::Right, RowKind::Group { open: true, .. }) => *cursor = Some((at + 1).min(last)),
        (NavKey::Left, RowKind::Group { open: true, .. }) => return Some(message.clone()),
        (NavKey::Left, RowKind::Group { open: false, parent: Some(parent) }) => *cursor = Some(*parent),
        (NavKey::Left, RowKind::Child { group }) => *cursor = Some(*group),
        (NavKey::Left | NavKey::Right, _) => {}
    }
    None
}

/// What dragging the sidebar's edge to a width means.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resized {
    /// The sidebar is this wide, within its limits.
    Width(f32),
    /// Dragged below the minimum: icons only.
    Collapsed,
}

/// The sidebar's state for a wanted width: between
/// [`SIDEBAR_MIN_WIDTH`] and [`SIDEBAR_MAX_WIDTH`], or collapsed when
/// dragged below the minimum.
pub fn resized(wanted: f32) -> Resized {
    if wanted < SIDEBAR_MIN_WIDTH { Resized::Collapsed } else { Resized::Width(wanted.min(SIDEBAR_MAX_WIDTH)) }
}

/// What the resize handle on the sidebar's right edge reports. While a
/// drag is on, the application follows the pointer (a window-wide mouse
/// subscription), passes the pointer's distance from the sidebar's left
/// edge to [`resized`], and ends the drag when the button is released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleEvent {
    /// The handle was pressed: a drag starts.
    DragStart,
    /// The handle was double-clicked: back to the default width.
    Reset,
}

/// The widget id of the resize handle, for tests.
pub const HANDLE_ID: &str = "nav-resize";

/// Something fixed under the accordion, e.g. a filter that applies to
/// every list: a label and whatever element the application supplies.
pub struct NavFooter<'a, M> {
    /// Shown above the content as a caption. Not shown when collapsed.
    pub label: String,
    /// Laid out at the full width of the sidebar. When the sidebar is
    /// collapsed the application passes its compact form here (the
    /// application knows the state: it is what it gave [`Sidebar::collapsed`]).
    pub content: Element<'a, M>,
}

/// The widget id of the footer of a sidebar, for tests.
pub const FOOTER_ID: &str = "nav-footer";

/// The whole left menu: the accordion, which scrolls on its own; an
/// optional footer that stays in place under it; a resize handle on the
/// right edge; and a collapsed form with icons only.
pub struct Sidebar<'a, M> {
    theme: &'a Theme,
    nodes: Vec<NavNode<M>>,
    footer: Option<NavFooter<'a, M>>,
    collapsed: bool,
    cursor: Option<usize>,
    dragging: bool,
    on_handle: Option<Box<dyn Fn(HandleEvent) -> M + 'a>>,
    on_group_menu: Option<Box<dyn Fn(usize) -> M + 'a>>,
    on_scroll: Option<Box<dyn Fn(f32) -> M + 'a>>,
    width: Option<f32>,
}

impl<'a, M: Clone + 'a> Sidebar<'a, M> {
    pub fn new(theme: &'a Theme, nodes: impl IntoIterator<Item = NavNode<M>>) -> Self {
        Self {
            theme,
            nodes: nodes.into_iter().collect(),
            footer: None,
            collapsed: false,
            cursor: None,
            dragging: false,
            on_handle: None,
            on_group_menu: None,
            on_scroll: None,
            width: None,
        }
    }

    /// How wide the menu is drawn, in pixels. With it, a label that does
    /// not fit on its row is cut with an ellipsis and shows its whole
    /// text in a tooltip; without it, a long label is clipped.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn footer(mut self, footer: Option<NavFooter<'a, M>>) -> Self {
        self.footer = footer;
        self
    }

    /// Icons only, one per top-level entry and group, each with a tooltip.
    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    /// The row that wears the focus ring: an index among the visible rows
    /// ([`handle_key`]), given while the menu has keyboard focus.
    pub fn cursor(mut self, cursor: Option<usize>) -> Self {
        self.cursor = cursor;
        self
    }

    /// Show the resize handle on the right edge. `dragging` draws its line
    /// in the accent colour.
    pub fn on_handle(mut self, dragging: bool, on_handle: impl Fn(HandleEvent) -> M + 'a) -> Self {
        self.dragging = dragging;
        self.on_handle = Some(Box::new(on_handle));
        self
    }

    /// While collapsed, pressing a group's icon sends this with the
    /// group's index among the nodes, so the application can show the
    /// group's items as a menu beside it ([`collapsed_y`] places it).
    pub fn on_group_menu(mut self, on_group_menu: impl Fn(usize) -> M + 'a) -> Self {
        self.on_group_menu = Some(Box::new(on_group_menu));
        self
    }

    /// Report how far the expanded list is scrolled, in pixels from its
    /// top, so the application can place the menu of a row beside it.
    pub fn on_scroll(mut self, on_scroll: impl Fn(f32) -> M + 'a) -> Self {
        self.on_scroll = Some(Box::new(on_scroll));
        self
    }

    pub fn view(self) -> Element<'a, M> {
        let theme = self.theme;
        // With a resize handle, the list ends before it: the scrollbar and
        // the handle do not share a pixel.
        let lane = if self.on_handle.is_some() { HANDLE_LANE } else { 0.0 };
        let list = if self.collapsed {
            collapsed_list(theme, self.nodes, self.on_group_menu, lane > 0.0)
        } else {
            let width = self.width.map(|width| width - lane);
            let list = expanded_list(theme, self.nodes, self.cursor, width, self.on_scroll);
            container(list).padding(Padding { right: lane, ..Padding::ZERO }).into()
        };
        let body: Element<'a, M> = match self.footer {
            None => list,
            Some(footer) => {
                let slot = container(footer.content).width(Length::Fill);
                let content: Element<'a, M> = if self.collapsed {
                    container(slot).center_x(Length::Fill).into()
                } else {
                    column![widget::label(theme, footer.label), slot].spacing(SPACE_1).width(Length::Fill).into()
                };
                let padding = if self.collapsed { SPACE_1 } else { SPACE_2 };
                column![
                    list,
                    widget::divider_h(theme),
                    container(content).id(FOOTER_ID).padding(padding).width(Length::Fill),
                ]
                .height(Length::Fill)
                .into()
            }
        };
        let Some(on_handle) = self.on_handle else { return body };
        // The handle lies over the right edge: a strip that shows a line
        // under the pointer and while it is dragged.
        let line = |token: T| -> Element<'a, M> {
            container(container(Space::new()).width(RESIZE_LINE).height(Length::Fill).style(move |_| {
                container::Style { background: Some(theme.color(token).into()), ..container::Style::default() }
            }))
            .align_right(RESIZE_HIT)
            .height(Length::Fill)
            .into()
        };
        let strip: Element<'a, M> = if self.dragging {
            line(T::Accent)
        } else {
            hover(container(Space::new()).width(RESIZE_HIT).height(Length::Fill), line(T::BorderStrong))
        };
        let handle = mouse_area(container(strip).id(HANDLE_ID))
            .on_press(on_handle(HandleEvent::DragStart))
            .on_double_click(on_handle(HandleEvent::Reset))
            .interaction(iced::mouse::Interaction::ResizingHorizontally);
        stack![body, container(handle).align_right(Length::Fill).height(Length::Fill)].into()
    }
}

/// The width of the resize handle's hit area and of the line it shows.
/// The handle has the last pixels of the menu to itself: the list and its
/// scrollbar end [`HANDLE_LANE`] before the edge, so a press on the
/// scrollbar is never a press on the handle.
pub const RESIZE_HIT: f32 = 4.0;
const RESIZE_LINE: f32 = 2.0;
/// What the list leaves free at the right edge for the handle: its hit
/// area and a gap.
pub const HANDLE_LANE: f32 = RESIZE_HIT + 2.0;
/// The indent of the entries of a group inside a group: under its label.
const NAV_INDENT_INNER: f32 = NAV_INDENT_CHILD + ICON_SM + NAV_GAP;

/// How a group's row is drawn at its level.
#[derive(Clone, Copy)]
struct GroupFace {
    indent: f32,
    /// Leave room for an icon the group does not have.
    keep_slot: bool,
    /// A group inside a group: the weight of an entry, and its count.
    inner: bool,
    ring: bool,
}

/// The row of a group: a chevron that points down while it is open, the
/// icon, the label, and for an inner group its count. A closed group that
/// holds the selected entry takes the selected fill.
fn group_row<'a, M: Clone + 'a>(
    theme: &'a Theme,
    group: &NavGroup<M>,
    face: GroupFace,
    width: Option<f32>,
) -> Element<'a, M> {
    // A second icon, not the first one turned: a turned icon did not show
    // in the snapshots.
    let chevron =
        widget::icon(theme, if group.open { Icon::ChevronDown } else { Icon::ChevronRight }, ICON_SM, T::TextSecondary);
    let filled = group.holds_selection() && !group.open;
    let mut content = row![chevron].spacing(NAV_GAP).align_y(Alignment::Center);
    if let Some(glyph) = group.icon {
        content = content.push(widget::icon(theme, glyph, ICON_MD, T::Text));
    } else if face.keep_slot {
        content = content.push(Space::new().width(ICON_MD));
    }
    let weight = if face.inner && !filled { font::UI } else { font::UI_MEDIUM };
    let count = group.count.filter(|_| face.inner).map(|count| count.to_string());
    let room = width.map(|width| {
        let icon = if group.icon.is_some() || face.keep_slot { ICON_MD + NAV_GAP } else { 0.0 };
        let count = count.as_deref().map_or(0.0, |count| crate::measure::width(count, UI_SMALL, font::UI) + NAV_GAP);
        width - 2.0 * SPACE_2 - face.indent - SPACE_2 - ICON_SM - NAV_GAP - icon - count
    });
    let (label, whole) = fitted(group.label.clone(), weight, room);
    content = content
        .push(container(text(label).size(UI).font(weight).wrapping(Wrapping::None)).width(Length::Fill).clip(true));
    if let Some(count) = count {
        let token = if filled { T::Text } else { T::TextSecondary };
        content = content.push(text(count).size(UI_SMALL).color(theme.color(token)).wrapping(Wrapping::None));
    }
    let row = button(
        container(content).id(group_id(&group.label)).center_y(Length::Fill).width(Length::Fill).padding(Padding {
            left: face.indent,
            right: SPACE_2,
            ..Padding::ZERO
        }),
    )
    .width(Length::Fill)
    .height(NAV_ITEM_HEIGHT)
    .padding(0)
    .style(row_style(theme, filled, !face.inner))
    .on_press(group.on_toggle.clone());
    named(theme, focus::ring_inside(theme, row, face.ring, RADIUS_MD), whole)
}

fn expanded_list<'a, M: Clone + 'a>(
    theme: &'a Theme,
    nodes: Vec<NavNode<M>>,
    cursor: Option<usize>,
    width: Option<f32>,
    on_scroll: Option<Box<dyn Fn(f32) -> M + 'a>>,
) -> Element<'a, M> {
    // Where some entries of a level have icons, the others keep the slot.
    let top_icons = nodes.iter().any(|node| match node {
        NavNode::Item(item) => item.icon.is_some(),
        NavNode::Group(group) => group.icon.is_some(),
    });
    let mut list = column![].spacing(NAV_ROW_GAP).padding(SPACE_2).width(Length::Fill);
    // The index of the next row the keyboard can be on.
    let mut index = 0;
    let ring = |index: &mut usize| {
        let on = cursor == Some(*index);
        *index += 1;
        on
    };
    for node in nodes {
        match node {
            NavNode::Item(item) => {
                let on = ring(&mut index);
                list = list.push(leaf(theme, item, NAV_INDENT_ITEM, top_icons, on, width));
            }
            NavNode::Group(group) => {
                let on = ring(&mut index);
                let face = GroupFace { indent: NAV_INDENT_GROUP, keep_slot: top_icons, inner: false, ring: on };
                list = list.push(group_row(theme, &group, face, width));
                if !group.open {
                    continue;
                }
                let child_icons =
                    group.children.iter().any(|child| matches!(child, NavChild::Item(item) if item.icon.is_some()));
                for child in group.children {
                    list = match child {
                        NavChild::Item(item) => {
                            let on = ring(&mut index);
                            list.push(leaf(theme, item, NAV_INDENT_CHILD, child_icons, on, width))
                        }
                        NavChild::Heading(label) => list.push(
                            container(widget::label(theme, label))
                                .padding(Padding {
                                    top: SPACE_2,
                                    bottom: SPACE_1,
                                    left: NAV_INDENT_CHILD,
                                    right: SPACE_2,
                                })
                                .clip(true),
                        ),
                        NavChild::Group(inner) => {
                            let on = ring(&mut index);
                            let face = GroupFace { indent: NAV_INDENT_CHILD, keep_slot: false, inner: true, ring: on };
                            let mut list = list.push(group_row(theme, &inner, face, width));
                            if inner.open {
                                let icons = inner
                                    .children
                                    .iter()
                                    .any(|child| matches!(child, NavChild::Item(item) if item.icon.is_some()));
                                for child in inner.children {
                                    if let NavChild::Item(item) = child {
                                        let on = ring(&mut index);
                                        list = list.push(leaf(theme, item, NAV_INDENT_INNER, icons, on, width));
                                    }
                                }
                            }
                            list
                        }
                    };
                }
            }
        }
    }
    // Room under the last row, so it can scroll clear of the window edge.
    list = list.push(Space::new().height(SPACE_2));
    let list = scrollable(list).height(Length::Fill).direction(crate::scroll::vertical()).style(style::scroll(theme));
    match on_scroll {
        Some(on_scroll) => list.on_scroll(move |viewport| on_scroll(viewport.absolute_offset().y)).into(),
        None => list.into(),
    }
}

/// The vertical position, from the top of an expanded sidebar that is
/// not scrolled, of the bottom of the row at `index` among the rows the
/// keyboard can be on: where the menu of that row hangs.
pub fn row_bottom(index: usize) -> f32 {
    SPACE_2 + (index as f32 + 1.0) * NAV_ITEM_HEIGHT + index as f32 * NAV_ROW_GAP
}

/// The indent of an entry inside a group, for placing its menu.
pub const CHILD_INDENT: f32 = NAV_INDENT_CHILD;

/// The vertical position, from the top of a collapsed sidebar, of the icon
/// of the node at `index`: where to put the menu of a group.
pub fn collapsed_y(index: usize) -> f32 {
    SPACE_2 + index as f32 * (COLLAPSED_ITEM + NAV_ROW_GAP)
}

/// Side of an icon button in the collapsed sidebar.
const COLLAPSED_ITEM: f32 = 28.0;

fn collapsed_list<'a, M: Clone + 'a>(
    theme: &'a Theme,
    nodes: Vec<NavNode<M>>,
    on_group_menu: Option<Box<dyn Fn(usize) -> M + 'a>>,
    handle: bool,
) -> Element<'a, M> {
    // The icons stay centred in the strip. Beside a resize handle the
    // scrollbar is the 4 px left of the handle's 4 px, right of the icons.
    let (right, bar) = if handle { (SPACE_2 - RESIZE_HIT, SPACE_2 - RESIZE_HIT) } else { (SPACE_2, SPACE_2) };
    let mut list = column![]
        .spacing(NAV_ROW_GAP)
        .padding(Padding { top: SPACE_2, bottom: SPACE_2, left: SPACE_2, right })
        .align_x(Alignment::Center)
        .width(Length::Fill);
    for (index, node) in nodes.into_iter().enumerate() {
        let (label, glyph, selected, on_press) = match node {
            NavNode::Item(item) => (item.label, item.icon, item.selected, Some(item.on_press)),
            NavNode::Group(group) => {
                let holds = group.holds_selection();
                (group.label, group.icon, holds, on_group_menu.as_ref().map(|open| open(index)))
            }
        };
        let token = if selected { T::Text } else { T::TextSecondary };
        let face: Element<'a, M> = match glyph {
            Some(glyph) => widget::icon(theme, glyph, ICON_MD, token),
            // Every entry has an icon from the design system. One without
            // keeps an empty slot; a debug build says which.
            None => {
                #[cfg(debug_assertions)]
                eprintln!("plancia-ui: the left menu entry {label:?} has no icon");
                Space::new().width(ICON_MD).height(ICON_MD).into()
            }
        };
        let button = button(container(face).id(collapsed_id(&label)).center(Length::Fill))
            .width(COLLAPSED_ITEM)
            .height(COLLAPSED_ITEM)
            .padding(0)
            .style(row_style(theme, selected, false))
            .on_press_maybe(on_press);
        list = list.push(tip::tip_at(
            theme,
            button,
            text(label).size(UI_SMALL).wrapping(Wrapping::None),
            tip::Position::Right,
            tip::DELAY,
        ));
    }
    let direction = scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(bar).scroller_width(bar));
    let list = scrollable(list).height(Length::Fill).direction(direction).style(style::scroll(theme));
    container(list).padding(Padding { right: if handle { RESIZE_HIT } else { 0.0 }, ..Padding::ZERO }).into()
}

/// The accordion alone: `nodes` from top to bottom, scrolling when it is
/// taller than its space.
pub fn accordion<'a, M: Clone + 'a>(theme: &'a Theme, nodes: impl IntoIterator<Item = NavNode<M>>) -> Element<'a, M> {
    Sidebar::new(theme, nodes).view()
}

/// The accordion over an optional `footer` that stays in place while the
/// list scrolls. [`Sidebar`] has the full set of options.
pub fn sidebar<'a, M: Clone + 'a>(
    theme: &'a Theme,
    nodes: impl IntoIterator<Item = NavNode<M>>,
    footer: Option<NavFooter<'a, M>>,
) -> Element<'a, M> {
    Sidebar::new(theme, nodes).footer(footer).view()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(label: &str, selected: bool) -> NavLeaf<String> {
        NavLeaf::new(label, None, selected, format!("go {label}"))
    }

    fn nodes(open: &[&str], selected: &str) -> Vec<NavNode<String>> {
        let group = |label: &str, items: &[&str]| {
            NavNode::Group(NavGroup {
                label: label.to_string(),
                icon: None,
                open: open.contains(&label),
                on_toggle: format!("toggle {label}"),
                children: std::iter::once(NavChild::Heading("apps".to_string()))
                    .chain(items.iter().map(|item| NavChild::Item(leaf(item, *item == selected))))
                    .collect(),
                count: None,
            })
        };
        vec![
            NavNode::Item(leaf("Overview", selected == "Overview")),
            group("Workloads", &["Pods", "Jobs"]),
            group("Network", &["Services"]),
            NavNode::Item(leaf("Helm", selected == "Helm")),
        ]
    }

    #[test]
    fn up_and_down_move_through_the_visible_rows() {
        // Rows: Overview, Workloads, Pods, Jobs, Network, Helm.
        let nodes = nodes(&["Workloads"], "Pods");
        let mut cursor = None;
        assert_eq!(handle_key(&mut cursor, &nodes, NavKey::Down), None);
        assert_eq!(cursor, Some(2), "the first key lands on the selected row");
        handle_key(&mut cursor, &nodes, NavKey::Down);
        handle_key(&mut cursor, &nodes, NavKey::Down);
        assert_eq!(cursor, Some(4), "past the last item of the open group, onto the next group");
        handle_key(&mut cursor, &nodes, NavKey::Down);
        handle_key(&mut cursor, &nodes, NavKey::Down);
        assert_eq!(cursor, Some(5), "Down stops at the last row");
        for _ in 0..9 {
            handle_key(&mut cursor, &nodes, NavKey::Up);
        }
        assert_eq!(cursor, Some(0), "Up stops at the first");
    }

    #[test]
    fn right_opens_left_closes_and_enter_opens_the_view() {
        let closed = nodes(&[], "Overview");
        let mut cursor = Some(1);
        assert_eq!(handle_key(&mut cursor, &closed, NavKey::Right), Some("toggle Workloads".to_string()));
        assert_eq!(handle_key(&mut cursor, &closed, NavKey::Left), None, "Left on a closed group does nothing");

        let open = nodes(&["Workloads"], "Overview");
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Right), None);
        assert_eq!(cursor, Some(2), "Right on an open group steps into it");
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Enter), Some("go Pods".to_string()));
        handle_key(&mut cursor, &open, NavKey::Down);
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Left), None);
        assert_eq!(cursor, Some(1), "Left on an item moves to its group");
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Left), Some("toggle Workloads".to_string()));
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Enter), Some("toggle Workloads".to_string()));
        cursor = Some(0);
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Enter), Some("go Overview".to_string()));
    }

    #[test]
    fn the_cursor_survives_rows_going_away() {
        let open = nodes(&["Workloads", "Network"], "Services");
        assert_eq!(selected_row(&open), Some(5));
        let mut cursor = Some(6);
        // The groups close: fewer rows than the cursor's index.
        let closed = nodes(&[], "Services");
        assert_eq!(selected_row(&closed), Some(2), "a closed group stands for its selected item");
        handle_key(&mut cursor, &closed, NavKey::Down);
        assert_eq!(cursor, Some(3), "clamped to the last row");
        let none: Vec<NavNode<String>> = Vec::new();
        assert_eq!(handle_key(&mut cursor, &none, NavKey::Down), None);
        assert_eq!(cursor, None);
    }

    #[test]
    fn resizing_keeps_to_the_limits_and_collapses_below_the_minimum() {
        assert_eq!(resized(208.0), Resized::Width(208.0));
        assert_eq!(resized(176.0), Resized::Width(176.0), "the minimum itself is allowed");
        assert_eq!(resized(175.0), Resized::Collapsed);
        assert_eq!(resized(20.0), Resized::Collapsed);
        assert_eq!(resized(360.0), Resized::Width(360.0));
        assert_eq!(resized(900.0), Resized::Width(360.0), "never wider than the maximum");
        assert_eq!(SIDEBAR_WIDTH, 208.0);
        assert_eq!(SIDEBAR_COLLAPSED_WIDTH, 44.0);
    }

    /// Overview, then Custom (open) holding the inner groups `one.test`
    /// (Widget, Gadget) and `two.test` (Thing).
    fn nested(open: &[&str], selected: &str) -> Vec<NavNode<String>> {
        let inner = |label: &str, items: &[&str]| {
            NavChild::Group(NavGroup {
                label: label.to_string(),
                icon: None,
                open: open.contains(&label),
                on_toggle: format!("toggle {label}"),
                children: items.iter().map(|item| NavChild::Item(leaf(item, *item == selected))).collect(),
                count: Some(items.len()),
            })
        };
        vec![
            NavNode::Item(leaf("Overview", selected == "Overview")),
            NavNode::Group(NavGroup {
                label: "Custom".to_string(),
                icon: None,
                open: open.contains(&"Custom"),
                on_toggle: "toggle Custom".to_string(),
                children: vec![inner("one.test", &["Widget", "Gadget"]), inner("two.test", &["Thing"])],
                count: None,
            }),
        ]
    }

    #[test]
    fn a_group_inside_a_group_opens_and_closes_from_the_keyboard() {
        // Rows: Overview, Custom, one.test, two.test.
        let closed = nested(&["Custom"], "Overview");
        let mut cursor = Some(2);
        assert_eq!(handle_key(&mut cursor, &closed, NavKey::Right).as_deref(), Some("toggle one.test"));
        assert_eq!(handle_key(&mut cursor, &closed, NavKey::Enter).as_deref(), Some("toggle one.test"));
        // Left on a closed inner group goes to the group it is in.
        assert_eq!(handle_key(&mut cursor, &closed, NavKey::Left), None);
        assert_eq!(cursor, Some(1));
        assert_eq!(handle_key(&mut cursor, &closed, NavKey::Left).as_deref(), Some("toggle Custom"));

        // Rows: Overview, Custom, one.test, Widget, Gadget, two.test.
        let open = nested(&["Custom", "one.test"], "Overview");
        let mut cursor = Some(2);
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Right), None, "Right on an open group steps inside");
        assert_eq!(cursor, Some(3));
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Enter).as_deref(), Some("go Widget"));
        handle_key(&mut cursor, &open, NavKey::Down);
        assert_eq!(cursor, Some(4));
        // Left on an entry goes to its inner group; Left there closes it.
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Left), None);
        assert_eq!(cursor, Some(2));
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Left).as_deref(), Some("toggle one.test"));
        // Down from the last entry of an inner group reaches the next one.
        let mut cursor = Some(4);
        handle_key(&mut cursor, &open, NavKey::Down);
        assert_eq!(cursor, Some(5));
        assert_eq!(handle_key(&mut cursor, &open, NavKey::Right).as_deref(), Some("toggle two.test"));
    }

    #[test]
    fn the_selected_row_is_the_nearest_one_in_view() {
        // Open all the way: the entry itself.
        assert_eq!(selected_row(&nested(&["Custom", "one.test"], "Gadget")), Some(4));
        assert_eq!(selected_row(&nested(&["Custom", "one.test", "two.test"], "Thing")), Some(6));
        // Its inner group is closed: the inner group's row.
        assert_eq!(selected_row(&nested(&["Custom"], "Gadget")), Some(2));
        assert_eq!(selected_row(&nested(&["Custom", "one.test"], "Thing")), Some(5));
        // The outer group is closed: the outer group's row.
        assert_eq!(selected_row(&nested(&["one.test"], "Gadget")), Some(1));
        assert_eq!(selected_row(&nested(&["Custom"], "Nothing")), None);
        // Each group knows whether it holds the selection.
        let NavNode::Group(custom) = &nested(&[], "Thing")[1] else { panic!("a group") };
        assert!(custom.holds_selection());
        let NavChild::Group(one) = &custom.children[0] else { panic!("a group") };
        assert!(!one.holds_selection());
    }
}
