//! Moving the columns of a list by dragging their headers, and the way
//! back to the columns as the kind comes with them.

use iced::keyboard::{self, key};
use iced::{Event, Point, mouse};
use plancia_ui::table::{ColumnWidth, DRAG_THRESHOLD, Reorder, Resize, Sort};

use super::*;
use crate::browser::{ColumnLayout, RESET_COLUMNS};

fn titles(app: &App, id: TabId) -> Vec<String> {
    list(app, id).columns.iter().map(|column| column.title.clone()).collect()
}

fn act(app: &mut App, id: TabId, action: Action) {
    let _ = app.update(Message::Browse(id, action));
}

/// The middle of the header that says `title`.
fn header(app: &App, title: &str) -> Point {
    simulator(app).find(title).unwrap_or_else(|_| panic!("the header {title}")).bounds().center()
}

fn moved_to(x: f32, y: f32) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position: Point::new(x, y) })
}

fn pressed() -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
}

fn released() -> Event {
    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
}

fn escape() -> Event {
    let key = keyboard::Key::Named(key::Named::Escape);
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::default(),
        text: None,
        repeat: false,
    })
}

/// Press the header at `from`, take the pointer through `path` and do
/// `end`, all in one window, as a person does. Returns what the table
/// said, which is then given to the app.
fn gesture(app: &mut App, from: Point, path: &[f32], end: Vec<Event>) -> Vec<Message> {
    gesture_at(app, from, path, 40.0, end)
}

/// The same, with the pointer `below` the header by that much on its way.
fn gesture_at(app: &mut App, from: Point, path: &[f32], below: f32, end: Vec<Event>) -> Vec<Message> {
    let mut ui = simulator(app);
    ui.point_at(from);
    let _ = ui.simulate([pressed()]);
    for x in path {
        // A drag wanders off the header's strip: it goes on all the same.
        let at = Point::new(*x, from.y + below);
        ui.point_at(at);
        let _ = ui.simulate([moved_to(at.x, at.y)]);
    }
    let _ = ui.simulate(end);
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in &messages {
        let _ = app.update(message.clone());
    }
    messages
}

fn reorders(messages: &[Message]) -> Vec<Reorder> {
    messages
        .iter()
        .filter_map(|message| match message {
            Message::Browse(_, Action::Reorder(event)) => Some(*event),
            _ => None,
        })
        .collect()
}

fn sorts(messages: &[Message]) -> usize {
    messages.iter().filter(|message| matches!(message, Message::SortBy(..))).count()
}

#[test]
fn a_dragged_header_moves_its_column_and_a_press_still_sorts() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    assert_eq!(titles(&app, id), ["Name", "Namespace", "Ready", "Status", "Restarts", "Node", "IP", "Age"]);

    // Status is dragged left, to before Namespace: the table says which
    // gap the pointer is over at every move and then that it was dropped,
    // and the header never sorts.
    let (status, namespace) = (header(&app, "STATUS"), header(&app, "NAMESPACE"));
    let said = gesture(&mut app, status, &[status.x - 30.0, namespace.x - 10.0], vec![released()]);
    let said_reorders = reorders(&said);
    assert_eq!(said_reorders.first(), Some(&Reorder::Over { column: 3, gap: 3 }), "still by its own place");
    assert_eq!(
        said_reorders[said_reorders.len() - 2..],
        [Reorder::Over { column: 3, gap: 1 }, Reorder::Drop],
        "{said_reorders:?}"
    );
    assert_eq!(sorts(&said), 0, "a drag is not a press");
    assert_eq!(titles(&app, id), ["Name", "Status", "Namespace", "Ready", "Restarts", "Node", "IP", "Age"]);
    assert_eq!(list(&app, id).reordering, None);
    assert_eq!(list(&app, id).sort, None);
    // Kept with the widths and the hidden columns, for the settings file.
    let kept = &app.settings.columns["pods"];
    assert_eq!(kept.order, ["Status", "Namespace", "Ready", "Restarts", "Node", "IP", "Age"]);
    assert!(kept.hidden.is_empty() && kept.widths.is_empty());
    assert_eq!(ColumnLayout::from_settings(kept).to_settings(), *kept);

    // A press that barely moves is a press: it sorts, by the column
    // under it, and moves nothing.
    let status = header(&app, "STATUS");
    let said = gesture_at(&mut app, status, &[status.x + DRAG_THRESHOLD - 1.0], 2.0, vec![released()]);
    assert_eq!((reorders(&said), sorts(&said)), (Vec::new(), 1));
    assert_eq!(list(&app, id).sort, Some(Sort { column: 3, descending: false }), "in the view's own numbering");
    assert_eq!(list(&app, id).shown_sort(), Some(Sort { column: 1, descending: false }));
    drive(&mut app, |ui| ui.click("STATUS").map(drop));
    assert_eq!(list(&app, id).shown_sort(), Some(Sort { column: 1, descending: true }));
    assert_eq!(titles(&app, id)[1], "Status");

    // The name is not dragged, and nothing is dropped before it: a
    // column taken past the left edge lands right after the name.
    let name = header(&app, "NAME");
    let said = gesture(&mut app, name, &[name.x + 300.0], vec![released()]);
    assert_eq!(reorders(&said), Vec::new());
    assert_eq!(titles(&app, id)[0], "Name");
    let age = header(&app, "AGE");
    let said = gesture(&mut app, age, &[2.0], vec![released()]);
    assert_eq!(reorders(&said).last(), Some(&Reorder::Drop));
    assert_eq!(titles(&app, id), ["Name", "Age", "Status", "Namespace", "Ready", "Restarts", "Node", "IP"]);

    // Escape gives the drag up: nothing moves, the release that follows
    // neither drops nor sorts, and the line is gone.
    let (age, ready) = (header(&app, "AGE"), header(&app, "READY"));
    let before = list(&app, id).sort;
    let mut ui = simulator(&app);
    ui.point_at(age);
    let _ = ui.simulate([pressed(), moved_to(ready.x + 30.0, ready.y)]);
    let midway: Vec<Message> = ui.into_messages().collect();
    assert_eq!(reorders(&midway), [Reorder::Over { column: 1, gap: 5 }]);
    for message in midway {
        let _ = app.update(message);
    }
    assert_eq!(list(&app, id).reordering, Some((1, 5)), "the line shows where it would go");
    let said = gesture(&mut app, age, &[ready.x + 30.0], vec![escape(), moved_to(ready.x, ready.y), released()]);
    assert_eq!(reorders(&said).last(), Some(&Reorder::Cancel));
    assert!(!reorders(&said).contains(&Reorder::Drop));
    assert_eq!(sorts(&said), 0);
    assert_eq!(list(&app, id).reordering, None);
    assert_eq!(list(&app, id).sort, before);
    assert_eq!(titles(&app, id), ["Name", "Age", "Status", "Namespace", "Ready", "Restarts", "Node", "IP"]);

    // Dropped in a gap beside itself, a column stays.
    act(&mut app, id, Action::Reorder(Reorder::Over { column: 2, gap: 3 }));
    act(&mut app, id, Action::Reorder(Reorder::Drop));
    assert_eq!(titles(&app, id)[2], "Status");
    // A drop that no drag came before does nothing.
    act(&mut app, id, Action::Reorder(Reorder::Drop));
    assert_eq!(titles(&app, id)[2], "Status");
}

#[test]
fn hidden_columns_keep_their_place_and_reset_brings_the_columns_back() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let chooser = |app: &App| -> Vec<String> {
        let items = app.tab(id).unwrap().browser.chooser_items();
        items.iter().filter_map(|item| item.label().map(str::to_string)).collect()
    };
    let reset_enabled = |app: &App| app.tab(id).unwrap().browser.chooser_items().last().unwrap().is_enabled();
    assert_eq!(chooser(&app).last().map(String::as_str), Some(RESET_COLUMNS));
    assert!(!reset_enabled(&app), "nothing to reset yet");

    // Ready is hidden; then Age is dropped before Status, which is the
    // gap Ready would stand in too. Age goes right before Status, after
    // the hidden Ready, and Ready comes back where it was.
    act(&mut app, id, Action::ToggleColumn(2));
    assert_eq!(titles(&app, id), ["Name", "Namespace", "Status", "Restarts", "Node", "IP", "Age"]);
    act(&mut app, id, Action::Reorder(Reorder::Over { column: 6, gap: 2 }));
    act(&mut app, id, Action::Reorder(Reorder::Drop));
    assert_eq!(titles(&app, id), ["Name", "Namespace", "Age", "Status", "Restarts", "Node", "IP"]);
    act(&mut app, id, Action::ToggleColumn(2));
    assert_eq!(titles(&app, id), ["Name", "Namespace", "Ready", "Age", "Status", "Restarts", "Node", "IP"]);
    // The chooser lists the columns in the order they show.
    assert_eq!(chooser(&app)[..4], ["Name", "Namespace", "Ready", "Age"]);
    assert!(reset_enabled(&app));

    // To the very end: the gap after the last column.
    act(&mut app, id, Action::Reorder(Reorder::Over { column: 1, gap: 8 }));
    act(&mut app, id, Action::Reorder(Reorder::Drop));
    assert_eq!(titles(&app, id), ["Name", "Ready", "Age", "Status", "Restarts", "Node", "IP", "Namespace"]);
    // Dragged back to where the kind has them, there is no order to keep.
    act(&mut app, id, Action::Reorder(Reorder::Over { column: 7, gap: 1 }));
    act(&mut app, id, Action::Reorder(Reorder::Drop));
    act(&mut app, id, Action::Reorder(Reorder::Over { column: 3, gap: 8 }));
    act(&mut app, id, Action::Reorder(Reorder::Drop));
    assert_eq!(titles(&app, id), ["Name", "Namespace", "Ready", "Status", "Restarts", "Node", "IP", "Age"]);
    assert!(!app.settings.columns.contains_key("pods"), "{:?}", app.settings.columns);
    assert!(!reset_enabled(&app));

    // A width, a hidden column and an order, then the reset: the columns
    // are as the kind comes with them, and the settings forget the kind.
    let fill = list(&app, id).columns[5].width;
    act(&mut app, id, Action::Resize(5, Resize::Grab(140.0)));
    act(&mut app, id, Action::Resize(5, Resize::Drag(600.0)));
    act(&mut app, id, Action::Resize(5, Resize::Drag(660.0)));
    act(&mut app, id, Action::Resize(5, Resize::Drop));
    act(&mut app, id, Action::ToggleColumn(6));
    act(&mut app, id, Action::Reorder(Reorder::Over { column: 5, gap: 1 }));
    act(&mut app, id, Action::Reorder(Reorder::Drop));
    assert_eq!(titles(&app, id), ["Name", "Node", "Namespace", "Ready", "Status", "Restarts", "Age"]);
    assert_eq!(list(&app, id).columns[1].width, ColumnWidth::Fixed(200.0), "the width goes with its column");
    let kept = &app.settings.columns["pods"];
    assert_eq!((kept.hidden.len(), kept.widths.len(), kept.order.len()), (1, 1, 7));

    // From the chooser, by its last row.
    act(&mut app, id, Action::Chooser(true));
    drive(&mut app, |ui| ui.click(RESET_COLUMNS).map(drop));
    assert_eq!(titles(&app, id), ["Name", "Namespace", "Ready", "Status", "Restarts", "Node", "IP", "Age"]);
    assert_eq!(list(&app, id).columns[5].width, fill);
    assert!(!app.settings.columns.contains_key("pods"));
    assert!(!reset_enabled(&app));
    // By the keyboard too: End goes to the row, Enter runs it.
    act(&mut app, id, Action::ToggleColumn(6));
    let press = |app: &mut App, named| {
        let key = keyboard::Key::Named(named);
        let _ = app.update(Message::Shell(crate::shell::Msg::Key(key, keyboard::Modifiers::default(), false)));
    };
    press(&mut app, key::Named::End);
    press(&mut app, key::Named::Enter);
    assert_eq!(titles(&app, id).len(), 8);
    assert!(app.tab(id).unwrap().browser.chooser.is_some(), "the chooser stays open");
}

/// The window as the runtime keeps it: what the widgets remember goes
/// from one view to the next, and the app hears what each event made the
/// widgets say before the next view is built. (A [`Simulator`] is one
/// view only.)
struct Window {
    cache: iced_test::runtime::user_interface::Cache,
    renderer: iced::Renderer,
}

impl Window {
    fn new(app: &App) -> Self {
        use iced_test::core::renderer::Headless;
        // The fonts are loaded once for all windows, by the first.
        drop(simulator(app));
        let renderer =
            iced_test::futures::futures::executor::block_on(iced::Renderer::new(font::UI, iced::Pixels(16.0), None))
                .expect("a renderer without a window");
        Self { cache: Default::default(), renderer }
    }

    /// One event with the pointer at `at`, then the app's updates.
    fn event(&mut self, app: &mut App, at: Point, event: Event) -> Vec<Message> {
        use iced_test::runtime::UserInterface;
        let mut messages = Vec::new();
        let cache = std::mem::take(&mut self.cache);
        let mut ui = UserInterface::build(app.view(), Size::new(1200.0, 800.0), cache, &mut self.renderer);
        let _ = ui.update(
            &[event],
            mouse::Cursor::Available(at),
            &mut self.renderer,
            &mut iced_test::core::clipboard::Null,
            &mut messages,
        );
        self.cache = ui.into_cache();
        for message in &messages {
            let _ = app.update(message.clone());
        }
        messages
    }
}

/// The header keeps hold of its drag while the view is built again after
/// every move, with the line that marks the gap coming and going.
#[test]
fn a_drag_goes_on_from_one_view_to_the_next() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Workloads));
    pump_live(&runtime, &mut app, id);
    let mut window = Window::new(&app);
    let (restarts, ready) = (header(&app, "RESTARTS"), header(&app, "READY"));

    let mut said = window.event(&mut app, restarts, pressed());
    for x in [restarts.x - 3.0, restarts.x - 20.0, restarts.x - 60.0, ready.x - 4.0] {
        let at = Point::new(x, restarts.y + 200.0);
        said.extend(window.event(&mut app, at, moved_to(at.x, at.y)));
    }
    assert_eq!(list(&app, id).reordering, Some((4, 2)), "{:?}", reorders(&said));
    let at = Point::new(ready.x - 4.0, restarts.y + 200.0);
    said.extend(window.event(&mut app, at, released()));
    assert_eq!(reorders(&said).len(), 4, "the first 3 px are not a drag: {:?}", reorders(&said));
    assert_eq!(reorders(&said).last(), Some(&Reorder::Drop));
    assert_eq!(sorts(&said), 0);
    assert_eq!(titles(&app, id), ["Name", "Namespace", "Restarts", "Ready", "Status", "Node", "IP", "Age"]);
    assert_eq!(list(&app, id).reordering, None);

    // Escape in the middle: the release that follows is nobody's.
    let (node, ready) = (header(&app, "NODE"), header(&app, "READY"));
    let mut said = window.event(&mut app, node, pressed());
    said.extend(window.event(&mut app, ready, moved_to(ready.x, ready.y)));
    assert!(list(&app, id).reordering.is_some());
    said.extend(window.event(&mut app, ready, escape()));
    assert_eq!(list(&app, id).reordering, None);
    said.extend(window.event(&mut app, node, moved_to(node.x, node.y)));
    said.extend(window.event(&mut app, node, released()));
    assert_eq!(reorders(&said).last(), Some(&Reorder::Cancel));
    assert_eq!(sorts(&said), 0, "letting go over the header it was pressed on does not sort");
    assert_eq!(titles(&app, id), ["Name", "Namespace", "Restarts", "Ready", "Status", "Node", "IP", "Age"]);

    // A press and a release on a header, each in its own view, sort.
    let said = [window.event(&mut app, node, pressed()), window.event(&mut app, node, released())].concat();
    assert_eq!((reorders(&said), sorts(&said)), (Vec::new(), 1));
    assert_eq!(list(&app, id).shown_sort(), Some(Sort { column: 5, descending: false }));
}
