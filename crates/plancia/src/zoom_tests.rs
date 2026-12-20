//! Headless tests of the zoom: the View menu, the keys, the wheel with
//! Ctrl, and the level kept in the settings.

use std::borrow::Cow;
use std::path::PathBuf;

use iced::keyboard::{Key, Modifiers};
use iced::{Event, Point, Size, keyboard, mouse};
use iced_test::Simulator;
use plancia_core::{Catalog, Settings};
use plancia_ui::font;

use crate::app::{App, Message};
use crate::shell::{Msg, Zoom};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plancia-core/tests/fixtures").join(name)
}

fn app() -> App {
    App::with_catalog(Catalog::from_paths(&[fixture("first.yaml")]))
}

fn simulator(app: &App) -> Simulator<'_, Message> {
    let settings = iced::Settings {
        fonts: font::files().map(Cow::Borrowed).collect(),
        default_font: font::UI,
        ..iced::Settings::default()
    };
    Simulator::with_size(settings, Size::new(1200.0, 800.0), app.view())
}

fn shows(app: &App, text: &str) -> bool {
    simulator(app).find(text).is_ok()
}

/// Press Ctrl and a character as the window would report it.
fn ctrl(app: &mut App, c: &str) {
    let _ = app.update(Message::Shell(Msg::Key(Key::Character(c.into()), Modifiers::CTRL, false)));
}

/// Click a row of the View menu, opening it first.
fn choose(app: &mut App, label: &str) {
    if app.menu != Some(1) {
        let _ = app.update(Message::Menu(Some(1)));
    }
    let mut ui = simulator(app);
    ui.click(label).unwrap_or_else(|_| panic!("{label} in the View menu"));
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        let _ = app.update(message);
    }
}

#[test]
fn the_keys_zoom_in_steps_and_stop_at_the_ends() {
    let mut app = app();
    assert_eq!((app.zoom(), app.scale_factor()), (100, 1.0));

    ctrl(&mut app, "=");
    assert_eq!((app.zoom(), app.scale_factor()), (110, 1.1));
    // Ctrl++ is the same command.
    ctrl(&mut app, "+");
    assert_eq!((app.zoom(), app.scale_factor()), (125, 1.25));
    ctrl(&mut app, "-");
    assert_eq!(app.zoom(), 110);
    ctrl(&mut app, "0");
    assert_eq!((app.zoom(), app.scale_factor()), (100, 1.0));

    for _ in 0..20 {
        ctrl(&mut app, "=");
    }
    assert_eq!((app.zoom(), app.scale_factor()), (200, 2.0), "no larger than the largest level");
    for _ in 0..20 {
        ctrl(&mut app, "-");
    }
    assert_eq!((app.zoom(), app.scale_factor()), (75, 0.75), "no smaller than the smallest level");

    // The keys are listed among the shortcuts.
    ctrl(&mut app, "0");
    ctrl(&mut app, "/");
    for keys in ["Zoom in: everything larger (also Ctrl++, and Ctrl with the wheel)", "Reset the zoom to 100%"] {
        assert!(shows(&app, keys), "{keys}");
    }
}

#[test]
fn the_view_menu_has_the_zoom_commands_with_their_keys() {
    let mut app = app();
    let _ = app.update(Message::Menu(Some(1)));
    for text in ["Zoom in", "Zoom out", "Reset zoom", "Ctrl+=", "Ctrl+-", "Ctrl+0"] {
        assert!(shows(&app, text), "{text}");
    }
    // At 100% there is nothing to reset: the row is there but does nothing.
    choose(&mut app, "Reset zoom");
    assert_eq!(app.zoom(), 100);
    assert!(app.menu.is_some(), "a disabled row leaves the menu open");

    choose(&mut app, "Zoom in");
    assert_eq!(app.zoom(), 110);
    assert!(app.menu.is_none(), "the command closes the menu");
    choose(&mut app, "Zoom in");
    assert_eq!(app.zoom(), 125);
    choose(&mut app, "Zoom out");
    assert_eq!(app.zoom(), 110);

    // Away from 100% the reset row says where the zoom is.
    let _ = app.update(Message::Menu(Some(1)));
    assert!(shows(&app, "Reset zoom (110%)"));
    choose(&mut app, "Reset zoom (110%)");
    assert_eq!(app.zoom(), 100);

    // At an end, the command that leads nowhere does nothing.
    let _ = app.update(Message::Shell(Msg::Zoom(Zoom::Reset)));
    for _ in 0..20 {
        let _ = app.update(Message::Shell(Msg::Zoom(Zoom::In)));
    }
    choose(&mut app, "Zoom in");
    assert_eq!(app.zoom(), 200);
    assert!(app.menu.is_some());
}

#[test]
fn ctrl_and_the_wheel_zoom_anywhere_in_the_window() {
    let mut app = app();
    let turn = |y| Event::Mouse(mouse::Event::WheelScrolled { delta: mouse::ScrollDelta::Lines { x: 0.0, y } });
    let held = |modifiers| Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers));
    let wheel = |app: &mut App, events: Vec<Event>| {
        let mut ui = simulator(app);
        ui.point_at(Point::new(600.0, 400.0));
        let _ = ui.simulate(events);
        let messages: Vec<Message> = ui.into_messages().collect();
        for message in messages {
            let _ = app.update(message);
        }
    };

    // Without Ctrl the wheel is the page's.
    wheel(&mut app, vec![turn(1.0)]);
    assert_eq!(app.zoom(), 100);
    wheel(&mut app, vec![held(Modifiers::COMMAND), turn(1.0), turn(1.0)]);
    assert_eq!(app.zoom(), 125, "one step for each notch");
    wheel(&mut app, vec![held(Modifiers::COMMAND), turn(-1.0)]);
    assert_eq!(app.zoom(), 110);
}

#[test]
fn the_zoom_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let start = |settings: Settings| App::with_settings(None, settings, Some(path.clone()), None).0;

    let mut app = start(Settings::default());
    assert_eq!(app.shell.window_height(), 800.0);
    ctrl(&mut app, "=");
    ctrl(&mut app, "=");
    assert_eq!(app.settings.zoom, 125);
    // The window is as tall on screen, so shorter in the app's pixels.
    assert_eq!(app.shell.window_height(), 640.0);
    // What the app's runtime does with the task of a change: write the file.
    app.settings.save(&path).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("zoom = 125"));

    let app = start(Settings::load(&path).settings);
    assert_eq!((app.zoom(), app.scale_factor()), (125, 1.25));
    assert_eq!(app.shell.window_height(), 640.0);

    // A level no step leads to, as a hand-edited file may have, is used
    // as it is; one out of range is brought back.
    let mut app = start(Settings { zoom: 120, ..Settings::default() });
    assert_eq!(app.scale_factor(), 1.2);
    ctrl(&mut app, "=");
    assert_eq!(app.zoom(), 125);
    assert_eq!(start(Settings { zoom: 0, ..Settings::default() }).scale_factor(), 0.75);
    assert_eq!(start(Settings { zoom: 900, ..Settings::default() }).scale_factor(), 2.0);
}
