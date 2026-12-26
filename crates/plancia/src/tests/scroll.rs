//! A scrolled table stays where it is while the page around it changes.
//!
//! iced keeps a scrollable's position in the widget tree, by the place of
//! the scrollable in it: a view that puts the table somewhere else in the
//! tree (inside a new layer, after a new line) starts it at the top again.
//! The simulator of the other tests builds the tree anew for every view
//! and cannot see that, so these tests keep the tree from one view to the
//! next, as the application's runtime does.

use iced::advanced::widget::operation::{Operation, Scrollable};
use iced::advanced::widget::{self, Id};
use iced::mouse::{self, Cursor, ScrollDelta};
use iced::{Event, Point, Rectangle, Vector};
use iced_test::core::clipboard;
use iced_test::core::renderer::Headless;
use iced_test::renderer::Renderer;
use iced_test::runtime::UserInterface;
use iced_test::runtime::user_interface::Cache;

use super::*;
use crate::app::table_id;

/// A window that lives across views: the widget tree is kept between
/// them, and the messages of each are applied to the app.
struct Screen {
    cache: Option<Cache>,
    renderer: Renderer,
    cursor: Cursor,
}

/// Where the scrollable with this id stands: how far its content is moved.
struct Find {
    id: Id,
    found: Option<f32>,
}

impl Operation for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        _bounds: Rectangle,
        _content: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&self.id) {
            self.found = Some(translation.y);
        }
    }
}

impl Screen {
    fn new() -> Self {
        for bytes in font::files() {
            let mut fonts = iced_test::renderer::graphics::text::font_system().write().expect("the fonts");
            fonts.load_font(Cow::Borrowed(bytes));
        }
        Self { cache: Some(Cache::default()), renderer: Self::renderer(), cursor: Cursor::Unavailable }
    }

    fn renderer() -> Renderer {
        iced::futures::executor::block_on(<Renderer as Headless>::new(font::UI, iced::Pixels(16.0), None))
            .expect("a headless renderer")
    }

    /// Show the app's view, give it these events, apply what they produce
    /// and say where the table then stands.
    fn frame(&mut self, app: &mut App, events: &[Event]) -> f32 {
        let size = Size::new(1200.0, 800.0);
        let mut messages = Vec::new();
        let (cache, at) = {
            let mut ui = UserInterface::build(app.view(), size, self.cache.take().unwrap(), &mut self.renderer);
            let _ = ui.update(events, self.cursor, &mut self.renderer, &mut clipboard::Null, &mut messages);
            let mut find = Find { id: table_id(), found: None };
            ui.operate(&self.renderer, &mut widget::operation::black_box(&mut find));
            (ui.into_cache(), find.found.expect("the table on screen"))
        };
        self.cache = Some(cache);
        for message in messages {
            let _ = app.update(message);
        }
        at
    }

    /// Put the pointer on the rows and turn the wheel down this many lines.
    fn wheel(&mut self, app: &mut App, lines: f32) -> f32 {
        self.cursor = Cursor::Available(Point::new(500.0, 500.0));
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: Point::new(500.0, 500.0) });
        self.frame(app, &[moved]);
        let delta = ScrollDelta::Lines { x: 0.0, y: -lines };
        self.frame(app, &[Event::Mouse(mouse::Event::WheelScrolled { delta })]);
        self.frame(app, &[])
    }
}

fn act(app: &mut App, id: TabId, action: Action) {
    let _ = app.update(Message::Browse(id, action));
}

/// The pods of a cluster with enough of them to scroll, scrolled down.
fn scrolled(runtime: &Runtime, server: &FakeApiServer) -> (App, TabId, Screen, f32) {
    let (mut app, id) = connected(runtime, server);
    open_kind(runtime, &mut app, id, Section::Workloads, "pods");
    let mut screen = Screen::new();
    assert_eq!(screen.frame(&mut app, &[]), 0.0, "a list opens at its top");
    let at = screen.wheel(&mut app, 20.0);
    assert!(at > 300.0, "the wheel scrolls the rows: {at}");
    assert_eq!(list(&app, id).offset, at, "the app knows where the table is");
    (app, id, screen, at)
}

#[test]
fn a_scrolled_table_stays_put_when_a_row_is_selected_and_the_list_changes() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(Behaviour::default().with_pods(200)));
    let (mut app, id, mut screen, at) = scrolled(&runtime, &server);

    // Select a row in view: the side panel opens beside the list.
    let position = (at / plancia_ui::space::ROW_HEIGHT) as usize + 3;
    let _ = app.update(Message::SelectRow(id, position));
    assert!(app.tab(id).unwrap().browser.panel_open);
    assert_eq!(screen.frame(&mut app, &[]), at, "selecting a row leaves the table where it was");

    // The list changes under it: a pod is new, another is gone.
    server.apply("pods", sample_pod(900));
    pump(&runtime, &mut app, id, "the new pod", |app| list(app, id).total() + list(app, id).waiting() > 200);
    assert_eq!(screen.frame(&mut app, &[]), at, "an update leaves the table where it was");
    assert_eq!(list(&app, id).offset, at);

    // The panel closes again.
    let _ = app.update(Message::CloseDetail(id));
    assert_eq!(screen.frame(&mut app, &[]), at, "closing the panel leaves the table where it was");
}

#[test]
fn a_scrolled_table_stays_put_under_menus_bars_and_notices() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(Behaviour::default().with_pods(200)));
    let (mut app, id, mut screen, at) = scrolled(&runtime, &server);
    let position = (at / plancia_ui::space::ROW_HEIGHT) as usize + 3;

    // The menus that hang over the list.
    act(&mut app, id, Action::Chooser(true));
    assert_eq!(screen.frame(&mut app, &[]), at, "the column chooser");
    act(&mut app, id, Action::Chooser(false));
    assert_eq!(screen.frame(&mut app, &[]), at, "the column chooser closed");
    act(&mut app, id, Action::Context(position));
    assert_eq!(screen.frame(&mut app, &[]), at, "a row's menu");
    act(&mut app, id, Action::CloseContext);
    assert_eq!(screen.frame(&mut app, &[]), at, "a row's menu closed");

    // New rows wait while the pointer is on the list: a line says so.
    act(&mut app, id, Action::TableHover(true));
    assert_eq!(screen.frame(&mut app, &[]), at, "the pointer on the table");
    // (A pod that sorts above what shows: one below would simply join.)
    let mut early = sample_pod(900);
    early["metadata"]["name"] = json!("a-first");
    early["metadata"]["namespace"] = json!("a");
    server.apply("pods", early);
    pump(&runtime, &mut app, id, "the new pod", |app| list(app, id).waiting() > 0);
    shows(&app, &["1 new"]);
    assert_eq!(screen.frame(&mut app, &[]), at, "the line that says rows are waiting");
    act(&mut app, id, Action::TableHover(false));
    assert_eq!(screen.frame(&mut app, &[]), at, "the pointer off the table");

    // Several rows selected: a bar above the table counts them.
    let _ = app.update(Message::SelectRow(id, position));
    act(&mut app, id, Action::Modifiers(iced::keyboard::Modifiers::SHIFT));
    let _ = app.update(Message::SelectRow(id, position + 2));
    act(&mut app, id, Action::Modifiers(iced::keyboard::Modifiers::default()));
    shows(&app, &["3 pods selected"]);
    assert_eq!(screen.frame(&mut app, &[]), at, "the bar of a selection of several");
    act(&mut app, id, Action::ClearSelection);
    assert_eq!(screen.frame(&mut app, &[]), at, "the bar gone");
}
