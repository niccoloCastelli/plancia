//! Headless tests of the shell with iced's simulator: no window, no GPU, no
//! cluster. Kubeconfigs are the synthetic fixtures of `plancia-core`; the
//! connected state comes from a fake API server on a local port.

#[path = "../../plancia-core/tests/support/fake_apiserver.rs"]
mod fake_apiserver;

use std::borrow::Cow;
use std::path::PathBuf;

use fake_apiserver::{Behaviour, FakeApiServer};
use iced::{Settings, Size};
use iced_test::selector;
use iced_test::{Error, Simulator};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, ConnectionState, SessionError};
use plancia_ui::{ThemeKind, font, widget};

use crate::app::{Active, App, Appearance, Message, Namespaces, TabId};
use crate::section::Section;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plancia-core/tests/fixtures").join(name)
}

fn app_with(files: &[&str]) -> App {
    let paths: Vec<PathBuf> = files.iter().map(|f| fixture(f)).collect();
    App::with_catalog(Catalog::from_paths(&paths))
}

fn simulator(app: &App) -> Simulator<'_, Message> {
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    Simulator::with_size(settings, Size::new(1200.0, 800.0), app.view())
}

/// Interact with the current view, then apply the messages that produced.
/// The tasks `update` returns are dropped: nothing touches the network.
fn drive(app: &mut App, interact: impl FnOnce(&mut Simulator<'_, Message>) -> Result<(), Error>) {
    let mut ui = simulator(app);
    interact(&mut ui).expect("interaction");
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        let _ = app.update(message);
    }
}

fn shows(app: &App, texts: &[&str]) {
    let mut ui = simulator(app);
    for text in texts {
        assert!(ui.find(*text).is_ok(), "the view should show {text:?}");
    }
}

fn hides(app: &App, texts: &[&str]) {
    let mut ui = simulator(app);
    for text in texts {
        assert!(ui.find(*text).is_err(), "the view should not show {text:?}");
    }
}

/// Open `context` by clicking its row in the catalog.
fn open(app: &mut App, context: &str) -> TabId {
    let _ = app.update(Message::ShowCatalog);
    drive(app, |ui| ui.click(context).map(drop));
    app.tabs.iter().find(|t| t.context == context).expect("a tab for the context").id
}

fn state<'a>(app: &'a App, context: &str) -> &'a ConnectionState {
    &app.catalog.get(context).expect("catalog entry").state
}

#[test]
fn catalog_lists_every_context() {
    let app = app_with(&["first.yaml", "second.yaml"]);
    assert_eq!(app.active, Active::Catalog);
    shows(&app, &["Clusters", "alpha", "shared", "beta", "orphan", "current", "team-a", "Reload kubeconfig"]);
    shows(&app, &["https://alpha.example.test:6443", "https://shared-from-first.example.test:6443", "not defined"]);
    // Nothing is connected until a context is opened.
    hides(&app, &["Connected", "Connecting", "Failed"]);
}

#[test]
fn empty_catalog_says_where_it_looked() {
    let app = app_with(&["no-such-file.yaml"]);
    shows(&app, &["No clusters yet", "No kubeconfig file found"]);
    hides(&app, &["Context"]);
}

#[test]
fn before_the_kubeconfig_is_read_the_catalog_says_so() {
    let (app, _task) = App::new(None);
    assert!(!app.catalog_loaded);
    shows(&app, &["Reading kubeconfig..."]);
    hides(&app, &["No clusters yet"]);
}

#[test]
fn broken_kubeconfig_shows_a_warning_next_to_the_rest() {
    let app = app_with(&["broken.yaml", "second.yaml"]);
    shows(&app, &["beta", "orphan"]);
    let warning = &app.catalog.warnings()[0];
    let expected = format!("{} was skipped: {}", plancia_core::display_path(&warning.path), warning.message);
    shows(&app, &[&expected]);
}

#[test]
fn opening_a_context_starts_connecting_in_its_own_tab() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let id = open(&mut app, "beta");
    assert_eq!(app.active, Active::Cluster(id));
    assert_eq!(app.title(), "beta - Plancia");
    assert_eq!(app.tab(id).unwrap().state, ConnectionState::Connecting);
    assert_eq!(state(&app, "beta"), &ConnectionState::Connecting);
    assert_eq!(state(&app, "alpha"), &ConnectionState::Disconnected);
    shows(&app, &["Connecting", "Waiting for the connection...", "https://beta.example.test:6443", "Workloads"]);
}

#[test]
fn a_failed_connection_shows_the_reason_and_retries() {
    let mut app = app_with(&["closed-port.yaml"]);
    let id = open(&mut app, "closed");
    let first = app.pending_request(id);
    let error =
        SessionError::Unreachable { server: "https://127.0.0.1:1".into(), message: "Connection refused".into() };
    let _ = app.update(Message::Connected(id, first, Err(error.clone())));
    assert_eq!(state(&app, "closed"), &ConnectionState::Failed { error: error.to_string() });
    shows(&app, &["Failed", "cannot reach https://127.0.0.1:1: Connection refused", "Retry", "Not connected."]);

    drive(&mut app, |ui| ui.click("Retry").map(drop));
    assert_eq!(state(&app, "closed"), &ConnectionState::Connecting);
    assert!(app.pending_request(id) > first);
    hides(&app, &["Retry"]);

    // The answer to the first attempt arrives late: it must not win.
    let _ = app.update(Message::Connected(id, first, Err(error)));
    assert_eq!(state(&app, "closed"), &ConnectionState::Connecting);
}

/// The M0 exit test, without a cluster: open a context, connect, and see
/// the server version and the namespaces.
#[test]
fn a_connected_cluster_shows_its_version_and_namespaces() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let namespaces = [("kube-system", "Active"), ("default", "Active"), ("old-project", "Terminating")];
    let server = runtime.block_on(FakeApiServer::start(Behaviour::with_namespaces(&namespaces)));
    let mut app = App::with_catalog(Catalog::from_paths(&[server.kubeconfig()]));

    let id = open(&mut app, fake_apiserver::CONTEXT);
    let catalog = app.catalog.clone();
    let session = runtime
        .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
        .unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let connected = ConnectionState::Connected { version: fake_apiserver::VERSION.into() };
    assert_eq!(state(&app, "fake"), &connected);
    assert_eq!(app.tab(id).unwrap().namespaces, Namespaces::Loading);
    shows(&app, &["Connected", fake_apiserver::VERSION, "linux/amd64", &server.url, "Loading namespaces..."]);

    let listed = runtime.block_on(session.namespaces());
    let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
    shows(&app, &["Namespaces (3)", "default", "kube-system", "old-project", "Active", "Terminating"]);
    hides(&app, &["Loading namespaces..."]);

    // The catalog shows the same state for the entry.
    let _ = app.update(Message::ShowCatalog);
    shows(&app, &["Connected"]);

    // The Namespaces section lists them too; other sections are placeholders.
    let _ = app.update(Message::SelectTab(id));
    drive(&mut app, |ui| ui.click("Workloads").map(drop));
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    shows(&app, &["This section is not built yet. It arrives with milestone M1, the resource engine."]);
    hides(&app, &["old-project"]);
    drive(&mut app, |ui| ui.click("Namespaces").map(drop));
    shows(&app, &["Namespaces (3)", "old-project"]);

    // Closing the tab drops the session and resets the catalog entry.
    drive(&mut app, |ui| ui.click(selector::id(widget::tab_close_id("fake"))).map(drop));
    assert!(app.tabs.is_empty());
    assert_eq!(app.active, Active::Catalog);
    assert_eq!(state(&app, "fake"), &ConnectionState::Disconnected);
    hides(&app, &["Connected"]);
}

#[test]
fn a_forbidden_namespace_list_does_not_disconnect() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(Behaviour { forbid_namespaces: true, ..Behaviour::default() }));
    let mut app = App::with_catalog(Catalog::from_paths(&[server.kubeconfig()]));
    let id = open(&mut app, fake_apiserver::CONTEXT);
    let catalog = app.catalog.clone();
    let session = runtime
        .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
        .unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let listed = runtime.block_on(session.namespaces());
    let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
    assert!(state(&app, "fake").is_connected());
    assert!(
        matches!(&app.tab(id).unwrap().namespaces, Namespaces::Failed(e) if e.starts_with("not allowed to list namespaces"))
    );
    shows(&app, &["Connected", fake_apiserver::VERSION]);
    hides(&app, &["Retry"]);
}

#[test]
fn several_clusters_stay_open_side_by_side() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let alpha = open(&mut app, "alpha");
    let beta = open(&mut app, "beta");
    let shared = open(&mut app, "shared");
    assert_eq!(app.tabs.len(), 3);
    assert_eq!(app.active, Active::Cluster(shared));

    // Opening a context that is already open focuses its tab.
    assert_eq!(open(&mut app, "alpha"), alpha);
    assert_eq!(app.tabs.len(), 3);
    assert_eq!(app.active, Active::Cluster(alpha));

    // Each tab keeps its own section.
    let _ = app.update(Message::SelectSection(beta, Section::Helm));
    assert_eq!(app.tab(alpha).unwrap().section, Section::Cluster);
    assert_eq!(app.tab(beta).unwrap().section, Section::Helm);

    // Closing the active tab focuses its neighbour; closing a background
    // tab leaves the focus alone.
    let _ = app.update(Message::CloseTab(alpha));
    assert_eq!(app.active, Active::Cluster(beta));
    assert_eq!(state(&app, "alpha"), &ConnectionState::Disconnected);
    assert_eq!(state(&app, "beta"), &ConnectionState::Connecting);
    let _ = app.update(Message::CloseTab(shared));
    assert_eq!(app.active, Active::Cluster(beta));
    let _ = app.update(Message::CloseTab(beta));
    assert_eq!(app.active, Active::Catalog);

    // A result for a closed tab is ignored.
    let late = SessionError::UnknownContext("beta".into());
    let _ = app.update(Message::Connected(beta, 1, Err(late)));
    assert_eq!(state(&app, "beta"), &ConnectionState::Disconnected);
}

#[test]
fn reloading_the_kubeconfig_keeps_open_tabs() {
    let mut app = app_with(&["first.yaml"]);
    let id = open(&mut app, "alpha");
    let reloaded = Catalog::from_paths(&[fixture("first.yaml"), fixture("second.yaml")]);
    let _ = app.update(Message::CatalogLoaded(reloaded));
    assert_eq!(app.catalog.entries().len(), 4);
    assert_eq!(state(&app, "alpha"), &ConnectionState::Connecting);
    assert_eq!(app.active, Active::Cluster(id));
}

#[test]
fn every_section_is_in_the_sidebar_and_has_a_page() {
    let mut app = app_with(&["first.yaml"]);
    let id = open(&mut app, "alpha");
    let labels: Vec<&str> = Section::ALL.iter().map(|s| s.label()).collect();
    assert_eq!(
        labels,
        [
            "Cluster",
            "Nodes",
            "Workloads",
            "Config",
            "Network",
            "Storage",
            "Namespaces",
            "Events",
            "Helm",
            "Argo CD",
            "Access Control",
            "Custom Resources",
            "Automations"
        ]
    );
    shows(&app, &labels);
    for section in Section::ALL {
        let _ = app.update(Message::SelectSection(id, section));
        let mut ui = simulator(&app);
        let placeholder = ui.find("This section is not built yet. It arrives with milestone M1, the resource engine.");
        match section.planned() {
            Some(milestone) if milestone.starts_with("M1") => assert!(placeholder.is_ok(), "{section:?}"),
            Some(_) => assert!(placeholder.is_err(), "{section:?}"),
            None => assert!(ui.find("Namespaces").is_ok(), "{section:?}"),
        }
    }
}

#[test]
fn appearance_cycles_and_follows_the_system() {
    let mut app = app_with(&["first.yaml"]);
    assert_eq!(app.appearance, Appearance::System);
    let _ = app.update(Message::SystemDark(false));
    assert_eq!(app.theme().kind, ThemeKind::Light);
    let _ = app.update(Message::SystemDark(true));
    assert_eq!(app.theme().kind, ThemeKind::Dark);

    let _ = app.update(Message::CycleAppearance);
    assert_eq!((app.appearance, app.theme().kind), (Appearance::Light, ThemeKind::Light));
    let _ = app.update(Message::CycleAppearance);
    assert_eq!((app.appearance, app.theme().kind), (Appearance::Dark, ThemeKind::Dark));
    let _ = app.update(Message::SystemDark(false));
    assert_eq!(app.theme().kind, ThemeKind::Dark, "an explicit choice ignores the system");
    let _ = app.update(Message::CycleAppearance);
    assert_eq!((app.appearance, app.theme().kind), (Appearance::System, ThemeKind::Light));
}

/// Draws the main screens in both themes into `target/snapshots/` for a
/// human to look at. Not compared: text rasterisation differs by machine.
#[test]
fn screens_render_in_both_themes() -> Result<(), Error> {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let namespaces = [("default", "Active"), ("kube-system", "Active"), ("old-project", "Terminating")];
    let server = runtime.block_on(FakeApiServer::start(Behaviour::with_namespaces(&namespaces)));
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");

    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let mut app = App::with_catalog(Catalog::from_paths(&[
            server.kubeconfig(),
            fixture("first.yaml"),
            fixture("closed-port.yaml"),
        ]));
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        let failed = open(&mut app, "closed");
        let error =
            SessionError::Unreachable { server: "https://127.0.0.1:1".into(), message: "Connection refused".into() };
        let _ = app.update(Message::Connected(failed, app.pending_request(failed), Err(error)));
        let id = open(&mut app, fake_apiserver::CONTEXT);
        let catalog = app.catalog.clone();
        let session = runtime
            .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
            .unwrap();
        let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
        let listed = runtime.block_on(session.namespaces());
        let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));

        let screens = [
            ("cluster", Message::SelectTab(id)),
            ("failed", Message::SelectTab(failed)),
            ("placeholder", Message::SelectSection(failed, Section::Workloads)),
            ("catalog", Message::ShowCatalog),
        ];
        for (name, message) in screens {
            let _ = app.update(message);
            let mut ui = simulator(&app);
            let snapshot = ui.snapshot(&app.iced_theme())?;
            let file = format!("shell-{theme}-{name}");
            for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                    let _ = std::fs::remove_file(stale.path());
                }
            }
            assert!(snapshot.matches_image(dir.join(&file))?);
        }
    }
    Ok(())
}
