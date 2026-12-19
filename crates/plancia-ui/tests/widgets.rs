//! Headless tests of the widgets with iced's simulator: no window, no GPU.

#[path = "../examples/gallery.rs"]
mod gallery;

use std::borrow::Cow;
use std::path::PathBuf;

use gallery::{Gallery, Message};
use iced::{Element, Event, Settings, Size, mouse};
use iced_test::selector::id;
use iced_test::{Error, Simulator};
use plancia_ui::chrome::{self, WindowControls};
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
fn a_status_shows_its_mark_and_word() -> Result<(), Error> {
    let badge: Element<'_, ()> = plancia_ui::status::status(Theme::dark(), Status::Ok, "Connected");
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
        icon: None,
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
fn rail_switches_and_closes_clusters() {
    let mut gallery = Gallery::default();
    drive(&mut gallery, |ui| {
        // Avatars show initials, not names.
        ui.find("ST").expect("initials of staging");
        ui.find("PR").expect("initials of production");
        assert!(ui.find("staging").is_err(), "the name only shows on hover");
        ui.click(id(chrome::rail_item_id("lab"))).expect("avatar");
    });
    assert_eq!(gallery.active_tab, 2);

    // A right click on an avatar asks for its menu.
    drive(&mut gallery, |ui| {
        let target = ui.find(id(chrome::rail_item_id("lab"))).expect("avatar");
        ui.point_at(target.bounds().center());
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right)),
        ]);
    });
    assert_eq!(gallery.rail_menu, Some(2));
    drive(&mut gallery, |ui| {
        ui.find("Add to favourites").expect("menu row");
        ui.click("Close lab").expect("menu row");
    });
    assert_eq!(gallery.tabs.len(), 2);
    assert_eq!(gallery.active_tab, 1);
    assert_eq!(gallery.rail_menu, None, "choosing a row closes the menu");
    let mut ui = simulator(gallery.view());
    assert!(ui.find(id(chrome::rail_item_id("lab"))).is_err());
}

/// The name of a cluster shows in a tooltip while its avatar is hovered.
/// The simulator cannot search a tooltip, so this draws the hovered rail,
/// an open menu and the dialog into `target/snapshots/` for a human to
/// look at.
#[test]
fn chrome_overlays_render() -> Result<(), Error> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    let save = |ui: &mut Simulator<'_, Message>, theme: &Theme, name: &str| -> Result<(), Error> {
        let snapshot = ui.snapshot(&theme.iced_theme())?;
        for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stale.file_name().to_string_lossy().starts_with(&format!("{name}-")) {
                let _ = std::fs::remove_file(stale.path());
            }
        }
        assert!(snapshot.matches_image(dir.join(name))?);
        Ok(())
    };
    for kind in [ThemeKind::Dark, ThemeKind::Light] {
        let label = format!("{kind:?}").to_lowercase();
        let gallery = Gallery { kind, ..Gallery::default() };
        let mut ui = simulator(gallery.view());
        let target = ui.find(id(chrome::rail_item_id("production"))).expect("avatar");
        assert!(ui.find("production").is_err(), "the name is not on screen until the avatar is hovered");
        ui.point_at(target.bounds().center());
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: target.bounds().center() })]);
        save(&mut ui, gallery.theme(), &format!("chrome-{label}-rail-hover"))?;

        let gallery = Gallery { kind, menu: Some(0), ..Gallery::default() };
        save(&mut simulator(gallery.view()), gallery.theme(), &format!("chrome-{label}-menu"))?;
        let gallery = Gallery { kind, rail_menu: Some(1), ..Gallery::default() };
        save(&mut simulator(gallery.view()), gallery.theme(), &format!("chrome-{label}-rail-menu"))?;
        let gallery = Gallery { kind, dialog: true, ..Gallery::default() };
        save(&mut simulator(gallery.view()), gallery.theme(), &format!("chrome-{label}-dialog"))?;
    }
    Ok(())
}

#[test]
fn title_bar_menus_open_switch_and_dismiss() {
    let mut gallery = Gallery::default();
    drive(&mut gallery, |ui| {
        assert!(ui.find("Quit").is_err(), "menus start closed");
        ui.click("File").expect("menu title");
    });
    assert_eq!(gallery.menu, Some(0));
    drive(&mut gallery, |ui| {
        ui.find("Open dialog...").expect("File menu rows");
        ui.find("Quit").expect("File menu rows");
        ui.click("View").expect("another title while a menu is open");
    });
    assert_eq!(gallery.menu, Some(1));
    drive(&mut gallery, |ui| {
        assert!(ui.find("Quit").is_err());
        ui.click("Light theme").expect("View menu row");
    });
    assert_eq!(gallery.kind, ThemeKind::Light);
    assert_eq!(gallery.menu, None, "choosing a row closes the menu");

    // A disabled row sends nothing; a press outside the menu closes it.
    gallery.update(Message::Menu(Some(0)));
    drive(&mut gallery, |ui| {
        ui.click("Not available").expect("disabled row");
    });
    assert_eq!(gallery.menu, Some(0));
    drive(&mut gallery, |ui| {
        ui.click("Status vocabulary").expect("somewhere on the page");
    });
    assert_eq!(gallery.menu, None);
}

#[test]
fn title_bar_reports_window_actions() -> Result<(), Error> {
    let controls = |maximized| WindowControls {
        maximized,
        on_drag: "drag",
        on_toggle_maximize: "maximize",
        on_minimize: "minimize",
        on_close: "close",
    };
    let bar = |maximized| {
        chrome::title_bar(
            Theme::dark(),
            &["File"],
            None,
            |_| "open",
            |_| "hover",
            "My window",
            None,
            Some(controls(maximized)),
        )
    };
    let mut ui = simulator(bar(false));
    ui.click(id(chrome::MINIMIZE_ID))?;
    ui.click(id(chrome::MAXIMIZE_ID))?;
    ui.click(id(chrome::CLOSE_ID))?;
    // Pressing the title moves the window; the click also counts as a press.
    ui.click("My window")?;
    let messages: Vec<&str> = ui.into_messages().filter(|m| *m != "hover").collect();
    assert_eq!(messages, ["minimize", "maximize", "close", "drag"]);

    // Under the desktop's own title bar there are no window buttons.
    let plain: Element<'_, &str> =
        chrome::title_bar(Theme::dark(), &["File"], None, |_| "open", |_| "hover", "My window", None, None);
    let mut ui = simulator(plain);
    assert!(ui.find(id(chrome::CLOSE_ID)).is_err());
    ui.click("File")?;
    assert!(ui.into_messages().any(|m| m == "open"));
    Ok(())
}

#[test]
fn dialog_opens_from_the_menu_and_closes() {
    let mut gallery = Gallery::default();
    gallery.update(Message::Menu(Some(0)));
    drive(&mut gallery, |ui| {
        ui.click("Open dialog...").expect("menu row");
    });
    assert!(gallery.dialog);
    drive(&mut gallery, |ui| {
        ui.find("A dialog").expect("dialog title");
        // The page behind the dialog does not react.
        ui.click("Buttons").expect("nav item behind the backdrop");
    });
    assert_eq!(gallery.nav, 0);
    assert!(!gallery.dialog, "a press on the backdrop closes the dialog");

    gallery.update(Message::Dialog(true));
    drive(&mut gallery, |ui| {
        ui.click(id(chrome::DIALOG_CLOSE_ID)).expect("close button");
    });
    assert!(!gallery.dialog);
}

#[test]
fn stars_toggle() {
    let mut gallery = Gallery { nav: 6, ..Gallery::default() };
    assert_eq!(gallery.starred, ["staging"]);
    drive(&mut gallery, |ui| {
        ui.click(id("star:lab")).expect("star");
        ui.click(id("star:staging")).expect("star");
    });
    assert_eq!(gallery.starred, ["lab"]);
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
        vec![Cell::Mono(format!("row-{row}").into()), if row == 1 { Cell::Empty } else { Cell::Secondary("3d".into()) }]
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
            detail::section(theme, "Labels", detail::pairs(theme, pairs, detail::body_width(360.0), None)),
            detail::section(theme, "Annotations", detail::pairs(theme, [], detail::body_width(360.0), None)),
            detail::section(theme, "Conditions", detail::conditions(theme, conditions)),
        ],
    );
    let meta = detail::meta_line(theme, None, "Pod", Some("shop".into()), Some((Status::Ok, "Running".into())));
    // The panel at its narrowest: every chip stays inside the body, with
    // the same padding at the right as at the left.
    let panel: Element<'_, &str> =
        iced::widget::container(detail::side_panel(theme, "web-1", meta, 360.0, "close", body)).width(360.0).into();
    let mut ui = simulator(panel);
    for text in ["Pod", "in shop", "Running", "web-1", "Labels", "app=web", "flag", "None", "Ready", "True", "3d ago"] {
        ui.find(text).unwrap_or_else(|_| panic!("the panel should show {text}"));
    }
    let (cut, was_cut) = detail::chip_label(&format!("note={}", "x".repeat(200)), detail::body_width(360.0));
    assert!(was_cut && cut.ends_with('\u{2026}'));
    let chip = ui.find(cut.as_str())?.bounds();
    let label = ui.find("app=web")?.bounds();
    let left = label.x - 6.0;
    assert!((left - plancia_ui::space::SPACE_4).abs() < 0.5, "chips start at the padding: {left}");
    let right = chip.x + chip.width + 6.0;
    assert!(right <= 360.0 - plancia_ui::space::SPACE_4 + 0.5, "the long chip ends at {right} of 360");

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
    let before = gallery.yaml.source();
    drive(&mut gallery, |ui| {
        assert!(ui.find("app=web").is_err());
        ui.click(iced_test::selector::id("missing")).ok();
        ui.typewrite("changed");
    });
    assert_eq!(gallery.yaml.source(), before);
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

#[test]
fn gallery_accordion_opens_groups_and_selects_items() {
    let mut gallery = Gallery { nav: 8, ..Gallery::default() };
    assert_eq!(gallery::NAV[8], "Navigation");
    drive(&mut gallery, |ui| {
        ui.find("131").expect("the count of the selected kind");
        assert!(ui.find("Role bindings").is_err(), "closed group");
        ui.click("Access Control").expect("group");
    });
    assert_eq!(gallery.groups_open, ["Workloads", "Access Control"]);
    drive(&mut gallery, |ui| {
        ui.click("Role bindings").expect("item");
        ui.click("Workloads").expect("group");
    });
    assert_eq!(gallery.group_item, "Role bindings");
    assert_eq!(gallery.groups_open, ["Access Control"]);
    // Selecting an item of a closed group opens the group.
    gallery.update(Message::GroupItem("Widget"));
    assert_eq!(gallery.groups_open, ["Access Control", "Custom Resources"]);
}

#[test]
fn toasts_stack_and_can_be_dismissed() {
    let mut gallery = Gallery { nav: 2, ..Gallery::default() };
    drive(&mut gallery, |ui| {
        ui.click("Toast: success").expect("button");
        ui.click("Toast: failure").expect("button");
    });
    assert_eq!(gallery.toasts.shown().len(), 2);
    let failure = gallery.toasts.shown()[1].id;
    drive(&mut gallery, |ui| {
        ui.find("Copied web-7d4b9c-x2x9p").expect("the success");
        ui.find("Could not reach the clipboard").expect("the failure");
    });
    gallery.update(Message::DismissToast(failure));
    assert_eq!(gallery.toasts.shown().len(), 1);
}

#[test]
fn a_loading_table_shows_its_header_and_an_empty_state_its_way_on() -> Result<(), Error> {
    let columns = [Column::new("Name", ColumnWidth::Fill(1)), Column::new("Age", ColumnWidth::Fixed(80.0)).right()];
    let table: Element<'_, ()> = Table::new(Theme::dark(), &columns, 0, |_| Vec::new()).loading(true).view();
    let mut ui = simulator(table);
    ui.find("NAME")?;
    ui.find("AGE")?;

    let clear =
        widget::text_button(Theme::dark(), "Clear the filter", plancia_ui::style::Btn::Secondary, Some("clear"));
    let state: Element<'_, &str> = plancia_ui::empty::empty(
        Theme::dark(),
        plancia_ui::Icon::Search,
        "Nothing matches \u{201c}zz\u{201d}",
        "None of the 40 pods contains it.",
        Some(clear),
    );
    let mut ui = simulator(state);
    ui.find("None of the 40 pods contains it.")?;
    ui.click("Clear the filter")?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), ["clear"]);
    Ok(())
}

#[test]
fn the_confirmation_dialog_names_what_it_is_about() {
    let mut gallery = Gallery { nav: 2, ..Gallery::default() };
    drive(&mut gallery, |ui| {
        assert!(ui.find("Delete 12 pods?").is_err());
        ui.click("Delete 12 pods...").expect("button");
    });
    assert!(gallery.confirming);
    drive(&mut gallery, |ui| {
        for text in ["Delete 12 pods?", "shop", "staging", "web-7d4b9c-00007", "and 4 more", "Cancel", "Delete 12 pods"]
        {
            ui.find(text).unwrap_or_else(|_| panic!("the dialog should show {text}"));
        }
        assert!(ui.find("web-7d4b9c-00008").is_err(), "only eight are named");
        ui.click("Cancel").expect("cancel");
    });
    assert!(!gallery.confirming);

    // With the keyboard: focus starts on Cancel, so Enter does not delete;
    // Right moves to the action and Enter then runs it.
    use plancia_ui::chrome::DialogKey;
    gallery.update(Message::Confirm(true));
    gallery.update(Message::ConfirmKey(DialogKey::Enter));
    assert!(!gallery.confirming && !gallery.confirmed);
    gallery.update(Message::Confirm(true));
    assert_eq!(gallery.confirm_button, plancia_ui::confirm::CANCEL, "focus starts on Cancel again");
    gallery.update(Message::ConfirmKey(DialogKey::Right));
    assert!(gallery.confirming && gallery.confirm_keyboard);
    gallery.update(Message::ConfirmKey(DialogKey::Enter));
    assert!(!gallery.confirming && gallery.confirmed);
}

/// Text aligned to the right keeps the same distance from the line after
/// its column as text aligned to the left keeps from the line before it.
#[test]
fn right_aligned_cells_and_headers_keep_clear_of_the_separator() -> Result<(), Error> {
    use plancia_ui::space::SPACE_3;
    use plancia_ui::table::{Resize, Sort, column_widths, separator_x};
    for width in [48.0, 88.0, 300.0] {
        let columns = [
            Column::new("Name", ColumnWidth::Fill(1)),
            Column::new("Restarts", ColumnWidth::Fixed(width)).right(),
            Column::new("Node", ColumnWidth::Fill(1)),
        ];
        let widths = column_widths(&columns, 1000.0);
        let line = separator_x(&widths, 1);
        for sort in [None, Some(Sort { column: 1, descending: true })] {
            let table: Element<'_, ()> = Table::new(Theme::dark(), &columns, 1, |_| {
                vec![Cell::Text("web".into()), Cell::Number("7".into()), Cell::Text("node-a".into())]
            })
            .sort(sort)
            .on_sort(|_| ())
            .on_resize(|_, _: Resize| ())
            .view();
            let mut ui = simulator(table);
            let number = ui.find("7")?.bounds();
            assert!(
                line - (number.x + number.width) >= SPACE_3 - 0.5,
                "the number ends {} px before the line at width {width}",
                line - (number.x + number.width)
            );
            // The next column starts as far after the line.
            let next = ui.find("node-a")?.bounds();
            assert!((next.x - line - SPACE_3).abs() < 0.5);
            // The header: its title, or the sort arrow after it.
            if width >= 88.0 {
                let title = ui.find("RESTARTS")?.bounds();
                let arrow = if sort.is_some() { plancia_ui::space::ICON_XS + plancia_ui::space::SPACE_1 } else { 0.0 };
                let end = title.x + title.width + arrow;
                assert!(line - end >= SPACE_3 - 0.5, "the header ends {} px before the line", line - end);
            }
        }
    }
    Ok(())
}

#[test]
fn banners_start_with_a_capital_and_the_current_chip_is_neutral() -> Result<(), Error> {
    use plancia_ui::ColorToken as T;
    let theme = Theme::dark();
    assert_eq!(widget::sentence("pods is forbidden".into()), "Pods is forbidden");
    assert_eq!(widget::sentence("Already fine".into()), "Already fine");
    assert_eq!(widget::sentence(String::new()), "");
    let banner: Element<'_, ()> =
        widget::banner(theme, plancia_ui::style::Banner::Error, "pods is forbidden: no access.", None);
    simulator(banner).find("Pods is forbidden: no access.")?;

    let chip = plancia_ui::style::chip(theme)(&iced::Theme::Dark);
    assert_eq!(chip.background, Some(theme.color(T::NeutralSoft).into()));
    assert_eq!(chip.text_color, Some(theme.color(T::TextSecondary)));

    // The search field holds its icon: nothing stands beside the field.
    let field: Element<'_, String> = plancia_ui::input::search(theme, "Filter this list", "", |value| value);
    let mut ui = simulator(iced::widget::container(field).width(260));
    let bounds = ui.find("Filter this list")?.bounds();
    assert_eq!((bounds.x, bounds.width), (0.0, 260.0), "the field takes the whole width, the icon lies in it");
    Ok(())
}
