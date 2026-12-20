//! Every widget of `plancia-ui` on one page, in either theme, with made-up
//! data. Use it to develop widgets without a cluster:
//!
//! ```text
//! cargo run -p plancia-ui --example gallery
//! ```

use std::borrow::Cow;

use std::collections::BTreeSet;

use iced::widget::{Id, column, container, operation, row, scrollable, stack, text_editor};
use iced::{Element, Length, Task};
use plancia_ui::chrome::{self, MenuItem, RailItem, WindowControls};
use plancia_ui::code::{self, CodeDoc};
use plancia_ui::detail::{self, ConditionRow};
use plancia_ui::nav::{self, NavChild, NavFooter, NavGroup, NavLeaf, NavNode};
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Sort, Table};
use plancia_ui::widget::{self, Field, NavItem, Tab};
use plancia_ui::{
    ColorToken as T, Icon, Status, Theme, ThemeKind, confirm, drawer, font, honeycomb, input, picker, toast,
};

pub const NAV: [&str; 12] = [
    "Badges",
    "Buttons",
    "Banners",
    "Details",
    "Table",
    "Detail panel",
    "Chrome",
    "Icons",
    "Navigation",
    "Empty state",
    "Resource tree",
    "Editor",
];

/// The text of the Editor page: a field of the wrong type, a key being
/// typed, and a line that is not YAML.
const EDITED: &str = "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: coredns\nspec:\n  replicas: three\n  template:\n    spec:\n      containers:\n        - name: coredns\n          image: rancher/mirrored-coredns-coredns:1.12.0\n          li\n          resources:\n            limits\n              memory: 170Mi\n";

/// What the Editor page knows of its text, made up: the real checks need
/// a YAML parser and a cluster, and this crate has neither.
#[derive(Debug)]
pub struct Sample;

impl plancia_ui::editor::Assist for Sample {
    fn check(&self, text: &str) -> Vec<plancia_ui::editor::Problem> {
        use plancia_ui::editor::{Problem, Severity};
        let lines: Vec<&str> = text.lines().collect();
        let indent = |line: &str| line.len() - line.trim_start().len();
        let mut problems = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if line.trim() == "replicas: three" {
                let message = "\"replicas\" takes a whole number".to_string();
                problems.push(Problem { line: index, severity: Severity::Warning, message });
            }
            // A word with no colon, and lines under it: not a mapping.
            let bare = !line.trim().is_empty() && !line.contains(':') && !line.trim_start().starts_with('-');
            if bare && lines.get(index + 1).is_some_and(|next| indent(next) > indent(line)) {
                let message = "mapping values are not allowed in this context".to_string();
                problems.push(Problem { line: index + 1, severity: Severity::Error, message });
            }
        }
        problems
    }

    fn hints(&self, text: &str, line: usize, column: usize) -> plancia_ui::editor::Hints {
        use plancia_ui::editor::{Hint, Hints};
        let line = text.lines().nth(line).unwrap_or_default();
        let from = line.len() - line.trim_start().len();
        let Some(word) = line.get(from..column.max(from)) else { return Hints::default() };
        let hint = |label: &str, detail: &str, doc: &str, insert: &str| Hint {
            label: label.to_string(),
            detail: detail.to_string(),
            doc: doc.to_string(),
            insert: insert.to_string(),
        };
        if let Some(value) = word.strip_prefix("imagePullPolicy: ") {
            let items = ["Always", "IfNotPresent", "Never"]
                .into_iter()
                .filter(|policy| policy.starts_with(value) && *policy != value)
                .map(|policy| hint(policy, "", "", policy))
                .collect();
            return Hints { from: column - value.len(), items, eager: true };
        }
        let fields = [
            hint(
                "imagePullPolicy",
                "string",
                "Image pull policy. One of Always, Never, IfNotPresent.",
                "imagePullPolicy: ",
            ),
            hint(
                "lifecycle",
                "Lifecycle",
                "Actions that the management system should take in response to container lifecycle events. Cannot be updated.",
                "lifecycle:\n            ",
            ),
            hint(
                "livenessProbe",
                "Probe",
                "Periodic probe of container liveness. Container will be restarted if the probe fails. Cannot be updated.",
                "livenessProbe:\n            ",
            ),
            hint("stdin", "boolean", "", "stdin: "),
            hint(
                "terminationMessagePolicy",
                "string",
                "Indicate how the termination message should be populated.",
                "terminationMessagePolicy: ",
            ),
        ];
        let typed = word.to_lowercase();
        let (mut first, mut then): (Vec<Hint>, Vec<Hint>) = (Vec::new(), Vec::new());
        for field in fields {
            let label = field.label.to_lowercase();
            if label.starts_with(&typed) {
                first.push(field);
            } else if label.contains(&typed) && !word.contains(' ') {
                then.push(field);
            }
        }
        first.extend(then);
        Hints { from, items: first, eager: false }
    }

    fn caption(&self) -> Option<String> {
        Some("Fields of Deployment, apps/v1".to_string())
    }
}

/// The editor of the Editor page as it opens: a folded block, the caret
/// after the key being typed, with the list of hints open.
fn sample_editor() -> plancia_ui::editor::Editor {
    use plancia_ui::editor::{Editor, Event, Key};
    let mut editor = Editor::with_assist(EDITED, Sample);
    // The metadata block is folded: it hides one line.
    editor.update(Event::Fold(2));
    let line = EDITED.lines().position(|line| line.trim() == "li").unwrap_or(0);
    editor.move_caret(line - 1, EDITED.lines().nth(line).map_or(0, str::len));
    editor.update(Event::Key(Key::Hints));
    editor
}

/// A line of the sample tree on the Resource tree page.
pub struct TreeLine {
    /// The line it is under, by its index in [`TREE`].
    pub parent: Option<usize>,
    pub label: &'static str,
    /// The kind in words and its icon; the page leaves the icon out for a
    /// row of the list itself.
    pub kind: &'static str,
    pub icon: Option<Icon>,
    pub namespace: &'static str,
    pub status: Option<(Status, &'static str)>,
    pub badge: Option<&'static str>,
    /// The line only says something.
    pub note: bool,
    /// The line is an object it is under: these words, and why.
    pub aside: Option<(&'static str, &'static str)>,
}

const fn tree_line(parent: Option<usize>, label: &'static str, kind: &'static str, icon: Option<Icon>) -> TreeLine {
    TreeLine { parent, label, kind, icon, namespace: "shop", status: None, badge: None, note: false, aside: None }
}

/// What the note under a node says while namespaces are chosen.
pub const TREE_NODE_NOTE: &str = "All namespaces. The namespace filter does not apply here.";
const BACK_TO_START: (&str, &str) =
    ("back to start", "Back to start: this is the resource this tree started from, so it does not open again.");
const SHOWN_ABOVE: (&str, &str) = (
    "already shown above",
    "Already shown above: this resource is open further up in this tree, so it does not open again.",
);

/// The sample tree: a list of ConfigMaps whose rows open into the pods
/// that read them. It has every kind of line: a closed row, an open one,
/// lines two and three levels down, a row without children, the two
/// marks of a line that leads back into its own tree, and the note under
/// a node.
pub const TREE: [TreeLine; 13] = [
    tree_line(None, "settings", "ConfigMap", Some(Icon::FileCog)),
    TreeLine {
        status: Some((Status::Ok, "Running")),
        ..tree_line(Some(0), "web-7d4b9c-x2x9p", "Pod", Some(Icon::Pod))
    },
    TreeLine {
        status: Some((Status::Ok, "Running")),
        ..tree_line(Some(1), "main", "Container", Some(Icon::Container))
    },
    TreeLine { aside: Some(BACK_TO_START), ..tree_line(Some(1), "settings", "ConfigMap", Some(Icon::FileCog)) },
    TreeLine { namespace: "", ..tree_line(Some(1), "node-1", "Node", Some(Icon::Server)) },
    TreeLine { note: true, ..tree_line(Some(4), TREE_NODE_NOTE, "", None) },
    TreeLine {
        namespace: "kube-system",
        status: Some((Status::Ok, "Running")),
        ..tree_line(Some(4), "coredns-5c6f8d-m4k2z", "Pod", Some(Icon::Pod))
    },
    TreeLine { aside: Some(SHOWN_ABOVE), ..tree_line(Some(4), "web-7d4b9c-x2x9p", "Pod", Some(Icon::Pod)) },
    TreeLine {
        status: Some((Status::Error, "CrashLoopBackOff")),
        badge: Some("OOM"),
        ..tree_line(Some(0), "web-7d4b9c-k8s2m", "Pod", Some(Icon::Pod))
    },
    TreeLine { badge: Some("1 OOM"), ..tree_line(None, "flags", "ConfigMap", Some(Icon::FileCog)) },
    TreeLine {
        status: Some((Status::Progress, "Pending")),
        ..tree_line(Some(9), "api-66f5d8-q7w1e", "Pod", Some(Icon::Pod))
    },
    tree_line(None, "unused", "ConfigMap", Some(Icon::FileCog)),
    TreeLine { note: true, ..tree_line(Some(11), "Nothing related", "", None) },
];

/// The lines of [`TREE`] that have lines under them.
fn tree_opens(index: usize) -> bool {
    TREE[index].aside.is_none() && TREE.iter().any(|line| line.parent == Some(index))
}
pub const MENUS: [&str; 3] = ["File", "View", "Help"];

type GroupItems = &'static [(&'static str, Option<Icon>)];
/// The groups of the Navigation page: name, icon and items.
pub const GROUPS: [(&str, Option<Icon>, GroupItems); 3] = [
    (
        "Workloads",
        Some(Icon::Layers),
        &[("Pods", Some(Icon::Pod)), ("Deployments", Some(Icon::Deployment)), ("Jobs", Some(Icon::Job))],
    ),
    ("Access Control", Some(Icon::Lock), &[("Role bindings", Some(Icon::Link)), ("Roles", Some(Icon::IdCard))]),
    ("Custom Resources", Some(Icon::Puzzle), &[("Widget", Some(Icon::Component)), ("Gadget", Some(Icon::Component))]),
];

/// The width of the gallery's page, for the drawer's limits.
const PAGE_WIDTH: f32 = 1000.0 - SIDEBAR_WIDTH;

/// The time in Unix seconds, for the toasts.
fn seconds() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The id of the YAML view's scrolling body.
pub fn yaml_id() -> Id {
    Id::new("gallery-yaml")
}

/// The rows of the table page: enough to show that length does not matter.
pub const TABLE_ROWS: usize = 5000;
const NAMESPACES: [&str; 4] = ["All namespaces", "shop", "payments", "search"];
const YAML: &str = "apiVersion: v1\nkind: Pod\nmetadata:\n  name: web-7d4b9c-x2x9p\n  namespace: shop\n  labels:\n    app: web\nspec:\n  containers:\n    - name: web\n      image: registry.example.test/shop/web:1.4.0\nstatus:\n  phase: Running\n";

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    ToggleTheme,
    SelectTab(usize),
    CloseTab(usize),
    DockSelect(usize),
    DockClose(usize),
    DockMode(plancia_ui::dock::Mode),
    SelectNav(usize),
    Pressed(&'static str),
    Sort(usize),
    SelectRow(usize),
    Scrolled(f32),
    Filter(String),
    Picker(picker::Event),
    DetailTab(bool),
    Yaml(text_editor::Action),
    /// Something done in the editor of the Editor page.
    Editor(plancia_ui::editor::Event),
    /// Fold or unfold the block that starts at this line of the YAML.
    Fold(usize),
    YamlScrolled(f32),
    /// The wheel turned by this many pixels over the YAML's gutter.
    YamlWheel(f32),
    Drawer(drawer::Event),
    /// Show a toast of this kind.
    Toast(toast::Kind),
    DismissToast(u64),
    HoverToast(u64, bool),
    /// Show or close the confirmation dialog.
    Confirm(bool),
    /// A key while the confirmation dialog is open.
    ConfirmKey(chrome::DialogKey),
    /// Open the title-bar menu at this index, or close the open one.
    Menu(Option<usize>),
    MenuHover(usize),
    /// Open the pop-up menu of the rail item at this index, or close it.
    RailMenu(Option<usize>),
    Dialog(bool),
    Star(usize),
    /// Open or close a group of the accordion.
    GroupToggle(&'static str),
    /// Select an item of the accordion.
    GroupItem(&'static str),
    /// Something happened in the pod honeycomb.
    Comb(honeycomb::Event),
    /// The chevron of the line of the sample tree at this position.
    TreeToggle(usize),
    /// A line of the sample tree was pressed.
    TreeSelect(usize),
}

/// The pods of the honeycomb on the Badges page: the 41 of the design
/// system, in three namespaces, one of them OOM-killed.
pub fn comb_cells() -> Vec<honeycomb::Cell> {
    (0..41)
        .map(|at| {
            let (status, state, solid) = match at {
                6 | 32 => (Status::Warning, "Running, 4 restarts", false),
                11 => (Status::Error, "CrashLoopBackOff, OOM-killed", true),
                14 => (Status::Progress, "Pending", false),
                21 => (Status::Inactive, "Completed", false),
                _ => (Status::Ok, "Running", false),
            };
            let (context, group) = [("payments", "api"), ("search", "indexer"), ("shop", "web")][at * 3 / 41];
            honeycomb::Cell {
                name: format!("{group}-7d4b9c-{at:02}"),
                context: context.to_string(),
                state: state.to_string(),
                status,
                solid,
                group: group.to_string(),
            }
        })
        .collect()
}

pub struct Gallery {
    pub kind: ThemeKind,
    pub tabs: Vec<(&'static str, Status)>,
    pub active_tab: usize,
    /// The tabs of the dock's strip: a name, and whether it is a shell.
    pub dock_tabs: Vec<(&'static str, bool)>,
    pub dock_active: usize,
    pub dock_mode: plancia_ui::dock::Mode,
    pub nav: usize,
    pub last_pressed: Option<&'static str>,
    pub columns: Vec<Column>,
    /// The columns of the sample tree.
    pub tree_columns: Vec<Column>,
    pub sort: Option<Sort>,
    pub selected: Option<usize>,
    pub offset: f32,
    pub filter: String,
    pub namespaces: Vec<String>,
    pub chosen: BTreeSet<String>,
    pub picker: picker::State,
    pub show_yaml: bool,
    pub yaml: CodeDoc,
    pub yaml_offset: f32,
    /// The editor of the Editor page, and what its last event asks for.
    pub editor: plancia_ui::editor::Editor,
    pub editor_effect: plancia_ui::editor::Effect,
    pub drawer: drawer::State,
    pub toasts: toast::Toasts,
    pub confirming: bool,
    /// The button of the confirmation dialog that has focus, and whether
    /// the keyboard was used in it: only then is the ring drawn.
    pub confirm_button: usize,
    pub confirm_keyboard: bool,
    /// The confirmed action ran.
    pub confirmed: bool,
    pub menu: Option<usize>,
    pub rail_menu: Option<usize>,
    pub dialog: bool,
    pub starred: Vec<&'static str>,
    pub groups_open: Vec<&'static str>,
    pub group_item: &'static str,
    pub comb: honeycomb::Comb,
    pub comb_state: honeycomb::State,
    /// The cell of the honeycomb that was opened last.
    pub comb_opened: Option<usize>,
    /// The lines of the sample tree that are open, by index in [`TREE`],
    /// and the one selected.
    pub tree_open: BTreeSet<usize>,
    pub tree_selected: Option<usize>,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            kind: ThemeKind::Dark,
            tabs: vec![("staging", Status::Ok), ("production", Status::Progress), ("lab", Status::Error)],
            active_tab: 0,
            dock_tabs: vec![("web-7d4b9c-x2x9p", false), ("web-7d4b9c-x2x9p/proxy", true), ("payments", false)],
            dock_active: 0,
            dock_mode: plancia_ui::dock::Mode::Open,
            nav: 0,
            last_pressed: None,
            columns: vec![
                Column::new("Name", ColumnWidth::Fill(3)),
                Column::new("Namespace", ColumnWidth::Fill(2)),
                Column::new("Status", ColumnWidth::Fill(2)),
                Column::new("Restarts", ColumnWidth::Fixed(76.0)).right(),
                Column::new("Age", ColumnWidth::Fixed(76.0)).right(),
            ],
            tree_columns: vec![
                Column::new("Name", ColumnWidth::Fill(4)),
                Column::new("Namespace", ColumnWidth::Fill(1)),
                Column::new("Status", ColumnWidth::Fixed(170.0)),
            ],
            sort: None,
            selected: None,
            offset: 0.0,
            filter: String::new(),
            namespaces: (0..300).map(|i| format!("{}-{i:03}", NAMESPACES[1 + i % 3])).collect(),
            chosen: BTreeSet::new(),
            picker: picker::State::default(),
            show_yaml: false,
            yaml: CodeDoc::new(YAML),
            yaml_offset: 0.0,
            editor: sample_editor(),
            editor_effect: plancia_ui::editor::Effect::None,
            drawer: drawer::State::default(),
            toasts: toast::Toasts::default(),
            confirming: false,
            confirm_button: confirm::CANCEL,
            confirm_keyboard: false,
            confirmed: false,
            menu: None,
            rail_menu: None,
            dialog: false,
            starred: vec!["staging"],
            groups_open: vec!["Workloads"],
            group_item: "Pods",
            comb: honeycomb::Comb::new(comb_cells()),
            comb_state: honeycomb::State::default(),
            comb_opened: None,
            // Open as far as the node, so the page shows every kind of
            // line at once; the second row is closed, the third says
            // that it has nothing.
            tree_open: BTreeSet::from([0, 1, 4, 11]),
            tree_selected: None,
        }
    }
}

enum Kind {
    Menu,
    RailMenu,
    Other,
}

impl Gallery {
    pub fn theme(&self) -> &'static Theme {
        Theme::for_kind(self.kind)
    }

    pub fn update(&mut self, message: Message) {
        self.toasts.tick(seconds());
        let message_kind = match &message {
            Message::Menu(_) | Message::MenuHover(_) => Kind::Menu,
            Message::RailMenu(_) => Kind::RailMenu,
            _ => Kind::Other,
        };
        match message {
            Message::ToggleTheme => {
                self.kind = match self.kind {
                    ThemeKind::Dark => ThemeKind::Light,
                    ThemeKind::Light => ThemeKind::Dark,
                }
            }
            Message::SelectTab(i) => self.active_tab = i,
            Message::CloseTab(i) => {
                if i < self.tabs.len() {
                    self.tabs.remove(i);
                    self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
                }
            }
            Message::DockSelect(i) => self.dock_active = i,
            Message::DockClose(i) => {
                if i < self.dock_tabs.len() {
                    self.dock_tabs.remove(i);
                    self.dock_active = self.dock_active.min(self.dock_tabs.len().saturating_sub(1));
                }
            }
            Message::DockMode(mode) => self.dock_mode = mode,
            Message::SelectNav(i) => self.nav = i,
            Message::TreeToggle(position) => {
                if let Some(&index) = self.tree_lines().get(position).filter(|index| tree_opens(**index))
                    && !self.tree_open.remove(&index)
                {
                    self.tree_open.insert(index);
                }
            }
            // A line that only says something is not selected.
            Message::TreeSelect(position) => {
                self.tree_selected =
                    self.tree_lines().get(position).copied().filter(|index| !TREE[*index].note).or(self.tree_selected)
            }
            Message::Pressed(name) => self.last_pressed = Some(name),
            Message::Sort(column) => self.sort = Sort::toggled(self.sort, column),
            Message::SelectRow(row) => self.selected = Some(row),
            Message::Scrolled(offset) => self.offset = offset,
            Message::Filter(filter) => self.filter = filter,
            Message::Picker(event) => {
                self.picker.update(event, &self.namespaces, &mut self.chosen);
            }
            Message::DetailTab(yaml) => self.show_yaml = yaml,
            Message::Yaml(action) => self.yaml.perform(action),
            Message::Editor(event) => self.editor_effect = self.editor.update(event).effect,
            Message::Fold(line) => self.yaml.toggle(line),
            Message::YamlScrolled(offset) => self.yaml_offset = offset,
            Message::YamlWheel(_) => {}
            Message::Drawer(event) => self.drawer.update(event, PAGE_WIDTH),
            Message::Toast(kind) => {
                let text = match kind {
                    toast::Kind::Running => "Copying 3 pods",
                    toast::Kind::Success => "Copied web-7d4b9c-x2x9p",
                    toast::Kind::Failure => "Could not reach the clipboard",
                };
                self.toasts.push(kind, text, seconds());
            }
            Message::Confirm(open) => {
                self.confirming = open;
                // Focus starts on Cancel every time the dialog opens.
                self.confirm_button = confirm::CANCEL;
                self.confirm_keyboard = false;
            }
            Message::ConfirmKey(key) if self.confirming => {
                self.confirm_keyboard = true;
                match confirm::key(&mut self.confirm_button, key) {
                    chrome::DialogOutcome::Moved => {}
                    chrome::DialogOutcome::Activate(button) => {
                        self.confirmed = button == confirm::ACTION;
                        self.confirming = false;
                    }
                    chrome::DialogOutcome::Cancel => self.confirming = false,
                }
            }
            Message::ConfirmKey(_) => {}
            Message::DismissToast(id) => self.toasts.dismiss(id),
            Message::HoverToast(id, hovered) => self.toasts.hover(id, hovered, seconds()),
            Message::Menu(open) => self.menu = if self.menu == open { None } else { open },
            Message::MenuHover(index) => {
                if self.menu.is_some() {
                    self.menu = Some(index);
                }
            }
            Message::RailMenu(open) => self.rail_menu = open,
            Message::Dialog(open) => self.dialog = open,
            Message::GroupToggle(group) => match self.groups_open.iter().position(|g| *g == group) {
                Some(at) => drop(self.groups_open.remove(at)),
                None => self.groups_open.push(group),
            },
            Message::GroupItem(item) => {
                self.group_item = item;
                // Selecting an item opens its group.
                if let Some((group, _, _)) = GROUPS.iter().find(|(_, _, items)| items.iter().any(|(l, _)| *l == item))
                    && !self.groups_open.contains(group)
                {
                    self.groups_open.push(group);
                }
            }
            Message::Comb(event) => {
                self.comb_state.on(event);
                if let honeycomb::Event::Press(index) | honeycomb::Event::Open(index) = event {
                    self.comb_opened = Some(index);
                }
            }
            Message::Star(i) => {
                if let Some((name, _)) = self.tabs.get(i) {
                    match self.starred.iter().position(|s| s == name) {
                        Some(at) => drop(self.starred.remove(at)),
                        None => self.starred.push(name),
                    }
                }
            }
        }
        // Choosing anything closes the menus, as in the app.
        if !matches!(message_kind, Kind::Menu) {
            self.menu = None;
        }
        if !matches!(message_kind, Kind::RailMenu) {
            self.rail_menu = None;
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let t = self.theme();
        let nav = NAV.iter().enumerate().map(|(i, label)| NavItem {
            label: label.to_string(),
            icon: None,
            selected: i == self.nav,
            on_press: Message::SelectNav(i),
        });
        let sidebar =
            container(widget::nav_list(t, nav)).width(SIDEBAR_WIDTH).height(Length::Fill).style(style::chrome(t));

        let page: Element<'_, Message> = match self.nav {
            0 => self.badges(),
            1 => self.buttons(),
            2 => self.banners(),
            3 => self.details(),
            4 => return self.shell(sidebar, self.table()),
            5 => return self.shell(sidebar, self.detail_panel()),
            6 => self.chrome(),
            7 => self.icons(),
            8 => self.navigation(),
            10 => return self.shell(sidebar, self.tree()),
            11 => return self.shell(sidebar, self.editor_page()),
            _ => {
                let clear = widget::text_button(t, "Clear the filter", Btn::Secondary, Some(Message::Pressed("Clear")));
                plancia_ui::empty::empty(
                    t,
                    Icon::Search,
                    "No pods match \u{201c}redis\u{201d}",
                    "None of the 40 pods in shop contains it.",
                    Some(clear),
                )
            }
        };
        let content =
            column![widget::title(t, NAV[self.nav.min(NAV.len() - 1)]), page].spacing(SPACE_4).padding(SPACE_5);

        let page = scrollable(content)
            .direction(plancia_ui::scroll::vertical())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::scroll(t));
        self.shell(sidebar, page.into())
    }

    fn menu_items(&self, index: usize) -> Vec<MenuItem<Message>> {
        match index {
            0 => vec![
                MenuItem::action("Open dialog...", Message::Dialog(true)),
                MenuItem::disabled("Not available"),
                MenuItem::Separator,
                MenuItem::action("Quit", Message::Pressed("Quit")),
            ],
            1 => vec![
                MenuItem::checked("Dark theme", self.kind == ThemeKind::Dark, Message::ToggleTheme),
                MenuItem::checked("Light theme", self.kind == ThemeKind::Light, Message::ToggleTheme),
            ],
            _ => vec![MenuItem::action("About", Message::Dialog(true))],
        }
    }

    /// The chrome around a page: the title bar with its menus on top, the
    /// cluster rail at the far left, then the sidebar. Menus and the dialog
    /// are layers above.
    fn shell<'a>(
        &'a self,
        sidebar: impl Into<Element<'a, Message>>,
        page: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let (glyph, tip) = match self.kind {
            ThemeKind::Dark => (Icon::Sun, "Switch to the light theme"),
            ThemeKind::Light => (Icon::Moon, "Switch to the dark theme"),
        };
        let toggle = widget::icon_button(t, glyph, tip, Some(Message::ToggleTheme));
        let controls = WindowControls {
            maximized: false,
            on_drag: Message::Pressed("Drag"),
            on_toggle_maximize: Message::Pressed("Maximize"),
            on_minimize: Message::Pressed("Minimize"),
            on_close: Message::Pressed("Close"),
        };
        let bar = chrome::title_bar(
            t,
            &MENUS,
            self.menu,
            |i| Message::Menu(Some(i)),
            Message::MenuHover,
            "Plancia widget gallery",
            Some(toggle),
            Some(controls),
        );
        let clusters = self.tabs.iter().enumerate().map(|(i, (name, status))| RailItem {
            name: name.to_string(),
            // The last cluster stands for a favourite that is not open.
            status: (i < 2).then_some(*status),
            active: i == self.active_tab,
            on_press: Message::SelectTab(i),
            on_menu: Some(Message::RailMenu(Some(i))),
        });
        let rail = chrome::rail(t, "Clusters", false, Message::Pressed("Home"), clusters);
        let base = column![bar, row![rail, widget::divider_v(t), sidebar.into(), widget::divider_v(t), page]]
            .width(Length::Fill);
        let mut layers = stack![container(base).width(Length::Fill).height(Length::Fill).style(style::app_bg(t))];
        if let Some(index) = self.menu {
            layers = layers.push(chrome::menu_dropdown(
                t,
                chrome::menu_x(&MENUS, index),
                self.menu_items(index),
                Message::Menu(None),
            ));
        }
        if let Some(index) = self.rail_menu
            && let Some((name, _)) = self.tabs.get(index)
        {
            let star = if self.starred.contains(name) { "Remove from favourites" } else { "Add to favourites" };
            let items = vec![
                MenuItem::action(format!("Close {name}"), Message::CloseTab(index)),
                MenuItem::action(star, Message::Star(index)),
            ];
            let y = TITLE_BAR + chrome::rail_menu_y(index);
            layers = layers.push(chrome::popup_menu(t, CLUSTER_BAR_WIDTH, y, items, Message::RailMenu(None)));
        }
        if self.dialog {
            let body = column![
                widget::muted(t, "A dialog sits over a dimmed backdrop. Press the backdrop or the cross to close it."),
                row![widget::text_button(t, "Done", Btn::Primary, Some(Message::Dialog(false)))],
            ]
            .spacing(SPACE_4);
            let card = chrome::dialog(t, "A dialog", 420.0, body, Message::Dialog(false));
            layers = layers.push(chrome::modal(t, card, Message::Dialog(false)));
        }
        layers.into()
    }

    /// Every bundled icon with its file name, and a navigation list with
    /// icons.
    fn icons(&self) -> Element<'_, Message> {
        let t = self.theme();
        let tiles = Icon::ALL.iter().map(|&glyph| {
            column![widget::icon(t, glyph, ICON_LG + SPACE_1, T::Text), widget::muted(t, glyph.name())]
                .spacing(SPACE_2)
                .align_x(iced::Alignment::Center)
                .width(132)
                .into()
        });
        let all = row(tiles).spacing(SPACE_2).wrap().vertical_spacing(SPACE_4);
        let kinds = [
            ("Pods", Icon::Pod),
            ("Deployments", Icon::Deployment),
            ("ReplicaSets", Icon::ReplicaSet),
            ("StatefulSets", Icon::StatefulSet),
            ("DaemonSets", Icon::DaemonSet),
            ("Jobs", Icon::Job),
            ("CronJobs", Icon::CronJob),
        ];
        let nav = kinds.into_iter().enumerate().map(|(i, (label, glyph))| NavItem {
            label: label.to_string(),
            icon: Some(glyph),
            selected: i == 0,
            on_press: Message::Pressed(label),
        });
        let drawn = [
            Icon::Pod,
            Icon::Deployment,
            Icon::ReplicaSet,
            Icon::StatefulSet,
            Icon::DaemonSet,
            Icon::Job,
            Icon::CronJob,
            Icon::OomKilled,
        ];
        let large = row(drawn.map(|glyph| {
            column![widget::icon(t, glyph, SPACE_7, T::Text), widget::muted(t, glyph.name())]
                .spacing(SPACE_2)
                .align_x(iced::Alignment::Center)
                .width(104)
                .into()
        }))
        .spacing(SPACE_2)
        .wrap()
        .vertical_spacing(SPACE_4);
        column![
            widget::card(t, widget::heading(t, "Drawn for Plancia: resource kinds"), large),
            widget::card(
                t,
                widget::heading(t, "In a navigation list"),
                container(widget::nav_list(t, nav)).width(SIDEBAR_WIDTH).height(260),
            ),
            widget::card(t, widget::heading(t, format!("All icons ({})", Icon::ALL.len())), all),
        ]
        .spacing(SPACE_4)
        .into()
    }

    /// The accordion navigation: plain items, and groups that open.
    fn navigation(&self) -> Element<'_, Message> {
        let t = self.theme();
        let leaf =
            |label: &'static str, icon| NavLeaf::new(label, icon, self.group_item == label, Message::GroupItem(label));
        let mut nodes = vec![
            NavNode::Item(leaf("Overview", Some(Icon::LayoutDashboard))),
            NavNode::Item(leaf("Nodes", Some(Icon::Server))),
        ];
        for (group, icon, items) in GROUPS {
            let mut children = Vec::new();
            if group == "Custom Resources" {
                children.push(NavChild::Heading("example.test".to_string()));
            }
            children.extend(items.iter().map(|(label, icon)| {
                let mut entry = leaf(label, *icon);
                entry.count = (*label == "Pods").then_some(131);
                NavChild::Item(entry)
            }));
            nodes.push(NavNode::Group(NavGroup {
                label: group.to_string(),
                icon,
                open: self.groups_open.contains(&group),
                on_toggle: Message::GroupToggle(group),
                children,
                count: None,
            }));
        }
        nodes.push(NavNode::Item(leaf("Helm", Some(Icon::ShipWheel))));
        // What an application mounts in the footer: the namespace field,
        // as wide as the menu.
        let footer = NavFooter {
            label: "Namespaces".to_string(),
            content: picker::closed(
                t,
                &self.chosen,
                "All namespaces",
                "namespaces",
                false,
                Length::Fill,
                "chevrons-up-down",
                Message::Pressed("Footer"),
            ),
        };
        let sidebar =
            container(nav::sidebar(t, nodes, Some(footer))).width(SIDEBAR_WIDTH).height(460).style(style::chrome(t));
        column![
            widget::muted(
                t,
                "Groups open and close on their own. A closed group that holds the selected item is filled itself. \
                 The footer stays in place while the list scrolls.",
            ),
            sidebar,
        ]
        .spacing(SPACE_4)
        .into()
    }

    /// Menus, stars and the older tab strip, shown in place.
    fn chrome(&self) -> Element<'_, Message> {
        let t = self.theme();
        let stars = row(self.tabs.iter().enumerate().map(|(i, (name, _))| {
            row![
                chrome::star(t, format!("star:{name}"), self.starred.contains(name), Message::Star(i)),
                widget::muted(t, *name)
            ]
            .spacing(SPACE_1)
            .align_y(iced::Alignment::Center)
            .into()
        }))
        .spacing(SPACE_4);
        // The strip of the dock: a tab for each shell and log, with the
        // buttons that collapse and maximise the dock at its right.
        let tabs = self.dock_tabs.iter().enumerate().map(|(i, (label, shell))| {
            Tab::new(*label, i == self.dock_active, Message::DockSelect(i))
                .key(format!("dock:{i}"))
                .icon(Some(if *shell { Icon::Terminal } else { Icon::ScrollText }))
                .on_close(Some(Message::DockClose(i)))
        });
        let controls = plancia_ui::dock::controls(t, self.dock_mode, Message::DockMode);
        let said = match self.dock_mode {
            plancia_ui::dock::Mode::Open => "The dock is open.",
            plancia_ui::dock::Mode::Collapsed => "The dock is collapsed to this strip.",
            plancia_ui::dock::Mode::Maximised => "The dock is maximised over the page.",
        };
        let dock_strip = column![widget::tab_bar(t, tabs, Some(controls)), widget::muted(t, said)].spacing(SPACE_3);
        column![
            widget::muted(
                t,
                "The title bar, its menus and the cluster rail are around this page. \
                 Right-click an avatar in the rail for its menu.",
            ),
            widget::card(t, widget::heading(t, "A menu"), chrome::menu_list(t, self.menu_items(0))),
            widget::card(t, widget::heading(t, "Favourite stars"), stars),
            widget::card(
                t,
                widget::heading(t, "Dialog"),
                row![widget::text_button(t, "Open dialog", Btn::Secondary, Some(Message::Dialog(true)))],
            ),
            widget::card(t, widget::heading(t, "Dock strip"), dock_strip),
        ]
        .spacing(SPACE_4)
        .into()
    }

    /// The made-up row at a display position, following the sort.
    pub fn table_row(&self, position: usize) -> usize {
        match self.sort {
            Some(Sort { descending: true, .. }) => TABLE_ROWS - 1 - position,
            _ => position,
        }
    }

    fn table(&self) -> Element<'_, Message> {
        let t = self.theme();
        let toolbar = row![
            picker::closed(
                t,
                &self.chosen,
                "All namespaces",
                "namespaces",
                self.picker.open,
                PICKER_WIDTH,
                "chevron-down",
                Message::Picker(picker::Event::Open)
            ),
            picker::compact(t, &self.chosen, "All namespaces", self.picker.open, Message::Picker(picker::Event::Open)),
            container(input::search(t, "Filter this list", &self.filter, Message::Filter)).width(260),
        ]
        .spacing(SPACE_3);
        let table = Table::new(t, &self.columns, TABLE_ROWS, |position| {
            let row = self.table_row(position);
            let status = match row % 9 {
                4 => Cell::Status(Status::Error, Cow::Borrowed("CrashLoopBackOff")),
                7 => Cell::Status(Status::Progress, Cow::Borrowed("Pending")),
                _ => Cell::Status(Status::Ok, Cow::Borrowed("Running")),
            };
            vec![
                Cell::Text(Cow::Owned(format!("web-{row:05}"))),
                Cell::Secondary(Cow::Borrowed(NAMESPACES[1 + row % 3])),
                status,
                Cell::Number(Cow::Owned((row % 4).to_string())),
                Cell::Number(Cow::Owned(format!("{}d", 1 + row % 40))),
            ]
        })
        .offset(self.offset)
        .sort(self.sort)
        .selected(self.selected)
        .on_sort(Message::Sort)
        .on_select(Message::SelectRow)
        .on_scroll(|offset, _| Message::Scrolled(offset))
        .on_context(|_| Message::Pressed("Context"))
        .view();
        // The picker's menu lies over the table, under its field.
        let body: Element<'_, Message> = if self.picker.open {
            let menu = picker::menu(
                t,
                &self.picker,
                &self.namespaces,
                &self.chosen,
                "namespaces",
                "All namespaces",
                |name| Some(name.len() % 7),
                Message::Picker,
            );
            stack![table, drawer::shield(menu)].into()
        } else {
            table
        };
        column![widget::title(t, "Table"), toolbar, body].spacing(SPACE_4).padding(SPACE_5).into()
    }

    /// The lines of the sample tree that show, by index in [`TREE`]: the
    /// rows, and what is under every open line.
    pub fn tree_lines(&self) -> Vec<usize> {
        let shows = |index: usize| {
            let mut up = TREE[index].parent;
            while let Some(parent) = up {
                if !self.tree_open.contains(&parent) {
                    return false;
                }
                up = TREE[parent].parent;
            }
            true
        };
        (0..TREE.len()).filter(|index| shows(*index)).collect()
    }

    /// The resource tree: the table with rows that open into what is
    /// The YAML editor on a text with a warning, an error and a key being
    /// typed, the list of hints open under it.
    fn editor_page(&self) -> Element<'_, Message> {
        let t = self.theme();
        let said = widget::muted(
            t,
            "Enter, Tab and Shift+Tab indent. Ctrl+Space lists what fits, F8 goes to the next problem, Ctrl+Z undoes, \
             Ctrl+F finds, Ctrl+H replaces.",
        );
        let editor = container(plancia_ui::editor::view(t, &self.editor, Message::Editor)).height(Length::Fill);
        column![widget::title(t, "Editor"), said, editor].spacing(SPACE_4).padding(SPACE_5).into()
    }

    /// related to them. A row of the list has no icon (the whole list is
    /// of one kind); the lines under it have the icon of theirs.
    fn tree(&self) -> Element<'_, Message> {
        use plancia_ui::table::TreeCell;
        let t = self.theme();
        let lines = self.tree_lines();
        let selected = self.tree_selected.and_then(|index| lines.iter().position(|line| *line == index));
        let shown = lines.clone();
        let table = Table::new(t, &self.tree_columns, lines.len(), move |position| {
            let index = shown[position];
            let line = &TREE[index];
            let mut depth = 0;
            let mut up = line.parent;
            while let Some(parent) = up {
                depth += 1;
                up = TREE[parent].parent;
            }
            // How a line under a row stands follows its name; a row has
            // the Status column for it.
            let name = Cell::Tree(TreeCell {
                depth,
                toggle: tree_opens(index).then(|| self.tree_open.contains(&index)),
                icon: line.icon.filter(|_| depth > 0),
                kind: Cow::Borrowed(line.kind),
                label: Cow::Borrowed(line.label),
                badge: line.badge.map(Cow::Borrowed),
                status: None,
                note: line.note,
                aside: line.aside.map(|(words, why)| (Cow::Borrowed(words), Cow::Borrowed(why))),
            });
            let status = match line.status {
                Some((status, word)) => Cell::Status(status, Cow::Borrowed(word)),
                None => Cell::Empty,
            };
            vec![name, Cell::Secondary(Cow::Borrowed(line.namespace)), status]
        })
        .selected(selected)
        .on_toggle(Message::TreeToggle)
        .on_select(Message::TreeSelect)
        .view();
        let said = widget::muted(
            t,
            "Rows open into what is related to them. A line that is already on the way down does not open again.",
        );
        column![widget::title(t, "Resource tree"), said, table].spacing(SPACE_4).padding(SPACE_5).into()
    }

    fn detail_panel(&self) -> Element<'_, Message> {
        let t = self.theme();
        let tabs = detail::segmented(
            t,
            [
                ("Summary", !self.show_yaml, Message::DetailTab(false)),
                ("YAML", self.show_yaml, Message::DetailTab(true)),
            ],
        );
        let content: Element<'_, Message> = if self.show_yaml {
            container(code::code_view(
                t,
                &self.yaml,
                "yaml",
                yaml_id(),
                self.yaml_offset,
                Message::Yaml,
                Message::Fold,
                Message::YamlScrolled,
                Message::YamlWheel,
            ))
            .padding(SPACE_4)
            .into()
        } else {
            let fields = [Field::mono("Name", "web-7d4b9c-x2x9p"), Field::mono("Namespace", "shop")];
            let labels = [("app", "web"), ("pod-template-hash", "7d4b9c"), ("tier", "")];
            let conditions = [
                ConditionRow {
                    name: "Ready".into(),
                    status: Status::Ok,
                    state: "True".into(),
                    detail: String::new(),
                    since: "3d ago".into(),
                },
                ConditionRow {
                    name: "DiskPressure".into(),
                    status: Status::Inactive,
                    state: "False".into(),
                    detail: "KubeletHasNoDiskPressure: kubelet has no disk pressure".into(),
                    since: "34d ago".into(),
                },
            ];
            detail::sections(
                t,
                [
                    detail::section(t, "Properties", widget::key_value(t, fields)),
                    detail::section(
                        t,
                        "Labels",
                        detail::pairs(
                            t,
                            labels.map(|(k, v)| (k.to_string(), v.to_string())),
                            detail::body_width(self.drawer.width_in(PAGE_WIDTH)),
                            Some(&|_| Message::Pressed("Copy")),
                        ),
                    ),
                    detail::section(t, "Conditions", detail::conditions(t, conditions)),
                ],
            )
        };
        let head = container(tabs).padding(iced::Padding { top: SPACE_3, bottom: 0.0, left: SPACE_4, right: SPACE_4 });
        let meta = detail::meta_line(
            t,
            Some(Icon::Pod),
            "Pod",
            Some("shop".to_string()),
            Some((Status::Ok, "Running".to_string())),
        );
        let width = self.drawer.width_in(PAGE_WIDTH);
        let panel =
            detail::side_panel(t, "web-7d4b9c-x2x9p", meta, width, Message::Pressed("Close"), column![head, content]);
        let page = container(widget::muted(t, "A side panel lies over the right of a page. Drag its edge."))
            .padding(SPACE_5)
            .width(Length::Fill)
            .height(Length::Fill);
        stack![page, drawer::layer(t, &self.drawer, PAGE_WIDTH, Message::Drawer, panel)].into()
    }

    fn badges(&self) -> Element<'_, Message> {
        let t = self.theme();
        // A status is a shaped mark and a word, never a pill.
        let generic = row(Status::ALL.map(|s| plancia_ui::status::status(t, s, s.label()))).spacing(SPACE_4);
        let specific = row![
            plancia_ui::status::status(t, Status::Ok, "Connected"),
            plancia_ui::status::status(t, Status::Progress, "Connecting"),
            plancia_ui::status::status(t, Status::Warning, "OutOfSync"),
            plancia_ui::status::status(t, Status::Error, "CrashLoopBackOff"),
            plancia_ui::status::status(t, Status::Inactive, "Disconnected"),
            widget::chip(t, "current"),
        ]
        .spacing(SPACE_4);
        // The pod honeycomb: a cell for each pod, the OOM-killed one solid.
        let caption = row![
            widget::heading(t, "Pods"),
            iced::widget::Space::new().width(Length::Fill),
            iced::widget::text("41 in 3 namespaces").size(plancia_ui::typography::UI).color(t.color(T::Text)),
        ];
        let opened = match self.comb_opened.and_then(|index| self.comb.mark(index)) {
            Some(mark) => format!("Opened: {}", mark.name),
            None => "Press a cell, or move with the arrow keys and press Enter.".to_string(),
        };
        let comb = column![
            honeycomb::honeycomb(
                t,
                &self.comb,
                self.comb_state,
                true,
                self.comb_state.current.is_some(),
                Message::Comb
            ),
            honeycomb::legend(t, &self.comb, Status::label, (Icon::OomKilled, "OOM")),
            widget::muted(t, opened),
        ]
        .spacing(SPACE_2);
        column![
            widget::card(t, widget::heading(t, "Status vocabulary"), generic),
            widget::card(t, widget::heading(t, "With specific labels"), specific),
            container(widget::card(t, caption, comb)).width(300),
        ]
        .spacing(SPACE_4)
        .into()
    }

    fn buttons(&self) -> Element<'_, Message> {
        let t = self.theme();
        let buttons = row![
            widget::text_button(t, "Primary", Btn::Primary, Some(Message::Pressed("Primary"))),
            widget::text_button(t, "Secondary", Btn::Secondary, Some(Message::Pressed("Secondary"))),
            widget::text_button(t, "Ghost", Btn::Ghost, Some(Message::Pressed("Ghost"))),
            widget::text_button(t, "Danger", Btn::Danger, Some(Message::Pressed("Danger"))),
            widget::text_button(t, "Disabled", Btn::Secondary, None),
            widget::icon_button(t, Icon::Refresh, "Refresh", Some(Message::Pressed("Refresh"))),
        ]
        .spacing(SPACE_2);
        let last = match self.last_pressed {
            Some(name) => format!("Last pressed: {name}"),
            None => "Nothing pressed yet".to_string(),
        };
        widget::card(t, widget::heading(t, "Buttons"), column![buttons, widget::muted(t, last)].spacing(SPACE_3))
    }

    fn banners(&self) -> Element<'_, Message> {
        let t = self.theme();
        let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Pressed("Retry")));
        let banners = column![
            widget::banner(t, Banner::Success, "The kubeconfig was imported.", None),
            widget::banner(t, Banner::Info, "2 kubeconfig files loaded.", None),
            widget::banner(t, Banner::Warning, "~/.kube/broken.yaml was skipped: it is not valid YAML.", None),
            widget::banner(
                t,
                Banner::Error,
                "cannot reach https://lab.example.test:6443: Connection refused",
                Some(retry)
            ),
        ]
        .spacing(SPACE_2);
        // Toasts stack in the corner of the view; a success goes away
        // after five seconds (here: on the next press after that).
        let show = row![
            widget::text_button(t, "Toast: success", Btn::Secondary, Some(Message::Toast(toast::Kind::Success))),
            widget::text_button(t, "Toast: running", Btn::Secondary, Some(Message::Toast(toast::Kind::Running))),
            widget::text_button(t, "Toast: failure", Btn::Secondary, Some(Message::Toast(toast::Kind::Failure))),
        ]
        .spacing(SPACE_2);
        let ask = widget::text_button(t, "Delete 12 pods...", Btn::Secondary, Some(Message::Confirm(true)));
        let page = column![
            banners,
            widget::card(t, widget::heading(t, "Toasts"), show),
            widget::card(t, widget::heading(t, "Confirmation dialog"), ask),
        ]
        .spacing(SPACE_4)
        .height(520);
        let mut layers = vec![
            page.into(),
            toast::stack(t, &self.toasts, Message::DismissToast, Message::HoverToast, Message::DismissToast),
        ];
        if self.confirming {
            let question = confirm::Confirm {
                title: "Delete 12 pods?".into(),
                namespace: Some("shop".into()),
                cluster: "staging".into(),
                sentence: "Their controllers will start new pods in their place.".into(),
                objects: (0..12).map(|i| format!("web-7d4b9c-{i:05}")).collect(),
                action: "Delete 12 pods".into(),
                destructive: true,
            };
            let ring = self.confirm_keyboard.then_some(self.confirm_button);
            layers.push(confirm::confirm(t, &question, ring, Message::Confirm(false), Message::Confirm(false)));
        }
        stack(layers).into()
    }

    fn details(&self) -> Element<'_, Message> {
        let t = self.theme();
        let fields = [
            Field::new("Context", "staging"),
            Field::mono("Server", "https://staging.example.test:6443"),
            Field::mono("Kubernetes version", "v1.34.1"),
            Field::new("Default namespace", "team-a"),
        ];
        let header = row![widget::heading(t, "Connection"), plancia_ui::status::status(t, Status::Ok, "Connected")]
            .spacing(SPACE_3)
            .align_y(iced::Alignment::Center);
        column![widget::label(t, "Key-value grid in a card"), widget::card(t, header, widget::key_value(t, fields))]
            .spacing(SPACE_2)
            .into()
    }
}

#[allow(dead_code)] // The headless tests include this file for `Gallery` only.
fn main() -> iced::Result {
    // The wheel over the YAML scrolls its body, which needs a task.
    let update = |g: &mut Gallery, m: Message| -> Task<Message> {
        let wheel = match &m {
            Message::Yaml(action) => code::scroll_delta(action),
            Message::YamlWheel(pixels) => Some(*pixels),
            _ => None,
        };
        let edits = matches!(m, Message::Editor(_));
        g.update(m);
        match wheel {
            Some(y) => operation::scroll_by(yaml_id(), scrollable::AbsoluteOffset { x: 0.0, y }),
            // The editor scrolls to its caret, or by the wheel.
            None if edits => g.editor.task(g.editor_effect),
            None => Task::none(),
        }
    };
    // The keys of the confirmation dialog, while it is open.
    let keys = |g: &Gallery| {
        if !g.confirming {
            return iced::Subscription::none();
        }
        iced::keyboard::listen().filter_map(|event| {
            use iced::keyboard::Key;
            use iced::keyboard::key::Named;
            let iced::keyboard::Event::KeyPressed { key, .. } = event else { return None };
            let key = match key.as_ref() {
                Key::Named(Named::ArrowLeft) => chrome::DialogKey::Left,
                Key::Named(Named::ArrowRight) => chrome::DialogKey::Right,
                Key::Named(Named::Enter) => chrome::DialogKey::Enter,
                Key::Named(Named::Escape) => chrome::DialogKey::Escape,
                _ => return None,
            };
            Some(Message::ConfirmKey(key))
        })
    };
    let app = iced::application(Gallery::default, update, Gallery::view)
        .subscription(keys)
        .title("Plancia widget gallery")
        .theme(|g: &Gallery| g.theme().iced_theme())
        .default_font(font::UI)
        .window_size((1000.0, 640.0));
    font::files().fold(app, |app, bytes| app.font(bytes)).run()
}
