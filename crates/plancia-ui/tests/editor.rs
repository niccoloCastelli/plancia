//! The keys of the YAML editor, pressed on a real text field in iced's
//! simulator: no window, no GPU.

use std::borrow::Cow;

use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{self, Location, Modifiers};
use iced::widget::text_editor::{Action, Edit};
use iced::{Element, Event, Point, Settings, Size};
use iced_test::Simulator;
use plancia_ui::editor::{self, Editor, Hint, Hints, Key, Problem};
use plancia_ui::{Theme, font};

const YAML: &str = "kind: Pod\nmetadata:\n  name: web\n";

fn press(key: keyboard::Key, modifiers: Modifiers, text: Option<&str>) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(Code::KeyZ),
        location: Location::Standard,
        modifiers,
        text: text.map(Into::into),
        repeat: false,
    })
}

/// What the editor reports for these keys, pressed after a click in its
/// text.
fn pressed(editor: &Editor, keys: impl IntoIterator<Item = Event>) -> Vec<editor::Event> {
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    let view: Element<'_, editor::Event> = editor::view(Theme::dark(), editor, |event| event);
    let mut ui = Simulator::with_size(settings, Size::new(600.0, 400.0), view);
    ui.click(Point::new(200.0, 20.0)).expect("a place in the text");
    let _ = ui.simulate(keys);
    ui.into_messages().collect()
}

fn keys_of(events: &[editor::Event]) -> Vec<Key> {
    events.iter().filter_map(|event| if let editor::Event::Key(key) = event { Some(*key) } else { None }).collect()
}

#[test]
fn the_keys_of_the_editor_reach_it() {
    let editor = Editor::new(YAML);
    let named = |key: Named, modifiers: Modifiers| press(keyboard::Key::Named(key), modifiers, None);
    let letter = |c: &str, modifiers: Modifiers| press(keyboard::Key::Character(c.into()), modifiers, Some(c));
    let none = Modifiers::empty();
    let events = pressed(
        &editor,
        [
            named(Named::Tab, none),
            named(Named::Tab, Modifiers::SHIFT),
            named(Named::Enter, none),
            named(Named::Backspace, none),
            letter("z", Modifiers::CTRL),
            letter("z", Modifiers::CTRL | Modifiers::SHIFT),
            letter("y", Modifiers::CTRL),
            press(keyboard::Key::Named(Named::Space), Modifiers::CTRL, Some(" ")),
            named(Named::F8, none),
            named(Named::F8, Modifiers::SHIFT),
            named(Named::PageDown, none),
            named(Named::PageUp, Modifiers::SHIFT),
        ],
    );
    assert_eq!(
        keys_of(&events),
        [
            Key::Tab,
            Key::Untab,
            Key::Enter,
            Key::Backspace,
            Key::Undo,
            Key::Redo,
            Key::Redo,
            Key::Hints,
            Key::Problem(true),
            Key::Problem(false),
            Key::PageDown(false),
            Key::PageUp(true),
        ]
    );
    // Find, replace and save. Replace is Ctrl+H, but Cmd+Option+F on
    // macOS, where Cmd+H hides the application: one of the two opens
    // it, the other does nothing.
    let events = pressed(
        &editor,
        [
            letter("f", Modifiers::CTRL),
            letter("h", Modifiers::CTRL),
            letter("f", Modifiers::CTRL | Modifiers::ALT),
            letter("s", Modifiers::CTRL),
            named(Named::F3, none),
            // Cmd+G and Shift+Cmd+G are the next and the previous match
            // on macOS only.
            letter("g", Modifiers::CTRL),
        ],
    );
    let mut expected = vec![Key::Find(false), Key::Find(true), Key::Save, Key::Match(true)];
    expected.extend(editor::mac_keys().then_some(Key::Match(true)));
    assert_eq!(keys_of(&events), expected);

    let events = pressed(&editor, [letter("a", none), named(Named::ArrowDown, none), named(Named::Escape, none)]);
    assert_eq!(keys_of(&events), []);
    assert!(events.iter().any(|event| matches!(event, editor::Event::Action(Action::Edit(Edit::Insert('a'))))));
    assert!(events.iter().any(|event| matches!(event, editor::Event::Action(Action::Move(_)))));
}

/// Always has two words to offer.
#[derive(Debug)]
struct Words;

impl editor::Assist for Words {
    fn check(&self, _: &str) -> Vec<Problem> {
        Vec::new()
    }

    fn hints(&self, _: &str, _: usize, _: usize) -> Hints {
        let hint = |label: &str| Hint {
            label: label.to_string(),
            detail: "string".to_string(),
            doc: "What it means.".to_string(),
            insert: format!("{label}: "),
        };
        Hints { from: 0, items: vec![hint("image"), hint("name")], eager: false }
    }

    fn caption(&self) -> Option<String> {
        Some("Fields of Pod, v1".to_string())
    }
}

#[test]
fn an_open_list_of_hints_takes_the_arrows_enter_tab_and_escape() {
    let mut editor = Editor::with_assist(YAML, Words);
    editor.update(editor::Event::Key(Key::Hints));
    assert_eq!(editor.hints(), Some((vec!["image", "name"], 0)));
    let named = |key: Named| press(keyboard::Key::Named(key), Modifiers::empty(), None);
    let events = pressed(
        &editor,
        [named(Named::ArrowDown), named(Named::ArrowUp), named(Named::Enter), named(Named::Tab), named(Named::Escape)],
    );
    assert_eq!(keys_of(&events), [Key::Down, Key::Up, Key::Accept, Key::Accept, Key::Close]);
}

#[test]
fn the_editor_shows_its_lines_hints_and_strip() {
    let mut editor = Editor::with_assist(YAML, Words);
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    let shows = |editor: &Editor, texts: &[&str]| {
        let view: Element<'_, editor::Event> = editor::view(Theme::light(), editor, |event| event);
        let mut ui = Simulator::with_size(settings.clone(), Size::new(600.0, 400.0), view);
        for text in texts {
            assert!(ui.find(*text).is_ok(), "the editor should show {text:?}");
        }
    };
    shows(&editor, &["1", "2", "3", "Fields of Pod, v1", "Ln 1, Col 1"]);
    editor.update(editor::Event::Key(Key::Hints));
    shows(&editor, &["image", "name", "string", "What it means."]);
    // A row pressed with the pointer is taken.
    let view: Element<'_, editor::Event> = editor::view(Theme::light(), &editor, |event| event);
    let mut ui = Simulator::with_size(settings.clone(), Size::new(600.0, 400.0), view);
    ui.click("name").expect("the row");
    let picked: Vec<editor::Event> = ui.into_messages().collect();
    assert!(matches!(picked.as_slice(), [editor::Event::Pick(1)]), "{picked:?}");
    editor.update(editor::Event::Pick(1));
    assert!(editor.text().starts_with("name: kind: Pod"));
}

/// With the button down after a press in the text, the pointer at the
/// right edge of the view asks for the text to scroll and says where
/// the selection reaches; the release ends it, wherever the pointer is.
#[test]
fn a_drag_held_at_an_edge_asks_to_scroll() {
    use iced::mouse;
    let long = "key: a value that goes on far past the right edge of the view, and further still\n".repeat(40);
    let mut editor = Editor::new(&long);
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    let told = |editor: &Editor, at: Point, events: Vec<Event>| -> Vec<editor::Event> {
        let view: Element<'_, editor::Event> = editor::view(Theme::dark(), editor, |event| event);
        let mut ui = Simulator::with_size(settings.clone(), Size::new(600.0, 400.0), view);
        ui.point_at(at);
        let _ = ui.simulate(events);
        ui.into_messages().collect()
    };
    let moved = |at: Point| Event::Mouse(mouse::Event::CursorMoved { position: at });
    let released = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    // Without a press in the text a pointer at the edge asks for nothing.
    let edge = Point::new(596.0, 100.0);
    let quiet = told(&editor, edge, vec![moved(edge), released.clone()]);
    assert!(quiet.iter().all(|event| !matches!(event, editor::Event::Edge(_) | editor::Event::Released)), "{quiet:?}");
    // After one, it asks to scroll to the right and says where it is.
    editor.update(editor::Event::Action(iced::widget::text_editor::Action::Click(Point::new(40.0, 10.0))));
    let asked = told(&editor, edge, vec![moved(edge)]);
    assert!(asked.contains(&editor::Event::Edge((1, 0))), "{asked:?}");
    assert!(asked.iter().any(|event| matches!(event, editor::Event::Reach(at) if at.x > 500.0)), "{asked:?}");
    // Past the window's edge, faster, and the place is kept in the view.
    let far = Point::new(700.0, 500.0);
    let asked = told(&editor, far, vec![moved(far)]);
    assert!(asked.iter().any(|event| matches!(event, editor::Event::Edge((x, y)) if *x > 1 && *y > 1)), "{asked:?}");
    assert!(asked.iter().any(|event| matches!(event, editor::Event::Reach(at) if at.x < 600.0 && at.y < 400.0)));
    // In the middle of the text nothing is asked; the release is told.
    let middle = Point::new(300.0, 100.0);
    let inside = told(&editor, middle, vec![moved(middle)]);
    assert!(inside.iter().all(|event| !matches!(event, editor::Event::Reach(_) | editor::Event::Edge(_))));
    assert!(told(&editor, far, vec![released]).contains(&editor::Event::Released));
    // The model: it scrolls on every tick until the release.
    editor.update(editor::Event::Edge((2, 0)));
    assert!(editor.is_scrolling());
    assert_eq!(editor.update(editor::Event::Tick).effect, editor::Effect::Pan(12.0, 0.0));
    editor.update(editor::Event::Released);
    assert!(!editor.is_scrolling());
}
