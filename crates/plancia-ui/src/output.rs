//! The output of a command: what a program wrote, as text that can be
//! selected and copied.
//!
//! - [`Output`] keeps the text, what is selected in it and its context
//!   menu; the application passes it every [`Event`] and does what the
//!   [`Effect`] says.
//! - [`view`] draws it: the text in the monospace face, wrapped, in a
//!   view that scrolls down. The pointer selects (a double click takes a
//!   word, a triple click a line); with the keyboard in the text, Ctrl+C
//!   copies what is selected and Ctrl+A selects all (Cmd on macOS). A
//!   press of the right button opens a menu with Copy and Select all.
//!
//! A terminal and a log have a view of their own; this one is for text
//! that is only read: the record of a run, what a command said.

use iced::widget::text::Wrapping;
use iced::widget::{container, scrollable, text_editor};
use iced::{Element, Length, Padding, Point};

use crate::font;
use crate::icon::Icon;
use crate::menu::{self, MenuItem, MenuKey, MenuOutcome};
use crate::space::*;
use crate::style;
use crate::theme::Theme;
use crate::typography::*;

/// The keys that copy the selected text of an output or a log, as a menu
/// shows them.
pub fn copy_keys() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd+C" } else { "Ctrl+C" }
}

/// The keys that select all of it.
pub fn select_keys() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd+A" } else { "Ctrl+A" }
}

/// A row of the context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Put the selected text on the clipboard.
    Copy,
    SelectAll,
}

/// The rows of the context menu of a text that is only read: Copy, which
/// needs a selection, and Select all, which needs text.
pub fn menu_items(selected: bool, any: bool) -> Vec<MenuItem<Command>> {
    let row = |label: &str, command: Command, enabled: bool| match enabled {
        true => MenuItem::action(label, command),
        false => MenuItem::disabled(label),
    };
    vec![
        row("Copy", Command::Copy, selected).with_icon(Some(Icon::Copy)).with_shortcut(Some(copy_keys())),
        row("Select all", Command::SelectAll, any)
            .with_icon(Icon::by_name("text-select"))
            .with_shortcut(Some(select_keys())),
    ]
}

/// The context menu while it is open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Menu {
    /// Where it opened, counted from the corner of the view.
    pub at: Point,
    /// The row the keyboard is on.
    pub highlighted: Option<usize>,
}

/// What the user does in an output.
#[derive(Debug, Clone)]
pub enum Event {
    /// The pointer or a key in the text: a selection, a copy, the wheel.
    Text(text_editor::Action),
    /// The right button was pressed at this point of the view.
    Menu(Point),
    CloseMenu,
    /// A key while the menu is open.
    MenuKey(MenuKey),
    /// A row of the menu was chosen.
    Run(Command),
}

/// What the application has to do after an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    /// Put this text on the clipboard.
    Copy(String),
    /// Scroll the view down by this many pixels: the wheel turned over
    /// the text.
    Scroll(f32),
}

/// The text a command wrote, with what is selected in it.
#[derive(Debug, Default)]
pub struct Output {
    text: String,
    content: text_editor::Content,
    pub menu: Option<Menu>,
}

impl Output {
    pub fn new(text: &str) -> Self {
        let mut output = Self::default();
        output.set(text);
        output
    }

    /// Show this text. The same text again changes nothing; another
    /// text starts with nothing selected and no menu.
    pub fn set(&mut self, text: &str) {
        if text != self.text {
            self.text = text.to_string();
            self.content = text_editor::Content::with_text(text);
            self.menu = None;
        }
    }

    pub fn clear(&mut self) {
        self.set("");
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The selected text, if any is.
    pub fn selection(&self) -> Option<String> {
        self.content.selection().filter(|selected| !selected.is_empty())
    }

    /// The rows of its menu, as they stand now.
    pub fn items(&self) -> Vec<MenuItem<Command>> {
        menu_items(self.selection().is_some(), !self.is_empty())
    }

    pub fn update(&mut self, event: Event) -> Effect {
        match event {
            Event::Text(action) => {
                if let Some(pixels) = crate::code::scroll_delta(&action) {
                    return Effect::Scroll(pixels);
                }
                // While the menu is open the keys are the menu's: an
                // arrow must not move the caret and lose the selection.
                if self.menu.is_some() {
                    return Effect::None;
                }
                crate::detail::apply_read_only(&mut self.content, action);
                Effect::None
            }
            Event::Menu(at) => {
                self.menu = Some(Menu { at, highlighted: None });
                Effect::None
            }
            Event::CloseMenu => {
                self.menu = None;
                Effect::None
            }
            Event::MenuKey(key) => {
                let Some(mut highlighted) = self.menu.map(|menu| menu.highlighted) else { return Effect::None };
                let outcome = menu::handle_key(&mut highlighted, &self.items(), key);
                if let Some(menu) = &mut self.menu {
                    menu.highlighted = highlighted;
                }
                match outcome {
                    MenuOutcome::Moved => Effect::None,
                    MenuOutcome::Close => {
                        self.menu = None;
                        Effect::None
                    }
                    MenuOutcome::Run(command) => self.update(Event::Run(command)),
                }
            }
            Event::Run(command) => {
                self.menu = None;
                match command {
                    Command::Copy => self.selection().map_or(Effect::None, Effect::Copy),
                    Command::SelectAll => {
                        self.content.perform(text_editor::Action::SelectAll);
                        Effect::None
                    }
                }
            }
        }
    }
}

/// The widget id of the text of an output on screen, for tests.
pub const TEXT_ID: &str = "output-text";

/// The output in a view that fills its room and scrolls down; `id` names
/// the view, to scroll it when an [`Effect::Scroll`] says so. With
/// `follow` the view stays at the end of the text as it grows.
pub fn view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    output: &'a Output,
    id: impl Into<iced::widget::Id>,
    follow: bool,
    on_event: impl Fn(Event) -> M + Clone + 'a,
) -> Element<'a, M> {
    let on_text = on_event.clone();
    let text = text_editor(&output.content)
        .id(TEXT_ID)
        .font(font::MONO)
        .size(MONO)
        .padding(0)
        .height(Length::Shrink)
        .wrapping(Wrapping::WordOrGlyph)
        .on_action(move |action| on_text(Event::Text(action)))
        .style(style::selectable(theme));
    let mut lines = scrollable(container(text).width(Length::Fill).padding(Padding::from([SPACE_2, SPACE_3])))
        .id(id)
        .direction(crate::scroll::vertical())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::scroll(theme));
    if follow {
        lines = lines.anchor_bottom();
    }
    let on_menu = on_event.clone();
    let body = menu::context(lines, move |at| on_menu(Event::Menu(at)));
    match output.menu {
        Some(Menu { at, highlighted }) => {
            let run = on_event.clone();
            let items = output.items().into_iter().map(|item| item.with_message(|command| run(Event::Run(command))));
            menu::over(theme, body, at, highlighted, items.collect(), on_event(Event::CloseMenu))
        }
        None => body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(output: &Output) -> Vec<bool> {
        output.items().iter().map(MenuItem::is_enabled).collect()
    }

    #[test]
    fn text_is_selected_and_copied_from_the_menu() {
        let mut output = Output::new("one\ntwo\nthree");
        assert_eq!(output.text(), "one\ntwo\nthree");
        // Nothing selected: Copy is off and copies nothing.
        assert_eq!(enabled(&output), [false, true]);
        assert_eq!(output.update(Event::Run(Command::Copy)), Effect::None);

        // The right button opens the menu where it was pressed.
        output.update(Event::Menu(Point::new(30.0, 12.0)));
        assert_eq!(output.menu, Some(Menu { at: Point::new(30.0, 12.0), highlighted: None }));
        // Select all, by the keyboard: Copy cannot be run, so Down goes
        // to Select all; Enter runs it and closes the menu.
        output.update(Event::MenuKey(MenuKey::Down));
        assert_eq!(output.menu.and_then(|menu| menu.highlighted), Some(1));
        assert_eq!(output.update(Event::MenuKey(MenuKey::Enter)), Effect::None);
        assert_eq!(output.menu, None);
        assert_eq!(output.selection().as_deref(), Some("one\ntwo\nthree"));

        // Copy gives the selection, lines and all.
        assert_eq!(enabled(&output), [true, true]);
        output.update(Event::Menu(Point::ORIGIN));
        assert_eq!(output.update(Event::Run(Command::Copy)), Effect::Copy("one\ntwo\nthree".into()));
        assert_eq!(output.menu, None);
        // Escape closes the menu and runs nothing.
        output.update(Event::Menu(Point::ORIGIN));
        assert_eq!(output.update(Event::MenuKey(MenuKey::Escape)), Effect::None);
        assert_eq!(output.menu, None);
    }

    #[test]
    fn the_text_cannot_be_changed_and_the_wheel_scrolls_the_view() {
        let mut output = Output::new("kept");
        let typed = text_editor::Action::Edit(text_editor::Edit::Insert('x'));
        assert_eq!(output.update(Event::Text(typed)), Effect::None);
        assert_eq!(output.text(), "kept");
        assert_eq!(output.content.text().trim_end(), "kept");
        let wheel = text_editor::Action::Scroll { lines: 3 };
        assert_eq!(output.update(Event::Text(wheel)), Effect::Scroll(3.0 * CODE_LINE_HEIGHT));
    }

    #[test]
    fn the_same_text_keeps_the_selection_and_another_starts_over() {
        let mut output = Output::new("first line");
        output.update(Event::Run(Command::SelectAll));
        output.update(Event::Menu(Point::ORIGIN));
        output.set("first line");
        assert!(output.selection().is_some() && output.menu.is_some());
        output.set("first line\nsecond line");
        assert!(output.selection().is_none() && output.menu.is_none());
        // Without text there is nothing to select.
        output.clear();
        assert!(output.is_empty());
        assert_eq!(enabled(&output), [false, false]);
    }
}
