//! A code editor for YAML: the face of the [code view](crate::code) with
//! text that can be changed.
//!
//! It indents by itself (Enter, Tab, Shift+Tab, Backspace), undoes and
//! redoes, marks the lines that have a problem, and offers the words that
//! fit where the caret is. What is a problem and which words fit is not
//! decided here: the application gives the editor an [`Assist`].
//!
//! The application keeps an [`Editor`], hands every [`Event`] of [`view`]
//! to [`Editor::update`] and runs the task of [`Editor::task`] for what
//! comes back.

use std::fmt;
use std::sync::Arc;

use iced::advanced::widget::{Operation, operate, operation};
use iced::keyboard::key::Named;
use iced::keyboard::{self};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::text_editor::{Action, Binding, Content, Cursor, Edit, KeyPress, Motion, Position};
use iced::widget::{
    Id, Space, Stack, button, column, container, mouse_area, pin, responsive, row, scrollable, text, text_editor,
};
use iced::{Alignment, Element, Length, Padding, Pixels, Rectangle, Task, Vector, border};

use iced::advanced::text::highlighter;

use crate::code::{EDITOR_ID, YamlColors, YamlHighlighter};
use crate::space::*;
use crate::status::Status;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style, widget};

/// One step of indentation, in spaces. YAML takes no tab characters.
pub const INDENT: usize = 2;
/// The advance of one character of the monospace font, in pixels.
const CHAR: f32 = MONO * 0.6;
/// Lines built above and below the visible ones in the gutter.
const OVERSCAN: usize = 8;
/// How many steps back the history goes, and how much text it may hold.
const HISTORY: usize = 200;
const HISTORY_BYTES: usize = 8 << 20;
/// The rows of the list of hints, its width, and the lines of the
/// description under it.
pub const HINT_ROWS: usize = 8;
const HINT_WIDTH: f32 = 340.0;
const DOC_LINE: f32 = 16.0;
const DOC_LINES: f32 = 4.0;
/// The strip under the text.
const STRIP_HEIGHT: f32 = 24.0;
/// Between a status mark and its words.
const MARK_GAP: f32 = 6.0;
/// The widget id of the scrolling body, for scroll operations.
pub const SCROLL_ID: &str = "code-editor-scroll";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The text cannot be read.
    Error,
    /// The text can be read, but something in it looks wrong.
    Warning,
}

/// Something wrong with a line of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The line, from 0.
    pub line: usize,
    pub severity: Severity,
    pub message: String,
}

/// A word that fits at the caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// The word as listed.
    pub label: String,
    /// What it is, in a word or two: its type.
    pub detail: String,
    /// What it means, in sentences. May be empty.
    pub doc: String,
    /// What taking it writes in place of the word being typed.
    pub insert: String,
}

/// The words that fit at a place of the text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hints {
    /// Where in the line the word being typed starts, in bytes: taking a
    /// hint replaces the text from here to the caret.
    pub from: usize,
    pub items: Vec<Hint>,
    /// Worth showing before anything is typed: a short list of the only
    /// values a field takes.
    pub eager: bool,
}

/// What knows the language of the text: what is wrong with it and which
/// words fit at a place.
pub trait Assist: fmt::Debug {
    /// The problems of the whole text.
    fn check(&self, text: &str) -> Vec<Problem>;

    /// The words that fit at a line and a column (in bytes).
    fn hints(&self, _text: &str, _line: usize, _column: usize) -> Hints {
        Hints::default()
    }

    /// What the hints are for, for the strip under the text.
    fn caption(&self) -> Option<String> {
        None
    }
}

/// A key the editor handles itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Tab,
    Untab,
    Backspace,
    Undo,
    Redo,
    /// Open the list of hints.
    Hints,
    /// Move in the list of hints.
    Up,
    Down,
    /// Take the hint in hand.
    Accept,
    /// Close the list of hints.
    Close,
    /// A page up or down; `true` extends the selection.
    PageUp(bool),
    PageDown(bool),
    /// Go to the next problem, or to the previous one.
    Problem(bool),
}

/// What the view reports.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The caret, the selection, or plain typing.
    Action(Action),
    Key(Key),
    /// The body scrolled: its offsets and the size of what is in view.
    Scrolled {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    /// The wheel turned by this many pixels over the gutter.
    Wheel(f32),
    /// A row of the list of hints was pressed.
    Pick(usize),
}

/// What the application does after an event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    None,
    /// Scroll so that the caret is in view.
    Reveal,
    /// Scroll down by this many pixels.
    Scroll(f32),
}

/// What an event did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    /// The text changed.
    pub edited: bool,
    pub effect: Effect,
}

#[derive(Debug)]
struct Snapshot {
    text: String,
    cursor: Cursor,
}

/// Consecutive edits of one kind are one step of the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    None,
    Typing,
    Deleting,
}

#[derive(Debug)]
struct Popup {
    from: usize,
    items: Vec<Hint>,
    selected: usize,
    /// The first row shown.
    top: usize,
}

/// The text being edited and everything around it.
#[derive(Debug)]
pub struct Editor {
    content: Content,
    /// The text of `content`, kept so that it is made once per change.
    text: String,
    assist: Option<Box<dyn Assist>>,
    problems: Vec<Problem>,
    /// The problem the strip shows.
    shown: usize,
    popup: Option<Popup>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    run: Run,
    run_end: Option<Position>,
    /// The longest line, in characters.
    longest: usize,
    locked: bool,
    /// The scroll offsets and the size in view, as last reported.
    offset: Vector,
    view: Option<(f32, f32)>,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new("")
    }
}

fn spaces(count: usize) -> String {
    " ".repeat(count)
}

fn leading(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// The indentation of the line that Enter starts, given what stands
/// before the caret on the line it leaves.
pub fn indent_after(before: &str) -> usize {
    // Inside the indentation the rest of the line moves down as it is.
    if before.trim().is_empty() {
        return before.len();
    }
    let mut base = leading(before);
    let mut rest = &before[base..];
    // Under "- key: value" the next key lines up with the first.
    while let Some(item) = rest.strip_prefix("- ") {
        let gap = leading(item);
        base += 2 + gap;
        rest = &item[gap..];
    }
    let body = match rest.find(" #") {
        Some(comment) if !rest.starts_with(['"', '\'']) => &rest[..comment],
        _ => rest,
    }
    .trim_end();
    // A block scalar that is an item by itself goes on under its mark.
    if opens_block_scalar(body) && !body.contains(' ') {
        return base;
    }
    if body.ends_with(':') || opens_block_scalar(body) { base + INDENT } else { base }
}

/// Whether a line ends by opening a block scalar: `key: |`, `- >-`.
fn opens_block_scalar(body: &str) -> bool {
    let Some(last) = body.split(' ').next_back() else { return false };
    let mut chars = last.chars();
    matches!(chars.next(), Some('|' | '>'))
        && chars.all(|c| matches!(c, '+' | '-') || c.is_ascii_digit())
        && (body.len() == last.len() || body[..body.len() - last.len()].trim_end().ends_with([':', '-']))
}

/// The start and the end of a selection, in order; `None` when nothing is
/// selected.
fn selection(cursor: Cursor) -> Option<(Position, Position)> {
    let other = cursor.selection?;
    let key = |p: Position| (p.line, p.column);
    match key(other).cmp(&key(cursor.position)) {
        std::cmp::Ordering::Less => Some((other, cursor.position)),
        std::cmp::Ordering::Greater => Some((cursor.position, other)),
        std::cmp::Ordering::Equal => None,
    }
}

impl Editor {
    pub fn new(text: &str) -> Self {
        let mut editor = Self {
            content: Content::with_text(text),
            text: String::new(),
            assist: None,
            problems: Vec::new(),
            shown: 0,
            popup: None,
            undo: Vec::new(),
            redo: Vec::new(),
            run: Run::None,
            run_end: None,
            longest: 0,
            locked: false,
            offset: Vector::ZERO,
            view: None,
        };
        editor.refresh();
        editor
    }

    /// An editor that knows the language of its text.
    pub fn with_assist(text: &str, assist: impl Assist + 'static) -> Self {
        let mut editor = Self::new(text);
        editor.set_assist(Some(Box::new(assist)));
        editor
    }

    /// Change what checks the text and offers words; the text is checked
    /// again at once.
    pub fn set_assist(&mut self, assist: Option<Box<dyn Assist>>) {
        self.assist = assist;
        self.popup = None;
        self.refresh();
    }

    /// The whole text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The content, for code that reads the caret.
    pub fn content(&self) -> &Content {
        &self.content
    }

    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// Whether the text has a problem that keeps it from being read.
    pub fn has_errors(&self) -> bool {
        self.problems.iter().any(|problem| problem.severity == Severity::Error)
    }

    /// The labels of the hints on screen, and which one is in hand.
    pub fn hints(&self) -> Option<(Vec<&str>, usize)> {
        self.popup.as_ref().map(|popup| (popup.items.iter().map(|hint| hint.label.as_str()).collect(), popup.selected))
    }

    /// While locked the text cannot be changed: it is on its way to the
    /// server.
    pub fn lock(&mut self, locked: bool) {
        self.locked = locked;
        if locked {
            self.popup = None;
        }
    }

    /// Put the caret at a line and a column (in bytes), for tests and
    /// for going to a place.
    pub fn move_caret(&mut self, line: usize, column: usize) {
        // A motion first: it drops a selection, which `move_to` keeps.
        self.content.perform(Action::Move(Motion::Left));
        self.content.move_to(Cursor { position: Position { line, column }, selection: None });
        self.run = Run::None;
        self.popup = None;
    }

    fn line(&self, index: usize) -> String {
        self.content.line(index).map(|line| line.text.into_owned()).unwrap_or_default()
    }

    fn lines(&self) -> Vec<String> {
        self.content.lines().map(|line| line.text.into_owned()).collect()
    }

    /// Read the text again after a change: its width and its problems.
    fn refresh(&mut self) {
        self.text = self.content.text();
        self.longest = self.text.lines().map(|line| line.chars().count()).max().unwrap_or(0);
        self.problems = self.assist.as_ref().map(|assist| assist.check(&self.text)).unwrap_or_default();
        // Errors before warnings, each by line: an error is what keeps
        // the text from being sent, wherever it stands. The strip starts
        // over at the first after every change.
        self.problems.sort_by_key(|problem| (problem.severity == Severity::Warning, problem.line));
        self.shown = 0;
    }

    /// Keep the text as it is now, to come back to, unless this edit goes
    /// on with the run of the one before.
    fn record(&mut self, run: Run) {
        let cursor = self.content.cursor();
        let goes_on = run != Run::None
            && run == self.run
            && self.run_end == Some(cursor.position)
            && selection(cursor).is_none()
            && !self.undo.is_empty();
        if !goes_on {
            self.undo.push(Snapshot { text: self.text.clone(), cursor });
            let mut held: usize = self.undo.iter().map(|snapshot| snapshot.text.len()).sum();
            while self.undo.len() > HISTORY || (held > HISTORY_BYTES && self.undo.len() > 1) {
                held -= self.undo.remove(0).text.len();
            }
        }
        self.redo.clear();
        self.run = run;
    }

    fn after_edit(&mut self) {
        self.run_end = Some(self.content.cursor().position);
        self.refresh();
    }

    fn edit(&mut self, run: Run, edit: Edit) {
        self.record(run);
        self.content.perform(Action::Edit(edit));
        self.after_edit();
    }

    fn paste(&mut self, text: String) {
        self.edit(Run::None, Edit::Paste(Arc::new(text)));
    }

    /// Replace the whole text and put the caret back.
    fn replace(&mut self, lines: &[String], cursor: Cursor) {
        self.content = Content::with_text(&lines.join("\n"));
        self.content.move_to(cursor);
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.content = Content::with_text(&snapshot.text);
        self.content.move_to(snapshot.cursor);
        self.run = Run::None;
        self.popup = None;
        self.refresh();
    }

    fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else { return false };
        self.redo.push(Snapshot { text: self.text.clone(), cursor: self.content.cursor() });
        self.restore(snapshot);
        true
    }

    fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else { return false };
        self.undo.push(Snapshot { text: self.text.clone(), cursor: self.content.cursor() });
        self.restore(snapshot);
        true
    }

    fn enter(&mut self) {
        let cursor = self.content.cursor();
        let start = selection(cursor).map_or(cursor.position, |(start, _)| start);
        let line = self.line(start.line);
        let indent = indent_after(line.get(..start.column).unwrap_or(&line));
        self.paste(format!("\n{}", spaces(indent)));
    }

    /// Tab: to the next step, or every selected line one step deeper.
    fn tab(&mut self) {
        let cursor = self.content.cursor();
        if selection(cursor).is_some() {
            return self.shift_lines(true);
        }
        let line = self.line(cursor.position.line);
        let before = line.get(..cursor.position.column).unwrap_or(&line).chars().count();
        self.paste(spaces(INDENT - before % INDENT));
    }

    /// One step of indentation onto or off the lines the selection
    /// touches, or the caret's line.
    fn shift_lines(&mut self, deeper: bool) {
        let cursor = self.content.cursor();
        let (first, last) = match selection(cursor) {
            // A selection that ends at the start of a line leaves it out.
            Some((start, end)) if end.column == 0 && end.line > start.line => (start.line, end.line - 1),
            Some((start, end)) => (start.line, end.line),
            None => (cursor.position.line, cursor.position.line),
        };
        let mut lines = self.lines();
        let mut moved = vec![0isize; lines.len()];
        for index in first..=last.min(lines.len().saturating_sub(1)) {
            let line = &mut lines[index];
            if deeper && !line.trim().is_empty() {
                line.insert_str(0, &spaces(INDENT));
                moved[index] = INDENT as isize;
            } else if !deeper {
                let off = leading(line).min(INDENT);
                line.drain(..off);
                moved[index] = -(off as isize);
            }
        }
        if moved.iter().all(|by| *by == 0) {
            return;
        }
        let shift = |position: Position| Position {
            line: position.line,
            column: (position.column as isize + moved.get(position.line).copied().unwrap_or(0)).max(0) as usize,
        };
        self.record(Run::None);
        self.replace(&lines, Cursor { position: shift(cursor.position), selection: cursor.selection.map(shift) });
        self.after_edit();
    }

    /// Backspace: inside the indentation it takes a whole step off.
    fn backspace(&mut self) {
        let cursor = self.content.cursor();
        let line = self.line(cursor.position.line);
        let column = cursor.position.column;
        let in_indent = selection(cursor).is_none() && column > 0 && column <= leading(&line);
        if !in_indent {
            return self.edit(Run::Deleting, Edit::Backspace);
        }
        self.record(Run::None);
        for _ in 0..(column - 1) % INDENT + 1 {
            self.content.perform(Action::Edit(Edit::Backspace));
        }
        self.after_edit();
    }

    /// Ask for the words that fit at the caret. Unasked, the list opens
    /// only once a word is begun, or when it is short and certain.
    fn suggest(&mut self, asked: bool) {
        let before = self.popup.take();
        let cursor = self.content.cursor();
        let Some(assist) = self.assist.as_ref().filter(|_| !self.locked && selection(cursor).is_none()) else {
            return;
        };
        let Position { line, column } = cursor.position;
        let hints = assist.hints(&self.text, line, column);
        let wanted = asked || before.is_some() || hints.eager || column > hints.from;
        if hints.items.is_empty() || !wanted {
            return;
        }
        // The row in hand stays in hand while it is still listed.
        let held = before.as_ref().and_then(|popup| popup.items.get(popup.selected)).map(|hint| hint.label.as_str());
        let selected = held.and_then(|label| hints.items.iter().position(|hint| hint.label == label)).unwrap_or(0);
        let mut popup = Popup { from: hints.from, items: hints.items, selected, top: 0 };
        popup.keep_in_view();
        self.popup = Some(popup);
    }

    /// Write the hint in hand in place of the word being typed.
    fn accept(&mut self, index: Option<usize>) -> bool {
        let Some(popup) = self.popup.take() else { return false };
        let Some(hint) = popup.items.get(index.unwrap_or(popup.selected)) else { return false };
        let position = self.content.cursor().position;
        self.record(Run::None);
        if popup.from < position.column {
            let from = Position { line: position.line, column: popup.from };
            self.content.move_to(Cursor { position, selection: Some(from) });
        }
        self.content.perform(Action::Edit(Edit::Paste(Arc::new(hint.insert.clone()))));
        self.after_edit();
        // A field that names its values offers them at once.
        self.suggest(false);
        true
    }

    /// Put the caret on the next problem, or the previous one.
    fn go_to_problem(&mut self, forward: bool) -> bool {
        if self.problems.is_empty() {
            return false;
        }
        let line = self.content.cursor().position.line;
        let count = self.problems.len();
        // From the problem the strip shows, to its neighbour in the
        // strip's order; from anywhere else, to that problem itself.
        if self.problems.get(self.shown).is_some_and(|problem| problem.line == line) {
            self.shown = if forward { (self.shown + 1) % count } else { (self.shown + count - 1) % count };
        }
        let target = self.problems[self.shown].line.min(self.content.line_count().saturating_sub(1));
        let column = leading(&self.line(target));
        self.move_caret(target, column);
        true
    }

    /// Move the caret a page up or down, keeping its column where the
    /// line is long enough; `select` extends the selection.
    fn page_move(&mut self, down: bool, select: bool) {
        let cursor = self.content.cursor();
        let last = self.content.line_count().saturating_sub(1);
        let line = if down {
            (cursor.position.line + self.page()).min(last)
        } else {
            cursor.position.line.saturating_sub(self.page())
        };
        let text = self.line(line);
        let mut column = cursor.position.column.min(text.len());
        while !text.is_char_boundary(column) {
            column -= 1;
        }
        let anchor = cursor.selection.unwrap_or(cursor.position);
        self.move_caret(line, column);
        if select {
            self.content.move_to(Cursor { position: Position { line, column }, selection: Some(anchor) });
        }
    }

    fn page(&self) -> usize {
        let height = self.view.map_or(20.0 * CODE_LINE_HEIGHT, |(_, height)| height);
        ((height / CODE_LINE_HEIGHT) as usize).saturating_sub(1).max(1)
    }

    /// Apply an event of the view.
    pub fn update(&mut self, event: Event) -> Outcome {
        let quiet = Outcome { edited: false, effect: Effect::None };
        let moved = Outcome { edited: false, effect: Effect::Reveal };
        let edited = Outcome { edited: true, effect: Effect::Reveal };
        match event {
            Event::Scrolled { x, y, width, height } => {
                self.offset = Vector::new(x, y);
                self.view = Some((width, height));
                quiet
            }
            Event::Wheel(pixels) => Outcome { edited: false, effect: Effect::Scroll(pixels) },
            Event::Action(Action::Scroll { lines }) => {
                Outcome { edited: false, effect: Effect::Scroll(lines as f32 * CODE_LINE_HEIGHT) }
            }
            Event::Action(Action::Edit(edit)) => {
                if self.locked {
                    return quiet;
                }
                let run = match &edit {
                    Edit::Insert(c) if !c.is_whitespace() => Run::Typing,
                    Edit::Backspace | Edit::Delete => Run::Deleting,
                    _ => Run::None,
                };
                let typed = matches!(edit, Edit::Insert(_));
                self.edit(run, edit);
                if typed || self.popup.is_some() {
                    self.suggest(false);
                }
                edited
            }
            Event::Action(action) => {
                let pointer = matches!(action, Action::Click(_) | Action::Drag(_));
                self.content.perform(action);
                self.run = Run::None;
                self.popup = None;
                if pointer { quiet } else { moved }
            }
            Event::Pick(index) => {
                if self.accept(Some(index)) {
                    edited
                } else {
                    quiet
                }
            }
            Event::Key(key) => match key {
                Key::Up | Key::Down => {
                    if let Some(popup) = &mut self.popup {
                        let count = popup.items.len();
                        popup.selected = if key == Key::Down {
                            (popup.selected + 1) % count
                        } else {
                            (popup.selected + count - 1) % count
                        };
                        popup.keep_in_view();
                    }
                    quiet
                }
                Key::Close => {
                    self.popup = None;
                    quiet
                }
                Key::Hints => {
                    self.suggest(true);
                    quiet
                }
                Key::PageUp(select) | Key::PageDown(select) => {
                    self.page_move(matches!(key, Key::PageDown(_)), select);
                    moved
                }
                Key::Problem(forward) => {
                    if self.go_to_problem(forward) {
                        moved
                    } else {
                        quiet
                    }
                }
                _ if self.locked => quiet,
                Key::Accept => {
                    if self.accept(None) {
                        edited
                    } else {
                        quiet
                    }
                }
                Key::Enter => {
                    self.popup = None;
                    self.enter();
                    edited
                }
                Key::Tab => {
                    self.popup = None;
                    self.tab();
                    edited
                }
                Key::Untab => {
                    self.popup = None;
                    self.shift_lines(false);
                    edited
                }
                Key::Backspace => {
                    self.backspace();
                    if self.popup.is_some() {
                        self.suggest(false);
                    }
                    edited
                }
                Key::Undo => {
                    if self.undo() {
                        edited
                    } else {
                        quiet
                    }
                }
                Key::Redo => {
                    if self.redo() {
                        edited
                    } else {
                        quiet
                    }
                }
            },
        }
    }

    /// Where the caret is in the scrolling body, in pixels.
    fn caret(&self) -> Rectangle {
        let Position { line, column } = self.content.cursor().position;
        let text = self.line(line);
        let before = text.get(..column).unwrap_or(&text).chars().count();
        Rectangle {
            x: SPACE_3 + before as f32 * CHAR,
            y: SPACE_2 + line as f32 * CODE_LINE_HEIGHT,
            width: CHAR,
            height: CODE_LINE_HEIGHT,
        }
    }

    /// The task that carries out an [`Effect`].
    pub fn task<M: Send + 'static>(&self, effect: Effect) -> Task<M> {
        match effect {
            Effect::None => Task::none(),
            Effect::Scroll(y) => {
                iced::widget::operation::scroll_by(SCROLL_ID, scrollable::AbsoluteOffset { x: 0.0, y })
            }
            Effect::Reveal => operate(Reveal { target: Id::new(SCROLL_ID), caret: self.caret() }),
        }
    }
}

impl Popup {
    fn keep_in_view(&mut self) {
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + HINT_ROWS {
            self.top = self.selected + 1 - HINT_ROWS;
        }
        self.top = self.top.min(self.items.len().saturating_sub(HINT_ROWS));
    }

    /// What the row in hand means, and how many lines that takes under
    /// the list; `None` when it says nothing.
    fn doc(&self) -> Option<(&str, f32)> {
        let doc = self.items.get(self.selected).map(|hint| hint.doc.as_str()).filter(|doc| !doc.is_empty())?;
        // Lines break between words, so a line holds a little less than
        // its width.
        let room = (HINT_WIDTH - 2.0 * (SPACE_1 + SPACE_2 + BORDER_WIDTH)) * 0.94;
        let lines = (crate::measure::width(doc, UI_SMALL, font::UI) / room).ceil().clamp(1.0, DOC_LINES);
        Some((doc, lines))
    }

    fn height(&self) -> f32 {
        let rows = self.items.len().min(HINT_ROWS) as f32 * MENU_ITEM_HEIGHT;
        let doc = self.doc().map_or(0.0, |(_, lines)| 2.0 * SPACE_1 + BORDER_WIDTH + SPACE_1 + lines * DOC_LINE);
        rows + doc + 2.0 * SPACE_1 + 2.0 * BORDER_WIDTH
    }
}

/// Where a scrollable goes so that a rectangle of its content is in
/// view, given what it shows now. `None` on an axis that need not move.
fn reveal(caret: Rectangle, offset: Vector, view: iced::Size) -> (Option<f32>, Option<f32>) {
    let along = |start: f32, end: f32, offset: f32, room: f32, margin: f32| {
        if start - margin < offset {
            Some((start - margin).max(0.0))
        } else if end + margin > offset + room {
            Some(end + margin - room)
        } else {
            None
        }
    };
    (
        // Sideways a few characters of what follows stay in view, and the
        // start of the line comes back whenever it can.
        if caret.x + caret.width + 4.0 * CHAR <= view.width {
            (offset.x > 0.0).then_some(0.0)
        } else {
            along(caret.x, caret.x + caret.width, offset.x, view.width, 4.0 * CHAR)
        },
        along(caret.y, caret.y + caret.height, offset.y, view.height, CODE_LINE_HEIGHT),
    )
}

/// Scrolls the body of an editor so that the caret is in view.
struct Reveal {
    target: Id,
    caret: Rectangle,
}

impl<T> Operation<T> for Reveal {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        state: &mut dyn operation::Scrollable,
    ) {
        if Some(&self.target) == id {
            let (x, y) = reveal(self.caret, translation, bounds.size());
            if x.is_some() || y.is_some() {
                state.scroll_to(scrollable::AbsoluteOffset { x, y });
            }
        }
    }
}

/// The key bindings of the editor: its own keys first, then the usual
/// ones of a text field.
fn binding(press: KeyPress, hints_open: bool) -> Option<Binding<Key>> {
    if !matches!(press.status, text_editor::Status::Focused { .. }) {
        return None;
    }
    let modifiers = press.modifiers;
    let plain = !modifiers.command() && !modifiers.alt() && !modifiers.control();
    let own = match press.key.as_ref() {
        keyboard::Key::Named(Named::Tab) if plain && hints_open => Some(Key::Accept),
        keyboard::Key::Named(Named::Tab) if plain && modifiers.shift() => Some(Key::Untab),
        keyboard::Key::Named(Named::Tab) if plain => Some(Key::Tab),
        keyboard::Key::Named(Named::Enter) if plain && hints_open => Some(Key::Accept),
        keyboard::Key::Named(Named::Enter) if plain => Some(Key::Enter),
        keyboard::Key::Named(Named::Backspace) if plain => Some(Key::Backspace),
        keyboard::Key::Named(Named::Escape) if hints_open => Some(Key::Close),
        keyboard::Key::Named(Named::ArrowUp) if plain && hints_open && !modifiers.shift() => Some(Key::Up),
        keyboard::Key::Named(Named::ArrowDown) if plain && hints_open && !modifiers.shift() => Some(Key::Down),
        keyboard::Key::Named(Named::PageUp) if plain => Some(Key::PageUp(modifiers.shift())),
        keyboard::Key::Named(Named::PageDown) if plain => Some(Key::PageDown(modifiers.shift())),
        keyboard::Key::Named(Named::Space) if modifiers.control() => Some(Key::Hints),
        keyboard::Key::Named(Named::F8) => Some(Key::Problem(!modifiers.shift())),
        _ => match press.key.to_latin(press.physical_key) {
            Some('z') if modifiers.command() && modifiers.shift() => Some(Key::Redo),
            Some('z') if modifiers.command() => Some(Key::Undo),
            Some('y') if modifiers.command() => Some(Key::Redo),
            _ => None,
        },
    };
    match own {
        Some(key) => Some(Binding::Custom(key)),
        None => Binding::from_key_press(press),
    }
}

/// The lines of the gutter to build for a view `height` pixels tall
/// scrolled down by `offset`.
fn visible(offset: f32, height: f32, lines: usize) -> std::ops::Range<usize> {
    let first = (offset.max(0.0) / CODE_LINE_HEIGHT).floor() as usize;
    let count = (height / CODE_LINE_HEIGHT).ceil() as usize + 1;
    first.saturating_sub(OVERSCAN).min(lines)..(first + count + OVERSCAN).min(lines)
}

fn status_of(severity: Severity) -> Status {
    match severity {
        Severity::Error => Status::Error,
        Severity::Warning => Status::Warning,
    }
}

/// The worst problem of each line that has one, in line order. A line
/// in `typing` is being written: that it is not YAML yet goes without
/// a mark until the caret leaves it (the strip says it all the same).
fn marks(problems: &[Problem], typing: Option<usize>) -> Vec<(usize, Severity)> {
    let mut marks: Vec<(usize, Severity)> = Vec::new();
    let unfinished = |problem: &Problem| {
        problem.severity == Severity::Error && typing.is_some_and(|line| (line..=line + 1).contains(&problem.line))
    };
    let mut problems: Vec<&Problem> = problems.iter().filter(|problem| !unfinished(problem)).collect();
    problems.sort_by_key(|problem| problem.line);
    for problem in problems {
        match marks.last_mut() {
            Some((line, severity)) if *line == problem.line => {
                if problem.severity == Severity::Error {
                    *severity = Severity::Error;
                }
            }
            _ => marks.push((problem.line, problem.severity)),
        }
    }
    marks
}

/// The editor: a gutter with line numbers and problem marks, the text,
/// the list of hints at the caret, and a strip that says what is wrong.
pub fn view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    editor: &'a Editor,
    on_event: impl Fn(Event) -> M + Clone + 'a,
) -> Element<'a, M> {
    let colors = YamlColors { key: theme.color(T::SyntaxKey), comment: theme.color(T::TextMuted) };
    let gutter_width = CODE_NUMBERS_WIDTH + CODE_FOLD_WIDTH;
    let typing = (editor.run != Run::None).then(|| editor.content.cursor().position.line);
    let marks = marks(&editor.problems, typing);
    let send = on_event.clone();
    let body = responsive(move |size| {
        let lines = editor.content.line_count();
        let room = size.width - gutter_width;
        let text_height = (lines as f32 * CODE_LINE_HEIGHT + 2.0 * SPACE_2).max(size.height);
        let text_width = (editor.longest as f32 * CHAR + 2.0 * SPACE_3 + CHAR).max(room);
        let hints_open = editor.popup.is_some();
        let on_action = send.clone();
        let on_key = send.clone();
        let field = text_editor(&editor.content)
            .id(EDITOR_ID)
            .font(font::MONO)
            .size(MONO)
            .line_height(LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)))
            .padding(Padding::from([SPACE_2, SPACE_3]))
            .wrapping(Wrapping::None)
            .height(Length::Fixed(text_height))
            .on_action(move |action| on_action(Event::Action(action)))
            .key_binding(move |press| {
                Some(match binding(press, hints_open)? {
                    Binding::Custom(key) => Binding::Custom(on_key(Event::Key(key))),
                    other => rebind(other)?,
                })
            })
            .style(style::selectable(theme))
            .highlight_with::<YamlHighlighter>(colors, |color, _| highlighter::Format {
                color: Some(*color),
                font: None,
            });

        // Under the text, a band on every line that has a problem.
        let mut layers = Stack::new().push(Space::new().width(text_width).height(text_height));
        for (line, severity) in &marks {
            let token = if *severity == Severity::Error { T::DangerSoft } else { T::WarningSoft };
            let band = container(Space::new())
                .width(Length::Fill)
                .height(CODE_LINE_HEIGHT)
                .style(move |_| container::Style { background: Some(theme.color(token).into()), ..Default::default() });
            layers = layers.push(pin(band).y(SPACE_2 + *line as f32 * CODE_LINE_HEIGHT));
        }
        layers = layers.push(field);
        if let Some(popup) = &editor.popup {
            let position = editor.content.cursor().position;
            let text = editor.line(position.line);
            let before = text.get(..popup.from).unwrap_or(&text).chars().count();
            let line_top = SPACE_2 + position.line as f32 * CODE_LINE_HEIGHT;
            let below = line_top + CODE_LINE_HEIGHT + 2.0;
            let height = popup.height();
            let bottom = editor.offset.y + size.height;
            let y = if below + height > bottom && line_top - height - 2.0 >= editor.offset.y {
                line_top - height - 2.0
            } else {
                below
            };
            let x = (SPACE_3 + before as f32 * CHAR - SPACE_2 - SPACE_1)
                .min(editor.offset.x + room - HINT_WIDTH - SPACE_2)
                .max(editor.offset.x);
            layers = layers.push(pin(hint_list(theme, popup, send.clone())).x(x).y(y));
        }
        let on_scroll = send.clone();
        let code = scrollable(layers)
            .id(SCROLL_ID)
            .direction(crate::scroll::both())
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(move |viewport| {
                let offset = viewport.absolute_offset();
                let bounds = viewport.bounds();
                on_scroll(Event::Scrolled { x: offset.x, y: offset.y, width: bounds.width, height: bounds.height })
            })
            .style(style::scroll(theme));

        // The gutter does not scroll sideways. It is drawn for the lines
        // in view and shifted by what the body has scrolled.
        let offset = editor.offset.y;
        let range = visible(offset, size.height, lines);
        let top = SPACE_2 + range.start as f32 * CODE_LINE_HEIGHT - offset.max(0.0);
        let mut numbers = column![];
        for line in range {
            let number = container(text(line + 1).size(UI_SMALL).font(font::MONO).color(theme.color(T::TextMuted)))
                .width(CODE_NUMBERS_WIDTH)
                .align_right(CODE_NUMBERS_WIDTH);
            let mark: Element<'a, M> = match marks.binary_search_by_key(&line, |(line, _)| *line) {
                Ok(found) => widget::status_dot(theme, status_of(marks[found].1)),
                Err(_) => Space::new().into(),
            };
            numbers = numbers.push(
                row![number, container(mark).center_x(CODE_FOLD_WIDTH)]
                    .height(CODE_LINE_HEIGHT)
                    .align_y(Alignment::Center),
            );
        }
        let on_wheel = send.clone();
        let gutter = mouse_area(
            container(pin(numbers).y(top))
                .width(gutter_width)
                .height(Length::Fill)
                .clip(true)
                .style(style::code_gutter(theme)),
        )
        .on_scroll(move |delta| {
            on_wheel(Event::Wheel(match delta {
                iced::mouse::ScrollDelta::Lines { y, .. } => -y * 3.0 * CODE_LINE_HEIGHT,
                iced::mouse::ScrollDelta::Pixels { y, .. } => -y,
            }))
        });
        row![gutter, code].into()
    });
    container(column![container(body).height(Length::Fill), widget::divider_h(theme), strip(theme, editor, on_event)])
        .padding(BORDER_WIDTH)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::code_frame(theme))
        .into()
}

/// The usual binding of a key, for an editor whose own bindings carry
/// another message type.
fn rebind<M>(binding: Binding<Key>) -> Option<Binding<M>> {
    Some(match binding {
        Binding::Unfocus => Binding::Unfocus,
        Binding::Copy => Binding::Copy,
        Binding::Cut => Binding::Cut,
        Binding::Paste => Binding::Paste,
        Binding::Move(motion) => Binding::Move(motion),
        Binding::Select(motion) => Binding::Select(motion),
        Binding::SelectWord => Binding::SelectWord,
        Binding::SelectLine => Binding::SelectLine,
        Binding::SelectAll => Binding::SelectAll,
        Binding::Insert(c) => Binding::Insert(c),
        Binding::Enter => Binding::Enter,
        Binding::Backspace => Binding::Backspace,
        Binding::Delete => Binding::Delete,
        Binding::Sequence(_) | Binding::Custom(_) => return None,
    })
}

/// The list of hints: the words that fit, and what the one in hand means.
fn hint_list<'a, M: Clone + 'a>(
    theme: &'a Theme,
    popup: &'a Popup,
    on_event: impl Fn(Event) -> M + 'a,
) -> Element<'a, M> {
    let mut rows = column![];
    for (index, hint) in popup.items.iter().enumerate().skip(popup.top).take(HINT_ROWS) {
        let label = text(hint.label.as_str()).size(MONO).font(font::MONO).wrapping(Wrapping::None);
        let detail = text(hint.detail.as_str())
            .size(MONO)
            .font(font::MONO)
            .wrapping(Wrapping::None)
            .color(theme.color(T::TextSecondary));
        rows = rows.push(
            button(
                row![container(label).width(Length::Fill).clip(true), detail]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center)
                    .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(MENU_ITEM_HEIGHT)
            .padding(Padding::from([0.0, SPACE_2]))
            .style(style::picker_row(theme, index == popup.selected))
            .on_press(on_event(Event::Pick(index))),
        );
    }
    let mut list = column![rows];
    // As tall as what it says: a short description leaves no gap.
    if let Some((doc, lines)) = popup.doc() {
        list = list.push(Space::new().height(SPACE_1)).push(widget::divider_h(theme)).push(
            container(
                text(doc)
                    .size(UI_SMALL)
                    .line_height(LineHeight::Absolute(Pixels(DOC_LINE)))
                    .color(theme.color(T::TextSecondary)),
            )
            .padding(Padding { top: SPACE_1, bottom: 0.0, left: SPACE_2, right: SPACE_2 })
            .height(SPACE_1 + lines * DOC_LINE)
            .clip(true),
        );
    }
    container(list).width(HINT_WIDTH).padding(SPACE_1).style(style::popover(theme, RADIUS_MD)).into()
}

/// The strip under the text: the problem in hand, or what the hints are
/// for, and where the caret is.
fn strip<'a, M: Clone + 'a>(
    theme: &'a Theme,
    editor: &'a Editor,
    on_event: impl Fn(Event) -> M + Clone + 'a,
) -> Element<'a, M> {
    let position = editor.content.cursor().position;
    let text_of = editor.line(position.line);
    let column = text_of.get(..position.column).unwrap_or(&text_of).chars().count();
    let place = format!("Ln {}, Col {}", position.line + 1, column + 1);
    let small =
        |content: String, token: T| text(content).size(UI_SMALL).wrapping(Wrapping::None).color(theme.color(token));
    // The strip knows its width, so a sentence too long for it ends in
    // an ellipsis and shows whole in a tooltip.
    let strip = responsive(move |size| {
        let mut strip = row![].spacing(SPACE_2).align_y(Alignment::Center).height(Length::Fill);
        let mut room = size.width - crate::measure::width(&place, UI_SMALL, font::MONO) - SPACE_2;
        match editor.problems.get(editor.shown) {
            Some(problem) => {
                let count = (editor.problems.len() > 1).then(|| tally(&editor.problems));
                if let Some(count) = &count {
                    room -= crate::measure::width(count, UI_SMALL, font::UI) + SPACE_2;
                }
                let (said, cut) =
                    crate::measure::fit(&sentence(problem), UI_SMALL, font::UI, room - STATUS_DOT - MARK_GAP);
                let shown = row![crate::status::mark(theme, status_of(problem.severity)), small(said, T::Text)]
                    .spacing(MARK_GAP)
                    .align_y(Alignment::Center);
                let pressed = mouse_area(container(shown).width(Length::Fill))
                    .interaction(iced::mouse::Interaction::Pointer)
                    .on_press(on_event(Event::Key(Key::Problem(true))));
                strip = strip.push(if cut {
                    let whole = container(text(sentence(problem)).size(UI_SMALL).color(theme.color(T::Text)))
                        .max_width(HINT_WIDTH);
                    crate::tip::tip_at(theme, pressed, whole, iced::widget::tooltip::Position::Top, crate::tip::DELAY)
                } else {
                    pressed.into()
                });
                if let Some(count) = count {
                    strip = strip.push(small(count, T::TextSecondary));
                }
            }
            None => {
                let caption = editor.assist.as_ref().and_then(|assist| assist.caption()).unwrap_or_default();
                let (caption, _) = crate::measure::fit(&caption, UI_SMALL, font::UI, room);
                strip = strip.push(container(small(caption, T::TextMuted)).width(Length::Fill));
            }
        }
        strip.push(small(place.clone(), T::TextMuted).font(font::MONO)).into()
    });
    container(strip)
        .height(STRIP_HEIGHT)
        .width(Length::Fill)
        .padding(Padding::from([0.0, SPACE_3]))
        .style(move |_| container::Style {
            background: Some(theme.color(T::BgSubtle).into()),
            border: border::rounded(border::Radius::default().bottom(RADIUS_MD - BORDER_WIDTH)),
            ..Default::default()
        })
        .into()
}

/// How many problems there are, in words: "1 error, 2 warnings".
fn tally(problems: &[Problem]) -> String {
    let errors = problems.iter().filter(|problem| problem.severity == Severity::Error).count();
    let count = |count: usize, word: &str| match count {
        0 => None,
        1 => Some(format!("1 {word}")),
        more => Some(format!("{more} {word}s")),
    };
    [count(errors, "error"), count(problems.len() - errors, "warning")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

/// A problem as the strip says it, on one line.
fn sentence(problem: &Problem) -> String {
    let word = if problem.severity == Severity::Error { "Error" } else { "Warning" };
    let said = format!("{word} on line {}: {}", problem.line + 1, problem.message);
    said.lines().next().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = "\
apiVersion: v1
kind: Pod
metadata:
  name: web
spec:
  containers:
    - name: web
      image: web:1
";

    fn key(editor: &mut Editor, key: Key) -> Outcome {
        editor.update(Event::Key(key))
    }

    fn type_text(editor: &mut Editor, text: &str) {
        for c in text.chars() {
            editor.update(Event::Action(Action::Edit(Edit::Insert(c))));
        }
    }

    fn select(editor: &mut Editor, from: (usize, usize), to: (usize, usize)) {
        editor.move_caret(from.0, from.1);
        editor.content.move_to(Cursor {
            position: Position { line: to.0, column: to.1 },
            selection: Some(Position { line: from.0, column: from.1 }),
        });
    }

    fn caret(editor: &Editor) -> (usize, usize) {
        let position = editor.content.cursor().position;
        (position.line, position.column)
    }

    #[test]
    fn a_new_line_starts_where_the_text_goes_on() {
        assert_eq!(indent_after("kind: Pod"), 0);
        assert_eq!(indent_after("  name: web"), 2);
        assert_eq!(indent_after("metadata:"), 2, "a key with nothing after it heads a block");
        assert_eq!(indent_after("  labels:   "), 4);
        assert_eq!(indent_after("  labels: # the tags"), 4, "a comment after the colon does not count");
        assert_eq!(indent_after("    - name: web"), 6, "under the first key of an item");
        assert_eq!(indent_after("    - env:"), 8);
        assert_eq!(indent_after("  - - a"), 6);
        assert_eq!(indent_after("  script: |"), 4, "a block scalar");
        assert_eq!(indent_after("  text: >-"), 4);
        assert_eq!(indent_after("  - |"), 4);
        assert_eq!(indent_after("  note: a | b"), 2, "a bar inside a value opens nothing");
        assert_eq!(indent_after("  url: http://x"), 2);
        assert_eq!(indent_after("    "), 4, "inside the indentation the rest of the line keeps its place");
        assert_eq!(indent_after(""), 0);
    }

    #[test]
    fn enter_indents_the_new_line() {
        let mut editor = Editor::new(YAML);
        editor.move_caret(2, 9); // after "metadata:"
        assert!(key(&mut editor, Key::Enter).edited);
        assert_eq!(caret(&editor), (3, 2));
        type_text(&mut editor, "labels:");
        key(&mut editor, Key::Enter);
        assert_eq!(caret(&editor), (4, 4));
        type_text(&mut editor, "app: web");
        assert!(editor.text().contains("metadata:\n  labels:\n    app: web\n  name: web\n"), "{}", editor.text());

        // After an item, the next key lines up with its first key.
        let line = editor.text().lines().position(|line| line == "    - name: web").unwrap();
        editor.move_caret(line, 15);
        key(&mut editor, Key::Enter);
        assert_eq!(caret(&editor), (line + 1, 6));

        // Enter over a selection replaces it.
        let mut editor = Editor::new("a:\n  b: 1\n  c: 2\n");
        select(&mut editor, (1, 6), (2, 6));
        key(&mut editor, Key::Enter);
        assert_eq!(editor.text(), "a:\n  b: 1\n  \n");
    }

    #[test]
    fn tab_and_shift_tab_move_lines_by_one_step() {
        let mut editor = Editor::new(YAML);
        // No selection: the caret goes to the next step.
        editor.move_caret(3, 0);
        key(&mut editor, Key::Tab);
        assert_eq!(editor.line(3), "    name: web");
        assert_eq!(caret(&editor), (3, 2));
        editor.move_caret(3, 3);
        key(&mut editor, Key::Tab);
        assert_eq!(editor.line(3), "     name: web", "from an odd column, one space to the step");
        key(&mut editor, Key::Untab);
        key(&mut editor, Key::Untab);
        key(&mut editor, Key::Untab);
        assert_eq!(editor.line(3), "name: web", "one step at a time, and no further than the edge");
        assert_eq!(caret(&editor), (3, 0));

        // A selection: every line it touches, and the selection stays.
        let mut editor = Editor::new(YAML);
        select(&mut editor, (5, 4), (7, 3));
        key(&mut editor, Key::Tab);
        assert!(editor.text().ends_with("spec:\n    containers:\n      - name: web\n        image: web:1\n"));
        let cursor = editor.content.cursor();
        assert_eq!(cursor.selection, Some(Position { line: 5, column: 6 }));
        assert_eq!(cursor.position, Position { line: 7, column: 5 });
        key(&mut editor, Key::Untab);
        assert_eq!(editor.text(), YAML);
        // A selection that ends at the start of a line leaves that line.
        select(&mut editor, (5, 0), (6, 0));
        key(&mut editor, Key::Tab);
        assert_eq!(editor.line(5), "    containers:");
        assert_eq!(editor.line(6), "    - name: web");
        // One undo takes the whole move back.
        key(&mut editor, Key::Undo);
        assert_eq!(editor.text(), YAML);
    }

    #[test]
    fn backspace_takes_a_step_off_the_indentation() {
        let mut editor = Editor::new("a:\n      b: 1\n");
        editor.move_caret(1, 6);
        key(&mut editor, Key::Backspace);
        assert_eq!(editor.line(1), "    b: 1");
        editor.move_caret(1, 3);
        key(&mut editor, Key::Backspace);
        assert_eq!(editor.line(1), "   b: 1", "from between two steps, back to the step");
        assert_eq!(caret(&editor), (1, 2));
        // In the text it is one character, as ever.
        editor.move_caret(1, 7);
        key(&mut editor, Key::Backspace);
        assert_eq!(editor.line(1), "   b: ");
    }

    #[test]
    fn typing_is_undone_a_word_at_a_time() {
        let mut editor = Editor::new("a: 1\n");
        editor.move_caret(0, 4);
        type_text(&mut editor, "23 45");
        assert_eq!(editor.line(0), "a: 123 45");
        key(&mut editor, Key::Undo);
        assert_eq!(editor.line(0), "a: 123 ");
        key(&mut editor, Key::Undo);
        assert_eq!(editor.line(0), "a: 123");
        key(&mut editor, Key::Undo);
        assert_eq!(editor.line(0), "a: 1");
        assert_eq!(caret(&editor), (0, 4));
        assert!(!key(&mut editor, Key::Undo).edited, "nothing further back");
        key(&mut editor, Key::Redo);
        key(&mut editor, Key::Redo);
        assert_eq!(editor.line(0), "a: 123 ");
        // A new edit drops what could be redone.
        type_text(&mut editor, "x");
        assert!(!key(&mut editor, Key::Redo).edited);
        assert_eq!(editor.line(0), "a: 123 x");
        // While locked nothing changes.
        editor.lock(true);
        type_text(&mut editor, "y");
        key(&mut editor, Key::Enter);
        key(&mut editor, Key::Undo);
        assert_eq!(editor.text(), "a: 123 x\n");
    }

    /// Knows three fields and calls a line that says "bad" a problem.
    #[derive(Debug)]
    struct Fake;

    impl Assist for Fake {
        fn check(&self, text: &str) -> Vec<Problem> {
            text.lines()
                .enumerate()
                .filter(|(_, line)| line.contains("bad") || line.contains("odd"))
                .map(|(line, text)| Problem {
                    line,
                    severity: if text.contains("bad") { Severity::Error } else { Severity::Warning },
                    message: "not good".to_string(),
                })
                .collect()
        }

        fn hints(&self, text: &str, line: usize, column: usize) -> Hints {
            let text = text.lines().nth(line).unwrap_or_default();
            let from = leading(text);
            let word = &text[from..column.max(from)];
            let hint = |label: &str, insert: &str| Hint {
                label: label.to_string(),
                detail: "string".to_string(),
                doc: String::new(),
                insert: insert.to_string(),
            };
            let items =
                [hint("image", "image: "), hint("imagePullPolicy", "imagePullPolicy: "), hint("name", "name: ")]
                    .into_iter()
                    .filter(|hint| hint.label.starts_with(word))
                    .collect();
            Hints { from, items, eager: false }
        }
    }

    #[test]
    fn hints_open_while_typing_and_one_is_taken() {
        let mut editor = Editor::with_assist("spec:\n  \n", Fake);
        editor.move_caret(1, 2);
        assert!(editor.hints().is_none(), "nothing is offered before a word is begun");
        type_text(&mut editor, "im");
        assert_eq!(editor.hints(), Some((vec!["image", "imagePullPolicy"], 0)));
        key(&mut editor, Key::Down);
        assert_eq!(editor.hints().unwrap().1, 1);
        // Typing narrows the list and keeps the row in hand.
        type_text(&mut editor, "a");
        assert_eq!(editor.hints(), Some((vec!["image", "imagePullPolicy"], 1)));
        assert!(key(&mut editor, Key::Accept).edited);
        assert_eq!(editor.line(1), "  imagePullPolicy: ");
        assert_eq!(caret(&editor), (1, 19));
        assert!(editor.hints().is_none());
        // One undo takes the hint back, to what was typed.
        key(&mut editor, Key::Undo);
        assert_eq!(editor.line(1), "  ima");

        // Escape closes the list; Ctrl+Space opens it with nothing typed.
        type_text(&mut editor, "g");
        key(&mut editor, Key::Close);
        assert!(editor.hints().is_none());
        key(&mut editor, Key::Enter);
        key(&mut editor, Key::Hints);
        assert_eq!(editor.hints().map(|(labels, _)| labels.len()), Some(3));
        // A row pressed with the pointer is taken too.
        assert!(editor.update(Event::Pick(2)).edited);
        assert_eq!(editor.line(2), "  name: ");
        // Moving the caret closes the list.
        key(&mut editor, Key::Hints);
        editor.update(Event::Action(Action::Move(Motion::Left)));
        assert!(editor.hints().is_none());
    }

    #[test]
    fn problems_are_found_again_after_every_change_and_can_be_walked() {
        let mut editor = Editor::with_assist("a: 1\nb: odd\nc: 3\nd: bad\n", Fake);
        assert_eq!(editor.problems().len(), 2);
        assert!(editor.has_errors());
        assert_eq!(marks(editor.problems(), None), [(1, Severity::Warning), (3, Severity::Error)]);
        // The line being typed is not marked for being unfinished; a
        // warning on it is.
        assert_eq!(marks(editor.problems(), Some(3)), [(1, Severity::Warning)]);
        assert_eq!(marks(editor.problems(), Some(2)), [(1, Severity::Warning)], "nor the line after it");
        assert_eq!(marks(editor.problems(), Some(1)).len(), 2);
        editor.move_caret(0, 0);
        // The error first, wherever it stands, then the warnings.
        assert_eq!(key(&mut editor, Key::Problem(true)).effect, Effect::Reveal);
        assert_eq!(caret(&editor), (3, 0));
        key(&mut editor, Key::Problem(true));
        assert_eq!(caret(&editor), (1, 0));
        key(&mut editor, Key::Problem(true));
        assert_eq!(caret(&editor), (3, 0), "after the last, the first");
        key(&mut editor, Key::Problem(false));
        assert_eq!(caret(&editor), (1, 0));
        assert_eq!(tally(editor.problems()), "1 error, 1 warning");
        // Mending the line takes its problem away.
        editor.move_caret(3, 6);
        for _ in 0..3 {
            key(&mut editor, Key::Backspace);
        }
        assert_eq!(editor.problems().len(), 1);
        assert!(!editor.has_errors());
    }

    /// Calls a line that says "bad" an error and one that says "odd" a
    /// warning, and says both.
    #[test]
    fn the_strip_says_an_error_before_a_warning() {
        let mut editor = Editor::with_assist("a: odd\nb: 2\nc: bad\nd: odd\n", Fake);
        let shown = |editor: &Editor| sentence(&editor.problems[editor.shown]);
        assert_eq!(shown(&editor), "Error on line 3: not good", "not the warning above it");
        assert_eq!(tally(editor.problems()), "1 error, 2 warnings");
        // F8 walks them in that order, and a change starts over.
        key(&mut editor, Key::Problem(true));
        assert_eq!((caret(&editor), shown(&editor).as_str()), ((2, 0), "Error on line 3: not good"));
        key(&mut editor, Key::Problem(true));
        assert_eq!(shown(&editor), "Warning on line 1: not good");
        key(&mut editor, Key::Problem(true));
        assert_eq!(shown(&editor), "Warning on line 4: not good");
        type_text(&mut editor, "x");
        assert_eq!(shown(&editor), "Error on line 3: not good");
        // With the error mended, the first warning.
        editor.move_caret(2, 6);
        for _ in 0..3 {
            key(&mut editor, Key::Backspace);
        }
        assert_eq!(shown(&editor), "Warning on line 1: not good");
        assert_eq!(tally(editor.problems()), "2 warnings");
        // The list is as tall as what the row in hand says.
        let hint = |doc: &str| Hint { label: "x".into(), detail: String::new(), doc: doc.into(), insert: "x".into() };
        let popup = |doc: &str| Popup { from: 0, items: vec![hint(doc)], selected: 0, top: 0 };
        let bare = popup("").height();
        assert_eq!(bare, MENU_ITEM_HEIGHT + 2.0 * SPACE_1 + 2.0 * BORDER_WIDTH);
        assert_eq!(popup("").doc(), None);
    }

    #[test]
    fn the_caret_is_brought_into_view() {
        let view = iced::Size::new(300.0, 180.0);
        let caret = |line: usize, column: usize| Rectangle {
            x: SPACE_3 + column as f32 * CHAR,
            y: SPACE_2 + line as f32 * CODE_LINE_HEIGHT,
            width: CHAR,
            height: CODE_LINE_HEIGHT,
        };
        assert_eq!(reveal(caret(2, 0), Vector::ZERO, view), (None, None), "in view already");
        // Below the view: down until the line and one more are shown.
        assert_eq!(reveal(caret(20, 0), Vector::ZERO, view), (None, Some(8.0 + 21.0 * 18.0 + 18.0 - 180.0)));
        // Above it: up to the line before.
        assert_eq!(reveal(caret(5, 0), Vector::new(0.0, 400.0), view), (None, Some(8.0 + 4.0 * 18.0)));
        assert_eq!(reveal(caret(0, 0), Vector::new(0.0, 400.0), view), (None, Some(0.0)));
        // Far to the right: sideways, and back once the caret is near the start.
        let (x, _) = reveal(caret(2, 100), Vector::ZERO, view);
        assert!(x.is_some_and(|x| x > 400.0), "{x:?}");
        assert_eq!(reveal(caret(2, 3), Vector::new(450.0, 0.0), view), (Some(0.0), None));
        // A page is what is in view, less a line.
        let mut editor = Editor::new(&"x\n".repeat(100));
        editor.update(Event::Scrolled { x: 0.0, y: 0.0, width: 300.0, height: 180.0 });
        key(&mut editor, Key::PageDown(false));
        assert_eq!(caret_line(&editor), 9);
        key(&mut editor, Key::PageDown(true));
        assert_eq!(caret_line(&editor), 18);
        assert_eq!(editor.content.cursor().selection.map(|p| p.line), Some(9));
        key(&mut editor, Key::PageUp(false));
        assert_eq!(caret_line(&editor), 9);
        assert_eq!(visible(18.0 * 500.0, 180.0, 1000), 492..519);
    }

    fn caret_line(editor: &Editor) -> usize {
        editor.content.cursor().position.line
    }
}
