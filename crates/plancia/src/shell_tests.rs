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
    // Every cluster of the catalog has a tile, in kubeconfig order, and
    // the bar's own buttons are there.
    let plain = |contexts: [&'static str; 4]| contexts.map(|context| (context, false));
    assert_eq!(app.cluster_tiles(), plain(["alpha", "shared", "beta", "orphan"]));
    let mut ui = simulator(&app);
    for id in [chrome::RAIL_HOME_ID, chrome::RAIL_ADD_ID, chrome::RAIL_SETTINGS_ID] {
        assert!(ui.find(selector::id(id)).is_ok(), "{id}");
    }
    drop(ui);

    // Favourites come first, then the others, open or not, both in
    // kubeconfig order.
    let _ = app.update(Message::ToggleFavourite("beta".into()));
    open(&mut app, "shared");
    open(&mut app, "alpha");
    assert_eq!(app.cluster_tiles(), [("beta", true), ("alpha", false), ("shared", false), ("orphan", false)]);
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
    for _ in 0..6 {
        named(&mut app, Named::ArrowDown);
    }
    assert_eq!(app.shell.cluster_cursor, Some(3));
    for _ in 0..6 {
        named(&mut app, Named::ArrowUp);
    }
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
    assert_eq!(app.shell.group_menu, Some(Section::Workloads.into()));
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
    // (The slash is the resource view's: it goes to the filter.)
    for c in ["l", "s", "e", "b", "q", "1", ","] {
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
    assert_eq!(app.cluster_tiles(), [("alpha", true), ("shared", false)], "closing leaves the tiles");
}

/// In a dialog Left and Right move between the buttons of its bottom row;
/// focus starts on Close, so Enter closes unless the user moved.
/// Settings says how many runs of an automation go at the same time:
/// the choice reaches the open clusters and the next ones.
#[test]
fn the_settings_choose_how_many_automation_runs_go_at_a_time() {
    let runtime = Runtime::new().unwrap();
    let (_server, mut app, id) = connected(&runtime);
    assert_eq!((app.settings.automation_runs, app.tab(id).unwrap().automations.limit), (4, 4));
    let _ = app.update(Message::ShowDialog(Some(crate::app::Dialog::Settings)));
    assert!(shows(&app, "Automations"));
    assert!(shows(&app, "An automation started on several resources runs on 4 at a time; the others wait their turn."));
    assert!(shows(&app, "Runs at a time"));
    drive(&mut app, |ui| ui.click("8").map(drop));
    assert_eq!((app.settings.automation_runs, app.tab(id).unwrap().automations.limit), (8, 8));
    // A number written by hand in the file is brought within range.
    let _ = app.update(Message::SetAutomationRuns(400));
    assert_eq!(app.tab(id).unwrap().automations.limit, 16);
}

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

fn cluster(message: crate::clusters::ClusterMsg) -> Message {
    Message::Shell(Msg::Cluster(message))
}

/// The y of each of these labels on screen, in the order given.
fn heights(app: &App, labels: &[&str]) -> Vec<f32> {
    let mut ui = simulator(app);
    labels.iter().map(|label| ui.find(*label).unwrap_or_else(|_| panic!("{label} is shown")).bounds().y).collect()
}

/// The menu of a tile: connect, favourite, arrange, rename, settings and,
/// apart, hide.
#[test]
fn a_tile_has_a_menu_in_the_order_of_the_design() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let _ = app.update(Message::RailMenu(Some("shared".into())));
    let rows = ["Connect", "Add to favourites", "Move up", "Move down", "Rename", "Settings", "Hide"];
    let ys = heights(&app, &rows);
    assert!(ys.windows(2).all(|pair| pair[0] < pair[1]), "top to bottom: {ys:?}");
    // Hide stands apart, after a separator: the gap before it is wider.
    let step = ys[5] - ys[4];
    assert!(ys[6] - ys[5] > step, "{ys:?}");

    // An open cluster disconnects instead; a favourite leaves the favourites.
    let _ = app.update(Message::ToggleFavourite("shared".into()));
    open(&mut app, "shared");
    let _ = app.update(Message::RailMenu(Some("shared".into())));
    assert!(shows(&app, "Disconnect") && shows(&app, "Remove from favourites"));
    // The only favourite has nowhere to move: both rows do nothing.
    drive(&mut app, |ui| ui.click("Move down").map(drop));
    assert_eq!(app.rail_menu.as_deref(), Some("shared"), "a disabled row leaves the menu open");
    assert!(app.settings.cluster_order.is_empty());

    // The menu key opens the menu of the tile the keyboard is on.
    let _ = app.update(Message::RailMenu(None));
    let _ = app.update(Message::ShowCatalog);
    named(&mut app, Named::Tab);
    named(&mut app, Named::ArrowDown);
    named(&mut app, Named::ContextMenu);
    assert_eq!(app.rail_menu.as_deref(), Some("alpha"));
}

#[test]
fn a_cluster_is_renamed_in_the_settings_only() {
    use crate::clusters::{ClusterDialog, ClusterMsg};
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let before = std::fs::read(fixture("first.yaml")).unwrap();
    let _ = app.update(Message::RailMenu(Some("alpha".into())));
    drive(&mut app, |ui| ui.click("Rename").map(drop));
    assert_eq!(app.rail_menu, None);
    assert!(matches!(app.shell.cluster_dialog, Some(ClusterDialog::Edit { full: false, .. })));
    assert!(shows(&app, "Rename cluster") && shows(&app, "Short name"));

    // Focus starts on Cancel: Enter outside a field changes nothing.
    let _ = app.update(cluster(ClusterMsg::Name("Nope".into())));
    named(&mut app, Named::Enter);
    assert_eq!(app.shell.cluster_dialog, None);
    assert_eq!(app.cluster_label("alpha"), "alpha");

    // A name and a short name of two letters at most.
    let _ = app.update(cluster(ClusterMsg::Edit("alpha".into(), false)));
    let _ = app.update(cluster(ClusterMsg::Name("Production".into())));
    let _ = app.update(cluster(ClusterMsg::Short("P1x".into())));
    drive(&mut app, |ui| ui.click("Save").map(drop));
    assert_eq!(app.shell.cluster_dialog, None);
    assert_eq!(app.cluster_label("alpha"), "Production");
    assert_eq!(app.cluster_short("alpha").as_deref(), Some("P1"));
    assert_eq!(app.settings.clusters.len(), 1);
    assert_eq!(app.settings.clusters[0].kubeconfig, fixture("first.yaml"));
    // The tile shows the short name and keeps its id; the title uses the name.
    assert!(shows(&app, "P1") && !shows(&app, "AL"));
    let id = open(&mut app, "alpha");
    assert_eq!(app.window_title(), "Production \u{b7} Overview");
    assert_eq!(app.tab(id).unwrap().context, "alpha", "the context is what it was");
    drive(&mut app, |ui| ui.click(selector::id(chrome::RAIL_HOME_ID)).map(drop));
    drive(&mut app, |ui| ui.click(selector::id(chrome::rail_item_id("alpha"))).map(drop));
    assert_eq!(app.active, Active::Cluster(id));

    // Without a short name the tile shows the initials of the new name.
    let _ = app.update(cluster(ClusterMsg::Edit("alpha".into(), false)));
    let _ = app.update(cluster(ClusterMsg::Short(String::new())));
    let _ = app.update(cluster(ClusterMsg::Save));
    assert!(shows(&app, "PR"));
    // Emptying the name gives the context name back; Escape cancels.
    let _ = app.update(cluster(ClusterMsg::Edit("alpha".into(), false)));
    let _ = app.update(cluster(ClusterMsg::Name("Other".into())));
    named(&mut app, Named::Escape);
    assert_eq!(app.shell.cluster_dialog, None);
    assert_eq!(app.cluster_label("alpha"), "Production");
    let _ = app.update(cluster(ClusterMsg::Edit("alpha".into(), false)));
    let _ = app.update(cluster(ClusterMsg::Name("  ".into())));
    let _ = app.update(cluster(ClusterMsg::Save));
    assert_eq!(app.cluster_label("alpha"), "alpha");
    assert!(app.settings.clusters.is_empty());
    assert_eq!(std::fs::read(fixture("first.yaml")).unwrap(), before, "the kubeconfig is untouched");
}

#[test]
fn a_cluster_has_its_own_small_settings() {
    use crate::clusters::ClusterMsg;
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let _ = app.update(Message::RailMenu(Some("beta".into())));
    drive(&mut app, |ui| ui.click("Settings").map(drop));
    assert_eq!(app.dialog, None, "not the app's Settings");
    for shown in ["Settings of beta", "Name", "Short name", "Favourite", "Context", "Server", "Kubeconfig"] {
        assert!(shows(&app, shown), "{shown}");
    }
    let _ = app.update(cluster(ClusterMsg::Name("Staging".into())));
    // Favourite is a checkbox with its word at its right: no Yes and No.
    assert!(!shows(&app, "Yes") && !shows(&app, "No"));
    drive(&mut app, |ui| ui.click("Favourite").map(drop));
    assert!(matches!(app.shell.cluster_dialog, Some(crate::clusters::ClusterDialog::Edit { favourite: true, .. })));
    assert!(!app.is_favourite("beta"), "nothing changes before Save");
    // Right moves from Cancel to Save, Enter runs it.
    named(&mut app, Named::ArrowRight);
    named(&mut app, Named::Enter);
    assert_eq!(app.shell.cluster_dialog, None);
    assert!(app.is_favourite("beta"));
    assert_eq!(app.cluster_label("beta"), "Staging");
    assert_eq!(app.cluster_tiles()[0], ("beta", true));
}

#[test]
fn hiding_a_cluster_hides_that_one_and_leaves_its_file_alone() {
    use crate::clusters::ClusterMsg;
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let files = [fixture("first.yaml"), fixture("second.yaml")];
    let before: Vec<Vec<u8>> = files.iter().map(|file| std::fs::read(file).unwrap()).collect();

    let id = open(&mut app, "alpha");
    let _ = app.update(Message::RailMenu(Some("alpha".into())));
    // No question: it is hidden at once, and the toast takes it back.
    drive(&mut app, |ui| ui.click("Hide").map(drop));
    assert_eq!(app.shell.cluster_dialog, None);
    assert!(app.catalog.get("alpha").is_none());
    assert!(shows(&app, "alpha is hidden"));
    drive(&mut app, |ui| ui.click("Undo").map(drop));
    assert!(app.settings.hidden.is_empty() && app.shell.toasts.is_empty());
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&files)));
    assert!(app.catalog.get("alpha").is_some(), "Undo shows it again");
    assert!(app.tab(id).is_none(), "its tab stays closed");
    // Hidden again, and left hidden.
    let id = open(&mut app, "alpha");
    let _ = app.update(cluster(ClusterMsg::Hide("alpha".into())));
    assert!(app.catalog.get("alpha").is_none());
    assert!(app.tab(id).is_none(), "its tab is closed");
    assert_eq!(app.cluster_tiles().iter().map(|(c, _)| *c).collect::<Vec<_>>(), ["shared", "beta", "orphan"]);
    assert!(app.settings.is_hidden(&fixture("first.yaml"), "alpha"));
    // A reload of the kubeconfig keeps it hidden.
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&files)));
    assert!(app.catalog.get("alpha").is_none());

    // Settings lists it, with a way back, once the toast is gone.
    let toast = app.shell.toasts.shown()[0].id;
    let _ = app.update(cluster(ClusterMsg::DismissToast(toast)));
    let _ = app.update(Message::ShowDialog(Some(crate::app::Dialog::Settings)));
    assert!(shows(&app, "Hidden clusters") && shows(&app, "alpha"));
    drive(&mut app, |ui| ui.click("Show").map(drop));
    assert!(app.settings.hidden.is_empty());
    assert!(!shows(&app, "Hidden clusters"));
    let _ = app.update(Message::ShowDialog(None));
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&files)));
    assert!(app.catalog.get("alpha").is_some());

    // A cluster of a file added in Plancia is hidden the same way: that
    // one, and the others of the file stay.
    app.settings.kubeconfigs = vec![fixture("second.yaml")];
    let beta = open(&mut app, "beta");
    let _ = app.update(cluster(ClusterMsg::Hide("beta".into())));
    assert_eq!(app.settings.kubeconfigs, [fixture("second.yaml")], "the file is still read");
    assert!(app.tab(beta).is_none());
    assert!(app.catalog.get("beta").is_none() && app.catalog.get("orphan").is_some());
    // The file forgotten in Settings and added back: its clusters are
    // there once each, and the hidden one is still hidden.
    let _ = app.update(Message::RemoveKubeconfig(fixture("second.yaml")));
    assert!(app.settings.kubeconfigs.is_empty());
    app.settings.kubeconfigs = vec![fixture("second.yaml")];
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&files)));
    let listed: Vec<&str> = app.catalog.entries().iter().map(|entry| entry.context.as_str()).collect();
    assert_eq!(listed, ["alpha", "shared", "orphan"]);
    assert!(app.settings.is_hidden(&fixture("second.yaml"), "beta"));

    for (file, before) in files.iter().zip(before) {
        assert_eq!(std::fs::read(file).unwrap(), before, "{} is untouched", file.display());
    }
}

#[test]
fn tiles_are_arranged_within_their_group_and_the_order_is_kept() {
    use crate::clusters::ClusterMsg;
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let order = |app: &App| app.cluster_tiles().iter().map(|(c, _)| c.to_string()).collect::<Vec<_>>();
    assert_eq!(order(&app), ["alpha", "shared", "beta", "orphan"]);
    assert!(!app.can_move_cluster("alpha", true) && app.can_move_cluster("alpha", false));
    assert!(!app.can_move_cluster("orphan", false));

    let _ = app.update(cluster(ClusterMsg::Move("beta".into(), true)));
    assert_eq!(order(&app), ["alpha", "beta", "shared", "orphan"]);
    let _ = app.update(cluster(ClusterMsg::Move("alpha".into(), true)));
    assert_eq!(order(&app), ["alpha", "beta", "shared", "orphan"], "the first stays first");
    assert_eq!(app.settings.cluster_order.len(), 4);
    assert_eq!(app.settings.cluster_order[1].context, "beta");

    // From the menu.
    let _ = app.update(Message::RailMenu(Some("orphan".into())));
    drive(&mut app, |ui| ui.click("Move up").map(drop));
    assert_eq!(order(&app), ["alpha", "beta", "orphan", "shared"]);
    assert_eq!(app.rail_menu, None);

    // Favourites are a group of their own: a tile does not cross the divider.
    let _ = app.update(Message::ToggleFavourite("orphan".into()));
    let _ = app.update(Message::ToggleFavourite("alpha".into()));
    assert_eq!(order(&app), ["alpha", "orphan", "beta", "shared"]);
    assert!(!app.can_move_cluster("beta", true) && !app.can_move_cluster("orphan", false));
    let _ = app.update(cluster(ClusterMsg::Move("orphan".into(), true)));
    assert_eq!(order(&app), ["orphan", "alpha", "beta", "shared"]);

    // Ctrl+1 follows the order on screen, and a reload keeps it.
    ctrl(&mut app, "1");
    assert_eq!(app.active_tab().unwrap().context, "orphan");
    let files = [fixture("first.yaml"), fixture("second.yaml")];
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&files)));
    assert_eq!(order(&app), ["orphan", "alpha", "beta", "shared"]);
}

/// Before a cluster says what it serves, or when it never answers, the
/// left menu lists the usual kinds with the icons they always have.
#[test]
fn the_kinds_of_a_cluster_that_did_not_answer_keep_their_icons() {
    use plancia_ui::nav::{NavChild, NavNode};
    let mut app = app_with(&["first.yaml"]);
    let id = open(&mut app, "alpha");
    let error = plancia_core::SessionError::Unreachable {
        server: "https://127.0.0.1:1".into(),
        message: "Connection refused".into(),
    };
    let _ = app.update(Message::Connected(id, app.pending_request(id), Err(error)));
    let nodes = app.sidebar_nodes(app.tab(id).unwrap());
    let mut kinds = 0;
    for node in &nodes {
        let NavNode::Group(group) = node else { continue };
        for child in &group.children {
            if let NavChild::Item(item) = child {
                kinds += 1;
                assert!(item.icon.is_some(), "{} has no icon", item.label);
            }
        }
    }
    assert!(kinds >= 7, "the open group lists its kinds: {kinds}");
}

/// A shortcut of the app closes an open menu of the shell and then runs,
/// as it does over a pop-up of the resource view. A dialog keeps the keys.
#[test]
fn a_shortcut_closes_an_open_menu_and_runs() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let alpha = open(&mut app, "alpha");
    open(&mut app, "beta");

    // The menus of the title bar.
    drive(&mut app, |ui| ui.click("File").map(drop));
    assert_eq!(app.menu, Some(0));
    ctrl(&mut app, "b");
    assert_eq!(app.menu, None);
    assert!(app.settings.sidebar_collapsed, "Ctrl+B ran");
    assert!(!app.shell.focus.in_popup(), "focus left the menu");

    // The menu of a tile.
    let _ = app.update(Message::RailMenu(Some("beta".into())));
    ctrl(&mut app, "1");
    assert_eq!(app.rail_menu, None);
    assert_eq!(app.active, Active::Cluster(alpha), "Ctrl+1 opened the first tile");
    let _ = app.update(Message::RailMenu(Some("alpha".into())));
    key(&mut app, Key::Named(Named::Tab), Modifiers::CTRL);
    assert_eq!(app.rail_menu, None);
    assert_eq!(app.active_tab().unwrap().context, "beta", "Ctrl+Tab went to the next cluster");

    // The menu of a group of the collapsed left menu.
    let _ = app.update(Message::Shell(Msg::GroupMenu(Some(Section::Workloads.into()))));
    assert!(app.shell.group_menu.is_some());
    ctrl(&mut app, "/");
    assert_eq!(app.shell.group_menu, None);
    assert!(app.shell.shortcuts, "Ctrl+/ opened the list of shortcuts");

    // Plain keys and Tab stay in an open menu; a dialog swallows shortcuts.
    ctrl(&mut app, "b");
    assert!(app.settings.sidebar_collapsed, "the dialog kept Ctrl+B");
    named(&mut app, Named::Escape);
    drive(&mut app, |ui| ui.click("View").map(drop));
    named(&mut app, Named::Tab);
    key(&mut app, Key::Character("b".into()), Modifiers::empty());
    assert_eq!(app.menu, Some(1), "Tab and letters do not close the menu");
}

/// Under Custom Resources every API group is a group of its own: closed
/// at first, opened and closed one by one, remembered in the settings,
/// and opened by going to one of its kinds.
#[test]
fn api_groups_of_custom_resources_open_and_close_on_their_own() {
    use plancia_ui::nav::{NavChild, NavNode};

    use crate::sidebar::subgroup_key;
    let runtime = Runtime::new().unwrap();
    let (_server, mut app, id) = connected(&runtime);
    let section = Section::CustomResources;
    let catalog = app.tab(id).unwrap().browser.catalog().unwrap().clone();
    let groups = section.kinds(&catalog);
    assert!(!groups.is_empty() && groups.iter().all(|group| !group.title.is_empty()), "titled sets of kinds");
    let first = &groups[0];
    let (first_label, first_kind) = first.kinds[0].clone();
    let key = subgroup_key(section, &first.title);
    assert_eq!(key, format!("custom-resources/{}", first.title));

    // The inner groups of the section as (title, open, count, holds the selection).
    let inner = |app: &App| -> Vec<(String, bool, Option<usize>, bool)> {
        let nodes = app.sidebar_nodes(app.tab(id).unwrap());
        let found = nodes.iter().find_map(|node| match node {
            NavNode::Group(group) if group.label == section.label() => Some(group),
            _ => None,
        });
        found
            .expect("the section")
            .children
            .iter()
            .filter_map(|child| match child {
                NavChild::Group(group) => Some((group.label.clone(), group.open, group.count, group.holds_selection())),
                _ => None,
            })
            .collect()
    };

    // The section open: one closed group per API group, with its count.
    let _ = app.update(Message::ToggleGroup(section));
    assert!(app.settings.is_sidebar_open(section.key()));
    let shown = inner(&app);
    assert_eq!(shown.len(), groups.len());
    for (group, (title, open, count, _)) in groups.iter().zip(&shown) {
        assert_eq!((title, *open, *count), (&group.title, false, Some(group.kinds.len())));
    }
    assert!(shows(&app, &first.title) && !shows(&app, &first_label));

    // A press opens that one only, and the settings remember it.
    drive(&mut app, |ui| ui.click(first.title.as_str()).map(drop));
    assert!(app.settings.is_sidebar_open(&key));
    assert!(app.settings.sidebar_open.contains(&key), "kept with the other open groups");
    assert!(shows(&app, &first_label));
    assert_eq!(inner(&app).iter().filter(|(_, open, ..)| *open).count(), 1);
    drive(&mut app, |ui| ui.click(first.title.as_str()).map(drop));
    assert!(!app.settings.is_sidebar_open(&key) && !shows(&app, &first_label));

    // Going to a kind opens its group; closed again, the group shows that
    // it holds the current kind.
    let _ = app.update(Message::OpenKind(id, section, first_kind.clone()));
    assert!(app.settings.is_sidebar_open(&key), "going to a kind opens its group");
    assert_eq!(app.tab(id).unwrap().browser.current_kind(), Some(&first_kind));
    let _ = app.update(Message::Shell(Msg::ToggleSubgroup(key.clone())));
    assert_eq!(inner(&app)[0], (first.title.clone(), false, Some(first.kinds.len()), true));

    // The keyboard: Right opens the group under the cursor, Left closes it.
    app.shell.focus.keyboard(LEFT_MENU);
    let nodes = app.sidebar_nodes(app.tab(id).unwrap());
    app.shell.nav_cursor = nav::selected_row(&nodes);
    drop(nodes);
    named(&mut app, Named::ArrowRight);
    assert!(app.settings.is_sidebar_open(&key), "Right opens it");
    named(&mut app, Named::ArrowLeft);
    assert!(!app.settings.is_sidebar_open(&key), "Left closes it");
    assert!(app.shows_ring(LEFT_MENU));

    // The settings file keeps the open groups across a restart.
    let _ = app.update(Message::Shell(Msg::ToggleSubgroup(key.clone())));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    app.settings.save(&path).unwrap();
    let loaded = plancia_core::Settings::load(&path).settings;
    assert!(loaded.is_sidebar_open(&key) && loaded.is_sidebar_open(section.key()));

    // Collapsed, the section's menu lists the API groups as sections.
    let _ = app.update(Message::Shell(Msg::ToggleSidebar));
    let _ = app.update(Message::Shell(Msg::GroupMenu(Some(section.into()))));
    for group in &groups {
        assert!(shows(&app, &group.title), "{} heads its kinds in the menu", group.title);
        assert!(shows(&app, &group.kinds[0].0));
    }
}

/// Do what the app's runtime would with a task, one step deep: what it
/// produces is delivered, and what that starts in turn is handed back.
fn deliver(runtime: &Runtime, app: &mut App, task: iced::Task<Message>) -> Vec<iced::Task<Message>> {
    use iced::futures::StreamExt;
    let mut next = Vec::new();
    let Some(mut stream) = iced_test::runtime::task::into_stream(task) else { return next };
    while let Some(action) = runtime.block_on(stream.next()) {
        if let iced_test::runtime::Action::Output(message) = action {
            next.push(app.update(message));
        }
    }
    next
}

/// A press of the right button where `text` is shown.
fn right_click(app: &mut App, text: &str) {
    use iced::mouse;
    let mut ui = simulator(app);
    let at = ui.find(text).unwrap_or_else(|_| panic!("{text} is shown")).bounds().center();
    ui.point_at(at);
    let _ = ui.simulate([
        iced::Event::Mouse(mouse::Event::CursorMoved { position: at }),
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
    ]);
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        let _ = app.update(message);
    }
}

/// Copies of the two fixture kubeconfigs in a folder of their own, and
/// the app reading them: what is removed is removed from the copies.
fn app_on_copies() -> (tempfile::TempDir, [PathBuf; 2], App) {
    let dir = tempfile::tempdir().unwrap();
    let files = ["first.yaml", "second.yaml"].map(|name| {
        let copy = dir.path().join(name);
        std::fs::copy(fixture(name), &copy).unwrap();
        copy
    });
    let app = App::with_catalog(Catalog::from_paths(&files));
    (dir, files, app)
}

/// The menu of a cluster ends with the row that takes it out of its
/// kubeconfig file, and opens with the right button on the Clusters
/// page and on the Fleet page as it does on the tile.
#[test]
fn the_cluster_menu_opens_wherever_clusters_are_listed() {
    use crate::clusters::REMOVE_ENTRY;
    let (_dir, _files, mut app) = app_on_copies();
    let _ = app.update(Message::RailMenu(Some("beta".into())));
    let ys = heights(&app, &["Settings", "Hide", REMOVE_ENTRY]);
    assert!(ys[0] < ys[1] && ys[1] < ys[2], "last, under Hide: {ys:?}");
    assert_eq!(app.shell.cluster_menu_at, None, "beside its tile");
    let _ = app.update(Message::RailMenu(None));

    // A row of the Clusters page: the menu is where the pointer was.
    assert!(!shows(&app, REMOVE_ENTRY));
    right_click(&mut app, "https://beta.example.test:6443");
    assert_eq!(app.rail_menu.as_deref(), Some("beta"));
    let at = app.shell.cluster_menu_at.expect("at the pointer");
    assert!(at.x > CLUSTER_BAR_WIDTH && at.y > TITLE_BAR, "{at:?}");
    assert!(shows(&app, "Connect") && shows(&app, REMOVE_ENTRY));
    // Its row keeps the fill it has under the pointer, and no other.
    assert!(app.cluster_menu_over("beta") && !app.cluster_menu_over("alpha"));
    // The press did not open the cluster under it.
    assert!(app.tabs.is_empty());
    // A row of it acts on that cluster and closes it.
    drive(&mut app, |ui| ui.click("Rename").map(drop));
    assert_eq!(app.rail_menu, None);
    assert!(
        matches!(&app.shell.cluster_dialog, Some(crate::clusters::ClusterDialog::Edit { context, .. }) if context == "beta")
    );
    named(&mut app, Named::Escape);

    // A card of the Fleet page.
    open(&mut app, "alpha");
    let _ = app.update(Message::Fleet(crate::fleet::Event::Show));
    right_click(&mut app, "alpha");
    assert_eq!(app.rail_menu.as_deref(), Some("alpha"));
    assert!(app.shell.cluster_menu_at.is_some() && shows(&app, "Disconnect") && shows(&app, REMOVE_ENTRY));
    assert!(app.cluster_menu_over("alpha"));
    // The tile's own menu is beside the tile again.
    let _ = app.update(Message::RailMenu(Some("alpha".into())));
    assert_eq!(app.shell.cluster_menu_at, None);
    assert!(!app.cluster_menu_over("alpha"));

    // The first cluster cannot move up and the last cannot move down:
    // those rows are off, and a press on one leaves the menu open.
    let order: Vec<String> = app.cluster_tiles().iter().map(|(context, _)| context.to_string()).collect();
    let (first, last) = (order.first().unwrap(), order.last().unwrap());
    assert!(!app.can_move_cluster(first, true) && app.can_move_cluster(first, false));
    assert!(app.can_move_cluster(last, true) && !app.can_move_cluster(last, false));
    for (context, off, on) in [(first, "Move up", "Move down"), (last, "Move down", "Move up")] {
        let _ = app.update(Message::RailMenu(Some(context.clone())));
        drive(&mut app, |ui| ui.click(off).map(drop));
        assert_eq!(app.rail_menu.as_ref(), Some(context), "{off} is off for {context}");
        drive(&mut app, |ui| ui.click(on).map(drop));
        assert_eq!(app.rail_menu, None, "{on} moved {context}");
    }
    assert_eq!(app.settings.cluster_order.len(), order.len());
}

/// "Remove from kubeconfig" says what goes and what stays, changes
/// nothing until it is confirmed, and then edits the file the cluster
/// comes from and no other.
#[test]
fn a_cluster_is_removed_from_the_kubeconfig_file_it_comes_from() {
    use crate::clusters::{ClusterDialog, ClusterMsg, REMOVE_ENTRY, REMOVE_ENTRY_ACTION, REMOVE_ENTRY_LOSS};
    let runtime = Runtime::new().unwrap();
    let (_dir, files, mut app) = app_on_copies();
    let before: Vec<String> = files.iter().map(|file| std::fs::read_to_string(file).unwrap()).collect();
    let id = open(&mut app, "alpha");
    let _ = app.update(Message::ShowCatalog);

    let _ = app.update(Message::RailMenu(Some("alpha".into())));
    let mut ui = simulator(&app);
    ui.click(REMOVE_ENTRY).expect("the row");
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        let task = app.update(message);
        deliver(&runtime, &mut app, task);
    }
    assert!(matches!(app.shell.cluster_dialog, Some(ClusterDialog::RemoveEntry { .. })));
    for said in [
        "Remove alpha from its kubeconfig?",
        REMOVE_ENTRY_LOSS,
        "context alpha",
        "cluster alpha",
        // The other context of the file is alice too.
        "user alice, still used by shared",
        "The file that is edited:",
        "Removed:",
        "Kept:",
        "alpha is the file's current context. It is cleared, so kubectl has none until one is chosen.",
        "The cluster is disconnected and its tab is closed.",
    ] {
        assert!(shows(&app, said), "{said}");
    }
    // Focus starts on Cancel: Enter leaves everything as it was.
    named(&mut app, Named::Enter);
    assert_eq!(app.shell.cluster_dialog, None);
    assert!(app.tab(id).is_some());
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), before[0]);

    // Confirmed, the file loses the context and the cluster only it used.
    let task = app.update(cluster(ClusterMsg::AskRemoveEntry("alpha".into())));
    deliver(&runtime, &mut app, task);
    let mut ui = simulator(&app);
    ui.click(REMOVE_ENTRY_ACTION).expect("the button");
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        let task = app.update(message);
        // What follows is the reload of the kubeconfig: this test
        // gives the app its own files instead.
        drop(deliver(&runtime, &mut app, task));
    }
    assert_eq!(app.shell.cluster_dialog, None);
    assert!(app.tab(id).is_none(), "its tab is closed");
    let said: Vec<&str> = app.shell.toasts.shown().iter().map(|toast| toast.text.as_str()).collect();
    assert!(said.iter().any(|said| said.starts_with("Removed alpha from ")), "{said:?}");
    let after = std::fs::read_to_string(&files[0]).unwrap();
    let expected = before[0]
        .replace("current-context: alpha", "current-context: \"\"")
        .replace("  - name: alpha\n    cluster:\n      server: https://alpha.example.test:6443\n", "")
        .replace(
            "  - name: alpha\n    context:\n      cluster: alpha\n      user: alice\n      namespace: team-a\n",
            "",
        );
    assert_eq!(after, expected);
    assert_eq!(std::fs::read_to_string(&files[1]).unwrap(), before[1], "the other file is untouched");
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&files)));
    assert!(app.catalog.get("alpha").is_none() && app.catalog.get("shared").is_some());

    // A file that changed while the question stood is left alone.
    let task = app.update(cluster(ClusterMsg::AskRemoveEntry("beta".into())));
    deliver(&runtime, &mut app, task);
    assert!(shows(&app, "user bob, still used by shared, orphan"));
    let changed =
        before[1].replace("  - name: orphan\n    context:\n      cluster: does-not-exist\n      user: bob\n", "");
    std::fs::write(&files[1], &changed).unwrap();
    let task = app.update(cluster(ClusterMsg::RemoveEntry));
    drop(deliver(&runtime, &mut app, task));
    assert_eq!(std::fs::read_to_string(&files[1]).unwrap(), changed);
    let said: Vec<&str> = app.shell.toasts.shown().iter().map(|toast| toast.text.as_str()).collect();
    assert!(said.iter().any(|said| said.contains("changed since the question was asked")), "{said:?}");
    assert!(app.catalog.get("beta").is_some());
}

/// A protected cluster leaves its kubeconfig only after its name is typed.
#[test]
fn removing_a_protected_cluster_from_its_kubeconfig_wants_its_name() {
    use crate::clusters::{ClusterDialog, ClusterMsg, REMOVE_ENTRY_ACTION};
    let runtime = Runtime::new().unwrap();
    let (_dir, files, mut app) = app_on_copies();
    let before = std::fs::read_to_string(&files[1]).unwrap();
    let _ = app.update(cluster(ClusterMsg::Protect("beta".into(), true)));
    let task = app.update(cluster(ClusterMsg::AskRemoveEntry("beta".into())));
    deliver(&runtime, &mut app, task);
    assert!(shows(&app, plancia_ui::confirm::PROTECTED_TITLE));
    // Not by the button, which is off, and not by anything else.
    drive(&mut app, |ui| ui.click(REMOVE_ENTRY_ACTION).map(drop));
    let task = app.update(cluster(ClusterMsg::RemoveEntry));
    drop(deliver(&runtime, &mut app, task));
    let _ = app.update(cluster(ClusterMsg::Typed("bet".into())));
    let task = app.update(cluster(ClusterMsg::RemoveEntry));
    drop(deliver(&runtime, &mut app, task));
    assert!(matches!(app.shell.cluster_dialog, Some(ClusterDialog::RemoveEntry { .. })));
    assert_eq!(std::fs::read_to_string(&files[1]).unwrap(), before);

    let _ = app.update(cluster(ClusterMsg::Typed("beta".into())));
    let task = app.update(cluster(ClusterMsg::RemoveEntry));
    drop(deliver(&runtime, &mut app, task));
    assert_eq!(app.shell.cluster_dialog, None);
    let after = std::fs::read_to_string(&files[1]).unwrap();
    assert!(!after.contains("beta") && after.contains("name: orphan") && after.contains("name: bob"), "{after}");
}
