//! The accordion navigation of a sidebar: top-level items, and groups that
//! open to show their own items.
//!
//! Several groups can be open at once; which ones is the caller's state.
//! A closed group that holds the selected item is highlighted itself, so
//! the selection never disappears from view.

use std::f32::consts::FRAC_PI_2;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, svg, text};
use iced::{Alignment, Background, Element, Length, Padding, Radians, Shadow, border};

use crate::font;
use crate::icon::Icon;
use crate::space::*;
use crate::style;
use crate::theme::{ColorToken as T, Theme};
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
}

impl<M> NavLeaf<M> {
    pub fn new(label: impl Into<String>, icon: Option<Icon>, selected: bool, on_press: M) -> Self {
        Self { label: label.into(), icon, count: None, selected, on_press }
    }
}

/// What a group holds: entries, and headings between them.
#[derive(Debug, Clone)]
pub enum NavChild<M> {
    Heading(String),
    Item(NavLeaf<M>),
}

/// A group that opens and closes.
#[derive(Debug, Clone)]
pub struct NavGroup<M> {
    pub label: String,
    pub icon: Option<Icon>,
    pub open: bool,
    pub on_toggle: M,
    pub children: Vec<NavChild<M>>,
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

/// A group row: always in the main text colour; filled like a selected
/// item when it is closed around the selection.
fn group_style(theme: &Theme, holds_selection: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if holds_selection {
            Some(theme.color(T::AccentSoft))
        } else if hovered {
            Some(theme.color(T::SurfaceRaised))
        } else {
            None
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color: theme.color(T::Text),
            border: border::rounded(RADIUS_MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// `keep_slot` leaves room for an icon the item does not have, so its
/// label lines up with its neighbours that have one.
fn leaf<'a, M: Clone + 'a>(theme: &'a Theme, item: NavLeaf<M>, indent: f32, keep_slot: bool) -> Element<'a, M> {
    let weight = if item.selected { font::UI_MEDIUM } else { font::UI };
    let mut content = row![].spacing(NAV_GAP).align_y(Alignment::Center);
    if let Some(glyph) = item.icon {
        // The colour of the label at rest.
        let token = if item.selected { T::Text } else { T::TextSecondary };
        content = content.push(widget::icon(theme, glyph, ICON_MD, token));
    } else if keep_slot {
        content = content.push(Space::new().width(ICON_MD));
    }
    content = content.push(
        container(text(item.label).size(UI).font(weight).wrapping(Wrapping::None)).width(Length::Fill).clip(true),
    );
    if let Some(count) = item.count {
        content = content
            .push(text(count.to_string()).size(UI_SMALL).color(theme.color(T::TextMuted)).wrapping(Wrapping::None));
    }
    button(container(content).center_y(Length::Fill).padding(Padding { left: indent, right: SPACE_2, ..Padding::ZERO }))
        .width(Length::Fill)
        .height(NAV_ITEM_HEIGHT)
        .padding(0)
        .style(style::nav_item(theme, item.selected))
        .on_press(item.on_press)
        .into()
}

/// The accordion: `nodes` from top to bottom, scrolling when it is taller
/// than its space.
pub fn accordion<'a, M: Clone + 'a>(theme: &'a Theme, nodes: impl IntoIterator<Item = NavNode<M>>) -> Element<'a, M> {
    let nodes: Vec<NavNode<M>> = nodes.into_iter().collect();
    // Where some entries of a level have icons, the others keep the slot.
    let top_icons = nodes.iter().any(|node| match node {
        NavNode::Item(item) => item.icon.is_some(),
        NavNode::Group(group) => group.icon.is_some(),
    });
    let mut list = column![].spacing(NAV_ROW_GAP).padding(SPACE_2).width(Length::Fill);
    for node in nodes {
        match node {
            NavNode::Item(item) => list = list.push(leaf(theme, item, NAV_INDENT_ITEM, top_icons)),
            NavNode::Group(group) => {
                let holds_selection =
                    group.children.iter().any(|child| matches!(child, NavChild::Item(item) if item.selected));
                // One chevron, turned a quarter when the group is open.
                let chevron = svg(Icon::ChevronRight.handle())
                    .width(ICON_SM)
                    .height(ICON_SM)
                    .rotation(Radians(if group.open { FRAC_PI_2 } else { 0.0 }))
                    .style(style::icon(theme, T::TextMuted));
                let mut content = row![chevron].spacing(NAV_GAP).align_y(Alignment::Center);
                if let Some(glyph) = group.icon {
                    content = content.push(widget::icon(theme, glyph, ICON_MD, T::Text));
                } else if top_icons {
                    content = content.push(Space::new().width(ICON_MD));
                }
                content =
                    content.push(text(group.label.clone()).size(UI).font(font::UI_MEDIUM).wrapping(Wrapping::None));
                list = list.push(
                    button(
                        container(content)
                            .id(group_id(&group.label))
                            .center_y(Length::Fill)
                            .width(Length::Fill)
                            .padding(Padding { left: NAV_INDENT_GROUP, right: SPACE_2, ..Padding::ZERO }),
                    )
                    .width(Length::Fill)
                    .height(NAV_ITEM_HEIGHT)
                    .padding(0)
                    .style(group_style(theme, holds_selection && !group.open))
                    .on_press(group.on_toggle),
                );
                if group.open {
                    let child_icons =
                        group.children.iter().any(|child| matches!(child, NavChild::Item(item) if item.icon.is_some()));
                    for child in group.children {
                        list = match child {
                            NavChild::Item(item) => list.push(leaf(theme, item, NAV_INDENT_CHILD, child_icons)),
                            NavChild::Heading(label) => list.push(
                                container(widget::eyebrow(theme, &label))
                                    .padding(Padding {
                                        top: SPACE_2,
                                        bottom: SPACE_1,
                                        left: NAV_INDENT_CHILD,
                                        right: SPACE_2,
                                    })
                                    .clip(true),
                            ),
                        };
                    }
                }
            }
        }
    }
    // Room under the last row, so it can scroll clear of the window edge.
    list = list.push(Space::new().height(SPACE_2));
    scrollable(list).height(Length::Fill).style(style::scroll(theme)).into()
}

/// Something fixed under the accordion, e.g. a filter that applies to
/// every list: a label and whatever element the application supplies.
pub struct NavFooter<'a, M> {
    /// Shown above the content as an eyebrow.
    pub label: String,
    /// Laid out at the full width of the sidebar.
    pub content: Element<'a, M>,
}

/// The widget id of the footer of a [`sidebar`], for tests.
pub const FOOTER_ID: &str = "nav-footer";

/// A whole sidebar: the [`accordion`], which scrolls on its own, and under
/// it an optional `footer` that stays in place, separated by a line.
/// Without a footer this is the accordion alone.
pub fn sidebar<'a, M: Clone + 'a>(
    theme: &'a Theme,
    nodes: impl IntoIterator<Item = NavNode<M>>,
    footer: Option<NavFooter<'a, M>>,
) -> Element<'a, M> {
    let list = accordion(theme, nodes);
    let Some(footer) = footer else { return list };
    let slot = container(footer.content).width(Length::Fill);
    column![
        list,
        widget::divider_h(theme),
        container(column![widget::eyebrow(theme, &footer.label), slot].spacing(SPACE_1).width(Length::Fill))
            .id(FOOTER_ID)
            .padding(SPACE_2)
            .width(Length::Fill),
    ]
    .height(Length::Fill)
    .into()
}
