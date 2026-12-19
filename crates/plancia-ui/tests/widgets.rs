//! Headless tests of the widgets with iced's simulator: no window, no GPU.

#[path = "../examples/gallery.rs"]
mod gallery;

use std::borrow::Cow;
use std::path::PathBuf;

use gallery::{Gallery, Message};
use iced::{Element, Settings, Size};
use iced_test::selector::id;
use iced_test::{Error, Simulator};
use plancia_ui::widget::{self, Field, NavItem, Tab};
use plancia_ui::{Status, Theme, ThemeKind, font};

fn simulator<'a, M: 'a>(element: impl Into<Element<'a, M>>) -> Simulator<'a, M> {
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    Simulator::with_size(settings, Size::new(1000.0, 640.0), element)
}

/// Interact with the gallery, then apply the messages that produced.
fn drive(gallery: &mut Gallery, interact: impl FnOnce(&mut Simulator<'_, Message>)) {
    let mut ui = simulator(gallery.view());
    interact(&mut ui);
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        gallery.update(message);
    }
}

#[test]
fn status_badge_shows_its_label() -> Result<(), Error> {
    let badge: Element<'_, ()> = widget::status_badge(Theme::dark(), Status::Ok, "Connected");
    let mut ui = simulator(badge);
    ui.find("Connected")?;
    assert!(ui.find("Failed").is_err());
    Ok(())
}

#[test]
fn key_value_shows_labels_and_values() -> Result<(), Error> {
    let fields = [Field::new("Context", "staging"), Field::mono("Kubernetes version", "v1.34.1")];
    let grid: Element<'_, ()> = widget::key_value(Theme::light(), fields);
    let mut ui = simulator(grid);
    for text in ["Context", "staging", "Kubernetes version", "v1.34.1"] {
        ui.find(text)?;
    }
    Ok(())
}

#[test]
fn tab_bar_selects_and_closes() -> Result<(), Error> {
    let tabs = |active: usize| {
        ["one", "two"].into_iter().enumerate().map(move |(i, label)| Tab {
            label: label.to_string(),
            status: Some(Status::Ok),
            active: i == active,
            on_select: format!("select {label}"),
            on_close: (i > 0).then(|| format!("close {label}")),
        })
    };
    let mut ui = simulator(widget::tab_bar(Theme::dark(), tabs(0), None));
    ui.click("two")?;
    ui.click(id(widget::tab_close_id("two")))?;
    assert!(ui.find(id(widget::tab_close_id("one"))).is_err(), "a tab without on_close has no close button");
    let messages: Vec<String> = ui.into_messages().collect();
    assert_eq!(messages, ["select two", "close two"]);
    Ok(())
}

#[test]
fn nav_list_reports_the_pressed_item() -> Result<(), Error> {
    let items = ["Cluster", "Nodes", "Workloads"].into_iter().enumerate().map(|(i, label)| NavItem {
        label: label.to_string(),
        selected: i == 0,
        on_press: label,
    });
    let mut ui = simulator(widget::nav_list(Theme::dark(), items));
    ui.click("Workloads")?;
    ui.click("Nodes")?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), ["Workloads", "Nodes"]);
    Ok(())
}

#[test]
fn gallery_navigates_between_pages() {
    let mut gallery = Gallery::default();
    drive(&mut gallery, |ui| {
        ui.find("Status vocabulary").expect("badges page first");
        ui.click("Buttons").expect("nav item");
    });
    assert_eq!(gallery.nav, 1);
    drive(&mut gallery, |ui| {
        ui.find("Nothing pressed yet").expect("buttons page");
        ui.click("Secondary").expect("button");
    });
    assert_eq!(gallery.last_pressed, Some("Secondary"));
    drive(&mut gallery, |ui| {
        ui.find("Last pressed: Secondary").expect("label updated");
        ui.click("Disabled").expect("the disabled button is still found");
    });
    assert_eq!(gallery.last_pressed, Some("Secondary"), "a disabled button sends nothing");
}

#[test]
fn gallery_closes_tabs() {
    let mut gallery = Gallery::default();
    drive(&mut gallery, |ui| {
        ui.click("lab").expect("tab");
    });
    assert_eq!(gallery.active_tab, 2);
    drive(&mut gallery, |ui| {
        ui.click(id(widget::tab_close_id("lab"))).expect("close button");
    });
    assert_eq!(gallery.tabs.len(), 2);
    assert_eq!(gallery.active_tab, 1);
    let mut ui = simulator(gallery.view());
    assert!(ui.find("lab").is_err());
}

/// Both themes draw every gallery page. The images land in
/// `target/snapshots/` for a human to look at; they are not compared,
/// because text rasterisation differs between machines.
#[test]
fn every_page_renders_in_both_themes() -> Result<(), Error> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    for kind in [ThemeKind::Dark, ThemeKind::Light] {
        for (nav, name) in gallery::NAV.iter().enumerate() {
            let gallery = Gallery { kind, nav, ..Gallery::default() };
            let mut ui = simulator(gallery.view());
            let snapshot = ui.snapshot(&gallery.theme().iced_theme())?;
            let file = format!("gallery-{kind:?}-{}", name.replace(' ', "-")).to_lowercase();
            let path = dir.join(&file);
            for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                    let _ = std::fs::remove_file(stale.path());
                }
            }
            assert!(snapshot.matches_image(&path)?, "writing {}", path.display());
        }
    }
    Ok(())
}
