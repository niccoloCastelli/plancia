//! The context menu of a shell in the dock: Copy, Paste, Select all and
//! Clear, opened by the right button or the menu key, walked with the
//! keyboard, closed by anything else that is done in the dock. A test
//! starts no process, so the tab has no terminal: what the terminal does
//! with a row is tested beside the terminal itself (`iced_term`'s
//! `text.rs`).

use iced::Point;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use super::*;
use crate::browser::Command;
use crate::dock::{Effect, Event, ShellCommand, copy_keys, paste_keys, shell_menu_items};

/// The shop with a log (tab 1) and a shell (tab 2, in front) of one pod.
fn with_shell(runtime: &Runtime, server: &FakeApiServer) -> (App, TabId) {
    let (mut app, id) = connected(runtime, server);
    open_kind(runtime, &mut app, id, Section::Workloads, "pods");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-a").unwrap();
    for command in [Command::Logs, Command::Shell] {
        let _ = app.update(Message::Browse(id, Action::Context(position)));
        pump(runtime, &mut app, id, "the row's menu", |app| menu_labels(app, id).contains(&"Shell".to_string()));
        let _ = app.update(Message::Browse(id, Action::Run(command)));
    }
    assert!(app.tabs[0].dock.active_tab().unwrap().is_shell());
    (app, id)
}

fn menu(app: &App) -> Option<&crate::dock::ShellMenu> {
    app.tabs[0].dock.menu.as_ref()
}

fn send(app: &mut App, id: TabId, event: Event) {
    let _ = app.update(Message::Dock(id, event));
}

fn key(app: &mut App, named: Named) {
    press_key(app, Key::Named(named), Modifiers::empty(), false);
}

const ROWS: [&str; 4] = ["Copy", "Paste", "Select all", "Clear"];

#[test]
fn the_rows_are_copy_paste_select_all_and_clear() {
    let labels = |selected, running| -> Vec<(String, bool)> {
        shell_menu_items(selected, running)
            .iter()
            .map(|item| (item.label().unwrap_or("-").to_string(), item.is_enabled()))
            .collect()
    };
    let row = |label: &str, enabled| (label.to_string(), enabled);
    // Copy needs a selection; everything else is there for a running shell.
    assert_eq!(
        labels(false, true),
        [row("Copy", false), row("Paste", true), row("Select all", true), row("-", false), row("Clear", true)]
    );
    assert!(labels(true, true)[0].1);
    // A shell that ended still gives its text, and takes none.
    assert_eq!(labels(true, false)[..2], [row("Copy", true), row("Paste", false)]);
    // Every row has its icon, and the two with keys say them.
    for item in shell_menu_items(true, true) {
        if let plancia_ui::menu::MenuItem::Action(action) = item {
            assert!(action.icon.is_some(), "{} has an icon", action.label);
            assert!(!action.destructive, "{} deletes nothing", action.label);
            let keys = match action.label.as_str() {
                "Copy" => Some(copy_keys().to_string()),
                "Paste" => Some(paste_keys().to_string()),
                _ => None,
            };
            assert_eq!(action.shortcut, keys, "{}", action.label);
        }
    }
}

#[test]
fn the_right_button_opens_the_menu_of_a_shell_and_other_things_close_it() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = with_shell(&runtime, &server);
    hides(&app, &["Select all"]);

    // At the pointer, with the dock focused and no row under the keyboard.
    send(&mut app, id, Event::ShellMenu(2, Point::new(40.0, 30.0), false));
    let open = menu(&app).expect("the menu");
    assert_eq!((open.tab, open.at, open.highlighted), (2, Point::new(40.0, 30.0), None));
    assert!(app.shell.focus.is_current(crate::keys::DOCK));
    shows(&app, &ROWS);
    shows(&app, &[copy_keys(), paste_keys()]);

    // A press outside its rows closes it.
    send(&mut app, id, Event::CloseShellMenu);
    assert!(menu(&app).is_none());
    hides(&app, &["Select all"]);

    // A press on a row is heard by the dock first: the menu stays for it.
    send(&mut app, id, Event::ShellMenu(2, Point::new(40.0, 30.0), false));
    send(&mut app, id, Event::Pressed);
    assert!(menu(&app).is_some());
    // The row runs, and the menu goes.
    drive(&mut app, |ui| ui.click("Select all").map(drop));
    assert!(menu(&app).is_none());

    // Going to another tab closes it; the tab of a log has no such menu.
    send(&mut app, id, Event::ShellMenu(2, Point::new(40.0, 30.0), false));
    send(&mut app, id, Event::Select(1));
    assert!(menu(&app).is_none());
    send(&mut app, id, Event::ShellMenu(1, Point::new(40.0, 30.0), false));
    assert!(menu(&app).is_none());
    // Nor does the shell of a tab that is not in front.
    send(&mut app, id, Event::ShellMenu(2, Point::new(40.0, 30.0), false));
    assert!(menu(&app).is_none());

    // Closing the tab takes its menu with it.
    send(&mut app, id, Event::Select(2));
    send(&mut app, id, Event::ShellMenu(2, Point::new(40.0, 30.0), false));
    send(&mut app, id, Event::Close(2));
    assert!(menu(&app).is_none());
}

#[test]
fn the_menu_of_a_shell_is_walked_with_the_keyboard() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = with_shell(&runtime, &server);
    let highlighted = |app: &App| menu(app).and_then(|menu| menu.highlighted);

    // The menu key opens it at the corner of the shell, on its first row.
    // (The shell of a test never started: its tab still has the menu.)
    send(&mut app, id, Event::ShellMenu(2, Point::new(16.0, 16.0), true));
    assert_eq!(highlighted(&app), Some(0));

    // Without a terminal nothing is selected and nothing runs: Copy and
    // Paste are skipped by the arrows.
    key(&mut app, Named::ArrowDown);
    assert_eq!(highlighted(&app), Some(2), "Select all");
    key(&mut app, Named::ArrowDown);
    assert_eq!(highlighted(&app), Some(4), "Clear, past the separator");
    key(&mut app, Named::ArrowUp);
    assert_eq!(highlighted(&app), Some(2));
    key(&mut app, Named::End);
    assert_eq!(highlighted(&app), Some(4));
    // A letter goes to the row that starts with it.
    press_key(&mut app, Key::Character("s".into()), Modifiers::empty(), false);
    assert_eq!(highlighted(&app), Some(2));
    // The keys were the menu's: the dock did not change its tab or size.
    assert_eq!(app.tabs[0].dock.active, Some(2));

    // Enter runs the row and closes the menu; Escape only closes it.
    key(&mut app, Named::Enter);
    assert!(menu(&app).is_none());
    send(&mut app, id, Event::ShellMenu(2, Point::new(16.0, 16.0), true));
    key(&mut app, Named::Escape);
    assert!(menu(&app).is_none());
    assert_eq!(app.tabs[0].dock.tabs.len(), 2, "Escape closed the menu, not a tab");
}

#[test]
fn copy_and_paste_of_the_menu_go_through_the_clipboard_of_the_app() {
    let mut dock = crate::dock::Dock::default();
    dock.open_shell("alpha", "web".into(), ObjKey::new(Some("shop"), "web"), "main".into());
    let id = dock.active.unwrap();
    // No terminal (a test starts none): nothing to copy, nothing to
    // paste into, and neither fails.
    assert_eq!(dock.update(Event::Shell(id, ShellCommand::Copy), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Shell(id, ShellCommand::Paste), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Pasted(id, Some("ls -la\n".into())), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Pasted(id, None), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Shell(id, ShellCommand::SelectAll), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Shell(id, ShellCommand::Clear), "alpha"), Effect::None);
}

/// The menu drawn in both themes into `target/snapshots`, for a human to
/// look at.
#[test]
fn the_menu_of_a_shell_renders_in_both_themes() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = with_shell(&runtime, &server);
        let _ = app.update(Message::SetAppearance(appearance));
        send(&mut app, id, Event::ShellMenu(2, Point::new(120.0, 24.0), true));
        key(&mut app, Named::ArrowDown);
        picture(&app, &format!("shell-menu-{theme}"));
    }
}
