//! Headless tests of the shell with iced's simulator: no window, no GPU, no
//! cluster. Kubeconfigs are the synthetic fixtures of `plancia-core`; the
//! connected state comes from a fake API server on a local port.

#[path = "../../plancia-core/tests/support/fake_apiserver.rs"]
mod fake_apiserver;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fake_apiserver::{Behaviour, FakeApiServer, sample_pod};
use iced::Size;
use iced::futures::StreamExt;
use iced_test::selector;
use iced_test::{Error, Simulator};
use plancia_core::{
    Catalog, ClusterSession, ConnectOptions, ConnectionState, ObjKey, SessionError, Settings, TitleBar, WatchStatus,
};
use plancia_ui::chrome;
use plancia_ui::table::Sort;
use plancia_ui::{ThemeKind, font};
use plancia_ui::{drawer, picker};
use serde_json::json;
use tokio::runtime::Runtime;

use crate::app::{Active, App, Appearance, Dialog, Message, Namespaces, TabId, typed_path};
use crate::browser::{Action, Api, DetailState, DetailTab, Effect, List};
use crate::section::{OTHER_KINDS, Section};
use crate::shell::star_id;

mod access;
mod argo_diff;
mod columns;
mod create;
mod ecosystem;
mod files;
mod fleet;
mod forwards;
mod grids;
mod kept;
mod keyring;
mod logs;
mod palette;
mod protect;
mod scroll;
mod secret;
mod shell_menu;
mod sorting;
mod traffic;
mod tray;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plancia-core/tests/fixtures").join(name)
}

fn app_with(files: &[&str]) -> App {
    let paths: Vec<PathBuf> = files.iter().map(|f| fixture(f)).collect();
    App::with_catalog(Catalog::from_paths(&paths))
}

fn simulator(app: &App) -> Simulator<'_, Message> {
    let settings = iced::Settings {
        fonts: font::files().map(Cow::Borrowed).collect(),
        default_font: font::UI,
        ..iced::Settings::default()
    };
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

/// A notice shows whole: on one line, or on the lines a toast breaks a
/// long text into.
fn shows_notice(app: &App, text: &str) {
    let (lines, cut) = plancia_ui::toast::lines(text, 284.0);
    assert!(!cut, "{text:?} does not fit in a toast");
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    shows(app, &lines);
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
    assert_eq!(app.window_title(), "beta \u{b7} Overview");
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
    shows(&app, &["Failed", "Cannot reach https://127.0.0.1:1: Connection refused", "Retry", "Not connected."]);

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

    // Sections that browse resources wait for discovery; the automations
    // are files, and wait for nothing.
    let _ = app.update(Message::SelectTab(id));
    drive(&mut app, |ui| ui.click("Pods").map(drop));
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    shows(&app, &["Asking the cluster which kinds it serves."]);
    hides(&app, &["old-project"]);
    drive(&mut app, |ui| ui.click("Automations").map(drop));
    shows(&app, &["Nowhere to keep automations"]);
    drive(&mut app, |ui| ui.click("Overview").map(drop));
    shows(&app, &["Namespaces (3)", "old-project"]);

    // Closing the tab drops the session and resets the catalog entry.
    let _ = app.update(Message::RailMenu(Some("fake".into())));
    drive(&mut app, |ui| ui.click("Disconnect").map(drop));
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
            "Overview",
            "Nodes",
            "Workloads",
            "Config",
            "Network",
            "Gateway API",
            "Storage",
            "Namespaces",
            "Events",
            "Helm",
            "Argo CD",
            "Flux",
            "cert-manager",
            "Autoscaling",
            "Access Control",
            "Custom Resources",
            "Automations",
            "Port forwards",
            "Access",
            "Traffic paths"
        ]
    );
    // What a cluster may not have is not in its menu until it says it has
    // it, and Port forwards is an entry of the Network group, which is closed
    // (as Access is of Access Control).
    let shown: Vec<&str> =
        Section::ALL.iter().filter(|s| !s.is_integration() && s.inside().is_none()).map(|s| s.label()).collect();
    assert_eq!(shown.len(), 14);
    shows(&app, &shown);
    hides(&app, &["Flux", "cert-manager", "Gateway API", "Port forwards", "Traffic paths"]);
    for section in Section::ALL {
        let _ = app.update(Message::SelectSection(id, section));
        let mut ui = simulator(&app);
        match section.planned() {
            Some(milestone) => {
                let text = format!("This section is not built yet. It arrives with milestone {milestone}.");
                assert!(ui.find(text.as_str()).is_ok(), "{section:?}");
                assert!(!section.browses());
            }
            None if section == Section::Cluster => assert!(ui.find("Connection").is_ok()),
            None if matches!(section, Section::Helm | Section::ArgoCd | Section::TrafficPaths) => {
                assert!(ui.find("Waiting for the connection...").is_ok());
                assert!(!section.browses());
            }
            // Automations are files: they need no connection.
            None if section == Section::Automations => {
                assert!(ui.find("Nowhere to keep automations").is_ok());
                assert!(!section.browses());
            }
            // The Access view waits for the cluster like a list does.
            None if section == Section::Access => {
                assert!(ui.find("Waiting for the connection...").is_ok());
                assert!(ui.find("Can it").is_ok());
                assert!(!section.browses());
            }
            // So are the saved port-forwards.
            None if section == Section::PortForwards => {
                assert!(ui.find("No port forwards").is_ok());
                assert!(!section.browses());
            }
            None => {
                assert!(section.browses());
                assert!(ui.find("Waiting for the connection...").is_ok(), "{section:?}");
            }
        }
    }
    let built: Vec<Section> = Section::ALL.into_iter().filter(|s| s.planned().is_none()).collect();
    assert_eq!(built.len(), 20, "every section is built");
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
    let behaviour = Behaviour { namespaces: Behaviour::with_namespaces(&namespaces).namespaces, ..small_cluster() };
    let server = runtime.block_on(FakeApiServer::start(behaviour));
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

        let api = runtime.block_on(session.discover());
        let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
        let _ = app.update(Message::SelectSection(id, Section::Workloads));
        pump_live(&runtime, &mut app, id);

        let screens = [
            ("pods", vec![Message::SelectTab(id)]),
            ("pod-detail", vec![Message::SortBy(id, 4), Message::SortBy(id, 4), Message::SelectRow(id, 0)]),
            ("pod-yaml", vec![Message::ShowDetailTab(id, DetailTab::Yaml)]),
            // The dock under the list and the side panel: a log, then a
            // shell in front of it; then closed again for the screens after.
            ("dock-log", vec![Message::ShowDetailTab(id, DetailTab::Summary), Message::Browse(id, Action::OpenLogs)]),
            ("dock-shell", vec![Message::Browse(id, Action::OpenShell)]),
            (
                "custom-resources",
                vec![
                    Message::Dock(id, crate::dock::Event::Close(1)),
                    Message::Dock(id, crate::dock::Event::Close(2)),
                    Message::SelectSection(id, Section::CustomResources),
                ],
            ),
            ("cluster", vec![Message::SelectSection(id, Section::Cluster)]),
            ("failed", vec![Message::SelectTab(failed)]),
            ("automations", vec![Message::SelectSection(failed, Section::Automations)]),
            ("catalog", vec![Message::ShowCatalog, Message::ToggleFavourite("alpha".into())]),
            ("menu", vec![Message::Menu(Some(0))]),
            ("rail-menu", vec![Message::RailMenu(Some("alpha".into()))]),
            ("settings", vec![Message::ShowDialog(Some(Dialog::Settings))]),
            ("about", vec![Message::ShowDialog(Some(Dialog::About))]),
        ];
        for (name, messages) in screens {
            for message in messages {
                let _ = app.update(message);
            }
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

// ---------------------------------------------------------------------
// The chrome: title bar, menus, dialogs, settings, favourites, the rail.
// ---------------------------------------------------------------------

fn has(app: &App, id: impl Into<iced::widget::Id>) -> bool {
    simulator(app).find(selector::id(id)).is_ok()
}

#[test]
fn the_title_bar_has_menus_and_window_buttons() {
    let mut app = app_with(&["first.yaml"]);
    assert!(app.custom_title_bar, "Plancia draws its own title bar by default");
    shows(&app, &["File", "View", "Help", "Plancia"]);
    for id in [chrome::MINIMIZE_ID, chrome::MAXIMIZE_ID, chrome::CLOSE_ID] {
        assert!(has(&app, id), "{id}");
    }
    // The bar shows the window title, which names the open cluster.
    open(&mut app, "alpha");
    shows(&app, &["alpha \u{b7} Overview"]);

    // With the desktop's title bar there are menus but no window buttons.
    let settings = Settings { title_bar: TitleBar::System, ..Settings::default() };
    let (app, _) = App::with_settings(None, settings, None, None);
    assert!(!app.custom_title_bar);
    shows(&app, &["File", "View", "Help"]);
    assert!(!has(&app, chrome::CLOSE_ID));
}

#[test]
fn menus_open_and_run_their_rows() {
    let mut app = app_with(&["first.yaml"]);
    hides(&app, &["Quit", "About Plancia"]);
    drive(&mut app, |ui| ui.click("File").map(drop));
    assert_eq!(app.menu, Some(0));
    shows(&app, &["Import kubeconfig...", "Reload kubeconfig", "Close cluster", "Settings", "Quit"]);

    // Another title switches menus; Escape closes the open one.
    drive(&mut app, |ui| ui.click("View").map(drop));
    assert_eq!(app.menu, Some(1));
    shows(&app, &["Theme: follow the system", "Theme: light", "Theme: dark"]);
    hides(&app, &["Quit"]);
    let _ = app.update(Message::Dismiss);
    assert_eq!(app.menu, None);

    // A row runs and the menu closes.
    drive(&mut app, |ui| ui.click("View").map(drop));
    drive(&mut app, |ui| ui.click("Theme: light").map(drop));
    assert_eq!((app.appearance, app.theme().kind), (Appearance::Light, ThemeKind::Light));
    assert_eq!(app.settings.theme, Appearance::Light, "the choice goes into the settings");
    assert_eq!(app.menu, None);

    // With a cluster on screen, File offers to close it.
    let id = open(&mut app, "alpha");
    drive(&mut app, |ui| ui.click("File").map(drop));
    drive(&mut app, |ui| ui.click("Close alpha").map(drop));
    assert!(app.tab(id).is_none());
    assert_eq!(app.active, Active::Catalog);

    // Updates from a cluster do not close a menu someone is reading.
    drive(&mut app, |ui| ui.click("Help").map(drop));
    let _ = app.update(Message::Tick);
    let _ = app.update(Message::SystemDark(true));
    assert_eq!(app.menu, Some(3));
}

#[test]
fn about_shows_version_licence_and_source() {
    let mut app = app_with(&["first.yaml"]);
    drive(&mut app, |ui| ui.click("Help").map(drop));
    drive(&mut app, |ui| ui.click("About Plancia").map(drop));
    assert_eq!(app.dialog, Some(Dialog::About));
    shows(
        &app,
        &[
            "About Plancia",
            env!("CARGO_PKG_VERSION"),
            "GPL-3.0-only (GNU General Public License, version 3)",
            "https://github.com/niccoloCastelli/plancia",
            "Copy source link",
        ],
    );
    drive(&mut app, |ui| ui.click("Close").map(drop));
    assert_eq!(app.dialog, None);

    // Escape and the cross close a dialog too.
    let _ = app.update(Message::ShowDialog(Some(Dialog::About)));
    let _ = app.update(Message::Dismiss);
    assert_eq!(app.dialog, None);
    let _ = app.update(Message::ShowDialog(Some(Dialog::Settings)));
    drive(&mut app, |ui| ui.click(selector::id(chrome::DIALOG_CLOSE_ID)).map(drop));
    assert_eq!(app.dialog, None);
}

#[test]
fn settings_dialog_changes_theme_and_kubeconfig_files() {
    let mut app = app_with(&["first.yaml"]);
    drive(&mut app, |ui| ui.click("File").map(drop));
    drive(&mut app, |ui| ui.click("Settings").map(drop));
    assert_eq!(app.dialog, Some(Dialog::Settings));
    shows(&app, &["Theme", "Kubeconfig files", "No kubeconfig files added yet.", "Browse...", "Settings file"]);

    drive(&mut app, |ui| ui.click("Dark").map(drop));
    assert_eq!((app.appearance, app.settings.theme), (Appearance::Dark, Appearance::Dark));
    assert_eq!(app.dialog, Some(Dialog::Settings), "the dialog stays open while settings change");

    // Type a path and add it. Nothing typed, nothing to add.
    drive(&mut app, |ui| ui.click("Add").map(drop));
    assert!(app.settings.kubeconfigs.is_empty());
    let path = fixture("closed-port.yaml");
    let _ = app.update(Message::ImportPathChanged(format!("  {}  ", path.display())));
    drive(&mut app, |ui| ui.click("Add").map(drop));
    assert_eq!(app.settings.kubeconfigs, std::slice::from_ref(&path));
    assert_eq!(app.import_path, "");
    shows(&app, &[&plancia_core::display_path(&path), "Remove"]);
    hides(&app, &["No kubeconfig files added yet."]);

    drive(&mut app, |ui| ui.click("Remove").map(drop));
    assert!(app.settings.kubeconfigs.is_empty());
    drive(&mut app, |ui| ui.click("Done").map(drop));
    assert_eq!(app.dialog, None);
}

#[test]
fn typed_paths_expand_home_and_become_absolute() {
    assert_eq!(typed_path("   "), None);
    assert_eq!(typed_path("/etc/k/config"), Some(PathBuf::from("/etc/k/config")));
    let home = std::env::home_dir().expect("a home directory");
    assert_eq!(typed_path("~/.kube/dev.yaml"), Some(home.join(".kube/dev.yaml")));
    assert_eq!(typed_path("~"), Some(home));
    assert!(typed_path("relative/config").unwrap().is_absolute());
}

/// Importing a kubeconfig: the file is remembered by path, its contexts
/// join the catalog, and both are there again after a restart.
#[test]
fn an_imported_kubeconfig_shows_in_clusters_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("plancia/settings.toml");
    let defaults = [fixture("first.yaml")];
    let (mut app, _) = App::with_settings(None, Settings::default(), Some(settings_path.clone()), None);
    let _ = app.update(Message::CatalogLoaded(Catalog::from_sources(&defaults, &app.settings.kubeconfigs)));
    hides(&app, &["closed"]);

    // The file dialog returns a file (cancelling returns nothing).
    let imported = fixture("closed-port.yaml");
    let _ = app.update(Message::ImportPicked(None));
    assert!(app.settings.kubeconfigs.is_empty());
    let id = open(&mut app, "alpha");
    let _ = app.update(Message::ImportPicked(Some(imported.clone())));
    assert_eq!(app.settings.kubeconfigs, std::slice::from_ref(&imported));
    assert_eq!(app.active, Active::Catalog, "importing shows the catalog");
    assert!(app.tab(id).is_some(), "open clusters stay open");

    // What the reload task delivers, and what the save task writes.
    let _ = app.update(Message::CatalogLoaded(Catalog::from_sources(&defaults, &app.settings.kubeconfigs)));
    shows(&app, &["alpha", "closed", "https://127.0.0.1:1"]);
    // A long path is cut at its start, so the file's name stays in view.
    let path = plancia_core::display_path(&imported);
    let tails = (0..path.len()).filter(|at| path.is_char_boundary(*at)).map(|at| match at {
        0 => path.clone(),
        at => format!("\u{2026}{}", &path[at..]),
    });
    let shown = tails.into_iter().find(|tail| simulator(&app).find(tail.as_str()).is_ok()).expect("the path's end");
    assert!(shown.ends_with("closed-port.yaml"), "{shown}");
    assert_eq!(state(&app, "alpha"), &ConnectionState::Connecting);
    app.settings.save(&settings_path).unwrap();
    let text = std::fs::read_to_string(&settings_path).unwrap();
    assert!(text.contains("closed-port.yaml"), "{text}");
    assert!(!text.contains("placeholder-token"), "only the path is saved: {text}");

    // Restart: read the settings, then the kubeconfigs they name.
    let loaded = Settings::load(&settings_path);
    assert_eq!(loaded.warning, None);
    let (mut restarted, _) = App::with_settings(None, loaded.settings, Some(settings_path), None);
    let _ = restarted.update(Message::CatalogLoaded(Catalog::from_sources(&defaults, &restarted.settings.kubeconfigs)));
    shows(&restarted, &["alpha", "closed"]);

    // Importing the same file again does not list it twice.
    let _ = restarted.update(Message::ImportPicked(Some(imported.clone())));
    assert_eq!(restarted.settings.kubeconfigs, [imported]);
}

#[test]
fn a_missing_or_shadowed_import_is_a_visible_warning() {
    let mut app = app_with(&["first.yaml"]);
    let gone = fixture("gone.yaml");
    let _ = app.update(Message::ImportPicked(Some(gone.clone())));
    let _ = app.update(Message::ImportPicked(Some(fixture("second.yaml"))));
    let _ =
        app.update(Message::CatalogLoaded(Catalog::from_sources(&[fixture("first.yaml")], &app.settings.kubeconfigs)));
    shows(&app, &["alpha", "beta"]);
    let missing = format!("{} was skipped: the file does not exist", plancia_core::display_path(&gone));
    let shadowed = format!(
        "{} was skipped: not shown, because an earlier kubeconfig already has a context of the same name: shared",
        plancia_core::display_path(&fixture("second.yaml"))
    );
    shows(&app, &[&missing, &shadowed]);
}

#[test]
fn a_problem_with_the_settings_file_is_shown_and_can_be_dismissed() {
    let notice = "the settings file /x/settings.toml is not valid (oops), so default settings are used".to_string();
    let (mut app, _) = App::with_settings(None, Settings::default(), None, Some(notice.clone()));
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&[fixture("first.yaml")])));
    // A banner starts with a capital letter, whatever the message does.
    let shown = plancia_ui::widget::sentence(notice.clone());
    shows(&app, &[&shown, "Dismiss"]);
    drive(&mut app, |ui| ui.click("Dismiss").map(drop));
    hides(&app, &[&shown]);

    let _ = app.update(Message::SettingsSaved(Err("disk full".into())));
    shows(&app, &["The settings could not be saved: disk full"]);
    let _ = app.update(Message::SettingsSaved(Ok(())));
}

#[test]
fn favourites_are_starred_grouped_and_kept_in_the_rail() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    hides(&app, &["Favourites", "Other clusters"]);
    // Every cluster has its tile, in kubeconfig order.
    assert_eq!(app.rail_contexts(), ["alpha", "shared", "beta", "orphan"]);
    assert!(has(&app, chrome::rail_item_id("beta")));

    // Star beta: it moves to its own group and to the top of the rail.
    drive(&mut app, |ui| ui.click(selector::id(star_id("beta"))).map(drop));
    assert!(app.is_favourite("beta"));
    assert!(app.tabs.is_empty(), "starring does not open the cluster");
    assert_eq!(
        app.settings.favourites,
        [plancia_core::Favourite { kubeconfig: fixture("second.yaml"), context: "beta".into() }]
    );
    shows(&app, &["Favourites", "Other clusters", "BE"]);
    assert_eq!(app.rail_contexts(), ["beta", "alpha", "shared", "orphan"]);
    {
        // Favourites come first in the list.
        let mut ui = simulator(&app);
        let (beta, alpha) = (ui.find("beta").unwrap(), ui.find("alpha").unwrap());
        assert!(beta.bounds().y < alpha.bounds().y);
    }

    // The avatar of a favourite that is not open opens it.
    drive(&mut app, |ui| ui.click(selector::id(chrome::rail_item_id("beta"))).map(drop));
    let beta = app.tabs.iter().find(|t| t.context == "beta").expect("opened").id;
    assert_eq!(app.active, Active::Cluster(beta));

    // Opening and closing clusters leaves the rail as it is.
    let alpha = open(&mut app, "alpha");
    assert_eq!(app.rail_contexts(), ["beta", "alpha", "shared", "orphan"]);
    let _ = app.update(Message::CloseTab(alpha));
    let _ = app.update(Message::CloseTab(beta));
    assert_eq!(app.rail_contexts(), ["beta", "alpha", "shared", "orphan"]);

    // Its menu removes it from the favourites.
    let _ = app.update(Message::RailMenu(Some("beta".into())));
    shows(&app, &["Connect", "Remove from favourites"]);
    drive(&mut app, |ui| ui.click("Remove from favourites").map(drop));
    assert!(!app.is_favourite("beta"));
    assert!(app.settings.favourites.is_empty());
    assert_eq!(app.rail_menu, None);
    let _ = app.update(Message::ShowCatalog);
    hides(&app, &["Favourites"]);
}

#[test]
fn favourites_follow_the_kubeconfig_file_not_just_the_name() {
    // `shared` is defined by first.yaml here...
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let _ = app.update(Message::ToggleFavourite("shared".into()));
    assert!(app.is_favourite("shared"));
    // ...and by second.yaml once the files are read in the other order.
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&[fixture("second.yaml"), fixture("first.yaml")])));
    assert!(!app.is_favourite("shared"), "another file's `shared` is another cluster");
    assert!(app.cluster_tiles().iter().all(|(_, favourite)| !favourite));
    // A context the catalog does not know cannot be starred.
    let _ = app.update(Message::ToggleFavourite("nope".into()));
    assert_eq!(app.settings.favourites.len(), 1);
}

#[test]
fn the_rail_switches_between_open_clusters() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let alpha = open(&mut app, "alpha");
    let beta = open(&mut app, "beta");
    assert_eq!(app.rail_contexts(), ["alpha", "shared", "beta", "orphan"]);
    assert_eq!(app.active, Active::Cluster(beta));
    // Avatars show initials; the name is in the tooltip and the title bar.
    shows(&app, &["AL", "BE", "beta \u{b7} Overview"]);

    drive(&mut app, |ui| ui.click(selector::id(chrome::rail_item_id("alpha"))).map(drop));
    assert_eq!(app.active, Active::Cluster(alpha));
    drive(&mut app, |ui| ui.click(selector::id(chrome::RAIL_HOME_ID)).map(drop));
    assert_eq!(app.active, Active::Catalog);
    assert_eq!(app.tabs.len(), 2, "going to the catalog closes nothing");

    // The avatar's menu closes its cluster or stars it.
    let _ = app.update(Message::RailMenu(Some("alpha".into())));
    shows(&app, &["Disconnect", "Add to favourites"]);
    drive(&mut app, |ui| ui.click("Add to favourites").map(drop));
    assert!(app.is_favourite("alpha"));
    let _ = app.update(Message::RailMenu(Some("beta".into())));
    drive(&mut app, |ui| ui.click("Disconnect").map(drop));
    assert!(app.tab(beta).is_none());
    assert_eq!(app.rail_contexts(), ["alpha", "shared", "beta", "orphan"]);
    assert_eq!(state(&app, "beta"), &ConnectionState::Disconnected);
}

/// The sidebar is an accordion: groups open and close, the open ones are
/// kept in the settings, and the kinds of a group are chosen in it.
#[test]
fn the_sidebar_groups_kinds_in_an_accordion() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);

    // Workloads is open on a first start; the other groups are closed.
    assert_eq!(app.settings.sidebar_open, ["workloads"]);
    shows(&app, &["Overview", "Nodes", "Workloads", "Pods", "Deployments", "Config", "Network", "Helm"]);
    hides(&app, &["Secrets", "Services", "Role bindings"]);

    // Opening a group selects nothing and is remembered.
    drive(&mut app, |ui| ui.click("Config").map(drop));
    assert_eq!(app.settings.sidebar_open, ["workloads", "config"]);
    assert_eq!(app.tab(id).unwrap().section, Section::Cluster);
    shows(&app, &["ConfigMaps", "Secrets", "Pods"]);
    drive(&mut app, |ui| ui.click("Workloads").map(drop));
    assert_eq!(app.settings.sidebar_open, ["config"]);
    hides(&app, &["Pods", "Deployments"]);

    // An item of a group goes to that kind, whatever section was on screen.
    drive(&mut app, |ui| ui.click("Secrets").map(drop));
    assert_eq!(app.tab(id).unwrap().section, Section::Config);
    pump_live(&runtime, &mut app, id);
    assert_eq!(list(&app, id).kind.kind, "Secret");
    let total = list(&app, id).total().to_string();
    shows(&app, &["Secrets", &total]);

    // Going to a kind of a closed group opens the group.
    let pods = app.tab(id).unwrap().browser.catalog().unwrap().lookup("pods").unwrap().clone();
    let _ = app.update(Message::OpenKind(id, Section::Workloads, pods));
    assert_eq!(app.settings.sidebar_open, ["config", "workloads"]);
    pump_live(&runtime, &mut app, id);
    shows(&app, &["Pods", "40"]);

    // Closing the group that holds the selection keeps the page.
    drive(&mut app, |ui| ui.click("Workloads").map(drop));
    hides(&app, &["Deployments"]);
    assert_eq!(list(&app, id).kind.kind, "Pod");
    shows(&app, &["40"]);

    // The pills above the table are gone: a kind shows once, in the sidebar.
    drive(&mut app, |ui| ui.click("Workloads").map(drop));
    let mut ui = simulator(&app);
    let deployments = ui.find("Deployments").expect("in the sidebar");
    assert!(deployments.bounds().x < plancia_ui::space::CLUSTER_BAR_WIDTH + plancia_ui::space::SIDEBAR_WIDTH);

    // The open groups are part of what is saved.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    app.settings.save(&path).unwrap();
    assert_eq!(Settings::load(&path).settings.sidebar_open, ["config", "workloads"]);
}

/// Every kind the sections list can be reached from the sidebar.
#[test]
fn every_listed_kind_is_reachable_from_the_sidebar() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    // Wide enough for every label: a narrower left menu cuts the long ones.
    app.settings.sidebar_width = 360;
    let catalog = app.tab(id).unwrap().browser.catalog().unwrap().clone();
    let mut reached = 0;
    for section in Section::ALL.into_iter().filter(|s| s.is_group()) {
        if !app.settings.is_sidebar_open(section.key()) {
            let _ = app.update(Message::ToggleGroup(section));
        }
        for group in section.kinds(&catalog) {
            // A titled set of kinds is a group of its own inside the section.
            let key = crate::sidebar::subgroup_key(section, &group.title);
            if !group.title.is_empty() && !app.settings.is_sidebar_open(&key) {
                let _ = app.update(Message::Shell(crate::shell::Msg::ToggleSubgroup(key)));
            }
            for (label, kind) in group.kinds {
                let mut ui = simulator(&app);
                assert!(ui.find(label.as_str()).is_ok(), "{label} should be in the sidebar under {section:?}");
                drop(ui);
                let _ = app.update(Message::OpenKind(id, section, kind.clone()));
                assert_eq!(app.tab(id).unwrap().section, section);
                assert_eq!(app.tab(id).unwrap().browser.current_kind(), Some(&kind), "{label}");
                reached += 1;
            }
        }
        let _ = app.update(Message::ToggleGroup(section));
    }
    assert!(reached >= 5, "the fake cluster serves several kinds: {reached}");
}

// ---------------------------------------------------------------------
// M1: the resource browser, against the fake API server.
// ---------------------------------------------------------------------

/// A cluster tab that is connected and knows what the cluster serves.
/// The tasks `update` returns are dropped in these tests, so the helpers
/// below do by hand what the runtime would: run the request, then deliver
/// its message.
fn connected(runtime: &Runtime, server: &FakeApiServer) -> (App, TabId) {
    let mut app = App::with_catalog(Catalog::from_paths(&[server.kubeconfig()]));
    let id = open(&mut app, fake_apiserver::CONTEXT);
    let catalog = app.catalog.clone();
    let session = runtime
        .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
        .unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let listed = runtime.block_on(session.namespaces());
    let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
    assert_eq!(app.tab(id).unwrap().browser.api, Api::Loading);
    let api = runtime.block_on(session.discover());
    let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
    (app, id)
}

fn list(app: &App, id: TabId) -> &List {
    app.tab(id).unwrap().browser.list.as_ref().expect("a list on screen")
}

/// Deliver batches from the tab's store until `done` holds.
fn pump(runtime: &Runtime, app: &mut App, id: TabId, what: &str, done: impl Fn(&App) -> bool) {
    let store = app.tab(id).unwrap().browser.store.clone().expect("a store");
    let started = Instant::now();
    while !done(app) {
        assert!(started.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        let next = async { tokio::time::timeout(Duration::from_millis(500), store.updates().boxed().next()).await };
        if let Ok(Some(batch)) = runtime.block_on(next) {
            let _ = app.update(Message::Resources(id, app.connection(id), Arc::new(batch)));
        }
        read_detail(runtime, app, id);
    }
}

/// Do what the app's runtime does when the side panel shows an object the
/// list holds only a part of: read the whole of it from the cluster.
fn read_detail(runtime: &Runtime, app: &mut App, id: TabId) {
    if let Some((kind, key)) = app.tab(id).unwrap().browser.stale_detail() {
        perform(runtime, app, id, Effect::Fetch(kind, key));
    }
}

/// Press the row at a display position, and read its object if the side
/// panel needs it.
fn select_row(runtime: &Runtime, app: &mut App, id: TabId, position: usize) {
    let _ = app.update(Message::SelectRow(id, position));
    read_detail(runtime, app, id);
}

fn pump_live(runtime: &Runtime, app: &mut App, id: TabId) {
    pump(runtime, app, id, "the list", |app| list(app, id).status == WatchStatus::Live);
}

/// Do what the app's runtime does with a browser effect.
fn perform(runtime: &Runtime, app: &mut App, id: TabId, effect: Effect) {
    let session = app.tab(id).unwrap().session.clone().unwrap();
    let connection = app.connection(id);
    match effect {
        Effect::None
        | Effect::ListOpened
        | Effect::Copy(_)
        | Effect::ScrollYaml(_)
        | Effect::ScrollTable(_)
        | Effect::FocusPicker
        | Effect::FocusScale
        | Effect::FocusEditor
        | Effect::Focus(_)
        | Effect::Editor(_)
        | Effect::Forward(..)
        | Effect::CheckAccess(..)
        | Effect::OpenLogs(..)
        | Effect::OpenShell(..)
        | Effect::OpenFiles(..)
        | Effect::NodeShell(_)
        | Effect::Upload(..)
        | Effect::Pin(..)
        | Effect::View(_)
        | Effect::Create
        | Effect::FocusFilter => {}
        Effect::Automate(name, targets) => {
            let _ = app.update(Message::Automations(id, crate::automations::Event::RunOn(name, targets)));
        }
        Effect::FetchForEdit(kind, key) => {
            let schema = runtime.block_on(session.schema(&kind)).ok().flatten().map(Arc::new);
            let object = runtime.block_on(session.fetch(&kind, &key)).map(Arc::new);
            let _ = app.update(Message::EditLoaded(id, connection, kind.clone(), key.clone(), object));
            let _ = app.update(Message::SchemaLoaded(id, connection, kind, key, schema));
        }
        Effect::FetchSecret(kind, key) => {
            let object = runtime.block_on(session.fetch(&kind, &key)).map(Arc::new);
            let _ = app.update(Message::SecretLoaded(id, connection, kind, key, object));
        }
        Effect::SaveSecret(kind, key, sealed) => {
            let saved = runtime.block_on(session.patch(&kind, &key, sealed.patch(), "save Secret")).map(Arc::new);
            let _ = app.update(Message::SecretSaved(id, connection, kind, key, saved));
        }
        Effect::ApplyYaml(kind, key, text, dry_run) => {
            let applied = runtime.block_on(session.apply_yaml(&kind, &key, &text, dry_run)).map(Arc::new);
            let _ = app.update(Message::Applied(id, connection, kind, key, dry_run, applied));
        }
        Effect::Operate(targets, operation) => {
            let outcomes = targets
                .into_iter()
                .map(|target| {
                    let result = runtime.block_on(session.operate(&operation, &target.kind, &target.key));
                    (target, result.map_err(|err| err.to_string()))
                })
                .collect();
            let _ = app.update(Message::Operated(id, connection, operation, Arc::new(outcomes)));
        }
        Effect::LoadColumns(kind) => {
            let columns = runtime.block_on(session.printer_columns(&kind));
            let _ = app.update(Message::ColumnsLoaded(id, connection, kind, columns));
        }
        Effect::Fetch(kind, key) => {
            let object = runtime.block_on(session.fetch(&kind, &key)).map(Arc::new);
            let _ = app.update(Message::Fetched(id, connection, kind, key, object));
        }
    }
}

/// Choose these namespaces in the cluster's picker; none means all.
fn choose(app: &mut App, id: TabId, namespaces: &[&str]) {
    let pick = |event| Message::Browse(id, Action::Namespaces(event));
    let _ = app.update(pick(picker::Event::Open));
    let _ = app.update(pick(picker::Event::All));
    for namespace in namespaces {
        let _ = app.update(pick(picker::Event::Toggle(namespace.to_string())));
    }
    let _ = app.update(pick(picker::Event::Close));
}

/// The namespace of each watch that feeds the list on screen.
fn scopes(app: &App, id: TabId) -> Vec<Option<&str>> {
    list(app, id).scope.queries.iter().map(|q| q.namespace.as_deref()).collect()
}

fn names(app: &App, id: TabId, count: usize) -> Vec<String> {
    let list = list(app, id);
    (0..count.min(list.len())).map(|i| list.row(i).unwrap().key.name.clone()).collect()
}

fn pod_name(index: usize) -> String {
    sample_pod(index)["metadata"]["name"].as_str().unwrap().to_string()
}

fn small_cluster() -> Behaviour {
    Behaviour::with_namespaces(&[("shop", "Active"), ("payments", "Active"), ("search", "Active")])
        .with_pods(40)
        .with_object(
            "nodes",
            json!({"metadata": {"name": "node-00"}, "status": {
            "conditions": [{"type": "Ready", "status": "True"}], "nodeInfo": {"kubeletVersion": "v1.34.1"}}}),
        )
        .with_object("configmaps", json!({"metadata": {"name": "settings", "namespace": "shop"}, "data": {"a": "1"}}))
        .with_object(
            "secrets",
            json!({"metadata": {"name": "db", "namespace": "shop"}, "type": "Opaque",
            "data": {"password": "c2VjcmV0"}}),
        )
        .with_object(
            "widgets",
            json!({"metadata": {"name": "first", "namespace": "shop", "labels": {"team": "blue"}},
            "spec": {"size": 3}, "status": {"conditions": [{"type": "Ready", "status": "True"}]}}),
        )
}

/// The first half of the M1 exit test, without a cluster: a built-in kind
/// is browsed live, filtered, sorted and inspected.
#[test]
fn a_built_in_kind_is_browsed_live() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);

    // The section offers the kinds the cluster serves, and opens the first.
    drive(&mut app, |ui| ui.click("Pods").map(drop));
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    shows(&app, &["Pods", "Deployments"]);
    // The cluster page was watching the pods already, so the list opens
    // with whatever of them has arrived, under its header.
    shows(&app, &["NAME", "NAMESPACE", "STATUS"]);
    hides(&app, &["No pods"]);
    hides(&app, &["StatefulSets", "DaemonSets"]);
    pump_live(&runtime, &mut app, id);
    shows(&app, &["40", "NAME", "NAMESPACE", "READY", "STATUS", "RESTARTS", "NODE", "AGE"]);
    shows(&app, &["Running", "2/2", "node-03"]);
    // Refresh reads the list again and keeps the rows meanwhile.
    let _ = app.update(Message::Browse(id, Action::Refresh));
    assert!(list(&app, id).is_refreshing());
    assert_eq!(list(&app, id).total(), 40);
    pump(&runtime, &mut app, id, "the refresh", |app| !list(app, id).is_refreshing());
    assert_eq!((list(&app, id).total(), list(&app, id).status.clone()), (40, WatchStatus::Live));

    // Unsorted, rows go by namespace and name.
    let first = names(&app, id, 40);
    let mut sorted = first.clone();
    sorted.sort();
    assert_eq!(list(&app, id).row(0).unwrap().key.namespace.as_deref(), Some("batch"));
    assert_ne!(first, sorted, "namespace comes before name");

    // Live: a change on the server shows up without asking.
    let mut crashed = sample_pod(0);
    crashed["status"]["containerStatuses"][0]["state"] = json!({"waiting": {"reason": "ImagePullBackOff"}});
    server.apply("pods", crashed);
    server
        .apply("pods", json!({"metadata": {"name": "aaa-new", "namespace": "batch"}, "status": {"phase": "Pending"}}));
    server.delete("pods", Some("payments"), &pod_name(1));
    pump(&runtime, &mut app, id, "the changes", |app| {
        let list = list(app, id);
        list.total() == 40 && names(app, id, 1) == ["aaa-new"]
    });
    shows(&app, &["aaa-new", "Pending", "40"]);

    // The text filter narrows the list as typed.
    let _ = app.update(Message::SetFilter(id, "ImagePull".into()));
    shows(&app, &["1 of 40", &pod_name(0)]);
    // The status column is too narrow for the word at this size: it is
    // cut in the cell, and whole in the row.
    let status = &list(&app, id).row(0).unwrap().cells[3];
    assert!(matches!(status, plancia_core::CellValue::Status { label, .. } if label == "ImagePullBackOff"));
    hides(&app, &["aaa-new"]);
    let _ = app.update(Message::SetFilter(id, "no such thing".into()));
    shows(&app, &["0 of 40", "Nothing matches \u{201c}no such thing\u{201d}", "Clear the filter"]);
    drive(&mut app, |ui| ui.click("Clear the filter").map(drop));
    assert_eq!(list(&app, id).len(), 40);
    let _ = app.update(Message::SetFilter(id, String::new()));

    // Pressing a header sorts; restarts sort as numbers.
    drive(&mut app, |ui| ui.click("RESTARTS").map(drop));
    drive(&mut app, |ui| ui.click("RESTARTS").map(drop));
    assert_eq!(list(&app, id).sort, Some(Sort { column: 4, descending: true }));
    let top = list(&app, id).row(0).unwrap();
    assert_eq!(top.key.name, pod_name(19), "the crash-looping pod has the most restarts");
    drive(&mut app, |ui| ui.click("RESTARTS").map(drop));
    assert_eq!(list(&app, id).sort, None);

    // The namespace filter asks the server for that namespace only.
    choose(&mut app, id, &["shop"]);
    assert_eq!(scopes(&app, id), [Some("shop")]);
    pump_live(&runtime, &mut app, id);
    shows(&app, &["8", "shop"]);
    assert!((0..8).all(|i| list(&app, id).row(i).unwrap().key.namespace.as_deref() == Some("shop")));
    assert!(server.requests().iter().any(|r| r.starts_with("GET /api/v1/namespaces/shop/pods?")));
    choose(&mut app, id, &[]);
    pump(&runtime, &mut app, id, "all namespaces again", |app| list(app, id).total() == 40);

    // Selecting a row opens the read-only detail panel.
    let position = (0..40).find(|&i| list(&app, id).row(i).unwrap().key.name == pod_name(0)).unwrap();
    select_row(&runtime, &mut app, id, position);
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!(detail.state, DetailState::Ready);
    shows(&app, &["Pod", "Summary", "YAML", "Properties", "Labels", "Conditions", "Controlled by"]);
    shows(&app, &["app.kubernetes.io/name=web", "PodScheduled", "ContainersReady"]);
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Yaml));
    let yaml = app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml.source();
    assert!(yaml.contains("kind: Pod") && yaml.contains("ImagePullBackOff"), "{yaml}");
    assert!(yaml.contains("serviceAccountName: web") && !yaml.contains("managedFields"), "{yaml}");

    // The panel follows the object: a change, then its deletion.
    let mut healed = sample_pod(0);
    healed["metadata"]["labels"]["healed"] = json!("done");
    server.apply("pods", healed);
    pump(&runtime, &mut app, id, "the new version", |app| {
        app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml.source().contains("healed: done")
    });
    server.delete("pods", Some("shop"), &pod_name(0));
    pump(&runtime, &mut app, id, "the deletion", |app| app.tab(id).unwrap().browser.detail.as_ref().unwrap().deleted);
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Summary));
    shows(&app, &["This object was deleted.", "39"]);
    let _ = app.update(Message::CloseDetail(id));
    assert!(app.tab(id).unwrap().browser.detail.is_none());
    assert!(!list(&app, id).selection.is_empty(), "closing the panel keeps the selection");
}

/// The other half: a custom resource takes the same path, with the
/// columns its definition declares, and so does every other kind.
#[test]
fn custom_resources_and_every_other_kind_can_be_browsed() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    // Wide enough for the longest kind: a narrower left menu cuts it.
    app.settings.sidebar_width = 360;

    // Custom Resources lists the custom kinds by API group, then the
    // built-in kinds no other section has.
    let _ = app.update(Message::SelectSection(id, Section::CustomResources));
    let catalog = app.tab(id).unwrap().browser.catalog().unwrap().clone();
    let groups = Section::CustomResources.kinds(&catalog);
    let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(titles, ["argoproj.io", "example.test", OTHER_KINDS]);
    assert_eq!(
        groups[2].kinds.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(),
        ["CustomResourceDefinition"]
    );
    // Each is a group of its own, closed until it is opened.
    shows(&app, &["example.test", "Other built-in kinds"]);
    hides(&app, &["CustomResourceDefinition"]);
    for title in &titles {
        let key = crate::sidebar::subgroup_key(Section::CustomResources, title);
        let _ = app.update(Message::Shell(crate::shell::Msg::ToggleSubgroup(key)));
    }
    shows(&app, &["example.test", "Widget", "Other built-in kinds", "CustomResourceDefinition"]);
    // Every kind the cluster serves is offered by some section.
    for kind in catalog.kinds() {
        let offered =
            Section::ALL.iter().any(|s| s.kinds(&catalog).iter().any(|g| g.kinds.iter().any(|(_, k)| k == kind)));
        assert!(offered, "{} is not reachable", kind.id());
    }

    // Entering the section opened its first kind, Argo CD's Application;
    // a custom kind's columns are read from its definition first.
    let widget = catalog.lookup("widgets").unwrap().clone();
    let first = catalog.lookup("applications").unwrap().clone();
    assert_eq!(app.tab(id).unwrap().browser.opening.as_ref(), Some(&first));
    let _ = app.update(Message::OpenKind(id, Section::CustomResources, widget.clone()));
    assert_eq!(app.tab(id).unwrap().browser.opening.as_ref(), Some(&widget));
    shows(&app, &["Widget", "Reading the columns of Widget."]);
    perform(&runtime, &mut app, id, Effect::LoadColumns(widget.clone()));
    pump_live(&runtime, &mut app, id);
    shows(&app, &["Widget", "NAME", "NAMESPACE", "SIZE", "READY", "AGE", "first", "True", "3"]);
    assert!(!list(&app, id).view.metadata_only);

    // The second visit needs no request for the columns.
    let _ = app.update(Message::SelectSection(id, Section::Nodes));
    let _ = app.update(Message::SelectSection(id, Section::CustomResources));
    assert!(app.tab(id).unwrap().browser.opening.is_none());
    assert_eq!(list(&app, id).total(), 1, "and the list is still in the store");

    // A kind without specific columns is listed from metadata only; the
    // detail panel reads the whole object when a row is selected.
    let definitions = catalog.lookup("customresourcedefinitions").unwrap().clone();
    let _ = app.update(Message::OpenKind(id, Section::CustomResources, definitions.clone()));
    pump_live(&runtime, &mut app, id);
    assert!(list(&app, id).view.metadata_only);
    shows(&app, &["CustomResourceDefinition", "widgets.example.test"]);
    assert_eq!(list(&app, id).total(), 2, "the definitions of Widget and of Argo CD's Application");
    assert!(!list(&app, id).kind.namespaced, "so the page has no namespace filter");
    let _ = app.update(Message::SelectRow(id, 1));
    assert_eq!(app.tab(id).unwrap().browser.detail.as_ref().unwrap().state, DetailState::Loading);
    shows(&app, &["Reading the whole object...", "widgets.example.test"]);
    hides(&app, &["Conditions"]);
    perform(&runtime, &mut app, id, Effect::Fetch(definitions, ObjKey::new(None, "widgets.example.test")));
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!(detail.state, DetailState::Ready);
    assert!(detail.yaml.source().contains("additionalPrinterColumns"));

    // Secrets list their keys but never show their values.
    let _ = app.update(Message::SelectSection(id, Section::Config));
    let secrets = catalog.lookup("secrets").unwrap().clone();
    let _ = app.update(Message::OpenKind(id, Section::Config, secrets));
    pump_live(&runtime, &mut app, id);
    shows(&app, &["Secrets", "Opaque"]);
    select_row(&runtime, &mut app, id, 0);
    let yaml = app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml.source();
    assert!(yaml.contains("password:") && !yaml.contains("c2VjcmV0"), "{yaml}");
}

#[test]
fn watches_follow_what_is_on_screen() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let store = app.tab(id).unwrap().browser.store.clone().unwrap();
    let wait = |what: &str, check: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !check() {
            assert!(started.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    // A cluster opens on its page, which watches what it shows: here the
    // nodes, the pods, the Deployments, the ReplicaSets and the events.
    let watched = |store: &plancia_core::ResourceStore| store.watches().iter().filter(|w| w.subscribers > 0).count();
    assert_eq!(watched(&store), 5);

    // A list on screen is one watch; moving on leaves it without users.
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    assert_eq!(watched(&store), 1, "the page's watches were let go when it was left");
    let _ = app.update(Message::SelectSection(id, Section::Nodes));
    pump_live(&runtime, &mut app, id);
    let watches = store.watches();
    assert_eq!(watched(&store), 2);
    let users = |plural: &str| watches.iter().find(|w| w.query.kind.plural == plural).unwrap().subscribers;
    // The nodes roll up their pods, so the pods are still watched.
    assert_eq!((users("pods"), users("nodes")), (1, 1));

    // A section that lists nothing of the cluster uses none.
    let _ = app.update(Message::SelectSection(id, Section::Automations));
    assert!(store.watches().iter().all(|w| w.subscribers == 0));

    // Reconnecting starts over; closing the tab stops everything.
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    drop(store);
    let _ = app.update(Message::CloseTab(id));
    wait("the watches to close", &|| server.open_watches() == 0);
}

#[test]
fn a_forbidden_kind_says_so_and_discovery_failures_can_be_retried() {
    let runtime = Runtime::new().unwrap();
    let behaviour = Behaviour { forbid: vec!["pods".into()], ..small_cluster() };
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump(&runtime, &mut app, id, "the failure", |app| matches!(list(app, id).status, WatchStatus::Failed(_)));
    shows(&app, &["Pods", "0"]);
    let WatchStatus::Failed(error) = &list(&app, id).status else { unreachable!() };
    assert!(error.starts_with("not allowed to watch pods (403 Forbidden)"), "{error}");
    shows(&app, &[&plancia_ui::widget::sentence(format!("{error}.")), "Retry"]);
    hides(&app, &["No pods"]);

    // A discovery that fails shows why, with a way to try again.
    let failure = SessionError::Timeout { server: server.url.clone(), after: Duration::from_secs(15) };
    let _ = app.update(Message::ApiLoaded(id, app.connection(id), Err(failure.clone())));
    shows(&app, &[&plancia_ui::widget::sentence(failure.to_string()), "Retry"]);
    // A late answer from an earlier connection is ignored.
    drive(&mut app, |ui| ui.click("Retry").map(drop));
    assert_eq!(app.tab(id).unwrap().browser.api, Api::NotLoaded);
    let _ = app.update(Message::ApiLoaded(id, app.connection(id) - 1, Err(failure)));
    assert_eq!(app.tab(id).unwrap().browser.api, Api::NotLoaded);
}

/// The size the M1 exit test names. The list holds 5,000 rows; the view
/// builds only the ones in view, wherever the list is scrolled to, and a
/// frame's worth of work stays small.
#[test]
fn five_thousand_pods_stay_cheap_to_draw() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(Behaviour::default().with_pods(5000)));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    assert_eq!(list(&app, id).total(), 5000);
    shows(&app, &["5000"]);

    let name = |position: usize| list(&app, id).row(position).unwrap().key.name.clone();
    let (first, middle, last) = (name(0), name(2500), name(4999));
    shows(&app, &[&first, &name(10)]);
    hides(&app, &[&name(60), &middle, &last]);

    let _ = app.update(Message::Browse(id, Action::TableScrolled(32.0 * 2500.0, 600.0)));
    shows(&app, &[&middle]);
    hides(&app, &[&first, &last]);
    let _ = app.update(Message::Browse(id, Action::TableScrolled(32.0 * 5000.0, 600.0)));
    shows(&app, &[&last]);

    // Build and lay out the page at 60 scroll positions. The time includes
    // setting up a simulator (renderer, fonts) for each, so it is an upper
    // bound that only catches a view that walks all 5,000 rows.
    let started = Instant::now();
    for step in 0..60 {
        let _ = app.update(Message::Browse(id, Action::TableScrolled(32.0 * 80.0 * step as f32, 600.0)));
        let mut ui = simulator(&app);
        assert!(ui.find("5000").is_ok());
    }
    let per_frame = started.elapsed() / 60;
    println!("5,000 pods: simulator, view, layout and a text search take {per_frame:?} per position (unoptimised)");
    assert!(per_frame < Duration::from_millis(400), "{per_frame:?} per position");

    // Filtering and sorting 5,000 rows, as on every keystroke and batch.
    let started = Instant::now();
    let _ = app.update(Message::SetFilter(id, "crashloop".into()));
    let filtered = started.elapsed();
    assert_eq!(list(&app, id).len(), 100);
    let _ = app.update(Message::SetFilter(id, String::new()));
    let started = Instant::now();
    let _ = app.update(Message::SortBy(id, 3));
    println!("5,000 pods: filter {filtered:?}, sort by status {:?} (unoptimised build)", started.elapsed());
    assert!(matches!(list(&app, id).row(0).unwrap().cells[3], plancia_core::CellValue::Status { .. }));
}

// ---------------------------------------------------------------------
// The UI review before M2: one namespace choice per cluster, the detail
// drawer, selectable text and the folding YAML view.
// ---------------------------------------------------------------------

#[test]
fn one_namespace_choice_drives_every_namespaced_list() {
    let runtime = Runtime::new().unwrap();
    let behaviour = small_cluster()
        .with_object("deployments", json!({"metadata": {"name": "web", "namespace": "shop"}, "spec": {"replicas": 1}}))
        .with_object(
            "deployments",
            json!({"metadata": {"name": "api", "namespace": "search"}, "spec": {"replicas": 1}}),
        );
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    let catalog = app.tab(id).unwrap().browser.catalog().unwrap().clone();
    let kind = |name: &str| catalog.lookup(name).unwrap().clone();

    let _ = app.update(Message::OpenKind(id, Section::Workloads, kind("pods")));
    pump_live(&runtime, &mut app, id);
    assert_eq!(scopes(&app, id), [None]);
    assert_eq!(list(&app, id).total(), 40);

    // Two namespaces: a watch each, and the list has the pods of both.
    choose(&mut app, id, &["shop", "payments"]);
    assert_eq!(scopes(&app, id), [Some("payments"), Some("shop")]);
    pump_live(&runtime, &mut app, id);
    assert_eq!(list(&app, id).total(), 16);
    shows(&app, &["16", "2 namespaces"]);
    let browser = &app.tab(id).unwrap().browser;
    assert_eq!(browser.count(&kind("pods")), Some(16));
    // The overview's watch of every namespace is still running: the
    // Deployments are counted from it, in the chosen namespaces.
    assert_eq!(browser.count(&kind("deployments")), Some(1), "one of the two is in a chosen namespace");
    assert_eq!(browser.count(&kind("secrets")), None, "a kind nobody watches has no count");

    // Another namespaced kind reads the same choice without being told.
    let _ = app.update(Message::OpenKind(id, Section::Workloads, kind("deployments")));
    assert_eq!(scopes(&app, id), [Some("payments"), Some("shop")]);
    pump_live(&runtime, &mut app, id);
    assert_eq!(names(&app, id, 5), ["web"], "the deployment in search is outside the choice");
    assert_eq!(app.tab(id).unwrap().browser.count(&kind("pods")), Some(16), "still counted during its grace period");

    // A cluster-scoped kind ignores it, and changing the choice while it
    // is on screen leaves its list alone.
    let _ = app.update(Message::OpenKind(id, Section::Nodes, kind("nodes")));
    assert_eq!(scopes(&app, id), [None]);
    pump_live(&runtime, &mut app, id);
    assert_eq!(list(&app, id).total(), 1);
    choose(&mut app, id, &["search"]);
    assert_eq!(scopes(&app, id), [None]);
    assert_eq!(list(&app, id).total(), 1);
    assert_eq!(list(&app, id).status, WatchStatus::Live, "not opened again");

    // The choice made over the nodes holds for the next namespaced list.
    let _ = app.update(Message::OpenKind(id, Section::Workloads, kind("deployments")));
    pump_live(&runtime, &mut app, id);
    assert_eq!(names(&app, id, 5), ["api"]);

    // More namespaces than are watched one by one: a single watch of all
    // of them, filtered in the app.
    let many: Vec<String> = (0..8).map(|i| format!("team-{i}")).collect();
    for name in &many {
        server.apply("pods", json!({"metadata": {"name": "one", "namespace": name}, "status": {"phase": "Running"}}));
    }
    let _ = app.update(Message::OpenKind(id, Section::Workloads, kind("pods")));
    let chosen: Vec<&str> = many[..6].iter().map(String::as_str).collect();
    choose(&mut app, id, &chosen);
    assert_eq!(scopes(&app, id), [None]);
    pump(&runtime, &mut app, id, "the six pods", |app| {
        list(app, id).status == WatchStatus::Live && list(app, id).total() == 6
    });
    let listed: Vec<String> = (0..6).map(|i| list(&app, id).row(i).unwrap().key.namespace.clone().unwrap()).collect();
    assert_eq!(listed, many[..6]);
    // A pod that appears outside the choice does not join the list.
    server.apply("pods", json!({"metadata": {"name": "two", "namespace": "team-7"}}));
    server.apply("pods", json!({"metadata": {"name": "two", "namespace": "team-0"}}));
    pump(&runtime, &mut app, id, "the new pod", |app| list(app, id).total() == 7);
    assert!((0..7).all(|i| list(&app, id).row(i).unwrap().key.namespace.as_deref() != Some("team-7")));

    // Back to all: everything again.
    choose(&mut app, id, &[]);
    pump(&runtime, &mut app, id, "all pods", |app| list(app, id).total() == 50);
}

#[test]
fn the_namespace_picker_searches_and_checks() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let pick = |event| Message::Browse(id, Action::Namespaces(event));

    // Closed, it says what is chosen; open, it lists the cluster's namespaces.
    shows(&app, &["All namespaces"]);
    hides(&app, &["0 of 3 selected"]);
    drive(&mut app, |ui| ui.click("All namespaces").map(drop));
    assert!(app.tab(id).unwrap().browser.picker.open);
    shows(&app, &["payments", "search", "shop", "0 of 3 selected", "Clear"]);

    // Typing narrows the list; pressing a name checks it and the list follows.
    let _ = app.update(pick(picker::Event::Search("sh".into())));
    let browser = &app.tab(id).unwrap().browser;
    assert_eq!(picker::matches(&browser.namespace_names, &browser.picker.search), ["shop"]);
    let _ = app.update(pick(picker::Event::Search("zzz".into())));
    shows(&app, &["No namespace matches"]);
    let _ = app.update(pick(picker::Event::Search(String::new())));
    drive(&mut app, |ui| ui.click("shop").map(drop));
    assert_eq!(scopes(&app, id), [Some("shop")]);
    shows(&app, &["1 of 3 selected"]);
    assert!(app.tab(id).unwrap().browser.picker.open, "the menu stays open for more");

    // The keyboard: Down twice from "all" is the second name, Enter
    // checks it and closes.
    let key =
        |named| Message::Shell(crate::shell::Msg::Key(iced::keyboard::Key::Named(named), Default::default(), false));
    let _ = app.update(key(iced::keyboard::key::Named::ArrowDown));
    let _ = app.update(key(iced::keyboard::key::Named::ArrowDown));
    let _ = app.update(pick(picker::Event::Confirm));
    assert_eq!(scopes(&app, id), [Some("search"), Some("shop")]);
    assert!(!app.tab(id).unwrap().browser.picker.open);
    pump_live(&runtime, &mut app, id);
    shows(&app, &["2 namespaces", "16"]);

    // Escape closes without changing anything; "Clear" goes back to all.
    let _ = app.update(pick(picker::Event::Open));
    let _ = app.update(key(iced::keyboard::key::Named::Escape));
    assert!(!app.tab(id).unwrap().browser.picker.open);
    assert_eq!(scopes(&app, id).len(), 2);
    let _ = app.update(pick(picker::Event::Open));
    drive(&mut app, |ui| ui.click("Clear").map(drop));
    assert_eq!(scopes(&app, id), [None]);
}

#[test]
fn the_detail_drawer_keeps_the_pointer_and_can_be_resized() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    select_row(&runtime, &mut app, id, 0);
    let selected = list(&app, id).selection.clone();

    // A press on the drawer's text is not a press on the row under it.
    for target in ["Properties", "Labels", "Controlled by"] {
        let mut ui = simulator(&app);
        ui.click(target).expect("text of the drawer");
        let messages: Vec<Message> = ui.into_messages().collect();
        assert!(!messages.iter().any(|m| matches!(m, Message::SelectRow(..))), "{target}: {messages:?}");
    }
    assert_eq!(list(&app, id).selection, selected);
    // Rows beside the drawer still answer. The list is as wide as the
    // room left of the panel, so its header and buttons stay in view and
    // long names are cut there: press the first row that shows this cut.
    let drag = |event| Message::Browse(id, Action::Drawer(event));
    let beside = list(&app, id).row(3).unwrap().key.name.clone();
    let mut pressed = String::new();
    let app_drawer_width = app.drawer.width();
    drive(&mut app, |ui| {
        // The panel pushes the view: the filter ends left of the panel.
        let filter = ui.find("Filter this list").expect("the filter").bounds();
        let panel = 1200.0 - app_drawer_width;
        assert!(
            filter.x + filter.width <= panel,
            "the filter ends at {} under a panel from {panel}",
            filter.x + filter.width
        );
        pressed = (4..=beside.len())
            .rev()
            .map(|kept| if kept == beside.len() { beside.clone() } else { format!("{}\u{2026}", &beside[..kept]) })
            .find(|text| ui.find(text.as_str()).is_ok())
            .expect("the row's name, whole or cut");
        ui.click(pressed.as_str()).map(drop)
    });
    let current = list(&app, id).current.as_ref().map(|k| k.name.clone()).unwrap();
    assert!(current.starts_with(pressed.trim_end_matches('\u{2026}')), "{current} is not {pressed}");
    assert_ne!(Some(&current), selected.iter().next().map(|k| &k.name), "another row took the press");
    let _ = app.update(drag(drawer::Event::Reset));

    // Dragging the edge left widens the drawer, within its limits, and the
    // width outlives closing it.
    let drag = |event| Message::Browse(id, Action::Drawer(event));
    assert_eq!(app.drawer.width(), 460.0);
    for event in [drawer::Event::Grab, drawer::Event::Drag(700.0), drawer::Event::Drag(600.0), drawer::Event::Drop] {
        let _ = app.update(drag(event));
    }
    assert_eq!(app.drawer.width(), 560.0);
    let _ = app.update(Message::CloseDetail(id));
    select_row(&runtime, &mut app, id, 1);
    assert_eq!(app.drawer.width(), 560.0);
    for event in [drawer::Event::Grab, drawer::Event::Drag(100.0), drawer::Event::Drag(900.0), drawer::Event::Drop] {
        let _ = app.update(drag(event));
    }
    assert_eq!(app.drawer.width(), 360.0, "no narrower than the minimum");
    let _ = app.update(drag(drawer::Event::Reset));
    assert_eq!(app.drawer.width(), 460.0);
}

#[test]
fn text_can_be_selected_or_copied_and_yaml_folds() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    select_row(&runtime, &mut app, id, 0);
    let name = list(&app, id).row(0).unwrap().key.name.clone();
    let section = app.tab(id).unwrap().section;
    let now = app.now;
    let act = |app: &mut App, action| app.tabs[0].browser.act(section, action, Vec::new(), now);

    // The properties are text that can be selected, never edited.
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    let labels: Vec<&str> = detail.properties.iter().map(|p| p.label).collect();
    assert_eq!(labels, ["Name", "Namespace", "Kind", "Created", "Controlled by", "UID", "Resource version"]);
    assert_eq!(detail.properties[0].value.text().trim_end(), name);
    let select_all = iced::widget::text_editor::Action::SelectAll;
    let typing = iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Insert('x'));
    act(&mut app, Action::Property(0, select_all.clone()));
    act(&mut app, Action::Property(0, typing.clone()));
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!(detail.properties[0].value.selection().as_deref(), Some(name.as_str()));
    assert_eq!(detail.properties[0].value.text().trim_end(), name);

    // Labels and annotations are copied whole by pressing them. Each copy
    // says so in a toast; they go away after five seconds.
    assert_eq!(act(&mut app, Action::Copy("app=web".into())), Effect::Copy("app=web".into()));
    shows(&app, &["Copied app=web"]);
    assert_eq!(act(&mut app, Action::CopyProperty(0)), Effect::Copy(name.clone()));
    shows(&app, &["Copied name"]);
    app.tabs[0].browser.tick(now + 5);
    assert!(app.tab(id).unwrap().browser.toasts.is_empty());
    hides(&app, &["Copied app=web"]);

    // The header says what the object is and how it stands.
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!(detail.status.as_ref().map(|(_, word)| word.as_str()), Some("Running"));
    shows(&app, &["Pod", "in batch", &name]);

    // Escape closes the drawer; the row keeps the selection and the keyboard.
    let escape = iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape);
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(escape, Default::default(), false)));
    assert!(app.tab(id).unwrap().browser.detail.is_none());
    assert!(app.shell.focus.is_current(crate::keys::TABLE));
    select_row(&runtime, &mut app, id, 0);

    // The YAML: selectable, read-only, copied whole, and its blocks fold.
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Yaml));
    let whole = app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml.source();
    act(&mut app, Action::Yaml(typing));
    act(&mut app, Action::Yaml(select_all));
    let yaml = &app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml;
    assert_eq!(yaml.source(), whole);
    assert_eq!(yaml.selection().map(|s| s.trim_end().to_string()), Some(whole.trim_end().to_string()));
    assert_eq!(act(&mut app, Action::CopyYaml), Effect::Copy(whole.clone()));

    let metadata = whole.lines().position(|l| l == "metadata:").unwrap();
    let lines = whole.lines().count();
    act(&mut app, Action::Fold(metadata));
    let yaml = &app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml;
    assert!(yaml.len() < lines && yaml.shown_text().contains("metadata:  \u{2026} "), "{}", yaml.shown_text());
    assert_eq!(yaml.source(), whole, "folding hides lines, it does not drop them");
    shows(&app, &["Expand all"]);

    // A new version of the object keeps the fold.
    let mut changed = sample_pod(13);
    assert_eq!(changed["metadata"]["name"], name.as_str());
    changed["status"]["phase"] = json!("Failed");
    server.apply("pods", changed);
    pump(&runtime, &mut app, id, "the new version", |app| {
        app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml.source().contains("phase: Failed")
    });
    let yaml = &app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml;
    assert!(yaml.shown_text().contains("metadata:  \u{2026} "));
    act(&mut app, Action::FoldAll(false));
    assert!(!app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml.has_folds());

    // The wheel over the text or the gutter scrolls the whole view.
    let wheel = iced::widget::text_editor::Action::Scroll { lines: 3 };
    assert_eq!(act(&mut app, Action::Yaml(wheel)), Effect::ScrollYaml(54.0));
    assert_eq!(act(&mut app, Action::YamlWheel(20.0)), Effect::ScrollYaml(20.0));
}

#[test]
fn rows_are_selected_with_the_pointer_and_the_keyboard() {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let name = |app: &App, position: usize| list(app, id).row(position).unwrap().key.name.clone();
    let selected = |app: &App| -> Vec<usize> { (0..40).filter(|&p| list(app, id).is_selected(p)).collect() };
    let hold = |app: &mut App, modifiers| {
        let _ = app.update(Message::Browse(id, Action::Modifiers(modifiers)));
    };
    let press = |app: &mut App, key: Named, modifiers: Modifiers| {
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Named(key), modifiers, false)));
    };
    let panel = |app: &App| app.tab(id).unwrap().browser.detail.as_ref().map(|d| d.key.name.clone());

    // A press selects one row and opens it in the side panel.
    select_row(&runtime, &mut app, id, 2);
    assert_eq!(selected(&app), [2]);
    assert_eq!(panel(&app), Some(name(&app, 2)));

    // Ctrl adds and removes; with several selected the panel is a summary
    // and a bar above the table says how many.
    hold(&mut app, Modifiers::CTRL);
    select_row(&runtime, &mut app, id, 5);
    assert_eq!(selected(&app), [2, 5]);
    assert_eq!(panel(&app), None);
    shows(&app, &["2 pods selected", "Clear selection", "2 pods", "By status", "Running"]);
    select_row(&runtime, &mut app, id, 2);
    assert_eq!(selected(&app), [5]);
    assert_eq!(panel(&app), Some(name(&app, 5)), "one left: the panel shows it again");

    // Shift selects the range from the last row pressed without it.
    hold(&mut app, Modifiers::SHIFT);
    select_row(&runtime, &mut app, id, 8);
    assert_eq!(selected(&app), [2, 3, 4, 5, 6, 7, 8], "row 2 was the last one pressed");
    shows(&app, &["7 pods selected"]);
    hold(&mut app, Modifiers::default());
    drive(&mut app, |ui| ui.click("Clear selection").map(drop));
    assert!(selected(&app).is_empty());
    hides(&app, &["7 pods selected"]);

    // The arrows move the selection without opening the panel.
    let _ = app.update(Message::CloseDetail(id));
    press(&mut app, Named::ArrowDown, Modifiers::default());
    assert_eq!(selected(&app), [9], "from the row the keyboard was on");
    press(&mut app, Named::ArrowUp, Modifiers::default());
    press(&mut app, Named::ArrowUp, Modifiers::default());
    press(&mut app, Named::ArrowUp, Modifiers::default());
    assert_eq!(selected(&app), [6]);
    assert_eq!(panel(&app), None);
    assert!(app.shows_ring(crate::keys::TABLE));
    press(&mut app, Named::ArrowUp, Modifiers::default());
    press(&mut app, Named::ArrowDown, Modifiers::SHIFT);
    press(&mut app, Named::ArrowDown, Modifiers::SHIFT);
    assert_eq!(selected(&app), [5, 6, 7]);
    press(&mut app, Named::End, Modifiers::default());
    assert_eq!(selected(&app), [39]);
    assert!(list(&app, id).offset_for_test().is_some(), "the last row is brought into view");
    press(&mut app, Named::Home, Modifiers::default());
    assert_eq!(selected(&app), [0]);

    // Enter opens the panel; then it follows the arrows.
    press(&mut app, Named::Enter, Modifiers::default());
    assert_eq!(panel(&app), Some(name(&app, 0)));
    // (Back in the table without pressing the row, which would close it.)
    app.shell.focus.pointer(crate::keys::TABLE);
    press(&mut app, Named::ArrowDown, Modifiers::default());
    assert_eq!(panel(&app), Some(name(&app, 1)));

    // Escape closes the panel, then clears the selection.
    press(&mut app, Named::Escape, Modifiers::default());
    assert_eq!((panel(&app), selected(&app)), (None, vec![1]));
    press(&mut app, Named::Escape, Modifiers::default());
    assert!(selected(&app).is_empty());

    // Ctrl+A selects every row that passes the filter.
    let _ = app.update(Message::SetFilter(id, "payments".into()));
    select_row(&runtime, &mut app, id, 0);
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Character("a".into()), Modifiers::CTRL, false)));
    assert_eq!(list(&app, id).selected_rows().len(), list(&app, id).len());
    assert_eq!(list(&app, id).len(), 8);
}

/// The menu of a row closes on a press anywhere else in the window, not
/// only in the list: here in the left menu and in the title bar.
#[test]
fn the_context_menu_closes_on_a_press_outside_the_list() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    for outside in ["Overview", "File"] {
        let _ = app.update(Message::Browse(id, Action::Pointer(iced::Point::new(300.0, 90.0))));
        let _ = app.update(Message::Browse(id, Action::Context(1)));
        assert!(app.tab(id).unwrap().browser.context.is_some());
        drive(&mut app, |ui| ui.click(outside).map(drop));
        assert!(app.tab(id).unwrap().browser.context.is_none(), "a press on {outside} closes the menu");
        // Back to the list for the next round.
        let _ = app.update(Message::Menu(None));
        let _ = app.update(Message::SelectSection(id, Section::Workloads));
        pump_live(&runtime, &mut app, id);
    }
}

#[test]
fn the_context_menu_copies_names_and_kubectl_commands() {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let key = |position: usize| list(&app, id).row(position).unwrap().key.clone();
    let (first, second) = (key(0), key(1));

    // The right button on a row outside the selection selects it and
    // opens the menu where the pointer is.
    let _ = app.update(Message::Browse(id, Action::Pointer(iced::Point::new(300.0, 90.0))));
    let _ = app.update(Message::Browse(id, Action::Context(1)));
    let browser = &app.tab(id).unwrap().browser;
    assert_eq!(browser.context.as_ref().map(|menu| menu.at), Some(iced::Point::new(300.0, 90.0)));
    assert_eq!(list(&app, id).selection.iter().collect::<Vec<_>>(), [&second]);
    assert!(browser.detail.is_none(), "it does not open the side panel");
    shows(&app, &["Copy name", "Copy as kubectl command"]);

    // Pressing a row of the menu runs it and closes the menu.
    drive(&mut app, |ui| ui.click("Copy name").map(drop));
    assert!(app.tab(id).unwrap().browser.context.is_none());
    shows(&app, &[&format!("Copied {}", second.name)]);

    // Inside a selection of several it is about all of them.
    let _ = app.update(Message::Browse(id, Action::Modifiers(Modifiers::CTRL)));
    select_row(&runtime, &mut app, id, 0);
    let _ = app.update(Message::Browse(id, Action::Modifiers(Modifiers::default())));
    let _ = app.update(Message::Browse(id, Action::Context(0)));
    assert_eq!(list(&app, id).selection.len(), 2);
    shows(&app, &["Copy names"]);
    let command = app.tab(id).unwrap().browser.kubectl_command().unwrap();
    assert_eq!(
        command,
        format!("kubectl --context fake get pods {} {} -n batch", first.name, second.name),
        "read-only, with the context and the namespace spelled out"
    );

    // The keyboard works the menu: Down, Down, Enter runs the second row.
    let press = |app: &mut App, named| {
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Named(named), Modifiers::default(), false)));
    };
    press(&mut app, Named::ArrowDown);
    press(&mut app, Named::ArrowDown);
    assert_eq!(app.tab(id).unwrap().browser.context.as_ref().unwrap().highlighted, Some(1));
    assert_eq!(list(&app, id).selection.len(), 2, "the arrows are the menu's while it is open");
    press(&mut app, Named::Enter);
    assert!(app.tab(id).unwrap().browser.context.is_none());
    shows(&app, &["Copied the kubectl command"]);

    // Escape closes it without doing anything; the Menu key opens it at
    // the current row.
    press(&mut app, Named::ContextMenu);
    assert_eq!(app.tab(id).unwrap().browser.context.as_ref().unwrap().highlighted, Some(0));
    press(&mut app, Named::Escape);
    assert!(app.tab(id).unwrap().browser.context.is_none());
    assert_eq!(list(&app, id).selection.len(), 2);

    // A cluster-scoped kind has no namespace in its command.
    let nodes = app.tab(id).unwrap().browser.catalog().unwrap().lookup("nodes").unwrap().clone();
    let _ = app.update(Message::OpenKind(id, Section::Nodes, nodes));
    pump_live(&runtime, &mut app, id);
    let _ = app.update(Message::Browse(id, Action::Context(0)));
    assert_eq!(app.tab(id).unwrap().browser.kubectl_command().unwrap(), "kubectl --context fake get nodes node-00");
}

#[test]
fn columns_can_be_resized_hidden_and_are_remembered_per_kind() {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};
    use plancia_ui::table::{ColumnWidth, MIN_COLUMN, Resize};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let titles = |app: &App| -> Vec<String> { list(app, id).columns.iter().map(|c| c.title.clone()).collect() };
    let act = |app: &mut App, action| {
        let _ = app.update(Message::Browse(id, action));
    };
    assert_eq!(titles(&app), ["Name", "Namespace", "Ready", "Status", "Restarts", "Node", "IP", "Age"]);

    // Dragging the edge of a column sets its width, from where the drag began.
    act(&mut app, Action::Resize(5, Resize::Grab(140.0)));
    assert_eq!(list(&app, id).resizing, Some(5));
    act(&mut app, Action::Resize(5, Resize::Drag(600.0)));
    act(&mut app, Action::Resize(5, Resize::Drag(660.0)));
    assert_eq!(list(&app, id).columns[5].width, ColumnWidth::Fixed(200.0));
    act(&mut app, Action::Resize(5, Resize::Drag(0.0)));
    assert_eq!(list(&app, id).columns[5].width, ColumnWidth::Fixed(MIN_COLUMN), "no narrower than the minimum");
    act(&mut app, Action::Resize(5, Resize::Drop));
    assert_eq!(list(&app, id).resizing, None);

    // A double click fits the column to its longest text.
    act(&mut app, Action::Resize(0, Resize::Fit));
    let ColumnWidth::Fixed(fitted) = list(&app, id).columns[0].width else { panic!("the name column has a width") };
    let longest = (0..40).map(|i| list(&app, id).row(i).unwrap().key.name.chars().count()).max().unwrap();
    // The name of a list whose rows expand has a chevron and an icon before it.
    let text = fitted - 44.0;
    assert!(text >= longest as f32 * 6.5 && text < longest as f32 * 9.0, "{fitted} for {longest} characters");

    // The chooser lists every column, checked when shown; the name's row
    // cannot be pressed.
    act(&mut app, Action::Chooser(true));
    let items = app.tab(id).unwrap().browser.chooser_items();
    // A row for each column, a line, and the row that resets them.
    assert_eq!(items.len(), 10);
    assert!(!items[0].is_enabled() && items[1..8].iter().all(|item| item.is_enabled()));
    shows(&app, &["Name", "Restarts", "Node"]);
    act(&mut app, Action::ToggleColumn(5));
    act(&mut app, Action::ToggleColumn(0));
    assert_eq!(titles(&app), ["Name", "Namespace", "Ready", "Status", "Restarts", "IP", "Age"]);
    assert!(app.tab(id).unwrap().browser.chooser.is_some(), "it stays open for more");

    // The keyboard works it: Down past the fixed name to Namespace, Space
    // hides it, Escape closes.
    let press = |app: &mut App, named| {
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Named(named), Modifiers::default(), false)));
    };
    press(&mut app, Named::ArrowDown);
    press(&mut app, Named::Space);
    assert_eq!(titles(&app), ["Name", "Ready", "Status", "Restarts", "IP", "Age"]);
    press(&mut app, Named::Escape);
    assert!(app.tab(id).unwrap().browser.chooser.is_none());
    hides(&app, &["NAMESPACE", "NODE"]);
    shows(&app, &["NAME", "RESTARTS"]);

    // Sorting goes by the column shown, whatever is hidden before it.
    drive(&mut app, |ui| ui.click("RESTARTS").map(drop));
    drive(&mut app, |ui| ui.click("RESTARTS").map(drop));
    assert_eq!(list(&app, id).sort, Some(Sort { column: 4, descending: true }), "in the view's own numbering");
    assert_eq!(list(&app, id).shown_sort(), Some(Sort { column: 3, descending: true }));
    assert_eq!(list(&app, id).row(0).unwrap().key.name, pod_name(19));

    // Another kind has its own columns; coming back finds these as left.
    let catalog = app.tab(id).unwrap().browser.catalog().unwrap().clone();
    let _ = app.update(Message::OpenKind(id, Section::Workloads, catalog.lookup("deployments").unwrap().clone()));
    assert!(titles(&app).contains(&"Namespace".to_string()));
    let _ = app.update(Message::OpenKind(id, Section::Workloads, catalog.lookup("pods").unwrap().clone()));
    assert_eq!(titles(&app), ["Name", "Ready", "Status", "Restarts", "IP", "Age"]);
    assert_eq!(list(&app, id).columns[0].width, ColumnWidth::Fixed(fitted));
    // Showing a column again puts it back in its place.
    act(&mut app, Action::ToggleColumn(1));
    assert_eq!(titles(&app), ["Name", "Namespace", "Ready", "Status", "Restarts", "IP", "Age"]);
}

#[test]
fn live_changes_do_not_move_rows_under_the_pointer() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let order = |app: &App| names(app, id, 100);
    let act = |app: &mut App, action| {
        let _ = app.update(Message::Browse(id, action));
    };
    // Sorted by restarts, most first; the table shows ten rows.
    let _ = app.update(Message::SortBy(id, 4));
    let _ = app.update(Message::SortBy(id, 4));
    act(&mut app, Action::TableScrolled(0.0, 320.0));
    let before = order(&app);
    let top = before[0].clone();
    assert_eq!(top, pod_name(19));

    // The pointer is on the table. A change that would re-sort a row
    // updates it where it is.
    act(&mut app, Action::TableHover(true));
    let mut quiet = sample_pod(19);
    quiet["status"]["containerStatuses"][0]["restartCount"] = json!(0);
    server.apply("pods", quiet);
    pump(&runtime, &mut app, id, "the change", |app| {
        list(app, id).row(0).unwrap().cells[4] == plancia_core::CellValue::Number(0)
    });
    assert_eq!(order(&app), before, "the row keeps its place");

    // A new row that belongs in view waits, and the table says so; one
    // that belongs below what shows joins at once.
    let pod = |name: &str, restarts: u64| {
        json!({"metadata": {"name": name, "namespace": "shop"}, "spec": {"containers": [{"name": "a"}]},
               "status": {"phase": "Running", "containerStatuses": [
                   {"ready": true, "restartCount": restarts, "state": {"running": {}}}]}})
    };
    server.apply("pods", pod("zz-restless", 99));
    server.apply("pods", pod("zz-calm", 0));
    pump(&runtime, &mut app, id, "the new pods", |app| list(app, id).total() == 42);
    assert_eq!(list(&app, id).waiting(), 1);
    assert_eq!(order(&app)[..10], before[..10], "what shows has not moved");
    assert!(order(&app).contains(&"zz-calm".to_string()) && !order(&app).contains(&"zz-restless".to_string()));
    shows(&app, &["1 new"]);

    // A deleted row stays, dimmed and marked, until the pointer leaves.
    let second = before[1].clone();
    let second_key = list(&app, id).row(1).unwrap().key.clone();
    server.delete("pods", second_key.namespace.as_deref(), &second);
    pump(&runtime, &mut app, id, "the deletion", |app| list(app, id).is_gone(1));
    assert_eq!(order(&app)[..10], before[..10]);
    assert_eq!(list(&app, id).total(), 41, "it no longer counts");
    shows(&app, &["Deleted", &second]);

    // Pressing the notice lets the new rows in; the pointer leaving the
    // table puts everything in order.
    drive(&mut app, |ui| ui.click("1 new").map(drop));
    assert_eq!(list(&app, id).waiting(), 0);
    assert_eq!(order(&app)[0], "zz-restless");
    hides(&app, &["1 new", "Deleted"]);
    server.delete("pods", Some("shop"), "zz-restless");
    pump(&runtime, &mut app, id, "the second deletion", |app| list(app, id).is_gone(0));
    act(&mut app, Action::TableHover(false));
    assert!(!order(&app).contains(&"zz-restless".to_string()));
    assert_eq!(order(&app).len(), 40, "forty pods again: two came, two went");
    assert!(!order(&app)[..5].contains(&top), "the pod that calmed down is no longer at the top");

    // With the pointer away, changes simply apply.
    server.apply("pods", pod("zz-late", 500));
    pump(&runtime, &mut app, id, "a pod with the pointer away", |app| order(app)[0] == "zz-late");
    assert_eq!(list(&app, id).waiting(), 0);
}

#[test]
fn shortcuts_open_the_namespace_list_and_fold_yaml() {
    use iced::keyboard::{Key, Modifiers};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let chord = Modifiers::CTRL | Modifiers::SHIFT;
    let press = |app: &mut App, character: &str| {
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Character(character.into()), chord, false)));
    };

    // Every namespace is watched, so each row says how many pods it holds.
    let counts = list(&app, id).namespace_counts().expect("all namespaces are watched");
    assert_eq!(counts.values().sum::<usize>(), 40);
    let shop = counts.get("shop").copied().unwrap_or(0).to_string();
    press(&mut app, "N");
    assert!(app.tab(id).unwrap().browser.picker.open, "Ctrl+Shift+N opens the checklist");
    shows(&app, &["0 of 3 selected", &shop]);

    // With some namespaces chosen the others are not watched: no numbers.
    choose(&mut app, id, &["shop"]);
    pump_live(&runtime, &mut app, id);
    assert!(list(&app, id).namespace_counts().is_none());
    choose(&mut app, id, &[]);
    pump_live(&runtime, &mut app, id);

    // Ctrl+Shift+[ folds the block the caret is in, Ctrl+Shift+] opens it.
    select_row(&runtime, &mut app, id, 0);
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Yaml));
    pump(&runtime, &mut app, id, "the YAML", |app| {
        app.tab(id).unwrap().browser.detail.as_ref().is_some_and(|detail| detail.yaml.len() > 1)
    });
    let lines = |app: &App| app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml.len();
    let whole = lines(&app);
    let source = app.tab(id).unwrap().browser.detail.as_ref().unwrap().yaml.source();
    let metadata = source.lines().position(|line| line == "metadata:").unwrap();
    for _ in 0..=metadata {
        let down = iced::widget::text_editor::Action::Move(iced::widget::text_editor::Motion::Down);
        let _ = app.update(Message::Browse(id, Action::Yaml(down)));
    }
    press(&mut app, "[");
    assert!(lines(&app) < whole, "the block around the caret folded");
    press(&mut app, "]");
    assert_eq!(lines(&app), whole);
}

#[test]
fn the_table_and_the_side_panel_share_the_shells_focus() {
    use iced::keyboard::Key;
    use iced::keyboard::key::Named;

    use crate::keys::{LEFT_MENU, SIDE_PANEL, TABLE};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let press = |app: &mut App, named| {
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Named(named), Default::default(), false)));
    };
    let selected = |app: &App| list(app, id).selected_rows().len();

    // The view was opened from the left menu, which keeps the keyboard:
    // the arrows do not reach the table.
    assert!(app.shell.focus.is_current(LEFT_MENU));
    press(&mut app, Named::ArrowDown);
    assert_eq!(selected(&app), 0);

    // A pressed row focuses the table, without a ring until a key moves.
    select_row(&runtime, &mut app, id, 2);
    let _ = app.update(Message::CloseDetail(id));
    assert!(app.shell.focus.is_current(TABLE) && !app.shows_ring(TABLE));
    press(&mut app, Named::ArrowDown);
    assert!(app.shows_ring(TABLE));

    // The row's menu hides the ring and takes the keys; Enter in it runs
    // its row and does not open the panel as well.
    let _ = app.update(Message::Browse(id, Action::Context(3)));
    assert!(!app.shows_ring(TABLE));
    press(&mut app, Named::ArrowDown);
    press(&mut app, Named::Enter);
    assert!(app.tab(id).unwrap().browser.context.is_none());
    assert!(app.tab(id).unwrap().browser.detail.is_none(), "Enter went to the menu only");
    assert!(app.shell.focus.is_current(TABLE));

    // With Ctrl held a letter is not a jump to a row of the menu:
    // Ctrl+Shift+N opens the namespace checklist over it.
    let chord = |app: &mut App, character: &str, modifiers| {
        let key = Key::Character(character.into());
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(key, modifiers, false)));
    };
    let ctrl = iced::keyboard::Modifiers::CTRL;
    let _ = app.update(Message::Browse(id, Action::Context(3)));
    chord(&mut app, "N", ctrl | iced::keyboard::Modifiers::SHIFT);
    let browser = &app.tab(id).unwrap().browser;
    assert!(browser.picker.open && browser.context.is_none());
    // A shortcut of the app closes the pop-up and runs.
    let collapsed = app.settings.sidebar_collapsed;
    chord(&mut app, "b", ctrl);
    assert!(!app.tab(id).unwrap().browser.popup_open(), "Ctrl+B closed the namespace list");
    assert_ne!(app.settings.sidebar_collapsed, collapsed);
    chord(&mut app, "b", ctrl);
    let _ = app.update(Message::Browse(id, Action::Chooser(true)));
    chord(&mut app, "b", ctrl);
    assert!(!app.tab(id).unwrap().browser.popup_open(), "and the column chooser");
    chord(&mut app, "b", ctrl);
    app.shell.focus.pointer(TABLE);

    // Enter opens the side panel and the keyboard goes with it: Left and
    // Right move its edge by a step.
    press(&mut app, Named::Enter);
    assert!(app.tab(id).unwrap().browser.detail.is_some());
    assert!(app.shell.focus.is_current(SIDE_PANEL));
    let width = app.drawer.width();
    press(&mut app, Named::ArrowLeft);
    assert_eq!(app.drawer.width(), width + plancia_ui::space::DRAWER_KEY_STEP);
    press(&mut app, Named::ArrowRight);
    assert_eq!(app.drawer.width(), width);

    // Escape closes the panel and the table has the keyboard and the ring again.
    press(&mut app, Named::Escape);
    assert!(app.tab(id).unwrap().browser.detail.is_none());
    assert!(app.shows_ring(TABLE));
}

#[test]
fn the_resource_view_leaves_the_shells_shortcuts_alone() {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use crate::keys::{self, Command};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let press = |app: &mut App, key: Key, modifiers: Modifiers| {
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(key, modifiers, false)));
    };
    let character = |c: &str| Key::Character(c.into());
    let ctrl = Modifiers::CTRL;
    let none = Modifiers::empty();
    // Every shortcut the shell acts on.
    let mut shortcuts: Vec<(Key, Modifiers)> = (1..=9).map(|n| (character(&n.to_string()), ctrl)).collect();
    shortcuts.extend([
        (Key::Named(Named::Tab), ctrl),
        (character("b"), ctrl),
        (character(","), ctrl),
        (character("q"), ctrl),
        (character("/"), ctrl),
        (character("k"), ctrl),
        (Key::Named(Named::F6), none),
        (Key::Named(Named::F6), Modifiers::SHIFT),
        (Key::Named(Named::Tab), none),
        (Key::Named(Named::Tab), Modifiers::SHIFT),
    ]);
    let free = |app: &App, state: &str, with_plain: bool| {
        for (key, modifiers) in &shortcuts {
            if !with_plain && !modifiers.command() {
                continue;
            }
            assert!(keys::command_of(key, *modifiers).is_some(), "{key:?} is in the registry");
            let taken = app.tab(id).unwrap().browser.takes_key(key, *modifiers, false);
            assert!(!taken, "{state}: the resource view took {modifiers:?} {key:?}");
        }
    };
    // What the shell does with some of them, to see they arrive. Ctrl+,
    // and Ctrl+Q do not pass through the shell's key handler at all.
    let acts = |app: &mut App, state: &str| {
        let collapsed = app.settings.sidebar_collapsed;
        press(app, character("b"), ctrl);
        assert_ne!(app.settings.sidebar_collapsed, collapsed, "{state}: Ctrl+B");
        press(app, character("b"), ctrl);
        press(app, character("/"), ctrl);
        assert!(app.shell.shortcuts, "{state}: Ctrl+/");
        press(app, Key::Named(Named::Escape), none);
        assert!(!app.shell.shortcuts);
    };
    let moves = |app: &mut App, state: &str| {
        for key in [Named::Tab, Named::F6] {
            let before = app.shell.focus.current();
            press(app, Key::Named(key), none);
            assert_ne!(app.shell.focus.current(), before, "{state}: {key:?} moves to the next part");
            press(app, Key::Named(key), Modifiers::SHIFT);
            assert_eq!(app.shell.focus.current(), before, "{state}: Shift+{key:?} moves back");
        }
    };

    // The list alone.
    free(&app, "list", true);
    acts(&mut app, "list");
    moves(&mut app, "list");

    // A row selected and the side panel on its YAML, where the view has
    // shortcuts and Escape of its own.
    select_row(&runtime, &mut app, id, 0);
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Yaml));
    assert!(app.tab(id).unwrap().browser.detail.is_some());
    free(&app, "side panel", true);
    acts(&mut app, "side panel");
    moves(&mut app, "side panel");
    assert!(app.tab(id).unwrap().browser.detail.is_some(), "the shell's Escape presses left the panel open");

    // A pop-up of the view has the plain keys, as a menu of the shell
    // does; the shortcuts with Ctrl still reach the shell.
    press(&mut app, character("N"), ctrl | Modifiers::SHIFT);
    assert!(app.tab(id).unwrap().browser.picker.open);
    free(&app, "namespace list", false);
    acts(&mut app, "namespace list");
    // A shortcut that ran closed the pop-up; with it open again, Tab
    // stays inside.
    assert!(!app.tab(id).unwrap().browser.picker.open);
    press(&mut app, character("N"), ctrl | Modifiers::SHIFT);
    let before = app.shell.focus.current();
    press(&mut app, Key::Named(Named::Tab), none);
    assert_eq!(app.shell.focus.current(), before, "Tab stays in the pop-up");

    // The reserved ones are the view's.
    assert!(keys::is_reserved(Command::NamespaceChecklist) && keys::is_reserved(Command::FoldYaml));
}

#[test]
fn pressing_the_open_row_again_closes_its_panel() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let open = |app: &App| app.tab(id).unwrap().browser.detail.as_ref().map(|detail| detail.key.name.clone());
    let selected = |app: &App| list(app, id).selected_rows().len();
    let hold = |app: &mut App, modifiers| {
        let _ = app.update(Message::Browse(id, Action::Modifiers(modifiers)));
    };

    select_row(&runtime, &mut app, id, 2);
    let name = open(&app).expect("the first press opens the panel");
    // The second press closes it and the row stays selected.
    select_row(&runtime, &mut app, id, 2);
    assert_eq!(open(&app), None);
    assert_eq!(selected(&app), 1);
    // The third opens it again; a press on another row moves the panel.
    select_row(&runtime, &mut app, id, 2);
    assert_eq!(open(&app), Some(name.clone()));
    select_row(&runtime, &mut app, id, 3);
    assert!(open(&app).is_some_and(|other| other != name));

    // Ctrl and Shift keep their meaning: they change the selection.
    hold(&mut app, iced::keyboard::Modifiers::CTRL);
    select_row(&runtime, &mut app, id, 3);
    assert_eq!(selected(&app), 0);
    select_row(&runtime, &mut app, id, 3);
    assert_eq!(selected(&app), 1);
    hold(&mut app, iced::keyboard::Modifiers::SHIFT);
    select_row(&runtime, &mut app, id, 5);
    assert_eq!(selected(&app), 3);
}

#[test]
fn review_four_statuses_conditions_and_the_filter_key() {
    use iced::keyboard::{Key, Modifiers};
    use plancia_ui::Status;
    use plancia_ui::detail::condition_status;
    use plancia_ui::table::ColumnWidth;

    // A condition is marked by whether its state is the healthy one.
    for kind in ["Ready", "ContainersReady", "Initialized", "PodScheduled", "Available", "Progressing", "Synced"] {
        assert_eq!(condition_status(kind, "True"), Status::Ok, "{kind}");
        assert_eq!(condition_status(kind, "False"), Status::Warning, "{kind}: never the inactive ring");
        assert_eq!(condition_status(kind, "Unknown"), Status::Unknown, "{kind}");
    }
    for kind in ["MemoryPressure", "DiskPressure", "PIDPressure", "NetworkUnavailable"] {
        assert_eq!(condition_status(kind, "False"), Status::Ok, "{kind}");
        assert_eq!(condition_status(kind, "True"), Status::Warning, "{kind}");
    }

    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);

    // The status column has room for its mark and about 18 characters.
    let columns = &list(&app, id).columns;
    let status = columns.iter().find(|column| column.title == "Status").expect("pods have a status");
    let ColumnWidth::Fixed(width) = status.width else { panic!("the status column has a width of its own") };
    assert!((130.0..=170.0).contains(&width), "{width}");

    // The filter shows its key while empty; the slash and Ctrl+F go to it,
    // but a slash typed into a text field is text.
    shows(&app, &["/"]);
    let press = |app: &mut App, key: &str, modifiers, captured| {
        let key = Key::Character(key.into());
        app.tab(id).unwrap().browser.takes_key(&key, modifiers, captured) && {
            let _ = app.update(Message::Shell(crate::shell::Msg::Key(key, modifiers, captured)));
            true
        }
    };
    assert!(press(&mut app, "/", Modifiers::empty(), false));
    assert!(app.shell.focus.is_current(crate::keys::VIEW_HEADER));
    assert!(press(&mut app, "f", Modifiers::CTRL, false));
    assert!(!press(&mut app, "/", Modifiers::empty(), true));
    let _ = app.update(Message::SetFilter(id, "web".into()));
    hides(&app, &["/"]);
}

#[test]
fn the_clusters_page_shows_given_names_and_the_arranged_order() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let top =
        |app: &App, name: &str| simulator(app).find(name).unwrap_or_else(|_| panic!("{name} is listed")).bounds().y;
    // As the kubeconfig has them: the context name alone.
    shows(&app, &["alpha", "beta"]);
    hides(&app, &["Billing"]);
    assert!(top(&app, "alpha") < top(&app, "beta"));

    // A cluster named in the app shows that name, with its context after
    // it; the others are unchanged.
    let source = app.catalog.get("beta").unwrap().source.clone();
    assert!(app.settings.set_cluster_names(&source, "beta", "Billing", ""));
    shows(&app, &["Billing", "beta", "alpha"]);
    let (name, context) =
        (simulator(&app).find("Billing").unwrap().bounds(), simulator(&app).find("beta").unwrap().bounds());
    assert!(name.x < context.x && (name.y - context.y).abs() < 4.0, "the context follows the name on its line");

    // The page follows the order the cluster bar was arranged in.
    let first = app.catalog.get("alpha").unwrap().source.clone();
    app.settings.set_cluster_order(vec![
        plancia_core::Favourite { kubeconfig: source, context: "beta".into() },
        plancia_core::Favourite { kubeconfig: first, context: "alpha".into() },
    ]);
    assert!(top(&app, "Billing") < top(&app, "alpha"));
}

#[test]
fn the_side_panel_pushes_the_list_only_while_the_list_keeps_its_width() {
    use plancia_ui::space::{SIDE_PANEL_MIN_WIDTH, SIDE_PANEL_PAGE_MIN};

    use crate::browser_view::panel_layout;
    // The rule by itself: the panel narrows for the list down to its own
    // minimum, then lies over it; the width the user set is kept.
    let mut drawer = drawer::State::default();
    for event in [drawer::Event::Grab, drawer::Event::Drag(900.0), drawer::Event::Drag(700.0), drawer::Event::Drop] {
        drawer.update(event, f32::INFINITY);
    }
    let set = drawer.width();
    assert_eq!(panel_layout(&drawer, 2000.0), (set, true));
    assert_eq!(panel_layout(&drawer, 900.0), (900.0 - SIDE_PANEL_PAGE_MIN, true), "narrower, the list keeps 480");
    assert_eq!(panel_layout(&drawer, 840.0), (SIDE_PANEL_MIN_WIDTH, true));
    assert_eq!(panel_layout(&drawer, 839.0), (SIDE_PANEL_MIN_WIDTH, false), "too narrow for both: over the list");
    assert_eq!(drawer.width(), set);

    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    select_row(&runtime, &mut app, id, 0);
    let settings = || iced::Settings {
        fonts: font::files().map(Cow::Borrowed).collect(),
        default_font: font::UI,
        ..iced::Settings::default()
    };
    let mut overlaid = 0;
    for menu in [360, 208] {
        app.settings.sidebar_width = menu;
        for window in [720.0_f32, 900.0, 1100.0, 1400.0] {
            let mut ui = Simulator::with_size(settings(), Size::new(window, 800.0), app.view());
            let case = format!("window {window}, left menu {menu}");
            // The view header, the table and the panel all render.
            for text in ["Pods", "NAME", "Properties"] {
                ui.find(text).unwrap_or_else(|_| panic!("{case}: {text} should show"));
            }
            let filter = ui.find("Filter this list").unwrap_or_else(|_| panic!("{case}: the filter")).bounds();
            let title = ui.find("Pods").unwrap().bounds();
            let panel = ui.find("Properties").unwrap().bounds();
            // From the view's left padding to the end of its filter and
            // buttons: what the list has.
            let list = filter.x + filter.width - title.x;
            assert!(list >= 200.0, "{case}: the view header keeps its controls ({list} px)");
            if filter.x + filter.width <= panel.x {
                // Pushed: the page left of the panel is at least the minimum.
                let page = panel.x - title.x + 2.0 * plancia_ui::space::SPACE_5;
                assert!(page >= SIDE_PANEL_PAGE_MIN - 1.0, "{case}: pushed to {page} px");
            } else {
                // Over the list: a press on the panel is not a press on
                // the row under it.
                overlaid += 1;
                ui.click("Properties").expect("text of the panel");
                let messages: Vec<Message> = ui.into_messages().collect();
                assert!(!messages.iter().any(|m| matches!(m, Message::SelectRow(..))), "{case}: {messages:?}");
            }
        }
    }
    assert!(overlaid >= 2, "the narrow windows put the panel over the list ({overlaid})");
    assert_eq!(list(&app, id).selected_rows().len(), 1, "the selection is untouched");
}

#[test]
fn the_list_scrolls_sideways_beside_the_side_panel() {
    use iced::keyboard::Key;
    use iced::keyboard::key::Named;
    use plancia_ui::table::{Sideways, Span, column_widths};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let act = |app: &mut App, action| {
        let _ = app.update(Message::Browse(id, action));
    };
    let sideways = |app: &App| list(app, id).sideways;

    // The columns of the pods fit a wide table and share its room; in
    // the room an open side panel leaves they keep their smallest widths
    // and the table scrolls, the name staying in place.
    let columns = &list(&app, id).columns;
    // 894 px is the table in a window of the default size (1200 px) beside
    // the default left menu: the pods fit there.
    assert!(!Span::new(&column_widths(columns, 894.0), 894.0).scrolls());
    let narrow = column_widths(columns, 480.0);
    let span = Span::new(&narrow, 480.0);
    assert!(span.scrolls());
    assert_eq!(narrow[0], 264.0, "the name has its roomy width, with room for the chevron and the icon");
    assert!(narrow.iter().all(|width| *width >= 64.0), "no column is squeezed: {narrow:?}");

    // The wheel and the bar move it; rows, selection and the keyboard go on as before.
    select_row(&runtime, &mut app, id, 2);
    let max = span.max();
    act(&mut app, Action::Sideways(Sideways::Wheel { x: -120.0, y: 0.0, max }));
    assert_eq!(sideways(&app), 120.0);
    act(&mut app, Action::Sideways(Sideways::Wheel { x: 0.0, y: -60.0, max }));
    assert_eq!(sideways(&app), 120.0, "a plain turn of the wheel is the list's");
    act(&mut app, Action::Modifiers(iced::keyboard::Modifiers::SHIFT));
    act(&mut app, Action::Sideways(Sideways::Wheel { x: 0.0, y: -60.0, max }));
    assert_eq!(sideways(&app), 180.0, "with Shift it goes sideways");
    act(&mut app, Action::Modifiers(iced::keyboard::Modifiers::empty()));
    for event in
        [Sideways::Grab, Sideways::Drag { x: 300.0, scale: 2.0, max }, Sideways::Drag { x: 310.0, scale: 2.0, max }]
    {
        act(&mut app, Action::Sideways(event));
    }
    assert!(list(&app, id).is_dragged_sideways());
    assert_eq!(sideways(&app), 200.0);
    act(&mut app, Action::Sideways(Sideways::Drop));
    assert!(!list(&app, id).is_dragged_sideways());

    // Moving through the rows with the keyboard leaves the offset alone,
    // and so do a sort and a resize.
    app.shell.focus.pointer(crate::keys::TABLE);
    for named in [Named::ArrowDown, Named::ArrowDown, Named::End, Named::Home] {
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Named(named), Default::default(), false)));
    }
    let _ = app.update(Message::SortBy(id, 3));
    act(&mut app, Action::Resize(3, plancia_ui::table::Resize::Grab(152.0)));
    act(&mut app, Action::Resize(3, plancia_ui::table::Resize::Drag(500.0)));
    act(&mut app, Action::Resize(3, plancia_ui::table::Resize::Drag(540.0)));
    act(&mut app, Action::Resize(3, plancia_ui::table::Resize::Drop));
    assert_eq!(sideways(&app), 200.0);
    assert_eq!(list(&app, id).columns[3].width, plancia_ui::table::ColumnWidth::Fixed(192.0), "resized while scrolled");

    // The view renders scrolled, in push and overlay modes of the panel.
    for window in [720.0_f32, 1200.0] {
        let settings = iced::Settings {
            fonts: font::files().map(Cow::Borrowed).collect(),
            default_font: font::UI,
            ..iced::Settings::default()
        };
        let mut ui = Simulator::with_size(settings, Size::new(window, 800.0), app.view());
        for text in ["Pods", "NAME", "Properties"] {
            ui.find(text).unwrap_or_else(|_| panic!("at {window} px {text} should show"));
        }
        // The wheel over a row moves the list down, with the panel beside
        // or over the list and the table scrolled sideways.
        let header = ui.find("NAME").unwrap().bounds();
        ui.point_at(iced::Point::new(header.x + 20.0, header.y + 90.0));
        let wheel = iced::mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 };
        let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled { delta: wheel })]);
        let messages: Vec<Message> = ui.into_messages().collect();
        let moved = messages.iter().any(|m| matches!(m, Message::Browse(_, Action::TableScrolled(y, _)) if *y > 0.0));
        assert!(moved, "at {window} px the wheel scrolls the rows: {messages:?}");
    }
}

// ---------------------------------------------------------------------
// M2: rows that expand into their related resources.
// ---------------------------------------------------------------------

/// A small shop: a Deployment with a current and an old ReplicaSet and two
/// pods (one crash-looping after an OOM kill), a CronJob with a Job and its
/// finished pod, a Service that selects the web pods, and a node.
fn shop_cluster() -> Behaviour {
    let owned = |name: &str, uid: &str, kind: &str, owner: &str| {
        // The owner by name, as the API server writes it.
        let named = match owner {
            "d-web" => "web",
            "rs-web-new" => "web-new",
            "cj" => "backup",
            "job-1" => "backup-1",
            other => other,
        };
        json!({"name": name, "namespace": "shop", "uid": uid, "labels": {"app": "web"},
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": kind, "name": named, "uid": owner}]})
    };
    let pod = |name: &str, owner: &str, status: serde_json::Value| {
        json!({"metadata": owned(name, &format!("pod-{name}"), "ReplicaSet", owner),
            "spec": {"nodeName": "node-00", "serviceAccountName": "web",
                "containers": [{"name": "main", "image": "web:1"}],
                "volumes": [{"name": "cfg", "configMap": {"name": "settings"}}]},
            "status": status})
    };
    let running = json!({"phase": "Running", "containerStatuses": [
        {"name": "main", "ready": true, "restartCount": 0, "state": {"running": {"startedAt": "2026-12-01T08:00:00Z"}}}]});
    let crashing = json!({"phase": "Running", "containerStatuses": [
        {"name": "main", "ready": false, "restartCount": 7, "state": {"waiting": {"reason": "CrashLoopBackOff"}},
         "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}}]});
    let finished = json!({"phase": "Succeeded", "containerStatuses": [
        {"name": "main", "ready": false, "state": {"terminated": {"reason": "Completed", "exitCode": 0}}}]});
    let set = |name: &str, replicas: u64| {
        json!({"metadata": owned(name, &format!("rs-{name}"), "Deployment", "d-web"),
            "spec": {"replicas": replicas, "template": {"spec": {"containers": [{"name": "main"}]}}},
            "status": {"replicas": replicas, "readyReplicas": replicas.saturating_sub(1)}})
    };
    Behaviour::with_namespaces(&[("shop", "Active"), ("other", "Active")])
        .with_object(
            "deployments",
            json!({"metadata": {"name": "web", "namespace": "shop", "uid": "d-web"}, "spec": {"replicas": 2},
                "status": {"readyReplicas": 1, "updatedReplicas": 2, "availableReplicas": 1}}),
        )
        .with_object(
            "deployments",
            json!({"metadata": {"name": "idle", "namespace": "shop", "uid": "d-idle"}, "spec": {"replicas": 0}}),
        )
        .with_object("replicasets", set("web-old", 0))
        .with_object("replicasets", set("web-new", 2))
        .with_object("pods", pod("web-new-a", "rs-web-new", running))
        .with_object("pods", pod("web-new-b", "rs-web-new", crashing))
        .with_object(
            "cronjobs",
            json!({"metadata": {"name": "backup", "namespace": "shop", "uid": "cj"}, "spec": {"schedule": "0 3 * * *"}}),
        )
        .with_object(
            "jobs",
            json!({"metadata": owned("backup-1", "job-1", "CronJob", "cj"), "spec": {"completions": 1},
                "status": {"succeeded": 1, "conditions": [{"type": "Complete", "status": "True"}]}}),
        )
        .with_object("pods", pod("backup-1-x", "job-1", finished))
        .with_object(
            "services",
            json!({"metadata": {"name": "web", "namespace": "shop"},
                "spec": {"type": "ClusterIP", "clusterIP": "10.43.0.9", "selector": {"app": "web"},
                    "ports": [{"port": 80, "protocol": "TCP"}]}}),
        )
        .with_object(
            "nodes",
            json!({"metadata": {"name": "node-00"}, "status": {
            "conditions": [{"type": "Ready", "status": "True"}], "nodeInfo": {"kubeletVersion": "v1.34.1"}}}),
        )
        .with_object("configmaps", json!({"metadata": {"name": "settings", "namespace": "shop"}, "data": {"a": "1"}}))
}

/// Draw the screen into `target/snapshots/` for looking at.
fn picture(app: &App, name: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if stale.file_name().to_string_lossy().starts_with(&format!("{name}-")) {
            let _ = std::fs::remove_file(stale.path());
        }
    }
    let mut ui = simulator(app);
    let snapshot = ui.snapshot(&app.iced_theme()).expect("a picture of the screen");
    assert!(snapshot.matches_image(dir.join(name)).expect("the picture is written"));
}

/// The names of the lines on screen, each after two spaces per level.
fn tree(app: &App, id: TabId) -> Vec<String> {
    let list = list(app, id);
    (0..list.len())
        .map(|at| {
            let depth = list.line_id(at).unwrap().depth();
            let name = match list.line_look(at).and_then(|look| look.note.map(str::to_string)) {
                Some(note) => format!("({note})"),
                None => list.line_cells(at)[0].text(),
            };
            format!("{}{name}", "  ".repeat(depth))
        })
        .collect()
}

/// The cell of the line at a display position under the column `title`.
fn cell(app: &App, id: TabId, position: usize, title: &str) -> String {
    let list = list(app, id);
    let column = list.view.columns.iter().position(|c| c.title == title).unwrap_or_else(|| panic!("no {title}"));
    list.line_cells(position)[column].text()
}

fn open_kind(runtime: &Runtime, app: &mut App, id: TabId, section: Section, plural: &str) {
    let kind = app.tab(id).unwrap().browser.catalog().unwrap().lookup(plural).unwrap().clone();
    let _ = app.update(Message::OpenKind(id, section, kind));
    pump_live(runtime, app, id);
}

fn toggle(app: &mut App, id: TabId, position: usize) {
    let _ = app.update(Message::Browse(id, Action::Toggle(position)));
}

/// The M2 exit test, first part: a Deployment expands into its ReplicaSet,
/// that into its pods, a pod into its containers and what it reads; and a
/// failing pod shows on the Deployment while the tree is closed.
#[test]
fn a_deployment_expands_into_replica_sets_pods_and_containers() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");

    // The list watches what it rolls up, in the namespaces chosen for it.
    assert_eq!(list(&app, id).related_watches(), [("ReplicaSet", None), ("Pod", None)]);
    pump(&runtime, &mut app, id, "the roll-up", |app| cell(app, id, 1, "Status") != "Progressing");
    assert_eq!(tree(&app, id), ["idle", "web"]);
    // Closed, the Deployment says what is wrong with its pods and that one
    // was OOM-killed; one without a problem keeps its own status.
    assert_eq!(cell(&app, id, 1, "Status"), "1 CrashLoopBackOff");
    assert_eq!(cell(&app, id, 0, "Status"), "Scaled to zero");
    shows(&app, &["1 CrashLoopBackOff", "1 OOM"]);
    // A Deployment without pods has nothing to open.
    assert_eq!((list(&app, id).toggle_at(0), list(&app, id).toggle_at(1)), (None, Some(false)));

    // Open: the ReplicaSet that has pods, not the old one; then its pods.
    toggle(&mut app, id, 1);
    assert_eq!(tree(&app, id), ["idle", "web", "  web-new"]);
    assert_eq!(cell(&app, id, 2, "Status"), "1/2 \u{b7} 1 CrashLoopBackOff");
    toggle(&mut app, id, 2);
    assert_eq!(tree(&app, id), ["idle", "web", "  web-new", "    web-new-a", "    web-new-b"]);
    // A child shows under the columns of the list what its own kind has
    // under the same title.
    assert_eq!(
        (cell(&app, id, 3, "Status"), cell(&app, id, 4, "Status")),
        ("Running".into(), "CrashLoopBackOff".into())
    );
    assert_eq!(cell(&app, id, 4, "Ready"), "0/1");
    shows(&app, &["web-new", "web-new-b", "CrashLoopBackOff", "OOM"]);

    // A pod opens into its containers at once, and into what it reads once
    // that is watched: only then, and only in its namespace.
    assert!(!list(&app, id).related_watches().iter().any(|(kind, _)| *kind == "ConfigMap"));
    toggle(&mut app, id, 4);
    assert_eq!(tree(&app, id)[5], "      main");
    assert!(list(&app, id).related_watches().contains(&("ConfigMap", Some("shop"))));
    pump(&runtime, &mut app, id, "the ConfigMap", |app| tree(app, id).contains(&"      settings".to_string()));
    assert_eq!(tree(&app, id)[4..], ["    web-new-b", "      main", "      settings", "      node-00"]);
    picture(&app, "tree-deployment");
    // The count in the header is of Deployments, not of lines.
    hides(&app, &["8 of 2"]);
    assert_eq!(cell(&app, id, 5, "Status"), "CrashLoopBackOff");

    // A line under a row is selected like a row: the side panel shows the
    // pod, read whole from the cluster, and commands name its kind.
    select_row(&runtime, &mut app, id, 4);
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!((detail.kind.kind.as_str(), detail.key.name.as_str()), ("Pod", "web-new-b"));
    assert_eq!(detail.state, DetailState::Ready);
    assert!(detail.yaml.source().contains("serviceAccountName: web"), "the whole pod, not what the list keeps");
    assert_eq!(
        app.tab(id).unwrap().browser.kubectl_command().as_deref(),
        Some("kubectl --context fake get pods web-new-b -n shop")
    );
    // A container stands for its pod.
    select_row(&runtime, &mut app, id, 5);
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!((detail.kind.kind.as_str(), detail.key.name.as_str()), ("Pod", "web-new-b"));
    let _ = app.update(Message::CloseDetail(id));

    // The tree follows the cluster: the pod heals, and the roll-up with it.
    let mut healed = server_pod("web-new-b");
    healed["status"] = json!({"phase": "Running", "containerStatuses": [
        {"name": "main", "ready": true, "restartCount": 7, "state": {"running": {}}}]});
    server.apply("pods", healed);
    pump(&runtime, &mut app, id, "the healed pod", |app| cell(app, id, 1, "Status") == "Progressing");
    assert_eq!(cell(&app, id, 2, "Status"), "2/2");
    assert_eq!(cell(&app, id, 4, "Status"), "Running");
    hides(&app, &["1 OOM"]);

    // Closing a line closes what is under it, and stops asking for it.
    toggle(&mut app, id, 1);
    assert_eq!(tree(&app, id), ["idle", "web"]);
    assert!(!list(&app, id).related_watches().iter().any(|(kind, _)| *kind == "ConfigMap"));
    // Opened again, the lines under it are as they were left.
    toggle(&mut app, id, 1);
    assert_eq!(tree(&app, id).len(), 8);
}

/// A pod of the shop as the fake server would hold it, to change it.
fn server_pod(name: &str) -> serde_json::Value {
    let (_, pod) = shop_cluster()
        .objects
        .into_iter()
        .find(|(plural, object)| plural == "pods" && object["metadata"]["name"] == name)
        .unwrap();
    pod
}

/// The M2 exit test, second part: CronJob to Job to Pod, Service to Pod and
/// Node to Pod expand in place.
#[test]
fn cron_jobs_services_and_nodes_expand_in_place() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);

    open_kind(&runtime, &mut app, id, Section::Workloads, "cronjobs");
    pump(&runtime, &mut app, id, "the job's pod", |app| !cell(app, id, 0, "Pods").is_empty());
    assert_eq!(cell(&app, id, 0, "Pods"), "1 completed");
    toggle(&mut app, id, 0);
    toggle(&mut app, id, 1);
    assert_eq!(tree(&app, id)[..3], ["backup", "  backup-1", "    backup-1-x"]);
    // The CronJob's columns have no status: the pod's goes where the
    // roll-up of its parents is.
    assert_eq!(cell(&app, id, 2, "Pods"), "Completed");

    // A Service finds its pods by their labels, in its namespace.
    open_kind(&runtime, &mut app, id, Section::Network, "services");
    pump(&runtime, &mut app, id, "the service's pods", |app| !cell(app, id, 0, "Pods").is_empty());
    assert_eq!(cell(&app, id, 0, "Pods"), "1/2 \u{b7} 1 CrashLoopBackOff");
    toggle(&mut app, id, 0);
    assert_eq!(tree(&app, id), ["web", "  backup-1-x", "  web-new-a", "  web-new-b"]);
    assert_eq!(cell(&app, id, 3, "Pods"), "CrashLoopBackOff");

    // A Node holds the pods that run on it, whatever owns them.
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    pump(&runtime, &mut app, id, "the node's pods", |app| !cell(app, id, 0, "Pods").is_empty());
    toggle(&mut app, id, 0);
    assert_eq!(tree(&app, id), ["node-00", "  backup-1-x", "  web-new-a", "  web-new-b"]);
    assert_eq!(cell(&app, id, 0, "Status"), "Ready");
    assert_eq!(cell(&app, id, 3, "Status"), "CrashLoopBackOff");
    shows(&app, &["node-00", "web-new-b", "1 OOM"]);
    picture(&app, "tree-node");

    // The namespaces chosen for the cluster limit what a node rolls up,
    // not what is under it: closed, it watches the chosen ones only.
    choose(&mut app, id, &["other"]);
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    assert_eq!(list(&app, id).related_watches(), [("Pod", Some("other"))]);
    assert_eq!(cell(&app, id, 0, "Pods"), "", "no pods of the node in that namespace");
    assert_eq!(list(&app, id).toggle_at(0), Some(false), "but it opens: it may hold pods of the others");
    // Opened, it asks the server for its own pods in every namespace, and
    // says that the choice does not apply to them.
    toggle(&mut app, id, 0);
    assert_eq!(list(&app, id).related_watches(), [("Pod", Some("other")), ("Pod", Some("spec.nodeName=node-00"))]);
    // Until they arrive the line under it says that they are being read
    // (on a quick machine they may be there already).
    let first = tree(&app, id)[1].clone();
    assert!(first == "  (Reading every namespace\u{2026})" || first.starts_with("  (All namespaces."), "{first}");
    pump(&runtime, &mut app, id, "the node's pods of every namespace", |app| tree(app, id).len() == 5);
    assert_eq!(
        tree(&app, id),
        ["node-00", "  (Shown from all namespaces.)", "  backup-1-x", "  web-new-a", "  web-new-b"]
    );
    assert!(server.requests().iter().any(|request| request.contains("fieldSelector=spec.nodeName%3Dnode-00")));
    shows(&app, &["Shown from all namespaces.", "web-new-b"]);
    picture(&app, "tree-node-every-namespace");
    // The roll-up of the row stays with the namespaces chosen, like every
    // other row of the list.
    assert_eq!(cell(&app, id, 0, "Pods"), "");
    // The note is not a row: it cannot be selected.
    select_row(&runtime, &mut app, id, 1);
    assert!(list(&app, id).selection.is_empty());
    // Closed again, the node lets that watch go.
    toggle(&mut app, id, 0);
    assert_eq!(list(&app, id).related_watches(), [("Pod", Some("other"))]);
    // A node with pods in a chosen namespace rolls those up and shows all.
    let mut elsewhere = server_pod("web-new-a");
    elsewhere["metadata"]["name"] = json!("stray");
    elsewhere["metadata"]["namespace"] = json!("kube-system");
    elsewhere["metadata"]["uid"] = json!("pod-stray");
    server.apply("pods", elsewhere);
    choose(&mut app, id, &["other", "kube-system"]);
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    pump(&runtime, &mut app, id, "the stray pod", |app| !cell(app, id, 0, "Pods").is_empty());
    assert_eq!(cell(&app, id, 0, "Pods"), "1/1");
    toggle(&mut app, id, 0);
    pump(&runtime, &mut app, id, "the pods of the shop", |app| tree(app, id).len() == 6);
    assert_eq!(tree(&app, id)[2..], ["  stray", "  backup-1-x", "  web-new-a", "  web-new-b"]);
    assert_eq!(cell(&app, id, 0, "Pods"), "1/1", "the pods of the shop show, and are not rolled up");
    // The list of nodes has no column for a namespace, so each pod says
    // its own after its name.
    let places: Vec<Option<&str>> =
        (0..6).map(|at| list(&app, id).line_look(at).and_then(|look| look.namespace)).collect();
    assert_eq!(places, [None, None, Some("kube-system"), Some("shop"), Some("shop"), Some("shop")]);
    shows(&app, &["stray", "kube-system", "shop"]);
    server.delete("pods", Some("kube-system"), "stray");

    // The other way round: a ConfigMap opens into the pods that read it.
    choose(&mut app, id, &[]);
    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    assert!(list(&app, id).related_watches().is_empty(), "nothing is watched before a row is opened");
    toggle(&mut app, id, 0);
    // The pods load, unless the watch of the list of nodes before is
    // still held and has them already.
    if tree(&app, id).len() != 4 {
        assert_eq!(tree(&app, id), ["settings", "  (Loading\u{2026})"]);
    }
    pump(&runtime, &mut app, id, "the pods", |app| tree(app, id).len() == 4);
    assert_eq!(tree(&app, id), ["settings", "  backup-1-x", "  web-new-a", "  web-new-b"]);
    // Here the Namespace column says where a pod lives: nothing is added.
    assert_eq!(list(&app, id).line_look(1).and_then(|look| look.namespace), None);
    // No column of a ConfigMap shows a status: it follows the pod's name.
    shows(&app, &["web-new-b", "CrashLoopBackOff"]);
    picture(&app, "tree-configmap");
}

/// Relations lead in circles: a ConfigMap, the pods that read it, the
/// ConfigMap again. A line that is an object it is under says so and does
/// not open, so no tree goes on for ever.
#[test]
fn a_tree_does_not_lead_back_to_where_it_started() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let at = |app: &App, line: &str| {
        tree(app, id).iter().position(|shown| shown == line).unwrap_or_else(|| panic!("no line {line:?}"))
    };
    let again = |app: &App, position: usize| {
        list(app, id).line_look(position).and_then(|look| look.again).map(|again| again.words())
    };

    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    toggle(&mut app, id, 0);
    pump(&runtime, &mut app, id, "the pods", |app| tree(app, id).len() == 4);
    let line = at(&app, "  web-new-b");
    toggle(&mut app, id, line);
    pump(&runtime, &mut app, id, "what the pod reads", |app| tree(app, id).len() == 7);
    assert_eq!(tree(&app, id)[3..], ["  web-new-b", "    main", "    settings", "    node-00"]);

    // The ConfigMap under its own pod is the row the tree started from.
    let start = at(&app, "    settings");
    assert_eq!(again(&app, start), Some("back to start"));
    assert_eq!(list(&app, id).toggle_at(start), None, "no chevron");
    // The other lines of the pod are not, and the node still opens.
    assert_eq!((again(&app, start - 1), again(&app, start + 1)), (None, None));
    assert_eq!(list(&app, id).toggle_at(start + 1), Some(false));
    shows(&app, &["back to start"]);
    // Nothing opens it: not the chevron's message, not the Right key.
    let before = tree(&app, id);
    toggle(&mut app, id, start);
    assert_eq!(tree(&app, id), before);
    let _ = app.update(Message::SelectRow(id, start));
    let _ = app.update(Message::CloseDetail(id));
    let right = iced::keyboard::Key::Named(iced::keyboard::key::Named::ArrowRight);
    let _ = app.update(Message::Browse(id, Action::TableKey(right, iced::keyboard::Modifiers::default())));
    assert_eq!(tree(&app, id), before);
    // It is still a line like any other: pressing it opens its side panel.
    select_row(&runtime, &mut app, id, start);
    let detail = app.tab(id).unwrap().browser.detail.as_ref().expect("the side panel");
    assert_eq!((detail.kind.kind.as_str(), detail.key.name.as_str()), ("ConfigMap", "settings"));
    let _ = app.update(Message::CloseDetail(id));

    // Further down, an object that is on the way but is not the start:
    // the node of the pod holds that pod.
    let line = at(&app, "    node-00");
    toggle(&mut app, id, line);
    pump(&runtime, &mut app, id, "the node's pods", |app| tree(app, id).contains(&"      web-new-b".to_string()));
    let above = at(&app, "      web-new-b");
    assert_eq!(again(&app, above), Some("already shown above"));
    assert_eq!(list(&app, id).toggle_at(above), None);
    // Its neighbour on the node is another pod, and opens; the ConfigMap
    // it reads is the start again, however deep.
    let neighbour = at(&app, "      web-new-a");
    assert_eq!((again(&app, neighbour), list(&app, id).toggle_at(neighbour)), (None, Some(false)));
    toggle(&mut app, id, neighbour);
    assert_eq!(again(&app, at(&app, "        settings")), Some("back to start"));
    shows(&app, &["back to start", "already shown above"]);
    picture(&app, "tree-cycle");

    // In a list of pods the same holds for the pod a tree started from.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let line = at(&app, "web-new-a");
    toggle(&mut app, id, line);
    pump(&runtime, &mut app, id, "the pod's node", |app| tree(app, id).contains(&"  node-00".to_string()));
    let line = at(&app, "  node-00");
    toggle(&mut app, id, line);
    pump(&runtime, &mut app, id, "the node's pods", |app| tree(app, id).contains(&"    web-new-a".to_string()));
    let start = at(&app, "    web-new-a");
    assert_eq!((again(&app, start), list(&app, id).toggle_at(start)), (Some("back to start"), None));
    assert_eq!(again(&app, at(&app, "    web-new-b")), None);
}

/// The Related section of the side panel: owners upward, what the object
/// names and what uses it, each a line that opens that object.
#[test]
fn the_side_panel_lists_what_is_related_and_opens_it() {
    use plancia_core::related::Title;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let related = |app: &App| -> Vec<String> {
        let detail = app.tab(id).unwrap().browser.detail.as_ref().expect("the side panel");
        detail
            .related
            .groups
            .iter()
            .map(|group| {
                let title = match &group.title {
                    Title::Owners => "Owners",
                    Title::Kind(kind) => crate::section::kind_label(kind),
                };
                let names: Vec<&str> = group.targets.iter().map(|target| target.key.name.as_str()).collect();
                format!("{title}: {}", names.join(", "))
            })
            .collect()
    };
    let settled =
        |app: &App| app.tab(id).unwrap().browser.detail.as_ref().is_some_and(|detail| !detail.related.loading());
    let position = |app: &App, name: &str| {
        let list = list(app, id);
        (0..list.len()).find(|&at| list.line_cells(at)[0].text() == name).unwrap_or_else(|| panic!("no row {name}"))
    };

    // A pod: its ReplicaSet and that one's Deployment, what it names, and
    // the Service in front of it.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let row = position(&app, "web-new-b");
    select_row(&runtime, &mut app, id, row);
    // Only what cannot be read off the pod is watched, in its namespace;
    // no ConfigMap and no Secret.
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!(
        detail.related.watches(),
        [("ReplicaSet", Some("shop"), false), ("Job", Some("shop"), false), ("Service", Some("shop"), false)]
    );
    pump(&runtime, &mut app, id, "what is related to the pod", settled);
    // The fake cluster serves no ServiceAccounts: a kind that is not
    // served has no line.
    assert_eq!(related(&app), ["Owners: web-new, web", "ConfigMaps: settings", "Nodes: node-00", "Services: web"]);
    shows(&app, &["Related", "Owners", "web-new", "ConfigMaps", "settings", "Nodes", "node-00"]);
    hides(&app, &["Nothing related.", "Looking for more..."]);
    picture(&app, "related-pod");

    // Pressing a line goes to the list of its kind, selects the object
    // and opens the side panel on it.
    drive(&mut app, |ui| ui.click(selector::id(plancia_ui::detail::link_id("ConfigMap", "settings"))).map(drop));
    pump(&runtime, &mut app, id, "the ConfigMap's panel", |app| {
        app.tab(id).unwrap().browser.detail.as_ref().is_some_and(|detail| detail.kind.kind == "ConfigMap")
    });
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!((list(&app, id).kind.kind.as_str(), detail.key.name.as_str()), ("ConfigMap", "settings"));
    assert_eq!(list(&app, id).selection.len(), 1);
    // And from there back: the pods that read it.
    pump(&runtime, &mut app, id, "what is related to the ConfigMap", settled);
    assert_eq!(related(&app), ["Pods: backup-1-x, web-new-a, web-new-b"]);

    // (The list was opened filtered to the object's name.)
    let _ = app.update(Message::Browse(id, Action::ClearFilter));
    // A Service: its pods; a Deployment: its ReplicaSet with pods and the
    // Service that selects what its template makes.
    open_kind(&runtime, &mut app, id, Section::Network, "services");
    select_row(&runtime, &mut app, id, 0);
    pump(&runtime, &mut app, id, "what is related to the Service", settled);
    assert_eq!(related(&app), ["Pods: backup-1-x, web-new-a, web-new-b"]);
    let mut web = shop_cluster()
        .objects
        .into_iter()
        .find(|(plural, object)| plural == "deployments" && object["metadata"]["name"] == "web")
        .unwrap()
        .1;
    web["spec"]["template"] = json!({"metadata": {"labels": {"app": "web"}}});
    server.apply("deployments", web);
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    let row = position(&app, "web");
    select_row(&runtime, &mut app, id, row);
    pump(&runtime, &mut app, id, "what is related to the Deployment", |app| settled(app) && related(app).len() == 2);
    assert_eq!(related(&app), ["ReplicaSets: web-new", "Services: web"]);

    // Nothing related is said in one line. A Secret is never opened for
    // any of this: nothing asked for Secrets at all.
    let row = position(&app, "idle");
    select_row(&runtime, &mut app, id, row);
    pump(&runtime, &mut app, id, "nothing related", settled);
    assert!(related(&app).is_empty());
    shows(&app, &["Related", "Nothing related."]);
    assert!(!server.requests().iter().any(|request| request.contains("/secrets")));
}

/// The keyboard in a tree, and lines that keep their place under the pointer.
#[test]
fn a_tree_is_walked_with_the_arrows_and_does_not_move_under_the_pointer() {
    use iced::keyboard::Key;
    use iced::keyboard::key::Named;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    pump(&runtime, &mut app, id, "the roll-up", |app| cell(app, id, 1, "Status") != "Progressing");
    let key = |app: &mut App, named: Named| {
        let _ = app.update(Message::Browse(id, Action::TableKey(Key::Named(named), Default::default())));
    };
    let current = |app: &App| list(app, id).current_position();

    // Right opens a line, then goes to its first child; Left goes back to
    // the parent, then closes it.
    key(&mut app, Named::ArrowDown);
    key(&mut app, Named::ArrowDown);
    assert_eq!(current(&app), Some(1));
    key(&mut app, Named::ArrowRight);
    assert_eq!(tree(&app, id), ["idle", "web", "  web-new"]);
    assert_eq!(current(&app), Some(1), "opening does not move");
    key(&mut app, Named::ArrowRight);
    assert_eq!(current(&app), Some(2));
    key(&mut app, Named::ArrowRight);
    key(&mut app, Named::ArrowRight);
    assert_eq!(current(&app), Some(3));
    assert_eq!(list(&app, id).selected_rows()[0].name, "web-new-a");
    key(&mut app, Named::ArrowLeft);
    assert_eq!(current(&app), Some(2), "from a leaf, Left goes to the line it is under");
    key(&mut app, Named::ArrowLeft);
    assert_eq!(tree(&app, id), ["idle", "web", "  web-new"]);
    key(&mut app, Named::ArrowRight);

    // Under the pointer the lines of an open row keep their place: a pod
    // that goes stays, dimmed, and a new one waits behind the notice.
    let _ = app.update(Message::Browse(id, Action::TableHover(true)));
    server.delete("pods", Some("shop"), "web-new-a");
    let mut another = server_pod("web-new-a");
    another["metadata"]["name"] = json!("web-new-0");
    another["metadata"]["uid"] = json!("pod-web-new-0");
    server.apply("pods", another);
    pump(&runtime, &mut app, id, "the changes", |app| list(app, id).waiting() == 1 && list(app, id).is_gone(3));
    assert_eq!(tree(&app, id), ["idle", "web", "  web-new", "    web-new-a", "    web-new-b"]);
    shows(&app, &["1 new"]);
    let _ = app.update(Message::Browse(id, Action::TableHover(false)));
    assert_eq!(tree(&app, id), ["idle", "web", "  web-new", "    web-new-0", "    web-new-b"]);
    assert_eq!(list(&app, id).waiting(), 0);
}

/// The namespace choice of a cluster and the column layouts are written to
/// the settings file and are there after a restart.
#[test]
fn the_namespace_choice_and_the_columns_survive_a_restart() {
    use plancia_ui::table::Resize;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("settings.toml");
    let start = |settings: Settings| {
        let (mut app, _) = App::with_settings(None, settings, Some(settings_path.clone()), None);
        let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&[server.kubeconfig()])));
        let id = open(&mut app, fake_apiserver::CONTEXT);
        let catalog = app.catalog.clone();
        let session = runtime
            .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
            .unwrap();
        let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
        let listed = runtime.block_on(session.namespaces());
        let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
        let api = runtime.block_on(session.discover());
        let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
        (app, id)
    };

    let (mut app, id) = start(Settings::default());
    choose(&mut app, id, &["shop"]);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let act = |app: &mut App, action| {
        let _ = app.update(Message::Browse(id, action));
    };
    // Hide the IP, and drag the node's column 40 px wider.
    let ip = list(&app, id).view.columns.iter().position(|c| c.title == "IP").unwrap();
    act(&mut app, Action::ToggleColumn(ip));
    let node = list(&app, id).columns.iter().position(|c| c.title == "Node").unwrap();
    act(&mut app, Action::Resize(node, Resize::Grab(100.0)));
    act(&mut app, Action::Resize(node, Resize::Drag(500.0)));
    act(&mut app, Action::Resize(node, Resize::Drag(540.0)));
    act(&mut app, Action::Resize(node, Resize::Drop));
    // And drag the header of the age to stand right after the name.
    let age = list(&app, id).columns.iter().position(|c| c.title == "Age").unwrap();
    act(&mut app, Action::Reorder(plancia_ui::table::Reorder::Over { column: age, gap: 1 }));
    act(&mut app, Action::Reorder(plancia_ui::table::Reorder::Drop));
    assert_eq!(app.settings.namespaces_of(&server.kubeconfig(), fake_apiserver::CONTEXT), ["shop"]);
    let kept = &app.settings.columns["pods"];
    assert_eq!((kept.hidden.as_slice(), kept.widths["Node"]), (["IP".to_string()].as_slice(), 140));
    assert_eq!(kept.order.first().map(String::as_str), Some("Age"));
    // The tasks of these tests are dropped, so the file is written by hand.
    app.settings.save(&settings_path).unwrap();
    let text = std::fs::read_to_string(&settings_path).unwrap();
    assert!(text.contains("[columns.pods]") && text.contains("chosen = [\"shop\"]"), "{text}");

    let loaded = Settings::load(&settings_path);
    assert_eq!(loaded.warning, None);
    let (mut restarted, id) = start(loaded.settings);
    assert_eq!(restarted.tab(id).unwrap().browser.namespaces.iter().collect::<Vec<_>>(), ["shop"]);
    open_kind(&runtime, &mut restarted, id, Section::Workloads, "pods");
    assert_eq!(scopes(&restarted, id), [Some("shop")]);
    let titles: Vec<&str> = list(&restarted, id).columns.iter().map(|c| c.title.as_str()).collect();
    assert!(!titles.contains(&"IP") && titles.contains(&"Node"), "{titles:?}");
    assert_eq!(titles[..2], ["Name", "Age"], "the order came back too");
    let node = list(&restarted, id).columns.iter().find(|c| c.title == "Node").unwrap();
    assert_eq!(node.width, plancia_ui::table::ColumnWidth::Fixed(140.0));

    // A chosen namespace that no longer exists is dropped when the
    // cluster's namespaces are known.
    let mut stale = restarted.settings.clone();
    stale.set_namespaces(&server.kubeconfig(), fake_apiserver::CONTEXT, vec!["gone".into(), "shop".into()]);
    let (app, id) = start(stale);
    assert_eq!(app.tab(id).unwrap().browser.namespaces.iter().collect::<Vec<_>>(), ["shop"]);
    assert_eq!(app.settings.namespaces_of(&server.kubeconfig(), fake_apiserver::CONTEXT), ["shop"]);
}

// ---------------------------------------------------------------------
// M3: operations.
// ---------------------------------------------------------------------

/// Do something in the browser and carry out what it asks of the cluster.
fn act_on(runtime: &Runtime, app: &mut App, id: TabId, action: Action) {
    let (section, now) = (app.tab(id).unwrap().section, app.now);
    let tab = app.tabs.iter_mut().find(|tab| tab.id == id).unwrap();
    tab.browser.context_name = "fake".into();
    let effect = tab.browser.act(section, action, Vec::new(), now);
    perform(runtime, app, id, effect);
}

fn menu_labels(app: &App, id: TabId) -> Vec<String> {
    let items = app.tab(id).unwrap().browser.context_items();
    items.iter().map(|item| item.label().unwrap_or("-").to_string()).collect()
}

/// The row menu changes the cluster: scale, restart, pause, delete, each
/// on what is selected, asking first where something is removed or moved.
#[test]
fn the_row_menu_scales_restarts_and_deletes_after_asking() {
    use crate::browser::{Ask, AskEvent, Command};
    use plancia_core::Operation;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    let held = |name: &str| server.object("deployments", Some("shop"), name);

    // The menu of a Deployment offers what a Deployment can do.
    act_on(&runtime, &mut app, id, Action::Context(1));
    // Logs is offered once the pods under the row are known.
    pump(&runtime, &mut app, id, "the pods under the row", |app| menu_labels(app, id).contains(&"Logs".to_string()));
    assert_eq!(
        menu_labels(&app, id),
        [
            "Copy name",
            "Copy as kubectl command",
            "Pin",
            "-",
            "Logs",
            "Scale\u{2026}",
            "Restart",
            "Pause rollout",
            "-",
            "Delete"
        ]
    );
    shows(&app, &["Restart", "Pause rollout", "Delete"]);

    // Scale asks for a number, starting from the one it has.
    act_on(&runtime, &mut app, id, Action::Run(Command::Scale));
    assert!(matches!(&app.tab(id).unwrap().browser.ask, Some(Ask::Scale { current: 2, text, .. }) if text == "2"));
    shows(&app, &["Scale Deployment", "web in shop", "It has 2 now."]);
    act_on(&runtime, &mut app, id, Action::Ask(AskEvent::Input("5x".into())));
    act_on(&runtime, &mut app, id, Action::Ask(AskEvent::Confirm));
    assert_eq!(held("web").unwrap()["spec"]["replicas"], 5);
    assert!(app.tab(id).unwrap().browser.ask.is_none());
    shows(&app, &["Scaled to 5 web"]);

    // Pausing needs no question; the menu then offers to resume.
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Pause(true))));
    assert_eq!(held("web").unwrap()["spec"]["paused"], true);
    pump(&runtime, &mut app, id, "the paused deployment", |app| {
        menu_labels(app, id).contains(&"Resume rollout".into())
    });

    // A restart moves pods, so it asks; Escape or Cancel leaves it be.
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Restart)));
    shows(&app, &["Restart Deployment web?", "Namespace", "shop", "Cancel"]);
    let escape = iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape);
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(escape, Default::default(), false)));
    assert!(app.tab(id).unwrap().browser.ask.is_none());
    assert!(held("web").unwrap()["spec"]["template"].is_null(), "nothing was restarted");

    // Delete asks with the objects by name. Enter alone cancels: focus
    // starts on Cancel. Right, then Enter, deletes.
    let _ = app.update(Message::Browse(
        id,
        Action::TableKey(iced::keyboard::Key::Character("a".into()), iced::keyboard::Modifiers::CTRL),
    ));
    let key = |app: &mut App, named| {
        let key = iced::keyboard::Key::Named(named);
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(key, Default::default(), false)));
    };
    act_on(
        &runtime,
        &mut app,
        id,
        Action::TableKey(iced::keyboard::Key::Named(iced::keyboard::key::Named::Delete), Default::default()),
    );
    shows(
        &app,
        &[
            "Delete 2 deployments?",
            "idle",
            "web",
            "This cannot be undone. Whatever owns these objects may create them again.",
        ],
    );
    key(&mut app, iced::keyboard::key::Named::Enter);
    assert!(app.tab(id).unwrap().browser.ask.is_none() && held("idle").is_some(), "Enter on Cancel deletes nothing");
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Delete)));
    key(&mut app, iced::keyboard::key::Named::ArrowRight);
    // The key runs the dialog's action as a message; carry it out.
    assert!(
        matches!(&app.tab(id).unwrap().browser.ask, Some(Ask::Confirm { operation: Operation::Delete, targets, .. }) if targets.len() == 2)
    );
    act_on(&runtime, &mut app, id, Action::Ask(AskEvent::Confirm));
    assert!(held("idle").is_none() && held("web").is_none());
    shows(&app, &["Deleted 2 objects"]);
    pump(&runtime, &mut app, id, "the deletions", |app| list(app, id).total() == 0);
}

/// Nodes are cordoned and drained, CronJobs triggered; and a cluster that
/// refuses a change says why.
#[test]
fn nodes_and_cron_jobs_have_their_operations_and_failures_are_said() {
    use crate::browser::Command;
    use plancia_core::Operation;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    act_on(&runtime, &mut app, id, Action::Context(0));
    // Logs is offered once the pods under the row are known.
    pump(&runtime, &mut app, id, "the pods under the row", |app| menu_labels(app, id).contains(&"Logs".to_string()));
    assert_eq!(menu_labels(&app, id)[4..], ["Logs", "Shell on node\u{2026}", "Cordon", "Drain", "-", "Delete"]);
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Cordon(true))));
    assert_eq!(server.object("nodes", None, "node-00").unwrap()["spec"]["unschedulable"], true);
    shows(&app, &["Cordoned node-00"]);
    pump(&runtime, &mut app, id, "the cordoned node", |app| cell(app, id, 0, "Status").contains("SchedulingDisabled"));
    assert!(menu_labels(&app, id).contains(&"Uncordon".to_string()));
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Drain)));
    shows(&app, &["Drain Node node-00?", "Cluster-wide in"]);
    act_on(&runtime, &mut app, id, Action::Ask(crate::browser::AskEvent::Confirm));
    // The pod that ran to completion is left where it is.
    shows(&app, &["Drained: 2 pods evicted"]);
    assert!(server.object("pods", Some("shop"), "web-new-a").is_none());

    open_kind(&runtime, &mut app, id, Section::Workloads, "cronjobs");
    act_on(&runtime, &mut app, id, Action::Context(0));
    // Logs is offered once the pods under the row are known.
    pump(&runtime, &mut app, id, "the pods under the row", |app| menu_labels(app, id).contains(&"Logs".to_string()));
    assert_eq!(menu_labels(&app, id)[4..], ["Logs", "Suspend", "Trigger now", "-", "Delete"]);
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Trigger)));
    let toasts = app.tab(id).unwrap().browser.toasts.shown();
    assert!(toasts.iter().any(|toast| toast.text.starts_with("Started job backup-manual-")), "{toasts:?}");

    // Suspending a CronJob asks first and says what stops; Cancel leaves
    // it running, and resuming needs no question.
    let suspended = || server.object("cronjobs", Some("shop"), "backup").unwrap()["spec"]["suspend"].clone();
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Suspend(true))));
    match &app.tab(id).unwrap().browser.ask {
        Some(crate::browser::Ask::Confirm { ask, .. }) => {
            assert_eq!(ask.title, "Suspend CronJob backup?");
            assert!(ask.sentence.starts_with("No new Job is started on its schedule"), "{}", ask.sentence);
        }
        other => panic!("suspending should ask: {other:?}"),
    }
    shows(&app, &["Suspend CronJob backup?", "Cancel"]);
    act_on(&runtime, &mut app, id, Action::Ask(crate::browser::AskEvent::Cancel));
    assert!(suspended().is_null(), "nothing was suspended");
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Suspend(true))));
    act_on(&runtime, &mut app, id, Action::Ask(crate::browser::AskEvent::Confirm));
    assert_eq!(suspended(), true);
    pump(&runtime, &mut app, id, "the suspended CronJob", |app| menu_labels(app, id).contains(&"Resume".to_string()));
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Suspend(false))));
    assert!(app.tab(id).unwrap().browser.ask.is_none(), "resuming does not ask");
    assert_eq!(suspended(), false);

    // A cluster that only reads refuses; the toast says what and why.
    let reader = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &reader);
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    act_on(&runtime, &mut app, id, Action::Context(0));
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Cordon(true))));
    let toasts = app.tab(id).unwrap().browser.toasts.shown();
    assert!(toasts[0].text.starts_with("The server answered 405 while trying to cordon Node node-00"), "{toasts:?}");
}

/// The YAML of an object is edited in the side panel: the server checks it
/// without storing it, then it is applied; and a Secret shows its values
/// only when asked.
#[test]
fn yaml_is_edited_checked_and_applied_and_secrets_are_revealed() {
    use crate::browser::{EditEvent, EditState};
    use iced::widget::text_editor::{Action as Text, Edit as Change};
    use plancia_ui::editor::Event as Typed;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    select_row(&runtime, &mut app, id, 0);
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Yaml));
    let state =
        |app: &App| app.tab(id).unwrap().browser.detail.as_ref().unwrap().edit.as_ref().map(|e| e.state.clone());
    let held = || server.object("configmaps", Some("shop"), "settings").unwrap()["data"]["a"].clone();

    // The data of a ConfigMap shows in the summary.
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Summary));
    shows(&app, &["Data", "a"]);
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Yaml));

    // Editing starts from the latest version, read whole.
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Begin));
    assert_eq!(state(&app), Some(EditState::Editing));
    shows(&app, &["Cancel", "Validate", "Apply"]);
    let text = app.tab(id).unwrap().browser.detail.as_ref().unwrap().edit.as_ref().unwrap().editor.text().to_string();
    assert!(text.contains("resourceVersion") && text.contains("name: settings"), "{text}");
    let changed = text.replace("a: '1'", "a: '2'").replace("a: \"1\"", "a: \"2\"");
    assert_ne!(changed, text, "{text}");
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Editor(Typed::Action(Text::SelectAll))));
    act_on(
        &runtime,
        &mut app,
        id,
        Action::Edit(EditEvent::Editor(Typed::Action(Text::Edit(Change::Paste(Arc::new(changed)))))),
    );

    // While it is edited the panel stays: Escape and other rows do not take it away.
    let escape = iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape);
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(escape, Default::default(), false)));
    assert_eq!(state(&app), Some(EditState::Editing));

    // A dry run: the server accepts it and stores nothing.
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Validate));
    assert_eq!(state(&app), Some(EditState::Checked));
    assert_eq!(held(), "1");
    shows(&app, &["The server accepts this. Nothing was changed yet."]);
    // Text that is not YAML is refused before it is sent, and says why.
    act_on(
        &runtime,
        &mut app,
        id,
        Action::Edit(EditEvent::Editor(Typed::Action(Text::Edit(Change::Paste(Arc::new("data: [".into())))))),
    );
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Apply));
    assert!(matches!(state(&app), Some(EditState::Failed(reason)) if reason.contains("the YAML is not valid")));
    assert_eq!(held(), "1");

    // Start over and apply: the cluster has it, and the panel shows it.
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Cancel));
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Begin));
    let text = app.tab(id).unwrap().browser.detail.as_ref().unwrap().edit.as_ref().unwrap().editor.text().to_string();
    let changed = text.replace("a: '1'", "a: '2'").replace("a: \"1\"", "a: \"2\"");
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Editor(Typed::Action(Text::SelectAll))));
    act_on(
        &runtime,
        &mut app,
        id,
        Action::Edit(EditEvent::Editor(Typed::Action(Text::Edit(Change::Paste(Arc::new(changed)))))),
    );
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Apply));
    assert_eq!(state(&app), None);
    assert_eq!(held(), "2");
    shows(&app, &["Applied settings"]);

    // A Secret: its keys show, its values only when revealed.
    open_kind(&runtime, &mut app, id, Section::Config, "secrets");
    select_row(&runtime, &mut app, id, 0);
    shows(&app, &["Data", "password", crate::secret_view::SHOW_ALL]);
    let entry = |app: &App| app.tab(id).unwrap().browser.detail.as_ref().unwrap().data[0].value.text();
    assert_eq!(entry(&app).trim_end(), "secret", "decoded from base64");
    hides(&app, &[crate::secret_view::HIDE_ALL]);
    let _ = app.update(Message::Browse(id, Action::Reveal(true)));
    shows(&app, &[crate::secret_view::HIDE_ALL]);
    let section = app.tab(id).unwrap().section;
    let copied = app.tabs[0].browser.act(section, Action::CopyData(0), Vec::new(), 0);
    assert_eq!(copied, Effect::Copy("secret".into()));
}

/// The YAML editor knows the fields of the kind from the cluster: it
/// offers them while a key is typed, offers the values a field names,
/// and warns of a field the kind does not have. Tab is indentation while
/// the editor has the keyboard.
#[test]
fn the_yaml_editor_offers_the_fields_of_the_kind_and_marks_what_is_wrong() {
    use crate::browser::{EditEvent, EditState};
    use iced::widget::text_editor::{Action as Text, Edit as Change, Motion};
    use plancia_ui::editor::{Event as Typed, Key, Severity};
    let runtime = Runtime::new().unwrap();
    let document = json!({"components": {"schemas": {"io.k8s.api.core.v1.ConfigMap": {
        "type": "object",
        "properties": {
            "apiVersion": {"type": "string"},
            "kind": {"type": "string"},
            "metadata": {"allOf": [{"$ref": "#/components/schemas/io.k8s.apimachinery.pkg.apis.meta.v1.ObjectMeta"}]},
            "binaryData": {"type": "object", "additionalProperties": {"type": "string", "format": "byte"}},
            "data": {"type": "object", "additionalProperties": {"type": "string"}},
            "immutable": {"type": "boolean", "description": "Immutable, if set to true, ensures that data stored in the ConfigMap cannot be updated."},
        },
        "x-kubernetes-group-version-kind": [{"group": "", "kind": "ConfigMap", "version": "v1"}],
    }}}});
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable().with_openapi("api/v1", document)));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    select_row(&runtime, &mut app, id, 0);
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Begin));
    let edit = |app: &mut App, event: Typed| {
        let (section, now) = (app.tab(id).unwrap().section, app.now);
        let tab = app.tabs.iter_mut().find(|tab| tab.id == id).unwrap();
        tab.browser.act(section, Action::Edit(EditEvent::Editor(event)), Vec::new(), now)
    };
    let type_text = |app: &mut App, text: &str| {
        for c in text.chars() {
            edit(app, Typed::Action(Text::Edit(Change::Insert(c))));
        }
    };
    fn editor(app: &App) -> &plancia_ui::editor::Editor {
        app.tabs[0].browser.editor().expect("an editor")
    }
    let last_line = |app: &App| editor(app).text().lines().last().unwrap_or_default().to_string();

    // The strip says what the hints are for and where the caret is.
    shows(&app, &["Fields of ConfigMap, v1", "Ln 1, Col 1"]);
    assert_eq!(editor(&app).problems(), [], "what the cluster stores has no problems");

    // A key being typed at the top level: the fields the object lacks.
    edit(&mut app, Typed::Action(Text::Move(Motion::DocumentEnd)));
    type_text(&mut app, "i");
    assert_eq!(editor(&app).hints(), Some((vec!["immutable", "binaryData"], 0)));
    shows(&app, &["immutable", "boolean", "binaryData", "map of string"]);
    shows(&app, &["Immutable, if set to true, ensures that data stored in the ConfigMap cannot be updated."]);
    // Enter takes the field, and its values are offered at once.
    assert_eq!(edit(&mut app, Typed::Key(Key::Accept)), Effect::Editor(plancia_ui::editor::Effect::Reveal));
    assert_eq!(last_line(&app), "immutable: ");
    assert_eq!(editor(&app).hints(), Some((vec!["true", "false"], 0)));
    edit(&mut app, Typed::Key(Key::Down));
    edit(&mut app, Typed::Key(Key::Accept));
    assert_eq!(last_line(&app), "immutable: false");
    assert_eq!(editor(&app).hints(), None);
    assert_eq!(editor(&app).problems(), []);

    // A field the kind does not have is a warning; the server may still
    // be asked.
    edit(&mut app, Typed::Key(Key::Enter));
    type_text(&mut app, "imutable: true");
    let problems = editor(&app).problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].severity, Severity::Warning);
    assert_eq!(problems[0].message, "unknown field \"imutable\". Did you mean \"immutable\"?");
    assert!(!editor(&app).has_errors());
    // Undo takes the typing back, word by word.
    edit(&mut app, Typed::Key(Key::Undo));
    assert_eq!(last_line(&app), "imutable: ");
    edit(&mut app, Typed::Key(Key::Undo));
    edit(&mut app, Typed::Key(Key::Undo));
    assert!(editor(&app).text().ends_with("immutable: false\n"), "{}", editor(&app).text());
    assert_eq!(editor(&app).problems(), []);

    // Text that is not YAML is an error on its line.
    type_text(&mut app, "data: [");
    assert!(editor(&app).has_errors());
    let state =
        |app: &App| app.tab(id).unwrap().browser.detail.as_ref().unwrap().edit.as_ref().map(|e| e.state.clone());
    assert_eq!(state(&app), Some(EditState::Editing));

    // Tab that the editor took does not move to the next part of the
    // window; one it did not take does.
    let tab = iced::keyboard::Key::Named(iced::keyboard::key::Named::Tab);
    let before = app.shell.focus.current();
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(tab.clone(), Default::default(), true)));
    assert_eq!(app.shell.focus.current(), before);
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(tab, Default::default(), false)));
    assert_ne!(app.shell.focus.current(), before);
}

/// Ctrl+S in the editor applies, and what the server refuses is marked
/// on the lines of the fields it names until the text changes.
#[test]
fn ctrl_s_applies_and_a_refusal_points_at_its_lines() {
    use crate::browser::{EditEvent, EditState};
    use iced::widget::text_editor::{Action as Text, Edit as Change, Motion};
    use plancia_ui::editor::{Event as Typed, Key, Severity};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    select_row(&runtime, &mut app, id, 0);
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Begin));
    let state =
        |app: &App| app.tab(id).unwrap().browser.detail.as_ref().unwrap().edit.as_ref().map(|e| e.state.clone());
    let act = |app: &mut App, action: Action| {
        let (section, now) = (app.tab(id).unwrap().section, app.now);
        app.tabs.iter_mut().find(|tab| tab.id == id).unwrap().browser.act(section, action, Vec::new(), now)
    };
    let typed = |event: Typed| Action::Edit(EditEvent::Editor(event));

    // The server refuses, naming a field: its line is marked, the strip
    // says the server's words, and Apply can still be pressed.
    let (kind, key) = {
        let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
        (detail.kind.clone(), detail.key.clone())
    };
    let refusal = "ConfigMap \"settings\" is invalid: data.a: Invalid value: \"1\": too short".to_string();
    let effect = app.tabs[0].browser.applied(&kind, &key, false, Err(refusal.clone()), 0);
    assert_eq!(effect, Effect::Editor(plancia_ui::editor::Effect::Reveal));
    assert_eq!(state(&app), Some(EditState::Failed(refusal)));
    let editor = app.tabs[0].browser.editor().unwrap();
    let line = editor.text().lines().position(|line| line.trim_start().starts_with("a:")).unwrap();
    let problems = editor.problems();
    assert_eq!((problems.len(), problems[0].line, problems[0].severity), (1, line, Severity::Error));
    assert_eq!(problems[0].message, "Server: Invalid value: \"1\": too short");
    assert!(!editor.has_errors());
    assert_eq!(editor.content().cursor().position.line, line, "the caret is on it");
    shows(&app, &[&format!("Error on line {}: Server: Invalid value: \"1\": too short", line + 1)]);

    // A change takes the marks away; Ctrl+S then sends the text.
    let _ = act(&mut app, typed(Typed::Action(Text::Move(Motion::DocumentEnd))));
    for c in "immutable: false".chars() {
        let _ = act(&mut app, typed(Typed::Action(Text::Edit(Change::Insert(c)))));
    }
    assert_eq!(app.tabs[0].browser.editor().unwrap().problems(), []);
    let sent = act(&mut app, typed(Typed::Key(Key::Save)));
    assert!(matches!(&sent, Effect::ApplyYaml(_, _, text, false) if text.contains("immutable: false")), "{sent:?}");
    assert_eq!(state(&app), Some(EditState::Applying));
    perform(&runtime, &mut app, id, sent);
    assert_eq!(state(&app), None);
    assert_eq!(server.object("configmaps", Some("shop"), "settings").unwrap()["immutable"], json!(false));

    // With text that is not YAML Ctrl+S does nothing, as Apply.
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Begin));
    let _ = act(&mut app, typed(Typed::Action(Text::Move(Motion::DocumentEnd))));
    for c in "data: [".chars() {
        let _ = act(&mut app, typed(Typed::Action(Text::Edit(Change::Insert(c)))));
    }
    assert_eq!(act(&mut app, typed(Typed::Key(Key::Save))), Effect::Editor(plancia_ui::editor::Effect::None));
    assert_eq!(state(&app), Some(EditState::Editing));
}

/// A selection dragged to an edge of the YAML editor scrolls it: the
/// editor asks, the browser passes the scroll on as an effect.
#[test]
fn a_selection_dragged_to_the_edge_of_the_yaml_editor_scrolls_it() {
    use crate::browser::EditEvent;
    use iced::widget::text_editor::Action as Text;
    use plancia_ui::editor::{Effect as Scroll, Event as Typed};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    select_row(&runtime, &mut app, id, 0);
    act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Begin));
    let mut act = |event: Typed| {
        let (section, now) = (app.tab(id).unwrap().section, app.now);
        let browser = &mut app.tabs.iter_mut().find(|tab| tab.id == id).unwrap().browser;
        let effect = browser.act(section, Action::Edit(EditEvent::Editor(event)), Vec::new(), now);
        (effect, browser.editor().unwrap().is_scrolling())
    };
    assert_eq!(act(Typed::Tick), (Effect::Editor(Scroll::None), false));
    act(Typed::Action(Text::Click(iced::Point::new(20.0, 20.0))));
    assert!(act(Typed::Edge((2, 1))).1, "the app now ticks");
    assert_eq!(act(Typed::Tick).0, Effect::Editor(Scroll::Pan(12.0, 6.0)));
    assert!(!act(Typed::Released).1);
    assert_eq!(act(Typed::Tick).0, Effect::Editor(Scroll::None));
}

/// Draws what the server refused in both themes into `target/snapshots/`:
/// the marks on the lines of the fields it names, and its words in the
/// strip. Not compared, as the other screens.
#[test]
fn a_refusal_of_the_server_renders_in_both_themes() -> Result<(), Error> {
    use crate::browser::EditEvent;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = connected(&runtime, &server);
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
        select_row(&runtime, &mut app, id, 0);
        act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Begin));
        let (kind, key) = {
            let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
            (detail.kind.clone(), detail.key.clone())
        };
        let refusal = SessionError::Api {
            action: "apply ConfigMap shop/settings".into(),
            code: 422,
            message: "ConfigMap \"settings\" is invalid: [data.a: Invalid value: \"1\": too short, \
                      metadata.labels: Required value]"
                .into(),
        };
        let _ = app.update(Message::Applied(id, app.connection(id), kind, key, false, Err(refusal)));
        let editor = app.tabs[0].browser.editor().expect("an editor");
        let said: Vec<&str> = editor.problems().iter().map(|problem| problem.message.as_str()).collect();
        assert_eq!(said, ["Server: labels: Required value", "Server: Invalid value: \"1\": too short"]);
        assert!(!editor.has_errors());
        shows(&app, &["2 errors"]);
        let mut ui = simulator(&app);
        let snapshot = ui.snapshot(&app.iced_theme())?;
        let file = format!("shell-{theme}-yaml-refused");
        for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                let _ = std::fs::remove_file(stale.path());
            }
        }
        assert!(snapshot.matches_image(dir.join(&file))?);
    }
    Ok(())
}

/// Draws the YAML editor in both themes into `target/snapshots/` for a
/// human to look at: a warning, an error below it, and the list of hints
/// open under the caret. Not compared, as the other screens.
#[test]
fn the_yaml_editor_renders_in_both_themes() -> Result<(), Error> {
    use crate::browser::EditEvent;
    use iced::widget::text_editor::{Action as Text, Edit as Change, Motion};
    use plancia_ui::editor::{Event as Typed, Key, Severity};
    let runtime = Runtime::new().unwrap();
    let document = json!({"components": {"schemas": {"io.k8s.api.core.v1.ConfigMap": {
        "type": "object",
        "properties": {
            "apiVersion": {"type": "string"},
            "kind": {"type": "string"},
            "metadata": {"type": "object"},
            "binaryData": {"type": "object", "additionalProperties": {"type": "string", "format": "byte"},
                "description": "BinaryData contains the binary data."},
            "data": {"type": "object", "additionalProperties": {"type": "string"}},
            "immutable": {"type": "boolean", "description": "Immutable, if set to true, ensures that data stored in the ConfigMap cannot be updated."},
        },
        "x-kubernetes-group-version-kind": [{"group": "", "kind": "ConfigMap", "version": "v1"}],
    }}}});
    let server = runtime.block_on(FakeApiServer::start(small_cluster().with_openapi("api/v1", document)));
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = connected(&runtime, &server);
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
        select_row(&runtime, &mut app, id, 0);
        act_on(&runtime, &mut app, id, Action::Edit(EditEvent::Begin));
        let mut edit = |event: Typed| {
            let _ = app.update(Message::Browse(id, Action::Edit(EditEvent::Editor(event))));
        };
        // The metadata block folded.
        edit(Typed::Fold(2));
        edit(Typed::Action(Text::Move(Motion::DocumentEnd)));
        // A field the kind does not have, then a line that is not YAML,
        // then an empty line where the fields that fit are asked for.
        for c in "imutable: yes\noops\n  more: 1\n".chars() {
            edit(match c {
                '\n' => Typed::Key(Key::Enter),
                c => Typed::Action(Text::Edit(Change::Insert(c))),
            });
        }
        edit(Typed::Key(Key::Backspace));
        edit(Typed::Key(Key::Hints));
        let editor = app.tabs[0].browser.editor().expect("an editor");
        let severities: Vec<Severity> = editor.problems().iter().map(|problem| problem.severity).collect();
        assert_eq!(severities, [Severity::Error, Severity::Warning], "{:?}", editor.problems());
        assert_eq!(editor.hints(), Some((vec!["binaryData", "immutable"], 0)));
        shows(&app, &["binaryData", "map of string", "BinaryData contains the binary data."]);
        // The side panel is narrow: the strip gives the sentence the
        // room and drops the count of the problems.
        hides(&app, &["1 error, 1 warning"]);
        let mut ui = simulator(&app);
        let snapshot = ui.snapshot(&app.iced_theme())?;
        let file = format!("shell-{theme}-yaml-editor");
        for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                let _ = std::fs::remove_file(stale.path());
            }
        }
        assert!(snapshot.matches_image(dir.join(&file))?);
    }
    Ok(())
}

/// Events are a list like any other, newest first, and the side panel
/// shows the events about the selected object.
#[test]
fn events_are_listed_and_shown_for_the_selected_object() {
    let runtime = Runtime::new().unwrap();
    let event = |name: &str, kind: &str, object: &str, reason: &str, warning: bool, count: u64, at: &str| {
        json!({"metadata": {"name": name, "namespace": "shop"}, "type": if warning { "Warning" } else { "Normal" },
            "reason": reason, "message": format!("{reason} happened to {object}"), "count": count,
            "lastTimestamp": at, "involvedObject": {"kind": kind, "name": object, "namespace": "shop"}})
    };
    let behaviour = shop_cluster()
        .with_object("events", event("e1", "Pod", "web-new-b", "BackOff", true, 12, "2026-12-19T10:00:00Z"))
        .with_object("events", event("e2", "Pod", "web-new-b", "Pulled", false, 1, "2026-12-19T09:00:00Z"))
        .with_object("events", event("e3", "Deployment", "web", "ScalingReplicaSet", false, 1, "2026-12-19T11:00:00Z"));
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    let events_of_panel = |runtime: &Runtime, app: &mut App| {
        // The app asked when the row was selected, in a task these tests
        // drop; a while later the events are due again.
        let now = app.now + 10;
        let due = app.tabs.iter_mut().find(|tab| tab.id == id).unwrap().browser.events_due(now);
        if let Some((kind, key)) = due {
            let session = app.tab(id).unwrap().session.clone().unwrap();
            let events = runtime.block_on(session.events_for(&kind, &key));
            let _ = app.update(Message::EventsLoaded(id, app.connection(id), kind, key, events));
        }
    };

    // The Events section lists them, the last one seen first.
    let _ = app.update(Message::SelectSection(id, Section::Events));
    pump_live(&runtime, &mut app, id);
    let titles: Vec<&str> = list(&app, id).view.columns.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Name", "Namespace", "Type", "Reason", "Object", "Message", "Count", "Last seen"]);
    assert_eq!(names(&app, id, 3), ["e3", "e1", "e2"]);
    assert_eq!((cell(&app, id, 1, "Type"), cell(&app, id, 1, "Count")), ("Warning".into(), "12".into()));
    assert_eq!(cell(&app, id, 1, "Object"), "Pod/web-new-b");
    shows(&app, &["BackOff", "Warning"]);

    // The side panel of a pod shows the events about that pod only.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-b").unwrap();
    select_row(&runtime, &mut app, id, position);
    shows(&app, &["Events", "Reading the events..."]);
    events_of_panel(&runtime, &mut app);
    let events = app.tab(id).unwrap().browser.detail.as_ref().unwrap().events.clone().unwrap().unwrap();
    let reasons: Vec<&str> = events.iter().map(|event| event.reason.as_str()).collect();
    assert_eq!(reasons, ["BackOff", "Pulled"], "newest first, and not the Deployment's");
    assert!(events[0].warning && events[0].count == 12);
    shows(&app, &["BackOff", "\u{d7}12", "BackOff happened to web-new-b", "Pulled"]);
    // They are not asked for again while nothing changed.
    assert_eq!(app.tabs[0].browser.events_due(app.now + 60), None);
    // An object without events says so.
    select_row(&runtime, &mut app, id, (position + 1) % 3);
    events_of_panel(&runtime, &mut app);
    shows(&app, &["No events."]);
}

/// The log on screen in the dock of a cluster.
fn front_log(app: &App, id: TabId) -> &crate::browser::logs::Logs {
    let dock = &app.tab(id).unwrap().dock;
    dock.active_tab().and_then(|tab| tab.logs()).expect("a log in front of the dock")
}

/// What the app's subscription does for the log on screen: read every
/// source once, deliver the lines.
fn read_front_log(runtime: &Runtime, app: &mut App, id: TabId) {
    use crate::browser::logs::Item;
    let session = app.tab(id).unwrap().session.clone().unwrap();
    let dock = app.tab(id).unwrap().dock.active.expect("a tab in front");
    let logs = front_log(app, id);
    let options = plancia_core::LogOptions { follow: false, ..logs.options() };
    let (generation, sources) = (logs.generation, logs.sources.clone());
    let mut items = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let lines: Vec<_> = runtime.block_on(session.logs(&source.pod, &source.container, &options).collect());
        items.extend(lines.into_iter().map(|line| match line {
            Ok(line) => Item::Line(index as u16, line),
            Err(error) => Item::Failed(error.to_string()),
        }));
    }
    items.push(Item::Ended);
    let _ = app.update(Message::LogItems(id, app.connection(id), dock, generation, items));
}

/// The titles of the tabs of a cluster's dock, the one in front last
/// named again after an arrow.
fn dock_tabs(app: &App, id: TabId) -> Vec<String> {
    let dock = &app.tab(id).unwrap().dock;
    let mut titles: Vec<String> = dock.tabs.iter().map(|tab| tab.title.clone()).collect();
    titles.extend(dock.active_tab().map(|tab| format!("> {}", tab.title)));
    titles
}

/// Logs open from the side panel as tabs of the dock: the containers of
/// what is selected, be it one pod or a whole workload, searched, wrapped
/// and copied there.
#[test]
fn logs_are_read_for_a_pod_and_for_everything_under_a_workload() {
    use crate::browser::logs::Event;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    server.log("web-new-a/main", "listening on :8080");
    server.log("web-new-b/main", "starting");
    server.log("web-new-b/main", "out of memory");
    server.log("web-new-b/main/previous", "the run before");
    let (mut app, id) = connected(&runtime, &server);
    let logs = |app: &App| -> Vec<String> {
        let logs = front_log(app, id);
        (0..logs.len()).map(|at| logs.line(at).unwrap().1.text.clone()).collect()
    };
    let log = |app: &mut App, event| {
        let dock = app.tab(id).unwrap().dock.active.unwrap();
        let _ = app.update(Message::Dock(id, crate::dock::Event::Logs(dock, event)));
    };

    // A Deployment: the containers of all its pods, each line with its pod.
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    pump(&runtime, &mut app, id, "the roll-up", |app| cell(app, id, 1, "Status") != "Progressing");
    select_row(&runtime, &mut app, id, 1);
    // The side panel has two tabs; Logs is an action that opens the dock.
    shows(&app, &["Summary", "YAML", "Logs"]);
    assert!(app.tab(id).unwrap().dock.is_empty());
    drive(&mut app, |ui| ui.click("Logs").map(drop));
    assert_eq!(dock_tabs(&app, id), ["web", "> web"]);
    assert_eq!(app.tab(id).unwrap().browser.detail.as_ref().unwrap().tab, DetailTab::Summary, "the panel stays");
    read_front_log(&runtime, &mut app, id);
    assert_eq!(logs(&app), ["listening on :8080", "starting", "out of memory"]);
    shows(
        &app,
        &[
            "2 containers, ended \u{b7} 3 lines \u{b7} Last 500 lines",
            "web-new-a",
            "web-new-b",
            "out of memory",
            "10:00:00",
        ],
    );
    // Searching keeps the lines that match.
    log(&mut app, Event::Search("MEMORY".into()));
    assert_eq!(logs(&app), ["out of memory"]);
    shows(&app, &["2 containers, ended \u{b7} 1 of 3 lines \u{b7} Last 500 lines"]);
    hides(&app, &["listening on :8080"]);
    log(&mut app, Event::Search(String::new()));
    log(&mut app, Event::Timestamps(false));
    hides(&app, &["10:00:00"]);
    log(&mut app, Event::Wrap(true));
    shows(&app, &["listening on :8080", "out of memory"]);
    // A shell is for one pod, not for a Deployment.
    hides(&app, &["Shell"]);
    // Asking again for the same logs shows the tab that reads them.
    drive(&mut app, |ui| ui.click("Logs").map(drop));
    assert_eq!(dock_tabs(&app, id), ["web", "> web"]);
    // An object without pods has no Logs action; the log stays in the dock.
    select_row(&runtime, &mut app, id, 0);
    hides(&app, &["Logs"]);
    shows(&app, &["out of memory"]);

    // A pod: its own containers; the previous run is another log.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    // The list of pods has a filter for the ones that were OOM-killed.
    drive(&mut app, |ui| ui.click("OOM-killed").map(drop));
    assert_eq!(names(&app, id, 5), ["web-new-b"]);
    drive(&mut app, |ui| ui.click("OOM-killed").map(drop));
    assert_eq!(list(&app, id).len(), 3);
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-b").unwrap();
    select_row(&runtime, &mut app, id, position);
    drive(&mut app, |ui| ui.click("Logs").map(drop));
    // A pod with one container is named by itself.
    assert_eq!(dock_tabs(&app, id), ["web", "web-new-b", "> web-new-b"]);
    read_front_log(&runtime, &mut app, id);
    assert_eq!(logs(&app), ["starting", "out of memory"]);
    shows(&app, &["main, ended \u{b7} 2 lines \u{b7} Last 500 lines"]);
    // A pod also has a Shell action, for its first container that is not
    // an init container.
    shows(&app, &["Shell"]);
    assert_eq!(app.tab(id).unwrap().browser.detail.as_ref().unwrap().shell_in.as_deref(), Some("main"));
    log(&mut app, Event::Previous(true));
    assert!(logs(&app).is_empty());
    read_front_log(&runtime, &mut app, id);
    assert_eq!(logs(&app), ["the run before"]);
    shows(&app, &["main, the previous run \u{b7} 1 lines \u{b7} Last 500 lines"]);
    // Copying takes the lines that show.
    let dock = app.tab(id).unwrap().dock.active.unwrap();
    let copied = app.tabs[0].dock.update(crate::dock::Event::Logs(dock, Event::Copy), "fake");
    assert_eq!(copied, crate::dock::Effect::Copy("2026-12-01T10:00:00.000000000Z the run before\n".into()));
}

/// Press a key as the window reports it; `captured` when a widget took it.
fn press_key(app: &mut App, key: iced::keyboard::Key, modifiers: iced::keyboard::Modifiers, captured: bool) {
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(key, modifiers, captured)));
}

/// Shells and logs are tabs of a dock under the page: they open from the
/// menu of a row and from the side panel, stay while other kinds and
/// sections are browsed, and close one by one; the last takes the dock.
#[test]
fn the_dock_keeps_shells_and_logs_as_tabs_under_the_page() {
    use crate::browser::Command;
    use crate::dock::Event;
    use crate::dock_view::tab_key;
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};
    use plancia_ui::dock::{COLLAPSE_ID, HANDLE_ID, MAXIMISE_ID, Mode};
    use plancia_ui::widget::{tab_close_id, tab_id};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    server.log("web-new-a/main", "listening on :8080");
    let (mut app, id) = connected(&runtime, &server);
    fn dock(app: &App) -> &crate::dock::Dock {
        &app.tabs[0].dock
    }
    let focused = |app: &App| app.shell.focus.is_current(crate::keys::DOCK);
    let run = |app: &mut App, command| {
        let _ = app.update(Message::Browse(id, Action::Run(command)));
    };

    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-a").unwrap();
    // No tab, no dock: nothing under the list.
    assert!(!has(&app, HANDLE_ID) && !has(&app, COLLAPSE_ID));

    // From the menu of a row: the logs, then a shell, each in a tab of its
    // own, the newest in front and with the keyboard. The side panel does
    // not open for them.
    let _ = app.update(Message::Browse(id, Action::Context(position)));
    pump(&runtime, &mut app, id, "the row's menu", |app| menu_labels(app, id).contains(&"Shell".to_string()));
    run(&mut app, Command::Logs);
    assert_eq!(dock_tabs(&app, id), ["web-new-a", "> web-new-a"]);
    assert!(focused(&app) && app.tab(id).unwrap().browser.detail.is_none());
    read_front_log(&runtime, &mut app, id);
    shows(&app, &["listening on :8080", "Search the log", "Follow", "Previous", "Times", "Wrap"]);
    let _ = app.update(Message::Browse(id, Action::Context(position)));
    run(&mut app, Command::Shell);
    assert_eq!(dock_tabs(&app, id), ["web-new-a", "web-new-a", "> web-new-a"]);
    assert!(dock(&app).active_tab().unwrap().is_shell());
    // A test starts no process: the tab says so, with a way to try again.
    shows(&app, &["A shell in container main of pod web-new-a in shop.", "Open again"]);
    hides(&app, &["listening on :8080"]);
    // Each tab has its icon's slot, its name and a close button.
    for tab in [1, 2] {
        assert!(has(&app, tab_id(&tab_key(tab))) && has(&app, tab_close_id(&tab_key(tab))), "tab {tab}");
    }

    // The dock stays under another kind, under another section, and comes
    // back with the cluster.
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    shows(&app, &["A shell in container main of pod web-new-a in shop.", "idle"]);
    let _ = app.update(Message::SelectSection(id, Section::Cluster));
    shows(&app, &["A shell in container main of pod web-new-a in shop.", "Connection"]);
    let _ = app.update(Message::ShowCatalog);
    assert!(!has(&app, HANDLE_ID));
    let _ = app.update(Message::SelectTab(id));
    assert!(has(&app, HANDLE_ID));
    assert_eq!(dock(&app).tabs.len(), 2);

    // Pressing a tab brings it to the front.
    drive(&mut app, |ui| ui.click(selector::id(tab_id(&tab_key(1)))).map(drop));
    assert_eq!(dock(&app).active, Some(1));
    shows(&app, &["listening on :8080"]);

    // Ctrl+PageDown and Ctrl+PageUp go round the tabs.
    let ctrl = Modifiers::CTRL;
    press_key(&mut app, Key::Named(Named::PageDown), ctrl, false);
    assert_eq!(dock(&app).active, Some(2));
    press_key(&mut app, Key::Named(Named::PageDown), ctrl, false);
    assert_eq!(dock(&app).active, Some(1));
    press_key(&mut app, Key::Named(Named::PageUp), ctrl, false);
    assert_eq!(dock(&app).active, Some(2));
    // The keys leave the ring on the tab in front; with the dock focused,
    // Left and Right move too.
    assert!(app.shows_ring(crate::keys::DOCK));
    press_key(&mut app, Key::Named(Named::ArrowLeft), Modifiers::empty(), false);
    assert_eq!(dock(&app).active, Some(1));
    press_key(&mut app, Key::Named(Named::ArrowRight), Modifiers::empty(), false);
    assert_eq!(dock(&app).active, Some(2));

    // In a shell the keys it takes are the shell's: Ctrl+W deletes a word
    // there, and Tab completes. Ctrl+PageUp still leaves the tab, and
    // Ctrl+Shift+W closes it.
    press_key(&mut app, Key::Character("w".into()), ctrl, true);
    press_key(&mut app, Key::Named(Named::Tab), Modifiers::empty(), true);
    assert!(dock(&app).tabs.len() == 2 && focused(&app));
    press_key(&mut app, Key::Named(Named::PageUp), ctrl, true);
    assert_eq!(dock(&app).active, Some(1));
    press_key(&mut app, Key::Named(Named::PageDown), ctrl, true);
    press_key(&mut app, Key::Character("W".into()), ctrl | Modifiers::SHIFT, true);
    assert_eq!(dock_tabs(&app, id), ["web-new-a", "> web-new-a"]);
    assert!(!dock(&app).active_tab().unwrap().is_shell(), "the shell went, the log stays");

    // A press in the dock gives it the keyboard; a press on the page
    // takes it back.
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    select_row(&runtime, &mut app, id, 0);
    assert!(!focused(&app));
    drive(&mut app, |ui| ui.click("listening on :8080").map(drop));
    assert!(focused(&app) && !app.shows_ring(crate::keys::DOCK), "by the pointer: no ring");
    let _ = app.update(Message::CloseDetail(id));

    // Collapsed, the dock is its strip; a press on a tab opens it again.
    drive(&mut app, |ui| ui.click(selector::id(COLLAPSE_ID)).map(drop));
    assert_eq!(dock(&app).mode, Mode::Collapsed);
    hides(&app, &["listening on :8080", "Search the log"]);
    assert!(has(&app, tab_id(&tab_key(1))) && !has(&app, HANDLE_ID));
    drive(&mut app, |ui| ui.click(selector::id(tab_id(&tab_key(1)))).map(drop));
    assert_eq!(dock(&app).mode, Mode::Open);
    shows(&app, &["listening on :8080"]);
    // Maximised, it takes the page's place; the same button restores it.
    shows(&app, &["Filter this list"]);
    drive(&mut app, |ui| ui.click(selector::id(MAXIMISE_ID)).map(drop));
    assert_eq!(dock(&app).mode, Mode::Maximised);
    hides(&app, &["Filter this list"]);
    shows(&app, &["listening on :8080"]);
    drive(&mut app, |ui| ui.click(selector::id(MAXIMISE_ID)).map(drop));
    assert_eq!(dock(&app).mode, Mode::Open);
    shows(&app, &["Filter this list", "listening on :8080"]);

    // Ctrl+W closes the tab in front; the last one takes the dock with it.
    press_key(&mut app, Key::Character("w".into()), ctrl, false);
    assert!(dock(&app).is_empty() && !focused(&app));
    assert!(!has(&app, HANDLE_ID) && !has(&app, COLLAPSE_ID));
    hides(&app, &["listening on :8080"]);
    // With no tab the key does nothing.
    press_key(&mut app, Key::Character("w".into()), ctrl, false);

    // The close button of a tab closes that tab, in front or not.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let _ = app.update(Message::Browse(id, Action::Context(position)));
    run(&mut app, Command::Logs);
    let _ = app.update(Message::Browse(id, Action::Context(position)));
    run(&mut app, Command::Shell);
    let (log, shell) = (dock(&app).tabs[0].id, dock(&app).tabs[1].id);
    drive(&mut app, |ui| ui.click(selector::id(tab_close_id(&tab_key(log)))).map(drop));
    assert_eq!((dock(&app).tabs.len(), dock(&app).active), (1, Some(shell)));
    let _ = app.update(Message::Dock(id, Event::Close(shell)));
    assert!(dock(&app).is_empty());
}

/// The top edge of the dock resizes it between its minimum and what
/// leaves the page its own; the height is the same in every cluster.
#[test]
fn the_dock_is_resized_by_its_top_edge_within_its_limits() {
    use crate::dock::Event;
    use plancia_ui::dock::{self, HANDLE_ID};
    use plancia_ui::space::{DOCK_HEIGHT, DOCK_MIN_HEIGHT, DOCK_PAGE_MIN, TAB_HEIGHT};
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let alpha = open(&mut app, "alpha");
    let source =
        |pod: &str| crate::browser::logs::Source { pod: ObjKey::new(Some("shop"), pod), container: "main".into() };
    app.tabs[0].dock.open_logs("web-a".into(), vec![source("web-a")]);
    let edge = |app: &mut App, event| {
        let _ = app.update(Message::Dock(alpha, Event::Edge(event)));
    };
    // Where the edge is on screen: the window is 800 px tall.
    let top = |app: &App| simulator(app).find(selector::id(HANDLE_ID)).expect("the edge").bounds().y;
    assert_eq!(app.dock.height(), DOCK_HEIGHT);
    assert_eq!(top(&app), 800.0 - DOCK_HEIGHT);
    // The strip is under the edge and the log under the strip.
    let strip = simulator(&app).find(selector::id(plancia_ui::widget::tab_id(&crate::dock_view::tab_key(1)))).unwrap();
    assert!(strip.bounds().y >= top(&app) && strip.bounds().y < top(&app) + TAB_HEIGHT);

    // Dragging up makes it taller; the first move only says where the
    // pointer is.
    for event in [dock::Event::Grab, dock::Event::Drag(500.0), dock::Event::Drag(400.0)] {
        edge(&mut app, event);
    }
    assert!(app.dock.is_dragging());
    assert_eq!(app.dock.height(), DOCK_HEIGHT + 100.0);
    assert_eq!(top(&app), 800.0 - DOCK_HEIGHT - 100.0);
    // The page above keeps a usable height, however far the pointer goes.
    edge(&mut app, dock::Event::Drag(-2000.0));
    let room = app.dock_room();
    assert_eq!(app.dock.height(), room - DOCK_PAGE_MIN);
    assert_eq!(top(&app), 800.0 - room + DOCK_PAGE_MIN);
    // And the dock keeps its own.
    edge(&mut app, dock::Event::Drag(5000.0));
    assert_eq!(app.dock.height(), DOCK_MIN_HEIGHT);
    assert_eq!(top(&app), 800.0 - DOCK_MIN_HEIGHT);
    edge(&mut app, dock::Event::Drop);
    assert!(!app.dock.is_dragging());
    // A move without a grab does nothing.
    edge(&mut app, dock::Event::Drag(300.0));
    assert_eq!(app.dock.height(), DOCK_MIN_HEIGHT);

    // Every cluster keeps its own tabs; the height is shared.
    let beta = open(&mut app, "beta");
    assert!(!has(&app, HANDLE_ID), "beta has no tab, so no dock");
    hides(&app, &["web-a"]);
    app.tabs[1].dock.open_shell("beta", "db-0".into(), ObjKey::new(Some("shop"), "db-0"), "main".into());
    assert_eq!(dock_tabs(&app, beta), ["db-0", "> db-0"]);
    shows(&app, &["db-0"]);
    hides(&app, &["web-a"]);
    assert_eq!(top(&app), 800.0 - DOCK_MIN_HEIGHT);
    let _ = app.update(Message::SelectTab(alpha));
    assert_eq!(dock_tabs(&app, alpha), ["web-a", "> web-a"]);
    shows(&app, &["web-a"]);
    hides(&app, &["db-0"]);
    // Closing a cluster closes its dock with it.
    let _ = app.update(Message::CloseTab(beta));
    assert_eq!(app.tabs.len(), 1);

    // A double click on the edge goes back to the usual height.
    edge(&mut app, dock::Event::Reset);
    assert_eq!(app.dock.height(), DOCK_HEIGHT);
    assert_eq!(top(&app), 800.0 - DOCK_HEIGHT);
}

/// The text of a log is selected by dragging over it and copied with
/// Ctrl+C; the selection stays on its lines while the log goes on.
#[test]
fn text_of_a_log_is_selected_with_the_pointer_and_copied_with_the_keys() {
    use crate::browser::logs::Item;
    use iced::keyboard::{Key, Modifiers};
    use iced::{Event, Point, mouse};
    let mut app = app_with(&["first.yaml"]);
    let id = open(&mut app, "alpha");
    let source = crate::browser::logs::Source { pod: ObjKey::new(Some("shop"), "web-a"), container: "main".into() };
    app.tabs[0].dock.open_logs("web-a".into(), vec![source]);
    let lines = |range: std::ops::Range<usize>| -> Vec<Item> {
        range
            .map(|n| Item::Line(0, plancia_core::LogLine { time: String::new(), text: format!("request {n} served") }))
            .collect()
    };
    let feed = |app: &mut App, items: Vec<Item>| {
        let _ = app.update(Message::LogItems(id, app.connection(id), 1, 0, items));
    };
    feed(&mut app, lines(0..8));
    // What the pointer does, as the window reports it.
    let pointer = |app: &mut App, at: Point, events: Vec<Event>| {
        let mut ui = simulator(app);
        ui.point_at(at);
        let _ = ui.simulate(events);
        let messages: Vec<Message> = ui.into_messages().collect();
        for message in messages {
            let _ = app.update(message);
        }
    };
    // Where a character of a line is on screen: 7.2 px each.
    let place = |app: &App, text: &str, column: usize| {
        let row = simulator(app).find(text).expect("the line").bounds();
        Point::new(row.x + 7.2 * column as f32 + 1.0, row.center_y())
    };
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    let selected = |app: &App| front_log(app, id).selected_text();

    // Press in the third line, drag into the fifth, let go.
    let from = place(&app, "request 2 served", 8);
    pointer(&mut app, from, vec![press.clone()]);
    assert!(front_log(&app, id).dragging && app.shell.focus.is_current(crate::keys::DOCK));
    let to = place(&app, "request 4 served", 9);
    pointer(&mut app, to, vec![Event::Mouse(mouse::Event::CursorMoved { position: to })]);
    assert_eq!(selected(&app).as_deref(), Some("2 served\nrequest 3 served\nrequest 4"));
    // Lines that arrive while the button is down leave it alone.
    feed(&mut app, lines(8..12));
    pointer(&mut app, to, vec![release.clone()]);
    assert!(!front_log(&app, id).dragging);
    assert_eq!(selected(&app).as_deref(), Some("2 served\nrequest 3 served\nrequest 4"));
    // With the button up, a move does not change it.
    let elsewhere = place(&app, "request 6 served", 3);
    pointer(&mut app, elsewhere, vec![Event::Mouse(mouse::Event::CursorMoved { position: elsewhere })]);
    assert_eq!(selected(&app).as_deref(), Some("2 served\nrequest 3 served\nrequest 4"));

    // Ctrl+C copies it (the toast says so); the log goes on and still follows.
    assert!(app.tabs[0].browser.toasts.is_empty());
    press_key(&mut app, Key::Character("c".into()), Modifiers::CTRL, false);
    assert!(!app.tabs[0].browser.toasts.is_empty());
    feed(&mut app, lines(12..600));
    assert_eq!(selected(&app).as_deref(), Some("2 served\nrequest 3 served\nrequest 4"));
    assert!(front_log(&app, id).follow);
    // A click that goes nowhere takes the selection away.
    let click = place(&app, "request 1 served", 2);
    pointer(&mut app, click, vec![press.clone(), release.clone()]);
    assert_eq!((selected(&app), front_log(&app, id).dragging), (None, false));
    // A drag that goes past the right edge of the log asks it to scroll
    // that way, faster the further out, and goes on reaching: here to the
    // end of the short line beside the pointer. Letting go ends it.
    pointer(&mut app, click, vec![press.clone()]);
    let out = Point::new(1290.0, click.y);
    pointer(&mut app, out, vec![Event::Mouse(mouse::Event::CursorMoved { position: out })]);
    let logs = front_log(&app, id);
    assert!(logs.scrolling.0 > 1 && logs.scrolling.1 == 0, "{:?}", logs.scrolling);
    assert!(logs.auto_scroll().is_some_and(|(across, down)| across > 0.0 && down == 0.0));
    assert_eq!(selected(&app).as_deref(), Some("quest 1 served"));
    let under = Point::new(click.x, 900.0);
    pointer(&mut app, under, vec![Event::Mouse(mouse::Event::CursorMoved { position: under })]);
    assert!(front_log(&app, id).scrolling.1 > 0);
    assert!(selected(&app).is_some_and(|text| text.lines().count() > 3));
    pointer(&mut app, under, vec![release.clone()]);
    let logs = front_log(&app, id);
    assert_eq!((logs.dragging, logs.scrolling, logs.auto_scroll()), (false, (0, 0), None));
    pointer(&mut app, click, vec![press.clone(), release.clone()]);
    // A double click takes a word; Ctrl+A everything that shows.
    pointer(&mut app, click, vec![press.clone(), release.clone(), press.clone(), release.clone()]);
    assert_eq!(selected(&app).as_deref(), Some("request"));
    press_key(&mut app, Key::Character("a".into()), Modifiers::CTRL, false);
    assert_eq!(selected(&app).map(|text| text.lines().count()), Some(600));
    // While a field has the keyboard the keys are the field's.
    press_key(&mut app, Key::Character("a".into()), Modifiers::CTRL, true);
    let wrapped = crate::dock::Event::Logs(1, crate::browser::logs::Event::Wrap(true));
    let _ = app.update(Message::Dock(id, wrapped));
    assert_eq!(selected(&app).map(|text| text.lines().count()), Some(600), "wrapping keeps the selection");
}

/// A log at its cap of 10,000 lines takes lines in, with text selected,
/// and draws again without getting slow: only the lines in view are built.
#[test]
fn a_full_log_takes_lines_in_and_draws_quickly() {
    use crate::browser::logs::{Event, Item, MAX_LINES};
    use plancia_ui::log::{Pick, PickKind};
    let mut app = app_with(&["first.yaml"]);
    let id = open(&mut app, "alpha");
    let source = crate::browser::logs::Source { pod: ObjKey::new(Some("shop"), "web-a"), container: "main".into() };
    app.tabs[0].dock.open_logs("web-a".into(), vec![source]);
    let mut next = 0;
    let mut batch = |count: usize| -> Vec<Item> {
        let lines = (next..next + count).map(|n| {
            let text = format!("level=info msg=\"request {n} served\" path=/api/v1/items/{n} status=200 took=12ms");
            Item::Line(0, plancia_core::LogLine { time: "2026-12-01T10:00:00.000Z".into(), text })
        });
        next += count;
        lines.collect()
    };
    // What a draw of the window costs with thirty lines in the log, most
    // of it setting the test's own renderer up: the measure to compare with.
    let _ = app.update(Message::LogItems(id, app.connection(id), 1, 0, batch(30)));
    let draw = |app: &App| {
        let started = Instant::now();
        let mut ui = simulator(app);
        let _ = ui.find("no such text");
        started.elapsed()
    };
    let rounds = 60;
    let short: Duration = (0..rounds).map(|_| draw(&app)).sum::<Duration>() / rounds;

    let _ = app.update(Message::LogItems(id, app.connection(id), 1, 0, batch(MAX_LINES - 30)));
    let pick =
        |line, offset, kind| Message::Dock(id, crate::dock::Event::Logs(1, Event::Pick(Pick { line, offset, kind })));
    let _ = app.update(pick(9_000, 3, PickKind::Press));
    let _ = app.update(pick(9_400, 20, PickKind::Extend));
    let _ = app.update(Message::Dock(id, crate::dock::Event::Logs(1, Event::Release)));

    // Sixty bursts of 512 lines, each followed by a draw of the window.
    let (mut taking, mut drawing) = (Duration::ZERO, Duration::ZERO);
    for _ in 0..rounds {
        let items = batch(512);
        let started = Instant::now();
        let _ = app.update(Message::LogItems(id, app.connection(id), 1, 0, items));
        taking += started.elapsed();
        drawing += draw(&app);
    }
    let logs = front_log(&app, id);
    // By now the selected lines are among those that went, and it with them.
    assert!(logs.total() <= MAX_LINES && logs.selection.is_none());
    let (take, full) = (taking / rounds, drawing / rounds);
    println!("full log: {take:?} to take 512 lines in; a draw takes {full:?}, against {short:?} with 30 lines");
    // Generous bounds for an unoptimised build on a busy machine: a frame
    // is 16 ms and the app gets at most one burst of lines per frame; a
    // full log draws like a short one, give or take.
    assert!(take < Duration::from_millis(20), "taking lines in took {take:?}");
    assert!(full < short * 2 + Duration::from_millis(20), "a draw took {full:?}, {short:?} with 30 lines");
}

/// The height the dock was dragged to is written to the settings when the
/// drag ends, and the next start opens the dock at it.
#[test]
fn the_dock_height_survives_a_restart() {
    use crate::dock::Event;
    use plancia_ui::dock::{self, HANDLE_ID};
    use plancia_ui::space::{DOCK_HEIGHT, DOCK_MIN_HEIGHT, DOCK_PAGE_MIN};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let source = || crate::browser::logs::Source { pod: ObjKey::new(Some("shop"), "web-a"), container: "main".into() };
    let start = |settings: Settings| {
        let (mut app, _task) = App::with_settings(None, settings, Some(path.clone()), None);
        let paths = [fixture("first.yaml")];
        let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&paths)));
        let id = open(&mut app, "alpha");
        app.tabs[0].dock.open_logs("web-a".into(), vec![source()]);
        (app, id)
    };
    let top = |app: &App| simulator(app).find(selector::id(HANDLE_ID)).expect("the edge").bounds().y;
    // What the app's runtime does with the task of a change: write the file.
    let save = |app: &App| app.settings.save(&path).unwrap();

    let (mut app, id) = start(Settings::default());
    assert_eq!((app.dock.height(), app.settings.dock_height), (DOCK_HEIGHT, 280));
    // While the edge is dragged nothing is kept; the drop keeps the height.
    for event in [dock::Event::Grab, dock::Event::Drag(500.0), dock::Event::Drag(380.0)] {
        let _ = app.update(Message::Dock(id, Event::Edge(event)));
    }
    assert_eq!((app.dock.height(), app.settings.dock_height), (400.0, 280));
    let _ = app.update(Message::Dock(id, Event::Edge(dock::Event::Drop)));
    assert_eq!(app.settings.dock_height, 400);
    save(&app);
    assert!(std::fs::read_to_string(&path).unwrap().contains("dock-height = 400"));

    // The next start opens the dock at that height.
    let (mut app, id) = start(Settings::load(&path).settings);
    assert_eq!(app.dock.height(), 400.0);
    assert_eq!(top(&app), 800.0 - 400.0);
    // The keys and a double click on the edge are kept too.
    let _ = app.update(Message::Dock(id, Event::Edge(dock::Event::Step(16.0))));
    assert_eq!(app.settings.dock_height, 416);
    let _ = app.update(Message::Dock(id, Event::Edge(dock::Event::Reset)));
    assert_eq!(app.settings.dock_height, 280);

    // A height from a file that no window fits, or that is too low, is
    // brought within the bounds: the page keeps its minimum, the dock its own.
    let (app, _) = start(Settings { dock_height: 5000, ..Settings::default() });
    assert_eq!(top(&app), 800.0 - (app.dock_room() - DOCK_PAGE_MIN));
    let (app, _) = start(Settings { dock_height: 10, ..Settings::default() });
    assert_eq!(app.dock.height(), DOCK_MIN_HEIGHT);
    assert_eq!(top(&app), 800.0 - DOCK_MIN_HEIGHT);
}

/// A pod's declared ports can be forwarded; the forwards that are open
/// show on the pod and above every list of the cluster, and can be stopped.
#[test]
fn ports_of_a_pod_are_forwarded_listed_and_stopped() {
    use crate::forwards::Event;
    use plancia_core::forward::Target;
    let runtime = Runtime::new().unwrap();
    let mut pod = sample_pod(0);
    pod["metadata"]["name"] = json!("web-0");
    let server = runtime
        .block_on(FakeApiServer::start(Behaviour::with_namespaces(&[("shop", "Active")]).with_object("pods", pod)));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    select_row(&runtime, &mut app, id, 0);
    // The ports come with the whole pod; the list keeps it slim.
    let ports = app.tab(id).unwrap().browser.detail.as_ref().unwrap().ports.clone();
    assert_eq!(ports, [("web".to_string(), "http".to_string(), 8080, "TCP".to_string())]);
    shows(&app, &["Ports", "8080/TCP http (web)", "Forward"]);
    let section = app.tab(id).unwrap().section;
    let effect = app.tabs[0].browser.act(section, Action::Forward(8080), Vec::new(), 0);
    let target = Target::pod("shop", "web-0");
    assert_eq!(effect, Effect::Forward(target.clone(), 8080, "http".to_string()));

    // The button starts it; while the port is being taken it says so.
    let _ = app.update(Message::Browse(id, Action::Forward(8080)));
    assert_eq!(app.tab(id).unwrap().forwards.entries[0].state, crate::forwards::State::Starting);
    // The forward is up: it shows where to connect, on the pod and above
    // the list, with a way to open it, to stop it and to save it.
    let forward = plancia_core::Forward::idle(target, 8080, 41234);
    let _ = app.update(Message::Forwards(id, Event::Started(0, 1, Ok(forward))));
    shows(
        &app,
        &[
            "Forwarding localhost:41234 to web-0:8080",
            "Forwarding",
            "localhost:41234 \u{2192} web-0:8080",
            "localhost:41234",
            "Save",
        ],
    );
    // The same port is not forwarded twice.
    let _ = app.update(Message::Browse(id, Action::Forward(8080)));
    assert_eq!(app.tab(id).unwrap().forwards.entries.len(), 1);
    let _ = app.update(Message::CloseDetail(id));
    let _ = app.update(Message::Forwards(id, Event::Stop(0)));
    assert!(app.tab(id).unwrap().forwards.entries.is_empty());
    shows(&app, &["Stopped forwarding localhost:41234"]);
    hides(&app, &["localhost:41234 \u{2192} web-0:8080"]);
    // One that cannot start says why.
    select_row(&runtime, &mut app, id, 0);
    let _ = app.update(Message::Browse(id, Action::Forward(8080)));
    let refused = SessionError::Forbidden { action: "forward a port to shop/web-0".into(), message: String::new() };
    let _ = app.update(Message::Forwards(id, Event::Started(1, 1, Err(refused.to_string()))));
    shows_notice(&app, "Not allowed to forward a port to shop/web-0 (403 Forbidden)");
    shows(&app, &["Failed"]);
}

// ---------------------------------------------------------------------
// M4: the cluster page.
// ---------------------------------------------------------------------

/// Do what the app's timer does: read metrics-server and the readiness
/// checks, and deliver what they said.
fn poll(runtime: &Runtime, app: &mut App, id: TabId) {
    let session = app.tab(id).unwrap().session.clone().unwrap();
    let reading = crate::overview::Reading {
        metrics: runtime.block_on(session.metrics()).map_err(|err| err.to_string()),
        ready: runtime.block_on(session.ready_checks()).map_err(|err| err.to_string()),
    };
    let _ = app.update(Message::Polled(id, app.connection(id), reading));
}

/// The shop with a node that says what it can hold and pods that say what
/// they ask for, and metrics-server reporting what they use.
fn measured_shop() -> Behaviour {
    let mut shop = shop_cluster();
    for (plural, object) in &mut shop.objects {
        match plural.as_str() {
            "nodes" => object["status"]["allocatable"] = json!({"cpu": "4", "memory": "8Gi", "pods": "110"}),
            "pods" => {
                object["spec"]["containers"][0]["resources"] =
                    json!({"requests": {"cpu": "500m", "memory": "1Gi"}, "limits": {"cpu": "1", "memory": "2Gi"}});
            }
            _ => {}
        }
    }
    let usage = |name: &str, cpu: &str, memory: &str| {
        json!({"metadata": {"name": name, "namespace": "shop"},
            "containers": [{"name": "main", "usage": {"cpu": cpu, "memory": memory}}]})
    };
    shop.with_metrics("nodes", json!({"metadata": {"name": "node-00"}, "usage": {"cpu": "1200m", "memory": "3Gi"}}))
        .with_metrics("pods", usage("web-new-a", "300m", "512Mi"))
        .with_metrics("pods", usage("web-new-b", "700m", "1900Mi"))
}

/// A node's name that is longer than its column on the cluster page is cut
/// with an ellipsis, so it stays off the gauges beside it.
#[test]
fn the_cluster_page_cuts_a_long_node_name_to_its_column() {
    let long = "gke-production-europe-west1-default-pool-4f8a1c2e-x7kq";
    let runtime = Runtime::new().unwrap();
    let cluster = small_cluster().with_object(
        "nodes",
        json!({"metadata": {"name": long}, "status": {
            "conditions": [{"type": "Ready", "status": "True"}], "nodeInfo": {"kubeletVersion": "v1.34.1"}}}),
    );
    let server = runtime.block_on(FakeApiServer::start(cluster));
    let (mut app, id) = connected(&runtime, &server);
    pump(&runtime, &mut app, id, "the nodes", |app| {
        app.tabs[0].overview.as_ref().is_some_and(|overview| overview.is_live("Node") && overview.nodes.len() == 2)
    });
    let (shown, cut) = plancia_ui::measure::fit(long, plancia_ui::typography::UI, font::UI_MEDIUM, 180.0);
    assert!(cut && shown.ends_with('\u{2026}'));
    shows(&app, &["Nodes (2)", "node-00", &shown]);
    assert!(simulator(&app).find(long).is_err(), "the whole name is in the tooltip only");
}

/// The M4 exit test without a cluster: the page says whether the cluster
/// is healthy, how full it is, what is wrong and who uses the most.
#[test]
fn the_cluster_page_shows_health_capacity_problems_and_consumers() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(measured_shop()));
    let (mut app, id) = connected(&runtime, &server);
    // The page is the first thing a cluster shows; it watches while it does.
    assert_eq!(app.tab(id).unwrap().section, Section::Cluster);
    fn overview(app: &App) -> &crate::overview::Overview {
        app.tabs[0].overview.as_ref().expect("the cluster page watches")
    }
    pump(&runtime, &mut app, id, "the nodes and pods", |app| {
        ["Node", "Pod", "Deployment", "ReplicaSet", "Event"].iter().all(|kind| overview(app).is_live(kind))
    });
    poll(&runtime, &mut app, id);
    picture(&app, "overview");

    // Health: the API server's checks, the nodes, the pods, the workloads.
    shows(&app, &["Health", "API server", "Ready", "1 ready", "1 running, 1 failing", "1 of 2 ready"]);
    // Capacity: usage of what can be allocated, with requests and limits.
    let cluster = &overview(&app).cluster;
    assert_eq!((cluster.allocatable.cpu, cluster.requests.cpu, cluster.limits.cpu), (4000, 1000, 2000));
    assert_eq!(cluster.usage.map(|usage| usage.cpu), Some(1200));
    assert_eq!((cluster.pods, cluster.pod_limit), (2, 110), "the pod that finished holds nothing");
    shows(&app, &["Capacity", "1.2 of 4 cores", "3 Gi of 8 Gi", "2 of 110", "Usage from metrics-server"]);
    shows(&app, &["Nodes (1)", "node-00"]);

    // Problems, the OOM kill first, with the container's limit and usage.
    let troubles: Vec<(plancia_core::status::Trouble, &str)> =
        overview(&app).problems.iter().map(|problem| (problem.trouble, problem.key.name.as_str())).collect();
    use plancia_core::status::Trouble;
    assert_eq!(
        troubles,
        [(Trouble::OomKilled, "web-new-b"), (Trouble::CrashLoop, "web-new-b"), (Trouble::BelowDesired, "web")]
    );
    shows(&app, &["Problems (3)", "OOM-killed (1)", "main: limit 2 Gi, now 1.9 Gi, 7 restarts", "Crash-looping (1)"]);
    shows(&app, &["Below desired replicas (1)", "1 of 2 ready"]);

    // Top consumers: pods, the workload they belong to, the namespace.
    let names = |app: &App, list: usize| -> Vec<String> {
        overview(app).top[list].iter().map(|c| format!("{} {}", c.kind, c.key.name)).collect()
    };
    assert_eq!(names(&app, 0), ["Pod web-new-b", "Pod web-new-a"]);
    assert_eq!(names(&app, 1), ["Deployment web"]);
    assert_eq!(names(&app, 2), ["Namespace shop"]);
    shows(&app, &["Top consumers", "700m", "1", "Workloads", "Namespaces"]);
    let _ = app.update(Message::RankByMemory(id, true));
    shows(&app, &["1.9 Gi", "2.4 Gi"]);

    // A second reading makes a history; the page says how long it spans.
    app.now += 15;
    poll(&runtime, &mut app, id);
    assert_eq!(overview(&app).history.len(), 2);

    // The page follows the cluster: the pod heals and the problems go.
    let mut healed = server_pod("web-new-b");
    healed["status"] = json!({"phase": "Running", "containerStatuses": [
        {"name": "main", "ready": true, "restartCount": 7, "state": {"running": {}}}]});
    server.apply("pods", healed);
    pump(&runtime, &mut app, id, "the healed pod", |app| overview(app).pods.error == 0);
    assert_eq!(overview(&app).problems.len(), 1, "the Deployment still reports one ready of two");
    shows(&app, &["2 running"]);

    // A problem opens its object: the list of its kind, filtered to it.
    let _ = app.update(Message::Reveal(id, "apps".into(), "Deployment".into(), ObjKey::new(Some("shop"), "web")));
    pump_live(&runtime, &mut app, id);
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    assert_eq!((list(&app, id).kind.kind.as_str(), names_of_rows(&app, id)), ("Deployment", vec!["web".to_string()]));
    // Leaving the page lets its watches go.
    assert!(app.tab(id).unwrap().overview.is_none());
}

/// The pod honeycomb: every pod of the cluster a cell on the cluster
/// page, following the namespaces chosen; a cell opens its pod in the side
/// panel; and a node's side panel shows the pods on the node.
#[test]
fn the_pod_honeycomb_shows_the_pods_and_opens_them() {
    use plancia_ui::honeycomb::Event as Cell;
    let runtime = Runtime::new().unwrap();
    let extra = json!({"metadata": {"name": "lonely", "namespace": "other", "uid": "pod-lonely"},
        "spec": {"nodeName": "node-01", "containers": [{"name": "main", "image": "web:1"}]},
        "status": {"phase": "Pending"}});
    let server = runtime.block_on(FakeApiServer::start(shop_cluster().with_object("pods", extra)));
    let (mut app, id) = connected(&runtime, &server);
    fn comb(app: &App) -> &crate::pods::PodComb {
        &app.tabs[0].overview.as_ref().expect("the cluster page watches").comb
    }
    pump(&runtime, &mut app, id, "the pods", |app| {
        let overview = app.tabs[0].overview.as_ref().unwrap();
        overview.is_live("Node") && overview.is_live("Pod") && overview.is_live("ReplicaSet")
    });
    // By namespace, then by workload: the OOM-killed pod is the solid cell.
    let cells = |app: &App| -> Vec<(String, bool)> {
        comb(app).comb.marks().iter().map(|mark| (mark.name.clone(), mark.solid)).collect()
    };
    let named = |names: &[(&str, bool)]| -> Vec<(String, bool)> {
        names.iter().map(|(name, solid)| (name.to_string(), *solid)).collect()
    };
    assert_eq!(
        cells(&app),
        named(&[("lonely", false), ("backup-1-x", false), ("web-new-a", false), ("web-new-b", true)])
    );
    shows(&app, &["Pods", "4 in 2 namespaces", "1 OOM"]);
    picture(&app, "honeycomb-overview");
    // It is a part of the window the keyboard can go to.
    assert!(app.shell.focus.order().contains(&crate::keys::POD_COMB));

    // The caption and the cells follow the namespaces chosen.
    choose(&mut app, id, &["shop"]);
    assert_eq!(cells(&app), named(&[("backup-1-x", false), ("web-new-a", false), ("web-new-b", true)]));
    shows(&app, &["3 in 1 namespace"]);
    choose(&mut app, id, &[]);
    shows(&app, &["4 in 2 namespaces"]);

    // The keyboard moves between the cells, and shows where it is.
    let _ = app.update(Message::Comb(id, Cell::Move(3)));
    assert!(app.shell.focus.shows_ring(crate::keys::POD_COMB));
    assert_eq!(comb(&app).state.current, Some(3));
    // The pointer on a cell does not close an open menu.
    let _ = app.update(Message::Menu(Some(0)));
    let _ = app.update(Message::Comb(id, Cell::Hover(None)));
    assert_eq!(app.menu, Some(0));
    let _ = app.update(Message::Menu(None));

    // Enter on a cell opens its pod: the list of pods, filtered to it,
    // with the side panel on it.
    let _ = app.update(Message::Comb(id, Cell::Open(3)));
    pump_live(&runtime, &mut app, id);
    read_detail(&runtime, &mut app, id);
    let browser = &app.tab(id).unwrap().browser;
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    assert_eq!((list(&app, id).kind.kind.as_str(), names_of_rows(&app, id)), ("Pod", vec!["web-new-b".to_string()]));
    assert!(browser.panel_open);
    assert_eq!(browser.detail.as_ref().map(|detail| detail.key.clone()), Some(ObjKey::new(Some("shop"), "web-new-b")));

    // A node's side panel has the pods on the node, of the namespaces chosen.
    let _ = app.update(Message::CloseDetail(id));
    let _ = app.update(Message::SetFilter(id, String::new()));
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    pump(&runtime, &mut app, id, "the pods of the nodes", |app| {
        list(app, id).pods_of_row(&ObjKey::new(None, "node-00")).len() == 3
    });
    select_row(&runtime, &mut app, id, 0);
    let on_node = |app: &App| -> Vec<String> {
        let pods = app.tabs[0].browser.detail.as_ref().and_then(|detail| detail.pods.as_ref()).expect("a comb");
        pods.comb.marks().iter().map(|mark| mark.name.clone()).collect()
    };
    assert_eq!(on_node(&app), ["backup-1-x", "web-new-a", "web-new-b"]);
    shows(&app, &["Pods", "3 in 1 namespace", "1 OOM"]);
    picture(&app, "honeycomb-node");
    assert!(app.shell.focus.order().contains(&crate::keys::POD_COMB));
    // The comb follows the cluster: the pod heals, and nothing is solid.
    let mut healed = server_pod("web-new-b");
    healed["status"] = json!({"phase": "Running", "containerStatuses": [
        {"name": "main", "ready": true, "restartCount": 7, "state": {"running": {}}}]});
    server.apply("pods", healed);
    pump(&runtime, &mut app, id, "the healed pod", |app| {
        let pods = app.tabs[0].browser.detail.as_ref().and_then(|detail| detail.pods.as_ref()).unwrap();
        pods.comb.solid() == 0
    });
    hides(&app, &["1 OOM"]);
    // A press on a cell goes to that pod.
    let _ = app.update(Message::Comb(id, Cell::Press(1)));
    pump_live(&runtime, &mut app, id);
    let detail = app.tab(id).unwrap().browser.detail.as_ref().expect("the pod in the side panel");
    assert_eq!((detail.kind.kind.as_str(), detail.key.name.as_str()), ("Pod", "web-new-a"));
    assert!(detail.pods.is_none(), "a pod has no honeycomb");
}

fn names_of_rows(app: &App, id: TabId) -> Vec<String> {
    names(app, id, 10)
}

/// Without metrics-server the page still shows capacity and requests, and
/// says that usage is not known; a failing readiness check is named.
#[test]
fn the_cluster_page_degrades_without_metrics_and_names_failing_checks() {
    let runtime = Runtime::new().unwrap();
    let mut behaviour = measured_shop();
    behaviour.metrics = None;
    behaviour.failing_checks = vec!["etcd-readiness".to_string()];
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    fn overview(app: &App) -> &crate::overview::Overview {
        app.tabs[0].overview.as_ref().expect("the cluster page watches")
    }
    pump(&runtime, &mut app, id, "the nodes and pods", |app| {
        overview(app).is_live("Node") && overview(app).is_live("Pod")
    });
    shows(&app, &["Reading usage...", "Checking"]);
    poll(&runtime, &mut app, id);
    assert!(overview(&app).usage().is_none() && overview(&app).cluster.usage.is_none());
    assert_eq!(overview(&app).cluster.requests.cpu, 1000);
    shows(&app, &["Usage is not available: no answer from metrics-server", "4 cores, usage unknown"]);
    shows(&app, &["Who uses the most is known only with metrics-server, which did not answer."]);
    shows(&app, &["1 checks fail", "Readiness checks that fail: etcd-readiness."]);
    // The OOM kill is still found, without what the container uses now.
    shows(&app, &["main: limit 2 Gi, 7 restarts"]);
    assert!(overview(&app).history.is_empty());
}

// ---------------------------------------------------------------------
// M5: Helm.
// ---------------------------------------------------------------------

/// The Secret Helm keeps a revision of a release in.
fn release_secret(namespace: &str, name: &str, revision: i64, status: &str, replicas: i64) -> serde_json::Value {
    let manifest = format!(
        "---\n# Source: nginx/templates/service.yaml\napiVersion: v1\nkind: Service\nmetadata:\n  name: {name}\n---\n\
         apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: {name}\nspec:\n  replicas: {replicas}\n"
    );
    let release = json!({
        "name": name, "namespace": namespace, "version": revision,
        "info": {"status": status, "description": if revision == 1 { "Install complete" } else { "Upgrade complete" },
            "notes": "Visit the shop.", "last_deployed": format!("2026-12-{:02}T10:00:00Z", revision)},
        "chart": {"metadata": {"name": "nginx", "version": format!("15.{revision}.0"), "appVersion": "1.27.0"},
            "values": {"replicaCount": 1, "image": {"pullPolicy": "IfNotPresent"}}},
        "config": {"replicaCount": replicas},
        "manifest": manifest,
    });
    json!({
        "metadata": {"name": format!("sh.helm.release.v1.{name}.v{revision}"), "namespace": namespace,
            "labels": {"owner": "helm", "name": name, "status": status, "version": revision.to_string()}},
        "type": "helm.sh/release.v1",
        "data": {"release": plancia_helm::encode(&release)},
    })
}

/// The M5 exit test, the part that needs no helm: releases are read from
/// their Secrets, with history, values, manifest, resources and the
/// difference between two revisions.
#[test]
fn helm_releases_are_read_inspected_and_compared_without_helm() {
    use crate::helm::{Ask, Effect as HelmEffect, Event, Tab};
    use plancia_helm::DiffLine;
    let runtime = Runtime::new().unwrap();
    let behaviour = shop_cluster()
        .with_object("secrets", release_secret("shop", "web", 1, "superseded", 2))
        .with_object("secrets", release_secret("shop", "web", 2, "deployed", 3))
        .with_object("secrets", release_secret("other", "db", 1, "failed", 1))
        .with_object(
            "secrets",
            json!({"metadata": {"name": "plain", "namespace": "shop"}, "type": "Opaque", "data": {}}),
        );
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    fn helm(app: &App) -> &crate::helm::Helm {
        app.tabs[0].helm.as_ref().expect("the Helm section watches")
    }
    let send = |app: &mut App, event| {
        let _ = app.update(Message::Helm(id, event));
    };

    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| helm(app).status == WatchStatus::Live);
    // One row per release: its newest revision. Only Helm's Secrets are asked for.
    let rows: Vec<(String, i64, String, String)> = (0..helm(&app).len())
        .map(|at| helm(&app).row(at).unwrap())
        .map(|row| (row.name.clone(), row.revision, row.status.clone(), row.chart_version.clone()))
        .collect();
    assert_eq!(
        rows,
        [("db".into(), 1, "failed".into(), "15.1.0".into()), ("web".into(), 2, "deployed".into(), "15.2.0".into())]
    );
    assert!(
        server
            .requests()
            .iter()
            .any(|request| request.contains("/secrets?") && request.contains("labelSelector=owner%3Dhelm"))
    );
    shows(&app, &["Releases", "db", "web", "nginx", "deployed", "failed"]);
    picture(&app, "helm");

    // The side panel: what the release is, and Helm's notes.
    send(&mut app, Event::Select(1));
    shows(&app, &["web", "Release", "nginx 15.2.0", "2 of 2 kept", "Upgrade complete", "Visit the shop."]);
    // The values the user supplied, or the ones the chart computes with.
    send(&mut app, Event::Show(Tab::Values));
    let values = |app: &App| helm(app).detail.as_ref().unwrap().values.source();
    assert_eq!(values(&app).trim(), "replicaCount: 3");
    send(&mut app, Event::Computed(true));
    assert!(values(&app).contains("pullPolicy: IfNotPresent") && values(&app).contains("replicaCount: 3"));
    send(&mut app, Event::Show(Tab::Manifest));
    assert!(helm(&app).detail.as_ref().unwrap().manifest.source().contains("kind: Deployment"));

    // History, and the difference between two revisions.
    send(&mut app, Event::Show(Tab::History));
    shows(&app, &["Revision 2", "Revision 1", "superseded", "Install complete", "Compare with the one shown"]);
    send(&mut app, Event::Compare(Some(1)));
    let (_, values_diff, manifest_diff) = helm(&app).detail.as_ref().unwrap().compared.clone().unwrap();
    assert_eq!(values_diff, [DiffLine::Removed("replicaCount: 2".into()), DiffLine::Added("replicaCount: 3".into())]);
    assert!(manifest_diff.contains(&DiffLine::Removed("  replicas: 2".into())));
    assert!(manifest_diff.contains(&DiffLine::Added("  replicas: 3".into())));
    shows(&app, &["Revision 1 to revision 2", "Supplied values", "replicaCount: 2", "replicaCount: 3"]);
    picture(&app, "helm-compare");
    // An older revision can be shown; the panel says it is not the current one.
    send(&mut app, Event::Revision(1));
    assert_eq!(helm(&app).detail.as_ref().unwrap().revision, 1);
    shows(&app, &["This is revision 1, not the current one."]);
    send(&mut app, Event::Show(Tab::Values));
    send(&mut app, Event::Computed(false));
    assert_eq!(values(&app).trim(), "replicaCount: 2");

    // Without the helm command nothing can be changed, and the page says so.
    app.tabs[0].helm.as_mut().unwrap().helm = None;
    shows(
        &app,
        &[
            "The helm command is not installed: releases can be read, not installed, rolled back, upgraded or uninstalled.",
        ],
    );
    send(&mut app, Event::Rollback(1));
    send(&mut app, Event::Confirm);
    assert!(!helm(&app).running, "nothing runs without helm");
    send(&mut app, Event::Cancel);

    // With it, a rollback asks first and shows the command it will run.
    app.tabs[0].helm.as_mut().unwrap().helm = Some("/usr/bin/helm".into());
    send(&mut app, Event::Rollback(1));
    let Some(Ask::Confirm { ask, .. }) = &helm(&app).ask else { panic!("a question") };
    assert_eq!(ask.title, "Roll back web to revision 1?");
    let kubeconfig = server.kubeconfig();
    let command =
        format!("helm rollback web 1 --namespace shop --kube-context fake --kubeconfig {}", kubeconfig.display());
    assert_eq!(ask.objects, [command]);
    shows(&app, &["Roll back web to revision 1?", "Helm deploys that revision again as a new one."]);
    let now = app.now;
    let namespaces = app.tabs[0].browser.namespaces.clone();
    let effect = app.tabs[0].helm.as_mut().unwrap().update(Event::Confirm, &namespaces, &kubeconfig, "fake", now);
    assert!(
        matches!(&effect, HelmEffect::Run(plancia_helm::cli::Action::Rollback(1), target, label) if target.name == "web" && label == "Roll back"),
        "{effect:?}"
    );
    assert!(helm(&app).running);
    send(&mut app, Event::Ran("Roll back".into(), Ok("Rollback was a success! Happy Helming!".into())));
    assert!(!helm(&app).running);
    shows(&app, &["Rollback was a success! Happy Helming!"]);
    send(&mut app, Event::Ran("Uninstall".into(), Err("Error: release: not found\nmore".into())));
    shows(&app, &["Uninstall failed: Error: release: not found"]);

    // Helm wrote a new revision: the row and the history follow.
    send(&mut app, Event::Revision(2));
    server.apply("secrets", release_secret("shop", "web", 2, "superseded", 3));
    server.apply("secrets", release_secret("shop", "web", 3, "deployed", 2));
    pump(&runtime, &mut app, id, "the new revision", |app| helm(app).row(1).is_some_and(|row| row.revision == 3));
    let detail = helm(&app).detail.as_ref().unwrap();
    assert_eq!((detail.revision, detail.history.len()), (3, 3), "the panel was on the newest and stays on it");

    // What the release installed: each object opens the list of its kind.
    send(&mut app, Event::Show(Tab::Resources));
    let resources: Vec<String> = helm(&app)
        .detail
        .as_ref()
        .unwrap()
        .resources
        .iter()
        .map(|object| format!("{} {}", object.kind, object.name))
        .collect();
    assert_eq!(resources, ["Service web", "Deployment web"]);
    // The namespaces chosen for the cluster limit the releases too.
    choose(&mut app, id, &["other"]);
    send(&mut app, Event::Filter(String::new()));
    assert_eq!((helm(&app).len(), helm(&app).total()), (1, 2));
    choose(&mut app, id, &[]);
    send(&mut app, Event::Filter("WEB".into()));
    assert_eq!(helm(&app).row(0).unwrap().name, "web");
    let _ = app.update(Message::Reveal(id, "apps".into(), "Deployment".into(), ObjKey::new(Some("shop"), "web")));
    pump_live(&runtime, &mut app, id);
    assert_eq!(names(&app, id, 5), ["web"]);
    assert!(app.tab(id).unwrap().helm.is_none(), "leaving the section lets its watch go");
}

// ---------------------------------------------------------------------
// M6: Argo CD.
// ---------------------------------------------------------------------

/// An Application as Argo CD's controller would leave it.
fn argo_app(name: &str, project: &str, sync: &str, health: &str, set: Option<&str>) -> serde_json::Value {
    let owners: Vec<serde_json::Value> = set
        .iter()
        .map(|set| json!({"apiVersion": "argoproj.io/v1alpha1", "kind": "ApplicationSet", "name": set, "uid": "set"}))
        .collect();
    json!({
        "metadata": {"name": name, "namespace": "argocd", "ownerReferences": owners},
        "spec": {"project": project,
            "source": {"repoURL": "https://git.example.test/apps.git", "path": name, "targetRevision": "main"},
            "destination": {"server": "https://kubernetes.default.svc", "namespace": "shop"}},
        "status": {
            "sync": {"status": sync, "revision": "0123456789abcdef0123456789abcdef01234567"},
            "health": {"status": health},
            "resources": [
                {"group": "apps", "kind": "Deployment", "namespace": "shop", "name": "web", "status": sync,
                 "health": {"status": health, "message": "waiting for rollout"}},
                {"kind": "ConfigMap", "namespace": "shop", "name": "settings", "status": "Synced"},
            ],
            "history": [
                {"id": 1, "revision": "1111111111111111111111111111111111111111", "deployedAt": "2026-12-01T10:00:00Z",
                 "source": {"repoURL": "https://git.example.test/apps.git", "path": name, "targetRevision": "main"}},
                {"id": 2, "revision": "2222222222222222222222222222222222222222", "deployedAt": "2026-12-10T10:00:00Z"},
            ],
        },
    })
}

/// The M6 exit test without Argo CD: an Application that is out of sync
/// is found, synced, and watched until it is healthy.
#[test]
fn argo_applications_are_found_synced_and_watched_to_healthy() {
    use crate::argo::{Ask, Event, Grouping, Line, Tab};
    let runtime = Runtime::new().unwrap();
    let behaviour = shop_cluster()
        .writable()
        .with_object("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", Some("tenants")))
        .with_object("applications", argo_app("billing", "retail", "Synced", "Healthy", Some("tenants")))
        .with_object("applications", argo_app("monitoring", "platform", "Synced", "Healthy", None));
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    fn argo(app: &App) -> &crate::argo::Argo {
        app.tabs[0].argo.as_ref().expect("the Argo CD section watches")
    }
    // Through the app, as a press does: the patch is sent and answered.
    let send = |runtime: &Runtime, app: &mut App, event: Event| {
        let task = app.update(Message::Argo(id, event));
        run_task(runtime, app, task);
    };
    let lines = |app: &App| -> Vec<String> {
        (0..argo(app).len())
            .map(|at| match argo(app).line(at).unwrap() {
                Line::Group { name, count, .. } => format!("{name} ({count})"),
                Line::App(index) => format!("  {}", argo(app).app(*index).unwrap().name),
            })
            .collect()
    };
    let held = || server.object("applications", Some("argocd"), "shop").unwrap();

    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| argo(app).status == WatchStatus::Live);
    // Grouped by project, by ApplicationSet, or not at all.
    assert_eq!(lines(&app), ["platform (1)", "  monitoring", "retail (2)", "  billing", "  shop"]);
    shows(&app, &["Applications", "retail (2)", "shop", "OutOfSync", "Degraded", "Healthy"]);
    picture(&app, "argo");
    send(&runtime, &mut app, Event::Group(Grouping::Set));
    assert_eq!(lines(&app), ["No ApplicationSet (1)", "  monitoring", "tenants (2)", "  billing", "  shop"]);
    send(&runtime, &mut app, Event::Toggle(2));
    assert_eq!(lines(&app), ["No ApplicationSet (1)", "  monitoring", "tenants (2)"]);
    send(&runtime, &mut app, Event::Group(Grouping::None));
    // The filter finds the one that is out of sync.
    send(&runtime, &mut app, Event::Filter("outofsync".into()));
    assert_eq!(lines(&app), ["  shop"]);

    // The side panel: where it deploys from and to, and what it manages.
    send(&runtime, &mut app, Event::Select(0));
    shows(
        &app,
        &["shop", "Application", "OutOfSync, Degraded", "https://git.example.test/apps.git", "shop in this cluster"],
    );
    send(&runtime, &mut app, Event::Show(Tab::Resources));
    shows(&app, &["web", "settings", "waiting for rollout", "Tick resources to sync only those."]);
    picture(&app, "argo-resources");

    // Sync: all resources, or the ticked ones, with pruning or as a dry run.
    send(&runtime, &mut app, Event::Pick(0));
    send(&runtime, &mut app, Event::Sync);
    assert!(matches!(argo(&app).ask, Some(Ask::Sync { prune: false, dry_run: false, only_picked: true })));
    shows(&app, &["Sync Application", "Only the 1 ticked resources", "Prune: delete what is no longer in the source"]);
    send(&runtime, &mut app, Event::SyncPrune(true));
    send(&runtime, &mut app, Event::Confirm);
    let operation = held()["operation"].clone();
    assert_eq!(operation["initiatedBy"]["username"], "plancia");
    assert_eq!(operation["sync"]["prune"], true);
    assert_eq!(
        operation["sync"]["resources"],
        json!([{"group": "apps", "kind": "Deployment", "name": "web", "namespace": "shop"}])
    );
    shows(&app, &["Syncing shop"]);

    // Argo CD's controller takes it from there; the section follows.
    let mut syncing = held();
    syncing["status"]["operationState"] = json!({"phase": "Running", "message": "waiting for healthy state",
        "startedAt": "2026-12-19T10:00:00Z"});
    server.apply("applications", syncing);
    pump(&runtime, &mut app, id, "the running operation", |app| {
        argo(app).selected().is_some_and(|shop| shop.operation.as_ref().is_some_and(|operation| operation.is_running()))
    });
    send(&runtime, &mut app, Event::Show(Tab::Summary));
    shows(&app, &["Last operation", "Running", "waiting for healthy state"]);
    // An operation that runs can be stopped, after a question.
    send(&runtime, &mut app, Event::Terminate);
    shows(&app, &["Stop the operation of shop?"]);
    send(&runtime, &mut app, Event::Confirm);
    assert_eq!(held()["status"]["operationState"]["phase"], "Terminating");

    let mut healthy = argo_app("shop", "retail", "Synced", "Healthy", Some("tenants"));
    healthy["status"]["operationState"] = json!({"phase": "Succeeded", "message": "successfully synced",
        "startedAt": "2026-12-19T10:00:00Z", "finishedAt": "2026-12-19T10:01:00Z"});
    server.apply("applications", healthy);
    pump(&runtime, &mut app, id, "the healthy application", |app| {
        argo(app).selected().is_some_and(|shop| shop.health == "Healthy" && shop.sync == "Synced")
    });
    shows(&app, &["Synced, Healthy", "Succeeded", "successfully synced"]);

    // Refresh is an annotation; a rollback syncs to a deployment of the history.
    send(&runtime, &mut app, Event::Refresh { hard: true });
    assert_eq!(held()["metadata"]["annotations"]["argocd.argoproj.io/refresh"], "hard");
    send(&runtime, &mut app, Event::Show(Tab::History));
    shows(&app, &["Deployment 2", "Deployment 1", "current", "Roll back to it"]);
    send(&runtime, &mut app, Event::Rollback(1));
    shows(&app, &["Roll back shop to deployment 1?"]);
    send(&runtime, &mut app, Event::Confirm);
    assert_eq!(held()["operation"]["sync"]["revision"], "1".repeat(40));
    assert_eq!(held()["operation"]["sync"]["source"]["path"], "shop");

    // A resource in this cluster opens the list of its kind on it.
    let _ = app.update(Message::Reveal(id, "apps".into(), "Deployment".into(), ObjKey::new(Some("shop"), "web")));
    pump_live(&runtime, &mut app, id);
    assert_eq!(names(&app, id, 5), ["web"]);
    assert!(app.tab(id).unwrap().argo.is_some(), "the refresh and the rollback are still followed");
}

/// Run a task the app returned as its runtime would, delivering what it
/// produces and running what that returns in turn.
fn run_task(runtime: &Runtime, app: &mut App, task: iced::Task<Message>) {
    let Some(mut stream) = iced_test::runtime::task::into_stream(task) else { return };
    while let Some(action) = runtime.block_on(stream.next()) {
        if let iced_test::runtime::Action::Output(message) = action {
            let next = app.update(message);
            run_task(runtime, app, next);
        }
    }
}

/// A press on a button of the view; the tasks it starts are handed back,
/// not run, so that the time a request takes can be looked at.
fn press(app: &mut App, label: &str) -> Vec<iced::Task<Message>> {
    let mut ui = simulator(app);
    ui.click(label).expect("a press");
    let messages: Vec<Message> = ui.into_messages().collect();
    messages.into_iter().map(|message| app.update(message)).collect()
}

/// What was asked of Argo CD is followed after the user went to another
/// section, and its outcome is said there.
#[test]
fn an_argo_action_is_followed_after_leaving_the_section() {
    use crate::argo::{Event, Grouping};
    use plancia_ui::toast::Kind;
    let runtime = Runtime::new().unwrap();
    let behaviour = shop_cluster()
        .writable()
        .with_object("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", None));
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    let toasts = |app: &App| -> Vec<(Kind, String)> {
        let argo = app.tabs[0].argo.as_ref().expect("the section is kept");
        argo.toasts.shown().iter().map(|toast| (toast.kind, toast.text.clone())).collect()
    };
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| {
        app.tabs[0].argo.as_ref().is_some_and(|argo| argo.status == WatchStatus::Live)
    });
    let _ = app.update(Message::Argo(id, Event::Group(Grouping::None)));
    let _ = app.update(Message::Argo(id, Event::Select(0)));
    let _ = app.update(Message::Argo(id, Event::Sync));
    let task = app.update(Message::Argo(id, Event::Confirm));
    run_task(&runtime, &mut app, task);

    // Away, to the nodes: the sync is still followed, and said there.
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    assert_eq!(app.tab(id).unwrap().section, Section::Nodes);
    assert_eq!(toasts(&app), [(Kind::Running, "Syncing shop".to_string())]);
    shows(&app, &["Syncing shop", "node-00"]);
    let mut synced = server.object("applications", Some("argocd"), "shop").unwrap();
    synced.as_object_mut().unwrap().remove("operation");
    synced["status"]["operationState"] = json!({"phase": "Succeeded", "message": "successfully synced",
        "startedAt": "2026-12-20T10:05:00Z", "finishedAt": "2026-12-20T10:05:20Z"});
    server.apply("applications", synced);
    pump(&runtime, &mut app, id, "the sync to end", |app| toasts(app) == [(Kind::Success, "Synced shop".to_string())]);
    shows(&app, &["Synced shop", "node-00"]);
    picture(&app, "argo-outcome-elsewhere");
    // Once the outcome was read the section and its watch go.
    let toast = app.tabs[0].argo.as_ref().unwrap().toasts.shown()[0].id;
    let _ = app.update(Message::Argo(id, Event::DismissToast(toast)));
    assert!(app.tabs[0].argo.is_none());
    hides(&app, &["Synced shop"]);

    // A section with nothing going on is let go at once, as before.
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    assert!(app.tabs[0].argo.is_some());
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    assert!(app.tabs[0].argo.is_none());
}

/// Sync all and Refresh all ask the same of every Application the list
/// shows, and one toast follows them all.
#[test]
fn argo_sync_all_and_refresh_all_follow_every_application_shown() {
    use crate::argo::{Act, Ask, Event, Grouping, REFRESH_PATIENCE};
    use plancia_ui::toast::Kind;
    let runtime = Runtime::new().unwrap();
    let mut busy = argo_app("billing", "retail", "OutOfSync", "Healthy", None);
    busy["status"]["operationState"] = json!({"phase": "Running", "startedAt": "2026-12-20T09:00:00Z"});
    let behaviour = shop_cluster()
        .writable()
        .with_object("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", None))
        .with_object("applications", busy)
        .with_object("applications", argo_app("monitoring", "platform", "Synced", "Healthy", None));
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    fn argo(app: &App) -> &crate::argo::Argo {
        app.tabs[0].argo.as_ref().expect("the Argo CD section watches")
    }
    let toasts = |app: &App| -> Vec<(Kind, String)> {
        argo(app).toasts.shown().iter().map(|toast| (toast.kind, toast.text.clone())).collect()
    };
    let pending = |app: &App, name: &str| argo(app).pending(&ObjKey::new(Some("argocd"), name)).count();
    let held = |name: &str| server.object("applications", Some("argocd"), name).unwrap();
    let controller = |name: &str, change: &dyn Fn(&mut serde_json::Value)| {
        let mut object = held(name);
        change(&mut object);
        server.apply("applications", object);
    };
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| argo(app).status == WatchStatus::Live);
    let _ = app.update(Message::Argo(id, Event::Group(Grouping::None)));
    shows(&app, &["Sync all\u{2026}", "Refresh all\u{2026}", "All 3 applications."]);

    // Refresh all: after a question, every Application, one toast.
    let _ = press(&mut app, "Refresh all\u{2026}");
    assert!(matches!(argo(&app).ask, Some(Ask::RefreshAll(_))));
    assert!(toasts(&app).is_empty() && pending(&app, "shop") == 0, "nothing is asked before the answer");
    shows(
        &app,
        &["Refresh 3 applications?", "Argo CD compares each of them with its source again. Nothing is deployed."],
    );
    let _ = app.update(Message::Argo(id, Event::Cancel));
    assert!(argo(&app).ask.is_none() && toasts(&app).is_empty());
    let _ = press(&mut app, "Refresh all\u{2026}");
    let tasks = vec![app.update(Message::Argo(id, Event::Confirm))];
    assert_eq!(toasts(&app), [(Kind::Running, "Refreshing 3 applications".to_string())]);
    assert!(argo(&app).all_pending(|act| matches!(act, Act::Refresh { .. })));
    assert!(press(&mut app, "Refresh all\u{2026}").is_empty(), "the button waits");
    hides(&app, &["Synced"]);
    for task in tasks {
        run_task(&runtime, &mut app, task);
    }
    for name in ["shop", "billing", "monitoring"] {
        assert_eq!(held(name)["metadata"]["annotations"]["argocd.argoproj.io/refresh"], "normal");
        assert_eq!(pending(&app, name), 1);
    }
    pump(&runtime, &mut app, id, "the annotations", |app| {
        (0..3).all(|at| argo(app).app(at).is_some_and(|app| app.refresh.is_some()))
    });
    // The controller refreshes two of them, and never the third.
    for name in ["shop", "billing"] {
        controller(name, &|object| object["metadata"]["annotations"] = json!({}));
    }
    pump(&runtime, &mut app, id, "two refreshes to end", |app| pending(app, "shop") + pending(app, "billing") == 0);
    assert_eq!(toasts(&app), [(Kind::Running, "Refreshing 3 applications: 2 done".to_string())]);
    picture(&app, "argo-refresh-all");
    let now = app.now;
    app.tabs[0].argo.as_mut().unwrap().tick(now + REFRESH_PATIENCE);
    assert_eq!(toasts(&app), [(Kind::Failure, "The refresh failed for 1 of 3: monitoring".to_string())]);
    assert!(!argo(&app).all_pending(|_| true));
    // Why is in the side panel of the one that failed.
    let _ = app.update(Message::Argo(id, Event::Select(1)));
    shows(
        &app,
        &["No response to the refresh of monitoring after 60 seconds: is Argo CD's application controller running?"],
    );
    let _ = app.update(Message::Argo(id, Event::Close));
    controller("monitoring", &|object| object["metadata"]["annotations"] = json!({}));

    // Sync all, of what the filter shows, after a question; the one with
    // an operation running is left out.
    let _ = app.update(Message::Argo(id, Event::Filter("retail".into())));
    shows(&app, &["The 2 of 3 applications the filter shows."]);
    // A question first.
    let _ = press(&mut app, "Sync all\u{2026}");
    assert!(matches!(argo(&app).ask, Some(Ask::SyncAll { prune: false, dry_run: false, left_out: 1, .. })));
    shows(&app, &["Sync 1 application", "shop", "Sync all"]);
    shows(&app, &["In fake. Each is synced to the revision it follows. 1 with an operation running are left out."]);
    // With pruning, as a dry run: the same choices as the sync of one.
    shows(&app, &["Prune: delete what is no longer in the source", "Dry run: go through the motions, change nothing"]);
    drive(&mut app, |ui| ui.click("Prune: delete what is no longer in the source").map(drop));
    drive(&mut app, |ui| ui.click("Dry run: go through the motions, change nothing").map(drop));
    assert!(matches!(argo(&app).ask, Some(Ask::SyncAll { prune: true, dry_run: true, .. })));
    picture(&app, "argo-sync-all");
    let task = app.update(Message::Argo(id, Event::Confirm));
    assert_eq!(toasts(&app).last().unwrap(), &(Kind::Running, "Dry run of the sync of 1 application".to_string()));
    run_task(&runtime, &mut app, task);
    assert_eq!(held("shop")["operation"]["sync"], json!({"prune": true, "dryRun": true, "syncStrategy": {"hook": {}}}));
    assert!(held("billing").get("operation").is_none() && held("monitoring").get("operation").is_none());
    controller("shop", &|object| {
        object.as_object_mut().unwrap().remove("operation");
        object["status"]["operationState"] = json!({"phase": "Succeeded", "message": "successfully synced",
            "startedAt": "2026-12-20T10:05:00Z", "finishedAt": "2026-12-20T10:05:20Z"});
    });
    pump(&runtime, &mut app, id, "the sync to end", |app| pending(app, "shop") == 0);
    let said = "The dry run of the sync succeeded for 1 application";
    assert_eq!(toasts(&app).last().unwrap(), &(Kind::Success, said.to_string()));

    // Nothing that can take it: said, and nothing is sent.
    let _ = app.update(Message::Argo(id, Event::Filter("billing".into())));
    let task = app.update(Message::Argo(id, Event::SyncAll));
    run_task(&runtime, &mut app, task);
    assert!(argo(&app).ask.is_none());
    assert_eq!(
        toasts(&app).last().unwrap(),
        &(Kind::Failure, "Nothing to sync: no Application of the list can take it now".to_string())
    );
}

/// Every action of the Argo CD section says that it goes on, in its
/// button, in the row and in the side panel, and how it ended: done,
/// failed, refused by the API server, or never answered by Argo CD.
#[test]
fn argo_actions_say_what_goes_on_and_how_they_end() {
    use crate::argo::{Act, Event, Grouping, PATIENCE, REFRESH_PATIENCE, Stage, Tab};
    use plancia_ui::toast::Kind;
    let runtime = Runtime::new().unwrap();
    let behaviour = shop_cluster()
        .writable()
        .with_object("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", None));
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    fn argo(app: &App) -> &crate::argo::Argo {
        app.tabs[0].argo.as_ref().expect("the Argo CD section watches")
    }
    let stages = |app: &App| -> Vec<(Act, Stage)> {
        argo(app).pending(&ObjKey::new(Some("argocd"), "shop")).map(|pending| (pending.act, pending.stage)).collect()
    };
    let toasts = |app: &App| -> Vec<(Kind, String)> {
        argo(app).toasts.shown().iter().map(|toast| (toast.kind, toast.text.clone())).collect()
    };
    let held = || server.object("applications", Some("argocd"), "shop").unwrap();
    // What Argo CD's controller would do, written by hand.
    let controller = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut object = held();
        change(&mut object);
        server.apply("applications", object);
    };

    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| argo(app).status == WatchStatus::Live);
    let _ = app.update(Message::Argo(id, Event::Group(Grouping::None)));
    let _ = app.update(Message::Argo(id, Event::Select(0)));

    // Refresh. At once: the button waits, the row and the panel say so.
    let tasks = press(&mut app, "Refresh");
    assert_eq!(stages(&app), [(Act::Refresh { hard: false }, Stage::Sending)]);
    assert_eq!(toasts(&app), [(Kind::Running, "Refreshing shop".to_string())]);
    shows(&app, &["Refreshing", "Refreshing shop: sending the request."]);
    hides(&app, &["OutOfSync"]);
    assert!(press(&mut app, "Refresh").is_empty(), "the button takes no second press while its request is out");
    assert!(press(&mut app, "Hard refresh").is_empty());
    picture(&app, "argo-refreshing");
    // The API server took it: now it is Argo CD's turn.
    for task in tasks {
        run_task(&runtime, &mut app, task);
    }
    assert_eq!(held()["metadata"]["annotations"]["argocd.argoproj.io/refresh"], "normal");
    assert_eq!(stages(&app), [(Act::Refresh { hard: false }, Stage::Waiting)]);
    shows(&app, &["Refreshing shop: waiting for Argo CD."]);
    pump(&runtime, &mut app, id, "the annotation", |app| {
        argo(app).selected().is_some_and(|shop| shop.refresh.is_some())
    });
    assert_eq!(stages(&app).len(), 1, "the annotation is still there: not done");
    // The controller compares, and takes the annotation away.
    controller(&|object| {
        object["metadata"]["annotations"] = json!({});
        object["status"]["reconciledAt"] = json!("2026-12-20T10:00:00Z");
    });
    pump(&runtime, &mut app, id, "the refresh to end", |app| stages(app).is_empty());
    assert_eq!(toasts(&app), [(Kind::Success, "Refreshed shop".to_string())]);
    shows(&app, &["Refreshed shop.", "OutOfSync"]);
    let tasks = press(&mut app, "Refresh");
    assert_eq!(tasks.len(), 1, "the button is back");
    let _ = app.update(Message::Argo(id, Event::DismissToast(argo(&app).toasts.shown()[0].id)));

    // No controller answers the second refresh: after a while that is said.
    let now = app.now;
    for task in tasks {
        run_task(&runtime, &mut app, task);
    }
    pump(&runtime, &mut app, id, "the annotation", |app| {
        argo(app).selected().is_some_and(|shop| shop.refresh.is_some())
    });
    app.tabs[0].argo.as_mut().unwrap().tick(now + REFRESH_PATIENCE - 1);
    assert_eq!(stages(&app), [(Act::Refresh { hard: false }, Stage::Waiting)]);
    app.tabs[0].argo.as_mut().unwrap().tick(now + REFRESH_PATIENCE);
    assert!(stages(&app).is_empty(), "the spinner stops");
    let said = "No response to the refresh of shop";
    assert_eq!(toasts(&app).last().unwrap(), &(Kind::Failure, said.to_string()));
    shows(&app, &[&format!("{said} after 60 seconds: is Argo CD's application controller running?")]);
    controller(&|object| object["metadata"]["annotations"] = json!({}));

    // Sync: the operation is followed by its phase.
    let _ = app.update(Message::Argo(id, Event::Sync));
    let task = app.update(Message::Argo(id, Event::Confirm));
    assert_eq!(stages(&app), [(Act::Sync { dry_run: false }, Stage::Sending)]);
    run_task(&runtime, &mut app, task);
    assert_eq!(held()["operation"]["sync"]["prune"], false);
    assert_eq!(stages(&app), [(Act::Sync { dry_run: false }, Stage::Waiting)]);
    shows(&app, &["Syncing", "Syncing shop: waiting for Argo CD."]);
    controller(&|object| {
        object.as_object_mut().unwrap().remove("operation");
        object["status"]["operationState"] = json!({"phase": "Running", "message": "waiting for healthy state",
            "startedAt": "2026-12-20T10:01:00Z"});
    });
    pump(&runtime, &mut app, id, "the running sync", |app| {
        stages(app) == [(Act::Sync { dry_run: false }, Stage::Running)]
    });
    shows(&app, &["Syncing", "Syncing shop: Running. Waiting for healthy state"]);
    // A sync that runs is not given up on, however long it takes.
    app.tabs[0].argo.as_mut().unwrap().tick(now + 10 * PATIENCE);
    assert_eq!(stages(&app).len(), 1);
    picture(&app, "argo-syncing");
    controller(&|object| {
        object["status"]["operationState"]["phase"] = json!("Failed");
        object["status"]["operationState"]["message"] = json!("one or more objects failed to apply");
        object["status"]["operationState"]["finishedAt"] = json!("2026-12-20T10:02:00Z");
    });
    pump(&runtime, &mut app, id, "the sync to end", |app| stages(app).is_empty());
    let failed = "The sync of shop failed: one or more objects failed to apply";
    assert_eq!(toasts(&app).last().unwrap(), &(Kind::Failure, failed.to_string()));
    shows(&app, &[&format!("{failed}."), "OutOfSync"]);

    // A sync that is stopped here ends as asked: the stop reports, the
    // sync does not complain.
    let _ = app.update(Message::Argo(id, Event::Sync));
    let task = app.update(Message::Argo(id, Event::Confirm));
    run_task(&runtime, &mut app, task);
    controller(&|object| {
        object.as_object_mut().unwrap().remove("operation");
        object["status"]["operationState"] = json!({"phase": "Running", "startedAt": "2026-12-20T10:03:00Z"});
    });
    pump(&runtime, &mut app, id, "the running sync", |app| {
        stages(app) == [(Act::Sync { dry_run: false }, Stage::Running)]
    });
    let _ = app.update(Message::Argo(id, Event::Terminate));
    let task = app.update(Message::Argo(id, Event::Confirm));
    run_task(&runtime, &mut app, task);
    assert_eq!(stages(&app).last().unwrap(), &(Act::Stop, Stage::Waiting));
    controller(&|object| {
        object["status"]["operationState"]["phase"] = json!("Failed");
        object["status"]["operationState"]["message"] = json!("Operation terminated");
        object["status"]["operationState"]["finishedAt"] = json!("2026-12-20T10:03:30Z");
    });
    pump(&runtime, &mut app, id, "the stop to end", |app| stages(app).is_empty());
    assert_eq!(toasts(&app).last().unwrap(), &(Kind::Success, "Stopped the operation of shop".to_string()));
    assert!(!toasts(&app).iter().any(|(_, text)| text.contains("Operation terminated")));

    // A sync nobody takes up: no controller, no spinner forever.
    let _ = app.update(Message::Argo(id, Event::Sync));
    let task = app.update(Message::Argo(id, Event::Confirm));
    run_task(&runtime, &mut app, task);
    let now = app.now;
    app.tabs[0].argo.as_mut().unwrap().tick(now + PATIENCE);
    assert!(stages(&app).is_empty());
    assert_eq!(toasts(&app).last().unwrap().1, "No response to the sync of shop");
    shows(&app, &["No response to the sync of shop after 30 seconds: is Argo CD's application controller running?"]);

    // A rollback waits in its own button, and ends like a sync.
    controller(&|object| {
        object.as_object_mut().unwrap().remove("operation");
    });
    pump(&runtime, &mut app, id, "the operation to go", |app| argo(app).selected().is_some_and(|shop| !shop.requested));
    let _ = app.update(Message::Argo(id, Event::Show(Tab::History)));
    let _ = app.update(Message::Argo(id, Event::Rollback(1)));
    let task = app.update(Message::Argo(id, Event::Confirm));
    assert_eq!(stages(&app), [(Act::Rollback(1), Stage::Sending)]);
    assert!(press(&mut app, "Roll back to it").is_empty());
    run_task(&runtime, &mut app, task);
    controller(&|object| {
        object.as_object_mut().unwrap().remove("operation");
        object["status"]["operationState"] = json!({"phase": "Succeeded", "message": "successfully synced",
            "startedAt": "2026-12-20T10:05:00Z", "finishedAt": "2026-12-20T10:05:20Z"});
    });
    pump(&runtime, &mut app, id, "the rollback to end", |app| stages(app).is_empty());
    assert_eq!(toasts(&app).last().unwrap(), &(Kind::Success, "Rolled shop back to deployment 1".to_string()));
}

/// A patch the API server refuses is said, with what it answered, and
/// the button is back.
#[test]
fn an_argo_action_the_api_server_refuses_says_so() {
    use crate::argo::{Event, Grouping};
    use plancia_ui::toast::Kind;
    let runtime = Runtime::new().unwrap();
    // This server takes no writes.
    let behaviour =
        shop_cluster().with_object("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", None));
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| {
        app.tabs[0].argo.as_ref().is_some_and(|argo| argo.status == WatchStatus::Live)
    });
    let _ = app.update(Message::Argo(id, Event::Group(Grouping::None)));
    let _ = app.update(Message::Argo(id, Event::Select(0)));
    let task = app.update(Message::Argo(id, Event::Refresh { hard: true }));
    run_task(&runtime, &mut app, task);
    let argo = app.tabs[0].argo.as_ref().unwrap();
    assert_eq!(argo.pending(&ObjKey::new(Some("argocd"), "shop")).count(), 0);
    let toast = argo.toasts.shown().last().expect("a toast").clone();
    assert_eq!(toast.kind, Kind::Failure);
    assert!(toast.text.contains("refresh Application shop"), "{}", toast.text);
    shows(&app, &[&format!("{}.", toast.text)]);

    // Not connected: said too, instead of nothing.
    app.tabs[0].session = None;
    let task = app.update(Message::Argo(id, Event::Refresh { hard: false }));
    run_task(&runtime, &mut app, task);
    let argo = app.tabs[0].argo.as_ref().unwrap();
    let toast = argo.toasts.shown().last().unwrap();
    assert_eq!(
        (toast.kind, toast.text.as_str()),
        (Kind::Failure, "Could not refresh Application shop: the cluster is not connected")
    );
}

/// An Application that deploys to another cluster leads there when that
/// cluster is connected in a tab, and only names it when it is not.
#[test]
fn an_application_leads_to_its_destination_cluster_when_that_is_connected() {
    use crate::argo::{Event, Grouping, Tab};
    use crate::argo_view::Place;
    let runtime = Runtime::new().unwrap();
    let mut elsewhere = argo_app("shop", "retail", "Synced", "Healthy", None);
    elsewhere["spec"]["destination"] = json!({"server": "https://Alpha.example.test:6443/", "namespace": "shop"});
    let behaviour = shop_cluster().with_object("applications", elsewhere.clone());
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    // The kubeconfig of the cluster Argo CD runs in, and one with others.
    let mut app = App::with_catalog(Catalog::from_paths(&[server.kubeconfig(), fixture("first.yaml")]));
    let id = open(&mut app, fake_apiserver::CONTEXT);
    let catalog = app.catalog.clone();
    let session = runtime
        .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
        .unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let api = runtime.block_on(session.discover());
    let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
    let alpha = open(&mut app, "alpha");
    let _ = app.update(Message::SelectTab(id));
    let read = |value: &serde_json::Value| plancia_argocd::application(&serde_json::from_value(value.clone()).unwrap());
    let to = |destination: serde_json::Value| {
        let mut value = elsewhere.clone();
        value["spec"]["destination"] = destination;
        read(&value)
    };

    // The tab of alpha is open but not connected: nothing leads there.
    assert_eq!(app.argo_place(id, &read(&elsewhere)), Place::Elsewhere);
    let connect = |app: &mut App| {
        let tab = app.tabs.iter_mut().find(|tab| tab.id == alpha).unwrap();
        tab.state = ConnectionState::Connected { version: "v1.34.1".to_string() };
    };
    connect(&mut app);
    // By the address of the API server, by the cluster's name, by the context's.
    let there = Place::Tab(alpha, "alpha".to_string());
    assert_eq!(app.argo_place(id, &read(&elsewhere)), there);
    assert_eq!(app.argo_place(id, &to(json!({"name": "alpha", "namespace": "shop"}))), there);
    assert_eq!(app.argo_place(id, &to(json!({"name": "shared"}))), Place::Elsewhere, "shared is not open");
    assert_eq!(app.argo_place(id, &to(json!({"server": "https://nowhere.example.test"}))), Place::Elsewhere);
    // The cluster Argo CD runs in is the one on screen, however it is named.
    assert_eq!(app.argo_place(id, &to(json!({"server": "https://kubernetes.default.svc"}))), Place::Here);
    assert_eq!(app.argo_place(id, &to(json!({"name": "in-cluster"}))), Place::Here);
    assert_eq!(app.argo_place(id, &to(json!({"name": fake_apiserver::CONTEXT}))), Place::Here);

    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| {
        app.tabs[0].argo.as_ref().is_some_and(|argo| argo.status == WatchStatus::Live)
    });
    let _ = app.update(Message::Argo(id, Event::Group(Grouping::None)));
    let _ = app.update(Message::Argo(id, Event::Select(0)));
    // The destination is a way to the tab of that cluster.
    shows(&app, &["shop in alpha"]);
    drive(&mut app, |ui| ui.click("shop in alpha").map(drop));
    assert_eq!(app.active, Active::Cluster(alpha));
    let _ = app.update(Message::SelectTab(id));
    // Its resources are links into that tab.
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Resources)));
    shows(&app, &["Tick resources to sync only those. They are in alpha: a name opens it there."]);
    let mut ui = simulator(&app);
    ui.click("web").expect("a link");
    let pressed: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(pressed.as_slice(), [Message::Reveal(tab, group, kind, _)] if *tab == alpha && group == "apps" && kind == "Deployment"),
        "{pressed:?}"
    );

    // Not connected: the destination is only named, and nothing opens.
    let tab = app.tabs.iter_mut().find(|tab| tab.id == alpha).unwrap();
    tab.state = ConnectionState::Disconnected;
    let before = app.tabs.len();
    let mut ui = simulator(&app);
    ui.click("web").expect("the name, as text");
    assert_eq!(ui.into_messages().count(), 0, "a name that is not a link");
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Summary)));
    shows(&app, &["shop in https://Alpha.example.test:6443/"]);
    drive(&mut app, |ui| ui.click("shop in https://Alpha.example.test:6443/").map(drop));
    assert_eq!((app.active, app.tabs.len()), (Active::Cluster(id), before));

    // Opening an object of a tab shows that tab.
    let _ = app.update(Message::ShowCatalog);
    let _ = app.update(Message::Reveal(id, "apps".into(), "Deployment".into(), ObjKey::new(Some("shop"), "web")));
    assert_eq!(app.active, Active::Cluster(id));
}

/// A cluster without Argo CD says so.
#[test]
fn the_argo_section_says_when_argo_cd_is_not_installed() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    // Take the kind away, as in a cluster that does not serve it.
    let kinds: Vec<plancia_core::ResourceKind> = app.tabs[0]
        .browser
        .catalog()
        .unwrap()
        .kinds()
        .iter()
        .filter(|kind| kind.group != "argoproj.io")
        .cloned()
        .collect();
    app.tabs[0].browser.api = Api::Loaded(plancia_core::ApiCatalog::from_kinds(kinds));
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    shows(&app, &["Argo CD is not here", "This cluster does not serve Argo CD's Applications."]);
}

/// Put the automations of a tab in a folder of the test, with these files
/// (`clusters/fake/` for the ones of the cluster).
fn with_automations(app: &mut App, id: TabId, dir: &std::path::Path, files: &[(&str, &str)]) {
    let root = dir.join("automations");
    for (name, text) in files {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let tab = app.tabs.iter_mut().find(|tab| tab.id == id).unwrap();
    tab.automations = crate::automations::Automations::open(Some(root), Some(dir.join("runs")), &tab.context);
    tab.browser.recipes = tab.automations.recipes();
}

const ENVIRONMENT: &str =
    "name: Environment\ndescription: What the container sees\nappliesTo: [Pod]\nmode: exec\ncommand: env\n";
const DNS: &str = "name: DNS check\nmode: pod\nimage: busybox:1.36\nparams:\n  - name: host\n    default: kubernetes.default\n  - name: tries\n    type: number\n    default: \"2\"\ncommand: [nslookup, \"-retry={{ params.tries }}\", \"{{ params.host }}\"]\ndestructive: true\n";

/// M7: a saved automation runs on a selected Pod with one action. The
/// automations of the cluster and the global ones are in the library and
/// in the menu of the rows they apply to; one that asks something asks
/// it first and shows the command; the run is planned for the terminal.
#[test]
fn an_automation_runs_on_the_selected_pod_from_its_menu() {
    use crate::automations::{Ask, Event, Shown, View};
    use crate::browser::Command;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let dir = tempfile::tempdir().unwrap();
    let context = app.tab(id).unwrap().context.clone();
    let own = format!("clusters/{context}/tail.yaml");
    let tail = "name: Tail\nappliesTo: [Deployment]\nmode: local\ncommand: kubectl logs deploy/{{ resource.name }}\n";
    with_automations(&mut app, id, dir.path(), &[("environment.yaml", ENVIRONMENT), ("dns.yaml", DNS), (&own, tail)]);

    // The library: the cluster's own first, each saying where it is available.
    let _ = app.update(Message::SelectSection(id, Section::Automations));
    shows(
        &app,
        &["Automations", "Tail", "This cluster", "DNS check", "Environment", "Global", "Temporary pod", "Exec"],
    );
    let names: Vec<String> = (0..3).map(|at| app.tab(id).unwrap().automations.entry(at).unwrap().name()).collect();
    assert_eq!(names, ["Tail", "DNS check", "Environment"]);

    // In the menu of a pod there is what applies to pods, and nothing else.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    act_on(&runtime, &mut app, id, Action::Context(0));
    let labels = menu_labels(&app, id);
    assert!(labels.contains(&"Environment".to_string()), "{labels:?}");
    assert!(!labels.iter().any(|label| label.starts_with("Tail") || label.starts_with("DNS")), "{labels:?}");
    let pod: String = list(&app, id).selected_rows()[0].name.to_string();

    // One action: it asks nothing, so it runs at once, and the app shows
    // the run in the Automations section.
    let position = app.tab(id).unwrap().browser.recipes.iter().position(|r| r.name == "Environment").unwrap();
    act_on(&runtime, &mut app, id, Action::Run(Command::Automate(position as u16)));
    let tab = app.tab(id).unwrap();
    assert_eq!((tab.section, tab.automations.view), (Section::Automations, View::Runs));
    let run = tab.automations.live().expect("a run on screen");
    assert_eq!(run.plan.pod.as_deref(), Some(pod.as_str()));
    assert_eq!(
        (run.plan.container.as_deref(), run.plan.command.as_slice()),
        (Some("main"), &["sh".to_string(), "-c".into(), "env".into()][..])
    );
    assert_eq!(run.plan.context, context);
    shows(&app, &["Environment", "Running", "Stop", "Run again"]);
    // The plan waits in a file for the terminal's process, with where to
    // record the run.
    let plans: Vec<_> = std::fs::read_dir(dir.path().join("runs")).unwrap().flatten().collect();
    assert_eq!(plans.len(), 1);
    let written: plancia_automation::Plan =
        serde_json::from_str(&std::fs::read_to_string(plans[0].path()).unwrap()).unwrap();
    assert_eq!(written, run.plan);
    assert!(written.record.as_ref().unwrap().starts_with(dir.path().join("runs")));

    // Stopping ends it; what it recorded is shown when it is there.
    let run_id = run.id;
    let _ = app.update(Message::Automations(id, Event::Stop(run_id)));
    assert!(app.tab(id).unwrap().automations.live().unwrap().ended);
    let mut record = plancia_automation::history::Record::start(&written, app.now);
    record.ended = Some(app.now + 2);
    record.exit_code = Some(0);
    record.output = "HOME=/root\n".to_string();
    record.write(written.record.as_ref().unwrap()).unwrap();
    let _ = app.update(Message::Tick);
    let tab = app.tab(id).unwrap();
    assert_eq!(tab.automations.shown, Some(Shown::Past(written.record.clone().unwrap())));
    assert_eq!(tab.automations.run_lines().len(), 1, "the run is listed once");
    shows(&app, &["Exited with 0"]);
    // What it wrote is on the page as text that can be selected (which
    // the simulator does not read).
    assert!(has(&app, plancia_ui::output::TEXT_ID));
    assert_eq!(app.tab(id).unwrap().automations.output.text(), "HOME=/root");

    // An automation that needs no resource runs from the library. This
    // one has parameters and is destructive: it asks, with the command.
    let _ = app.update(Message::Automations(id, Event::Show(View::Library)));
    let _ = app.update(Message::Automations(id, Event::Select(1)));
    let _ = app.update(Message::Automations(id, Event::Run));
    assert!(matches!(app.tab(id).unwrap().automations.ask, Some(Ask::Run { .. })));
    shows(&app, &["Run DNS check", "host", "tries", "$ nslookup -retry=2 kubernetes.default"]);
    shows(&app, &["This automation is marked destructive: read the command before you run it."]);
    let _ = app.update(Message::Automations(id, Event::Input(0, "example.org".into())));
    shows(&app, &["$ nslookup -retry=2 example.org", "In a temporary pod of busybox:1.36 in default"]);
    // A value of the wrong type is said, and the run does not start.
    let _ = app.update(Message::Automations(id, Event::Input(1, "twice".into())));
    shows(&app, &["Tries must be a number."]);
    let _ = app.update(Message::Automations(id, Event::Confirm));
    assert!(app.tab(id).unwrap().automations.ask.is_some());
    let _ = app.update(Message::Automations(id, Event::Input(1, "3".into())));
    let _ = app.update(Message::Automations(id, Event::Confirm));
    let tab = app.tab(id).unwrap();
    assert!(tab.automations.ask.is_none());
    let run = tab.automations.live().unwrap();
    assert_eq!(run.plan.command, ["nslookup", "-retry=3", "example.org"]);
    assert_eq!(run.plan.params["host"], "example.org");
}

/// An automation runs on several selected rows at once: the menu offers
/// what applies to all of them, the question names them, and each gets a
/// run of its own, a few at a time, under one head in the list of runs.
#[test]
fn an_automation_runs_on_every_selected_pod_each_with_its_own_run() {
    use crate::automations::{Ask, Event, Shown, View};
    use crate::browser::Command;
    use iced::keyboard::{Key, Modifiers};
    use plancia_automation::batch::State;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let dir = tempfile::tempdir().unwrap();
    let tail = "name: Tail\nappliesTo: [Deployment]\nmode: local\ncommand: kubectl logs deploy/{{ resource.name }}\n";
    let labelled = "name: Only web\nappliesTo: [Pod]\nmatchLabels: { no-such-label: x }\nmode: exec\ncommand: env\n";
    let files = [("environment.yaml", ENVIRONMENT), ("tail.yaml", tail), ("web.yaml", labelled)];
    with_automations(&mut app, id, dir.path(), &files);

    // Eight pods selected: the menu has what applies to all of them, with
    // the dots of something that asks first.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let _ = app.update(Message::SetFilter(id, "payments".into()));
    select_row(&runtime, &mut app, id, 0);
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Character("a".into()), Modifiers::CTRL, false)));
    let pods: Vec<String> = list(&app, id).selected_rows().iter().map(|line| line.key.name.clone()).collect();
    assert_eq!(pods.len(), 8);
    let labels = menu_labels(&app, id);
    assert!(labels.contains(&"Environment\u{2026}".to_string()), "{labels:?}");
    assert!(!labels.iter().any(|label| label.starts_with("Tail") || label.starts_with("Only web")), "{labels:?}");

    // It asks first, naming the pods; nothing runs yet.
    let position = app.tab(id).unwrap().browser.recipes.iter().position(|r| r.name == "Environment").unwrap();
    act_on(&runtime, &mut app, id, Action::Run(Command::Automate(position as u16)));
    assert!(matches!(&app.tab(id).unwrap().automations.ask, Some(Ask::Run { targets, .. }) if targets.len() == 8));
    assert!(app.tab(id).unwrap().automations.runs.is_empty());
    shows(
        &app,
        &[
            "Run Environment",
            "On 8 Pods, each with a run of its own",
            "Up to 4 run at a time. One that fails does not stop the others.",
            "Run on 8",
            "$ sh -c env",
        ],
    );

    // Confirmed: the Automations section shows the batch, four running.
    let _ = app.update(Message::Automations(id, Event::Confirm));
    let tab = app.tab(id).unwrap();
    assert_eq!((tab.section, tab.automations.view), (Section::Automations, View::Runs));
    let batch = &tab.automations.batches[0];
    assert_eq!(tab.automations.shown, Some(Shown::Batch(batch.id.clone())));
    assert_eq!(batch.state.summary().to_string(), "4 running, 4 waiting");
    let planned: Vec<String> = tab.automations.runs.iter().rev().filter_map(|run| run.plan.pod.clone()).collect();
    assert_eq!(planned, pods[..4], "the first four, in the order of the list");
    // The head names the kind once; the lines under it the pods alone,
    // which are all in one namespace.
    shows(&app, &["Environment", "8 Pods  \u{b7}  4 running, 4 waiting", "Stop all", "Waiting"]);
    shows(&app, &["On 8 Pods: 4 running, 4 waiting. Up to 4 run at a time; one that fails does not stop the others."]);
    let lines = tab.automations.run_lines();
    assert_eq!(lines[1].member, Some((None, pods[0].clone())));
    // The count beside the title is of what the view lists: one batch.
    assert_eq!((tab.automations.total(), tab.automations.run_count()), (3, 1));

    // One that waits says so when it is opened.
    let waiting = tab.automations.run_lines()[5].shown.clone();
    let _ = app.update(Message::Automations(id, Event::Open(waiting)));
    shows(&app, &["It waits for its turn: 4 run at a time. It starts when one ends."]);

    // Stop all: nothing more starts, and the summary is said.
    let batch = app.tab(id).unwrap().automations.batches[0].id.clone();
    let _ = app.update(Message::Automations(id, Event::Open(Shown::Batch(batch.clone()))));
    let _ = app.update(Message::Automations(id, Event::StopBatch(batch)));
    let tab = app.tab(id).unwrap();
    assert_eq!(tab.automations.runs.len(), 4);
    assert!(tab.automations.batches[0].state.is_done());
    // Until the runs have ended they are stopping: the word and the
    // mark of something under way, and Stop all has nothing left to do.
    let head = tab.automations.run_lines().remove(0);
    assert!(head.stopping && head.state == State::Running);
    shows(&app, &["Stopping", "On 8 Pods: 8 stopped."]);
    shows_notice(&app, "Environment on 8 Pods: 8 stopped.");
    let before = tab.automations.runs.len();
    drive(&mut app, |ui| ui.click("Stop all").map(drop));
    assert_eq!(app.tab(id).unwrap().automations.runs.len(), before, "a disabled button");
    // Then they are stopped.
    let later = app.now + 30;
    app.tabs.iter_mut().find(|tab| tab.id == id).unwrap().automations.tick(later);
    let head = app.tab(id).unwrap().automations.run_lines().remove(0);
    assert!(!head.stopping && head.state == State::Stopped);
    shows(&app, &["Stopped"]);
    hides(&app, &["Stopping"]);
}

/// A pod of a stock cluster, as an automation sees it.
fn stock_pod(name: &str) -> plancia_automation::Target {
    plancia_automation::Target {
        kind: "Pod".into(),
        name: name.into(),
        namespace: Some("kube-system".into()),
        containers: vec!["main".into()],
        ..Default::default()
    }
}

/// What the process of a run does at its end: record how it went, and go.
fn end_run(app: &mut App, id: TabId, target: &str, code: i32, output: &str) {
    let now = app.now;
    let tab = app.tabs.iter_mut().find(|tab| tab.id == id).unwrap();
    let run = tab.automations.runs.iter().find(|run| run.plan.target.as_deref() == Some(target) && !run.ended);
    let (run, plan) = run.map(|run| (run.id, run.plan.clone())).expect("a run on that resource");
    let mut record = plancia_automation::history::Record::start(&plan, now);
    record.ended = Some(now + 3);
    record.exit_code = Some(code);
    record.output = output.to_string();
    record.write(plan.record.as_ref().unwrap()).unwrap();
    tab.automations.run_ended(run, now);
}

/// Run again on a run recorded without its resource, as runs were before
/// resources were kept whole: the button is disabled and says why when
/// the pointer rests on it. Nothing is asked and nothing is said.
#[test]
fn run_again_is_disabled_for_a_run_recorded_without_its_resource() {
    use crate::automations::{Event, NO_RESOURCE_TIP, Shown, View};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let dir = tempfile::tempdir().unwrap();
    with_automations(&mut app, id, dir.path(), &[("environment.yaml", ENVIRONMENT)]);
    let send = |app: &mut App, event| drop(app.update(Message::Automations(id, event)));

    // A run with its resource: the button is there to press.
    send(&mut app, Event::RunOn("Environment".into(), vec![stock_pod("coredns-ccb96694c-x7k2p")]));
    end_run(&mut app, id, "Pod kube-system/coredns-ccb96694c-x7k2p", 0, "HOME=/root\n");
    let _ = app.update(Message::Tick);
    let _ = app.update(Message::Tick);
    let recorded = app.tab(id).unwrap().automations.run_lines()[0].shown.clone();
    let Shown::Past(path) = recorded.clone() else { panic!("the run is in the history: {recorded:?}") };
    assert!(app.tab(id).unwrap().automations.again().is_ok());
    drive(&mut app, |ui| ui.click("Run again").map(drop));
    assert_eq!(app.tab(id).unwrap().automations.runs.len(), 1, "it asks nothing, so it runs again at once");
    end_run(&mut app, id, "Pod kube-system/coredns-ccb96694c-x7k2p", 0, "");

    // The same record as an older Plancia wrote it: no resource.
    let mut record = plancia_automation::history::read(&path).unwrap();
    record.resource = None;
    record.write(&path).unwrap();
    send(&mut app, Event::Reload);
    send(&mut app, Event::Show(View::Runs));
    send(&mut app, Event::Open(recorded));
    assert!(app.tab(id).unwrap().automations.again().is_err());
    let before = app.tab(id).unwrap().automations.run_lines().len();
    drive(&mut app, |ui| ui.click("Run again").map(drop));
    let tab = app.tab(id).unwrap();
    assert_eq!(tab.automations.run_lines().len(), before, "a disabled button starts nothing");
    assert!(tab.automations.ask.is_none() && tab.automations.toasts.is_empty(), "and nothing is said");

    // Why, when the pointer rests on it: a tooltip, after the usual
    // delay. A tooltip is drawn over the page, so it is told by the
    // picture; the screens test keeps one for a human.
    let pictures = tempfile::tempdir().unwrap();
    let picture = |ui: &mut Simulator<'_, Message>, name: &str, kept: Option<&std::path::Path>| -> String {
        let snapshot = ui.snapshot(&app.iced_theme()).unwrap();
        if let Some(kept) = kept {
            assert!(snapshot.matches_image(kept).unwrap());
        }
        assert!(snapshot.matches_hash(pictures.path().join(name)).unwrap());
        let written = std::fs::read_dir(pictures.path()).unwrap().flatten().find(|file| {
            let file = file.file_name().to_string_lossy().to_string();
            file.starts_with(&format!("{name}-")) && file.ends_with(".sha256")
        });
        std::fs::read_to_string(written.expect("a hash").path()).unwrap()
    };
    let mut ui = simulator(&app);
    let at = ui.find("Run again").unwrap().bounds().center();
    let hover = |ui: &mut Simulator<'_, Message>| {
        ui.point_at(at);
        let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: at })]);
    };
    let before = picture(&mut ui, "before", None);
    hover(&mut ui);
    assert_eq!(picture(&mut ui, "arrived", None), before, "a disabled button does not answer the pointer");
    std::thread::sleep(plancia_ui::tip::DELAY + std::time::Duration::from_millis(150));
    hover(&mut ui);
    let shown = picture(&mut ui, "shown", None);
    assert_ne!(shown, before, "the tooltip says why");
    assert_eq!(NO_RESOURCE_TIP, "Recorded before runs could be repeated. Start it from the resource's menu.");
}

/// Draws the Runs view and the settings of a cluster in both themes into
/// `target/snapshots/`, for a human to look at: a batch that is over, one
/// that runs, and a run by itself. The names are those of a stock k3s.
#[test]
fn the_runs_view_renders_in_both_themes() -> Result<(), Error> {
    use crate::automations::{Event, Shown, View};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    let pods = [
        "coredns-ccb96694c-x7k2p",
        "traefik-d7c9c5778-5wq8m",
        "metrics-server-5985cbc9d7-r2j4n",
        "local-path-provisioner-5cf85fd84d-9hzlt",
        "svclb-traefik-6f1b2c3d-kq7vw",
        "helm-install-traefik-crd-m8xzd",
    ];
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = connected(&runtime, &server);
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        let folder = tempfile::tempdir().unwrap();
        let ping = "name: Ping the API server\nmode: local\ncommand: kubectl get --raw /readyz\n";
        with_automations(&mut app, id, folder.path(), &[("environment.yaml", ENVIRONMENT), ("ping.yaml", ping)]);
        let send = |app: &mut App, event| drop(app.update(Message::Automations(id, event)));
        let target = |name: &str| format!("Pod kube-system/{name}");

        // A batch that is over: three went well, one did not.
        send(&mut app, Event::RunOn("Environment".into(), pods[..4].iter().map(|name| stock_pod(name)).collect()));
        send(&mut app, Event::Confirm);
        for (at, name) in pods[..4].iter().enumerate() {
            end_run(&mut app, id, &target(name), if at == 2 { 126 } else { 0 }, "PATH=/usr/local/bin:/usr/bin\n");
        }
        // A run by itself, which needs no resource.
        app.now += 40;
        send(&mut app, Event::Show(View::Library));
        send(&mut app, Event::Select(1));
        send(&mut app, Event::Run);
        // A batch that runs: two over, four going, the rest waiting... of
        // six, four go at a time.
        app.now += 20;
        send(&mut app, Event::RunOn("Environment".into(), pods.iter().map(|name| stock_pod(name)).collect()));
        send(&mut app, Event::Confirm);
        end_run(&mut app, id, &target(pods[0]), 0, "PATH=/usr/local/bin:/usr/bin\n");
        app.now += 5;
        let _ = app.update(Message::Tick);
        let _ = app.update(Message::Tick);
        let tab = app.tab(id).unwrap();
        let (over, running) = (tab.automations.batches[0].id.clone(), tab.automations.batches[1].id.clone());
        let single = tab.automations.runs.iter().find(|run| run.plan.target.is_none()).unwrap().id;
        let recorded = tab.automations.run_lines().into_iter().find(|line| line.outcome == "Exited with 126").unwrap();

        // Only the batch on screen shows its resources in the list, by
        // name alone: the other is its head line.
        let _ = app.update(Message::Automations(id, Event::Open(Shown::Batch(running.clone()))));
        shows(&app, &["6 Pods  \u{b7}  1 succeeded, 4 running, 1 waiting", "4 Pods  \u{b7}  3 succeeded, 1 failed"]);
        shows(&app, &["helm-install-traefik-crd-m8xzd", "Waiting"]);
        hides(&app, &["Exited with 126"]);
        let _ = app.update(Message::Automations(id, Event::Open(Shown::Batch(over.clone()))));
        shows(&app, &["Exited with 126"]);
        hides(&app, &["helm-install-traefik-crd-m8xzd"]);
        // Two batches and a run: three, beside the title.
        assert_eq!(app.tab(id).unwrap().automations.run_count(), 3);

        let context = app.tab(id).unwrap().context.clone();
        let edit = crate::clusters::ClusterMsg::Edit(context, true);
        let screens = [
            // No name here starts another: a screen clears the stale
            // pictures that start with its own.
            ("runs-running", vec![Message::Automations(id, Event::Open(Shown::Batch(running.clone())))]),
            ("runs-over", vec![Message::Automations(id, Event::Open(Shown::Batch(over)))]),
            ("runs-recorded", vec![Message::Automations(id, Event::Open(recorded.shown))]),
            // A run by itself, stopped a moment ago: tests start no
            // process, so a run that goes on has no terminal to draw.
            (
                "runs-single",
                vec![
                    Message::Automations(id, Event::Open(Shown::Live(single))),
                    Message::Automations(id, Event::Stop(single)),
                ],
            ),
            ("edit-cluster", vec![Message::Shell(crate::shell::Msg::Cluster(edit))]),
        ];
        for (name, messages) in screens {
            for message in messages {
                let _ = app.update(message);
            }
            if name == "runs-single" {
                shows(&app, &["Stopping", "The run was stopped. Its record follows in a moment."]);
            }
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
        // Run again that cannot be: the same recorded run as an older
        // Plancia wrote it, with the tooltip that says why. A tooltip
        // waits for the pointer to rest.
        let recorded = app
            .tab(id)
            .unwrap()
            .automations
            .run_lines()
            .into_iter()
            .find(|line| line.outcome == "Exited with 126" && matches!(line.shown, Shown::Past(_)));
        let Some(Shown::Past(path)) = recorded.map(|line| line.shown) else { panic!("a recorded run") };
        let mut record = plancia_automation::history::read(&path).unwrap();
        record.resource = None;
        record.write(&path).unwrap();
        let _ = app.update(Message::ShowDialog(None));
        let _ = app.update(Message::Shell(crate::shell::Msg::Cluster(crate::clusters::ClusterMsg::Close)));
        send(&mut app, Event::Reload);
        send(&mut app, Event::Open(Shown::Past(path)));
        {
            let mut ui = simulator(&app);
            let at = ui.find("Run again").unwrap().bounds().center();
            for pause in [0, 650] {
                std::thread::sleep(std::time::Duration::from_millis(pause));
                ui.point_at(at);
                let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: at })]);
            }
            let snapshot = ui.snapshot(&app.iced_theme())?;
            let file = format!("shell-{theme}-runs-again-tip");
            for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                    let _ = std::fs::remove_file(stale.path());
                }
            }
            assert!(snapshot.matches_image(dir.join(&file))?);
        }
        // What the pictures are of.
        let tab = app.tab(id).unwrap();
        assert_eq!(tab.automations.batches[0].state.summary().to_string(), "3 succeeded, 1 failed");
        assert_eq!(tab.automations.batches[1].state.summary().to_string(), "1 succeeded, 4 running, 1 waiting");
        // The run by itself was stopped for its picture: it said so,
        // with Stop disabled, over the line that its record follows.
        assert!(tab.automations.runs.iter().any(|run| run.id == single && run.ended));
    }
    Ok(())
}

/// Automations are written in the app, copied to another cluster or to
/// all of them, and deleted; a cluster's own version wins over the global
/// one of the same name.
#[test]
fn automations_are_written_copied_between_clusters_and_deleted() {
    use crate::automations::{Ask, Event};
    use plancia_automation::library::Scope;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let dir = tempfile::tempdir().unwrap();
    let context = app.tab(id).unwrap().context.clone();
    with_automations(&mut app, id, dir.path(), &[("environment.yaml", ENVIRONMENT)]);
    let root = dir.path().join("automations");
    let send = |app: &mut App, event| drop(app.update(Message::Automations(id, event)));
    let _ = app.update(Message::SelectSection(id, Section::Automations));

    // A new automation starts from a template that is valid as it is.
    send(&mut app, Event::New);
    shows(&app, &["New automation", "Not saved", "Save"]);
    send(&mut app, Event::Save);
    let own = root.join("clusters").join(&context).join("new-automation.yaml");
    assert!(own.exists(), "it is saved for this cluster");
    shows(&app, &["Saved New automation"]);
    assert_eq!(app.tab(id).unwrap().browser.recipes.len(), 2, "and offered in the menus at once");

    // Text that is not an automation is said, and cannot be saved.
    send(
        &mut app,
        Event::Edit(plancia_ui::editor::Event::Action(iced::widget::text_editor::Action::Edit(
            iced::widget::text_editor::Edit::Insert('#'),
        ))),
    );
    shows(&app, &["Not valid"]);
    send(&mut app, Event::Revert);
    hides(&app, &["Not valid", "Not saved"]);

    // To every cluster: the copy is a file of its own in the global folder.
    send(&mut app, Event::AskCopy);
    shows(&app, &["Copy New automation to", "Every cluster (make it global)"]);
    send(&mut app, Event::CopyTo(Scope::Global));
    assert!(root.join("new-automation.yaml").exists());
    shows(&app, &["Copied New automation to every cluster"]);
    // The cluster's own still runs under that name; the global one waits.
    let tab = app.tab(id).unwrap();
    assert_eq!((tab.automations.total(), tab.browser.recipes.len()), (3, 2));
    assert!((0..3).any(|at| tab.automations.entry(at).unwrap().overridden));
    // And to another cluster, by its context.
    send(&mut app, Event::AskCopy);
    send(&mut app, Event::CopyTo(Scope::Cluster("staging".into())));
    assert!(root.join("clusters/staging/new-automation.yaml").exists());
    // Where it already is, it is not overwritten.
    send(&mut app, Event::AskCopy);
    send(&mut app, Event::CopyTo(Scope::Global));
    shows_notice(&app, "There is already a global automation named New automation.");

    // The YAML goes to the clipboard, and comes back as a new automation.
    send(&mut app, Event::Pasted(Some(DNS.to_string())));
    send(&mut app, Event::Save);
    assert!(root.join("clusters").join(&context).join("dns-check.yaml").exists());

    // Deleting asks first, and removes only this cluster's file.
    send(&mut app, Event::AskDelete);
    assert!(matches!(app.tab(id).unwrap().automations.ask, Some(Ask::Delete { .. })));
    shows(&app, &["Delete automation DNS check?"]);
    send(&mut app, Event::Confirm);
    assert!(!root.join("clusters").join(&context).join("dns-check.yaml").exists());
    assert!(app.tab(id).unwrap().automations.editor.is_none());
    assert_eq!(app.tab(id).unwrap().automations.total(), 3);
}

/// Bring the cluster page to where it has read the cluster and its usage.
fn read_cluster_page(runtime: &Runtime, app: &mut App, id: TabId) {
    pump(runtime, app, id, "the nodes and pods", |app| {
        let overview = app.tabs[0].overview.as_ref().expect("the cluster page watches");
        ["Node", "Pod", "Deployment", "ReplicaSet", "Event"].iter().all(|kind| overview.is_live(kind))
    });
    poll(runtime, app, id);
}

/// Deliver what the tab's Prometheus search finds, as the app's task would.
fn find_prometheus(runtime: &Runtime, app: &mut App, id: TabId) {
    let session = app.tab(id).unwrap().session.clone().unwrap();
    let found = runtime.block_on(session.find_prometheus()).map_err(|err| err.to_string());
    let _ = app.update(Message::PrometheusFound(id, app.connection(id), found));
}

/// Deliver a day of history from the tab's Prometheus: the cluster's, or
/// that of the object in the side panel.
fn load_usage(runtime: &Runtime, app: &mut App, id: TabId) {
    use plancia_core::prometheus::Subject;
    let tab = app.tab(id).unwrap();
    let (session, source) = (tab.session.clone().unwrap(), tab.prometheus.source().cloned().expect("a Prometheus"));
    let of = tab.browser.detail.as_ref().map(|detail| (detail.kind.clone(), detail.key.clone()));
    let subject = match &of {
        Some((kind, key)) => Subject::of(&kind.group, &kind.kind, key).expect("a kind with a history"),
        None => Subject::Cluster,
    };
    let login = plancia_core::prometheus::Login::None;
    let usage = runtime.block_on(session.usage_history(&source, &login, &subject, app.usage_range, app.now));
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), of, usage));
}

/// M8: with Prometheus in the cluster, the cluster page and the pod's
/// panel show 24 hours of CPU and memory. Without it they show what they
/// showed before.
#[test]
fn prometheus_gives_the_cluster_page_and_a_pod_a_day_of_history() {
    use crate::app::Prometheus;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(measured_shop().with_prometheus("monitoring", "prometheus")));
    let (mut app, id) = connected(&runtime, &server);
    // It is looked for as soon as the cluster says what it serves.
    assert_eq!(app.tab(id).unwrap().prometheus, Prometheus::Looking);
    read_cluster_page(&runtime, &mut app, id);
    shows(&app, &["Usage from metrics-server"]);
    find_prometheus(&runtime, &mut app, id);
    let found = app.tab(id).unwrap().prometheus.source().map(|source| source.label());
    assert_eq!(found.as_deref(), Some("monitoring/prometheus:9090"));

    // The cluster page: a day, not the minutes the page has been open.
    load_usage(&runtime, &mut app, id);
    let long = app.tab(id).unwrap().overview.as_ref().unwrap().long.clone().unwrap().unwrap();
    assert_eq!((long.span(), long.cpu.len()), (24 * 3600, 289));
    shows(&app, &["History from Prometheus, the last 24 hours"]);
    hides(&app, &["Usage from metrics-server"]);

    // A pod: its panel asks once, and shows the day with its peak.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    select_row(&runtime, &mut app, id, 0);
    let detail = |app: &App| app.tabs[0].browser.detail.as_ref().unwrap().usage.clone();
    assert!(app.tabs[0].browser.detail.as_ref().unwrap().usage_asked);
    assert_eq!(detail(&app), None);
    shows(&app, &["Usage, the last 24 hours", "Asking Prometheus..."]);
    load_usage(&runtime, &mut app, id);
    assert_eq!(detail(&app).unwrap().unwrap().span(), 24 * 3600);
    shows(&app, &["Usage, the last 24 hours", "CPU", "Memory", "peak 1 core", "peak 1.3 Gi"]);
    let asked = server.requests().iter().filter(|request| request.contains("/proxy/api/v1/query_range")).count();
    assert_eq!(asked, 4, "two queries for the cluster, two for the pod");

    // A kind that uses nothing has no such section.
    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    assert!(app.tabs[0].browser.detail.is_none());

    // What Prometheus refuses is said where the history would be.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    select_row(&runtime, &mut app, id, 1);
    let detail = app.tabs[0].browser.detail.as_ref().unwrap();
    let of = Some((detail.kind.clone(), detail.key.clone()));
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), of, Err("parse error".into())));
    shows(&app, &["Parse error."]);
}

/// Where Prometheus is can be said for a cluster: an address, a Service,
/// or not at all. A cluster without one keeps what metrics-server gives.
#[test]
fn where_prometheus_is_can_be_set_for_a_cluster_or_turned_off() {
    use crate::app::Prometheus;
    use crate::clusters::ClusterMsg;
    use plancia_core::prometheus::Source;
    let cluster = |message| Message::Shell(crate::shell::Msg::Cluster(message));
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(measured_shop()));
    let (mut app, id) = connected(&runtime, &server);
    let context = app.tab(id).unwrap().context.clone();

    // None in the cluster: nothing changes on the page, and no panel asks.
    find_prometheus(&runtime, &mut app, id);
    assert_eq!(app.tab(id).unwrap().prometheus, Prometheus::Missing);
    read_cluster_page(&runtime, &mut app, id);
    shows(&app, &["Usage from metrics-server"]);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    select_row(&runtime, &mut app, id, 0);
    assert!(!app.tabs[0].browser.detail.as_ref().unwrap().usage_asked);
    hides(&app, &["Usage, the last 24 hours"]);

    // The settings of the cluster say where it is: an address is used as given.
    let _ = app.update(cluster(ClusterMsg::Edit(context.clone(), true)));
    shows(&app, &["Prometheus", "None was found among the Services of the cluster."]);
    let _ = app.update(cluster(ClusterMsg::Prometheus("https://prometheus.example/".into())));
    let _ = app.update(cluster(ClusterMsg::Save));
    let source = app.catalog.get(&context).unwrap().source.clone();
    assert_eq!(app.settings.prometheus_of(&source, &context), "https://prometheus.example/");
    // The task that says so is not run here; what it would deliver is.
    let _ =
        app.update(Message::PrometheusFound(id, app.connection(id), Ok(Source::parse("https://prometheus.example/"))));
    assert_eq!(app.tab(id).unwrap().prometheus, Prometheus::Found(Source::Url("https://prometheus.example".into())));
    // The open panel asks at once.
    assert!(app.tabs[0].browser.detail.as_ref().unwrap().usage_asked);

    // A Service by name, and off.
    let _ = app.update(cluster(ClusterMsg::Edit(context.clone(), true)));
    shows(&app, &["In use: https://prometheus.example."]);
    let _ = app.update(cluster(ClusterMsg::Prometheus("off".into())));
    let _ = app.update(cluster(ClusterMsg::Save));
    assert_eq!(app.tab(id).unwrap().prometheus, Prometheus::Off);
    let _ = app.update(cluster(ClusterMsg::Edit(context.clone(), true)));
    let _ = app.update(cluster(ClusterMsg::Prometheus(String::new())));
    let _ = app.update(cluster(ClusterMsg::Save));
    assert_eq!(app.tab(id).unwrap().prometheus, Prometheus::Looking, "empty: it is looked for again");
    assert_eq!(app.settings.prometheus_of(&source, &context), "");
}

/// The charts of Prometheus go as far back as chosen: one choice for the
/// cluster page and the side panel, with the least and the most of each
/// chart named on its axis.
#[test]
fn the_range_of_the_history_can_be_chosen() {
    use plancia_core::prometheus::Range;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(measured_shop().with_prometheus("monitoring", "prometheus")));
    let (mut app, id) = connected(&runtime, &server);
    read_cluster_page(&runtime, &mut app, id);
    // Without a Prometheus there is nothing to choose.
    hides(&app, &["1 h", "7 d"]);
    find_prometheus(&runtime, &mut app, id);
    load_usage(&runtime, &mut app, id);
    assert_eq!(app.usage_range, Range::Day);
    shows(&app, &["History from Prometheus, the last 24 hours", "1 h", "6 h", "24 h", "7 d"]);
    // The axes: the least and the most of CPU and of memory.
    shows(&app, &["500m", "1 core", "1 Gi", "1.3 Gi"]);

    // An hour: the page is read again, and says so once it arrives.
    let long = |app: &App| app.tabs[0].overview.as_ref().unwrap().long.clone().unwrap().unwrap();
    let stale = long(&app);
    let _ = app.update(Message::UsageRange(Range::Hour));
    assert_eq!(app.usage_range, Range::Hour);
    assert_eq!(long(&app).range, Range::Day, "what is shown stays until the hour arrives");
    // A day that was on its way when the range changed is not shown.
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), None, Ok(stale)));
    load_usage(&runtime, &mut app, id);
    assert_eq!((long(&app).range, long(&app).span(), long(&app).cpu.len()), (Range::Hour, 3600, 241));
    shows(&app, &["History from Prometheus, the last hour"]);

    // The side panel has the same choice, and keeps it.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    select_row(&runtime, &mut app, id, 0);
    shows(&app, &["Usage, the last hour", "Asking Prometheus...", "1 h", "7 d"]);
    load_usage(&runtime, &mut app, id);
    let detail = |app: &App| app.tabs[0].browser.detail.as_ref().unwrap().usage.clone().unwrap().unwrap();
    assert_eq!(detail(&app).span(), 3600);
    let _ = app.update(Message::UsageRange(Range::Week));
    assert!(app.tabs[0].browser.detail.as_ref().unwrap().usage_asked, "asked again at once");
    shows(&app, &["Usage, the last hour"]);
    load_usage(&runtime, &mut app, id);
    assert_eq!((detail(&app).span(), detail(&app).cpu.len()), (7 * 24 * 3600, 337));
    shows(&app, &["Usage, the last 7 days", "peak 1 core"]);
    // Choosing what is chosen asks nothing.
    let before = server.requests().len();
    let _ = app.update(Message::UsageRange(Range::Week));
    assert_eq!(server.requests().len(), before);
}

/// A Prometheus that wants a login: the settings of the cluster take a
/// password or a token, keep it apart from the settings, and a login
/// that is refused is said where the chart would be.
#[test]
fn the_login_of_a_prometheus_is_set_for_a_cluster() {
    use crate::clusters::{ClusterMsg, LoginKind};
    use plancia_core::prometheus::{Login, Secret, Source};
    let cluster = |message| Message::Shell(crate::shell::Msg::Cluster(message));
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(measured_shop()));
    let (mut app, id) = connected(&runtime, &server);
    let context = app.tab(id).unwrap().context.clone();
    let source = app.catalog.get(&context).unwrap().source.clone();
    read_cluster_page(&runtime, &mut app, id);

    // No login to begin with; choosing one shows its fields and where it goes.
    let _ = app.update(cluster(ClusterMsg::Edit(context.clone(), true)));
    shows(&app, &["Login", "None", "Password", "Token"]);
    hides(&app, &["User name"]);
    let _ = app.update(cluster(ClusterMsg::LoginKind(LoginKind::Basic)));
    let inside = crate::clusters::login_note("");
    assert!(inside.starts_with("Not sent now. The Prometheus login goes only to a Prometheus at an address"));
    shows(&app, &["User name", inside]);
    let _ = app.update(cluster(ClusterMsg::Prometheus("https://prometheus.example".into())));
    shows(&app, &["The Prometheus login is sent with every question to this address."]);
    let _ = app.update(cluster(ClusterMsg::Username("ada".into())));
    let _ = app.update(cluster(ClusterMsg::Password(Secret::new("s3cret-pw"))));
    // The password is typed into a field that hides it.
    hides(&app, &["s3cret-pw"]);
    let _ = app.update(cluster(ClusterMsg::Save));
    let basic = Login::Basic { username: "ada".into(), password: Secret::new("s3cret-pw") };
    assert_eq!(app.logins.prometheus_of(&source, &context), basic);
    // The settings hold where it is, never the login.
    let settings = format!("{:?}", app.settings);
    assert!(settings.contains("prometheus.example") && !settings.contains("s3cret") && !settings.contains("ada"));

    // A login that is refused is said on the cluster page, where the history would be.
    let found = Ok(Source::parse("https://prometheus.example"));
    let _ = app.update(Message::PrometheusFound(id, app.connection(id), found));
    let refused = || Err("Prometheus refused the login".to_string());
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), None, refused()));
    shows(&app, &["Prometheus refused the login.", "Usage from metrics-server"]);
    // And in the side panel of a pod.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    select_row(&runtime, &mut app, id, 0);
    let detail = app.tabs[0].browser.detail.as_ref().unwrap();
    let of = Some((detail.kind.clone(), detail.key.clone()));
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), of, refused()));
    shows(&app, &["Usage, the last 24 hours", "Prometheus refused the login."]);

    // The dialog opens with the login in it; a token takes its place,
    // and the panel asks again with it.
    let _ = app.update(cluster(ClusterMsg::Edit(context.clone(), true)));
    shows(&app, &["User name", "ada"]);
    let _ = app.update(cluster(ClusterMsg::LoginKind(LoginKind::Bearer)));
    let _ = app.update(cluster(ClusterMsg::Token(Secret::new(" tok-123 "))));
    let _ = app.update(cluster(ClusterMsg::Save));
    assert_eq!(app.logins.prometheus_of(&source, &context), Login::Bearer { token: Secret::new("tok-123") });
    let _ =
        app.update(Message::PrometheusFound(id, app.connection(id), Ok(Source::parse("https://prometheus.example"))));
    assert!(app.tabs[0].browser.detail.as_ref().unwrap().usage_asked);

    // None: the login is forgotten.
    let _ = app.update(cluster(ClusterMsg::Edit(context.clone(), true)));
    let _ = app.update(cluster(ClusterMsg::LoginKind(LoginKind::None)));
    let _ = app.update(cluster(ClusterMsg::Save));
    assert_eq!(app.logins, plancia_core::Logins::default());
}

/// A login that Prometheus refuses, or wants and has not got, is said
/// with the way to put it right: a button that opens the settings of the
/// cluster. Saving them says so in a toast and asks the charts again.
#[test]
fn a_refused_login_leads_to_the_settings_of_the_cluster_and_back() {
    use crate::clusters::{ClusterDialog, ClusterMsg, LoginKind};
    use plancia_core::prometheus::{LOGIN_REFUSED, LOGIN_WANTED, Secret};
    let cluster = |message| Message::Shell(crate::shell::Msg::Cluster(message));
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(measured_shop().with_prometheus("monitoring", "prometheus")));
    let (mut app, id) = connected(&runtime, &server);
    read_cluster_page(&runtime, &mut app, id);
    find_prometheus(&runtime, &mut app, id);

    // The cluster page: the lock's sentence, what to do, and the button, in a row.
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), None, Err(LOGIN_REFUSED.into())));
    shows(&app, &["Prometheus refused the login.", "Check the login in this cluster's settings.", "Cluster settings"]);
    shows(&app, &["24 h"]);
    assert!(app.shell.cluster_dialog.is_none());
    drive(&mut app, |ui| ui.click("Cluster settings").map(drop));
    assert!(matches!(&app.shell.cluster_dialog, Some(ClusterDialog::Edit { full: true, .. })));
    shows(&app, &["Login", "Password", "Token"]);

    // A secret is typed as dots; the eye shows it, and hides it again.
    let _ = app.update(cluster(ClusterMsg::LoginKind(LoginKind::Bearer)));
    let _ = app.update(cluster(ClusterMsg::Token(Secret::new("tok-visible"))));
    hides(&app, &["tok-visible"]);
    let _ = app.update(cluster(ClusterMsg::Reveal(true)));
    shows(&app, &["tok-visible"]);
    // Another kind of login starts hidden again.
    let _ = app.update(cluster(ClusterMsg::LoginKind(LoginKind::Basic)));
    let _ = app.update(cluster(ClusterMsg::Password(Secret::new("pw-visible"))));
    hides(&app, &["pw-visible"]);
    let _ = app.update(cluster(ClusterMsg::Reveal(true)));
    shows(&app, &["pw-visible"]);
    let _ = app.update(cluster(ClusterMsg::Reveal(false)));
    hides(&app, &["pw-visible"]);
    let _ = app.update(cluster(ClusterMsg::Close));
    hides(&app, &["Saved settings for"]);

    // The side panel of a pod: the same, one under the other, for a login that is wanted too.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    select_row(&runtime, &mut app, id, 0);
    let detail = app.tabs[0].browser.detail.as_ref().unwrap();
    let of = Some((detail.kind.clone(), detail.key.clone()));
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), of.clone(), Err(LOGIN_WANTED.into())));
    shows(&app, &["Prometheus asks for a login.", "Give one in this cluster's settings.", "Cluster settings", "7 d"]);
    // Any other failure stays a sentence, without the button.
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), of.clone(), Err("parse error".into())));
    shows(&app, &["Parse error."]);
    hides(&app, &["Cluster settings"]);
    let _ = app.update(Message::UsageLoaded(id, app.connection(id), of, Err(LOGIN_WANTED.into())));

    // Saved, even as it was: a toast says so by the cluster's name, and the chart asks again.
    drive(&mut app, |ui| ui.click("Cluster settings").map(drop));
    let _ = app.update(cluster(ClusterMsg::Save));
    let label = app.cluster_label(&app.tab(id).unwrap().context.clone());
    shows(&app, &[&format!("Saved settings for {label}")]);
    assert!(app.tabs[0].browser.detail.as_ref().unwrap().usage_asked, "the panel asks again");
    load_usage(&runtime, &mut app, id);
    shows(&app, &["peak 1 core"]);
    hides(&app, &["Prometheus asks for a login."]);
    // The toast goes by itself.
    app.now += plancia_ui::toast::LIFETIME + 1;
    app.shell.toasts.tick(app.now);
    hides(&app, &[&format!("Saved settings for {label}")]);
    // The rename dialog is not the settings: it says nothing.
    let context = app.tab(id).unwrap().context.clone();
    let _ = app.update(cluster(ClusterMsg::Edit(context, false)));
    let _ = app.update(cluster(ClusterMsg::Save));
    assert!(app.shell.toasts.is_empty());
}
