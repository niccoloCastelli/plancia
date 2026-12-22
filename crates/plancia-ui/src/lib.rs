//! Reusable widgets and the theme for Plancia.
//!
//! This crate depends on iced only and knows nothing about Kubernetes: the
//! application maps cluster data onto the plain types here. Run the gallery
//! to develop widgets without a cluster:
//!
//! ```text
//! cargo run -p plancia-ui --example gallery
//! ```
//!
//! - [`theme`]: semantic colour tokens and the built-in dark and light themes.
//! - [`space`], [`typography`], [`font`]: layout, type scale and bundled fonts.
//! - [`style`]: iced styles built from theme tokens. Widgets never use a
//!   literal colour.
//! - [`Status`]: the one vocabulary for phase, health and sync state.
//! - [`widget`]: badge, tabs, navigation list, cards, key-value grid,
//!   banners and empty states.
//! - [`table`]: the resource table, virtualised, sortable, with one
//!   selected row.
//! - [`detail`]: side panel, sections, label chips, condition list,
//!   segmented control and a read-only code view.
//! - [`editor`]: the YAML editor: indentation, history, problem marks and
//!   hints at the caret.
//! - [`honeycomb`]: many things of one kind as hexagon cells in the colour
//!   of their state: the pods of a cluster or a node.
//! - [`dock`]: a panel under a page, below a strip of tabs, that resizes,
//!   collapses and maximises.
//! - [`input`]: search field and drop-down.
//! - [`nav`]: the accordion navigation of the sidebar.
//! - [`menu`]: the menu, for menu bars, context menus and choosers.
//! - [`palette`]: the command palette: a search field over the window and
//!   the rows that match it.
//! - [`focus`]: which region has keyboard focus, and the focus ring.
//! - [`tip`]: tooltips and key caps.
//! - [`chrome`]: the window's own title bar with menus and window buttons,
//!   menus, dialogs and the cluster rail.

pub mod chart;
pub mod chrome;
pub mod code;
pub mod confirm;
pub mod detail;
pub mod dock;
pub mod drawer;
pub mod editor;
pub mod empty;
pub mod focus;
pub mod font;
pub mod form;
pub mod honeycomb;
pub mod icon;
pub mod input;
pub mod log;
pub mod measure;
pub mod menu;
pub mod nav;
pub mod output;
pub mod palette;
pub mod picker;
pub mod scroll;
pub mod space;
pub mod spinner;
pub mod status;
pub mod style;
pub mod table;
pub mod theme;
pub mod tip;
pub mod toast;
pub mod typography;
pub mod widget;
pub mod zoom;

pub use icon::Icon;
pub use status::Status;
pub use theme::{ColorToken, Theme, ThemeKind};
