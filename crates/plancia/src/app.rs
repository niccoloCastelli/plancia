//! Application state and update loop.
//!
//! The shell owns the cluster catalog and the open tabs. Everything that
//! touches a file or a cluster runs as an iced [`Task`] on the tokio
//! runtime and comes back as a [`Message`]; `update` itself never waits.

use iced::task::Handle;
use iced::{Subscription, Task};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, ConnectionState, NamespaceInfo, SessionError};
use plancia_ui::{Theme, ThemeKind};

use crate::section::Section;
use crate::{devtools, trace};

/// Identifies an open cluster tab for as long as it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(u64);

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
    /// Counts connection attempts and namespace requests; a result carrying
    /// an older number is stale and ignored.
    request: u64,
    /// The running connect or namespace request; aborts when dropped.
    in_flight: Option<Handle>,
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
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.section = section;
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
                        tab.state = ConnectionState::Connected { version: session.version().git_version.clone() };
                        tab.session = Some(session);
                        self.catalog.set_state(&tab.context, tab.state.clone());
                        self.load_namespaces(id)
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
            Message::Dev(msg) => devtools::update(msg),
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
            request: 0,
            in_flight: None,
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
        tab.state = ConnectionState::Connecting;
        tab.session = None;
        tab.namespaces = Namespaces::NotLoaded;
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
}
