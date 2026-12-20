//! Closing the window to the system tray (M9): what the app decides. The
//! tray itself is the desktop's and is tried by hand.

use super::*;
use crate::tray::{Event, State};

/// An app with a window, as `main` starts it.
fn windowed() -> App {
    let mut app = app_with(&["first.yaml"]);
    let _ = app.open_window(iced::window::Settings::default());
    app
}

#[test]
fn closing_the_window_keeps_the_app_only_while_the_tray_has_its_icon() {
    let mut app = windowed();
    assert!(app.settings.close_to_tray, "on unless turned off");
    // Until the tray answered, closing ends the app: the window stays
    // the app's as far as it knows.
    assert!(!app.closes_to_tray());
    let _ = app.update(Message::CloseRequested);
    assert!(app.window_open);

    // With the icon in the tray the window goes and the app stays, with
    // its clusters.
    let id = open(&mut app, "alpha");
    let _ = app.update(Message::Tray(Event::Ready));
    assert!(app.closes_to_tray());
    let _ = app.update(Message::Menu(Some(0)));
    let _ = app.update(Message::CloseRequested);
    assert!(!app.window_open);
    assert!(app.menu.is_none(), "nothing floats over a window that is not there");
    assert!(app.tab(id).is_some(), "the cluster stays open");
    // The title bar's own close button does the same.
    let _ = app.update(Message::Tray(Event::Show));
    assert!(app.window_open);
    let _ = app.update(Message::Window(crate::app::WindowCmd::Close));
    assert!(!app.window_open);

    // A tray that goes away while the window is closed brings it back,
    // and closing then ends the app again.
    let _ = app.update(Message::Tray(Event::Unavailable("gone".into())));
    assert!(app.window_open);
    assert!(!app.closes_to_tray());
    let _ = app.update(Message::CloseRequested);
    assert!(app.window_open);
}

#[test]
fn the_setting_turns_the_tray_off_and_says_when_there_is_none() {
    let mut app = windowed();
    let _ = app.update(Message::Tray(Event::Ready));
    let _ = app.update(Message::ShowDialog(Some(Dialog::Settings)));
    if !crate::tray::SUPPORTED {
        hides(&app, &["Keep running in the system tray when the window is closed"]);
        return;
    }
    shows(
        &app,
        &[
            "Window",
            "Keep running in the system tray when the window is closed",
            "Watches, logs, shells, port-forwards and automations go on. Show Plancia or Quit from the tray icon.",
        ],
    );
    // Unchecking it: closing the window ends the app, whatever the tray.
    drive(&mut app, |ui| ui.click("Keep running in the system tray when the window is closed").map(drop));
    assert!(!app.settings.close_to_tray);
    assert!(!app.closes_to_tray());
    let _ = app.update(Message::Tray(Event::Ready));
    assert!(!app.closes_to_tray());
    let _ = app.update(Message::CloseRequested);
    assert!(app.window_open);
    // It is kept in the settings file under its own name.
    let written = toml::to_string(&app.settings).unwrap();
    assert!(written.contains("close-to-tray = false"), "{written}");

    // On again, on a desktop without a tray: the dialog says so and the
    // checkbox cannot be pressed.
    let _ = app.update(Message::SetCloseToTray(true));
    assert_eq!(app.tray, State::Unknown);
    let why = "This desktop has no system tray, so closing the window quits.";
    let _ = app.update(Message::Tray(Event::Unavailable(why.into())));
    shows(&app, &[why]);
    drive(&mut app, |ui| ui.click("Keep running in the system tray when the window is closed").map(drop));
    assert!(app.settings.close_to_tray, "disabled: the press does nothing");
}
