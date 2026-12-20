//! Spacing, radius and layout tokens, in logical pixels.

pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_5: f32 = 24.0;
pub const SPACE_6: f32 = 32.0;
pub const SPACE_7: f32 = 48.0;

pub const RADIUS_SM: f32 = 4.0;
/// Controls, cards, menus, tiles.
pub const RADIUS_MD: f32 = 6.0;
pub const RADIUS_FULL: f32 = 9999.0;

pub const BORDER_WIDTH: f32 = 1.0;

pub const SIDEBAR_WIDTH: f32 = 208.0;
pub const TAB_HEIGHT: f32 = 36.0;
pub const NAV_ITEM_HEIGHT: f32 = 30.0;
pub const ROW_HEIGHT: f32 = 32.0;
pub const STATUS_DOT: f32 = 8.0;
/// Height of a table's header row.
pub const TABLE_HEADER_HEIGHT: f32 = 28.0;
/// Width of a side panel, e.g. the detail of a selected row.
pub const SIDE_PANEL_WIDTH: f32 = 460.0;

/// Width of a minimise, maximise or close button in the title bar.
pub const WINDOW_BUTTON_WIDTH: f32 = 44.0;
pub const MENU_ITEM_HEIGHT: f32 = 28.0;
pub const MENU_WIDTH: f32 = 248.0;
/// Width of the cluster bar at the far left.
pub const CLUSTER_BAR_WIDTH: f32 = 48.0;
/// Side of a cluster tile in the cluster bar, and the gap between tiles.
pub const CLUSTER_TILE: f32 = 32.0;
pub const CLUSTER_TILE_GAP: f32 = 6.0;
/// The sidebar can be dragged between these widths; below the minimum it
/// collapses to icons.
pub const SIDEBAR_MIN_WIDTH: f32 = 176.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 360.0;
pub const SIDEBAR_COLLAPSED_WIDTH: f32 = 44.0;
/// Height of buttons, fields and drop-downs.
pub const CONTROL_HEIGHT: f32 = 28.0;
/// The keyboard focus outline: its width, and how far outside the control
/// it sits.
pub const FOCUS_RING_WIDTH: f32 = 2.0;
pub const FOCUS_RING_OFFSET: f32 = 1.0;
/// The shadow under floating things: how far down it falls and its blur.
pub const SHADOW_OFFSET_Y: f32 = 6.0;
pub const SHADOW_BLUR: f32 = 20.0;
/// Opacity of a disabled control.
pub const DISABLED_ALPHA: f32 = 0.45;
/// Height of the title bar the app draws.
pub const TITLE_BAR: f32 = 34.0;
/// Width of a scrollbar.
pub const SCROLLBAR_WIDTH: f32 = 8.0;
/// Small glyphs: window buttons, check marks, dialog close.
pub const ICON_SM: f32 = 14.0;
/// Glyphs in buttons and toggles.
pub const ICON_MD: f32 = 16.0;
/// The glyph of a rail button.
pub const ICON_LG: f32 = 18.0;
/// Side of a square icon button.
pub const ICON_BUTTON: f32 = 28.0;
/// A status dot on the corner of an avatar, ring included.
pub const BADGE_DOT: f32 = 12.0;
/// The glyph of the catalog button in the cluster rail.
pub const RAIL_ICON: f32 = 20.0;
/// Accordion navigation: the left padding of a group row, of a top-level
/// item (its icon under the group icons) and of an item inside a group
/// (its icon under the group name); the gap between chevron, icon and
/// label; and the gap between rows.
pub const NAV_INDENT_GROUP: f32 = 6.0;
pub const NAV_INDENT_ITEM: f32 = 26.0;
pub const NAV_INDENT_CHILD: f32 = 34.0;
pub const NAV_GAP: f32 = 6.0;
pub const NAV_ROW_GAP: f32 = 2.0;

/// Narrowest a side panel can be dragged.
pub const SIDE_PANEL_MIN_WIDTH: f32 = 360.0;
/// Width of the strip on a side panel's edge that resizes it.
pub const RESIZE_HANDLE_WIDTH: f32 = 8.0;
/// The share of the page a side panel may cover at most.
pub const SIDE_PANEL_MAX_SHARE: f32 = 0.7;
/// The width a side panel always leaves to the page under it.
pub const SIDE_PANEL_PAGE_MIN: f32 = 480.0;
/// Width of the closed namespace picker and of its open menu.
pub const PICKER_WIDTH: f32 = 240.0;
pub const PICKER_MENU_WIDTH: f32 = 280.0;
/// Height of a row of the picker's menu, and how many show before it scrolls.
pub const PICKER_ROW_HEIGHT: f32 = MENU_ITEM_HEIGHT;
pub const PICKER_ROWS: f32 = 8.0;
/// Side of a checkbox.
pub const CHECKBOX: f32 = 16.0;
/// Height of a line of a code view, and the widths of its gutter columns.
pub const CODE_LINE_HEIGHT: f32 = 18.0;
pub const CODE_NUMBERS_WIDTH: f32 = 36.0;
pub const CODE_FOLD_WIDTH: f32 = 20.0;
/// Side of a fold marker's button and of its chevron.
pub const FOLD_MARKER: f32 = 16.0;
pub const ICON_XS: f32 = 12.0;
/// Side of the picker's compact button.
pub const COMPACT_PICKER: f32 = 32.0;
/// Width of the key column of a key-value grid in a panel.
pub const FIELD_KEY_WIDTH: f32 = 120.0;
/// Side of the copy button beside a value.
pub const COPY_BUTTON: f32 = 20.0;

/// How far Left and Right move the edge of the side panel.
pub const DRAWER_KEY_STEP: f32 = 16.0;

/// Side of the close button of a tab.
pub const TAB_CLOSE: f32 = 20.0;
/// The line on the top edge of the active tab.
pub const TAB_ACCENT: f32 = 2.0;
/// A dock under a page: its height when it first opens, the lowest it can
/// be dragged, and the height it always leaves to the page above it.
pub const DOCK_HEIGHT: f32 = 280.0;
pub const DOCK_MIN_HEIGHT: f32 = 120.0;
pub const DOCK_PAGE_MIN: f32 = 160.0;
/// Height of the strip on a dock's top edge that resizes it.
pub const DOCK_HANDLE: f32 = 5.0;
/// How far Up and Down move the top edge of the dock.
pub const DOCK_KEY_STEP: f32 = 16.0;
