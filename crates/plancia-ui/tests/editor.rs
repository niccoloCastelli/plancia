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
    // Plain typing and the arrows are the text field's own.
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
