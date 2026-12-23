//! The dock of a cluster: shells, logs and the files of containers as
//! tabs under the page, the way Lens has them. A tab is opened from the
//! menu of a row or from the side panel and stays, whatever is browsed
//! above it, until it is closed or the cluster is. Closing a shell ends
//! it (a shell on a node also deletes its pod); closing a log stops
//! reading it; closing a files tab stops the copies it runs.

use plancia_core::ObjKey;
use plancia_ui::dock::Mode;

use crate::browser::logs::{self, Logs, Source};
use crate::files::Files;

/// Names a tab of a dock for as long as the dock lives.
pub type DockId = u64;

/// A terminal that runs Plancia itself in a pseudo-terminal: with
/// `--attach` for a shell in a container, with `--run-plan` for an
/// automation.
pub struct Terminal {
    pub term: iced_term::Terminal,
    /// The process ended: the terminal shows its last screen.
    pub ended: bool,
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminal").field("id", &self.term.id).field("ended", &self.ended).finish()
    }
}

impl Terminal {
    /// Start a shell in `container` of `pod` in the cluster of `context`.
    /// `None` when the terminal cannot be started (and in tests, which
    /// start no processes).
    fn open(context: &str, pod: &ObjKey, container: &str) -> Option<Self> {
        let mut args: Vec<String> =
            ["--attach", &pod.name, "--container", container, "--context", context].map(str::to_string).to_vec();
        if let Some(namespace) = &pod.namespace {
            args.extend(["--namespace".to_string(), namespace.clone()]);
        }
        Self::start(args)
    }

    /// Start a shell on `node` of the cluster of `context`: the process
    /// makes the pod it runs through and deletes it when it ends.
    fn open_on_node(context: &str, node: &str) -> Option<Self> {
        Self::start(["--node-shell", node, "--context", context].map(str::to_string).to_vec())
    }

    /// A terminal that runs Plancia itself with these arguments. `None`
    /// when it cannot be started (and in tests, which start no processes).
    pub fn start(args: Vec<String>) -> Option<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        if cfg!(test) {
            return None;
        }
        let program = std::env::current_exe().ok()?.to_string_lossy().into_owned();
        let settings = iced_term::settings::Settings {
            font: iced_term::settings::FontSettings {
                size: plancia_ui::typography::MONO,
                font_type: plancia_ui::font::MONO,
                ..Default::default()
            },
            backend: iced_term::settings::BackendSettings { program, args, env: shell_path(), ..Default::default() },
            ..Default::default()
        };
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(Self { term: iced_term::Terminal::new(id, settings).ok()?, ended: false })
    }
}

/// The `PATH` of the user's shell for the Plancia a terminal runs, which
/// logs in to the cluster again and may start `kubectl` or `helm`: a
/// Plancia started from the desktop has not got it itself.
fn shell_path() -> std::collections::HashMap<String, String> {
    let path = plancia_core::shell_env::path().and_then(|path| path.into_string().ok());
    path.map(|path| ("PATH".to_string(), path)).into_iter().collect()
}

/// A row of the context menu of a shell or of a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCommand {
    /// Put the selected text on the clipboard.
    Copy,
    /// Write what the clipboard holds to the shell.
    Paste,
    /// Select everything the terminal holds, what scrolled away too;
    /// in a log, every line that shows.
    SelectAll,
    /// Empty the screen and what scrolled away; the line of the prompt
    /// stays, as the first line.
    Clear,
}

/// The context menu of a shell or of a log while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct TextMenu {
    /// The tab of the shell or the log.
    pub tab: DockId,
    /// Where it opened, counted from the corner of the terminal or of
    /// the lines of the log.
    pub at: iced::Point,
    /// The row the keyboard is on in the menu.
    pub highlighted: Option<usize>,
}

/// The keys that copy and paste in a shell, as its menu shows them.
pub fn copy_keys() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd+C" } else { "Ctrl+Shift+C" }
}

pub fn paste_keys() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd+V" } else { "Ctrl+Shift+V" }
}

/// The rows of the context menu of a shell, in their fixed order. Copy
/// needs a selection; a shell that ended takes no paste.
pub fn shell_menu_items(selected: bool, running: bool) -> Vec<plancia_ui::menu::MenuItem<TextCommand>> {
    use plancia_ui::Icon;
    use plancia_ui::menu::MenuItem;
    let row = |label: &str, command: TextCommand, enabled: bool| match enabled {
        true => MenuItem::action(label, command),
        false => MenuItem::disabled(label),
    };
    vec![
        row("Copy", TextCommand::Copy, selected).with_icon(Some(Icon::Copy)).with_shortcut(Some(copy_keys())),
        row("Paste", TextCommand::Paste, running)
            .with_icon(Icon::by_name("clipboard-paste"))
            .with_shortcut(Some(paste_keys())),
        MenuItem::action("Select all", TextCommand::SelectAll).with_icon(Icon::by_name("text-select")),
        MenuItem::Separator,
        MenuItem::action("Clear", TextCommand::Clear).with_icon(Icon::by_name("eraser")),
    ]
}

/// The keys that copy what is selected in a log and select all of it,
/// as its menu shows them: those of any text that is only read.
pub use plancia_ui::output::{copy_keys as log_copy_keys, select_keys as log_select_keys};

/// The rows of the context menu of a log, in their fixed order. Copy
/// needs a selection; a log without lines has nothing to select.
pub fn log_menu_items(selected: bool, lines: bool) -> Vec<plancia_ui::menu::MenuItem<TextCommand>> {
    use plancia_ui::Icon;
    use plancia_ui::menu::MenuItem;
    let row = |label: &str, command: TextCommand, enabled: bool| match enabled {
        true => MenuItem::action(label, command),
        false => MenuItem::disabled(label),
    };
    vec![
        row("Copy", TextCommand::Copy, selected).with_icon(Some(Icon::Copy)).with_shortcut(Some(log_copy_keys())),
        row("Select all", TextCommand::SelectAll, lines)
            .with_icon(Icon::by_name("text-select"))
            .with_shortcut(Some(log_select_keys())),
    ]
}

/// What a terminal asks of the app after a row of its menu.
#[derive(Debug, Clone, PartialEq)]
pub enum TermEffect {
    None,
    /// Put this text on the clipboard.
    Copy(String),
    /// Read the clipboard and hand it back with [`Terminal::paste`].
    ReadClipboard,
}

impl Terminal {
    /// The rows of the context menu of this terminal, as they stand now.
    pub fn menu_items(&self) -> Vec<plancia_ui::menu::MenuItem<TextCommand>> {
        shell_menu_items(self.term.has_selection(), !self.ended)
    }

    /// Do what a row of the context menu says.
    pub fn menu_command(&mut self, command: TextCommand) -> TermEffect {
        match command {
            TextCommand::Copy => self.term.selection_text().map_or(TermEffect::None, TermEffect::Copy),
            // The clipboard is the app's to read.
            TextCommand::Paste if !self.ended => TermEffect::ReadClipboard,
            TextCommand::Paste => TermEffect::None,
            TextCommand::SelectAll => {
                self.tell(iced_term::BackendCommand::SelectAll);
                TermEffect::None
            }
            TextCommand::Clear => {
                self.tell(iced_term::BackendCommand::Clear);
                TermEffect::None
            }
        }
    }

    /// Write what the clipboard held to the program, as a paste. Nothing
    /// on the clipboard, or no text: nothing is typed.
    pub fn paste(&mut self, text: Option<String>) {
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            self.tell(iced_term::BackendCommand::Paste(text));
        }
    }

    fn tell(&mut self, command: iced_term::BackendCommand) {
        self.term.handle(iced_term::Command::ProxyToBackend(command));
    }
}

/// What a tab holds.
#[derive(Debug)]
pub enum Content {
    /// The logs of one container, of a pod, or of every pod under a workload.
    Logs(Box<Logs>),
    /// A shell in a container of a pod. Without a terminal it could not
    /// be started.
    Shell { pod: ObjKey, container: String, terminal: Option<Box<Terminal>> },
    /// A shell on a node, through a privileged pod that lives as long as
    /// the shell. Without a terminal it could not be started.
    NodeShell { node: String, terminal: Option<Box<Terminal>> },
    /// The files of a container of a pod.
    Files(Box<Files>),
    /// Create resource: the editor, its templates and what the server
    /// said. The tab is only the place: what it holds is the cluster
    /// tab's `create`, there for as long as this tab is.
    Create,
}

/// The name on the tab of Create resource.
pub const CREATE_TITLE: &str = "Create resource";

#[derive(Debug)]
pub struct Tab {
    pub id: DockId,
    /// The name on the tab: the pod, with the container when the pod has
    /// several; for the logs of a workload, the workload.
    pub title: String,
    pub content: Content,
}

impl Tab {
    pub fn is_shell(&self) -> bool {
        matches!(self.content, Content::Shell { .. } | Content::NodeShell { .. })
    }

    pub fn logs(&self) -> Option<&Logs> {
        match &self.content {
            Content::Logs(logs) => Some(logs),
            _ => None,
        }
    }

    pub fn files(&self) -> Option<&Files> {
        match &self.content {
            Content::Files(files) => Some(files),
            _ => None,
        }
    }

    pub fn terminal(&self) -> Option<&Terminal> {
        match &self.content {
            Content::Shell { terminal, .. } | Content::NodeShell { terminal, .. } => terminal.as_deref(),
            Content::Logs(_) | Content::Files(_) | Content::Create => None,
        }
    }

    pub fn is_create(&self) -> bool {
        matches!(self.content, Content::Create)
    }
}

/// What the user does with the dock.
#[derive(Debug, Clone)]
pub enum Event {
    Select(DockId),
    Close(DockId),
    /// Collapse to the strip, maximise, or back to the open dock.
    Mode(Mode),
    /// The top edge, which resizes the dock.
    Edge(plancia_ui::dock::Event),
    /// The controls and the scrolling of the log of a tab.
    Logs(DockId, logs::Event),
    /// Open the shell of a tab again after it ended.
    Reopen(DockId),
    /// The left button was pressed somewhere in the dock.
    Pressed,
    /// Open the context menu of the shell or the log of a tab at this
    /// point, counted from the corner of its terminal or its lines;
    /// `true` when a key asked for it, which puts the keyboard on the
    /// first row that can be run.
    Menu(DockId, iced::Point, bool),
    /// Close the context menu of a shell or a log.
    CloseMenu,
    /// A key while that menu is open.
    MenuKey(plancia_ui::menu::MenuKey),
    /// A row of that menu was chosen.
    Run(DockId, TextCommand),
    /// The clipboard was read for a paste into the shell of a tab.
    Pasted(DockId, Option<String>),
}

/// What the app has to do after a change to the dock.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    /// Take the log on screen to its end.
    FollowLog,
    /// Give the keyboard to this terminal.
    FocusShell(iced::widget::Id),
    /// Give the keyboard to the editor of Create resource.
    FocusCreate,
    /// Put this text on the clipboard.
    Copy(String),
    /// Scroll the log on screen by this much, sideways and down.
    ScrollLog(f32, f32),
    /// Keep this search of a log in the settings.
    SaveSearch(plancia_core::SavedSearch),
    /// Forget the saved search of this name.
    RemoveSearch(String),
    /// Change the highlights of every log.
    Highlight(logs::HighlightEdit),
    /// Ask where to write the log of this tab, then write it.
    ExportLog(DockId),
    /// Read the clipboard, to paste it into the shell of this tab.
    ReadClipboard(DockId),
}

/// The tabs of one cluster. Its height is the app's, shared by every
/// cluster; whether it is collapsed or maximised is its own.
#[derive(Debug, Default)]
pub struct Dock {
    pub tabs: Vec<Tab>,
    /// The tab on screen; one is, whenever there are tabs.
    pub active: Option<DockId>,
    pub mode: Mode,
    /// The context menu of a shell or a log, while it is open.
    pub menu: Option<TextMenu>,
    next: DockId,
}

/// The name of a tab: the object's, with the container after a slash when
/// the tab is about one container of a pod that has several.
pub fn title(name: &str, container: Option<&str>, containers: usize) -> String {
    match container {
        Some(container) if containers > 1 => format!("{name}/{container}"),
        _ => name.to_string(),
    }
}

impl Dock {
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn tab(&self, id: DockId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn tab_mut(&mut self, id: DockId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|id| self.tab(id))
    }

    /// The content of the active tab shows: there is one and the dock is
    /// not collapsed to its strip.
    pub fn shows_content(&self) -> bool {
        self.mode != Mode::Collapsed && self.active_tab().is_some()
    }

    /// A shell is on screen that has not ended: the keys it takes are
    /// its own.
    pub fn shell_on_screen(&self) -> bool {
        self.active_tab().filter(|_| self.shows_content()).is_some_and(|tab| match &tab.content {
            Content::Shell { terminal, .. } | Content::NodeShell { terminal, .. } => {
                terminal.as_ref().is_none_or(|terminal| !terminal.ended)
            }
            Content::Logs(_) | Content::Files(_) | Content::Create => false,
        })
    }

    fn push(&mut self, title: String, content: Content) -> DockId {
        self.next += 1;
        let id = self.next;
        self.tabs.push(Tab { id, title, content });
        self.show(id);
        id
    }

    /// Bring a tab to the front; a collapsed dock opens for it.
    fn show(&mut self, id: DockId) -> Effect {
        if self.tab(id).is_none() {
            return Effect::None;
        }
        self.menu = None;
        self.active = Some(id);
        if self.mode == Mode::Collapsed {
            self.mode = Mode::Open;
        }
        self.arrive()
    }

    /// What the tab that just came on screen needs: a shell takes the
    /// keyboard, a log that follows goes to its end.
    fn arrive(&self) -> Effect {
        match self.active_tab().filter(|_| self.shows_content()).map(|tab| &tab.content) {
            Some(
                Content::Shell { terminal: Some(terminal), .. } | Content::NodeShell { terminal: Some(terminal), .. },
            ) => Effect::FocusShell(terminal.term.widget_id().clone()),
            Some(Content::Logs(logs)) if logs.follow => Effect::FollowLog,
            Some(Content::Create) => Effect::FocusCreate,
            _ => Effect::None,
        }
    }

    /// The tab of Create resource, if it is open: there is one at most.
    pub fn create_tab(&self) -> Option<DockId> {
        self.tabs.iter().find(|tab| tab.is_create()).map(|tab| tab.id)
    }

    /// Open the tab of Create resource and show it, or show the one
    /// that is open.
    pub fn open_create(&mut self) -> Effect {
        match self.create_tab() {
            Some(id) => self.show(id),
            None => {
                self.push(CREATE_TITLE.to_string(), Content::Create);
                self.arrive()
            }
        }
    }

    /// Open the logs of `sources` in a tab called `title` and show it. A
    /// tab that already reads the same containers is shown instead of a
    /// second one.
    pub fn open_logs(&mut self, title: String, sources: Vec<Source>) -> Effect {
        let logs = Logs::new(sources);
        let open = self.tabs.iter().find(|tab| tab.logs().is_some_and(|other| other.sources == logs.sources));
        match open.map(|tab| tab.id) {
            Some(id) => self.show(id),
            None => {
                self.push(title, Content::Logs(Box::new(logs)));
                self.arrive()
            }
        }
    }

    /// Open a shell in `container` of `pod` in a new tab called `title`
    /// and show it. Every call is a shell of its own.
    pub fn open_shell(&mut self, context: &str, title: String, pod: ObjKey, container: String) -> Effect {
        let terminal = Terminal::open(context, &pod, &container).map(Box::new);
        self.push(title, Content::Shell { pod, container, terminal });
        self.arrive()
    }

    /// Open a shell on `node` in a new tab and show it. Every call is a
    /// shell, and a pod, of its own.
    pub fn open_node_shell(&mut self, context: &str, node: String) -> Effect {
        let terminal = Terminal::open_on_node(context, &node).map(Box::new);
        // The name on the tab says whose shell it is.
        self.push(format!("{node} (root)"), Content::NodeShell { node, terminal });
        self.arrive()
    }

    /// Open the files of a container in a tab called `title` and show
    /// it; `None` when a tab already shows them, which comes to the
    /// front instead. The new tab's id comes back with what it asks for
    /// first.
    pub fn open_files(
        &mut self,
        title: String,
        place: plancia_core::files::Place,
    ) -> Option<(DockId, Vec<crate::files::Effect>)> {
        let open = self.tabs.iter().find(|tab| tab.files().is_some_and(|files| files.place == place));
        if let Some(id) = open.map(|tab| tab.id) {
            self.show(id);
            return None;
        }
        let (files, effects) = Files::open(place);
        Some((self.push(title, Content::Files(Box::new(files))), effects))
    }

    /// The files of a tab, to change them.
    pub fn files_mut(&mut self, id: DockId) -> Option<&mut Files> {
        match self.tab_mut(id).map(|tab| &mut tab.content) {
            Some(Content::Files(files)) => Some(files),
            _ => None,
        }
    }

    /// Close a tab: its shell ends, its log is no longer read. The tab
    /// that takes its place comes on screen, else the one before it; with
    /// the last tab the dock goes.
    pub fn close(&mut self, id: DockId) -> Effect {
        let Some(at) = self.tabs.iter().position(|tab| tab.id == id) else { return Effect::None };
        self.menu = None;
        self.tabs.remove(at);
        if self.tabs.is_empty() {
            self.active = None;
            self.mode = Mode::Open;
            return Effect::None;
        }
        if self.active != Some(id) {
            return Effect::None;
        }
        self.active = self.tabs.get(at).or(self.tabs.last()).map(|tab| tab.id);
        self.arrive()
    }

    /// Close the tab on screen.
    pub fn close_active(&mut self) -> Effect {
        match self.active {
            Some(id) => self.close(id),
            None => Effect::None,
        }
    }

    /// Go to the next tab, or the one before; round at the ends.
    pub fn step(&mut self, forward: bool) -> Effect {
        let count = self.tabs.len();
        let Some(at) = self.tabs.iter().position(|tab| Some(tab.id) == self.active) else { return Effect::None };
        let next = if forward { (at + 1) % count } else { (at + count - 1) % count };
        let id = self.tabs[next].id;
        self.show(id)
    }

    /// Apply what the user did, except to the top edge, which is the
    /// app's. `context` is the cluster's, for a shell that is opened again.
    pub fn update(&mut self, event: Event, context: &str) -> Effect {
        // The menu of a shell closes on anything else that is done in
        // the dock. (The edge also reports the pointer passing over it,
        // and a press is heard before the row of the menu it is on runs;
        // the layer of the menu closes it on a press anywhere else.)
        if !matches!(event, Event::Menu(..) | Event::MenuKey(_) | Event::Edge(_) | Event::Pressed) {
            self.menu = None;
        }
        match event {
            Event::Menu(id, at, by_key) => {
                let has_menu = |tab: &Tab| tab.is_shell() || tab.logs().is_some();
                if self.active == Some(id) && self.shows_content() && self.tab(id).is_some_and(has_menu) {
                    self.menu = Some(TextMenu { tab: id, at, highlighted: None });
                    // A key puts the keyboard on the first row that runs.
                    if by_key {
                        let first = self.menu_items().iter().position(|item| item.is_enabled());
                        if let Some(menu) = &mut self.menu {
                            menu.highlighted = first;
                        }
                    }
                }
                Effect::None
            }
            Event::CloseMenu => Effect::None,
            Event::MenuKey(key) => {
                use plancia_ui::menu::{MenuOutcome, handle_key};
                let Some((id, mut highlighted)) = self.menu.as_ref().map(|menu| (menu.tab, menu.highlighted)) else {
                    return Effect::None;
                };
                let outcome = handle_key(&mut highlighted, &self.menu_items(), key);
                if let Some(menu) = &mut self.menu {
                    menu.highlighted = highlighted;
                }
                match outcome {
                    MenuOutcome::Moved => Effect::None,
                    MenuOutcome::Close => {
                        self.menu = None;
                        Effect::None
                    }
                    MenuOutcome::Run(command) => {
                        self.menu = None;
                        self.run(id, command)
                    }
                }
            }
            Event::Run(id, command) => self.run(id, command),
            Event::Pasted(id, text) => {
                if let Some(terminal) = self.terminal_mut(id) {
                    terminal.paste(text);
                }
                Effect::None
            }
            Event::Select(id) => self.show(id),
            Event::Close(id) => self.close(id),
            Event::Mode(mode) => {
                self.mode = mode;
                self.arrive()
            }
            Event::Edge(_) | Event::Pressed => Effect::None,
            Event::Logs(id, event) => {
                let on_screen = self.active == Some(id) && self.shows_content();
                let Some(Content::Logs(logs)) = self.tab_mut(id).map(|tab| &mut tab.content) else {
                    return Effect::None;
                };
                match event {
                    logs::Event::Copy => return Effect::Copy(logs.text()),
                    logs::Event::AutoScroll => {
                        return match logs.auto_scroll().filter(|_| on_screen) {
                            Some((across, down)) => Effect::ScrollLog(across, down),
                            None => Effect::None,
                        };
                    }
                    logs::Event::CopySelection => {
                        return logs.selected_text().map_or(Effect::None, Effect::Copy);
                    }
                    // The saved searches and the highlights are the
                    // app's, in its settings; so is writing a file.
                    logs::Event::SaveSearch => {
                        return match logs.search_to_save() {
                            Some(search) => {
                                logs.search_name.clear();
                                Effect::SaveSearch(search)
                            }
                            None => Effect::None,
                        };
                    }
                    logs::Event::RemoveSearch(name) => return Effect::RemoveSearch(name),
                    logs::Event::Highlight(edit) => return Effect::Highlight(edit),
                    logs::Event::Export => return Effect::ExportLog(id),
                    _ => {}
                }
                if logs.update(event) && on_screen { Effect::FollowLog } else { Effect::None }
            }
            Event::Reopen(id) => {
                match self.tab_mut(id).map(|tab| &mut tab.content) {
                    Some(Content::Shell { pod, container, terminal }) => {
                        *terminal = Terminal::open(context, pod, container).map(Box::new);
                    }
                    // A new pod: the one of the shell that ended is gone.
                    Some(Content::NodeShell { node, terminal }) => {
                        *terminal = Terminal::open_on_node(context, node).map(Box::new);
                    }
                    _ => {}
                }
                self.show(id)
            }
        }
    }

    /// Lines arrived from the log streams of a tab, of this generation.
    pub fn log_items(&mut self, id: DockId, generation: u64, items: Vec<logs::Item>) -> Effect {
        let on_screen = self.active == Some(id) && self.shows_content();
        let Some(Content::Logs(logs)) = self.tab_mut(id).map(|tab| &mut tab.content) else { return Effect::None };
        if logs.generation != generation {
            return Effect::None;
        }
        logs.receive(items);
        // While text is being selected the view stays under the pointer.
        if logs.follow && on_screen && !logs.dragging { Effect::FollowLog } else { Effect::None }
    }

    /// The connection is opened again: every log starts over, so that the
    /// lines the new streams begin with are not there twice.
    pub fn reconnect(&mut self) {
        for tab in &mut self.tabs {
            if let Content::Logs(logs) = &mut tab.content {
                logs.restart();
            }
        }
    }

    /// The rows of the context menu of the shell or the log it is open on.
    pub fn menu_items(&self) -> Vec<plancia_ui::menu::MenuItem<TextCommand>> {
        let tab = self.menu.as_ref().and_then(|menu| self.tab(menu.tab));
        if let Some(logs) = tab.and_then(Tab::logs) {
            return log_menu_items(logs.selected_text().is_some(), logs.len() > 0);
        }
        // A shell that could not be started has the rows, with nothing
        // to copy and nothing to paste into.
        tab.and_then(Tab::terminal).map_or_else(|| shell_menu_items(false, false), Terminal::menu_items)
    }

    /// Do what a row of the context menu of a shell or a log says.
    fn run(&mut self, id: DockId, command: TextCommand) -> Effect {
        // A log: the same as its keys do. It takes no paste and is not
        // cleared.
        if let Some(Content::Logs(logs)) = self.tab_mut(id).map(|tab| &mut tab.content) {
            return match command {
                TextCommand::Copy => logs.selected_text().map_or(Effect::None, Effect::Copy),
                TextCommand::SelectAll => {
                    logs.update(logs::Event::SelectAll);
                    Effect::None
                }
                TextCommand::Paste | TextCommand::Clear => Effect::None,
            };
        }
        match self.terminal_mut(id).map(|terminal| terminal.menu_command(command)) {
            Some(TermEffect::Copy(text)) => Effect::Copy(text),
            Some(TermEffect::ReadClipboard) => Effect::ReadClipboard(id),
            Some(TermEffect::None) | None => Effect::None,
        }
    }

    /// The terminal of the shell of a tab, to tell it something.
    fn terminal_mut(&mut self, id: DockId) -> Option<&mut Terminal> {
        match self.tab_mut(id).map(|tab| &mut tab.content) {
            Some(Content::Shell { terminal, .. } | Content::NodeShell { terminal, .. }) => terminal.as_deref_mut(),
            _ => None,
        }
    }

    /// The tab of the shell that runs in the terminal of this id.
    pub fn shell_of(&self, terminal: u64) -> Option<DockId> {
        self.tabs.iter().find(|tab| tab.terminal().is_some_and(|open| open.term.id == terminal)).map(|tab| tab.id)
    }

    /// The terminals of the shells, which must be listened to while they run.
    pub fn terminals(&self) -> impl Iterator<Item = &Terminal> {
        self.tabs.iter().filter_map(Tab::terminal)
    }

    /// Something happened in the terminal of a shell: a key, output, a
    /// resize, the end of the shell.
    pub fn terminal_event(&mut self, event: iced_term::Event) {
        let (id, command) = match event {
            iced_term::Event::BackendCall(id, command) => (id, command),
            // The right button: the app opens the menu (`shell_of`).
            iced_term::Event::ContextMenu(..) => return,
        };
        let terminal = self.tabs.iter_mut().find_map(|tab| match &mut tab.content {
            Content::Shell { terminal: Some(terminal), .. } | Content::NodeShell { terminal: Some(terminal), .. }
                if terminal.term.id == id =>
            {
                Some(terminal)
            }
            _ => None,
        });
        let Some(terminal) = terminal else { return };
        if terminal.term.handle(iced_term::Command::ProxyToBackend(command)) == iced_term::actions::Action::Shutdown {
            terminal.ended = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(pod: &str, container: &str) -> Source {
        Source { pod: ObjKey::new(Some("shop"), pod), container: container.into() }
    }

    fn titles(dock: &Dock) -> Vec<&str> {
        dock.tabs.iter().map(|tab| tab.title.as_str()).collect()
    }

    fn active(dock: &Dock) -> &str {
        dock.active_tab().map_or("", |tab| tab.title.as_str())
    }

    #[test]
    fn a_tab_is_named_after_the_pod_and_the_container_when_there_are_several() {
        assert_eq!(title("web-a", None, 2), "web-a");
        assert_eq!(title("web-a", Some("main"), 1), "web-a");
        assert_eq!(title("web-a", Some("proxy"), 2), "web-a/proxy");
    }

    #[test]
    fn tabs_open_come_to_the_front_and_close() {
        let mut dock = Dock::default();
        assert!(dock.is_empty() && !dock.shows_content());
        // A log that follows goes to its end as it comes on screen.
        assert_eq!(dock.open_logs("web-a".into(), vec![source("web-a", "main")]), Effect::FollowLog);
        dock.open_shell("dev", "web-a".into(), ObjKey::new(Some("shop"), "web-a"), "main".into());
        dock.open_logs("web".into(), vec![source("web-a", "main"), source("web-b", "main")]);
        assert_eq!(titles(&dock), ["web-a", "web-a", "web"]);
        assert_eq!(active(&dock), "web");

        // The same containers again: the tab that reads them, not another.
        dock.open_logs("web-a".into(), vec![source("web-a", "main")]);
        assert_eq!((dock.tabs.len(), dock.active), (3, Some(1)));
        // A second shell in the same container is a shell of its own.
        dock.open_shell("dev", "web-a".into(), ObjKey::new(Some("shop"), "web-a"), "main".into());
        assert_eq!((dock.tabs.len(), dock.active), (4, Some(4)));
        assert!(dock.active_tab().unwrap().is_shell());

        // Next and previous go round.
        dock.step(true);
        assert_eq!(dock.active, Some(1));
        dock.step(false);
        assert_eq!(dock.active, Some(4));
        dock.step(false);
        assert_eq!(dock.active, Some(3));

        // Closing a tab in the background leaves the one on screen.
        dock.close(1);
        assert_eq!((dock.tabs.len(), dock.active), (3, Some(3)));
        // Closing the one on screen shows the tab that takes its place,
        // else the one before.
        dock.close(3);
        assert_eq!(dock.active, Some(4));
        dock.close_active();
        assert_eq!(dock.active, Some(2));
        // With the last tab the dock goes.
        dock.mode = Mode::Maximised;
        dock.close_active();
        assert!(dock.is_empty() && dock.active.is_none());
        assert_eq!(dock.mode, Mode::Open, "the next tab opens a dock of the usual size");
        assert_eq!(dock.close_active(), Effect::None);
    }

    #[test]
    fn a_collapsed_dock_opens_for_a_tab_and_logs_follow_only_on_screen() {
        let mut dock = Dock::default();
        dock.open_logs("web-a".into(), vec![source("web-a", "main")]);
        dock.open_logs("web-b".into(), vec![source("web-b", "main")]);
        let line = |text: &str| logs::Item::Line(0, plancia_core::LogLine { time: String::new(), text: text.into() });

        // Lines for the tab on screen take the view to the end; lines for
        // a tab in the background are kept without moving anything.
        assert_eq!(dock.log_items(2, 0, vec![line("b1")]), Effect::FollowLog);
        assert_eq!(dock.log_items(1, 0, vec![line("a1"), line("a2")]), Effect::None);
        assert_eq!(dock.tab(1).unwrap().logs().unwrap().total(), 2);
        // Lines of an earlier generation are dropped.
        assert_eq!(dock.log_items(2, 7, vec![line("stale")]), Effect::None);
        assert_eq!(dock.tab(2).unwrap().logs().unwrap().total(), 1);

        dock.update(Event::Mode(Mode::Collapsed), "dev");
        assert!(!dock.shows_content());
        assert_eq!(dock.log_items(2, 0, vec![line("b2")]), Effect::None, "nothing to scroll while collapsed");
        // Choosing a tab opens the dock again, and so does a new tab.
        assert_eq!(dock.update(Event::Select(1), "dev"), Effect::FollowLog);
        assert_eq!((dock.mode, dock.active), (Mode::Open, Some(1)));
        dock.update(Event::Mode(Mode::Collapsed), "dev");
        dock.open_logs("web-c".into(), vec![source("web-c", "main")]);
        assert_eq!(dock.mode, Mode::Open);
        // A maximised dock stays so when another tab is chosen.
        dock.update(Event::Mode(Mode::Maximised), "dev");
        dock.update(Event::Select(2), "dev");
        assert_eq!(dock.mode, Mode::Maximised);

        // The controls of a log act on its tab; copying takes its lines.
        dock.update(Event::Logs(1, logs::Event::Search("a2".into())), "dev");
        assert_eq!(dock.tab(1).unwrap().logs().unwrap().len(), 1);
        assert_eq!(dock.update(Event::Logs(1, logs::Event::Copy), "dev"), Effect::Copy("a2\n".into()));

        // Selected text is copied as it is; lines that arrive while the
        // button is down do not move the view from under the pointer.
        use plancia_ui::log::{Pick, PickKind};
        let pick = |line, offset, kind| Event::Logs(2, logs::Event::Pick(Pick { line, offset, kind }));
        dock.update(Event::Mode(Mode::Open), "dev");
        dock.update(Event::Select(2), "dev");
        assert_eq!(dock.update(Event::Logs(2, logs::Event::CopySelection), "dev"), Effect::None, "nothing selected");
        dock.update(pick(0, 1, PickKind::Press), "dev");
        dock.update(pick(1, 1, PickKind::Extend), "dev");
        assert_eq!(dock.log_items(2, 0, vec![line("b3")]), Effect::None, "selecting: the view stays");
        dock.update(Event::Logs(2, logs::Event::Release), "dev");
        assert_eq!(dock.update(Event::Logs(2, logs::Event::CopySelection), "dev"), Effect::Copy("1\nb".into()));
        assert_eq!(dock.log_items(2, 0, vec![line("b4")]), Effect::FollowLog, "released: it follows again");
        assert_eq!(dock.update(Event::Logs(2, logs::Event::CopySelection), "dev"), Effect::Copy("1\nb".into()));

        // With the button down at an edge of the view, every tick of the
        // timer scrolls the log on screen, for as long as the pointer is
        // held there; the release ends it.
        let log = |event| Event::Logs(2, event);
        assert_eq!(dock.update(log(logs::Event::Edge((3, 0))), "dev"), Effect::None);
        assert_eq!(dock.update(log(logs::Event::AutoScroll), "dev"), Effect::None, "no button is down");
        dock.update(pick(0, 0, PickKind::Press), "dev");
        dock.update(log(logs::Event::Edge((3, 0))), "dev");
        for _ in 0..3 {
            assert_eq!(dock.update(log(logs::Event::AutoScroll), "dev"), Effect::ScrollLog(18.0, 0.0));
        }
        dock.update(log(logs::Event::Edge((-2, 1))), "dev");
        assert_eq!(dock.update(log(logs::Event::AutoScroll), "dev"), Effect::ScrollLog(-12.0, 6.0));
        // The view tells how far it is scrolled, sideways too.
        let scrolled = plancia_ui::log::Scrolled { offset: 36.0, sideways: 720.0, viewport: 200.0, at_end: false };
        dock.update(log(logs::Event::Scrolled(scrolled)), "dev");
        dock.update(pick(1, 2, PickKind::Extend), "dev");
        let front = dock.tab(2).unwrap().logs().unwrap();
        assert_eq!((front.sideways, front.reach()), (720.0, Some((1, 2))));
        // Back inside the view it stops; so it does when the button is let go.
        dock.update(log(logs::Event::Edge((0, 0))), "dev");
        assert_eq!(dock.update(log(logs::Event::AutoScroll), "dev"), Effect::None);
        dock.update(log(logs::Event::Edge((0, -4))), "dev");
        assert_eq!(dock.update(log(logs::Event::AutoScroll), "dev"), Effect::ScrollLog(0.0, -24.0));
        dock.update(log(logs::Event::Release), "dev");
        assert_eq!(
            dock.update(log(logs::Event::AutoScroll), "dev"),
            Effect::None,
            "released: the timer has nothing to do"
        );
        assert_eq!(dock.tab(2).unwrap().logs().unwrap().auto_scroll(), None);
        // The selection made across the scroll is copied as it was made.
        assert_eq!(dock.update(log(logs::Event::CopySelection), "dev"), Effect::Copy("b1\nb2".into()));
        // A log in the background does not scroll the one on screen.
        dock.update(Event::Logs(1, logs::Event::Pick(Pick { line: 0, offset: 0, kind: PickKind::Press })), "dev");
        dock.update(Event::Logs(1, logs::Event::Edge((1, 1))), "dev");
        assert_eq!(dock.update(Event::Logs(1, logs::Event::AutoScroll), "dev"), Effect::None);

        // Saved searches, highlights and writing a file are the app's:
        // the dock hands them on.
        let log = |event| Event::Logs(2, event);
        assert_eq!(dock.update(log(logs::Event::SaveSearch), "dev"), Effect::None, "nothing is looked for");
        dock.update(log(logs::Event::Search("b1".into())), "dev");
        dock.update(log(logs::Event::SearchName("First".into())), "dev");
        let search = plancia_core::SavedSearch { name: "First".into(), text: "b1".into(), filters: vec![] };
        assert_eq!(dock.update(log(logs::Event::SaveSearch), "dev"), Effect::SaveSearch(search));
        assert_eq!(dock.tab(2).unwrap().logs().unwrap().search_name, "", "the name is taken");
        assert_eq!(
            dock.update(log(logs::Event::RemoveSearch("First".into())), "dev"),
            Effect::RemoveSearch("First".into())
        );
        let edit = logs::HighlightEdit::Pattern(0, "error".into());
        assert_eq!(dock.update(log(logs::Event::Highlight(edit.clone())), "dev"), Effect::Highlight(edit));
        assert_eq!(dock.update(log(logs::Event::Export), "dev"), Effect::ExportLog(2));
        assert_eq!(dock.update(Event::Logs(9, logs::Event::Export), "dev"), Effect::None, "no such tab");
        // A new range reads the log again and goes to its end.
        let range = logs::Event::Range(plancia_core::LogRange::Last(300));
        assert_eq!(dock.update(log(range), "dev"), Effect::FollowLog);
        assert_eq!(dock.tab(2).unwrap().logs().unwrap().generation, 1);

        // After a reconnect every log starts over.
        dock.reconnect();
        let (first, second) = (dock.tab(1).unwrap().logs().unwrap(), dock.tab(2).unwrap().logs().unwrap());
        assert_eq!((first.total(), first.generation, second.generation), (0, 1, 2));
    }
}
