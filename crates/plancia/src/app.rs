//! Application state and update loop.
//!
//! The shell owns the cluster catalog and the open tabs. Everything that
//! touches a file or a cluster runs as an iced [`Task`] on the tokio
//! runtime and comes back as a [`Message`]; `update` itself never waits.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use iced::futures::{Stream, StreamExt};
use iced::task::Handle;
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{Id, operation, text_editor};
use iced::{Subscription, Task};
use plancia_core::{
    ApiCatalog, Catalog, ClusterSession, ConnectOptions, ConnectionState, DynamicObject, NamespaceInfo, ObjKey,
    PrinterColumn, ResourceKind, ResourceStore, SessionError, StoreOptions, Update, WatchStatus, object,
};
use plancia_ui::{Theme, ThemeKind, detail};

use crate::browser::{Api, Browser, DetailTab, Effect};
use crate::section::Section;
use crate::{devtools, trace};

/// Identifies an open cluster tab for as long as it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(u64);

#[cfg(feature = "screenshot")]
impl TabId {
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
    Cluster(TabId),
}

/// Light, dark, or whatever the desktop uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    System,
    Light,
    Dark,
}

/// The choice in the namespace filter of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamespaceChoice {
    All,
    One(String),
}

impl std::fmt::Display for NamespaceChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NamespaceChoice::All => f.write_str("All namespaces"),
            NamespaceChoice::One(name) => f.write_str(name),
        }
    }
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
    /// Show the list of a kind in the tab's current section.
    SelectKind(TabId, ResourceKind),
    /// The printer columns of a custom kind, or why they could not be read.
    ColumnsLoaded(TabId, u64, ResourceKind, Result<Vec<PrinterColumn>, SessionError>),
    /// A batch of changes from the tab's resource store.
    Resources(TabId, u64, Arc<Vec<Update>>),
    SetNamespace(TabId, NamespaceChoice),
    SetFilter(TabId, String),
    /// A column header of the list was pressed.
    SortBy(TabId, usize),
    /// A row of the list was pressed, by display position.
    SelectRow(TabId, usize),
    /// The list scrolled to this vertical offset.
    Scrolled(TabId, f32),
    CloseDetail(TabId),
    ShowDetailTab(TabId, DetailTab),
    /// The whole object the detail panel asked for.
    Fetched(TabId, u64, ResourceKind, ObjKey, Result<Arc<DynamicObject>, SessionError>),
    /// A cursor or selection action in the YAML view.
    YamlAction(TabId, text_editor::Action),
    /// A second passed: ages on screen need refreshing.
    Tick,
    CycleAppearance,
    SystemDark(bool),
    /// A frame was drawn (only subscribed to while tracing startup).
    Frame,
    #[cfg(feature = "screenshot")]
    Dev(devtools::Msg),
}

pub struct App {
    pub catalog: Catalog,
    /// False until the kubeconfig files have been read once.
    pub catalog_loaded: bool,
    pub tabs: Vec<ClusterTab>,
    pub active: Active,
    pub appearance: Appearance,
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

/// The store's batches as messages: at most one every 100 ms per cluster.
fn feed(feed: &Feed) -> impl Stream<Item = Message> + use<> {
    let (tab, connection) = (feed.tab, feed.connection);
    feed.store.updates().map(move |batch| Message::Resources(tab, connection, Arc::new(batch)))
}

impl App {
    /// The app at startup, and the tasks that load the kubeconfig and ask
    /// the desktop for its light or dark preference.
    pub fn new(open_context: Option<String>) -> (Self, Task<Message>) {
        let app = Self {
            catalog: Catalog::default(),
            catalog_loaded: false,
            tabs: Vec::new(),
            active: Active::Catalog,
            appearance: Appearance::System,
            system_dark: true,
            iced_theme: Theme::dark().iced_theme(),
            next_tab: 0,
            options: ConnectOptions::default(),
            open_on_load: open_context,
            first_frame_seen: false,
            now: object::now(),
        };
        let system = iced::system::theme().map(|mode| Message::SystemDark(mode != iced::theme::Mode::Light));
        (app, Task::batch([load_catalog(), system]))
    }

    pub fn title(&self) -> String {
        match self.active_tab() {
            Some(tab) => format!("{} - Plancia", tab.context),
            None => "Plancia".to_string(),
        }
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
            Active::Catalog => None,
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs =
            vec![iced::system::theme_changes().map(|mode| Message::SystemDark(mode != iced::theme::Mode::Light))];
        if trace::enabled() && !self.first_frame_seen {
            subs.push(iced::window::frames().map(|_| Message::Frame));
        }
        for tab in &self.tabs {
            if let Some(store) = &tab.browser.store {
                let data = Feed { tab: tab.id, connection: tab.connection, store: store.clone() };
                subs.push(Subscription::run_with(data, feed));
            }
        }
        if self.active_tab().is_some_and(|tab| tab.browser.list.is_some()) {
            subs.push(iced::time::every(std::time::Duration::from_secs(1)).map(|_| Message::Tick));
        }
        subs.push(devtools::subscription());
        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::CatalogLoaded(mut catalog) => {
                for tab in &self.tabs {
                    catalog.set_state(&tab.context, tab.state.clone());
                }
                self.catalog = catalog;
                self.catalog_loaded = true;
                trace::mark("kubeconfig loaded");
                match self.open_on_load.take() {
                    Some(context) => self.open(context),
                    None => Task::none(),
                }
            }
            Message::ReloadCatalog => load_catalog(),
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
                self.run(id, effect)
            }
            Message::ApiLoaded(id, connection, result) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) else {
                    return Task::none();
                };
                tab.discovery = None;
                trace::mark("API discovered");
                let effect = match result {
                    Ok(catalog) => {
                        tab.browser.api = Api::Loaded(catalog);
                        tab.browser.enter(tab.section)
                    }
                    Err(err) => {
                        tab.browser.api = Api::Failed(err.to_string());
                        Effect::None
                    }
                };
                Task::batch([self.run(id, effect), devtools::api_loaded(id)])
            }
            Message::SelectKind(id, kind) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let effect = tab.browser.open(tab.section, kind);
                self.run(id, effect)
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
                let was_live = tab.browser.list.as_ref().map(|l| l.status == WatchStatus::Live);
                let effect = tab.browser.apply(&updates);
                let live = tab.browser.list.as_ref().map(|l| l.status == WatchStatus::Live);
                let settled = if was_live == Some(false) && live == Some(true) {
                    trace::mark("list live");
                    devtools::list_live(id)
                } else {
                    Task::none()
                };
                Task::batch([self.run(id, effect), settled])
            }
            Message::SetNamespace(id, choice) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let namespace = match choice {
                    NamespaceChoice::All => None,
                    NamespaceChoice::One(name) => Some(name),
                };
                let effect = tab.browser.set_namespace(tab.section, namespace);
                self.run(id, effect)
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
                let effect = tab.browser.select(position);
                self.run(id, effect)
            }
            Message::Scrolled(id, offset) => {
                if let Some(list) = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.browser.list.as_mut()) {
                    list.offset = offset;
                }
                Task::none()
            }
            Message::CloseDetail(id) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.browser.close_detail();
                }
                Task::none()
            }
            Message::ShowDetailTab(id, shown) => {
                if let Some(detail) = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.browser.detail.as_mut())
                {
                    detail.tab = shown;
                }
                Task::none()
            }
            Message::Fetched(id, connection, kind, key, result) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.connection == connection) {
                    tab.browser.fetched(&kind, &key, result.map_err(|err| err.to_string()));
                }
                Task::none()
            }
            Message::YamlAction(id, action) => {
                if let Some(panel) = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.browser.detail.as_mut()) {
                    detail::apply_read_only(&mut panel.yaml, action);
                }
                Task::none()
            }
            Message::Tick => {
                self.now = object::now();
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
                        tab.state = ConnectionState::Connected { version: session.version().git_version.clone() };
                        tab.browser.store = Some(session.store(StoreOptions::default()));
                        tab.session = Some(session);
                        self.catalog.set_state(&tab.context, tab.state.clone());
                        Task::batch([self.load_namespaces(id), self.discover(id)])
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
                tab.namespaces = match result {
                    Ok(namespaces) => Namespaces::Loaded(namespaces),
                    Err(err) => Namespaces::Failed(err.to_string()),
                };
                trace::mark("namespaces loaded");
                devtools::settled()
            }
            Message::CycleAppearance => {
                self.appearance = match self.appearance {
                    Appearance::System => Appearance::Light,
                    Appearance::Light => Appearance::Dark,
                    Appearance::Dark => Appearance::System,
                };
                self.iced_theme = self.theme().iced_theme();
                Task::none()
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

    /// Focus the tab of `context`, opening and connecting it if needed.
    fn open(&mut self, context: String) -> Task<Message> {
        if let Some(tab) = self.tabs.iter().find(|t| t.context == context) {
            self.active = Active::Cluster(tab.id);
            return Task::none();
        }
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        self.tabs.push(ClusterTab {
            id,
            context,
            section: Section::Cluster,
            state: ConnectionState::Disconnected,
            session: None,
            namespaces: Namespaces::NotLoaded,
            browser: Browser::default(),
            request: 0,
            in_flight: None,
            connection: 0,
            discovery: None,
        });
        self.active = Active::Cluster(id);
        self.connect(id)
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

    /// Start what a change to a tab's browser asks for.
    fn run(&mut self, id: TabId, effect: Effect) -> Task<Message> {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return Task::none() };
        let (Some(session), connection) = (tab.session.clone(), tab.connection) else { return Task::none() };
        match effect {
            Effect::None => Task::none(),
            Effect::ListOpened => {
                trace::mark("list opened");
                operation::scroll_to(table_id(), AbsoluteOffset { x: Some(0.0), y: Some(0.0) })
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

/// Read the kubeconfig files on a blocking thread.
fn load_catalog() -> Task<Message> {
    Task::perform(
        async { tokio::task::spawn_blocking(Catalog::load).await.unwrap_or_default() },
        Message::CatalogLoaded,
    )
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
