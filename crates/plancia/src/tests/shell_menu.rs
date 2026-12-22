//! The context menu of a shell in the dock: Copy, Paste, Select all and
//! Clear, opened by the right button or the menu key, walked with the
//! keyboard, closed by anything else that is done in the dock. A test
//! starts no process, so the tab has no terminal: what the terminal does
//! with a row is tested beside the terminal itself (`iced_term`'s
//! `text.rs`).
//!
//! A log has the same menu with the two rows that mean something there:
//! Copy, for what is selected, and Select all.
//!
//! So has what a past run of an automation wrote (and what Helm said,
//! tested with Helm); the terminal of a run that goes on has the menu of
//! a shell.

use iced::Point;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use super::*;
use crate::browser::Command;
use crate::browser::logs::Event as Log;
use crate::dock::{
    Effect, Event, TextCommand, copy_keys, log_copy_keys, log_menu_items, log_select_keys, paste_keys, shell_menu_items,
};
use plancia_ui::log::{Pick, PickKind};

/// The shop with a log (tab 1) and a shell (tab 2, in front) of one pod.
fn with_shell(runtime: &Runtime, server: &FakeApiServer) -> (App, TabId) {
    for line in ["listening on :8080", "GET /health 200", "GET /cart 500"] {
        server.log("web-new-a/main", line);
    }
    let (mut app, id) = connected(runtime, server);
    open_kind(runtime, &mut app, id, Section::Workloads, "pods");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-a").unwrap();
    for command in [Command::Logs, Command::Shell] {
        let _ = app.update(Message::Browse(id, Action::Context(position)));
        pump(runtime, &mut app, id, "the row's menu", |app| menu_labels(app, id).contains(&"Shell".to_string()));
        let _ = app.update(Message::Browse(id, Action::Run(command)));
        // The lines of the log are read while it is in front.
        if command == Command::Logs {
            read_front_log(runtime, &mut app, id);
        }
    }
    assert!(app.tabs[0].dock.active_tab().unwrap().is_shell());
    (app, id)
}

fn menu(app: &App) -> Option<&crate::dock::TextMenu> {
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
    send(&mut app, id, Event::Menu(2, Point::new(40.0, 30.0), false));
    let open = menu(&app).expect("the menu");
    assert_eq!((open.tab, open.at, open.highlighted), (2, Point::new(40.0, 30.0), None));
    assert!(app.shell.focus.is_current(crate::keys::DOCK));
    shows(&app, &ROWS);
    shows(&app, &[copy_keys(), paste_keys()]);

    // A press outside its rows closes it.
    send(&mut app, id, Event::CloseMenu);
    assert!(menu(&app).is_none());
    hides(&app, &["Select all"]);

    // A press on a row is heard by the dock first: the menu stays for it.
    send(&mut app, id, Event::Menu(2, Point::new(40.0, 30.0), false));
    send(&mut app, id, Event::Pressed);
    assert!(menu(&app).is_some());
    // The row runs, and the menu goes.
    drive(&mut app, |ui| ui.click("Select all").map(drop));
    assert!(menu(&app).is_none());

    // Going to another tab closes it; a tab that is not in front has
    // no menu.
    send(&mut app, id, Event::Menu(2, Point::new(40.0, 30.0), false));
    send(&mut app, id, Event::Select(1));
    assert!(menu(&app).is_none());
    send(&mut app, id, Event::Menu(2, Point::new(40.0, 30.0), false));
    assert!(menu(&app).is_none());

    // Closing the tab takes its menu with it.
    send(&mut app, id, Event::Select(2));
    send(&mut app, id, Event::Menu(2, Point::new(40.0, 30.0), false));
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
    // Without a terminal nothing is selected and nothing runs: Copy and
    // Paste cannot be run, so the keyboard starts on Select all.
    send(&mut app, id, Event::Menu(2, Point::new(16.0, 16.0), true));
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
    send(&mut app, id, Event::Menu(2, Point::new(16.0, 16.0), true));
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
    assert_eq!(dock.update(Event::Run(id, TextCommand::Copy), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Run(id, TextCommand::Paste), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Pasted(id, Some("ls -la\n".into())), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Pasted(id, None), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Run(id, TextCommand::SelectAll), "alpha"), Effect::None);
    assert_eq!(dock.update(Event::Run(id, TextCommand::Clear), "alpha"), Effect::None);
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
        send(&mut app, id, Event::Menu(2, Point::new(120.0, 24.0), true));
        picture(&app, &format!("shell-menu-{theme}"));
        // The log of the other tab, with a few words selected.
        send(&mut app, id, Event::Select(1));
        select(&mut app, id, (0, 0), (0, 9));
        send(&mut app, id, Event::Menu(1, Point::new(160.0, 12.0), true));
        picture(&app, &format!("log-menu-{theme}"));
    }
}

/// Select from a byte of a line of the log in tab 1 to a byte of another.
fn select(app: &mut App, id: TabId, from: (usize, usize), to: (usize, usize)) {
    let pick = |(line, offset), kind| Event::Logs(1, Log::Pick(Pick { line, offset, kind }));
    send(app, id, pick(from, PickKind::Press));
    send(app, id, pick(to, PickKind::Extend));
    send(app, id, Event::Logs(1, Log::Release));
}

#[test]
fn the_rows_of_a_log_are_copy_and_select_all() {
    let rows = |selected, lines| -> Vec<(String, bool)> {
        log_menu_items(selected, lines)
            .iter()
            .map(|item| (item.label().unwrap_or("-").to_string(), item.is_enabled()))
            .collect()
    };
    let row = |label: &str, enabled| (label.to_string(), enabled);
    assert_eq!(rows(true, true), [row("Copy", true), row("Select all", true)]);
    // Copy needs a selection, Select all needs lines.
    assert_eq!(rows(false, true), [row("Copy", false), row("Select all", true)]);
    assert_eq!(rows(false, false), [row("Copy", false), row("Select all", false)]);
    for item in log_menu_items(true, true) {
        if let plancia_ui::menu::MenuItem::Action(action) = item {
            assert!(action.icon.is_some(), "{} has an icon", action.label);
            let keys = if action.label == "Copy" { log_copy_keys() } else { log_select_keys() };
            assert_eq!(action.shortcut.as_deref(), Some(keys), "{}", action.label);
        }
    }
}

#[test]
fn the_right_button_in_a_log_opens_copy_and_select_all() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = with_shell(&runtime, &server);
    let highlighted = |app: &App| menu(app).and_then(|menu| menu.highlighted);
    send(&mut app, id, Event::Select(1));
    shows(&app, &["listening on :8080"]);
    hides(&app, &["Select all"]);

    // With nothing selected Copy is there, and cannot be run.
    send(&mut app, id, Event::Menu(1, Point::new(60.0, 20.0), false));
    assert_eq!(menu(&app).map(|menu| (menu.tab, menu.at)), Some((1, Point::new(60.0, 20.0))));
    assert!(app.shell.focus.is_current(crate::keys::DOCK));
    shows(&app, &["Copy", "Select all", log_copy_keys(), log_select_keys()]);
    hides(&app, &["Paste", "Clear"]);
    let items = app.tabs[0].dock.menu_items();
    assert!(!items[0].is_enabled() && items[1].is_enabled());

    // Select all, from the menu: every line that shows is selected, and
    // the menu goes.
    drive(&mut app, |ui| ui.click("Select all").map(drop));
    assert!(menu(&app).is_none());
    let whole = front_log(&app, id).selected_text().expect("every line");
    assert!(whole.contains("listening on :8080"), "{whole}");
    assert_eq!(whole.lines().count(), front_log(&app, id).len());

    // A part of a line, then the right button: the selection stays, and
    // Copy puts it on the clipboard, with the notice the keys give.
    select(&mut app, id, (0, 0), (0, 9));
    let part = front_log(&app, id).selected_text().expect("a part of a line");
    assert!(whole.starts_with(&part) && part.len() == 9, "{part:?}");
    send(&mut app, id, Event::Menu(1, Point::new(60.0, 20.0), false));
    assert_eq!(front_log(&app, id).selected_text().as_deref(), Some(part.as_str()));
    assert!(app.tabs[0].dock.menu_items()[0].is_enabled());
    let copied = app.tabs[0].dock.update(Event::Run(1, TextCommand::Copy), "fake");
    assert_eq!(copied, Effect::Copy(part.clone()));
    assert!(menu(&app).is_none());
    send(&mut app, id, Event::Menu(1, Point::new(60.0, 20.0), false));
    drive(&mut app, |ui| ui.click("Copy").map(drop));
    assert!(menu(&app).is_none());
    shows(&app, &["Copied"]);

    // By the keyboard: the menu key opens it on Copy, Down goes to Select
    // all, Enter runs it; with nothing selected it opens on Select all.
    assert!(app.shell.focus.is_current(crate::keys::DOCK));
    key(&mut app, Named::ContextMenu);
    assert_eq!(highlighted(&app), Some(0));
    key(&mut app, Named::ArrowDown);
    assert_eq!(highlighted(&app), Some(1));
    key(&mut app, Named::Enter);
    assert!(menu(&app).is_none());
    assert_eq!(front_log(&app, id).selected_text().as_deref(), Some(whole.as_str()));
    // While it is open the log's own keys wait: Escape closes the menu
    // and leaves the search and the tab alone.
    key(&mut app, Named::ContextMenu);
    key(&mut app, Named::Escape);
    assert!(menu(&app).is_none());
    assert_eq!(app.tabs[0].dock.tabs.len(), 2);

    // A log takes no paste and is not cleared, whoever asks.
    for command in [TextCommand::Paste, TextCommand::Clear] {
        assert_eq!(app.tabs[0].dock.update(Event::Run(1, command), "fake"), Effect::None);
    }
    assert_eq!(front_log(&app, id).selected_text().as_deref(), Some(whole.as_str()));
}

/// What a run of an automation wrote, once it has ended, is text that
/// can be selected: a right click opens Copy and Select all.
#[test]
fn what_a_past_run_wrote_is_selected_and_copied_from_its_menu() {
    use crate::automations::{Effect as Did, Event as Automation, Shown};
    use plancia_ui::output::{Command as Row, Event as Output};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let dir = tempfile::tempdir().unwrap();
    with_automations(&mut app, id, dir.path(), &[("environment.yaml", ENVIRONMENT)]);
    let send = |app: &mut App, event| drop(app.update(Message::Automations(id, event)));
    fn output(app: &App) -> &plancia_ui::output::Output {
        &app.tabs[0].automations.output
    }
    let at = Point::new(48.0, 16.0);

    send(&mut app, Automation::RunOn("Environment".into(), vec![stock_pod("coredns-ccb96694c-x7k2p")]));
    // While it runs: a test starts no terminal, so there is none to open
    // a menu on, and the rows are those of a shell that never started.
    let run = app.tabs[0].automations.live().expect("the run").id;
    send(&mut app, Automation::TermMenu(run, at));
    assert!(app.tabs[0].automations.menu.is_none());
    let rows = app.tabs[0].automations.term_menu_items();
    assert_eq!(rows.iter().filter_map(|row| row.label()).collect::<Vec<_>>(), ROWS);
    assert!(!rows[0].is_enabled() && !rows[1].is_enabled());

    end_run(&mut app, id, "Pod kube-system/coredns-ccb96694c-x7k2p", 0, "HOME=/root\nPATH=/usr/bin\tx\n");
    let _ = app.update(Message::Tick);
    let _ = app.update(Message::Tick);
    assert!(matches!(app.tabs[0].automations.shown, Some(Shown::Past(_))));
    // (A tab is the blanks up to its stop, so that columns stay in line
    // on the page and where the text is pasted.)
    assert_eq!(output(&app).text(), "HOME=/root\nPATH=/usr/bin   x");
    assert!(has(&app, plancia_ui::output::TEXT_ID));
    hides(&app, &["Select all"]);

    // The right button: Copy is off while nothing is selected.
    send(&mut app, Automation::Output(Output::Menu(at)));
    shows(&app, &["Copy", "Select all", log_copy_keys(), log_select_keys()]);
    hides(&app, &["Paste", "Clear"]);
    assert!(!output(&app).items()[0].is_enabled());
    // Select all from the menu, then Copy: the lines, each on its own.
    drive(&mut app, |ui| ui.click("Select all").map(drop));
    assert!(output(&app).menu.is_none());
    assert_eq!(output(&app).selection().as_deref(), Some("HOME=/root\nPATH=/usr/bin   x"));
    send(&mut app, Automation::Output(Output::Menu(at)));
    let copied = app.tabs[0].automations.update(Automation::Output(Output::Run(Row::Copy)), 0);
    assert_eq!(copied, Did::Copy("HOME=/root\nPATH=/usr/bin   x".into()));
    shows(&app, &["Copied"]);

    // The keys are the menu's while it is open: Down and Enter run a
    // row, Escape closes it; the selection under it stays.
    send(&mut app, Automation::Output(Output::Menu(at)));
    key(&mut app, Named::ArrowDown);
    assert_eq!(output(&app).menu.and_then(|menu| menu.highlighted), Some(0), "Copy, now that text is selected");
    let caret = iced::widget::text_editor::Action::Move(iced::widget::text_editor::Motion::Down);
    send(&mut app, Automation::Output(Output::Text(caret)));
    assert!(output(&app).selection().is_some(), "an arrow under the menu moves nothing in the text");
    key(&mut app, Named::Escape);
    assert!(output(&app).menu.is_none() && output(&app).selection().is_some());
    // The same record read again (the history is read on a timer) keeps
    // what is selected.
    let _ = app.update(Message::Tick);
    assert!(output(&app).selection().is_some());

    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        send(&mut app, Automation::Output(Output::Menu(at)));
        picture(&app, &format!("output-menu-{theme}"));
        send(&mut app, Automation::Output(Output::CloseMenu));
    }
}
