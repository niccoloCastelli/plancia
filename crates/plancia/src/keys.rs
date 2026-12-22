//! The shortcut registry: every keyboard shortcut of the app in one table.
//! Menus read it for the shortcut shown at the right of a row, tooltips
//! for their key caps, and Help > Keyboard shortcuts lists it whole.
//!
//! Shortcuts are written for Linux. On macOS Ctrl becomes Cmd, except
//! Ctrl+Tab, which stays ([`Shortcut::keys_on`]).

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use plancia_ui::focus::Region;

/// The regions of the window that can hold keyboard focus, in reading
/// order. The first two are the shell's; the rest belong to the resource
/// views, which draw their own focus ring and handle their own keys.
pub const CLUSTER_BAR: Region = Region("cluster-bar");
pub const LEFT_MENU: Region = Region("left-menu");
pub const VIEW_HEADER: Region = Region("view-header");
pub const TABLE: Region = Region("table");
pub const SIDE_PANEL: Region = Region("side-panel");
/// The pod honeycomb, on the cluster page or in a node's side panel: the
/// arrow keys move between its cells and Enter opens one.
pub const POD_COMB: Region = Region("pod-comb");
/// The dock under the page: Left and Right move between its tabs, Enter
/// gives the keyboard to what the tab holds, Up and Down move its edge.
pub const DOCK: Region = Region("dock");
/// A menu or dialog while it holds focus.
pub const POPUP: Region = Region("popup");

/// Something a shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    /// Open the cluster at this position of the cluster bar, 1 to 9.
    OpenCluster(u8),
    NextCluster,
    /// Show the fleet page: every open cluster side by side.
    Fleet,
    ToggleSidebar,
    /// Draw everything in the window one step larger.
    ZoomIn,
    /// Draw everything in the window one step smaller.
    ZoomOut,
    /// Go back to the normal size.
    ZoomReset,
    Settings,
    Quit,
    ShortcutsHelp,
    NextRegion,
    PreviousRegion,
    /// Close the tab of the dock that is on screen.
    CloseDockTab,
    NextDockTab,
    PreviousDockTab,
    /// Reserved: the namespace checklist belongs to the resource views.
    NamespaceChecklist,
    /// Reserved: the saved views of the list belong to the resource views.
    ViewsMenu,
    /// Open the command palette, or close it.
    Palette,
    /// Open the dialog that creates resources from a template or a file.
    CreateResource,
    /// Reserved: the filter field belongs to the resource views.
    FocusFilter,
    /// Reserved: the YAML view folds the block at the caret.
    FoldYaml,
    /// Reserved: the YAML view unfolds the block at the caret.
    UnfoldYaml,
    /// Reserved: the YAML editor lists the fields or values that fit.
    EditorHints,
    /// Reserved: the YAML editor undoes the last change.
    EditorUndo,
    /// Reserved: the YAML editor goes to the next problem.
    EditorProblem,
    /// Reserved: the YAML editor opens its find bar with the replace row.
    EditorReplace,
    /// Reserved: the YAML editor applies, or saves an automation.
    EditorSave,
}

/// One row of the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub command: Command,
    /// As shown on Linux, e.g. `Ctrl+Shift+N`.
    pub keys: &'static str,
    /// What it does, for the shortcuts list.
    pub label: &'static str,
    /// The shell does not act on it: it only keeps the keys free and
    /// lists them. Whoever owns the feature handles the key.
    pub reserved: bool,
    /// Keeps Ctrl on macOS instead of becoming Cmd.
    pub ctrl_on_mac: bool,
    /// The keys on macOS, where they are not these with Cmd for Ctrl.
    pub mac: Option<&'static str>,
}

const fn shortcut(command: Command, keys: &'static str, label: &'static str) -> Shortcut {
    Shortcut { command, keys, label, reserved: false, ctrl_on_mac: false, mac: None }
}

const fn reserved(command: Command, keys: &'static str, label: &'static str) -> Shortcut {
    Shortcut { command, keys, label, reserved: true, ctrl_on_mac: false, mac: None }
}

/// Every shortcut, in the order the shortcuts list shows them.
pub const SHORTCUTS: &[Shortcut] = &[
    shortcut(
        Command::OpenCluster(1),
        "Ctrl+1",
        "Open the first cluster of the cluster bar (Ctrl+2 to Ctrl+9 the next ones)",
    ),
    Shortcut { ctrl_on_mac: true, ..shortcut(Command::NextCluster, "Ctrl+Tab", "Go to the next open cluster") },
    shortcut(Command::Fleet, "Ctrl+Shift+F", "Show the fleet: the health of every open cluster side by side"),
    shortcut(Command::ToggleSidebar, "Ctrl+B", "Collapse or expand the left menu"),
    shortcut(Command::ZoomIn, "Ctrl+=", "Zoom in: everything larger (also Ctrl++, and Ctrl with the wheel)"),
    shortcut(Command::ZoomOut, "Ctrl+-", "Zoom out: everything smaller (also Ctrl with the wheel)"),
    shortcut(Command::ZoomReset, "Ctrl+0", "Reset the zoom to 100%"),
    reserved(Command::NamespaceChecklist, "Ctrl+Shift+N", "Open the namespace checklist"),
    reserved(Command::ViewsMenu, "Ctrl+Shift+B", "Open the saved views of the list"),
    shortcut(Command::Settings, "Ctrl+,", "Open Settings"),
    shortcut(
        Command::Palette,
        "Ctrl+K",
        "Open the command palette: go to a view, a cluster or a namespace, or run a command",
    ),
    shortcut(
        Command::CreateResource,
        "Ctrl+N",
        "Create resources in the open cluster, from a template or a YAML file (a file can also be dropped on the window)",
    ),
    shortcut(Command::ShortcutsHelp, "Ctrl+/", "Show this list of keyboard shortcuts"),
    reserved(Command::FocusFilter, "Ctrl+F", "Filter the list (also /)"),
    reserved(Command::FoldYaml, "Ctrl+Shift+[", "Fold the YAML block at the caret"),
    reserved(Command::UnfoldYaml, "Ctrl+Shift+]", "Unfold the YAML block at the caret"),
    Shortcut {
        ctrl_on_mac: true,
        ..reserved(Command::EditorHints, "Ctrl+Space", "In the YAML editor: list the fields or values that fit")
    },
    reserved(Command::EditorUndo, "Ctrl+Z", "In the YAML editor: undo (Ctrl+Shift+Z or Ctrl+Y redoes)"),
    reserved(
        Command::EditorProblem,
        "F8",
        "In the YAML editor: go to the next problem (Shift+F8 the previous); in the Diff tab of an Argo CD Application, to the next difference. Tab indents in the editor; Escape gives the keyboard back",
    ),
    // Cmd+H hides the application on macOS.
    Shortcut {
        mac: Some("Cmd+Option+F"),
        ..reserved(
            Command::EditorReplace,
            "Ctrl+H",
            "In the YAML editor: find and replace (Ctrl+F finds; F3 the next match, on macOS also Cmd+G)",
        )
    },
    reserved(Command::EditorSave, "Ctrl+S", "In the YAML editor: apply, or save the automation"),
    shortcut(
        Command::CloseDockTab,
        "Ctrl+W",
        "Close the shell or log on screen in the dock (Ctrl+Shift+W while typing in a shell)",
    ),
    shortcut(Command::NextDockTab, "Ctrl+PageDown", "Go to the next tab of the dock"),
    shortcut(Command::PreviousDockTab, "Ctrl+PageUp", "Go to the previous tab of the dock"),
    shortcut(Command::NextRegion, "Tab", "Move to the next part of the window (also F6)"),
    shortcut(Command::PreviousRegion, "Shift+Tab", "Move to the previous part of the window (also Shift+F6)"),
    shortcut(Command::Quit, "Ctrl+Q", "Quit"),
];

impl Shortcut {
    /// The keys as shown on this platform.
    pub fn keys(&self) -> String {
        self.keys_on(cfg!(target_os = "macos"))
    }

    /// The keys as shown on macOS or elsewhere: on macOS Ctrl becomes Cmd
    /// unless the shortcut keeps Ctrl.
    pub fn keys_on(&self, mac: bool) -> String {
        match self.mac {
            Some(keys) if mac => keys.to_string(),
            _ if mac && !self.ctrl_on_mac => self.keys.replace("Ctrl", "Cmd"),
            _ => self.keys.to_string(),
        }
    }
}

/// The keys of a command, for a menu row or a tooltip.
pub fn keys_of(command: Command) -> Option<String> {
    let lookup = match command {
        Command::OpenCluster(n) if (2..=9).contains(&n) => return Some(format!("Ctrl+{n}").replace("Ctrl", primary())),
        other => other,
    };
    SHORTCUTS.iter().find(|s| s.command == lookup).map(Shortcut::keys)
}

fn primary() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }
}

/// The command of a key press, if it is a shortcut. Plain letters are
/// never shortcuts here: they belong to whatever has focus (a field, a
/// table), so nothing typed is swallowed.
pub fn command_of(key: &Key, modifiers: Modifiers) -> Option<Command> {
    // Ctrl+Tab stays Ctrl on every platform; the rest follow the
    // platform's command key.
    let primary = modifiers.command();
    match key.as_ref() {
        Key::Named(Named::Tab) if modifiers.control() => Some(Command::NextCluster),
        Key::Named(Named::Tab) if modifiers.shift() => Some(Command::PreviousRegion),
        Key::Named(Named::Tab) => Some(Command::NextRegion),
        Key::Named(Named::F6) if modifiers.shift() => Some(Command::PreviousRegion),
        Key::Named(Named::F6) => Some(Command::NextRegion),
        Key::Named(Named::PageDown) if primary => Some(Command::NextDockTab),
        Key::Named(Named::PageUp) if primary => Some(Command::PreviousDockTab),
        Key::Character(c) if primary => match c {
            "b" | "B" if !modifiers.shift() => Some(Command::ToggleSidebar),
            "b" | "B" => Some(Command::ViewsMenu),
            "n" | "N" if modifiers.shift() => Some(Command::NamespaceChecklist),
            "n" | "N" => Some(Command::CreateResource),
            "[" | "{" if modifiers.shift() => Some(Command::FoldYaml),
            "]" | "}" if modifiers.shift() => Some(Command::UnfoldYaml),
            "," => Some(Command::Settings),
            "k" | "K" => Some(Command::Palette),
            "w" | "W" => Some(Command::CloseDockTab),
            "/" => Some(Command::ShortcutsHelp),
            "f" | "F" if modifiers.shift() => Some(Command::Fleet),
            "f" | "F" => Some(Command::FocusFilter),
            "q" | "Q" => Some(Command::Quit),
            // Where = is Shift+0 or + has a key of its own, the character
            // decides, not the place of the key.
            "=" | "+" => Some(Command::ZoomIn),
            "-" | "_" => Some(Command::ZoomOut),
            "0" => Some(Command::ZoomReset),
            digit => digit.parse::<u8>().ok().filter(|n| (1..=9).contains(n)).map(Command::OpenCluster),
        },
        _ => None,
    }
}

/// Whether the shell acts on a command. The reserved ones are left to
/// their owners.
pub fn is_reserved(command: Command) -> bool {
    SHORTCUTS.iter().any(|s| s.command == command && s.reserved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(c: &str, modifiers: Modifiers) -> Option<Command> {
        command_of(&Key::Character(c.into()), modifiers)
    }

    #[test]
    fn the_shortcuts_of_the_spec_are_recognised() {
        let ctrl = Modifiers::CTRL;
        assert_eq!(press("1", ctrl), Some(Command::OpenCluster(1)));
        assert_eq!(press("9", ctrl), Some(Command::OpenCluster(9)));
        assert_eq!(press("0", ctrl), Some(Command::ZoomReset));
        assert_eq!(press("=", ctrl), Some(Command::ZoomIn));
        assert_eq!(press("+", ctrl | Modifiers::SHIFT), Some(Command::ZoomIn));
        assert_eq!(press("=", ctrl | Modifiers::SHIFT), Some(Command::ZoomIn), "Shift+0 on an Italian keyboard");
        assert_eq!(press("-", ctrl), Some(Command::ZoomOut));
        assert_eq!(press("b", ctrl), Some(Command::ToggleSidebar));
        assert_eq!(press("N", ctrl | Modifiers::SHIFT), Some(Command::NamespaceChecklist));
        assert_eq!(press("B", ctrl | Modifiers::SHIFT), Some(Command::ViewsMenu));
        assert_eq!(press("n", ctrl), Some(Command::CreateResource));
        assert_eq!(press(",", ctrl), Some(Command::Settings));
        assert_eq!(press("q", ctrl), Some(Command::Quit));
        assert_eq!(press("k", ctrl), Some(Command::Palette));
        assert_eq!(press("/", ctrl), Some(Command::ShortcutsHelp));
        assert_eq!(press("f", ctrl), Some(Command::FocusFilter));
        assert_eq!(press("F", ctrl | Modifiers::SHIFT), Some(Command::Fleet));
        assert_eq!(press("f", ctrl | Modifiers::SHIFT), Some(Command::Fleet), "with Caps Lock on");
        assert_eq!(press("{", ctrl | Modifiers::SHIFT), Some(Command::FoldYaml));
        assert_eq!(press("]", ctrl | Modifiers::SHIFT), Some(Command::UnfoldYaml));
        assert_eq!(press("[", ctrl), None);
        let tab = Key::Named(Named::Tab);
        assert_eq!(command_of(&tab, ctrl), Some(Command::NextCluster));
        assert_eq!(command_of(&tab, Modifiers::empty()), Some(Command::NextRegion));
        assert_eq!(command_of(&tab, Modifiers::SHIFT), Some(Command::PreviousRegion));
        assert_eq!(command_of(&Key::Named(Named::F6), Modifiers::empty()), Some(Command::NextRegion));
        assert_eq!(command_of(&Key::Named(Named::F6), Modifiers::SHIFT), Some(Command::PreviousRegion));
        // The dock: close the tab on screen, go to the next or the previous.
        assert_eq!(press("w", ctrl), Some(Command::CloseDockTab));
        assert_eq!(press("W", ctrl | Modifiers::SHIFT), Some(Command::CloseDockTab));
        assert_eq!(command_of(&Key::Named(Named::PageDown), ctrl), Some(Command::NextDockTab));
        assert_eq!(command_of(&Key::Named(Named::PageUp), ctrl), Some(Command::PreviousDockTab));
        assert_eq!(command_of(&Key::Named(Named::PageDown), Modifiers::empty()), None);
    }

    #[test]
    fn plain_letters_and_the_slash_are_never_shortcuts() {
        // L, S, E and / belong to the table, tree and side panel.
        for c in ["l", "s", "e", "/", "b", "1", "q", "w", "n", "N", "L", "S", "E", "0", "=", "+", "-"] {
            assert_eq!(press(c, Modifiers::empty()), None, "{c}");
            assert_eq!(press(c, Modifiers::SHIFT), None, "Shift+{c}");
        }
        for named in [Named::ArrowUp, Named::ArrowDown, Named::Enter, Named::Space] {
            assert_eq!(command_of(&Key::Named(named), Modifiers::empty()), None);
        }
    }

    #[test]
    fn every_command_is_listed_once_and_reserved_ones_are_marked() {
        let mut seen = std::collections::HashSet::new();
        for shortcut in SHORTCUTS {
            assert!(seen.insert(shortcut.command), "{:?} is listed twice", shortcut.command);
            assert!(!shortcut.keys.is_empty() && !shortcut.label.is_empty());
        }
        assert!(is_reserved(Command::NamespaceChecklist));
        assert!(is_reserved(Command::ViewsMenu));
        assert_eq!(keys_of(Command::ViewsMenu).as_deref(), Some("Ctrl+Shift+B"));
        assert!(!is_reserved(Command::Palette));
        assert!(is_reserved(Command::FocusFilter));
        assert!(!is_reserved(Command::Fleet));
        assert_eq!(keys_of(Command::Fleet).as_deref(), Some("Ctrl+Shift+F"));
        assert!(is_reserved(Command::FoldYaml) && is_reserved(Command::UnfoldYaml));
        assert!(!is_reserved(Command::ToggleSidebar) && !is_reserved(Command::Quit));
        assert_eq!(keys_of(Command::Settings).as_deref(), Some("Ctrl+,"));
        assert_eq!(keys_of(Command::OpenCluster(4)).as_deref(), Some("Ctrl+4"));
        assert_eq!(keys_of(Command::OpenCluster(1)).as_deref(), Some("Ctrl+1"));
    }

    #[test]
    fn on_macos_ctrl_becomes_cmd_except_for_ctrl_tab() {
        let find = |command| SHORTCUTS.iter().find(|s| s.command == command).unwrap();
        assert_eq!(find(Command::Settings).keys_on(true), "Cmd+,");
        // Cmd+H belongs to the system: replace has its own keys there.
        assert_eq!(find(Command::EditorReplace).keys_on(true), "Cmd+Option+F");
        assert_eq!(find(Command::EditorReplace).keys_on(false), "Ctrl+H");
        assert_eq!(find(Command::EditorSave).keys_on(true), "Cmd+S");
        assert_eq!(find(Command::NamespaceChecklist).keys_on(true), "Cmd+Shift+N");
        assert_eq!(find(Command::NextCluster).keys_on(true), "Ctrl+Tab");
        assert_eq!(find(Command::NextRegion).keys_on(true), "Tab");
        assert_eq!(find(Command::Settings).keys_on(false), "Ctrl+,");
    }
}
