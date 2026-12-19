//! Headless tests of the foundation widgets: focus ring, tooltips.

#[path = "../examples/foundation.rs"]
mod foundation;

use std::borrow::Cow;
use std::path::PathBuf;

use foundation::{Foundation, Message, REGIONS};
use iced::{Element, Event, Point, Settings, Size, mouse};
use iced_test::{Error, Simulator};
use plancia_ui::{Theme, ThemeKind, font, tip};

fn simulator<'a, M: 'a>(element: impl Into<Element<'a, M>>) -> Simulator<'a, M> {
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    Simulator::with_size(settings, Size::new(1000.0, 640.0), element)
}

fn snapshots() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots")
}

/// The picture of what the simulator draws, as a hash, and as an image in
/// `target/snapshots/` for a human to look at.
fn picture<M>(ui: &mut Simulator<'_, M>, theme: &Theme, name: &str) -> Result<String, Error> {
    let dir = snapshots();
    let snapshot = ui.snapshot(&theme.iced_theme())?;
    for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if stale.file_name().to_string_lossy().starts_with(&format!("{name}-")) {
            let _ = std::fs::remove_file(stale.path());
        }
    }
    assert!(snapshot.matches_image(dir.join(name))?);
    assert!(snapshot.matches_hash(dir.join(name))?);
    let hash = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .find(|e| {
            let file = e.file_name().to_string_lossy().to_string();
            file.starts_with(&format!("{name}-")) && file.ends_with(".sha256")
        })
        .expect("the hash file");
    Ok(std::fs::read_to_string(hash.path())?)
}

/// The ring is drawn for keyboard focus and not after a pointer press: the
/// same view is drawn three ways and the pictures are compared.
#[test]
fn the_focus_ring_shows_on_keyboard_focus_only() -> Result<(), Error> {
    let mut state = Foundation::default();
    let unfocused = picture(&mut simulator(state.regions()), state.theme(), "focus-none")?;

    // A click focuses the region, and draws nothing new.
    let mut ui = simulator(state.regions());
    ui.click("Item 1")?;
    let messages: Vec<Message> = ui.into_messages().collect();
    assert_eq!(messages, [Message::Press(0, 0)]);
    for message in messages {
        state.update(message);
    }
    assert!(state.focus.is_current(REGIONS[0]) && !state.focus.shows_ring(REGIONS[0]));
    let clicked = picture(&mut simulator(state.regions()), state.theme(), "focus-pointer")?;
    assert_eq!(clicked, unfocused, "a pointer press leaves no ring");

    // An arrow key moves inside the region and brings the ring.
    state.update(Message::Move(1));
    assert_eq!(state.items[0], 1);
    let with_keys = picture(&mut simulator(state.regions()), state.theme(), "focus-keyboard")?;
    assert_ne!(with_keys, clicked, "keyboard focus draws the ring");

    // Tab moves the ring to the next region.
    state.update(Message::Tab(false));
    assert!(state.focus.shows_ring(REGIONS[1]) && !state.focus.shows_ring(REGIONS[0]));
    let tabbed = picture(&mut simulator(state.regions()), state.theme(), "focus-next-region")?;
    assert_ne!(tabbed, with_keys);

    // The ring takes no room: nothing moves when it appears.
    let fresh = Foundation::default();
    let mut plain = simulator(fresh.regions());
    let at_rest = plain.find("Item 2")?.bounds();
    let mut ringed = simulator(state.regions());
    assert_eq!(ringed.find("Item 2")?.bounds(), at_rest);
    Ok(())
}

/// A tooltip waits before it shows: right after the pointer arrives the
/// picture is unchanged, and after the delay it is not.
#[test]
fn a_tooltip_shows_after_its_delay() -> Result<(), Error> {
    assert_eq!(tip::DELAY.as_millis(), 500);
    let theme = Theme::dark();
    let view = || -> Element<'_, ()> {
        iced::widget::container(tip::tip(theme, iced::widget::text("target"), "A tooltip names its target"))
            .padding(40)
            .into()
    };
    let mut ui = simulator(view());
    let target = ui.find("target")?.bounds().center();
    assert!(ui.find("A tooltip names its target").is_err(), "nothing shows before the pointer comes");
    let before = picture(&mut ui, theme, "tip-before")?;

    let hover = |ui: &mut Simulator<'_, ()>, at: Point| {
        ui.point_at(at);
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: at })]);
    };
    hover(&mut ui, target);
    let just_arrived = picture(&mut ui, theme, "tip-waiting")?;
    assert_eq!(just_arrived, before, "the tooltip waits");

    std::thread::sleep(tip::DELAY + std::time::Duration::from_millis(150));
    hover(&mut ui, target);
    let shown = picture(&mut ui, theme, "tip-shown")?;
    assert_ne!(shown, before, "after the delay the tooltip is drawn");

    // It goes away when the pointer leaves.
    hover(&mut ui, Point::new(900.0, 600.0));
    let left = picture(&mut ui, theme, "tip-left")?;
    assert_eq!(left, before);
    Ok(())
}

#[test]
fn the_page_renders_in_both_themes() -> Result<(), Error> {
    for kind in [ThemeKind::Dark, ThemeKind::Light] {
        let mut state = Foundation { kind, ..Foundation::default() };
        state.update(Message::Tab(false));
        state.update(Message::Move(1));
        let name = format!("foundation-{kind:?}").to_lowercase();
        picture(&mut simulator(state.view()), state.theme(), &name)?;
    }
    Ok(())
}
