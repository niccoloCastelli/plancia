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
        ["one", "two"].into_iter().enumerate().map(move |(i, label)| {
            Tab::new(label, i == active, format!("select {label}"))
                .status(Some(Status::Ok))
                .on_close((i > 0).then(|| format!("close {label}")))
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
fn tabs_show_icons_cut_long_names_and_join_the_content() -> Result<(), Error> {
    use plancia_ui::Icon;
    use plancia_ui::space::{BORDER_WIDTH, TAB_CLOSE, TAB_HEIGHT};
    // A crowded strip cuts names in the middle: both ends of a pod's name stay.
    assert_eq!(widget::tab_label_room(1), 36);
    assert_eq!(widget::tab_label_room(8), 21);
    assert_eq!(widget::tab_label_room(40), 10);
    assert_eq!(widget::tab_label("web-7d9f8b6c5d-x2x4q", 36), ("web-7d9f8b6c5d-x2x4q".to_string(), false));
    assert_eq!(widget::tab_label("web-7d9f8b6c5d-x2x4q", 11), ("web-7\u{2026}x2x4q".to_string(), true));

    let tabs = (0..3).map(|i| {
        Tab::new("web-a", i == 1, format!("select {i}"))
            .key(format!("t{i}"))
            .icon(Some(if i == 0 { Icon::Terminal } else { Icon::ScrollText }))
            .focused(i == 1)
            .on_close(Some(format!("close {i}")))
    });
    let mut ui = simulator(widget::tab_bar(Theme::light(), tabs, None));
    // The strip is one tab-height tall, with its hairline under it.
    let first = ui.find(id(widget::tab_id("t0")))?.bounds();
    let close = ui.find(id(widget::tab_close_id("t0")))?.bounds();
    assert!(first.y >= 2.0 && first.y + first.height <= TAB_HEIGHT, "{first:?}");
    assert_eq!((close.width, close.height), (TAB_CLOSE, TAB_CLOSE));
    assert!(close.x >= first.x + first.width - TAB_CLOSE - 8.0, "the close button is at the tab's right end");
    assert!(close.y + close.height <= TAB_HEIGHT + BORDER_WIDTH);
    // Tabs with the same name are told apart by their keys.
    ui.click(id(widget::tab_id("t2")))?;
    ui.click(id(widget::tab_close_id("t1")))?;
    let messages: Vec<String> = ui.into_messages().collect();
    assert_eq!(messages, ["select 2", "close 1"]);
    Ok(())
}

#[test]
fn a_dock_lies_under_the_page_collapses_and_maximises() -> Result<(), Error> {
    use plancia_ui::dock::{self, Mode};
    use plancia_ui::space::{BORDER_WIDTH, DOCK_HEIGHT, TAB_HEIGHT};
    #[derive(Debug, Clone, PartialEq)]
    enum Said {
        Edge(dock::Event),
        Mode(Mode),
        Pressed,
    }
    let t = Theme::dark();
    let build = |state: dock::State, mode: Mode| -> Element<'_, Said> {
        let strip =
            widget::tab_bar(t, [Tab::new("web-a", true, Said::Pressed)], Some(dock::controls(t, mode, Said::Mode)));
        let content = dock::pressed(widget::muted(t, "the log"), Said::Pressed);
        dock::dock(t, &state, mode, 640.0, Said::Edge, widget::muted(t, "the page"), strip, content)
    };
    // Open: the page, then the dock at its height from the bottom edge.
    let mut ui = simulator(build(dock::State::default(), Mode::Open));
    let edge = ui.find(id(dock::HANDLE_ID))?.bounds();
    assert_eq!(edge.y, 640.0 - DOCK_HEIGHT);
    let log = ui.find("the log")?.bounds();
    assert!(log.y >= edge.y + TAB_HEIGHT + BORDER_WIDTH, "the content is under the strip: {log:?}");
    assert!(ui.find("the page")?.bounds().y < edge.y);
    // A press on the edge starts a drag; a press in the content is heard
    // by the application; the buttons ask for the other modes.
    ui.click(id(dock::HANDLE_ID))?;
    ui.click("the log")?;
    ui.click(id(dock::COLLAPSE_ID))?;
    ui.click(id(dock::MAXIMISE_ID))?;
    let said: Vec<Said> =
        ui.into_messages().filter(|said| !matches!(said, Said::Edge(dock::Event::Hover(_)))).collect();
    assert_eq!(
        said,
        [Said::Edge(dock::Event::Grab), Said::Pressed, Said::Mode(Mode::Collapsed), Said::Mode(Mode::Maximised)]
    );

    // Collapsed: the page down to the strip, no content, no edge.
    let mut ui = simulator(build(dock::State::default(), Mode::Collapsed));
    assert!(ui.find("the log").is_err() && ui.find(id(dock::HANDLE_ID)).is_err());
    let strip = ui.find("web-a")?.bounds();
    assert!(strip.y > 640.0 - TAB_HEIGHT - BORDER_WIDTH, "{strip:?}");
    ui.find("the page")?;
    ui.click(id(dock::COLLAPSE_ID))?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Said::Mode(Mode::Open)]);

    // Maximised: the strip at the top, the page not shown.
    let mut ui = simulator(build(dock::State::default(), Mode::Maximised));
    assert!(ui.find("the page").is_err());
    assert!(ui.find("web-a")?.bounds().y < TAB_HEIGHT);
    ui.find("the log")?;
    ui.click(id(dock::MAXIMISE_ID))?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Said::Mode(Mode::Open)]);
    Ok(())
}

/// A log of four lines, as the application would show it: `selected` are
/// the bytes of each line that are selected, `dragging` whether the
/// button is down.
fn small_log<'a>(
    selected: &'a [Option<std::ops::Range<usize>>],
    dragging: bool,
    wrap: bool,
) -> Element<'a, plancia_ui::log::Pick> {
    use plancia_ui::log::{self, Line, PickKind, Selecting};
    const TEXTS: [&str; 4] = ["GET /health 200", "GET /cart 500", "", "POST /pay 502"];
    log::log_view(
        Theme::dark(),
        TEXTS.len(),
        |at| Line::plain(Some("10:00:00"), None, TEXTS[at]),
        40,
        wrap,
        0.0,
        iced::widget::Id::new("log"),
        // A scroll and a release are told as picks no pointer makes.
        |_| log::Pick { line: usize::MAX, offset: 0, kind: PickKind::Press },
        Some(Selecting {
            range: Box::new(move |at| selected.get(at).cloned().flatten()),
            dragging,
            on_pick: Box::new(|pick| pick),
            on_release: log::Pick { line: usize::MAX, offset: 1, kind: PickKind::Press },
            sideways: 0.0,
            reach: None,
            scrolling: (0, 0),
            on_scrolling: Box::new(|_| log::Pick { line: usize::MAX, offset: 2, kind: PickKind::Press }),
            // A right press is told as a pick no pointer makes either:
            // 1000 and how far down the view it was.
            on_context: Some(Box::new(|at| log::Pick {
                line: usize::MAX,
                offset: 1000 + at.y as usize,
                kind: PickKind::Press,
            })),
        }),
    )
}

#[test]
fn a_right_press_in_a_log_asks_for_its_menu_and_keeps_the_selection() {
    use plancia_ui::log::Pick;
    let right = || Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right));
    let lifted = || Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right));
    let nothing = [None, None, None, None];

    // Over the lines: where it was, counted from the corner of the view;
    // no place in the text is picked, so what is selected stays.
    let mut ui = simulator(small_log(&nothing, false, false));
    ui.point_at(iced::Point::new(120.0, 40.0));
    let _ = ui.simulate([right(), lifted()]);
    let told: Vec<Pick> = ui.into_messages().collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!((told[0].line, told[0].offset), (usize::MAX, 1040));

    // Under the last line too: the view is the log, not only its text.
    let mut ui = simulator(small_log(&nothing, false, false));
    ui.point_at(iced::Point::new(120.0, 300.0));
    let _ = ui.simulate([right(), lifted()]);
    assert_eq!(ui.into_messages().map(|pick| pick.offset).collect::<Vec<_>>(), [1300]);
}

/// What a log with long lines tells while text is selected in it.
#[derive(Debug, Clone, PartialEq)]
enum Told {
    Pick(plancia_ui::log::Pick),
    Release,
    Scrolling((i8, i8)),
    Scrolled,
}

/// A hundred lines of three hundred characters, scrolled as `at` says
/// (sideways, down), with the button down and the view scrolling by
/// itself at `scrolling`.
fn long_log<'a>(at: (f32, f32), scrolling: (i8, i8), reach: Option<(usize, usize)>, wrap: bool) -> Element<'a, Told> {
    use plancia_ui::log::{self, Line, Selecting};
    static TEXT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| "0123456789".repeat(30));
    log::log_view(
        Theme::dark(),
        100,
        |_| Line::plain(None, None, TEXT.as_str()),
        300,
        wrap,
        at.1,
        iced::widget::Id::new("log"),
        |_| Told::Scrolled,
        Some(Selecting {
            range: Box::new(|_| None),
            dragging: true,
            on_pick: Box::new(Told::Pick),
            on_release: Told::Release,
            sideways: at.0,
            reach,
            scrolling,
            on_scrolling: Box::new(Told::Scrolling),
            on_context: None,
        }),
    )
}

#[test]
fn a_drag_held_at_an_edge_of_a_log_scrolls_it_and_reaches_further() {
    use plancia_ui::log::{EDGE_FASTEST, Pick, PickKind, edge_speed};
    let bounds = iced::Rectangle::new(iced::Point::ORIGIN, Size::new(1000.0, 640.0));
    let speed = |x: f32, y: f32| edge_speed(iced::Point::new(x, y), bounds, false);
    // Inside nothing scrolls; within 16 px of an edge one step; one more
    // for every 24 px past it, up to the fastest.
    assert_eq!(speed(500.0, 300.0), (0, 0));
    assert_eq!((speed(990.0, 300.0), speed(1010.0, 300.0)), ((1, 0), (1, 0)));
    assert_eq!((speed(1030.0, 300.0), speed(1100.0, 300.0)), ((2, 0), (5, 0)));
    assert_eq!((speed(10.0, 300.0), speed(-30.0, 300.0)), ((-1, 0), (-2, 0)));
    assert_eq!((speed(500.0, 630.0), speed(500.0, 700.0), speed(500.0, -10.0)), ((0, 1), (0, 3), (0, -1)));
    assert_eq!(speed(9000.0, -9000.0), (EDGE_FASTEST, -EDGE_FASTEST));
    assert_eq!(
        edge_speed(iced::Point::new(1100.0, 700.0), bounds, true),
        (0, 3),
        "wrapped lines do not scroll sideways"
    );

    let moved = |position| Event::Mouse(mouse::Event::CursorMoved { position });
    let redraw = || Event::Window(iced::window::Event::RedrawRequested(iced::time::Instant::now()));
    let release = || Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    // What the view tells when the pointer does this, without the scrolls.
    let told = |view: Element<'_, Told>, at: iced::Point, events: Vec<Event>| -> Vec<Told> {
        let mut ui = simulator(view);
        ui.point_at(at);
        let _ = ui.simulate(events);
        ui.into_messages().filter(|told| *told != Told::Scrolled).collect()
    };
    // The place a pick names: lines are 18 px under 8 px of padding,
    // characters 7.2 px after 12 px.
    let extend = |told: &[Told]| -> (usize, usize) {
        match told.iter().rev().find_map(|told| if let Told::Pick(pick) = told { Some(*pick) } else { None }) {
            Some(Pick { line, offset, kind: PickKind::Extend }) => (line, offset),
            other => panic!("no pick that extends: {other:?} in {told:?}"),
        }
    };
    let near = |offset: usize, x: f32| (offset as f32 - x / 7.2).abs() <= 1.0;

    // The pointer comes to the right edge: the view is asked to scroll.
    let at = iced::Point::new(992.0, 100.0);
    assert!(told(long_log((0.0, 0.0), (0, 0), None, false), at, vec![moved(at)]).contains(&Told::Scrolling((1, 0))));
    // Past the edge: faster, and the selection reaches to the last
    // character in view on the line beside the pointer.
    let out = iced::Point::new(1100.0, 100.0);
    let said = told(long_log((0.0, 0.0), (1, 0), None, false), out, vec![moved(out)]);
    assert!(said.contains(&Told::Scrolling((5, 0))), "{said:?}");
    let (line, offset) = extend(&said);
    assert!(line == 5 && near(offset, 1000.0 - 12.0), "line {line}, byte {offset}");
    // The pointer is held still out there; the view has scrolled 720 px
    // on its timer and draws again: the selection reaches further,
    // without a move of the pointer and without asking for the same speed.
    let said = told(long_log((720.0, 0.0), (5, 0), Some((line, offset)), false), out, vec![redraw()]);
    assert!(!said.iter().any(|told| matches!(told, Told::Scrolling(_))), "{said:?}");
    let (line, further) = extend(&said);
    assert!(line == 5 && near(further, 720.0 + 1000.0 - 12.0), "line {line}, byte {further}");
    // Drawn again with nothing changed, nothing is told again.
    assert_eq!(told(long_log((720.0, 0.0), (5, 0), Some((line, further)), false), out, vec![redraw()]), []);

    // Past the left edge the view scrolls back, and the selection
    // reaches to the first character in view.
    let left = iced::Point::new(-30.0, 100.0);
    let said = told(long_log((720.0, 0.0), (5, 0), Some((line, further)), false), left, vec![moved(left)]);
    assert!(said.contains(&Told::Scrolling((-2, 0))), "{said:?}");
    let (line, offset) = extend(&said);
    assert!(line == 5 && near(offset, 720.0 - 12.0), "line {line}, byte {offset}");

    // Under the view it scrolls down and reaches to the last line in
    // view; above it, up and to the first.
    let below = iced::Point::new(300.0, 700.0);
    let said = told(long_log((0.0, 180.0), (0, 0), None, false), below, vec![moved(below)]);
    assert!(said.contains(&Told::Scrolling((0, 3))), "{said:?}");
    let (line, offset) = extend(&said);
    assert!(line == 45 && near(offset, 300.0 - 12.0), "line {line}, byte {offset}");
    let above = iced::Point::new(300.0, -10.0);
    let said = told(long_log((0.0, 180.0), (0, 3), None, false), above, vec![moved(above)]);
    assert!(said.contains(&Told::Scrolling((0, -1))), "{said:?}");
    assert_eq!(extend(&said).0, 9);

    // Back inside the view asks it to stop; the lines say where the
    // pointer is, as they always do.
    let inside = iced::Point::new(500.0, 100.0);
    let said = told(long_log((720.0, 0.0), (5, 0), None, false), inside, vec![moved(inside)]);
    assert!(said.contains(&Told::Scrolling((0, 0))), "{said:?}");
    let (line, offset) = extend(&said);
    assert!(line == 5 && near(offset, 500.0 - 12.0), "line {line}, byte {offset}: the test's view is not scrolled");
    // The release is heard out there too.
    assert!(told(long_log((0.0, 0.0), (5, 0), None, false), out, vec![release()]).contains(&Told::Release));
    // Wrapped lines scroll up and down only.
    let said = told(long_log((0.0, 0.0), (0, 0), None, true), iced::Point::new(1100.0, 700.0), vec![moved(out)]);
    assert!(said.contains(&Told::Scrolling((0, 3))), "{said:?}");
}

#[test]
fn the_pointer_picks_places_in_the_text_of_a_log() {
    use plancia_ui::log::{Pick, PickKind};
    use plancia_ui::space::{CODE_LINE_HEIGHT, SPACE_2, SPACE_3};
    // Where a character of a line is: lines are 18 px tall under 8 px of
    // padding, characters of the monospace face 7.2 px wide after 12 px.
    let at = |line: usize, column: usize| {
        iced::Point::new(
            SPACE_3 + 7.2 * column as f32 + 1.0,
            SPACE_2 + CODE_LINE_HEIGHT * line as f32 + CODE_LINE_HEIGHT / 2.0,
        )
    };
    let press = || Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let release = || Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    let moved = |position| Event::Mouse(mouse::Event::CursorMoved { position });
    let picks =
        |ui: Simulator<'_, Pick>| -> Vec<Pick> { ui.into_messages().filter(|pick| pick.line != usize::MAX).collect() };
    let nothing = [None, None, None, None];

    // A press says the line and the byte under the pointer, the time
    // before the text included ("10:00:00 GET /cart 500").
    let mut ui = simulator(small_log(&nothing, false, false));
    ui.point_at(at(1, 13));
    let _ = ui.simulate([press(), release()]);
    // Right of a short line is its end; so is a press on an empty line.
    ui.point_at(iced::Point::new(900.0, at(3, 0).y));
    let _ = ui.simulate([press(), release()]);
    ui.point_at(at(2, 30));
    let _ = ui.simulate([press(), release()]);
    // While no button is down a move says nothing.
    let _ = ui.simulate([moved(at(0, 3))]);
    assert_eq!(
        picks(ui),
        [
            Pick { line: 1, offset: 13, kind: PickKind::Press },
            Pick { line: 3, offset: 22, kind: PickKind::Press },
            Pick { line: 2, offset: 9, kind: PickKind::Press },
        ]
    );

    // The release of a click in the view is told, also when it comes
    // together with its press.
    let mut ui = simulator(small_log(&nothing, false, false));
    ui.point_at(at(1, 2));
    let _ = ui.simulate([press(), release()]);
    let told: Vec<Pick> = ui.into_messages().collect();
    assert_eq!(told.last(), Some(&Pick { line: usize::MAX, offset: 1, kind: PickKind::Press }));

    // A second press in the same place is a double click, a third a triple.
    let mut ui = simulator(small_log(&nothing, false, false));
    ui.point_at(at(0, 14));
    let _ = ui.simulate([press(), release(), press(), release(), press(), release()]);
    let kinds: Vec<PickKind> = picks(ui).into_iter().map(|pick| pick.kind).collect();
    assert_eq!(kinds, [PickKind::Press, PickKind::Word, PickKind::Line]);

    // With Shift held a press reaches from where the selection began.
    let mut ui = simulator(small_log(&nothing, false, false));
    let _ = ui.simulate([Event::Keyboard(iced::keyboard::Event::ModifiersChanged(iced::keyboard::Modifiers::SHIFT))]);
    ui.point_at(at(3, 12));
    let _ = ui.simulate([press()]);
    assert_eq!(picks(ui), [Pick { line: 3, offset: 12, kind: PickKind::Extend }]);

    // While the button is down, a move reaches to the line under the
    // pointer, and the release is heard wherever the pointer is.
    let selected = [Some(13..usize::MAX), Some(0..usize::MAX), Some(0..usize::MAX), Some(0..4)];
    let mut ui = simulator(small_log(&selected, true, false));
    ui.point_at(at(3, 4));
    let _ = ui.simulate([moved(at(3, 4))]);
    ui.point_at(iced::Point::new(5.0, 630.0));
    let _ = ui.simulate([moved(iced::Point::new(5.0, 630.0)), release()]);
    // (At the edge the view also asks to be scrolled: that is another test.)
    let messages: Vec<Pick> = ui.into_messages().filter(|pick| pick.offset != 2 || pick.line != usize::MAX).collect();
    assert_eq!(
        messages,
        [
            Pick { line: 3, offset: 4, kind: PickKind::Extend },
            Pick { line: usize::MAX, offset: 1, kind: PickKind::Press },
        ]
    );

    // Wrapped lines are picked the same way.
    let mut ui = simulator(small_log(&selected, false, true));
    ui.point_at(at(1, 9));
    let _ = ui.simulate([press()]);
    assert_eq!(picks(ui), [Pick { line: 1, offset: 9, kind: PickKind::Press }]);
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

/// A notice too long for one line is not cut: its text goes on to the
/// next line, up to three, and the toast is taller, never wider.
#[test]
fn a_long_toast_wraps_and_grows_taller() {
    use plancia_ui::toast::{self, Kind};
    let mut gallery = Gallery { nav: 2, ..Gallery::default() };
    gallery.toasts.push(Kind::Success, "Copied web-1", 0);
    let batch = "Environment on 4 resources: 3 succeeded, 1 failed.";
    gallery.toasts.push(Kind::Failure, batch, 0);
    let (lines, cut) = toast::lines(batch, 284.0);
    assert_eq!((lines.len(), cut), (2, false));
    drive(&mut gallery, |ui| {
        let short = ui.find("Copied web-1").expect("the short one").bounds();
        // Both lines are drawn whole, one under the other, in the same
        // column as the short notice above.
        let first = ui.find(lines[0].as_str()).expect("the first line").bounds();
        let second = ui.find(lines[1].as_str()).expect("the second line").bounds();
        assert_eq!(second.y - first.y, toast::LINE);
        assert_eq!((first.x, second.x), (short.x, short.x), "the toast is no wider");
        // The toast under the short one starts one gap below it, and
        // takes two lines where the short one takes one.
        assert_eq!(first.y - short.y, toast::height(1) + 8.0);
        assert_eq!(toast::height(2) - toast::height(1), toast::LINE);
        assert!(first.width <= 284.0 && second.width <= 284.0);
    });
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

/// A table whose columns do not fit scrolls sideways: the first column
/// stays, the others and their headers move together, and everything in
/// it still answers where it is drawn.
#[test]
fn a_table_wider_than_its_room_scrolls_sideways() -> Result<(), Error> {
    use plancia_ui::space::SPACE_3;
    use plancia_ui::table::{Resize, Sideways, Span, column_widths};

    #[derive(Debug, Clone, PartialEq)]
    enum Did {
        Select(usize),
        Resize(usize, Resize),
        Sideways(Sideways),
    }
    let columns = [
        Column::new("Name", ColumnWidth::Fixed(200.0)),
        Column::new("Node", ColumnWidth::Fixed(200.0)),
        Column::new("Zone", ColumnWidth::Fixed(200.0)),
        Column::new("Image", ColumnWidth::Fixed(200.0)),
    ];
    let cells = |row: usize| {
        vec![
            Cell::Text(format!("pod-{row}").into()),
            Cell::Text(format!("node-{row}").into()),
            Cell::Text(format!("zone-{row}").into()),
            Cell::Text(format!("image-{row}").into()),
        ]
    };
    let table = |width: f32, offset: f32| -> Element<'_, Did> {
        let table = Table::new(Theme::dark(), &columns, 6, cells)
            .sideways(offset, false)
            .hovered(true)
            .on_select(Did::Select)
            .on_resize(Did::Resize)
            .on_sideways(Did::Sideways)
            .view();
        iced::widget::container(table).width(width).height(400).into()
    };
    let x_of = |ui: &mut Simulator<'_, Did>, text: &str| ui.find(text).map(|found| found.bounds().x);

    // Wide enough: nothing scrolls, and an offset left over changes nothing.
    let widths = column_widths(&columns, 900.0);
    assert!(!Span::new(&widths, 900.0).scrolls());
    let mut fits = simulator(table(900.0, 0.0));
    let mut stale = simulator(table(900.0, 120.0));
    for text in ["NAME", "IMAGE", "pod-2", "image-2"] {
        assert_eq!(x_of(&mut fits, text)?, x_of(&mut stale, text)?, "{text} stays where it is");
    }
    assert_eq!(x_of(&mut fits, "IMAGE")?, SPACE_3 + 3.0 * (200.0 + SPACE_3), "nothing is cut or squeezed");

    // In 500 px the columns keep their widths and the table scrolls.
    let span = Span::new(&column_widths(&columns, 500.0), 500.0);
    assert!(span.scrolls());
    assert_eq!(span.max(), 3.0 * 200.0 + 3.0 * SPACE_3 - (500.0 - 200.0 - 2.0 * SPACE_3));
    let mut start = simulator(table(500.0, 0.0));
    let mut moved = simulator(table(500.0, 150.0));
    for text in ["NAME", "pod-2"] {
        assert_eq!(x_of(&mut start, text)?, x_of(&mut moved, text)?, "the first column stays");
    }
    for text in ["NODE", "ZONE", "node-2", "zone-2"] {
        let (before, after) = (x_of(&mut start, text)?, x_of(&mut moved, text)?);
        assert_eq!(before - after, 150.0, "{text} moved with the table, header and cells alike");
    }
    // Past the end is drawn as the end.
    let mut end = simulator(table(500.0, 5000.0));
    assert_eq!(x_of(&mut start, "IMAGE")? - x_of(&mut end, "IMAGE")?, span.max());

    // Scrolled, a press on a row selects that row.
    let mut ui = simulator(table(500.0, 150.0));
    ui.click("zone-3")?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Did::Select(3)]);

    // The handle at the right edge of a scrolled column resizes that column.
    let mut ui = simulator(table(500.0, 150.0));
    let zone = ui.find("ZONE")?.bounds();
    ui.point_at(iced::Point::new(zone.x + 200.0 - 3.0, zone.y + 4.0));
    let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))]);
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Did::Resize(2, Resize::Grab(200.0))]);

    // A header scrolled under the first column cannot be pressed there.
    let mut ui = simulator(table(500.0, 150.0));
    let node = ui.find("NODE")?.bounds();
    assert!(node.x < SPACE_3 + 200.0, "the Node header starts under the name column");
    ui.point_at(iced::Point::new(node.x + 2.0, node.y + 4.0));
    let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))]);
    let hit: Vec<Did> = ui.into_messages().collect();
    assert!(!hit.iter().any(|did| matches!(did, Did::Resize(1, _))), "{hit:?}");

    // The wheel over the rows is reported, with how far the table can go.
    let mut ui = simulator(table(500.0, 0.0));
    let row = ui.find("pod-2")?.bounds();
    ui.point_at(row.center());
    let _ = ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: -40.0, y: 0.0 },
    })]);
    assert_eq!(
        ui.into_messages().collect::<Vec<_>>(),
        [Did::Sideways(Sideways::Wheel { x: -40.0, y: 0.0, max: span.max() })]
    );

    // What the application does with it: a sideways turn moves the
    // table, a plain turn does not, one with Shift does; a drag of the
    // bar moves it by the scale, within its ends.
    let mut drag = None;
    let wheel = |x, y| Sideways::Wheel { x, y, max: 300.0 };
    assert_eq!(wheel(-40.0, 0.0).apply(0.0, false, &mut drag), 40.0);
    assert_eq!(wheel(0.0, -60.0).apply(40.0, false, &mut drag), 40.0, "up and down is the list's");
    assert_eq!(wheel(0.0, -60.0).apply(40.0, true, &mut drag), 100.0);
    assert_eq!(wheel(-900.0, 0.0).apply(40.0, false, &mut drag), 300.0);
    assert_eq!(Sideways::Grab.apply(100.0, false, &mut drag), 100.0);
    assert_eq!(Sideways::Drag { x: 400.0, scale: 2.0, max: 300.0 }.apply(100.0, false, &mut drag), 100.0);
    assert_eq!(Sideways::Drag { x: 430.0, scale: 2.0, max: 300.0 }.apply(100.0, false, &mut drag), 160.0);
    assert_eq!(Sideways::Drag { x: 100.0, scale: 2.0, max: 300.0 }.apply(160.0, false, &mut drag), 0.0);
    assert_eq!(Sideways::Drop.apply(0.0, false, &mut drag), 0.0);
    assert!(drag.is_none());
    Ok(())
}

/// The wheel over the rows scrolls the list up and down, whether or not
/// the table also scrolls sideways, and over the first column as over the
/// others. (The table once kept the wheel to itself when it scrolled
/// sideways, and the list stood still.)
#[test]
fn the_wheel_scrolls_the_rows_of_a_table() -> Result<(), Error> {
    use plancia_ui::table::Sideways;

    #[derive(Debug, Clone, PartialEq)]
    enum Did {
        Scrolled(f32),
        Sideways(Sideways),
        Select(usize),
    }
    let columns = [
        Column::new("Name", ColumnWidth::Fixed(200.0)),
        Column::new("Node", ColumnWidth::Fixed(200.0)),
        Column::new("Zone", ColumnWidth::Fixed(200.0)),
    ];
    let cells = |row: usize| {
        vec![
            Cell::Text(format!("pod-{row}").into()),
            Cell::Text(format!("node-{row}").into()),
            Cell::Text(format!("zone-{row}").into()),
        ]
    };
    let table = |width: f32, hovered: bool| -> Element<'_, Did> {
        let table = Table::new(Theme::dark(), &columns, 200, cells)
            .hovered(hovered)
            .on_select(Did::Select)
            .on_scroll(|offset, _height| Did::Scrolled(offset))
            .on_sideways(Did::Sideways)
            .view();
        iced::widget::container(table).width(width).height(400).into()
    };
    let down = Event::Mouse(mouse::Event::WheelScrolled { delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 } });
    // 800 px: the columns fit. 400 px: the table scrolls sideways too.
    for (width, sideways) in [(800.0, false), (400.0, true)] {
        // With and without the scrollbars that show under the pointer.
        for hovered in [false, true] {
            for over in ["pod-2", "node-2"] {
                let case = format!("{width} px wide, hovered {hovered}, the wheel over {over}");
                let mut ui = simulator(table(width, hovered));
                let target = ui.find(over)?.bounds();
                ui.point_at(target.center());
                let _ = ui.simulate([down.clone()]);
                let did: Vec<Did> = ui.into_messages().collect();
                let scrolled = did.iter().find_map(|did| match did {
                    Did::Scrolled(offset) => Some(*offset),
                    _ => None,
                });
                assert!(scrolled.is_some_and(|offset| offset > 0.0), "{case}: the list moves down, got {did:?}");
                let reported = did.iter().any(|did| matches!(did, Did::Sideways(Sideways::Wheel { .. })));
                assert_eq!(reported, sideways, "{case}: the wheel is reported only where the table scrolls sideways");
            }
        }
    }
    Ok(())
}

/// The rows of a tree: a press on a chevron opens or closes that row and
/// does not select it; a press anywhere else on the row selects it.
#[test]
fn a_tree_row_reports_its_chevron_apart_from_the_row() -> Result<(), Error> {
    use plancia_ui::table::{TREE_INDENT, TreeCell};
    #[derive(Debug, Clone, PartialEq)]
    enum Said {
        Toggle(usize),
        Select(usize),
    }
    let columns = [Column::new("Name", ColumnWidth::Fill(1)), Column::new("Status", ColumnWidth::Fixed(160.0))];
    fn rows<'a>(row: usize) -> Vec<Cell<'a>> {
        let (depth, toggle, label, badge) = match row {
            0 => (0, Some(true), "web", Some("1 OOM")),
            1 => (1, Some(false), "web-7d9f", None),
            _ => (1, None, "Nothing related", None),
        };
        vec![
            Cell::Tree(TreeCell {
                flag: None,
                depth,
                toggle,
                icon: Some(plancia_ui::Icon::Deployment),
                kind: "Deployment".into(),
                label: label.into(),
                badge: badge.map(Into::into),
                status: (row == 1).then(|| (Status::Error, "CrashLoopBackOff".into())),
                note: row == 2,
                aside: None,
            }),
            Cell::Empty,
        ]
    }
    let table = || -> Element<'_, Said> {
        Table::new(Theme::dark(), &columns, 3, rows).on_toggle(Said::Toggle).on_select(Said::Select).view()
    };
    let mut ui = simulator(table());
    // Everything a row has to say beside its name is there.
    for text in ["web", "1 OOM", "web-7d9f", "CrashLoopBackOff", "Nothing related"] {
        ui.find(text)?;
    }
    ui.click("web-7d9f")?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Said::Select(1)]);

    // The chevron of the second row sits one level in, in the middle of
    // its 32 px row under the 28 px header and its line.
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    let mut ui = simulator(table());
    ui.point_at(iced::Point::new(12.0 + TREE_INDENT + 8.0, 29.0 + 32.0 + 16.0));
    let _ = ui.simulate([press.clone(), release.clone()]);
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Said::Toggle(1)]);
    // A leaf keeps the chevron's room, and a press there is on the row.
    let mut ui = simulator(table());
    ui.point_at(iced::Point::new(12.0 + TREE_INDENT + 8.0, 29.0 + 64.0 + 16.0));
    let _ = ui.simulate([press, release]);
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Said::Select(2)]);
    Ok(())
}

/// The honeycomb alone, 260 pixels wide at the corner of the window, so a
/// cell is where its grid says.
fn comb_alone<'a>(
    comb: &'a plancia_ui::honeycomb::Comb,
    state: plancia_ui::honeycomb::State,
    focused: bool,
) -> Element<'a, plancia_ui::honeycomb::Event> {
    let cells = plancia_ui::honeycomb::honeycomb(Theme::dark(), comb, state, focused, focused, |event| event);
    iced::widget::container(cells).width(260).into()
}

#[test]
fn the_honeycomb_reports_the_pointer_and_the_keyboard() {
    use iced::keyboard::key::Named;
    use plancia_ui::honeycomb::{Comb, Event as CombEvent, State};
    let comb = Comb::new(gallery::comb_cells());
    let grid = comb.grid(260.0);
    assert_eq!((grid.columns, grid.rows()), (11, 4));

    // A press opens the cell under the pointer, and the pointer over a
    // cell is reported.
    let moved = |position: iced::Point| [Event::Mouse(mouse::Event::CursorMoved { position })];
    let mut ui = simulator(comb_alone(&comb, State::default(), false));
    ui.point_at(grid.centre(11));
    let _ = ui.simulate(iced_test::simulator::click());
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [CombEvent::Press(11), CombEvent::Hover(Some(11))]);
    // Once it is known nothing is said while the pointer stays on the
    // cell; leaving the comb is reported.
    let hovered = State { hovered: Some(11), current: None };
    let mut ui = simulator(comb_alone(&comb, hovered, false));
    ui.point_at(grid.centre(11));
    let _ = ui.simulate(moved(grid.centre(11)));
    ui.point_at(iced::Point::new(600.0, 400.0));
    let _ = ui.simulate(moved(iced::Point::new(600.0, 400.0)));
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [CombEvent::Hover(None)]);

    // Without keyboard focus the keys are not the comb's.
    let mut ui = simulator(comb_alone(&comb, State::default(), false));
    let _ = ui.tap_key(Named::ArrowRight);
    assert_eq!(ui.into_messages().count(), 0);
    // With it, the first key lands on the first cell, the arrows move by
    // one cell or one row, and Enter opens the cell the keyboard is on.
    let key = |state: State, named: Named| {
        let mut ui = simulator(comb_alone(&comb, state, true));
        let _ = ui.tap_key(named);
        ui.into_messages().collect::<Vec<_>>()
    };
    let on = |current: usize| State { hovered: None, current: Some(current) };
    assert_eq!(key(State::default(), Named::ArrowDown), [CombEvent::Move(0)]);
    assert_eq!(key(on(0), Named::ArrowRight), [CombEvent::Move(1)]);
    assert_eq!(key(on(1), Named::ArrowDown), [CombEvent::Move(12)]);
    assert_eq!(key(on(12), Named::ArrowUp), [CombEvent::Move(1)]);
    assert_eq!(key(on(12), Named::End), [CombEvent::Move(40)]);
    assert_eq!(key(on(12), Named::Enter), [CombEvent::Open(12)]);
    assert_eq!(key(State::default(), Named::Enter), [], "Enter on nothing opens nothing");
}

#[test]
fn the_honeycomb_shows_its_legend_and_draws_in_both_themes() -> Result<(), Error> {
    for kind in [ThemeKind::Dark, ThemeKind::Light] {
        let mut gallery = Gallery { kind, ..Gallery::default() };
        gallery.update(Message::Comb(plancia_ui::honeycomb::Event::Hover(Some(11))));
        gallery.update(Message::Comb(plancia_ui::honeycomb::Event::Move(12)));
        let mut ui = simulator(gallery.view());
        for text in ["41 in 3 namespaces", "36", "1 OOM"] {
            ui.find(text).unwrap_or_else(|_| panic!("the legend should show {text}"));
        }
        let name = format!("honeycomb-{}", if kind == ThemeKind::Dark { "dark" } else { "light" });
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
        for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stale.file_name().to_string_lossy().starts_with(&format!("{name}-")) {
                let _ = std::fs::remove_file(stale.path());
            }
        }
        let snapshot = ui.snapshot(&gallery.theme().iced_theme())?;
        assert!(snapshot.matches_image(dir.join(name))?);
    }
    Ok(())
}

/// The resource tree page of the gallery: every kind of line a tree has.
#[test]
fn the_resource_tree_shows_every_kind_of_line() -> Result<(), Error> {
    use gallery::{TREE, TREE_NODE_NOTE};
    let mut gallery = Gallery::default();
    gallery.update(Message::SelectNav(gallery::NAV.iter().position(|page| *page == "Resource tree").unwrap()));
    let labels =
        |gallery: &Gallery| -> Vec<&str> { gallery.tree_lines().iter().map(|index| TREE[*index].label).collect() };
    // Open rows and a closed one, lines two and three levels down, the
    // note under the node, both marks of a line that leads back, and a
    // row with nothing under it.
    assert_eq!(
        labels(&gallery),
        [
            "settings",
            "web-7d4b9c-x2x9p",
            "main",
            "settings",
            "node-1",
            TREE_NODE_NOTE,
            "coredns-5c6f8d-m4k2z",
            "web-7d4b9c-x2x9p",
            "web-7d4b9c-k8s2m",
            "flags",
            "unused",
            "Nothing related",
        ]
    );
    {
        let mut ui = simulator(gallery.view());
        // The note has the width of the table: it shows whole, not cut
        // to the name column.
        for text in [TREE_NODE_NOTE, "back to start", "already shown above", "Nothing related", "1 OOM", "kube-system"]
        {
            ui.find(text)?;
        }
    }
    // A line that leads back has no chevron: asking to open it does nothing.
    let before = labels(&gallery);
    for position in [3, 7] {
        gallery.update(Message::TreeToggle(position));
        assert_eq!(labels(&gallery), before);
    }
    // It is selected like any line; a note is not.
    gallery.update(Message::TreeSelect(3));
    assert_eq!(gallery.tree_selected, Some(3));
    gallery.update(Message::TreeSelect(5));
    assert_eq!(gallery.tree_selected, Some(3));
    // The closed row opens, and the open one closes with all under it.
    gallery.update(Message::TreeToggle(9));
    assert!(labels(&gallery).contains(&"api-66f5d8-q7w1e"));
    gallery.update(Message::TreeToggle(0));
    assert_eq!(labels(&gallery), ["settings", "flags", "api-66f5d8-q7w1e", "unused", "Nothing related"]);
    Ok(())
}

/// A row of a tree without an icon leaves no empty room for one: its name
/// starts right after the chevron. And the lines of a links group open
/// what they name.
#[test]
fn a_top_level_tree_row_gives_the_icons_room_to_the_name() -> Result<(), Error> {
    use plancia_ui::table::{TreeCell, tree_width};
    let with = TreeCell { icon: Some(plancia_ui::Icon::Pod), label: "web".into(), ..TreeCell::default() };
    let without = TreeCell { icon: None, ..with.clone() };
    assert_eq!(tree_width(&with) - tree_width(&without), plancia_ui::space::ICON_MD + plancia_ui::space::NAV_GAP);
    // The remark of a line that leads back takes its room after the name.
    let aside = TreeCell { aside: Some(("back to start".into(), "why".into())), ..without.clone() };
    assert!(tree_width(&aside) > tree_width(&without));

    let links = || -> Element<'_, &'static str> {
        plancia_ui::detail::links(
            Theme::dark(),
            "Owners",
            [plancia_ui::detail::Link {
                icon: Some(plancia_ui::Icon::Deployment),
                kind: "Deployment".into(),
                name: "web".into(),
                place: Some("shop".into()),
                on_press: Some("open web"),
            }],
            320.0,
        )
    };
    let mut ui = simulator(links());
    for text in ["Owners", "web", "shop"] {
        ui.find(text)?;
    }
    ui.click("web")?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), ["open web"]);
    Ok(())
}

/// The Editor page of the gallery: a warning, an error and the list of
/// hints, open under the line of the caret.
#[test]
fn the_editor_page_shows_a_warning_an_error_and_the_open_list() -> Result<(), Error> {
    use plancia_ui::editor::{Event, Key, Severity};
    let nav = gallery::NAV.iter().position(|page| *page == "Editor").unwrap();
    let mut gallery = Gallery { nav, ..Gallery::default() };
    let severities: Vec<(usize, Severity)> =
        gallery.editor.problems().iter().map(|problem| (problem.line, problem.severity)).collect();
    assert_eq!(severities, [(14, Severity::Error), (5, Severity::Warning)], "the error first");
    assert_eq!(
        gallery.editor.hints(),
        Some((vec!["lifecycle", "livenessProbe", "imagePullPolicy", "terminationMessagePolicy"], 0))
    );
    let mut ui = simulator(gallery.view());
    // The strip says the error, and how many problems there are.
    ui.find("Error on line 15: mapping values are not allowed in this context")?;
    ui.find("1 error, 1 warning")?;
    ui.find("Ln 12, Col 13")?;
    // The metadata block is folded: its first line says how much it
    // hides, and the numbers go on with the text's own.
    ui.find("\u{2026} 1 line")?;
    assert_eq!(gallery.editor.folded(), [2]);
    assert!(ui.find("4").is_err(), "the hidden line has no number");
    // The list is under the caret's line: its first row sits just below
    // line 12, and starts where the word does.
    let number = ui.find("12")?.bounds();
    let row = ui.find("lifecycle")?.bounds();
    assert!(row.y > number.y + number.height && row.y < number.y + 2.5 * 18.0, "{row:?} under {number:?}");
    let typed = ui.find("Lifecycle")?.bounds();
    assert!(typed.x > row.x, "the type is at the right of the row");
    ui.find(
        "Actions that the management system should take in response to container lifecycle events. Cannot be updated.",
    )?;
    drop(ui);
    // A field with no description has neither the line nor the area:
    // nothing is said under the list while it is in hand.
    for _ in 0..2 {
        gallery.update(Message::Editor(Event::Key(Key::Backspace)));
    }
    let labels = gallery.editor.hints().map(|(labels, _)| labels.join(" ")).unwrap_or_default();
    assert_eq!(labels, "imagePullPolicy lifecycle livenessProbe stdin terminationMessagePolicy");
    // "lifecycle" stays in hand while the list grows: two rows down.
    for _ in 0..2 {
        gallery.update(Message::Editor(Event::Key(Key::Down)));
    }
    assert_eq!(gallery.editor.hints().map(|(labels, row)| labels[row]), Some("stdin"));
    let mut ui = simulator(gallery.view());
    for said in ["Actions that the management system", "Indicate how the termination message should be populated."] {
        assert!(ui.find(said).is_err());
    }
    assert!(
        ui.find(
            "Periodic probe of container liveness. Container will be restarted if the probe fails. Cannot be updated."
        )
        .is_err()
    );
    drop(ui);
    gallery.update(Message::Editor(Event::Key(Key::Up)));
    let mut ui = simulator(gallery.view());
    ui.find(
        "Periodic probe of container liveness. Container will be restarted if the probe fails. Cannot be updated.",
    )?;
    Ok(())
}

/// The find bar on the Editor page, in both themes: the matches, the
/// count, and the replace row. The pictures land in `target/snapshots/`.
#[test]
fn the_editor_page_finds_and_replaces() -> Result<(), Error> {
    use plancia_ui::editor::{Event, FindEvent, Key};
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    let nav = gallery::NAV.iter().position(|page| *page == "Editor").unwrap();
    for kind in [ThemeKind::Dark, ThemeKind::Light] {
        let mut gallery = Gallery { kind, nav, ..Gallery::default() };
        gallery.update(Message::Editor(Event::Key(Key::Find(true))));
        gallery.update(Message::Editor(Event::Find(FindEvent::Query("coredns".into()))));
        assert_eq!(gallery.editor_effect, plancia_ui::editor::Effect::None);
        {
            let mut ui = simulator(gallery.view());
            // One of the four is in the folded block: it counts.
            ui.find("4 results")?;
            for shown in ["Aa", "Replace", "Replace all"] {
                ui.find(shown)?;
            }
        }
        gallery.update(Message::Editor(Event::Find(FindEvent::Next)));
        let mut ui = simulator(gallery.view());
        // After the last match the first, in the folded block, which opens.
        ui.find("1 of 4")?;
        assert_eq!(gallery.editor.folded(), Vec::<usize>::new());
        let snapshot = ui.snapshot(&gallery.theme().iced_theme())?;
        let file = format!("gallery-{kind:?}-find-bar").to_lowercase();
        for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                let _ = std::fs::remove_file(stale.path());
            }
        }
        assert!(snapshot.matches_image(dir.join(&file))?);
        drop(ui);
        // Replace all, and nothing is left to find.
        gallery.update(Message::Editor(Event::Find(FindEvent::Replacement("dns".into()))));
        gallery.update(Message::Editor(Event::Find(FindEvent::ReplaceAll)));
        assert!(!gallery.editor.text().contains("coredns") && gallery.editor.text().contains("name: dns"));
        let mut ui = simulator(gallery.view());
        ui.find("Replaced 4")?;
    }
    Ok(())
}

/// A line with marks (a level in its colour, a highlight on its ground)
/// and a ground of its own draws, reads as the same texts and is picked
/// by the same bytes as a plain one: marks only change how it looks.
#[test]
fn marks_and_grounds_change_how_a_line_looks_not_what_it_is() -> Result<(), Error> {
    use plancia_ui::ColorToken as T;
    use plancia_ui::log::{self, Line, Mark, Pick, PickKind};
    use plancia_ui::space::{CODE_LINE_HEIGHT, SPACE_2, SPACE_3};
    let marked = |at: usize| {
        let text = ["ERROR request failed path=/pay", "plain line", "caf\u{e9} ERROR"][at];
        let marks = vec![
            Mark { range: 0..5, color: Some(T::DangerText), ground: None },
            // Over the first, past the end and inside a character: all are cut to fit.
            Mark { range: 3..14, color: None, ground: Some(T::WarningSoft) },
            Mark { range: 4..400, color: Some(T::SyntaxKey), ground: Some(T::InfoSoft) },
        ];
        Line {
            clock: Some("10:00:00".into()),
            source: None,
            text: text.into(),
            marks: if at == 1 { Vec::new() } else { marks },
            ground: (at == 0).then_some(T::DangerSoft),
        }
    };
    let view = || {
        log::log_view(
            Theme::dark(),
            3,
            marked,
            40,
            false,
            0.0,
            iced::widget::Id::new("log"),
            |_| Pick { line: usize::MAX, offset: 0, kind: PickKind::Press },
            Some(log::Selecting {
                range: Box::new(|at| (at == 0).then_some(12..20)),
                dragging: false,
                on_pick: Box::new(|pick| pick),
                on_release: Pick { line: usize::MAX, offset: 1, kind: PickKind::Press },
                sideways: 0.0,
                reach: None,
                scrolling: (0, 0),
                on_scrolling: Box::new(|_| Pick { line: usize::MAX, offset: 2, kind: PickKind::Press }),
                on_context: None,
            }),
        )
    };
    let mut ui = simulator(view());
    // The texts are whole, whatever the marks cut them into.
    for text in ["ERROR request failed path=/pay", "plain line", "caf\u{e9} ERROR"] {
        assert!(ui.find(text).is_ok(), "{text}");
    }
    // It draws: the ground of the line, the grounds of the marks, the selection over them.
    ui.snapshot(&Theme::dark().iced_theme())?;
    // A press says the same byte as in a line without marks: the 22nd
    // character of the first line, after 12 px, each 7.2 px wide.
    ui.point_at(iced::Point::new(SPACE_3 + 7.2 * 22.0 + 1.0, SPACE_2 + CODE_LINE_HEIGHT / 2.0));
    let _ = ui.simulate([
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
    let picks: Vec<Pick> = ui.into_messages().filter(|pick| pick.line != usize::MAX).collect();
    assert_eq!(picks, [Pick { line: 0, offset: 22, kind: PickKind::Press }]);
    Ok(())
}
