//! Application state and update loop.
//!
//! The shell owns the cluster catalog and the open tabs. Everything that
//! touches a file or a cluster runs as an iced [`Task`] on the tokio
//! runtime and comes back as a [`Message`]; `update` itself never waits.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::task::Handle;
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{Id, operation};
use iced::{Subscription, Task, window};
use plancia_core::{
    ApiCatalog, Catalog, ClusterSession, ConnectOptions, ConnectionState, DynamicObject, NamespaceInfo, ObjKey,
    PrinterColumn, ResourceKind, ResourceStore, SessionError, Settings, StoreOptions, Update, WatchStatus, object,
};
use plancia_ui::space::{BORDER_WIDTH, TITLE_BAR};
use plancia_ui::{Theme, ThemeKind, drawer, picker};

use crate::browser::{Action, Api, Browser, DetailTab, Effect};
use crate::section::Section;
use crate::{devtools, trace};

/// Identifies an open cluster tab for as long as it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(u64);

#[cfg(any(test, feature = "screenshot"))]
impl TabId {
    #[cfg(feature = "screenshot")]
    pub fn raw(self) -> u64 {
        self.0
    }

    pub fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

/// What the window shows under the tab strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Active {
    Catalog,
    /// Every open cluster side by side.
    Fleet,
    Cluster(TabId),
}

/// Light, dark, or whatever the desktop uses. Kept in the settings file.
pub use plancia_core::ThemeChoice as Appearance;

/// A dialog over the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    Settings,
    About,
}

/// What the title bar and the window edges ask of the window.
#[derive(Debug, Clone, Copy)]
pub enum WindowCmd {
    Drag,
    Minimize,
    ToggleMaximize,
    Resize(window::Direction),
    Close,
}

/// Where the project lives; shown in the About dialog.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The id of the scrolling body of the YAML view in the detail drawer.
pub fn yaml_id() -> Id {
    Id::new("detail-yaml")
}

/// The id of the scrolling body of the resource table.
pub fn table_id() -> Id {
    Id::new("resource-table")
}

/// The namespaces of an open cluster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Namespaces {
    /// Not asked yet: the session is not open.
    NotLoaded,
    Loading,
    Loaded(Vec<NamespaceInfo>),
    Failed(String),
}

/// Whether a cluster has a Prometheus to ask for history.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Prometheus {
    /// Not looked for yet: the cluster is not connected.
    #[default]
    Unknown,
    Looking,
    /// The user said not to use one.
    Off,
    /// The cluster has none that Plancia can find.
    Missing,
    Found(plancia_core::prometheus::Source),
    /// It could not be looked for, or what the user wrote is no address.
    Failed(String),
}

impl Prometheus {
    pub fn source(&self) -> Option<&plancia_core::prometheus::Source> {
        match self {
            Prometheus::Found(source) => Some(source),
            _ => None,
        }
    }
}

/// How often the cluster page asks Prometheus again, in seconds.
const HISTORY_EVERY: i64 = 300;

/// One open cluster. Dropping it drops the session and aborts anything
/// still in flight for it.
#[derive(Debug)]
pub struct ClusterTab {
    pub id: TabId,
    pub context: String,
    pub section: Section,
    pub state: ConnectionState,
    pub session: Option<ClusterSession>,
    pub namespaces: Namespaces,
    /// The kinds, the list on screen and the selected object.
    pub browser: Browser,
    /// What the cluster page watches and shows, while it is on screen.
    pub overview: Option<crate::overview::Overview>,
    /// The releases of the Helm section, while it is on screen.
    pub helm: Option<crate::helm::Helm>,
    /// The Applications of the Argo CD section, while it is on screen.
    pub argo: Option<crate::argo::Argo>,
    /// The automations of the cluster and their runs, for as long as the
    /// tab is open.
    pub automations: crate::automations::Automations,
    /// The shells and logs open under the page, for as long as the tab is
    /// open.
    pub dock: crate::dock::Dock,
    /// The port-forwards of the cluster, saved and running, for as long
    /// as the tab is open. They stop when it is disconnected or closed.
    pub forwards: crate::forwards::Forwards,
    /// The objects pinned in the cluster and how each stands, for as
    /// long as the tab is open.
    pub pins: crate::pins::Pins,
    /// The dialog of a saved view that is open: its name, or whether to
    /// delete it.
    pub view_ask: Option<crate::views::Ask>,
    /// The Access view: who is asked about and what was read for it, for
    /// as long as the tab is open and connected.
    pub access: crate::access::Access,
    /// The dialog that creates resources from a template or a file,
    /// while it is open.
    pub create: Option<crate::create::Create>,
    /// What was asked for while the values of a Secret were being edited
    /// with unsaved changes: it goes ahead if they are discarded.
    after_discard: Option<Box<Message>>,
    /// The paths of the Traffic paths view, while it is on screen.
    pub traffic: Option<crate::traffic::Traffic>,
    /// Where the cluster's Prometheus is, once that is known.
    pub prometheus: Prometheus,
    /// What every change to the cluster asks first: shut while the
    /// cluster is read-only. The session and the automations hold clones.
    pub gate: plancia_core::Gate,
    /// What is typed into the name field of a question of a protected
    /// cluster. Empty again whenever no such question is on screen.
    pub typed: String,
    /// Whether that field was on screen after the last message: when it
    /// comes, it is given the keyboard.
    naming: bool,
    /// When the cluster page last asked Prometheus for its history.
    history_asked: i64,
    /// Counts connection attempts and namespace requests; a result carrying
    /// an older number is stale and ignored.
    request: u64,
    /// The running connect or namespace request; aborts when dropped.
    in_flight: Option<Handle>,
    /// Counts connection attempts; what a resource request or the store
    /// of an earlier connection sends is ignored.
    connection: u64,
    /// The running API discovery; aborts when dropped.
    discovery: Option<Handle>,
}

impl ClusterTab {
    /// The name the question on screen wants typed before it goes ahead:
    /// the cluster's, when it is protected and one of its pages asks
    /// about something destructive.
    pub fn name_wanted(&self) -> Option<&str> {
        let guarded = self.browser.guarded()
            || self.helm.as_ref().is_some_and(crate::helm::Helm::guarded)
            || self.argo.as_ref().is_some_and(crate::argo::Argo::guarded)
            || self.create.as_ref().is_some_and(crate::create::Create::guarded);
        self.browser.protect.name.as_deref().filter(|_| guarded)
    }

    /// Whether the name wanted is not typed yet: the question cannot be
    /// confirmed.
    pub fn name_missing(&self) -> bool {
        self.name_wanted().is_some_and(|name| !plancia_ui::confirm::is_named(name, &self.typed))
    }
}

/// How careful the pages of a cluster are, from the settings.
fn protection(catalog: &Catalog, settings: &Settings, context: &str) -> crate::protect::Protection {
    let Some(entry) = catalog.get(context) else { return Default::default() };
    let name = settings.cluster_name(&entry.source, context).unwrap_or(context);
    crate::protect::Protection {
        name: settings.is_protected(&entry.source, context).then(|| name.to_string()),
        read_only: settings.is_read_only(&entry.source, context),
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    CatalogLoaded(Catalog),
    ReloadCatalog,
    /// Open a tab for this context, or focus the one already open.
    Open(String),
    ShowCatalog,
    SelectTab(TabId),
    CloseTab(TabId),
    SelectSection(TabId, Section),
    /// Connect again after a failure.
    Reconnect(TabId),
    RefreshNamespaces(TabId),
    Connected(TabId, u64, Result<ClusterSession, SessionError>),
    NamespacesLoaded(TabId, u64, Result<Vec<NamespaceInfo>, SessionError>),
    /// What the cluster serves, for the connection with this number.
    ApiLoaded(TabId, u64, Result<ApiCatalog, SessionError>),
    /// Go to a section and show the list of one of its kinds.
    OpenKind(TabId, Section, ResourceKind),
    /// Open or close a group of the sidebar.
    ToggleGroup(Section),
    /// The printer columns of a custom kind, or why they could not be read.
    ColumnsLoaded(TabId, u64, ResourceKind, Result<Vec<PrinterColumn>, SessionError>),
    /// A batch of changes from the tab's resource store.
    Resources(TabId, u64, Arc<Vec<Update>>),
    /// The namespace picker, the detail drawer and its text, copying.
    Browse(TabId, Action),
    /// The name of a protected cluster, as typed so far into the
    /// question on screen.
    TypeName(TabId, String),
    SetFilter(TabId, String),
    /// A column header of the list was pressed.
    SortBy(TabId, usize),
    /// A row of the list was pressed, by display position.
    SelectRow(TabId, usize),
    CloseDetail(TabId),
    ShowDetailTab(TabId, DetailTab),
    /// The whole object the detail panel asked for.
    Fetched(TabId, u64, ResourceKind, ObjKey, Result<Arc<DynamicObject>, SessionError>),
    /// The whole object the YAML editor asked for.
    EditLoaded(TabId, u64, ResourceKind, ObjKey, Result<Arc<DynamicObject>, SessionError>),
    /// The fields of the kind of the object the YAML editor is on, or
    /// `None` when the cluster does not say them.
    SchemaLoaded(TabId, u64, ResourceKind, ObjKey, Option<Arc<plancia_core::Schema>>),
    /// What the server said to edited YAML: a dry run (`true`) or an apply.
    Applied(TabId, u64, ResourceKind, ObjKey, bool, Result<Arc<DynamicObject>, SessionError>),
    /// The Secret in the side panel, read whole to edit its values.
    SecretLoaded(TabId, u64, ResourceKind, ObjKey, Result<Arc<DynamicObject>, SessionError>),
    /// What the server said to the edited values of a Secret.
    SecretSaved(TabId, u64, ResourceKind, ObjKey, Result<Arc<DynamicObject>, SessionError>),
    /// Open the dialog that creates resources, for the cluster on screen.
    OpenCreate,
    /// Something done in that dialog, or what came back for it.
    Create(TabId, crate::create::Event),
    /// A file was dropped on the window.
    FileDropped(PathBuf),
    /// Lines from the log streams of a tab of the dock, of this generation.
    LogItems(TabId, u64, crate::dock::DockId, u64, Vec<crate::browser::logs::Item>),
    /// The dock of a cluster: its tabs, its edge, the logs in it.
    Dock(TabId, crate::dock::Event),
    /// The files of a container in a tab of the dock: what the user did
    /// there, and what the cluster and the file dialogs answered.
    Files(TabId, crate::dock::DockId, crate::files::Event),
    /// The file dialog for the log of a tab of the dock closed, with the
    /// file to write or nothing.
    LogExportPicked(TabId, crate::dock::DockId, Option<PathBuf>),
    /// A log was written to a file: how many lines and where, or why not.
    LogExported(Result<(usize, PathBuf), String>),
    /// Something the user did in the Helm section, or a `helm` command
    /// that ended.
    Helm(TabId, crate::helm::Event),
    /// Something the user did in the Argo CD section, or a patch that
    /// was sent.
    Argo(TabId, crate::argo::Event),
    /// Something the user did in the Automations section, or with an
    /// automation in the menu of a list.
    Automations(TabId, crate::automations::Event),
    /// The Services were searched for Prometheus.
    PrometheusFound(TabId, u64, Result<Option<plancia_core::prometheus::Source>, String>),
    /// How far back the charts of Prometheus go was chosen.
    UsageRange(plancia_core::prometheus::Range),
    /// A history arrived from Prometheus: the cluster's (`None`) or
    /// that of the object in the side panel.
    UsageLoaded(TabId, u64, Option<(ResourceKind, ObjKey)>, Result<plancia_core::prometheus::Usage, String>),
    /// The list of Applications scrolled to this offset.
    ArgoScrolled(TabId, f32),
    /// The list of releases scrolled to this offset.
    HelmScrolled(TabId, f32),
    /// Time to read metrics-server and the readiness checks again.
    Poll(TabId),
    /// What they said.
    Polled(TabId, u64, crate::overview::Reading),
    /// The fleet page: showing it, its readings of metrics-server, and
    /// going from it to a view of a cluster.
    Fleet(crate::fleet::Event),
    /// Rank the top consumers of the cluster page by memory, or by CPU.
    RankByMemory(TabId, bool),
    /// Go to the list of a kind and show this object in it.
    Reveal(TabId, String, String, ObjKey),
    /// Go to the list of a kind, select this object in it and open the
    /// side panel on it: what a line of the Related section does.
    OpenObject(TabId, String, String, ObjKey),
    /// Something happened in the pod honeycomb of the cluster page or of
    /// the node in the side panel.
    Comb(TabId, plancia_ui::honeycomb::Event),
    /// Something happened in the terminal of a tab's Shell tab.
    Term(TabId, iced_term::Event),
    /// Something the user did with a port-forward, or one that started,
    /// could not, or changed.
    Forwards(TabId, crate::forwards::Event),
    /// The saved views of a cluster: the menu of the view header, the
    /// dialogs, and applying one.
    Views(TabId, crate::views::Event),
    /// The pinned objects of a cluster.
    Pins(TabId, crate::pins::Event),
    /// Something the user did in the Access view, or what the cluster
    /// answered to it.
    Access(TabId, crate::access::Event),
    /// Something the user did in the Traffic paths view.
    Traffic(TabId, crate::traffic::Event),
    /// The events about the object in the side panel.
    EventsLoaded(TabId, u64, ResourceKind, ObjKey, Result<Vec<plancia_core::ObjectEvent>, SessionError>),
    /// How an operation went on each object it was asked for.
    Operated(TabId, u64, plancia_core::Operation, Arc<Vec<crate::browser::Outcome>>),
    /// A second passed: ages on screen need refreshing.
    Tick,
    CycleAppearance,
    SetAppearance(Appearance),
    /// How many runs go at the same time when an automation is started
    /// on several resources.
    SetAutomationRuns(u16),
    /// The image and the namespace of the pod a shell on a node runs
    /// through, as typed in the settings; empty is the default.
    SetNodeShellImage(String),
    SetNodeShellNamespace(String),
    SystemDark(bool),
    /// Open the title-bar menu at this index, or close the open one.
    Menu(Option<usize>),
    /// The pointer moved onto a menu title.
    MenuHover(usize),
    /// Open the pop-up menu of this context's avatar in the rail, or close it.
    RailMenu(Option<String>),
    /// Open the same menu of a context where the pointer is in the
    /// window: a right-click on its row of the Clusters page or on its
    /// card of the Fleet page.
    ClusterMenu(String, iced::Point),
    ShowDialog(Option<Dialog>),
    /// Escape: close whatever floats above the window.
    Dismiss,
    /// Ask for a kubeconfig file with the desktop's file dialog.
    ImportKubeconfig,
    /// The file dialog closed, with the file picked or nothing.
    ImportPicked(Option<PathBuf>),
    /// The path typed into the settings dialog changed.
    ImportPathChanged(String),
    /// Add the typed path.
    ImportPathSubmit,
    /// Forget a kubeconfig file added earlier.
    RemoveKubeconfig(PathBuf),
    /// Mark or unmark this context as a favourite.
    ToggleFavourite(String),
    /// The header of a column of the Clusters page was pressed: sort
    /// by it.
    SortCatalog(usize),
    /// The columns of a table other than a resource list: the edge of
    /// one was dragged, or the table was moved sideways.
    Grid(crate::grid::GridId, crate::grid::Event),
    /// Shift was pressed or let go, for the wheel over such a table.
    GridShift(bool),
    /// The settings file was written, or why it could not be.
    SettingsSaved(Result<(), String>),
    /// The keyring answered at startup: the logins, and where they are
    /// kept.
    LoginsRead(Box<plancia_core::vault::Kept>),
    /// The logins were kept after a change: where they are now, or why
    /// they could not be kept.
    LoginsSaved(Result<plancia_core::vault::Place, String>),
    DismissNotice,
    CopyRepository,
    Window(WindowCmd),
    /// The window changed size: ask whether it is maximised now.
    WindowResized,
    Maximized(bool),
    Quit,
    /// The answer to "Quit while Helm is running?": quit, or stay.
    QuitAnswered(bool),
    /// The window was asked to close: by its button, the desktop or a key.
    CloseRequested,
    /// The window opened.
    WindowOpened,
    /// Something happened on the icon in the system tray.
    Tray(crate::tray::Event),
    /// Whether closing the window leaves Plancia in the system tray.
    SetCloseToTray(bool),
    /// The shell's own controls and the keyboard (`crate::shell`).
    Shell(crate::shell::Msg),
    /// Open the command palette, or close it.
    OpenPalette,
    /// Something happened in the command palette.
    Palette(plancia_ui::palette::Event),
    /// Select this object in the list on screen and open the side panel
    /// on it.
    ShowRow(TabId, ObjKey),
    /// A frame was drawn (only subscribed to while tracing startup).
    Frame,
    #[cfg(feature = "screenshot")]
    Dev(devtools::Msg),
}

pub struct App {
    pub catalog: Catalog,
    /// False until the kubeconfig files have been read once.
    pub catalog_loaded: bool,
    /// The column the Clusters page is sorted by, inside each of its
    /// groups; in the order of the cluster bar without one.
    pub catalog_sort: Option<plancia_ui::table::Sort>,
    /// The columns of every table but the resource lists: their widths
    /// and the one being dragged.
    pub grids: crate::grid::Grids,
    pub tabs: Vec<ClusterTab>,
    pub active: Active,
    /// What the fleet page holds of the open clusters, while it shows.
    pub fleet: Option<crate::fleet::Fleet>,
    pub appearance: Appearance,
    /// What is kept in the settings file. `appearance` is copied into it
    /// when it is saved.
    pub settings: Settings,
    /// Where the settings are saved; `None` keeps them in memory only.
    settings_path: Option<PathBuf>,
    /// The logins of the clusters' Prometheus, kept in the desktop's
    /// keyring, or in a file of their own beside the settings.
    pub logins: plancia_core::Logins,
    /// Where the logins are kept.
    pub logins_place: plancia_core::vault::Place,
    /// The desktop's keyring, where there is one.
    vault: Option<std::sync::Arc<dyn plancia_core::vault::Vault>>,
    /// A login changed before the keyring answered: it is kept once it
    /// has.
    logins_unkept: bool,
    /// How far back the charts of Prometheus go: one choice for every
    /// chart, kept while the app runs.
    pub usage_range: plancia_core::prometheus::Range,
    /// A problem with the settings file, shown on the catalog page.
    pub notice: Option<String>,
    /// The open title-bar menu.
    pub menu: Option<usize>,
    /// The context whose rail menu is open.
    pub rail_menu: Option<String>,
    pub dialog: Option<Dialog>,
    /// "Quit while Helm is running?" is on screen.
    pub quit_ask: bool,
    /// How the window is opened, to open it again from the system tray.
    /// `None` in tests, which have no window.
    window: Option<window::Settings>,
    /// Whether the window is open; the app goes on without it while it
    /// is in the system tray.
    pub window_open: bool,
    /// Whether the system tray can hold the app.
    pub tray: crate::tray::State,
    /// The command palette, while it is open.
    pub palette: Option<crate::palette::Palette>,
    /// The path being typed in the settings dialog.
    pub import_path: String,
    /// Whether the app draws its own title bar (no desktop decorations).
    pub custom_title_bar: bool,
    pub maximized: bool,
    /// Keyboard focus and the rest of the shell's own state.
    pub shell: crate::shell::State,
    system_dark: bool,
    iced_theme: iced::Theme,
    next_tab: u64,
    options: ConnectOptions,
    /// A context to open as soon as the catalog is loaded (`--context`).
    open_on_load: Option<String>,
    first_frame_seen: bool,
    /// The current time in Unix seconds, for ages. Refreshed every second
    /// while a list is on screen.
    pub now: i64,
    /// The width of the detail drawer, kept while the app runs.
    pub drawer: drawer::State,
    /// The height of the dock, kept while the app runs and shared by
    /// every cluster.
    pub dock: plancia_ui::dock::State,
    /// The highlights of the settings, ready to mark the lines of a log.
    pub log_marker: plancia_core::Marker,
}

/// The identity of a tab's store subscription: it restarts when the tab
/// reconnects, and ends when the tab closes.
struct Feed {
    tab: TabId,
    connection: u64,
    store: ResourceStore,
}

impl Hash for Feed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.tab, self.connection).hash(state);
    }
}

/// The identity of the log streams of a tab of a cluster's dock: they
/// restart when what is read changes, and end when the tab is closed.
struct LogFeed {
    tab: TabId,
    connection: u64,
    dock: crate::dock::DockId,
    generation: u64,
    session: ClusterSession,
    sources: Vec<crate::browser::logs::Source>,
    options: plancia_core::LogOptions,
}

impl Hash for LogFeed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.tab, self.connection, self.dock, self.generation, &self.sources, &self.options).hash(state);
    }
}

/// The logs of every source as messages: the lines that are ready, a few
/// hundred at most, in one message, so a burst is not a burst of redraws.
fn log_feed(feed: &LogFeed) -> impl Stream<Item = Message> + use<> {
    use crate::browser::logs::Item;
    let (tab, connection, dock, generation) = (feed.tab, feed.connection, feed.dock, feed.generation);
    let streams = feed.sources.iter().enumerate().map(|(index, source)| {
        let index = index as u16;
        feed.session.logs(&source.pod, &source.container, &feed.options).map(move |line| match line {
            Ok(line) => Item::Line(index, line),
            Err(error) => Item::Failed(error.to_string()),
        })
    });
    iced::futures::stream::select_all(streams)
        .chain(iced::futures::stream::once(async { Item::Ended }))
        .ready_chunks(512)
        .map(move |items| Message::LogItems(tab, connection, dock, generation, items))
}

/// The id of the scrolling body of the log view in the dock.
pub fn log_id() -> Id {
    Id::new("dock-log")
}

/// The view of what a command wrote, as text that is only read: the
/// record of an automation's run, what Helm said. One is on screen at a
/// time.
pub fn output_id() -> Id {
    Id::new("command-output")
}

/// The store's batches as messages: at most one every 100 ms per cluster.
fn feed(feed: &Feed) -> impl Stream<Item = Message> + use<> {
    let (tab, connection) = (feed.tab, feed.connection);
    feed.store.updates().map(move |batch| Message::Resources(tab, connection, Arc::new(batch)))
}

impl App {
    /// The app at startup with default settings that are not saved
    /// anywhere, and the tasks that load the kubeconfig and ask the desktop
    /// for its light or dark preference.
    #[cfg(test)]
    pub fn new(open_context: Option<String>) -> (Self, Task<Message>) {
        Self::with_settings(open_context, Settings::default(), None, None)
    }

    /// The app at startup with the settings read from `settings_path`,
    /// where later changes are saved. `notice` is a problem met while
    /// reading them.
    pub fn with_settings(
        open_context: Option<String>,
        settings: Settings,
        settings_path: Option<PathBuf>,
        notice: Option<String>,
    ) -> (Self, Task<Message>) {
        // Tests keep away from the keyring of whoever runs them.
        #[cfg(test)]
        let vault = Err("it is not used in tests".to_string());
        #[cfg(not(test))]
        let vault = match &settings_path {
            Some(path) => plancia_core::vault::system(path),
            None => Err("the settings are not saved".to_string()),
        };
        Self::with_vault(open_context, settings, settings_path, notice, vault)
    }

    /// [`App::with_settings`], with the keyring the logins are kept in,
    /// or why there is none.
    pub fn with_vault(
        open_context: Option<String>,
        settings: Settings,
        settings_path: Option<PathBuf>,
        notice: Option<String>,
        vault: Result<std::sync::Arc<dyn plancia_core::vault::Vault>, String>,
    ) -> (Self, Task<Message>) {
        use plancia_core::vault::Place;
        let dock = plancia_ui::dock::State::with_height(f32::from(settings.dock_height));
        // The logins of the file are there at once. A keyring is asked
        // off this thread, since it may want to be unlocked first: its
        // answer brings the logins it holds and what the file says.
        let (logins, unread) = match &settings_path {
            Some(path) => plancia_core::Logins::load(&plancia_core::Logins::path_beside(path)),
            None => Default::default(),
        };
        let (vault, logins_place, unread) = match vault {
            Ok(vault) if settings_path.is_some() => (Some(vault), Place::Asking, None),
            Ok(_) => (None, Place::File("the settings are not saved".to_string()), unread),
            Err(why) => (None, Place::File(why), unread),
        };
        let notice = match (notice, unread) {
            (Some(notice), Some(unread)) => Some(format!("{notice}; {unread}")),
            (notice, unread) => notice.or(unread),
        };
        let mut app = Self {
            catalog: Catalog::default(),
            catalog_loaded: false,
            catalog_sort: None,
            grids: crate::grid::Grids::open(&settings.table_widths),
            tabs: Vec::new(),
            active: Active::Catalog,
            fleet: None,
            appearance: settings.theme,
            custom_title_bar: settings.title_bar.is_custom(),
            settings,
            settings_path,
            logins,
            logins_place,
            vault,
            logins_unkept: false,
            usage_range: Default::default(),
            notice,
            menu: None,
            rail_menu: None,
            dialog: None,
            quit_ask: false,
            window: None,
            window_open: true,
            tray: Default::default(),
            palette: None,
            import_path: String::new(),
            maximized: false,
            shell: crate::shell::State::default(),
            system_dark: true,
            iced_theme: Theme::dark().iced_theme(),
            next_tab: 0,
            options: ConnectOptions::default(),
            open_on_load: open_context,
            first_frame_seen: false,
            now: object::now(),
            drawer: drawer::State::default(),
            dock,
            log_marker: plancia_core::Marker::default(),
        };
        app.log_marker = plancia_core::Marker::new(&app.settings.log_highlights);
        app.iced_theme = app.theme().iced_theme();
        // The window opens at the zoom of the last time.
        app.shell.zoomed(plancia_ui::zoom::DEFAULT, app.zoom());
        devtools::boot(&mut app);
        let system = iced::system::theme().map(|mode| Message::SystemDark(mode != iced::theme::Mode::Light));
        let load = app.load_catalog();
        let logins = app.read_logins();
        (app, Task::batch([load, system, logins]))
    }

    pub fn theme(&self) -> &'static Theme {
        Theme::for_kind(match self.appearance {
            Appearance::Light => ThemeKind::Light,
            Appearance::Dark => ThemeKind::Dark,
            Appearance::System if self.system_dark => ThemeKind::Dark,
            Appearance::System => ThemeKind::Light,
        })
    }

    pub fn iced_theme(&self) -> iced::Theme {
        self.iced_theme.clone()
    }

    pub fn tab(&self, id: TabId) -> Option<&ClusterTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active_tab(&self) -> Option<&ClusterTab> {
        match self.active {
            Active::Cluster(id) => self.tab(id),
            Active::Catalog | Active::Fleet => None,
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs =
            vec![iced::system::theme_changes().map(|mode| Message::SystemDark(mode != iced::theme::Mode::Light))];
        subs.push(iced::event::listen_with(|event, status, _window| match event {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                use iced::keyboard::Key;
                use iced::keyboard::key::Named;
                match key.as_ref() {
                    Key::Named(Named::Escape) => Some(Message::Dismiss),
                    Key::Character("q") if modifiers.command() => Some(Message::Quit),
                    Key::Character(",") if modifiers.command() && status == iced::event::Status::Ignored => {
                        Some(Message::ShowDialog(Some(Dialog::Settings)))
                    }
                    _ => None,
                }
            }
            // A YAML or JSON file dropped on the window opens in the
            // dialog that creates resources.
            iced::Event::Window(window::Event::FileDropped(path)) => Some(Message::FileDropped(path)),
            _ => None,
        }));
        if self.custom_title_bar {
            subs.push(window::resize_events().map(|_| Message::WindowResized));
        }
        subs.push(window::close_requests().map(|_| Message::CloseRequested));
        // The icon is in the tray for as long as closing leads there.
        if crate::tray::SUPPORTED && self.settings.close_to_tray && self.window.is_some() {
            subs.push(crate::tray::events().map(Message::Tray));
        }
        if trace::enabled() && !self.first_frame_seen {
            subs.push(iced::window::frames().map(|_| Message::Frame));
        }
        for tab in &self.tabs {
            if let Some(store) = &tab.browser.store {
                let data = Feed { tab: tab.id, connection: tab.connection, store: store.clone() };
                subs.push(Subscription::run_with(data, feed));
            }
        }
        // The logs of every tab of every dock are read for as long as the
        // tab is open, whatever is on screen: a log is followed in the
        // background, as in a terminal left open.
        for tab in &self.tabs {
            let Some(session) = &tab.session else { continue };
            for (dock, logs) in tab.dock.tabs.iter().filter_map(|open| open.logs().map(|logs| (open.id, logs))) {
                let data = LogFeed {
                    tab: tab.id,
                    connection: tab.connection,
                    dock,
                    generation: logs.generation,
                    session: session.clone(),
                    sources: logs.sources.clone(),
                    options: logs.options(),
                };
                subs.push(Subscription::run_with(data, log_feed));
            }
        }
        // A log whose text is being selected with the pointer held at an
        // edge scrolls on a timer, so it moves while the pointer is still.
        // The timer ends with the drag.
        if let Some(tab) = self.active_tab()
            && let Some(open) = tab.dock.active_tab().filter(|_| tab.dock.shows_content())
            && open.logs().is_some_and(|logs| logs.auto_scroll().is_some())
        {
            let every = std::time::Duration::from_millis(crate::browser::logs::AUTO_SCROLL_EVERY);
            subs.push(iced::time::every(every).with((tab.id, open.id)).map(|((id, dock), _)| {
                Message::Dock(id, crate::dock::Event::Logs(dock, crate::browser::logs::Event::AutoScroll))
            }));
        }
        // So does an editor whose selection is dragged with the pointer
        // held at an edge: the side panel's, an automation's, the values
        // of a Helm upgrade.
        if let Some(tab) = self.active_tab() {
            use plancia_ui::editor::{DRAG_SCROLL_EVERY, Event as Typed};
            let every = || iced::time::every(std::time::Duration::from_millis(DRAG_SCROLL_EVERY)).with(tab.id);
            if tab.browser.editor().is_some_and(|editor| editor.is_scrolling()) {
                subs.push(
                    every().map(|(id, _)| {
                        Message::Browse(id, Action::Edit(crate::browser::EditEvent::Editor(Typed::Tick)))
                    }),
                );
            }
            if tab.automations.editor.as_ref().is_some_and(|editor| editor.code.is_scrolling()) {
                subs.push(
                    every().map(|(id, _)| Message::Automations(id, crate::automations::Event::Edit(Typed::Tick))),
                );
            }
            if tab.create.as_ref().is_some_and(|create| create.editor.is_scrolling()) {
                subs.push(every().map(|(id, _)| Message::Create(id, crate::create::Event::Editor(Typed::Tick))));
            }
            let plan = tab.helm.as_ref().and_then(|helm| helm.plan.as_ref());
            if plan.is_some_and(|plan| plan.values.is_scrolling()) {
                subs.push(every().map(|(id, _)| {
                    Message::Helm(id, crate::helm::Event::Plan(crate::helm::install::Event::Values(Typed::Tick)))
                }));
            }
        }
        // The cluster page reads usage and readiness every few seconds.
        // Not while the window is in the tray: nobody reads it there.
        if let Some(tab) = self.active_tab().filter(|tab| tab.overview.is_some() && self.window_open) {
            let every = std::time::Duration::from_secs(crate::overview::POLL_SECONDS);
            subs.push(iced::time::every(every).with(tab.id).map(|(id, _)| Message::Poll(id)));
        }
        // The fleet page asks what the nodes of every cluster use, less
        // often: it is one request per cluster.
        if self.active == Active::Fleet && self.window_open && self.tabs.iter().any(|tab| tab.session.is_some()) {
            let every = std::time::Duration::from_secs(crate::fleet::POLL_SECONDS);
            subs.push(iced::time::every(every).map(|_| Message::Fleet(crate::fleet::Event::Poll)));
        }
        // The terminals of the automations that run and of the shells of
        // the dock, in every tab: they go on while the user looks elsewhere.
        for tab in &self.tabs {
            for terminal in tab.automations.terminals().chain(tab.dock.terminals()) {
                subs.push(terminal.term.subscription().with(tab.id).map(|(id, event)| Message::Term(id, event)));
            }
        }
        let ticks = |tab: &ClusterTab| {
            tab.browser.list.is_some()
                || tab.helm.is_some()
                || tab.argo.is_some()
                || tab.section == Section::Automations
        };
        // What Argo CD was asked for is followed in every tab, whatever shows.
        let follows = |tab: &ClusterTab| !tab.automations.runs.is_empty() || tab.argo.is_some();
        // A toast of the shell goes away by the clock, whatever shows.
        // Ages are not refreshed for a window that is in the tray.
        let shown = self.window_open && (self.active_tab().is_some_and(ticks) || !self.shell.toasts.is_empty());
        if shown || self.tabs.iter().any(follows) {
            subs.push(iced::time::every(std::time::Duration::from_secs(1)).map(|_| Message::Tick));
        }
        // The modifiers held, for Ctrl and Shift presses on rows. The keys
        // themselves arrive through the shell, which knows what has focus.
        if let Some(tab) = self.active_tab().filter(|tab| tab.browser.list.is_some()) {
            subs.push(iced::keyboard::listen().with(tab.id).filter_map(|(id, event)| match event {
                iced::keyboard::Event::ModifiersChanged(modifiers) => {
                    Some(Message::Browse(id, Action::Modifiers(modifiers)))
                }
                _ => None,
            }));
        }
        // Shift, for the wheel over a table that scrolls sideways.
        subs.push(iced::keyboard::listen().filter_map(|event| match event {
            iced::keyboard::Event::ModifiersChanged(modifiers) => Some(Message::GridShift(modifiers.shift())),
            _ => None,
        }));
        subs.push(self.shell_subscription());
        subs.push(devtools::subscription());
        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let _timer = devtools::update_timer();
        // The one check of a typed confirmation: on a protected cluster a
        // question about something destructive is not confirmed, by a
        // button, a key or anything else, until the name is typed.
        if self.confirm_withheld(&message) {
            return Task::none();
        }
        // Unsaved changes to a Secret's values are asked about before
        // anything takes the side panel off the Secret.
        let message = match self.keep_secret_edit(message) {
            Ok(message) => message,
            Err(task) => return task,
        };
        let task = self.handle(message);
        self.sync_helm_access();
        let task = match self.sync_protection() {
            Some(focus) => Task::batch([task, focus]),
            None => task,
        };
        // The honeycomb, the problems and the top consumers of the cluster
        // page keep to the namespaces chosen.
        let now = self.now;
        for tab in &mut self.tabs {
            if let Some(overview) = &mut tab.overview {
                overview.show_namespaces(&tab.browser.namespaces, now);
            }
            if let Some(traffic) = &mut tab.traffic {
                traffic.show_namespaces(&tab.browser.namespaces);
            }
            // The Argo CD section that was kept to follow what it asked
            // for goes once that ended and was read.
            if tab.section != Section::ArgoCd && tab.argo.as_ref().is_some_and(|argo| !argo.is_busy()) {
                tab.argo = None;
            }
        }
        // The tab of Create resource and what it holds go together.
        self.sync_create();
        // The resource view may have asked for the keyboard to move.
        self.settle_focus();
        // A big Helm release is decoded on a thread of its own, so the
        // window goes on drawing while it is read.
        let task = match self.helm_reads() {
            Some(reads) => Task::batch([task, reads]),
            None => task,
        };
        // The fleet page holds what it shows of every connected cluster.
        match self.sync_fleet() {
            Some(read) => Task::batch([task, read]),
            None => task,
        }
    }

    /// Hand what the Helm sections want read to threads of their own;
    /// each answers its section with an event.
    fn helm_reads(&mut self) -> Option<Task<Message>> {
        let mut tasks = Vec::new();
        for tab in &mut self.tabs {
            let id = tab.id;
            let Some(helm) = &mut tab.helm else { continue };
            for reading in helm.take_reads() {
                let key = reading.key().clone();
                tasks.push(Task::perform(
                    async move {
                        match tokio::task::spawn_blocking(move || reading.run()).await {
                            Ok(event) => event,
                            Err(error) => {
                                crate::helm::Event::Decoded(key, Err(format!("the release could not be read: {error}")))
                            }
                        }
                    },
                    move |event| Message::Helm(id, event),
                ));
            }
        }
        (!tasks.is_empty()).then(|| Task::batch(tasks))
    }

    /// Whether a cluster is protected or read-only, and the name it is
    /// confirmed by.
    pub fn protection_of(&self, context: &str) -> crate::protect::Protection {
        protection(&self.catalog, &self.settings, context)
    }

    /// Whether `message` confirms a question of a protected cluster that
    /// wants the cluster's name, before the name is typed.
    fn confirm_withheld(&self, message: &Message) -> bool {
        use crate::browser::AskEvent;
        use crate::clusters::ClusterMsg;
        // Taking a cluster's protection away is asked the same way.
        if matches!(message, Message::Shell(crate::shell::Msg::Cluster(ClusterMsg::Unguard))) {
            return self.unguard_withheld();
        }
        // So is taking a protected cluster out of its kubeconfig file.
        if matches!(message, Message::Shell(crate::shell::Msg::Cluster(ClusterMsg::RemoveEntry))) {
            return self.remove_entry_withheld();
        }
        let id = match message {
            Message::Browse(id, Action::Ask(AskEvent::Confirm))
            | Message::Helm(id, crate::helm::Event::Confirm)
            | Message::Argo(id, crate::argo::Event::Confirm)
            | Message::Automations(id, crate::automations::Event::Confirm)
            | Message::Create(id, crate::create::Event::Confirm) => *id,
            _ => return false,
        };
        self.tab(id).is_some_and(ClusterTab::name_missing)
    }

    /// Stand between a message and the edit of a Secret's values it
    /// would end: selecting another object, closing the panel, going to
    /// another view. With unsaved changes the message waits for the
    /// answer to a question (`Err`: nothing more to do now); without, the
    /// edit simply ends and the message goes on. The answer Discard
    /// drops the changes and lets what waited go ahead.
    fn keep_secret_edit(&mut self, message: Message) -> Result<Message, Task<Message>> {
        use crate::browser::{Ask, AskEvent};
        let id = match &message {
            Message::Browse(id, Action::Ask(AskEvent::Confirm)) => {
                let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == *id) else { return Ok(message) };
                if !matches!(tab.browser.ask, Some(Ask::DiscardSecret { .. })) {
                    return Ok(message);
                }
                tab.browser.ask = None;
                tab.browser.drop_secret_edit();
                return Err(match tab.after_discard.take() {
                    Some(waited) => self.update(*waited),
                    None => Task::none(),
                });
            }
            Message::SelectRow(id, _)
            | Message::CloseDetail(id)
            | Message::OpenKind(id, ..)
            | Message::SelectSection(id, _)
            | Message::Reveal(id, ..)
            | Message::OpenObject(id, ..) => *id,
            _ => return Ok(message),
        };
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Ok(message) };
        match tab.browser.secret_unsaved().map(str::to_string) {
            Some(name) => {
                tab.browser.ask = Some(Ask::DiscardSecret { name });
                tab.after_discard = Some(Box::new(message));
                Err(Task::none())
            }
            None => {
                // Nothing to lose: the edit ends and the panel is free.
                if tab.browser.secret_editing() {
                    tab.browser.drop_secret_edit();
                }
                Ok(message)
            }
        }
    }

    /// Keep every open cluster as careful as the settings say: its pages
    /// know whether it is protected or read-only, its gate is shut or
    /// open, and the name field of a question starts empty and with the
    /// keyboard. Runs after every message, so that no path that changes
    /// the settings, the catalog or a page can leave one behind.
    /// Give every Helm page the logins Plancia keeps for Helm, to lend
    /// to the commands it runs and to say which repositories have one.
    fn sync_helm_access(&mut self) {
        let lists = (&self.logins.helm_repositories, &self.logins.helm_registries);
        for helm in self.tabs.iter_mut().filter_map(|tab| tab.helm.as_mut()) {
            if (&helm.access.repositories, &helm.access.registries) != lists {
                helm.access = plancia_helm::cli::Access::of(&self.logins);
            }
            if let Some(plan) = helm.plan.as_mut().filter(|plan| plan.access != helm.access) {
                plan.access = helm.access.clone();
            }
        }
    }

    fn sync_protection(&mut self) -> Option<Task<Message>> {
        let mut focus = false;
        for tab in &mut self.tabs {
            let protect = protection(&self.catalog, &self.settings, &tab.context);
            if tab.gate.is_read_only() != protect.read_only {
                tab.gate.set_read_only(protect.read_only);
                if protect.read_only {
                    // What was open to change the cluster closes: the
                    // questions, and the shells of the dock.
                    tab.browser.ask = None;
                    tab.automations.ask = None;
                    if let Some(create) = &mut tab.create {
                        create.ask = None;
                    }
                    if let Some(helm) = &mut tab.helm {
                        helm.ask = None;
                    }
                    if let Some(argo) = &mut tab.argo {
                        argo.ask = None;
                    }
                    let shells: Vec<_> =
                        tab.dock.tabs.iter().filter(|open| open.is_shell()).map(|open| open.id).collect();
                    for shell in shells {
                        let _ = tab.dock.close(shell);
                    }
                }
            }
            if tab.browser.protect != protect {
                tab.browser.protect.clone_from(&protect);
            }
            if tab.automations.protect != protect {
                tab.automations.protect.clone_from(&protect);
            }
            if let Some(helm) = tab.helm.as_mut().filter(|helm| helm.protect != protect) {
                helm.protect.clone_from(&protect);
            }
            if let Some(create) = tab.create.as_mut().filter(|create| create.protect != protect) {
                create.protect.clone_from(&protect);
            }
            if let Some(argo) = tab.argo.as_mut().filter(|argo| argo.protect != protect) {
                argo.protect.clone_from(&protect);
            }
            // What waited for the answer about a Secret's changes goes
            // with the question.
            if !matches!(tab.browser.ask, Some(crate::browser::Ask::DiscardSecret { .. })) {
                tab.after_discard = None;
            }
            let naming = tab.name_wanted().is_some();
            if !naming {
                tab.typed.clear();
            }
            focus |= naming && !tab.naming && self.active == Active::Cluster(tab.id);
            tab.naming = naming;
        }
        focus.then(|| operation::focus(plancia_ui::confirm::TYPED_ID))
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        self.observe(&message);
        // Anything that is not about a menu closes the menus: a row was
        // chosen, or something else happened and the menu is stale.
        // Escape closes the palette and nothing under it.
        // The key itself reaches the palette through the shell, which
        // closes it.
        if matches!(message, Message::Dismiss) && self.palette.is_some() {
            return Task::none();
        }
        if matches!(message, Message::Dismiss) && self.menu.is_none() && self.rail_menu.is_none() {
            self.dialog = None;
        }
        match &message {
            Message::Menu(_) | Message::MenuHover(_) | Message::RailMenu(_) | Message::ClusterMenu(..) => {}
            // Background traffic leaves an open menu alone.
            Message::Resources(..)
            | Message::Tick
            | Message::Frame
            | Message::SystemDark(_)
            | Message::Connected(..)
            | Message::NamespacesLoaded(..)
            | Message::ApiLoaded(..)
            | Message::ColumnsLoaded(..)
            | Message::Fetched(..)
            | Message::Operated(..)
            | Message::LogItems(..)
            | Message::LogExported(..)
            | Message::Files(
                ..,
                crate::files::Event::Listed(..)
                | crate::files::Event::Read(..)
                | crate::files::Event::Total(..)
                | crate::files::Event::Progress(..)
                | crate::files::Event::Finished(..)
                | crate::files::Event::Scrolled(..)
                | crate::files::Event::PreviewScrolled(_),
            )
            | Message::Automations(..)
            | Message::PrometheusFound(..)
            | Message::UsageLoaded(..)
            | Message::HelmScrolled(..)
            | Message::ArgoScrolled(..)
            | Message::Poll(_)
            | Message::Polled(..)
            | Message::Fleet(crate::fleet::Event::Poll | crate::fleet::Event::Polled(..))
            | Message::Term(..)
            | Message::Forwards(
                _,
                crate::forwards::Event::Started(..)
                | crate::forwards::Event::Status(..)
                | crate::forwards::Event::Scrolled(_)
                | crate::forwards::Event::NotOpened(_),
            )
            | Message::Access(
                _,
                crate::access::Event::Loaded(..)
                | crate::access::Event::Scrolled(_)
                | crate::access::Event::OwnRules(..)
                | crate::access::Event::Answered(..),
            )
            | Message::EventsLoaded(..)
            | Message::EditLoaded(..)
            | Message::SchemaLoaded(..)
            | Message::Applied(..)
            | Message::SecretLoaded(..)
            | Message::SecretSaved(..)
            | Message::Create(_, crate::create::Event::Sent(..) | crate::create::Event::Read(..))
            | Message::CatalogLoaded(_)
            | Message::SettingsSaved(_)
            | Message::LoginsRead(_)
            | Message::LoginsSaved(_)
            | Message::WindowResized
            | Message::Grid(_, crate::grid::Event::Hover(_) | crate::grid::Event::Sideways(_))
            | Message::GridShift(_)
            | Message::Maximized(_)
            | Message::WindowOpened
            | Message::Tray(crate::tray::Event::Ready | crate::tray::Event::Unavailable(_))
            // A menu that opens over the honeycomb takes the pointer off it.
            | Message::Comb(_, plancia_ui::honeycomb::Event::Hover(_))
            // So does one that opens over the edge of the dock.
            | Message::Dock(_, crate::dock::Event::Edge(plancia_ui::dock::Event::Hover(_)))
            | Message::Palette(_)
            | Message::Shell(_) => {}
            #[cfg(feature = "screenshot")]
            Message::Dev(_) => {}
            _ => {
                self.menu = None;
                self.rail_menu = None;
            }
        }
        match message {
            Message::CatalogLoaded(mut catalog) => {
                for tab in &self.tabs {
                    catalog.set_state(&tab.context, tab.state.clone());
                }
                self.catalog = catalog;
                self.drop_hidden();
                self.catalog_loaded = true;
                trace::mark("kubeconfig loaded");
                match self.open_on_load.take() {
                    Some(context) => self.open(context),
                    None => devtools::catalog_loaded(),
                }
            }
            Message::ReloadCatalog => self.load_catalog(),
            Message::Open(context) => self.open(context),
            Message::ShowCatalog => {
                self.active = Active::Catalog;
                Task::none()
            }
            Message::SelectTab(id) => {
                if self.tab(id).is_some() {
                    self.active = Active::Cluster(id);
                }
                Task::none()
            }
            Message::CloseTab(id) => {
                self.close(id);
                Task::none()
            }
            Message::SelectSection(id, section) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                tab.section = section;
                let effect = tab.browser.enter(section);
                // The Access view reads the roles when it first shows.
                let access = match section {
                    Section::Access => tab.access.enter(tab.session.is_some()),
                    _ => crate::access::Effect::None,
                };
                // Selecting something inside a group opens the group.
                let saved = self.open_group(section.inside().unwrap_or(section));
                let page = self.sync_overview(id);
                Task::batch([self.run(id, effect), saved, page, self.run_access(id, access)])
            }
            Message::OpenKind(id, section, kind) => {
                // Going to a kind opens the group inside the section that lists it.
                let inner = self.open_subgroup_of(id, section, &kind);
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                tab.section = section;
                let effect = tab.browser.open(section, kind);
                let _ = self.sync_overview(id);
                let saved = self.open_group(section);
                let saved_inner = if inner { self.save_settings() } else { Task::none() };
                Task::batch([self.run(id, effect), saved, saved_inner])
            }
            Message::ToggleGroup(section) => {
                let open = self.settings.is_sidebar_open(section.key());
                self.settings.set_sidebar_open(section.key(), !open);
                self.save_settings()
            }
            Message::ApiLoaded(id, connection, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                tab.discovery = None;
                trace::mark("API discovered");
                let effect = match result {
                    Ok(catalog) => {
                        // The pinned objects are followed from now on.
                        if let Some(store) = &tab.browser.store {
                            tab.pins.connected(store, &catalog);
                        }
                        tab.browser.api = Api::Loaded(catalog);
                        tab.browser.enter(tab.section)
                    }
                    Err(err) => {
                        tab.browser.api = Api::Failed(err.to_string());
                        Effect::None
                    }
                };
                // The Access view was on screen before the cluster answered.
                let access = match self.tabs.iter_mut().find(|t| t.id == id) {
                    Some(tab) if tab.section == Section::Access => tab.access.enter(tab.session.is_some()),
                    _ => crate::access::Effect::None,
                };
                let page = self.sync_overview(id);
                let prometheus = self.find_prometheus(id);
                let access = self.run_access(id, access);
                Task::batch([self.run(id, effect), page, prometheus, access, devtools::api_loaded(id)])
            }
            Message::PrometheusFound(id, connection, found) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                tab.prometheus = match found {
                    Ok(Some(source)) => Prometheus::Found(source),
                    Ok(None) => Prometheus::Missing,
                    Err(error) => Prometheus::Failed(error),
                };
                // What is on screen gets its history now.
                let history = self.cluster_history(id);
                Task::batch([self.run(id, Effect::None), history])
            }
            Message::UsageRange(range) => {
                if self.usage_range == range {
                    return Task::none();
                }
                self.usage_range = range;
                // Every chart on screen is read again; what it shows
                // stays until the new range arrives.
                let ids: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
                Task::batch(ids.into_iter().map(|id| self.ask_usage_again(id)))
            }
            Message::UsageLoaded(id, connection, of, usage) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                // One asked for before the range changed is not shown.
                if usage.as_ref().is_ok_and(|usage| usage.range != self.usage_range) {
                    return Task::none();
                }
                match of {
                    None => {
                        if let Some(overview) = &mut tab.overview {
                            overview.long = Some(usage);
                        }
                    }
                    Some((kind, key)) => tab.browser.usage_loaded(&kind, &key, usage),
                }
                Task::none()
            }
            Message::ColumnsLoaded(id, connection, kind, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                // Without its printer columns a custom kind still lists, by name and age.
                let effect = tab.browser.columns_loaded(tab.section, kind, result.unwrap_or_default());
                self.run(id, effect)
            }
            Message::Resources(id, connection, updates) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                if let Some(helm) = &mut tab.helm {
                    helm.apply(&updates, &tab.browser.namespaces);
                }
                tab.pins.apply(&updates);
                let compare = match &mut tab.argo {
                    Some(argo) => argo.apply(&updates, self.now),
                    None => crate::argo::Effect::None,
                };
                if let Some(traffic) = &mut tab.traffic {
                    traffic.apply(&updates);
                }
                if let Some(member) = self.fleet.as_mut().and_then(|fleet| fleet.members.get_mut(&id))
                    && member.connection == connection
                {
                    member.apply(&updates);
                }
                if let Some(overview) = &mut tab.overview {
                    let was_live = overview.is_live("Node") && overview.is_live("Pod");
                    overview.apply(&updates);
                    overview.refresh(self.now);
                    if !was_live && overview.is_live("Node") && overview.is_live("Pod") {
                        trace::mark("cluster page live");
                    }
                }
                let was_live = tab.browser.list.as_ref().map(|l| l.status == WatchStatus::Live);
                let effect = tab.browser.apply(&updates, self.now);
                let live = tab.browser.list.as_ref().map(|l| l.status == WatchStatus::Live);
                let settled = if was_live == Some(false) && live == Some(true) {
                    trace::mark("list live");
                    devtools::list_live(id)
                } else {
                    Task::none()
                };
                Task::batch([self.run(id, effect), settled, self.run_argo(id, compare)])
            }
            Message::Browse(id, action) => {
                if let Action::Drawer(event) = action {
                    // The view fits the width to the page it lies over.
                    self.drawer.update(event, f32::INFINITY);
                    return Task::none();
                }
                let now = self.now;
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let names = match &tab.namespaces {
                    Namespaces::Loaded(list) => list.iter().map(|n| n.name.clone()).collect(),
                    _ => Vec::new(),
                };
                tab.browser.context_name.clone_from(&tab.context);
                let effect = tab.browser.act(tab.section, action, names, now);
                let saved = self.keep_view(id);
                Task::batch([self.run(id, effect), saved])
            }
            Message::SetFilter(id, filter) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.browser.set_filter(filter);
                }
                Task::none()
            }
            Message::SortBy(id, column) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.browser.sort_by(column);
                }
                Task::none()
            }
            Message::SelectRow(id, position) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let effect = tab.browser.select(position, self.now);
                self.run(id, effect)
            }
            Message::CloseDetail(id) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.browser.close_detail();
                }
                Task::none()
            }
            Message::ShowDetailTab(id, shown) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.browser.show_tab(shown);
                }
                Task::none()
            }
            Message::Fetched(id, connection, kind, key, result) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) {
                    tab.browser.fetched(&kind, &key, result.map_err(|err| err.to_string()), self.now);
                }
                Task::none()
            }
            Message::LogItems(id, connection, dock, generation, items) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                let effect = tab.dock.log_items(dock, generation, items);
                self.run_dock(id, effect)
            }
            Message::Dock(id, event) => self.update_dock(id, event),
            Message::Files(id, dock, event) => self.update_files(id, dock, event),
            Message::LogExportPicked(_, _, None) => Task::none(),
            Message::LogExportPicked(id, dock, Some(path)) => self.export_log(id, dock, path),
            // Said over whatever page shows: the dock may have the whole
            // height, and the cluster may no longer be the one on screen.
            Message::LogExported(result) => {
                use plancia_ui::toast::Kind;
                let (kind, text) = match result {
                    Ok((1, path)) => (Kind::Success, format!("Saved 1 line to {}", path.display())),
                    Ok((lines, path)) => (Kind::Success, format!("Saved {lines} lines to {}", path.display())),
                    Err(error) => (Kind::Failure, plancia_ui::widget::sentence(error)),
                };
                self.shell.toasts.push(kind, text, self.now);
                Task::none()
            }
            Message::ArgoScrolled(id, offset) => {
                if let Some(argo) = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.argo.as_mut()) {
                    argo.table_offset = offset;
                }
                Task::none()
            }
            Message::Argo(id, event) => {
                let now = self.now;
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let Some(argo) = &mut tab.argo else { return Task::none() };
                let effect = argo.update(event, &tab.context, now);
                self.run_argo(id, effect)
            }
            Message::Automations(id, event) => {
                use crate::automations::Effect;
                let now = self.now;
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let effect = tab.automations.update(event, now);
                tab.browser.recipes = tab.automations.recipes();
                match effect {
                    Effect::None => Task::none(),
                    Effect::Copy(text) => iced::clipboard::write(text),
                    Effect::ReadClipboard => iced::clipboard::read()
                        .map(move |text| Message::Automations(id, crate::automations::Event::Pasted(text))),
                    // The text goes to the terminal of the run as a paste.
                    Effect::ReadClipboardFor(run) => iced::clipboard::read()
                        .map(move |text| Message::Automations(id, crate::automations::Event::TermPasted(run, text))),
                    Effect::ScrollOutput(y) => operation::scroll_by(output_id(), AbsoluteOffset { x: 0.0, y }),
                    Effect::FocusEditor => operation::focus(plancia_ui::code::EDITOR_ID),
                    Effect::Editor(effect) => {
                        tab.automations.editor.as_ref().map_or_else(Task::none, |editor| editor.code.task(effect))
                    }
                    // A run started: its terminal is in the Automations
                    // section, wherever it was started from.
                    Effect::Started(terminal) => {
                        tab.section = Section::Automations;
                        let entered = tab.browser.enter(Section::Automations);
                        let page = self.sync_overview(id);
                        let focus = terminal.map(iced_term::TerminalView::focus).unwrap_or_else(Task::none);
                        Task::batch([self.run(id, entered), page, focus])
                    }
                }
            }
            Message::HelmScrolled(id, offset) => {
                if let Some(helm) = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.helm.as_mut()) {
                    helm.table_offset = offset;
                }
                Task::none()
            }
            Message::Helm(id, event) => {
                let now = self.now;
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let Some(helm) = &mut tab.helm else { return Task::none() };
                // Where the cluster is, for the helm command.
                let kubeconfig = self.catalog.get(&tab.context).map(|entry| entry.source.clone()).unwrap_or_default();
                let effect = helm.update(event, &tab.browser.namespaces, &kubeconfig, &tab.context, now);
                match effect {
                    crate::helm::Effect::None => Task::none(),
                    crate::helm::Effect::Copy(text) => iced::clipboard::write(text),
                    crate::helm::Effect::Scroll(y) => {
                        operation::scroll_by(yaml_id(), iced::widget::scrollable::AbsoluteOffset { x: 0.0, y })
                    }
                    crate::helm::Effect::ScrollRun(y) => {
                        operation::scroll_by(output_id(), AbsoluteOffset { x: 0.0, y })
                    }
                    crate::helm::Effect::Editor(effect) => match &helm.plan {
                        Some(plan) => plan.values.task(effect),
                        None => Task::none(),
                    },
                    crate::helm::Effect::Run(action, target, label) => {
                        let Some(binary) = helm.helm.clone() else { return Task::none() };
                        let gate = tab.gate.clone();
                        let access = helm.access.clone();
                        // What Helm says while it works comes line by
                        // line, and how it ended last.
                        let stream =
                            iced::stream::channel(64, async move |mut out: mpsc::Sender<crate::helm::Event>| {
                                use plancia_helm::cli::Action;
                                let mut lines = out.clone();
                                let hear = move |line: String| {
                                    let _ = lines.try_send(crate::helm::Event::Said(line));
                                };
                                let result =
                                    plancia_helm::cli::follow(&binary, &action, &target, &gate, &access, hear).await;
                                // The values of an install or an upgrade were in a file of their own.
                                if let Action::Upgrade { values, .. } | Action::Install { values, .. } = &action {
                                    let _ = std::fs::remove_file(values);
                                }
                                let _ = out.send(crate::helm::Event::Ran(label, result)).await;
                            });
                        Task::run(stream, move |event| Message::Helm(id, event))
                    }
                    crate::helm::Effect::Jobs(jobs) => {
                        let Some(binary) = helm.helm.clone() else { return Task::none() };
                        helm_jobs(id, binary, jobs, helm.access.clone())
                    }
                    // The login is kept before Helm is asked again, so
                    // that what is asked next is asked with it.
                    crate::helm::Effect::Login(change, jobs) => {
                        use crate::helm::install::Change;
                        let binary = helm.helm.clone();
                        let changed = match change {
                            Change::Keep(kind, login) => self.logins.set_helm(kind, login),
                            Change::Forget(kind, name) => self.logins.forget_helm(kind, &name),
                        };
                        self.sync_helm_access();
                        let kept = if changed { self.save_logins() } else { Task::none() };
                        let access = plancia_helm::cli::Access::of(&self.logins);
                        let asked = binary.map_or_else(Task::none, |binary| helm_jobs(id, binary, jobs, access));
                        Task::batch([kept, asked])
                    }
                }
            }
            Message::Poll(id) => {
                let due = self.tabs.iter().any(|t| t.id == id && self.now - t.history_asked >= HISTORY_EVERY);
                let history = if due { self.cluster_history(id) } else { Task::none() };
                Task::batch([self.poll(id), history])
            }
            Message::Polled(id, connection, reading) => {
                let now = object::now();
                if let Some(overview) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.id == id && t.connection == connection)
                    .and_then(|tab| tab.overview.as_mut())
                {
                    if overview.metrics.is_none() {
                        trace::mark("usage read");
                    }
                    overview.read(reading, now);
                }
                Task::none()
            }
            Message::Fleet(event) => self.update_fleet(event),
            Message::RankByMemory(id, by_memory) => {
                let now = object::now();
                if let Some(overview) = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.overview.as_mut()) {
                    overview.rank_by_memory(by_memory, now);
                }
                Task::none()
            }
            Message::Reveal(id, group, kind, key) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let Some(found) = tab.browser.catalog().and_then(|catalog| catalog.find(&group, &kind)).cloned() else {
                    return Task::none();
                };
                // The object may be in another cluster that is open: an
                // Application's resource in the cluster it deploys to.
                self.active = Active::Cluster(id);
                // The section that lists the kind; a custom or unlisted one
                // is under Custom Resources.
                let section = Section::ALL
                    .into_iter()
                    .find(|section| section.builtin_kinds().iter().any(|(g, k, _)| found.is(g, k)))
                    .unwrap_or(Section::CustomResources);
                // The list opens filtered to the object's name.
                tab.browser.filter.clone_from(&key.name);
                self.update(Message::OpenKind(id, section, found))
            }
            Message::OpenObject(id, group, kind, key) => {
                let shown = self.update(Message::Reveal(id, group, kind, key.clone()));
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return shown };
                // The side panel opens on it once its list holds it.
                let effect = tab.browser.open_when_listed(key, self.now);
                Task::batch([shown, self.run(id, effect)])
            }
            Message::Comb(id, event) => {
                use plancia_ui::honeycomb::Event;
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                // The comb on screen: the cluster page's, or the node's.
                let pods = match &mut tab.overview {
                    Some(overview) => Some(&mut overview.comb),
                    None => tab.browser.detail.as_mut().and_then(|detail| detail.pods.as_mut()),
                };
                let Some(pods) = pods else { return Task::none() };
                pods.state.on(event);
                let opens = match event {
                    Event::Hover(_) => return Task::none(),
                    Event::Move(_) => {
                        self.shell.focus.keyboard(crate::keys::POD_COMB);
                        return Task::none();
                    }
                    Event::Press(index) => {
                        self.shell.focus.pointer(crate::keys::POD_COMB);
                        pods.target(index)
                    }
                    Event::Open(index) => pods.target(index),
                };
                // The pod, or the workload of a cell that stands for
                // several; a workload of a kind that has no list gives
                // way to its first pod.
                let Some(targets) = opens else { return Task::none() };
                let listed = |target: &(String, String, ObjKey)| {
                    tab.browser.catalog().is_some_and(|catalog| catalog.find(&target.0, &target.1).is_some())
                };
                let Some((group, kind, key)) = targets.into_iter().find(listed) else { return Task::none() };
                let shown = self.update(Message::Reveal(id, group, kind, key.clone()));
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return shown };
                // The side panel opens on it once its list holds it.
                let effect = tab.browser.open_when_listed(key, self.now);
                Task::batch([shown, self.run(id, effect)])
            }
            Message::Term(id, event) => {
                // The right button in a shell of the dock opens its menu
                // at the pointer; the press gave the shell the keyboard.
                if let iced_term::Event::ContextMenu(terminal, at) = &event {
                    let tab = self.tabs.iter().find(|t| t.id == id);
                    let shell = tab.and_then(|tab| tab.dock.shell_of(*terminal));
                    // The terminal of an automation's run has the same menu.
                    let run = tab.and_then(|tab| tab.automations.run_of_terminal(*terminal));
                    return match (shell, run) {
                        (Some(dock), _) => self.update_dock(id, crate::dock::Event::Menu(dock, *at, false)),
                        (None, Some(run)) => {
                            self.update(Message::Automations(id, crate::automations::Event::TermMenu(run, *at)))
                        }
                        (None, None) => Task::none(),
                    };
                }
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    let (iced_term::Event::BackendCall(terminal, _) | iced_term::Event::ContextMenu(terminal, _)) =
                        &event;
                    if tab.automations.owns_terminal(*terminal) {
                        tab.automations.terminal_event(event, self.now);
                    } else {
                        tab.dock.terminal_event(event);
                    }
                }
                Task::none()
            }
            Message::Forwards(id, event) => self.update_forwards(id, event),
            Message::Views(id, event) => self.update_views(id, event),
            Message::Pins(id, event) => self.update_pins(id, event),
            Message::Access(id, event) => self.update_access(id, event),
            Message::Traffic(id, event) => {
                let Some(traffic) = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.traffic.as_mut()) else {
                    return Task::none();
                };
                // A line that stands for an object opens it, in the list
                // of its kind with its side panel.
                match traffic.update(event) {
                    Some((group, kind, key)) => self.update(Message::OpenObject(id, group, kind, key)),
                    None => Task::none(),
                }
            }
            Message::EventsLoaded(id, connection, kind, key, result) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) {
                    tab.browser.events_loaded(&kind, &key, result.map_err(|err| err.to_string()));
                }
                Task::none()
            }
            Message::EditLoaded(id, connection, kind, key, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                let effect = tab.browser.edit_loaded(&kind, &key, result.map_err(|err| err.to_string()));
                self.run(id, effect)
            }
            Message::SchemaLoaded(id, connection, kind, key, schema) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) {
                    tab.browser.schema_loaded(&kind, &key, schema);
                }
                Task::none()
            }
            Message::Applied(id, connection, kind, key, dry_run, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                let effect = tab.browser.applied(&kind, &key, dry_run, result.map_err(|err| err.to_string()), self.now);
                self.run(id, effect)
            }
            Message::SecretLoaded(id, connection, kind, key, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                tab.browser.secret_loaded(&kind, &key, result.map_err(|err| err.to_string()));
                Task::none()
            }
            Message::SecretSaved(id, connection, kind, key, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                tab.browser.secret_saved(&kind, &key, result, self.now);
                Task::none()
            }
            Message::OpenCreate => self.open_create(),
            Message::FileDropped(path) => self.file_dropped(path),
            Message::Create(id, event) => self.update_create(id, event),
            Message::Operated(id, connection, operation, outcomes) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) {
                    tab.browser.operated(operation, &outcomes, self.now);
                }
                Task::none()
            }
            Message::Tick => {
                self.now = object::now();
                self.shell.toasts.tick(self.now);
                for tab in &mut self.tabs {
                    tab.browser.tick(self.now);
                    if let Some(helm) = &mut tab.helm {
                        helm.tick(self.now);
                    }
                    if let Some(argo) = &mut tab.argo {
                        argo.tick(self.now);
                    }
                    tab.automations.tick(self.now);
                }
                Task::none()
            }
            Message::TypeName(id, typed) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.typed = typed;
                }
                Task::none()
            }
            Message::Reconnect(id) => self.connect(id),
            Message::RefreshNamespaces(id) => self.load_namespaces(id),
            Message::Connected(id, request, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.request == request) else {
                    return Task::none();
                };
                tab.in_flight = None;
                match result {
                    Ok(session) => {
                        trace::mark("connected");
                        // Every change the session makes asks the tab's gate.
                        let session = session.behind(tab.gate.clone());
                        tab.state = ConnectionState::Connected { version: session.version().git_version.clone() };
                        tab.browser.store = Some(session.store(StoreOptions::default()));
                        tab.session = Some(session);
                        self.catalog.set_state(&tab.context, tab.state.clone());
                        // The saved forwards that start by themselves, and
                        // those that ran before the connection was made again.
                        let starts = tab.forwards.connected(&mut self.shell.toasts, self.now);
                        let forwards = Task::batch(starts.into_iter().map(|effect| self.run_forwards(id, effect)));
                        Task::batch([self.load_namespaces(id), self.discover(id), forwards])
                    }
                    Err(err) => {
                        tab.state = ConnectionState::Failed { error: err.to_string() };
                        self.catalog.set_state(&tab.context, tab.state.clone());
                        devtools::settled()
                    }
                }
            }
            Message::NamespacesLoaded(id, request, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.request == request) else {
                    return Task::none();
                };
                tab.in_flight = None;
                let mut effect = Effect::None;
                tab.namespaces = match result {
                    Ok(namespaces) => {
                        let names: Vec<String> = namespaces.iter().map(|n| n.name.clone()).collect();
                        effect = tab.browser.keep_namespaces(tab.section, &names);
                        Namespaces::Loaded(namespaces)
                    }
                    Err(err) => Namespaces::Failed(err.to_string()),
                };
                trace::mark("namespaces loaded");
                let saved = self.keep_view(id);
                Task::batch([self.run(id, effect), saved, devtools::settled()])
            }
            Message::CycleAppearance => {
                let next = match self.appearance {
                    Appearance::System => Appearance::Light,
                    Appearance::Light => Appearance::Dark,
                    Appearance::Dark => Appearance::System,
                };
                self.set_appearance(next)
            }
            Message::SetAppearance(appearance) => self.set_appearance(appearance),
            Message::SetAutomationRuns(runs) => {
                self.settings.automation_runs = runs;
                let now = self.now;
                for tab in &mut self.tabs {
                    tab.automations.set_limit(usize::from(runs), now);
                }
                self.save_settings()
            }
            Message::SetNodeShellImage(image) => {
                self.settings.node_shell_image = image.trim().to_string();
                self.save_settings()
            }
            Message::SetNodeShellNamespace(namespace) => {
                // What a namespace's name may hold, as it is typed.
                self.settings.node_shell_namespace = namespace
                    .chars()
                    .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                    .take(63)
                    .collect();
                self.save_settings()
            }
            Message::Menu(open) => {
                self.rail_menu = None;
                self.menu = if self.menu == open { None } else { open };
                Task::none()
            }
            Message::MenuHover(index) => {
                if self.menu.is_some() {
                    self.menu = Some(index);
                }
                Task::none()
            }
            Message::RailMenu(context) => {
                self.menu = None;
                self.rail_menu = context;
                self.shell.cluster_menu_at = None;
                Task::none()
            }
            Message::ClusterMenu(context, at) => {
                self.menu = None;
                self.rail_menu = Some(context);
                self.shell.cluster_menu_at = Some(at);
                Task::none()
            }
            Message::ShowDialog(dialog) => {
                self.dialog = dialog;
                self.import_path.clear();
                Task::none()
            }
            Message::Dismiss if self.quit_ask => {
                self.quit_ask = false;
                Task::none()
            }
            Message::Dismiss => {
                // The menus were closed above; without one, close the dialog.
                // Escape in the find bar of an editor closes the bar.
                let Active::Cluster(id) = self.active else { return Task::none() };
                let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
                // In the Access view Escape takes the answer away.
                if tab.section == Section::Access && (tab.access.check.answer.is_some() || tab.access.check.asking) {
                    return self.update_access(id, crate::access::Event::ClearAnswer);
                }
                let editors =
                    [tab.browser.editor_mut(), tab.automations.editor.as_mut().map(|editor| &mut editor.code)];
                for editor in editors.into_iter().flatten() {
                    let effect = editor.dismiss();
                    if effect != plancia_ui::editor::Effect::None {
                        return editor.task(effect);
                    }
                }
                // In the tab of Create resource: the name being typed,
                // the question about a template, the find bar.
                let on_screen =
                    tab.dock.shows_content() && tab.dock.active.is_some_and(|open| tab.dock.create_tab() == Some(open));
                let asking = tab.create.as_ref().is_some_and(|create| create.ask.is_some() || create.discarding);
                if on_screen && !asking {
                    return self.update_create(id, crate::create::Event::Cancel);
                }
                Task::none()
            }
            Message::ImportKubeconfig => Task::perform(
                async {
                    let mut dialog = rfd::AsyncFileDialog::new()
                        .set_title("Import kubeconfig")
                        .add_filter("Kubeconfig", &["yaml", "yml", "conf", "config", "kubeconfig"])
                        .add_filter("All files", &["*"]);
                    if let Some(home) = std::env::home_dir() {
                        let kube = home.join(".kube");
                        dialog = dialog.set_directory(if kube.is_dir() { kube } else { home });
                    }
                    dialog.pick_file().await.map(|file| file.path().to_path_buf())
                },
                Message::ImportPicked,
            ),
            Message::ImportPicked(None) => Task::none(),
            Message::ImportPicked(Some(path)) => self.add_kubeconfig(path),
            Message::ImportPathChanged(path) => {
                self.import_path = path;
                Task::none()
            }
            Message::ImportPathSubmit => match typed_path(&self.import_path) {
                Some(path) => {
                    self.import_path.clear();
                    self.add_kubeconfig(path)
                }
                None => Task::none(),
            },
            Message::RemoveKubeconfig(path) => {
                if self.settings.remove_kubeconfig(&path) {
                    Task::batch([self.save_settings(), self.load_catalog()])
                } else {
                    Task::none()
                }
            }
            Message::SortCatalog(column) => {
                crate::sorting::pressed(&mut self.catalog_sort, column);
                Task::none()
            }
            Message::Grid(id, event) => {
                // A double click on an edge fits the column to what the
                // table holds now.
                let fit = match event {
                    crate::grid::Event::Resize(column, plancia_ui::table::Resize::Fit)
                    | crate::grid::Event::Bounded(column, _, plancia_ui::table::Resize::Fit, _) => {
                        self.grid_fit(id, column)
                    }
                    _ => None,
                };
                if self.grids.update(id, event, |_| fit)
                    && self.settings.set_table_widths(id.key(), self.grids.kept(id))
                {
                    self.save_settings()
                } else {
                    Task::none()
                }
            }
            Message::GridShift(held) => {
                self.grids.shift = held;
                Task::none()
            }
            Message::ToggleFavourite(context) => {
                let Some(entry) = self.catalog.get(&context) else { return Task::none() };
                let source = entry.source.clone();
                self.settings.toggle_favourite(&source, &context);
                self.save_settings()
            }
            Message::SettingsSaved(result) => {
                if let Err(error) = result {
                    self.notice = Some(format!("The settings could not be saved: {error}"));
                }
                Task::none()
            }
            Message::LoginsRead(kept) => self.logins_read(*kept),
            Message::LoginsSaved(result) => {
                match result {
                    Ok(place) => {
                        if let (plancia_core::vault::Place::File(why), true) = (&place, self.logins_place != place) {
                            self.notice = Some(format!(
                                "The keyring could not keep the logins ({why}): they are in logins.toml beside \
                                 the settings, readable by you alone."
                            ));
                        }
                        self.logins_place = place;
                    }
                    Err(error) => self.notice = Some(format!("The logins could not be saved: {error}")),
                }
                Task::none()
            }
            Message::DismissNotice => {
                self.notice = None;
                Task::none()
            }
            Message::CopyRepository => iced::clipboard::write(REPOSITORY.to_string()),
            Message::Window(WindowCmd::Close) => self.close_window(),
            Message::Window(command) => window::latest().and_then(move |id| match command {
                WindowCmd::Drag => window::drag(id),
                WindowCmd::Minimize => window::minimize(id, true),
                WindowCmd::ToggleMaximize => window::toggle_maximize(id),
                WindowCmd::Resize(direction) => window::drag_resize(id, direction),
                WindowCmd::Close => Task::none(),
            }),
            Message::CloseRequested => self.close_window(),
            Message::WindowOpened => {
                trace::mark("window opened");
                Task::none()
            }
            Message::Tray(event) => {
                use crate::tray::{Event, State};
                match event {
                    Event::Ready => {
                        trace::mark("tray ready");
                        self.tray = State::Ready;
                        Task::none()
                    }
                    Event::Unavailable(why) => {
                        self.tray = State::Unavailable(why);
                        // Without a tray nothing would bring a closed
                        // window back.
                        if self.window_open { Task::none() } else { self.show_window() }
                    }
                    Event::Show => self.show_window(),
                    Event::Quit => self.quit(),
                }
            }
            Message::SetCloseToTray(on) => {
                self.settings.close_to_tray = on;
                // The icon goes with the setting, and what it said with it.
                self.tray = Default::default();
                self.save_settings()
            }
            Message::WindowResized => window::latest().and_then(window::is_maximized).map(Message::Maximized),
            Message::Maximized(maximized) => {
                self.maximized = maximized;
                Task::none()
            }
            Message::Quit => self.quit(),
            Message::QuitAnswered(quit) => {
                self.quit_ask = false;
                if quit { iced::exit() } else { Task::none() }
            }
            Message::Shell(message) => self.update_shell(message),
            Message::OpenPalette => self.toggle_palette(),
            Message::Palette(event) => self.update_palette(event),
            Message::ShowRow(id, key) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let effect = tab.browser.open_when_listed(key, self.now);
                self.run(id, effect)
            }
            Message::SystemDark(dark) => {
                self.system_dark = dark;
                self.iced_theme = self.theme().iced_theme();
                Task::none()
            }
            Message::Frame => {
                if !self.first_frame_seen {
                    self.first_frame_seen = true;
                    trace::mark("first frame");
                }
                Task::none()
            }
            #[cfg(feature = "screenshot")]
            Message::Dev(msg) => devtools::update(self, msg),
        }
    }

    /// Open the window for the first time, with these settings, which
    /// are kept to open it again.
    pub fn open_window(&mut self, settings: window::Settings) -> Task<Message> {
        self.window = Some(settings.clone());
        self.window_open = true;
        let (_, open) = window::open(settings);
        // The desktop that started the app is told it is up, with the
        // window: that ends its busy pointer.
        let opened = open.then(|id| window::run(id, crate::startup::window_opened)).map(|()| Message::WindowOpened);
        Task::batch([opened, devtools::window_opened()])
    }

    /// Whether closing the window leaves the app in the system tray: the
    /// setting is on and the tray has the icon.
    pub fn closes_to_tray(&self) -> bool {
        self.settings.close_to_tray && self.tray == crate::tray::State::Ready
    }

    /// The `helm` commands that run right now, in any cluster, as "what
    /// in which cluster": `Upgrading web in lab`.
    pub(crate) fn helm_running(&self) -> Vec<String> {
        let running = self.tabs.iter().filter_map(|tab| {
            let run = tab.helm.as_ref().filter(|helm| helm.running)?.run.as_ref()?;
            Some(format!("{} in {}", run.title(), tab.context))
        });
        running.collect()
    }

    /// End the app. `helm` is a child of Plancia and ends with it, and a
    /// command cut off halfway can leave its release pending, which
    /// blocks later upgrades: while one runs, quitting asks first, with
    /// the window brought back if it was in the tray.
    fn quit(&mut self) -> Task<Message> {
        if self.helm_running().is_empty() {
            return iced::exit();
        }
        self.quit_ask = true;
        self.menu = None;
        self.rail_menu = None;
        self.palette = None;
        self.show_window()
    }

    /// The window was asked to close. With the tray to go to, only the
    /// window goes: the clusters stay connected and what runs goes on.
    /// Otherwise the app ends.
    fn close_window(&mut self) -> Task<Message> {
        if !self.closes_to_tray() {
            return self.quit();
        }
        self.window_open = false;
        trace::mark("window closed, staying in the tray");
        // What a Secret showed is hidden again: the window comes back
        // whenever, to whoever.
        for tab in &mut self.tabs {
            tab.browser.hide_secret_values();
        }
        // Nothing floats over a window that is not there.
        self.menu = None;
        self.rail_menu = None;
        self.palette = None;
        window::latest().and_then(window::close)
    }

    /// Bring the window back from the tray, or to the front if it is open.
    fn show_window(&mut self) -> Task<Message> {
        if self.window_open {
            return window::latest().and_then(window::gain_focus);
        }
        let Some(mut settings) = self.window.clone() else { return Task::none() };
        // As large as it was when it was closed.
        settings.size = self.shell.window_size().unwrap_or(settings.size);
        self.window_open = true;
        let (_, open) = window::open(settings);
        open.map(|_| Message::WindowOpened)
    }

    /// Focus the tab of `context`, opening and connecting it if needed.
    fn open(&mut self, context: String) -> Task<Message> {
        if let Some(tab) = self.tabs.iter().find(|t| t.context == context) {
            self.active = Active::Cluster(tab.id);
            return Task::none();
        }
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        // What was kept for this cluster and for the lists: the namespace
        // choice and the column layouts.
        let mut browser = Browser::default();
        let mut forwards = crate::forwards::Forwards::default();
        if let Some(entry) = self.catalog.get(&context) {
            browser.namespaces = self.settings.namespaces_of(&entry.source, &context).iter().cloned().collect();
            forwards = crate::forwards::Forwards::open(self.settings.forwards_of(&entry.source, &context));
        }
        browser.views = self.kept_views(&context);
        browser.pins = self.kept_pins(&context);
        let pins = crate::pins::Pins::open(&browser.pins);
        browser.layouts = self
            .settings
            .columns
            .iter()
            .map(|(kind, kept)| (kind.clone(), crate::browser::ColumnLayout::from_settings(kept)))
            .collect();
        let mut automations = crate::automations::Automations::open(self.automations_dir(), self.runs_dir(), &context);
        automations.set_limit(usize::from(self.settings.automation_runs), self.now);
        let gate = plancia_core::Gate::default();
        automations.gate = gate.clone();
        browser.recipes = automations.recipes();
        self.tabs.push(ClusterTab {
            id,
            context,
            section: Section::Cluster,
            state: ConnectionState::Disconnected,
            session: None,
            namespaces: Namespaces::NotLoaded,
            browser,
            overview: None,
            helm: None,
            argo: None,
            automations,
            dock: crate::dock::Dock::default(),
            forwards,
            pins,
            view_ask: None,
            access: crate::access::Access::default(),
            traffic: None,
            prometheus: Prometheus::Unknown,
            gate,
            create: None,
            after_discard: None,
            typed: String::new(),
            naming: false,
            history_asked: 0,
            request: 0,
            in_flight: None,
            connection: 0,
            discovery: None,
        });
        self.active = Active::Cluster(id);
        self.connect(id)
    }

    /// Write the namespace choice and the column layouts of a tab to the
    /// settings file, if the tab changed them.
    pub(crate) fn keep_view(&mut self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        if !std::mem::take(&mut tab.browser.unsaved) {
            return Task::none();
        }
        let mut changed = false;
        if let Some(entry) = self.catalog.get(&tab.context) {
            let chosen = tab.browser.namespaces.iter().cloned().collect();
            changed |= self.settings.set_namespaces(&entry.source, &tab.context, chosen);
        }
        for (kind, layout) in &tab.browser.layouts {
            changed |= self.settings.set_columns(kind, layout.to_settings());
        }
        if changed { self.save_settings() } else { Task::none() }
    }

    /// Make sure the sidebar group of `section` is open, if it is a group.
    pub(crate) fn open_group(&mut self, section: Section) -> Task<Message> {
        if section.is_group() && self.settings.set_sidebar_open(section.key(), true) {
            self.save_settings()
        } else {
            Task::none()
        }
    }

    fn set_appearance(&mut self, appearance: Appearance) -> Task<Message> {
        if self.appearance == appearance {
            return Task::none();
        }
        self.appearance = appearance;
        self.iced_theme = self.theme().iced_theme();
        self.save_settings()
    }

    /// Remember a kubeconfig file and show its contexts.
    fn add_kubeconfig(&mut self, path: PathBuf) -> Task<Message> {
        self.active = Active::Catalog;
        if self.settings.add_kubeconfig(path) {
            Task::batch([self.save_settings(), self.load_catalog()])
        } else {
            // Already in the list: read it again, in case it changed.
            self.load_catalog()
        }
    }

    /// Write the settings file on a blocking thread.
    pub(crate) fn save_settings(&mut self) -> Task<Message> {
        self.settings.theme = self.appearance;
        let Some(path) = self.settings_path.clone() else { return Task::none() };
        let settings = self.settings.clone();
        Task::perform(
            async move {
                match tokio::task::spawn_blocking(move || settings.save(&path)).await {
                    Ok(result) => result.map_err(|err| err.to_string()),
                    Err(err) => Err(err.to_string()),
                }
            },
            Message::SettingsSaved,
        )
    }

    /// Read the kubeconfig files, default and added, on a blocking thread.
    fn load_catalog(&self) -> Task<Message> {
        let extras = self.settings.kubeconfigs.clone();
        Task::perform(
            async move { tokio::task::spawn_blocking(move || Catalog::load_with_extras(&extras)).await.unwrap_or_default() },
            Message::CatalogLoaded,
        )
    }

    /// The folder of the automations: beside the settings file.
    fn automations_dir(&self) -> Option<PathBuf> {
        Some(self.settings_path.as_ref()?.parent()?.join("automations"))
    }

    /// The folder of the records of the runs: beside the settings file.
    fn runs_dir(&self) -> Option<PathBuf> {
        Some(self.settings_path.as_ref()?.parent()?.join("runs"))
    }

    pub fn settings_path(&self) -> Option<PathBuf> {
        self.settings_path.clone()
    }

    /// Whether this context is a favourite, by the file that defines it.
    pub fn is_favourite(&self, context: &str) -> bool {
        self.catalog.get(context).is_some_and(|entry| self.settings.is_favourite(&entry.source, context))
    }

    /// The clusters of the cluster bar, in order: every cluster of the
    /// catalog, the favourites first, each group as it was arranged
    /// (kubeconfig order until then).
    pub fn rail_contexts(&self) -> Vec<&str> {
        let entries = self.settings.arranged(self.catalog.entries().iter().collect(), |entry| {
            (entry.source.as_path(), entry.context.as_str())
        });
        let (favourites, others): (Vec<_>, Vec<_>) =
            entries.into_iter().partition(|entry| self.settings.is_favourite(&entry.source, &entry.context));
        let mut contexts: Vec<&str> =
            favourites.into_iter().chain(others).map(|entry| entry.context.as_str()).collect();
        // A tab whose context left the kubeconfig still has its tile.
        for tab in &self.tabs {
            if !contexts.contains(&tab.context.as_str()) {
                contexts.push(&tab.context);
            }
        }
        contexts
    }

    /// Close a tab: its session is dropped, requests in flight are aborted
    /// and the catalog entry goes back to Disconnected.
    fn close(&mut self, id: TabId) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let tab = self.tabs.remove(index);
        self.catalog.set_state(&tab.context, ConnectionState::Disconnected);
        if self.active == Active::Cluster(id) {
            // Focus the tab that took its place, else the one before, else the catalog.
            self.active = match self.tabs.get(index).or(index.checked_sub(1).and_then(|i| self.tabs.get(i))) {
                Some(next) => Active::Cluster(next.id),
                None => Active::Catalog,
            };
        }
    }

    fn connect(&mut self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        tab.request += 1;
        tab.connection += 1;
        tab.state = ConnectionState::Connecting;
        tab.session = None;
        tab.namespaces = Namespaces::NotLoaded;
        tab.discovery = None;
        tab.browser.disconnect();
        tab.forwards.disconnected();
        tab.pins.disconnected();
        tab.access.disconnected();
        tab.dock.reconnect();
        tab.overview = None;
        tab.helm = None;
        tab.argo = None;
        tab.traffic = None;
        self.catalog.set_state(&tab.context, ConnectionState::Connecting);

        let (catalog, context, options, request) =
            (self.catalog.clone(), tab.context.clone(), self.options, tab.request);
        let (task, handle) =
            Task::perform(async move { ClusterSession::connect(&catalog, &context, options).await }, move |result| {
                Message::Connected(id, request, result)
            })
            .abortable();
        tab.in_flight = Some(handle.abort_on_drop());
        task
    }

    fn load_namespaces(&mut self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        let Some(session) = tab.session.clone() else { return Task::none() };
        tab.request += 1;
        tab.namespaces = Namespaces::Loading;
        let request = tab.request;
        let (task, handle) = Task::perform(async move { session.namespaces().await }, move |result| {
            Message::NamespacesLoaded(id, request, result)
        })
        .abortable();
        tab.in_flight = Some(handle.abort_on_drop());
        task
    }
}

impl App {
    /// Ask the cluster what it serves.
    fn discover(&mut self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        let Some(session) = tab.session.clone() else { return Task::none() };
        tab.browser.api = Api::Loading;
        let connection = tab.connection;
        let (task, handle) = Task::perform(async move { session.discover().await }, move |result| {
            Message::ApiLoaded(id, connection, result)
        })
        .abortable();
        tab.discovery = Some(handle.abort_on_drop());
        task
    }

    /// Bring the cluster page's watches in line with what is on screen: it
    /// watches while the page shows, and reads the cluster's state at once
    /// when it opens.
    /// Do what the Argo CD section asks for: send its patches, and tell it
    /// how each went.
    fn run_argo(&mut self, id: TabId, effect: crate::argo::Effect) -> Task<Message> {
        use crate::argo::{Effect, Event};
        match effect {
            Effect::None => Task::none(),
            Effect::Patches(effects) => Task::batch(effects.into_iter().map(|effect| self.run_argo(id, effect))),
            Effect::Copy(text) => iced::clipboard::write(text),
            Effect::ShowDifference => {
                let compared = self.tabs.iter().find(|t| t.id == id).and_then(|tab| tab.argo.as_ref()?.compared());
                let stop =
                    compared.and_then(|compared| compared.stops().get(compared.at?).copied().map(|s| (compared, s)));
                match stop {
                    Some((compared, stop)) => iced::widget::operation::scroll_to(
                        crate::argo_view::diff_scroll_id(),
                        iced::widget::scrollable::AbsoluteOffset {
                            x: None,
                            y: Some(crate::argo_view::diff_offset(compared, stop)),
                        },
                    ),
                    None => Task::none(),
                }
            }
            Effect::Compare { key, request, server, known } => {
                let done = move |answer| Message::Argo(id, Event::Compared(request, answer));
                let tab = self.tabs.iter().find(|t| t.id == id);
                let Some(session) = tab.and_then(|tab| tab.session.clone()) else {
                    let said = "the cluster is not connected".to_string();
                    return Task::done(done(Err(plancia_argocd::server::Problem::Other(said))));
                };
                let login = match tab.and_then(|tab| self.catalog.get(&tab.context).map(|entry| (entry, tab))) {
                    Some((entry, tab)) => self.logins.argocd_of(&entry.source, &tab.context),
                    None => Default::default(),
                };
                Task::perform(
                    async move {
                        use plancia_argocd::{diff, server as argo};
                        let namespace = key.namespace.clone().unwrap_or_default();
                        let server = match server {
                            Some(server) => server,
                            None => argo::find(&session, &namespace).await?,
                        };
                        let (managed, known) =
                            argo::managed_resources(&session, &server, &login, known, &namespace, &key.name).await?;
                        Ok((diff::compare(&managed, diff::CONTEXT), server, known))
                    },
                    done,
                )
            }
            Effect::Patch { key, patch, action, pending } => {
                let done = move |result| Message::Argo(id, Event::Done(pending, result));
                let tab = self.tabs.iter().find(|t| t.id == id);
                let session = tab.and_then(|tab| tab.session.clone());
                let kind = tab.and_then(|tab| tab.argo.as_ref()).and_then(|argo| argo.kind.clone());
                let (Some(session), Some(kind)) = (session, kind) else {
                    // Said, not dropped: the button would wait forever.
                    return Task::done(done(Err(format!("could not {action}: the cluster is not connected"))));
                };
                Task::perform(
                    async move {
                        let patched = session.patch(&kind, &key, &patch, &action).await;
                        patched.map(|object| object.metadata.resource_version).map_err(|err| err.to_string())
                    },
                    done,
                )
            }
        }
    }

    pub(crate) fn sync_overview(&mut self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        // The Helm section watches Helm's Secrets while it shows.
        match (tab.section, &tab.browser.store, &tab.browser.api) {
            (Section::Helm, Some(store), Api::Loaded(catalog)) if tab.helm.is_none() => {
                let mut helm = crate::helm::Helm::open(store, catalog);
                helm.rebuild(&tab.browser.namespaces);
                tab.helm = Some(helm);
            }
            (Section::Helm, ..) => {}
            // Away from the section its watch is let go, unless a helm
            // command runs or its page was not put away.
            _ if tab.helm.as_ref().is_some_and(crate::helm::Helm::is_busy) => {}
            _ => tab.helm = None,
        }
        // And the Argo CD section its Applications.
        match (tab.section, &tab.browser.store, &tab.browser.api) {
            (Section::ArgoCd, Some(store), Api::Loaded(catalog)) if tab.argo.is_none() => {
                tab.argo = Some(crate::argo::Argo::open(store, catalog));
            }
            (Section::ArgoCd, ..) => {}
            // Away from the section its watch is let go, unless something
            // that was asked for is still followed there.
            _ => {
                if tab.argo.as_ref().is_some_and(|argo| !argo.is_busy()) {
                    tab.argo = None;
                }
            }
        }
        // The Traffic paths view watches the entry points and what is
        // behind them while it shows.
        match (tab.section, &tab.browser.store, &tab.browser.api) {
            (Section::TrafficPaths, Some(store), Api::Loaded(catalog)) if tab.traffic.is_none() => {
                tab.traffic = Some(crate::traffic::Traffic::open(store, catalog, &tab.browser.namespaces));
            }
            (Section::TrafficPaths, ..) => {}
            _ => tab.traffic = None,
        }
        match (tab.section, &tab.browser.store, &tab.browser.api) {
            (Section::Cluster, Some(store), Api::Loaded(catalog)) if tab.overview.is_none() => {
                tab.overview = Some(crate::overview::Overview::open(store, catalog));
                Task::batch([self.poll(id), self.cluster_history(id)])
            }
            (Section::Cluster, ..) => Task::none(),
            _ => {
                tab.overview = None;
                Task::none()
            }
        }
    }

    /// Bring what the fleet page holds in line with what is on screen and
    /// with the clusters that are open: it watches the nodes and the pods
    /// of every connected cluster while it shows, and lets them go when it
    /// does not. A cluster that just joined is asked what its nodes use.
    fn sync_fleet(&mut self) -> Option<Task<Message>> {
        if self.active != Active::Fleet {
            self.fleet = None;
            return None;
        }
        let fleet = self.fleet.get_or_insert_default();
        // A cluster that was closed or connects again starts over.
        let tabs = &self.tabs;
        fleet.members.retain(|id, member| {
            tabs.iter().any(|tab| tab.id == *id && tab.connection == member.connection && tab.browser.store.is_some())
        });
        let mut joined = Vec::new();
        for tab in &self.tabs {
            let (Some(store), Api::Loaded(catalog)) = (&tab.browser.store, &tab.browser.api) else { continue };
            fleet.members.entry(tab.id).or_insert_with(|| {
                joined.push(tab.id);
                crate::fleet::Member::open(store, catalog, tab.connection)
            });
        }
        (!joined.is_empty()).then(|| Task::batch(joined.into_iter().map(|id| self.fleet_poll(id))))
    }

    /// Ask metrics-server what the nodes of a cluster use, for the fleet
    /// page.
    fn fleet_poll(&self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else { return Task::none() };
        let (Some(session), connection) = (tab.session.clone(), tab.connection) else { return Task::none() };
        Task::perform(async move { session.node_metrics().await.map_err(|err| err.to_string()) }, move |usage| {
            Message::Fleet(crate::fleet::Event::Polled(id, connection, usage))
        })
    }

    fn update_fleet(&mut self, event: crate::fleet::Event) -> Task<Message> {
        use crate::fleet::{Event, Target};
        match event {
            Event::Show => {
                self.active = Active::Fleet;
                Task::none()
            }
            Event::Poll => {
                let Some(fleet) = &self.fleet else { return Task::none() };
                Task::batch(fleet.members.keys().map(|id| self.fleet_poll(*id)))
            }
            Event::Polled(id, connection, usage) => {
                if let Some(member) = self.fleet.as_mut().and_then(|fleet| fleet.members.get_mut(&id))
                    && member.connection == connection
                {
                    member.read(usage);
                }
                Task::none()
            }
            Event::Go(id, target) => {
                let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
                self.active = Active::Cluster(id);
                // The list of nodes whole; the pods filtered to those
                // that fail, were OOM-killed or are pending.
                let (section, kind, filter) = match target {
                    Target::Overview => return self.update(Message::SelectSection(id, Section::Cluster)),
                    Target::Nodes => (Section::Nodes, "Node", ""),
                    Target::Failing => (Section::Workloads, "Pod", crate::browser::FAILING_FILTER),
                    Target::OomKilled => (Section::Workloads, "Pod", crate::browser::OOM_FILTER),
                    Target::Pending => (Section::Workloads, "Pod", crate::browser::PENDING_FILTER),
                };
                // The page counts the pods of the whole cluster: the list
                // shows every namespace, so that it holds what was counted.
                let everywhere = if kind == "Pod" && !tab.browser.namespaces.is_empty() {
                    self.update(Message::Browse(id, Action::ShowNamespaces(Vec::new())))
                } else {
                    Task::none()
                };
                let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return everywhere };
                // A cluster that cannot list the kind shows its page.
                let Some(found) = tab.browser.catalog().and_then(|catalog| catalog.find("", kind)).cloned() else {
                    return Task::batch([everywhere, self.update(Message::SelectSection(id, Section::Cluster))]);
                };
                tab.browser.filter = filter.to_string();
                Task::batch([everywhere, self.update(Message::OpenKind(id, section, found))])
            }
        }
    }

    /// Read metrics-server and the readiness checks of a cluster.
    fn poll(&mut self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id && t.overview.is_some()) else { return Task::none() };
        let (Some(session), connection) = (tab.session.clone(), tab.connection) else { return Task::none() };
        Task::perform(
            async move {
                let (metrics, ready) = tokio::join!(session.metrics(), session.ready_checks());
                crate::overview::Reading {
                    metrics: metrics.map_err(|err| err.to_string()),
                    ready: ready.map_err(|err| err.to_string()),
                }
            },
            move |reading| Message::Polled(id, connection, reading),
        )
    }

    /// Find the Prometheus of a tab's cluster: where the user said it is,
    /// or among the Services of the cluster.
    pub(crate) fn find_prometheus(&mut self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        let Some(session) = tab.session.clone() else { return Task::none() };
        let said = match self.catalog.get(&tab.context) {
            Some(entry) => self.settings.prometheus_of(&entry.source, &tab.context).to_string(),
            None => String::new(),
        };
        let connection = tab.connection;
        tab.history_asked = 0;
        match said.as_str() {
            "" => {
                tab.prometheus = Prometheus::Looking;
                Task::perform(
                    async move { session.find_prometheus().await.map_err(|err| err.to_string()) },
                    move |found| Message::PrometheusFound(id, connection, found),
                )
            }
            "off" => {
                tab.prometheus = Prometheus::Off;
                Task::none()
            }
            given => {
                let found = plancia_core::prometheus::Source::parse(given)
                    .map(Some)
                    .ok_or_else(|| format!("{given} is neither an address nor namespace/service:port"));
                Task::done(Message::PrometheusFound(id, connection, found))
            }
        }
    }

    /// The login of the Prometheus of a tab's cluster.
    fn prometheus_login(&self, context: &str) -> plancia_core::prometheus::Login {
        match self.catalog.get(context) {
            Some(entry) => self.logins.prometheus_of(&entry.source, context),
            None => Default::default(),
        }
    }

    /// Read the histories a tab shows again: the cluster page's, and
    /// that of the object in its side panel.
    pub(crate) fn ask_usage_again(&mut self, id: TabId) -> Task<Message> {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.browser.usage_again();
        }
        Task::batch([self.cluster_history(id), self.run(id, Effect::None)])
    }

    /// Ask the keyring for the logins, at startup.
    pub(crate) fn read_logins(&self) -> Task<Message> {
        let (Some(vault), Some(file)) = (self.vault.clone(), self.logins_file()) else { return Task::none() };
        Task::perform(
            async move {
                let read = move || plancia_core::vault::load(Ok(&*vault), &file);
                tokio::task::spawn_blocking(read).await.unwrap_or_else(|err| plancia_core::vault::Kept {
                    place: plancia_core::vault::Place::File(format!("it could not be asked ({err})")),
                    ..Default::default()
                })
            },
            |kept| Message::LoginsRead(Box::new(kept)),
        )
    }

    /// The keyring answered: its logins are the ones used from now on,
    /// and a cluster whose login is another now asks Prometheus again.
    fn logins_read(&mut self, kept: plancia_core::vault::Kept) -> Task<Message> {
        use plancia_core::vault::Place;
        let before: Vec<_> = self.tabs.iter().map(|tab| (tab.id, self.prometheus_login(&tab.context))).collect();
        let unkept = std::mem::take(&mut self.logins_unkept);
        // A keyring that could not be asked at all brings no logins:
        // those of the file stay.
        let unasked = matches!(kept.place, Place::File(_)) && kept.logins.is_empty();
        self.logins = match (unkept, unasked) {
            (_, true) => self.logins.clone(),
            (true, false) => kept.logins.with(&self.logins),
            (false, false) => kept.logins,
        };
        self.logins_place = kept.place;
        if let Some(warning) = kept.warning {
            self.notice = Some(match self.notice.take() {
                Some(notice) => format!("{notice}; {warning}"),
                None => warning,
            });
        }
        if kept.moved > 0 {
            let said = match kept.moved {
                1 => "Moved 1 login from logins.toml into the keyring".to_string(),
                moved => format!("Moved {moved} logins from logins.toml into the keyring"),
            };
            self.shell.toasts.push(plancia_ui::toast::Kind::Success, said, self.now);
        }
        let again: Vec<TabId> = before
            .into_iter()
            .filter(|(id, login)| self.tab(*id).is_some_and(|tab| self.prometheus_login(&tab.context) != *login))
            .map(|(id, _)| id)
            .collect();
        let mut tasks: Vec<Task<Message>> = again.into_iter().map(|id| self.find_prometheus(id)).collect();
        if unkept {
            tasks.push(self.save_logins());
        }
        Task::batch(tasks)
    }

    /// The logins file beside the settings.
    fn logins_file(&self) -> Option<PathBuf> {
        self.settings_path().map(|path| plancia_core::Logins::path_beside(&path))
    }

    /// Keep the logins after one changed: in the keyring, or in the
    /// logins file where there is none.
    pub(crate) fn save_logins(&mut self) -> Task<Message> {
        let Some(file) = self.logins_file() else { return Task::none() };
        if self.logins_place == plancia_core::vault::Place::Asking {
            self.logins_unkept = true;
            return Task::none();
        }
        let (logins, place, vault) = (self.logins.clone(), self.logins_place.clone(), self.vault.clone());
        Task::perform(
            async move {
                let save = move || plancia_core::vault::save(&logins, &place, vault.as_deref(), &file);
                match tokio::task::spawn_blocking(save).await {
                    Ok(result) => result,
                    Err(err) => Err(err.to_string()),
                }
            },
            Message::LoginsSaved,
        )
    }

    /// Ask Prometheus for the cluster's history, while the cluster page
    /// shows and there is a Prometheus.
    fn cluster_history(&mut self, id: TabId) -> Task<Message> {
        let now = object::now();
        let range = self.usage_range;
        let login = match self.tabs.iter().find(|t| t.id == id) {
            Some(tab) => self.prometheus_login(&tab.context),
            None => return Task::none(),
        };
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.overview.is_some()) else {
            return Task::none();
        };
        let (Some(session), Some(source)) = (tab.session.clone(), tab.prometheus.source().cloned()) else {
            return Task::none();
        };
        tab.history_asked = self.now;
        let connection = tab.connection;
        Task::perform(
            async move {
                let subject = plancia_core::prometheus::Subject::Cluster;
                session.usage_history(&source, &login, &subject, range, now).await
            },
            move |usage| Message::UsageLoaded(id, connection, None, usage),
        )
    }

    /// Start what a change to a tab's browser asks for, and read the
    /// events of the object in its side panel when they are due, and its
    /// history when the cluster has a Prometheus.
    pub(crate) fn run(&mut self, id: TabId, effect: Effect) -> Task<Message> {
        let now = self.now;
        let range = self.usage_range;
        let login = match self.tabs.iter().find(|t| t.id == id) {
            Some(tab) => self.prometheus_login(&tab.context),
            None => Default::default(),
        };
        let usage = match self.tabs.iter_mut().find(|t| t.id == id) {
            Some(tab) => match (tab.prometheus.source().cloned(), tab.session.clone()) {
                (Some(source), Some(session)) => match tab.browser.usage_due() {
                    Some((kind, key, subject)) => {
                        let (connection, at) = (tab.connection, object::now());
                        Task::perform(
                            async move { session.usage_history(&source, &login, &subject, range, at).await },
                            move |usage| Message::UsageLoaded(id, connection, Some((kind.clone(), key.clone())), usage),
                        )
                    }
                    None => Task::none(),
                },
                _ => Task::none(),
            },
            None => Task::none(),
        };
        let events = match self.tabs.iter_mut().find(|t| t.id == id) {
            Some(tab) => match (tab.browser.events_due(now), tab.session.clone()) {
                (Some((kind, key)), Some(session)) => {
                    let connection = tab.connection;
                    Task::perform(
                        async move {
                            let events = session.events_for(&kind, &key).await;
                            (kind, key, events)
                        },
                        move |(kind, key, events)| Message::EventsLoaded(id, connection, kind, key, events),
                    )
                }
                _ => Task::none(),
            },
            None => Task::none(),
        };
        Task::batch([self.run_effect(id, effect), events, usage])
    }

    /// Something happened in the Access view of a cluster.
    pub(crate) fn update_access(&mut self, id: TabId, event: crate::access::Event) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        // Showing a subject goes to the view, which reads the roles if
        // it has not yet.
        let shows = matches!(event, crate::access::Event::Show(_));
        let effect = tab.access.update(event, tab.browser.catalog());
        if shows && tab.section != Section::Access {
            let moved = self.update(Message::SelectSection(id, Section::Access));
            return Task::batch([self.run_access(id, effect), moved]);
        }
        self.run_access(id, effect)
    }

    /// Do what the Access view of a cluster asks for. Everything it
    /// sends to the cluster is a read or an access review: a question
    /// the API server answers without storing anything.
    fn run_access(&mut self, id: TabId, effect: crate::access::Effect) -> Task<Message> {
        use crate::access::{Effect, Event, Snapshot};
        let session = self.tab(id).and_then(|tab| tab.session.clone());
        match (effect, session) {
            (Effect::None, _) => Task::none(),
            (Effect::FocusName, _) => operation::focus(crate::access_view::NAME_ID),
            (Effect::FocusQuestion, _) => operation::focus(crate::access_view::RESOURCE_ID),
            (Effect::Open(object), _) => {
                let group = plancia_core::access::RBAC.to_string();
                let key = ObjKey::new(object.namespace.as_deref(), &object.name);
                self.update(Message::OpenObject(id, group, object.kind.to_string(), key))
            }
            (_, None) => Task::none(),
            (Effect::Load(run), Some(session)) => Task::perform(
                async move {
                    let (rbac, accounts, me) =
                        tokio::join!(session.rbac(), session.service_accounts(), session.whoami());
                    Snapshot {
                        rbac,
                        accounts: accounts.map_err(|err| err.to_string()),
                        me: me.map_err(|err| err.to_string()),
                    }
                },
                move |snapshot| Message::Access(id, Event::Loaded(run, Arc::new(snapshot))),
            ),
            (Effect::OwnRules(run, namespace), Some(session)) => {
                let asked = namespace.clone();
                Task::perform(
                    async move { session.own_rules(&asked).await.map_err(|err| err.to_string()) },
                    move |rules| Message::Access(id, Event::OwnRules(run, namespace.clone(), rules)),
                )
            }
            (Effect::Review(run, who, query), Some(session)) => Task::perform(
                async move { session.can(who.as_ref(), &query).await.map_err(|err| err.to_string()) },
                move |verdict| Message::Access(id, Event::Answered(run, verdict)),
            ),
        }
    }

    /// Something happened to the port-forwards of a cluster.
    pub(crate) fn update_forwards(&mut self, id: TabId, event: crate::forwards::Event) -> Task<Message> {
        let cluster = match self.tab(id) {
            Some(tab) => self.cluster_label(&tab.context),
            None => return Task::none(),
        };
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        let effect = tab.forwards.update(event, &cluster, &mut self.shell.toasts, self.now);
        // What is kept of them goes to the settings file.
        let mut saved = Task::none();
        if std::mem::take(&mut tab.forwards.unsaved) {
            let kept = tab.forwards.saved();
            let context = tab.context.clone();
            if let Some(source) = self.catalog.get(&context).map(|entry| entry.source.clone())
                && self.settings.set_forwards(&source, &context, kept)
            {
                saved = self.save_settings();
            }
        }
        Task::batch([self.run_forwards(id, effect), saved])
    }

    /// Do what the port-forwards of a cluster ask for.
    fn run_forwards(&mut self, id: TabId, effect: crate::forwards::Effect) -> Task<Message> {
        use crate::forwards::{Effect, Event};
        match effect {
            Effect::None => Task::none(),
            Effect::Copy(text) => iced::clipboard::write(text),
            Effect::Open(url) => match crate::forwards::open_in_browser(&url) {
                Ok(()) => Task::none(),
                Err(reason) => self.update_forwards(id, Event::NotOpened(reason)),
            },
            Effect::Start { id: forward, run, target, port, local } => {
                let Some(session) = self.tab(id).and_then(|tab| tab.session.clone()) else { return Task::none() };
                Task::perform(async move { session.forward_to(&target, port, local).await }, move |result| {
                    Message::Forwards(id, Event::Started(forward, run, result.map_err(|err| err.to_string())))
                })
            }
            // Its changes arrive for as long as it runs; the stream ends
            // when it is stopped.
            Effect::Follow(forward, run, running) => {
                Task::run(running.updates(), move |status| Message::Forwards(id, Event::Status(forward, run, status)))
            }
        }
    }

    /// What the user did with the dock of a cluster.
    fn update_dock(&mut self, id: TabId, event: crate::dock::Event) -> Task<Message> {
        use crate::dock::Event;
        let room = self.dock_room();
        match &event {
            // The height is the app's: every cluster's dock has it.
            // It is written to the settings when a drag ends, on a reset
            // and on a step of the keys.
            Event::Edge(edge) => {
                use plancia_ui::dock::Event as Edge;
                let ended = match edge {
                    Edge::Drop => self.dock.is_dragging(),
                    Edge::Reset | Edge::Step(_) => true,
                    Edge::Hover(_) | Edge::Grab | Edge::Drag(_) => false,
                };
                self.dock.update(*edge, room);
                let height = self.dock.height().round() as u16;
                if !ended || height == self.settings.dock_height {
                    return Task::none();
                }
                self.settings.dock_height = height;
                return self.save_shell_settings();
            }
            // Scrolling a log does not move the keyboard, and the press
            // that started a selection already did.
            Event::Logs(
                _,
                crate::browser::logs::Event::Scrolled(_)
                | crate::browser::logs::Event::Release
                | crate::browser::logs::Event::Edge(_)
                | crate::browser::logs::Event::AutoScroll
                | crate::browser::logs::Event::Pick(plancia_ui::log::Pick {
                    kind: plancia_ui::log::PickKind::Extend,
                    ..
                }),
            ) => {}
            _ => self.focus_dock(),
        }
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        // The tab of Create resource asks before a typed text goes.
        if matches!(&event, Event::Close(open) if tab.dock.create_tab() == Some(*open)) {
            return self.update_create(id, crate::create::Event::Close);
        }
        let effect = tab.dock.update(event, &tab.context);
        self.run_dock(id, effect)
    }

    /// The height of the area a cluster's page and its dock share.
    pub(crate) fn dock_room(&self) -> f32 {
        self.shell.window_height() - TITLE_BAR - BORDER_WIDTH
    }

    /// Start what a change to a cluster's dock asks for. What is about
    /// the content on screen is dropped for a cluster that is not shown.
    pub(crate) fn run_dock(&mut self, id: TabId, effect: crate::dock::Effect) -> Task<Message> {
        use crate::dock::Effect;
        let shown = self.active == Active::Cluster(id);
        match effect {
            Effect::None => Task::none(),
            Effect::Copy(text) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.browser.toasts.push(plancia_ui::toast::Kind::Success, "Copied".to_string(), self.now);
                }
                iced::clipboard::write(text)
            }
            // To the last line, without moving sideways: a snap to the end
            // would show the ends of the lines instead of their starts.
            Effect::FollowLog if shown => operation::scroll_to(log_id(), AbsoluteOffset { x: None, y: Some(f32::MAX) }),
            Effect::FocusShell(terminal) if shown => iced_term::TerminalView::focus(terminal),
            // The text comes back to the dock, which writes it to the
            // shell as a paste.
            Effect::ReadClipboard(dock) => {
                iced::clipboard::read().map(move |text| Message::Dock(id, crate::dock::Event::Pasted(dock, text)))
            }
            Effect::FocusCreate if shown => {
                let create = self.tabs.iter().find(|t| t.id == id).and_then(|tab| tab.create.as_ref());
                create.map_or_else(Task::none, |create| operation::focus(create.editor.ids().text))
            }
            // A drag held at an edge of the log scrolls it under the pointer.
            Effect::ScrollLog(x, y) if shown => operation::scroll_by(log_id(), AbsoluteOffset { x, y }),
            Effect::FollowLog | Effect::FocusShell(_) | Effect::FocusCreate | Effect::ScrollLog(..) => Task::none(),
            // The saved searches and the highlights are in the settings,
            // the same for every log of every cluster.
            Effect::SaveSearch(search) => {
                let name = search.name.clone();
                if !self.settings.save_log_search(search) {
                    return Task::none();
                }
                self.shell.toasts.push(plancia_ui::toast::Kind::Success, format!("Saved search {name}"), self.now);
                self.save_shell_settings()
            }
            Effect::RemoveSearch(name) => {
                if !self.settings.remove_log_search(&name) {
                    return Task::none();
                }
                self.save_shell_settings()
            }
            Effect::Highlight(edit) => {
                if !edit.apply(&mut self.settings.log_highlights) {
                    return Task::none();
                }
                self.log_marker = plancia_core::Marker::new(&self.settings.log_highlights);
                self.save_shell_settings()
            }
            Effect::ExportLog(dock) => {
                let Some(open) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.dock.tab(dock)) else {
                    return Task::none();
                };
                let zone = plancia_core::logs::Zone::local();
                let name = plancia_core::logs::export::file_name(&open.title, plancia_core::logs::now(), &zone);
                Task::perform(
                    async move {
                        let mut dialog = rfd::AsyncFileDialog::new()
                            .set_title("Save the log")
                            .set_file_name(name)
                            .add_filter("Log as text", &["log", "txt"])
                            .add_filter("JSON Lines", &["jsonl", "ndjson", "json"])
                            .add_filter("All files", &["*"]);
                        if let Some(home) = std::env::home_dir() {
                            dialog = dialog.set_directory(home);
                        }
                        dialog.save_file().await.map(|file| file.path().to_path_buf())
                    },
                    move |picked| Message::LogExportPicked(id, dock, picked),
                )
            }
        }
    }

    /// Write the lines that show in the log of a tab of a cluster's
    /// dock to `path`, in the format its name asks for. The lines are
    /// taken as they are now; the file is written off the window's thread.
    fn export_log(&mut self, id: TabId, dock: crate::dock::DockId, path: PathBuf) -> Task<Message> {
        use plancia_core::logs::export;
        let Some(logs) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.dock.tab(dock)).and_then(|t| t.logs())
        else {
            return Task::none();
        };
        let mut bytes = Vec::new();
        let lines = match logs.export(&mut bytes, export::Format::of(&path)) {
            Ok(lines) => lines,
            Err(error) => return Task::done(Message::LogExported(Err(error.to_string()))),
        };
        Task::perform(
            async move {
                let to = path.clone();
                let written = tokio::task::spawn_blocking(move || std::fs::write(&to, bytes)).await;
                match written {
                    Ok(Ok(())) => Ok((lines, path)),
                    Ok(Err(error)) => Err(format!("The log could not be saved to {}: {error}", path.display())),
                    Err(error) => Err(format!("The log could not be saved to {}: {error}", path.display())),
                }
            },
            Message::LogExported,
        )
    }

    /// Something happened in the files tab `dock` of a cluster: apply
    /// it and start what it asks for.
    pub(crate) fn update_files(
        &mut self,
        id: TabId,
        dock: crate::dock::DockId,
        event: crate::files::Event,
    ) -> Task<Message> {
        let Some(files) = self.tabs.iter_mut().find(|t| t.id == id).and_then(|tab| tab.dock.files_mut(dock)) else {
            return Task::none();
        };
        let effects = files.update(event);
        self.run_files(id, dock, effects)
    }

    fn run_files(&mut self, id: TabId, dock: crate::dock::DockId, effects: Vec<crate::files::Effect>) -> Task<Message> {
        let tasks: Vec<_> = effects.into_iter().map(|effect| self.run_file_effect(id, dock, effect)).collect();
        Task::batch(tasks)
    }

    /// Start what a files tab asks for: a request to the cluster, a file
    /// dialog, a copy.
    fn run_file_effect(&mut self, id: TabId, dock: crate::dock::DockId, effect: crate::files::Effect) -> Task<Message> {
        use crate::files::{Effect, Event, Outcome};
        use plancia_core::files::{FilesError, Moved};
        let reply = move |event| Message::Files(id, dock, event);
        let shown = self.active == Active::Cluster(id);
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
        let Some(place) = tab.dock.tab(dock).and_then(|open| open.files()).map(|files| files.place.clone()) else {
            return Task::none();
        };
        let session = tab.session.clone();
        let offline = || FilesError::Failed("the cluster is not connected".to_string());
        // Progress is told ten times a second at most: a fast copy
        // would otherwise send a message for every block.
        fn paced(mut tell: impl FnMut(Moved) + Send) -> impl FnMut(Moved) + Send {
            let mut last: Option<std::time::Instant> = None;
            move |moved| {
                if last.is_none_or(|last| last.elapsed() >= std::time::Duration::from_millis(100)) {
                    last = Some(std::time::Instant::now());
                    tell(moved);
                }
            }
        }
        match effect {
            Effect::List(path, request) => Task::perform(
                async move {
                    match session {
                        Some(session) => session.list_dir(&place, &path).await,
                        None => Err(offline()),
                    }
                },
                move |listed| reply(Event::Listed(request, listed)),
            ),
            Effect::Read(path) => {
                let asked = path.clone();
                Task::perform(
                    async move {
                        match session {
                            Some(session) => session.read_text(&place, &path, crate::files::PREVIEW_LIMIT).await,
                            None => Err(offline()),
                        }
                    },
                    move |read| reply(Event::Read(asked.clone(), read)),
                )
            }
            Effect::PickSave { path, name, directory, size } => Task::perform(
                async move {
                    let mut dialog = rfd::AsyncFileDialog::new();
                    if let Some(home) = std::env::home_dir() {
                        dialog = dialog.set_directory(home);
                    }
                    let to = if directory {
                        // The directory is made inside the folder chosen.
                        dialog.set_title(format!("Download {name} into a folder")).pick_folder().await
                    } else {
                        dialog.set_title(format!("Save {name}")).set_file_name(name).save_file().await
                    };
                    Event::SavePicked { path, directory, size, to: to.map(|file| file.path().to_path_buf()) }
                },
                reply,
            ),
            Effect::PickUpload { folder } => Task::perform(
                async move {
                    let mut dialog = rfd::AsyncFileDialog::new();
                    if let Some(home) = std::env::home_dir() {
                        dialog = dialog.set_directory(home);
                    }
                    let picked: Vec<PathBuf> = if folder {
                        let picked = dialog.set_title("Upload a folder").pick_folder().await;
                        picked.into_iter().map(|folder| folder.path().to_path_buf()).collect()
                    } else {
                        let picked = dialog.set_title("Upload files").pick_files().await;
                        picked.into_iter().flatten().map(|file| file.path().to_path_buf()).collect()
                    };
                    Event::UploadPicked(picked)
                },
                reply,
            ),
            Effect::AskUpload { dir, sources, replaced } => {
                // Asked here as well as where the copy is sent: the
                // question must not come up for what will be refused.
                if let Err(refused) = tab.gate.allow(&format!("copy files into {dir} in {place}")) {
                    let said = plancia_ui::widget::sentence(format!("{refused}."));
                    self.shell.toasts.push(plancia_ui::toast::Kind::Failure, said, self.now);
                    return Task::none();
                }
                let effect = tab.browser.ask_upload(dock, &place, dir, sources, &replaced, self.now);
                self.run(id, effect)
            }
            Effect::Download { transfer, path, directory, to } => {
                let Some(session) = session else {
                    return Task::done(reply(Event::Finished(transfer, Err(offline().to_string()))));
                };
                let stream = iced::stream::channel(32, async move |mut out: mpsc::Sender<Event>| {
                    let mut sender = out.clone();
                    let mut progress = paced(move |moved| {
                        let _ = sender.try_send(Event::Progress(transfer, moved));
                    });
                    let ended = session.download(&place, &path, directory, &to, &mut progress).await;
                    let ended = ended
                        .map(|done| Outcome { moved: done.moved, left_out: done.left_out })
                        .map_err(|error| error.to_string());
                    let _ = out.send(Event::Finished(transfer, ended)).await;
                });
                let (task, handle) = Task::run(stream, reply).abortable();
                if let Some(files) = tab.dock.files_mut(dock) {
                    files.hold(transfer, handle);
                }
                task
            }
            Effect::Upload { transfer, dir, sources } => {
                let Some(session) = session else {
                    return Task::done(reply(Event::Finished(transfer, Err(offline().to_string()))));
                };
                let stream = iced::stream::channel(32, async move |mut out: mpsc::Sender<Event>| {
                    // How much there is to send, for the bar.
                    let measured = sources.clone();
                    let total = tokio::task::spawn_blocking(move || plancia_core::files::tar::measure(&measured)).await;
                    if let Ok(Ok(total)) = total {
                        let _ = out.send(Event::Total(transfer, total)).await;
                    }
                    let mut sender = out.clone();
                    let mut progress = paced(move |moved| {
                        let _ = sender.try_send(Event::Progress(transfer, moved));
                    });
                    let ended = session.upload(&place, &dir, &sources, &mut progress).await;
                    let ended =
                        ended.map(|moved| Outcome { moved, left_out: Vec::new() }).map_err(|error| error.to_string());
                    let _ = out.send(Event::Finished(transfer, ended)).await;
                });
                let (task, handle) = Task::run(stream, reply).abortable();
                if let Some(files) = tab.dock.files_mut(dock) {
                    files.hold(transfer, handle);
                }
                task
            }
            Effect::Toast(kind, text) => {
                self.shell.toasts.push(kind, text, self.now);
                Task::none()
            }
            Effect::ScrollTop if shown => {
                operation::scroll_to(crate::files_view::list_id(), AbsoluteOffset { x: None, y: Some(0.0) })
            }
            Effect::ScrollPreview(y) if shown => {
                operation::scroll_by(crate::files_view::preview_id(), AbsoluteOffset { x: 0.0, y })
            }
            Effect::ScrollTo(y) if shown => {
                operation::scroll_to(crate::files_view::list_id(), AbsoluteOffset { x: None, y: Some(y) })
            }
            Effect::FocusPath if shown => {
                self.focus_dock();
                Task::batch([
                    operation::focus(crate::files_view::PATH_ID),
                    operation::select_all(crate::files_view::PATH_ID),
                ])
            }
            Effect::ScrollTop | Effect::ScrollPreview(_) | Effect::ScrollTo(_) | Effect::FocusPath => Task::none(),
        }
    }

    fn run_effect(&mut self, id: TabId, effect: Effect) -> Task<Message> {
        // What needs no cluster first.
        let effect = match effect {
            Effect::None => return Task::none(),
            Effect::Copy(text) => return iced::clipboard::write(text),
            Effect::ScrollYaml(y) => {
                return operation::scroll_by(yaml_id(), iced::widget::scrollable::AbsoluteOffset { x: 0.0, y });
            }
            Effect::FocusPicker => return operation::focus(picker::SEARCH_ID),
            Effect::FocusFilter => return operation::focus(crate::browser_view::FILTER_ID),
            Effect::FocusEditor => return operation::focus(plancia_ui::code::EDITOR_ID),
            Effect::Focus(widget) => return operation::focus(widget),
            Effect::Editor(effect) => {
                let editor = self.tabs.iter().find(|t| t.id == id).and_then(|tab| tab.browser.editor());
                return editor.map_or_else(Task::none, |editor| editor.task(effect));
            }
            Effect::OpenLogs(title, sources) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let effect = tab.dock.open_logs(title, sources);
                self.focus_dock();
                return self.run_dock(id, effect);
            }
            Effect::OpenShell(title, pod, container) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                // The shell runs in a process of its own, which knows
                // nothing of the tab: the gate is asked here.
                if let Err(refused) = tab.gate.allow(&format!("open a shell in {container} of {pod}")) {
                    let said = plancia_ui::widget::sentence(format!("{refused}."));
                    tab.browser.toasts.push(plancia_ui::toast::Kind::Failure, said, self.now);
                    return Task::none();
                }
                let effect = tab.dock.open_shell(&tab.context, title, pod, container);
                self.focus_dock();
                return self.run_dock(id, effect);
            }
            Effect::OpenFiles(title, pod, container) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let place = plancia_core::files::Place { pod, container };
                let opened = tab.dock.open_files(title, place);
                self.focus_dock();
                return match opened {
                    Some((dock, effects)) => self.run_files(id, dock, effects),
                    None => Task::none(),
                };
            }
            Effect::NodeShell(node) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                // As for a shell in a container: the process that makes
                // the pod knows nothing of the tab, so the gate is asked here.
                if let Err(refused) = tab.gate.allow(&format!("open a shell on node {node}")) {
                    let said = plancia_ui::widget::sentence(format!("{refused}."));
                    tab.browser.toasts.push(plancia_ui::toast::Kind::Failure, said, self.now);
                    return Task::none();
                }
                let effect = tab.dock.open_node_shell(&tab.context, node);
                self.focus_dock();
                return self.run_dock(id, effect);
            }
            Effect::Upload(dock, dir, sources) => {
                return self.update_files(id, dock, crate::files::Event::StartUpload { dir, sources });
            }
            Effect::FocusScale => {
                return Task::batch([
                    operation::focus(crate::browser::SCALE_ID),
                    operation::select_all(crate::browser::SCALE_ID),
                ]);
            }
            Effect::ScrollTable(y) => {
                return operation::scroll_to(table_id(), AbsoluteOffset { x: None, y: Some(y) });
            }
            Effect::Pin(targets, pinned) => {
                let pins = targets.iter().map(|target| crate::pins::pin_of(&target.kind, &target.key)).collect();
                return self.update_pins(id, crate::pins::Event::Set(pins, pinned));
            }
            Effect::View(choice) => return self.update_views(id, crate::views::Event::Choose(choice)),
            Effect::Create => return self.update(Message::OpenCreate),
            other => other,
        };
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return Task::none() };
        let (Some(session), connection) = (tab.session.clone(), tab.connection) else { return Task::none() };
        match effect {
            Effect::None
            | Effect::Copy(_)
            | Effect::ScrollYaml(_)
            | Effect::ScrollTable(_)
            | Effect::FocusPicker
            | Effect::FocusScale
            | Effect::FocusEditor
            | Effect::Focus(_)
            | Effect::Editor(_)
            | Effect::OpenLogs(..)
            | Effect::OpenShell(..)
            | Effect::OpenFiles(..)
            | Effect::NodeShell(_)
            | Effect::Upload(..)
            | Effect::Pin(..)
            | Effect::View(_)
            | Effect::Create
            | Effect::FocusFilter => Task::none(),
            Effect::CheckAccess(namespace, name) => {
                let subject = plancia_core::access::Subject::ServiceAccount { namespace, name };
                self.update_access(id, crate::access::Event::Show(subject))
            }
            Effect::FetchSecret(kind, key) => Task::perform(
                async move {
                    let object = session.fetch(&kind, &key).await.map(Arc::new);
                    (kind, key, object)
                },
                move |(kind, key, object)| Message::SecretLoaded(id, connection, kind, key, object),
            ),
            // The patch holds the values: it goes to the server and
            // nowhere else.
            Effect::SaveSecret(kind, key, sealed) => Task::perform(
                async move {
                    let action = format!("save Secret {key}");
                    let saved = session.patch(&kind, &key, sealed.patch(), &action).await.map(Arc::new);
                    (kind, key, saved)
                },
                move |(kind, key, saved)| Message::SecretSaved(id, connection, kind, key, saved),
            ),
            Effect::Automate(name, targets) => {
                self.update(Message::Automations(id, crate::automations::Event::RunOn(name, targets)))
            }
            Effect::Forward(target, port, name) => {
                self.update_forwards(id, crate::forwards::Event::Forward(target, port, name))
            }
            Effect::FetchForEdit(kind, key) => {
                // The object and the fields of its kind are read side by
                // side: the editor opens on the first and gains its hints
                // when the second arrives. A cluster that does not say
                // the fields leaves an editor that checks the syntax only.
                let (reader, schema_of) = (session.clone(), (kind.clone(), key.clone()));
                let schema = Task::perform(
                    async move {
                        let schema = reader.schema(&schema_of.0).await.ok().flatten().map(Arc::new);
                        (schema_of.0, schema_of.1, schema)
                    },
                    move |(kind, key, schema)| Message::SchemaLoaded(id, connection, kind, key, schema),
                );
                let object = Task::perform(
                    async move {
                        let object = session.fetch(&kind, &key).await.map(Arc::new);
                        (kind, key, object)
                    },
                    move |(kind, key, object)| Message::EditLoaded(id, connection, kind, key, object),
                );
                Task::batch([object, schema])
            }
            Effect::ApplyYaml(kind, key, text, dry_run) => Task::perform(
                async move {
                    let applied = session.apply_yaml(&kind, &key, &text, dry_run).await.map(Arc::new);
                    (kind, key, applied)
                },
                move |(kind, key, applied)| Message::Applied(id, connection, kind, key, dry_run, applied),
            ),
            // One after the other: a failure on one object does not stop
            // the others, and each is reported.
            Effect::Operate(targets, operation) => Task::perform(
                async move {
                    let mut outcomes = Vec::with_capacity(targets.len());
                    for target in targets {
                        let result = session.operate(&operation, &target.kind, &target.key).await;
                        outcomes.push((target, result.map_err(|err| err.to_string())));
                    }
                    outcomes
                },
                move |outcomes| Message::Operated(id, connection, operation, Arc::new(outcomes)),
            ),
            Effect::ListOpened => {
                trace::mark("list opened");
                // Draw again once the list has loaded long enough to say so.
                let delay = crate::browser::LOADING_DELAY + std::time::Duration::from_millis(20);
                let wake = Task::perform(async move { tokio::time::sleep(delay).await }, move |()| {
                    Message::Browse(id, Action::Woke)
                });
                // A list the store already holds (the cluster page watched
                // it) is live as it opens.
                let live = tab.browser.list.as_ref().is_some_and(|list| list.status == WatchStatus::Live);
                let settled = if live {
                    trace::mark("list live");
                    devtools::list_live(id)
                } else {
                    Task::none()
                };
                Task::batch([
                    operation::scroll_to(table_id(), AbsoluteOffset { x: Some(0.0), y: Some(0.0) }),
                    wake,
                    settled,
                ])
            }
            Effect::LoadColumns(kind) => Task::perform(
                async move {
                    let columns = session.printer_columns(&kind).await;
                    (kind, columns)
                },
                move |(kind, columns)| Message::ColumnsLoaded(id, connection, kind, columns),
            ),
            Effect::Fetch(kind, key) => Task::perform(
                async move {
                    let object = session.fetch(&kind, &key).await.map(Arc::new);
                    (kind, key, object)
                },
                move |(kind, key, object)| Message::Fetched(id, connection, kind, key, object),
            ),
        }
    }
}

/// The path typed by a person: `~` is their home, and a relative path is
/// taken from the working directory. `None` for nothing typed.
pub fn typed_path(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let path = match (text.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ if text == "~" => std::env::home_dir()?,
        _ => PathBuf::from(text),
    };
    Some(std::path::absolute(&path).unwrap_or(path))
}

#[cfg(test)]
impl App {
    /// An app showing `catalog`, as if the kubeconfig had just loaded.
    pub fn with_catalog(catalog: Catalog) -> Self {
        let (mut app, _) = Self::new(None);
        let _ = app.update(Message::CatalogLoaded(catalog));
        app
    }

    /// The request number the tab is waiting on.
    pub fn pending_request(&self, id: TabId) -> u64 {
        self.tab(id).map(|t| t.request).unwrap_or_default()
    }

    /// The number of the tab's current connection.
    pub fn connection(&self, id: TabId) -> u64 {
        self.tab(id).map(|t| t.connection).unwrap_or_default()
    }
}

/// Ask `helm` what the install page of a tab wants to know, with the
/// logins lent.
fn helm_jobs(
    id: TabId,
    binary: PathBuf,
    jobs: Vec<crate::helm::install::Job>,
    access: plancia_helm::cli::Access,
) -> Task<Message> {
    Task::batch(jobs.into_iter().map(|job| {
        Task::perform(crate::helm::install::answer(binary.clone(), job, access.clone()), move |event| {
            Message::Helm(id, crate::helm::Event::Plan(event))
        })
    }))
}
