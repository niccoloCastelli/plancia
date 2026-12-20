//! Protected and read-only clusters, as the pages of a cluster know them.
//!
//! Both are settings of a cluster (`plancia_core::Settings::set_guard`).
//!
//! **Protected** marks a cluster as production: its tile and the title bar
//! say so, and what deletes or can change anything asks for the cluster's
//! name to be typed before it goes ahead, while what only moves things
//! asks a plain question. Each page says which of its questions want the
//! name (`guarded`); the text typed lives in the tab and
//! the one check is `App::confirm_withheld`, which every "confirm" of
//! every page passes before the page hears of it.
//!
//! **Read-only** turns every change off: the pages disable what would
//! write and say why ([`READ_ONLY`]), and whatever is tried all the same
//! is refused by the cluster's `plancia_core::Gate` where the write would
//! be sent.

/// How careful the pages of a cluster are with it. The app keeps each
/// page's copy equal to the settings (`App::sync_protection`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Protection {
    /// The name to type before something destructive, when the cluster
    /// is protected: the name the app shows for it.
    pub name: Option<String>,
    /// Nothing in the cluster is changed from the app.
    pub read_only: bool,
}

impl Protection {
    pub fn is_protected(&self) -> bool {
        self.name.is_some()
    }
}

/// Why a control that would change the cluster is disabled: its tooltip,
/// and the note of a menu or a dialog.
pub const READ_ONLY: &str = "This cluster is read-only in Plancia. Its settings turn that off.";

/// The row that closes a menu whose commands are off.
pub const READ_ONLY_ROW: &str = "Read-only cluster";

/// What a toast says when something was tried all the same, by a key or
/// from the command palette.
pub fn refusal(what: &str) -> String {
    format!("{what}: this cluster is read-only in Plancia, so nothing was changed")
}

/// The tooltips of the badges in the title bar.
pub const PROTECTED_TIP: &str =
    "This cluster is protected: deleting, draining and the like ask for its name to be typed first.";
pub const READ_ONLY_TIP: &str = "This cluster is read-only: Plancia changes nothing in it. Its settings turn that off.";
