//! Spacing, radius and layout tokens, in logical pixels.

pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_5: f32 = 24.0;
pub const SPACE_6: f32 = 32.0;
pub const SPACE_7: f32 = 48.0;

pub const RADIUS_SM: f32 = 4.0;
pub const RADIUS_MD: f32 = 8.0;
pub const RADIUS_LG: f32 = 12.0;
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

/// Height of the title bar with the menus.
pub const TITLE_BAR_HEIGHT: f32 = 32.0;
/// Width of a minimise, maximise or close button in the title bar.
pub const WINDOW_BUTTON_WIDTH: f32 = 44.0;
pub const MENU_ITEM_HEIGHT: f32 = 28.0;
pub const MENU_WIDTH: f32 = 248.0;
/// Width of the cluster rail at the far left.
pub const RAIL_WIDTH: f32 = 56.0;
/// Side of a cluster avatar in the rail.
pub const AVATAR: f32 = 36.0;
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
/// Width of the marker beside the active rail item.
pub const RAIL_MARKER: f32 = 3.0;
/// Opacity of an avatar that stands for a cluster that is not open.
pub const DIM_ALPHA: f32 = 0.45;
/// Accordion navigation: the left padding of a group row, of a top-level
/// item (its icon under the group icons) and of an item inside a group
/// (its icon under the group name); the gap between chevron, icon and
/// label; and the gap between rows.
pub const NAV_INDENT_GROUP: f32 = 6.0;
pub const NAV_INDENT_ITEM: f32 = 26.0;
pub const NAV_INDENT_CHILD: f32 = 34.0;
pub const NAV_GAP: f32 = 6.0;
pub const NAV_ROW_GAP: f32 = 2.0;
