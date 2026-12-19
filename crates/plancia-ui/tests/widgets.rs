//! Headless tests of the widgets with iced's simulator: no window, no GPU.

#[path = "../examples/gallery.rs"]
mod gallery;

use std::borrow::Cow;
use std::path::PathBuf;

use gallery::{Gallery, Message};
use iced::{Element, Settings, Size};
use iced_test::selector::id;
use iced_test::{Error, Simulator};
use plancia_ui::detail::{self, ConditionRow};
use plancia_ui::table::{Cell, Column, ColumnWidth, Sort, Table};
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

#[test]
fn table_builds_only_the_rows_in_view() {
    let mut gallery = Gallery { nav: 4, ..Gallery::default() };
    assert_eq!(NAV_TABLE, gallery::NAV[4]);
    drive(&mut gallery, |ui| {
        for text in ["NAME", "NAMESPACE", "STATUS", "web-00000", "web-00010", "Running", "CrashLoopBackOff"] {
            ui.find(text).unwrap_or_else(|_| panic!("the table should show {text}"));
        }
        // 5,000 rows, a few dozen widgets: the rest are two spacers.
        assert!(ui.find("web-00060").is_err());
        assert!(ui.find("web-04999").is_err());
    });

    // Scrolled far down, the rows there are built instead.
    gallery.update(Message::Scrolled(32.0 * 3000.0));
    drive(&mut gallery, |ui| {
        ui.find("web-03000").expect("the row at the offset");
        ui.find("web-03010").expect("a row below it");
        assert!(ui.find("web-00000").is_err());
    });
    gallery.update(Message::Scrolled(32.0 * gallery::TABLE_ROWS as f32));
    drive(&mut gallery, |ui| {
        ui.find("web-04999").expect("the last row");
    });
}

const NAV_TABLE: &str = "Table";

#[test]
fn table_reports_sorting_and_selection() {
    let mut gallery = Gallery { nav: 4, ..Gallery::default() };
    drive(&mut gallery, |ui| {
        ui.click("STATUS").expect("header");
    });
    assert_eq!(gallery.sort, Some(Sort { column: 2, descending: false }));
    drive(&mut gallery, |ui| {
        ui.click("STATUS").expect("header");
    });
    assert_eq!(gallery.sort, Some(Sort { column: 2, descending: true }));
    drive(&mut gallery, |ui| {
        ui.find("web-04999").expect("the made-up data is reversed when descending");
        ui.click("web-04997").expect("row");
    });
    assert_eq!(gallery.selected, Some(2), "selection is by display position");
    drive(&mut gallery, |ui| {
        ui.click("STATUS").expect("header");
    });
    assert_eq!(gallery.sort, None);
}

#[test]
fn a_table_without_handlers_is_inert() -> Result<(), Error> {
    let columns = [Column::new("Name", ColumnWidth::Fill(1)), Column::new("Age", ColumnWidth::Fixed(80.0))];
    let table: Element<'_, ()> = Table::new(Theme::light(), &columns, 3, |row| {
        vec![Cell::Mono(format!("row-{row}").into()), if row == 1 { Cell::Empty } else { Cell::Muted("3d".into()) }]
    })
    .view();
    let mut ui = simulator(table);
    ui.click("NAME")?;
    ui.click("row-2")?;
    assert_eq!(ui.into_messages().count(), 0);
    Ok(())
}

#[test]
fn detail_widgets_show_their_data() -> Result<(), Error> {
    let theme = Theme::dark();
    let long = "x".repeat(200);
    let pairs =
        [("app".to_string(), "web".to_string()), ("flag".to_string(), String::new()), ("note".to_string(), long)];
    let conditions = [ConditionRow {
        name: "Ready".into(),
        status: Status::Ok,
        state: "True".into(),
        detail: "KubeletReady: kubelet is posting ready status".into(),
        since: "3d ago".into(),
    }];
    let body = detail::sections(
        theme,
        [
            detail::section(theme, "Labels", detail::pairs(theme, pairs, 20)),
            detail::section(theme, "Annotations", detail::pairs(theme, [], 20)),
            detail::section(theme, "Conditions", detail::conditions(theme, conditions)),
        ],
    );
    let panel: Element<'_, &str> = detail::side_panel(theme, "Pod", "web-1", "close", body);
    let mut ui = simulator(panel);
    for text in ["POD", "web-1", "LABELS", "app=web", "flag", "None", "Ready", "True", "3d ago"] {
        ui.find(text).unwrap_or_else(|_| panic!("the panel should show {text}"));
    }
    ui.find(format!("note={}...", "x".repeat(12)).as_str())?;
    ui.find("KubeletReady: kubelet is posting ready status")?;
    Ok(())
}

#[test]
fn gallery_detail_panel_switches_to_yaml() {
    let mut gallery = Gallery { nav: 5, ..Gallery::default() };
    drive(&mut gallery, |ui| {
        ui.find("app=web").expect("summary first");
        ui.click("YAML").expect("segmented control");
    });
    assert!(gallery.show_yaml);
    // The code view is read-only: typing into it changes nothing.
    let before = gallery.yaml.text();
    drive(&mut gallery, |ui| {
        assert!(ui.find("app=web").is_err());
        ui.click(iced_test::selector::id("missing")).ok();
        ui.typewrite("changed");
    });
    assert_eq!(gallery.yaml.text(), before);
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
