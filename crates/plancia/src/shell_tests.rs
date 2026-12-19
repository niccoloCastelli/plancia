//! Headless tests of the shell's keyboard, focus, cluster bar and left
//! menu behaviour (design review 1). Kubeconfigs are the synthetic
//! fixtures; the connected cluster is the fake API server.

// The same helper file as `tests.rs` includes; each test module has its own copy.
#[allow(clippy::duplicate_mod)]
#[path = "../../plancia-core/tests/support/fake_apiserver.rs"]
mod fake_apiserver;

use std::borrow::Cow;
use std::path::PathBuf;

use fake_apiserver::{Behaviour, FakeApiServer};
use iced::Size;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced_test::selector;
use iced_test::{Error, Simulator};
use plancia_core::{Catalog, ClusterSession, ConnectOptions};
use plancia_ui::nav::{self, HandleEvent};
use plancia_ui::space::*;
use plancia_ui::{chrome, font};
use tokio::runtime::Runtime;

use crate::app::{Active, App, Message, TabId};
use crate::keys::{CLUSTER_BAR, LEFT_MENU, TABLE};
use crate::section::Section;
use crate::shell::Msg;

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

fn drive(app: &mut App, interact: impl FnOnce(&mut Simulator<'_, Message>) -> Result<(), Error>) {
    let mut ui = simulator(app);
    interact(&mut ui).expect("interaction");
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        let _ = app.update(message);
    }
}

fn shows(app: &App, text: &str) -> bool {
    simulator(app).find(text).is_ok()
}

/// Press a key as the window would report it.
fn key(app: &mut App, key: Key, modifiers: Modifiers) {
    let _ = app.update(Message::Shell(Msg::Key(key, modifiers, false)));
}

fn named(app: &mut App, name: Named) {
    key(app, Key::Named(name), Modifiers::empty());
}

fn ctrl(app: &mut App, c: &str) {
    key(app, Key::Character(c.into()), Modifiers::CTRL);
}

fn open(app: &mut App, context: &str) -> TabId {
    let _ = app.update(Message::Open(context.to_string()));
    app.tabs.iter().find(|t| t.context == context).expect("a tab").id
}

/// A connected cluster that knows what it serves.
fn connected(runtime: &Runtime) -> (FakeApiServer, App, TabId) {
    let behaviour = Behaviour::with_namespaces(&[("shop", "Active")]).with_pods(5);
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let mut app = App::with_catalog(Catalog::from_paths(&[server.kubeconfig()]));
    let id = open(&mut app, fake_apiserver::CONTEXT);
    let catalog = app.catalog.clone();
    let session = runtime
        .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
        .unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let api = runtime.block_on(session.discover());
    let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
    (server, app, id)
}

#[test]
fn the_cluster_bar_lists_favourites_first_and_opens_by_shortcut() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    // Nothing is open and nothing is starred: no tiles, but the bar's own
    // buttons are there.
    assert!(app.cluster_tiles().is_empty());
    let mut ui = simulator(&app);
    for id in [chrome::RAIL_HOME_ID, chrome::RAIL_ADD_ID, chrome::RAIL_SETTINGS_ID] {
        assert!(ui.find(selector::id(id)).is_ok(), "{id}");
    }
    drop(ui);

    // Favourites come first, then the other open clusters, both in
    // kubeconfig order (alpha, shared, beta, orphan).
    let _ = app.update(Message::ToggleFavourite("beta".into()));
    open(&mut app, "shared");
    open(&mut app, "alpha");
    assert_eq!(app.cluster_tiles(), [("beta", true), ("alpha", false), ("shared", false)]);
    assert!(shows(&app, "BE") && shows(&app, "AL") && shows(&app, "SH"), "tiles show the short names");

    // Ctrl+1 to Ctrl+9 open the tile at that position; a favourite that
    // was not open gets connected.
    let _ = app.update(Message::ShowCatalog);
    ctrl(&mut app, "1");
    let beta = app.tabs.iter().find(|t| t.context == "beta").expect("Ctrl+1 opened the first tile").id;
    assert_eq!(app.active, Active::Cluster(beta));
    ctrl(&mut app, "3");
    assert_eq!(app.active_tab().unwrap().context, "shared");
    ctrl(&mut app, "9");
    assert_eq!(app.active_tab().unwrap().context, "shared", "no ninth tile: nothing happens");

    // Ctrl+Tab goes round the open clusters.
    let order: Vec<String> = app.tabs.iter().map(|t| t.context.clone()).collect();
    let at = order.iter().position(|c| c == "shared").unwrap();
    key(&mut app, Key::Named(Named::Tab), Modifiers::CTRL);
    assert_eq!(app.active_tab().unwrap().context, order[(at + 1) % order.len()]);
    for _ in 0..order.len() - 1 {
        key(&mut app, Key::Named(Named::Tab), Modifiers::CTRL);
    }
    assert_eq!(app.active_tab().unwrap().context, "shared", "and comes back round");

    // The Add button imports a kubeconfig; Settings opens the dialog.
    drive(&mut app, |ui| ui.click(selector::id(chrome::RAIL_SETTINGS_ID)).map(drop));
    assert_eq!(app.dialog, Some(crate::app::Dialog::Settings));
}

#[test]
fn the_cluster_bar_is_walked_with_the_keyboard() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let _ = app.update(Message::ToggleFavourite("beta".into()));
    let alpha = open(&mut app, "alpha");
    let _ = app.update(Message::ShowCatalog);
    assert!(!app.shows_ring(CLUSTER_BAR), "the pointer leaves no ring");

    // Tab focuses the bar, on its first tile, with the ring.
    named(&mut app, Named::Tab);
    assert!(app.shows_ring(CLUSTER_BAR));
    assert_eq!(app.shell.cluster_cursor, Some(0));
    // Down and Up move between tiles and stop at the ends.
    named(&mut app, Named::ArrowDown);
    named(&mut app, Named::ArrowDown);
    assert_eq!(app.shell.cluster_cursor, Some(1));
    named(&mut app, Named::ArrowUp);
    named(&mut app, Named::ArrowUp);
    assert_eq!(app.shell.cluster_cursor, Some(0));
    // Enter opens the tile's cluster and keeps the ring.
    named(&mut app, Named::ArrowDown);
    named(&mut app, Named::Enter);
    assert_eq!(app.active, Active::Cluster(alpha));
    assert!(app.shell.focus.is_current(CLUSTER_BAR) && app.shell.focus.shows_ring(CLUSTER_BAR));

    // A click on a tile focuses the bar without the ring.
    drive(&mut app, |ui| ui.click(selector::id(chrome::rail_item_id("beta"))).map(drop));
    assert!(app.shell.focus.is_current(CLUSTER_BAR) && !app.shows_ring(CLUSTER_BAR));
}

#[test]
fn menus_are_driven_by_the_keyboard() {
    let mut app = app_with(&["first.yaml"]);
    named(&mut app, Named::Tab);
    assert!(app.shows_ring(CLUSTER_BAR));

    drive(&mut app, |ui| ui.click("File").map(drop));
    assert_eq!(app.menu, Some(0));
    // Focus is inside the menu: the ring behind it is hidden, Tab stays.
    named(&mut app, Named::ArrowDown);
    assert!(!app.shows_ring(CLUSTER_BAR));
    assert_eq!(app.shell.menu_row, Some(0), "Import kubeconfig...");
    named(&mut app, Named::ArrowDown);
    assert_eq!(app.shell.menu_row, Some(1), "Reload kubeconfig");
    named(&mut app, Named::ArrowDown);
    assert_eq!(app.shell.menu_row, Some(5), "the disabled Close cluster is skipped: Settings");

    // Right and Left walk the menus of the bar; each starts unhighlighted.
    named(&mut app, Named::ArrowRight);
    assert_eq!((app.menu, app.shell.menu_row), (Some(1), None));
    named(&mut app, Named::ArrowLeft);
    named(&mut app, Named::ArrowLeft);
    assert_eq!(app.menu, Some(3), "Left from File wraps to Help");

    // A letter jumps to the row that starts with it; Enter runs it.
    key(&mut app, Key::Character("a".into()), Modifiers::empty());
    assert_eq!(app.shell.menu_row, Some(2), "About Plancia");
    named(&mut app, Named::Enter);
    assert_eq!(app.menu, None);
    assert_eq!(app.dialog, Some(crate::app::Dialog::About));

    // Escape closes the dialog, then a menu; focus returns to the bar.
    let _ = app.update(Message::Dismiss);
    named(&mut app, Named::Escape);
    assert_eq!(app.dialog, None);
    drive(&mut app, |ui| ui.click("View").map(drop));
    named(&mut app, Named::ArrowDown);
    let _ = app.update(Message::Dismiss);
    named(&mut app, Named::Escape);
    assert_eq!(app.menu, None);
    named(&mut app, Named::ArrowDown);
    assert!(app.shell.focus.is_current(CLUSTER_BAR), "focus is back where it was");

    // Shortcuts show at the right of their rows.
    drive(&mut app, |ui| ui.click("File").map(drop));
    assert!(shows(&app, "Ctrl+,") && shows(&app, "Ctrl+Q"));
}

#[test]
fn the_left_menu_resizes_within_its_limits_and_collapses() {
    let runtime = Runtime::new().unwrap();
    let (_server, mut app, id) = connected(&runtime);
    assert_eq!(app.sidebar_width(), 208.0);
    let left = CLUSTER_BAR_WIDTH + BORDER_WIDTH;
    let drag = |app: &mut App, x: f32| {
        let _ = app.update(Message::Shell(Msg::SidebarDrag(left + x)));
    };

    // Nothing moves until the handle is pressed.
    drag(&mut app, 300.0);
    assert_eq!(app.sidebar_width(), 208.0);

    let _ = app.update(Message::Shell(Msg::SidebarHandle(HandleEvent::DragStart)));
    assert!(app.shell.dragging);
    drag(&mut app, 300.0);
    assert_eq!(app.sidebar_width(), 300.0);
    drag(&mut app, 900.0);
    assert_eq!(app.sidebar_width(), SIDEBAR_MAX_WIDTH, "never wider than 360");
    drag(&mut app, SIDEBAR_MIN_WIDTH);
    assert_eq!(app.sidebar_width(), SIDEBAR_MIN_WIDTH);
    assert!(!app.settings.sidebar_collapsed);
    // Below the minimum it collapses to icons.
    drag(&mut app, SIDEBAR_MIN_WIDTH - 1.0);
    assert!(app.settings.sidebar_collapsed);
    assert_eq!(app.sidebar_width(), SIDEBAR_COLLAPSED_WIDTH);
    // Dragging back out expands it again.
    drag(&mut app, 240.0);
    assert!(!app.settings.sidebar_collapsed);
    let _ = app.update(Message::Shell(Msg::SidebarDragEnd));
    assert!(!app.shell.dragging);
    assert_eq!((app.settings.sidebar_width, app.sidebar_width()), (240, 240.0));
    drag(&mut app, 300.0);
    assert_eq!(app.sidebar_width(), 240.0, "the drag is over");

    // A double click on the handle returns to 208.
    let _ = app.update(Message::Shell(Msg::SidebarHandle(HandleEvent::Reset)));
    assert_eq!(app.sidebar_width(), SIDEBAR_WIDTH);

    // Ctrl+B and the title-bar button collapse and expand it.
    ctrl(&mut app, "b");
    assert!(app.settings.sidebar_collapsed);
    {
        let mut ui = simulator(&app);
        assert!(ui.find("Workloads").is_err(), "collapsed: icons only");
        let icon = ui.find(selector::id(nav::collapsed_id("Workloads"))).expect("the group's icon").bounds();
        assert!(icon.x >= left && icon.x + icon.width <= left + SIDEBAR_COLLAPSED_WIDTH);
    }
    // A group's icon opens its kinds as a menu beside it.
    drive(&mut app, |ui| ui.click(selector::id(nav::collapsed_id("Workloads"))).map(drop));
    assert_eq!(app.shell.group_menu, Some(Section::Workloads));
    assert!(shows(&app, "Pods") && shows(&app, "Deployments"));
    drive(&mut app, |ui| ui.click("Pods").map(drop));
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    assert_eq!(app.shell.group_menu, None, "choosing a kind closes the menu");
    assert_eq!(app.window_title(), "fake \u{b7} Pods");
    // An item's icon goes to its view.
    drive(&mut app, |ui| ui.click(selector::id(nav::collapsed_id("Overview"))).map(drop));
    assert_eq!(app.tab(id).unwrap().section, Section::Cluster);

    drive(&mut app, |ui| ui.click(selector::id("window-close")).map(drop));
    ctrl(&mut app, "b");
    assert!(!app.settings.sidebar_collapsed);
    assert!(shows(&app, "Workloads"));

    // Width and collapsed state are part of the settings that are saved.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    app.settings.sidebar_collapsed = true;
    app.settings.save(&path).unwrap();
    let loaded = plancia_core::Settings::load(&path).settings;
    assert_eq!((loaded.sidebar_width, loaded.sidebar_collapsed), (208, true));
}

#[test]
fn the_left_menu_is_walked_with_the_keyboard() {
    let runtime = Runtime::new().unwrap();
    let (_server, mut app, id) = connected(&runtime);
    // Rows: Overview, Nodes, Workloads (open: Pods, ...), Config, ...
    // Opening the cluster left focus on the cluster bar; Tab moves on.
    named(&mut app, Named::Tab);
    assert!(app.shows_ring(LEFT_MENU));
    assert_eq!(app.shell.nav_cursor, Some(0), "on the current item: Overview");
    named(&mut app, Named::ArrowDown);
    named(&mut app, Named::ArrowDown);
    assert_eq!(app.shell.nav_cursor, Some(2), "Workloads");
    // Left closes the open group; Right opens it again and then steps in.
    named(&mut app, Named::ArrowLeft);
    assert!(!app.settings.is_sidebar_open("workloads"));
    named(&mut app, Named::ArrowRight);
    assert!(app.settings.is_sidebar_open("workloads"));
    named(&mut app, Named::ArrowRight);
    assert_eq!(app.shell.nav_cursor, Some(3), "Pods");
    // Enter opens the view; the ring stays.
    named(&mut app, Named::Enter);
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    assert_eq!(app.tab(id).unwrap().browser.current_kind().unwrap().kind, "Pod");
    assert!(app.shows_ring(LEFT_MENU));
    assert_eq!(app.window_title(), "fake \u{b7} Pods");
    // Left on an item moves to its group.
    named(&mut app, Named::ArrowLeft);
    assert_eq!(app.shell.nav_cursor, Some(2));

    // A click in the menu keeps focus there but hides the ring.
    drive(&mut app, |ui| ui.click("Nodes").map(drop));
    assert!(app.shell.focus.is_current(LEFT_MENU) && !app.shows_ring(LEFT_MENU));

    // Tab goes on to the regions of the resource view, F6 too, and round.
    named(&mut app, Named::Tab);
    named(&mut app, Named::F6);
    assert!(app.shell.focus.is_current(TABLE));
    key(&mut app, Key::Named(Named::Tab), Modifiers::SHIFT);
    key(&mut app, Key::Named(Named::Tab), Modifiers::SHIFT);
    assert!(app.shell.focus.is_current(LEFT_MENU));
}

/// Plain letters, the slash and the arrow keys are left alone while a
/// table has focus or a field is being typed in: they are not the
/// shell's.
#[test]
fn the_shell_does_not_swallow_keys_that_are_not_its_own() {
    let runtime = Runtime::new().unwrap();
    let (_server, mut app, id) = connected(&runtime);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    app.shell.focus.keyboard(TABLE);
    let before = (app.active, app.tab(id).unwrap().section, app.settings.clone(), app.menu, app.dialog);
    for c in ["l", "s", "e", "/", "b", "q", "1", ","] {
        key(&mut app, Key::Character(c.into()), Modifiers::empty());
    }
    for name in [Named::ArrowDown, Named::ArrowUp, Named::Enter, Named::Space] {
        named(&mut app, name);
    }
    let after = (app.active, app.tab(id).unwrap().section, app.settings.clone(), app.menu, app.dialog);
    assert_eq!(before, after);
    assert!(app.shell.focus.is_current(TABLE));
    assert_eq!(app.shell.cluster_cursor, None);

    // The reserved shortcuts are kept free: the shell does nothing.
    key(&mut app, Key::Character("N".into()), Modifiers::CTRL | Modifiers::SHIFT);
    ctrl(&mut app, "k");
    ctrl(&mut app, "f");
    let reserved = (app.active, app.tab(id).unwrap().section, app.settings.clone(), app.menu, app.dialog);
    assert_eq!(before, reserved);
    assert!(!app.shell.shortcuts);

    // A key a text field took does not move the cluster bar's cursor.
    app.shell.focus.keyboard(CLUSTER_BAR);
    let _ = app.update(Message::Shell(Msg::Key(Key::Named(Named::ArrowDown), Modifiers::empty(), true)));
    assert_eq!(app.shell.cluster_cursor, None);
}

#[test]
fn the_shortcuts_list_shows_the_registry() {
    let mut app = app_with(&["first.yaml"]);
    ctrl(&mut app, "/");
    assert!(app.shell.shortcuts);
    assert!(shows(&app, "Keyboard shortcuts"));
    for shortcut in crate::keys::SHORTCUTS {
        assert!(shows(&app, shortcut.label), "{}", shortcut.label);
    }
    // Shortcuts are drawn as key caps: one cap per key.
    assert!(shows(&app, "Ctrl") && shows(&app, "Tab"));
    // While it is open the keys behind it do nothing; Escape closes it.
    ctrl(&mut app, "b");
    assert!(!app.settings.sidebar_collapsed);
    named(&mut app, Named::Escape);
    assert!(!app.shell.shortcuts);
    // It is also in the Help menu, with its shortcut.
    drive(&mut app, |ui| ui.click("Help").map(drop));
    assert!(shows(&app, "Ctrl+/"));
    drive(&mut app, |ui| ui.click("Keyboard shortcuts").map(drop));
    assert!(app.shell.shortcuts);
    assert_eq!(app.menu, None);
}

#[test]
fn the_window_title_names_the_cluster_and_the_view() {
    let runtime = Runtime::new().unwrap();
    let (_server, mut app, id) = connected(&runtime);
    assert_eq!(app.window_title(), "fake \u{b7} Overview");
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    assert_eq!(app.window_title(), "fake \u{b7} Helm");
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    assert_eq!(app.window_title(), "fake \u{b7} Pods", "the kind on screen, by its menu name");
    assert!(shows(&app, "fake \u{b7} Pods"), "the title bar shows it");
    let _ = app.update(Message::ShowCatalog);
    assert_eq!(app.window_title(), "Plancia");
}

/// The Cluster menu holds the commands of the cluster on screen.
#[test]
fn the_cluster_menu_acts_on_the_cluster_on_screen() {
    let mut app = app_with(&["first.yaml"]);
    drive(&mut app, |ui| ui.click("Cluster").map(drop));
    assert_eq!(app.menu, Some(2));
    assert!(shows(&app, "Reconnect") && shows(&app, "Disconnect and close") && shows(&app, "Add to favourites"));
    // Without a cluster on screen its commands are disabled.
    drive(&mut app, |ui| ui.click("Disconnect and close").map(drop));
    assert_eq!(app.menu, Some(2));
    let _ = app.update(Message::Menu(None));

    let id = open(&mut app, "alpha");
    drive(&mut app, |ui| ui.click("Cluster").map(drop));
    drive(&mut app, |ui| ui.click("Add to favourites").map(drop));
    assert!(app.is_favourite("alpha"));
    drive(&mut app, |ui| ui.click("Cluster").map(drop));
    assert!(shows(&app, "Remove from favourites"));
    drive(&mut app, |ui| ui.click("Disconnect and close").map(drop));
    assert!(app.tab(id).is_none());
    assert_eq!(app.cluster_tiles(), [("alpha", true)], "a favourite keeps its tile when closed");
}

/// In a dialog Left and Right move between the buttons of its bottom row;
/// focus starts on Close, so Enter closes unless the user moved.
#[test]
fn dialog_buttons_are_walked_with_the_keyboard() {
    let mut app = app_with(&["first.yaml"]);
    named(&mut app, Named::Tab);

    // About has [Copy source link, Close]; opened from the keyboard, the
    // ring is on Close.
    let _ = app.update(Message::ShowDialog(Some(crate::app::Dialog::About)));
    named(&mut app, Named::ArrowRight);
    assert_eq!(app.shell.dialog_button, Some(1), "focus starts on Close and Right stops there");
    assert!(app.dialog_ring(1) && !app.dialog_ring(0));
    named(&mut app, Named::ArrowLeft);
    assert!(app.dialog_ring(0), "Left moves to Copy source link");
    // Enter runs the focused button: copying leaves the dialog open.
    named(&mut app, Named::Enter);
    assert_eq!(app.dialog, Some(crate::app::Dialog::About));
    named(&mut app, Named::ArrowRight);
    named(&mut app, Named::Enter);
    assert_eq!(app.dialog, None, "Enter on Close closes");
    named(&mut app, Named::ArrowDown);
    assert!(app.shell.focus.is_current(CLUSTER_BAR), "focus is back where it was");

    // Enter straight after opening is Close: nothing else runs.
    let _ = app.update(Message::ShowDialog(Some(crate::app::Dialog::About)));
    named(&mut app, Named::Enter);
    assert_eq!(app.dialog, None);

    // Settings: Enter in its text field belongs to the field.
    let _ = app.update(Message::ShowDialog(Some(crate::app::Dialog::Settings)));
    let _ = app.update(Message::Shell(Msg::Key(Key::Named(Named::Enter), Modifiers::empty(), true)));
    assert_eq!(app.dialog, Some(crate::app::Dialog::Settings));
    named(&mut app, Named::Enter);
    assert_eq!(app.dialog, None, "Enter outside a field presses Done");

    // Opened with the pointer, a dialog shows no ring until a key is used.
    drive(&mut app, |ui| ui.click("Help").map(drop));
    drive(&mut app, |ui| ui.click("Keyboard shortcuts").map(drop));
    assert!(app.shell.shortcuts && !app.dialog_ring(0));
    named(&mut app, Named::ArrowLeft);
    assert!(app.dialog_ring(0));
    named(&mut app, Named::Enter);
    assert!(!app.shell.shortcuts);
}
