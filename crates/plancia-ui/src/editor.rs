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

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use iced::advanced::widget::{Operation, operate, operation};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::key::Named;
use iced::keyboard::{self};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::text_editor::{Action, Binding, Content, Cursor, Edit, KeyPress, Motion, Position};
use iced::widget::{
    Id, Space, Stack, button, column, container, mouse_area, pin, responsive, row, scrollable, svg, text, text_editor,
    text_input,
};
use iced::{Alignment, Element, Length, Padding, Pixels, Point, Rectangle, Size, Task, Vector, border};

use iced::advanced::text::highlighter;

use crate::code::{EDITOR_ID, YamlColors, YamlHighlighter};
use crate::icon::Icon;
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
/// How often the text scrolls by itself while a selection is dragged at
/// an edge, in milliseconds, and by how many pixels for each step of
/// speed: as a log does.
pub const DRAG_SCROLL_EVERY: u64 = 30;
const DRAG_SCROLL_STEP: f32 = 6.0;
/// How the server's sentence about a line starts in the strip.
const SERVER: &str = "Server: ";
/// The widget ids of the fields of the find bar.
pub const FIND_ID: &str = "code-editor-find";
pub const REPLACE_ID: &str = "code-editor-replace";
/// The column of the gutter that holds the mark of a problem.
const MARK_WIDTH: f32 = 14.0;
/// The widget id of the scrolling body, for scroll operations.
pub const SCROLL_ID: &str = "code-editor-scroll";

/// The widget ids of one editor: its text, its scrolling body and the
/// fields of its find bar. Two editors that can be on screen together
/// need ids of their own, or the keyboard and the scrolling meant for
/// one go to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ids {
    pub text: &'static str,
    pub scroll: &'static str,
    pub find: &'static str,
    pub replace: &'static str,
}

/// The ids of an editor that is alone on screen with its kind: the side
/// panel's, an automation's, the values of a Helm upgrade.
pub const IDS: Ids = Ids { text: EDITOR_ID, scroll: SCROLL_ID, find: FIND_ID, replace: REPLACE_ID };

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
    /// Fold the block at the caret, or unfold it.
    Fold(bool),
    /// Open the find bar; `true` with its replace row.
    Find(bool),
    /// Go to the next match of the find bar, or to the previous one.
    Match(bool),
    /// Do what the primary button of the view does: apply, save.
    Save,
}

/// What is done in the find bar.
#[derive(Debug, Clone, PartialEq)]
pub enum FindEvent {
    /// Open the bar; `true` with its replace row.
    Open(bool),
    Close,
    Query(String),
    Replacement(String),
    /// Tell upper case from lower case, or stop telling.
    Case,
    /// Show or hide the replace row.
    Replacing,
    Next,
    Previous,
    Replace,
    ReplaceAll,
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
    /// The fold marker of this line (as shown, from 0) was pressed.
    Fold(usize),
    Find(FindEvent),
    /// With the button down after a press in the text, the pointer is
    /// at an edge of the view or past it, here (from the view's corner,
    /// kept inside it): the selection reaches to the text nearest it.
    Reach(Point),
    /// The pointer came to an edge with the button down, went further
    /// past it, or came back: the text should scroll this fast, sideways
    /// and down (negative to the left and up).
    Edge((i8, i8)),
    /// The button was released after a press in the text.
    Released,
    /// A moment passed while the text scrolls by itself: see
    /// [`Editor::is_scrolling`].
    Tick,
}

/// What the application does after an event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    None,
    /// Scroll so that the caret is in view.
    Reveal,
    /// Scroll down by this many pixels.
    Scroll(f32),
    /// Give the keyboard to the widget of this id: the find bar, or the
    /// text again.
    Focus(&'static str),
    /// Scroll by this many pixels, sideways and down.
    Pan(f32, f32),
}

/// What an event did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    /// The text changed.
    pub edited: bool,
    pub effect: Effect,
    /// Ctrl+S was pressed: the view's primary action is asked for.
    pub save: bool,
}

#[derive(Debug)]
struct Snapshot {
    /// The text as shown: without the lines of folded blocks.
    text: String,
    folds: BTreeMap<usize, Vec<String>>,
    cursor: Cursor,
}

/// A place the find bar's search matches: a line of the whole text and
/// the bytes of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Match {
    line: usize,
    start: usize,
    end: usize,
}

/// The find bar.
#[derive(Debug, Default)]
struct Find {
    query: String,
    replacement: String,
    /// The replace row is shown.
    replacing: bool,
    /// Upper and lower case are told apart.
    case: bool,
    matches: Vec<Match>,
    /// What the last Replace all did, until the search changes.
    said: Option<String>,
}

/// The matches of `query` in a text, line by line.
fn matches_in(text: &str, query: &str, case: bool) -> Vec<Match> {
    if query.is_empty() {
        return Vec::new();
    }
    // ASCII only: the bytes of a line and of its lower case line up.
    let needle = if case { query.to_string() } else { query.to_ascii_lowercase() };
    let mut found = Vec::new();
    for (line, text) in text.lines().enumerate() {
        let hay = if case { text.to_string() } else { text.to_ascii_lowercase() };
        let mut from = 0;
        while let Some(at) = hay[from..].find(&needle) {
            let start = from + at;
            found.push(Match { line, start, end: start + needle.len() });
            from = start + needle.len();
        }
    }
    found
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
    /// The widget ids it is drawn with.
    ids: Ids,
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
    /// The lines of the folded blocks, by the line (as shown) that heads
    /// each. `content` holds only the lines shown; `text` holds all.
    folds: BTreeMap<usize, Vec<String>>,
    /// For each line shown, its number in the whole text (from 0).
    numbers: Vec<usize>,
    /// For each line shown, where the block it heads ends, if it heads one.
    ends: Vec<Option<usize>>,
    /// The text has an error of its own, whatever the server said.
    invalid: bool,
    find: Option<Find>,
    /// Escape was just taken by the text: the application's own Escape,
    /// which follows from the same key, has nothing left to close.
    escaped: bool,
    /// The button is down after a press in the text: moves select.
    dragging: bool,
    /// How fast the text scrolls by itself under that drag.
    scrolling: (i8, i8),
    /// Where the drag reaches at an edge of the view, from its corner.
    held: Option<Point>,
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

/// What stands after the first line of a folded block.
fn fold_note(hidden: usize) -> String {
    format!("\u{2026} {hidden} {}", if hidden == 1 { "line" } else { "lines" })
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
            ids: IDS,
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
            folds: BTreeMap::new(),
            numbers: Vec::new(),
            ends: Vec::new(),
            invalid: false,
            find: None,
            escaped: false,
            dragging: false,
            scrolling: (0, 0),
            held: None,
            locked: false,
            offset: Vector::ZERO,
            view: None,
        };
        editor.refresh();
        editor
    }

    /// The same editor under widget ids of its own, for one that can be
    /// on screen beside another.
    pub fn with_ids(mut self, ids: Ids) -> Self {
        self.ids = ids;
        self
    }

    /// The widget ids it is drawn with: `ids().text` takes the keyboard.
    pub fn ids(&self) -> Ids {
        self.ids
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
        self.invalid
    }

    /// Mark what the server refused: each remark is a line of the whole
    /// text and the server's sentence about it. The marks stay until the
    /// text changes, and the caret goes to the first.
    pub fn remark(&mut self, remarks: Vec<Problem>) -> Effect {
        if remarks.is_empty() {
            return Effect::None;
        }
        self.problems.retain(|problem| !problem.message.starts_with(SERVER));
        self.problems.extend(remarks.into_iter().map(|remark| Problem {
            line: remark.line,
            severity: Severity::Error,
            message: format!("{SERVER}{}", remark.message),
        }));
        self.sort_problems();
        self.shown = self.problems.iter().position(|problem| problem.message.starts_with(SERVER)).unwrap_or(0);
        let line = self.problems[self.shown].line;
        let shown = self.reveal_line(line);
        let column = leading(&self.line(shown));
        self.move_caret(shown, column);
        Effect::Reveal
    }

    /// Escape was pressed somewhere in the window. When the text did not
    /// take it itself, it was pressed in the find bar: the bar closes
    /// and the text has the keyboard again.
    pub fn dismiss(&mut self) -> Effect {
        if std::mem::take(&mut self.escaped) || self.find.is_none() {
            return Effect::None;
        }
        self.find = None;
        Effect::Focus(self.ids.text)
    }

    /// Whether the text scrolls by itself: a selection is being dragged
    /// with the pointer held at an edge. While it does, the application
    /// sends [`Event::Tick`] every [`DRAG_SCROLL_EVERY`] milliseconds, so
    /// that the text moves while the pointer is still.
    pub fn is_scrolling(&self) -> bool {
        self.dragging && self.scrolling != (0, 0)
    }

    /// Extend the selection to the text nearest the place the drag
    /// reaches, where the view is scrolled to now.
    fn drag_to_held(&mut self) {
        if let Some(held) = self.held.filter(|_| self.dragging) {
            let point = Point::new(held.x + self.offset.x - SPACE_3, held.y + self.offset.y - SPACE_2);
            self.content.perform(Action::Drag(point));
        }
    }

    /// Whether the find bar is open.
    pub fn is_finding(&self) -> bool {
        self.find.is_some()
    }

    /// The lines that head a folded block, as numbers of the whole text.
    pub fn folded(&self) -> Vec<usize> {
        self.folds.keys().map(|head| self.whole_line(*head)).collect()
    }

    /// The number in the whole text of a line as shown.
    fn whole_line(&self, shown: usize) -> usize {
        self.numbers.get(shown).copied().unwrap_or(shown)
    }

    /// The line that shows a line of the whole text: itself, or the
    /// first line of the folded block that hides it.
    fn shown_line(&self, whole: usize) -> usize {
        match self.numbers.binary_search(&whole) {
            Ok(shown) => shown,
            Err(after) => after.saturating_sub(1),
        }
    }

    /// The line as shown of a line of the whole text, its block opened
    /// first if it was folded away.
    fn reveal_line(&mut self, whole: usize) -> usize {
        let shown = self.shown_line(whole);
        if self.whole_line(shown) != whole {
            self.open(shown);
        }
        self.shown_line(whole)
    }

    /// Move the folds headed after `after` by `by` lines.
    fn shift_folds(&mut self, after: usize, by: isize) {
        if by == 0 {
            return;
        }
        let folds = std::mem::take(&mut self.folds);
        self.folds = folds
            .into_iter()
            .map(|(head, hidden)| (if head > after { (head as isize + by).max(0) as usize } else { head }, hidden))
            .collect();
    }

    /// Unfold the block the line `head` (as shown) heads.
    fn open(&mut self, head: usize) -> bool {
        let Some(hidden) = self.folds.remove(&head) else { return false };
        let count = hidden.len();
        let cursor = self.content.cursor();
        let mut lines = self.lines();
        let at = (head + 1).min(lines.len());
        lines.splice(at..at, hidden);
        self.shift_folds(head, count as isize);
        let shift = |position: Position| Position {
            line: if position.line > head { position.line + count } else { position.line },
            column: position.column,
        };
        self.replace(&lines, Cursor { position: shift(cursor.position), selection: cursor.selection.map(shift) });
        self.reindex();
        true
    }

    /// Fold the block the line `head` (as shown) heads. The folds inside
    /// it are forgotten, and a caret inside it goes to the end of `head`.
    fn close(&mut self, head: usize) -> bool {
        let Some(end) = self.ends.get(head).copied().flatten().filter(|_| !self.folds.contains_key(&head)) else {
            return false;
        };
        let cursor = self.content.cursor();
        let mut lines = self.lines();
        let end = end.min(lines.len());
        let mut hidden = Vec::new();
        for (line, text) in lines.iter().enumerate().take(end).skip(head + 1) {
            hidden.push(text.clone());
            hidden.extend(self.folds.remove(&line).into_iter().flatten());
        }
        let removed = end - head - 1;
        lines.drain(head + 1..end);
        self.shift_folds(head, -(removed as isize));
        self.folds.insert(head, hidden);
        let edge = lines[head].len();
        let shift = |position: Position| match position.line {
            line if line >= end => Position { line: line - removed, column: position.column },
            line if line > head => Position { line: head, column: edge },
            _ => position,
        };
        let selection = cursor.selection.map(shift).filter(|other| *other != shift(cursor.position));
        if selection.is_none() {
            // A motion drops the selection that `move_to` would keep.
            self.content.perform(Action::Move(Motion::Left));
        }
        self.replace(&lines, Cursor { position: shift(cursor.position), selection });
        self.reindex();
        self.popup = None;
        true
    }

    /// Fold or unfold the block a line (as shown) heads.
    fn toggle_fold(&mut self, head: usize) -> bool {
        self.open(head) || self.close(head)
    }

    /// Fold the block the caret is in (the one its line heads, else the
    /// nearest around it), or unfold the one its line heads.
    fn fold_at_caret(&mut self, fold: bool) -> bool {
        let mut line = self.content.cursor().position.line;
        if !fold {
            return self.open(line);
        }
        let lines = self.lines();
        loop {
            if self.close(line) {
                return true;
            }
            let own = lines.get(line).map_or(0, |text| leading(text));
            let around = (0..line).rev().find(|at| !lines[*at].trim().is_empty() && leading(&lines[*at]) < own);
            match around {
                Some(parent) => line = parent,
                None => return false,
            }
        }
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

    /// Work out again what follows from the lines shown and the folds:
    /// the whole text, the number of each line, the blocks.
    fn reindex(&mut self) {
        let lines = self.lines();
        let mut whole: Vec<&str> = Vec::with_capacity(lines.len());
        self.numbers.clear();
        self.longest = 0;
        for (shown, line) in lines.iter().enumerate() {
            self.numbers.push(whole.len());
            whole.push(line);
            let mut width = line.chars().count();
            if let Some(hidden) = self.folds.get(&shown) {
                whole.extend(hidden.iter().map(String::as_str));
                width += fold_note(hidden.len()).chars().count() + 2;
            }
            self.longest = self.longest.max(width);
        }
        self.text = whole.join("\n");
        self.ends = crate::code::fold_regions(&lines);
    }

    fn sort_problems(&mut self) {
        // Errors before warnings, each by line: an error is what keeps
        // the text from being sent, wherever it stands.
        self.problems.sort_by_key(|problem| (problem.severity == Severity::Warning, problem.line));
    }

    /// Read the text again after a change: its width, its problems and
    /// what the find bar matches. The strip starts over at the first
    /// problem after every change.
    fn refresh(&mut self) {
        self.reindex();
        self.problems = self.assist.as_ref().map(|assist| assist.check(&self.text)).unwrap_or_default();
        self.invalid = self.problems.iter().any(|problem| problem.severity == Severity::Error);
        self.sort_problems();
        self.shown = 0;
        self.search();
    }

    /// Find the matches of the find bar again.
    fn search(&mut self) {
        if let Some(find) = &mut self.find {
            find.matches = matches_in(&self.text, &find.query, find.case);
        }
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
            self.undo.push(Snapshot { text: self.content.text(), folds: self.folds.clone(), cursor });
            let mut held: usize = self.undo.iter().map(|snapshot| snapshot.text.len()).sum();
            while self.undo.len() > HISTORY || (held > HISTORY_BYTES && self.undo.len() > 1) {
                held -= self.undo.remove(0).text.len();
            }
        }
        self.redo.clear();
        self.run = run;
    }

    /// Before a change: the folded blocks it would touch are opened, so
    /// nothing changes out of sight. `joins_up` says the change also
    /// touches the line above (a Backspace at the start of a line).
    /// Returns what [`Editor::after_edit`] needs to keep the other folds
    /// with their lines.
    fn before_edit(&mut self, joins_up: bool) -> (usize, usize) {
        loop {
            let cursor = self.content.cursor();
            let (first, last) = match selection(cursor) {
                Some((start, end)) => (start.line, end.line),
                None => (cursor.position.line, cursor.position.line),
            };
            let first = if joins_up { first.saturating_sub(1) } else { first };
            match self.folds.range(first..=last).next().map(|(head, _)| *head) {
                Some(head) => self.open(head),
                None => return (self.content.line_count(), last),
            };
        }
    }

    fn after_edit(&mut self, (count, last): (usize, usize)) {
        // The lines after the change moved by as many as it added.
        self.shift_folds(last, self.content.line_count() as isize - count as isize);
        self.run_end = Some(self.content.cursor().position);
        self.refresh();
    }

    fn edit(&mut self, run: Run, edit: Edit) {
        let cursor = self.content.cursor();
        let joins_up = matches!(edit, Edit::Backspace) && selection(cursor).is_none() && cursor.position.column == 0;
        self.record(run);
        let before = self.before_edit(joins_up);
        self.content.perform(Action::Edit(edit));
        self.after_edit(before);
    }

    fn paste(&mut self, text: String) {
        self.edit(Run::None, Edit::Paste(Arc::new(text)));
    }

    /// Replace the lines shown and put the caret back.
    fn replace(&mut self, lines: &[String], cursor: Cursor) {
        self.content = Content::with_text(&lines.join("\n"));
        self.content.move_to(cursor);
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.content = Content::with_text(&snapshot.text);
        self.content.move_to(snapshot.cursor);
        self.folds = snapshot.folds;
        self.run = Run::None;
        self.popup = None;
        self.refresh();
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.content.text(), folds: self.folds.clone(), cursor: self.content.cursor() }
    }

    fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else { return false };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else { return false };
        self.undo.push(self.snapshot());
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
        // A folded block among the lines is opened and the lines are
        // read again: the move is then made on all of them.
        if self.folds.range(first..=last).next().is_some() {
            self.before_edit(false);
            self.undo.pop();
            return self.shift_lines(deeper);
        }
        let before = (self.content.line_count(), last);
        self.replace(&lines, Cursor { position: shift(cursor.position), selection: cursor.selection.map(shift) });
        self.after_edit(before);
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
        let before = self.before_edit(false);
        for _ in 0..(column - 1) % INDENT + 1 {
            self.content.perform(Action::Edit(Edit::Backspace));
        }
        self.after_edit(before);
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
        let hints = assist.hints(&self.text, self.whole_line(line), column);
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
        self.record(Run::None);
        let before = self.before_edit(false);
        let position = self.content.cursor().position;
        if popup.from < position.column {
            let from = Position { line: position.line, column: popup.from };
            self.content.move_to(Cursor { position, selection: Some(from) });
        }
        self.content.perform(Action::Edit(Edit::Paste(Arc::new(hint.insert.clone()))));
        self.after_edit(before);
        // A field that names its values offers them at once.
        self.suggest(false);
        true
    }

    /// Put the caret on the next problem, or the previous one.
    fn go_to_problem(&mut self, forward: bool) -> bool {
        if self.problems.is_empty() {
            return false;
        }
        let line = self.whole_line(self.content.cursor().position.line);
        let count = self.problems.len();
        // From the problem the strip shows, to its neighbour in the
        // strip's order; from anywhere else, to that problem itself.
        if self.problems.get(self.shown).is_some_and(|problem| problem.line == line) {
            self.shown = if forward { (self.shown + 1) % count } else { (self.shown + count - 1) % count };
        }
        let target = self.reveal_line(self.problems[self.shown].line);
        let column = leading(&self.line(target));
        self.move_caret(target, column);
        true
    }

    /// The match the selection is, if it is one: the match in hand.
    fn match_in_hand(&self) -> Option<usize> {
        let find = self.find.as_ref()?;
        let (start, end) = selection(self.content.cursor())?;
        let line = self.whole_line(start.line);
        (start.line == end.line)
            .then(|| find.matches.iter().position(|m| (m.line, m.start, m.end) == (line, start.column, end.column)))
            .flatten()
    }

    /// Select the next match after the caret, or the one before it,
    /// going round at the ends. A match in a folded block opens it.
    fn go_to_match(&mut self, forward: bool) -> bool {
        let Some(find) = &self.find else { return false };
        if find.matches.is_empty() {
            return false;
        }
        let cursor = self.content.cursor();
        let (start, end) = selection(cursor).unwrap_or((cursor.position, cursor.position));
        let from = (self.whole_line(end.line), end.column);
        let until = (self.whole_line(start.line), start.column);
        let next = if forward {
            find.matches.iter().find(|m| (m.line, m.start) >= from).or(find.matches.first())
        } else {
            find.matches.iter().rev().find(|m| (m.line, m.end) <= until).or(find.matches.last())
        };
        let Some(found) = next.copied() else { return false };
        let line = self.reveal_line(found.line);
        self.move_caret(line, found.start);
        self.content.move_to(Cursor {
            position: Position { line, column: found.end },
            selection: Some(Position { line, column: found.start }),
        });
        true
    }

    /// Replace the match in hand and go to the next; with none in hand,
    /// only go to the next.
    fn replace_match(&mut self) -> bool {
        let replacement = match (&self.find, self.match_in_hand()) {
            (Some(find), Some(_)) if !self.locked => find.replacement.clone(),
            _ => {
                self.go_to_match(true);
                return false;
            }
        };
        self.edit(Run::None, Edit::Paste(Arc::new(replacement)));
        self.go_to_match(true);
        true
    }

    /// Replace every match, as one step of the history.
    fn replace_all(&mut self) -> bool {
        let Some(find) = self.find.as_ref().filter(|find| !find.matches.is_empty() && !self.locked) else {
            return false;
        };
        let (matches, replacement) = (find.matches.clone(), find.replacement.clone());
        self.record(Run::None);
        // Everything is unfolded: the matches are places of the whole text.
        while let Some(head) = self.folds.keys().next().copied() {
            self.open(head);
        }
        let mut lines = self.lines();
        for found in matches.iter().rev() {
            if let Some(line) = lines.get_mut(found.line).filter(|line| line.get(found.start..found.end).is_some()) {
                line.replace_range(found.start..found.end, &replacement);
            }
        }
        let caret = self.content.cursor().position;
        let column = lines.get(caret.line).map_or(0, |line| {
            let mut column = caret.column.min(line.len());
            while !line.is_char_boundary(column) {
                column -= 1;
            }
            column
        });
        let before = (self.content.line_count(), usize::MAX);
        self.content.perform(Action::Move(Motion::Left));
        self.replace(&lines, Cursor { position: Position { line: caret.line, column }, selection: None });
        self.after_edit(before);
        let count = matches.len();
        if let Some(find) = &mut self.find {
            find.said = Some(format!("Replaced {count}"));
        }
        true
    }

    fn find_event(&mut self, event: FindEvent) -> Outcome {
        let quiet = Outcome { edited: false, effect: Effect::None, save: false };
        let moved = Outcome { edited: false, effect: Effect::Reveal, save: false };
        let edited = Outcome { edited: true, effect: Effect::Reveal, save: false };
        match event {
            FindEvent::Open(replacing) => {
                // What is selected on one line becomes the search.
                let picked = self.content.selection().filter(|text| !text.is_empty() && !text.contains('\n'));
                let find = self.find.get_or_insert_default();
                find.replacing |= replacing;
                if let Some(picked) = picked {
                    find.query = picked;
                }
                find.said = None;
                self.popup = None;
                self.search();
                Outcome { effect: Effect::Focus(self.ids.find), ..quiet }
            }
            FindEvent::Close => {
                self.find = None;
                Outcome { effect: Effect::Focus(self.ids.text), ..quiet }
            }
            FindEvent::Query(query) => {
                if let Some(find) = &mut self.find {
                    find.query = query;
                    find.said = None;
                }
                self.search();
                quiet
            }
            FindEvent::Replacement(replacement) => {
                if let Some(find) = &mut self.find {
                    find.replacement = replacement;
                }
                quiet
            }
            FindEvent::Case => {
                if let Some(find) = &mut self.find {
                    find.case = !find.case;
                    find.said = None;
                }
                self.search();
                quiet
            }
            FindEvent::Replacing => {
                if let Some(find) = &mut self.find {
                    find.replacing = !find.replacing;
                }
                quiet
            }
            FindEvent::Next | FindEvent::Previous => {
                if self.go_to_match(event == FindEvent::Next) {
                    moved
                } else {
                    quiet
                }
            }
            FindEvent::Replace => {
                if self.replace_match() {
                    edited
                } else {
                    moved
                }
            }
            FindEvent::ReplaceAll => {
                if self.replace_all() {
                    edited
                } else {
                    quiet
                }
            }
        }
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
        let quiet = Outcome { edited: false, effect: Effect::None, save: false };
        let moved = Outcome { edited: false, effect: Effect::Reveal, save: false };
        let edited = Outcome { edited: true, effect: Effect::Reveal, save: false };
        match event {
            Event::Find(event) => self.find_event(event),
            Event::Fold(line) => {
                self.toggle_fold(line);
                self.run = Run::None;
                quiet
            }
            Event::Scrolled { x, y, width, height } => {
                self.offset = Vector::new(x, y);
                self.view = Some((width, height));
                // Under a drag held at an edge the selection follows.
                self.drag_to_held();
                quiet
            }
            Event::Reach(point) => {
                if self.dragging {
                    self.held = Some(point);
                    self.drag_to_held();
                }
                quiet
            }
            Event::Edge(speed) => {
                if self.dragging {
                    self.scrolling = speed;
                }
                quiet
            }
            Event::Released => {
                self.dragging = false;
                self.scrolling = (0, 0);
                self.held = None;
                quiet
            }
            Event::Tick => match self.is_scrolling() {
                true => {
                    let (across, down) = self.scrolling;
                    let pan = Effect::Pan(f32::from(across) * DRAG_SCROLL_STEP, f32::from(down) * DRAG_SCROLL_STEP);
                    Outcome { effect: pan, ..quiet }
                }
                false => quiet,
            },
            Event::Wheel(pixels) => Outcome { effect: Effect::Scroll(pixels), ..quiet },
            Event::Action(Action::Scroll { lines }) => {
                Outcome { effect: Effect::Scroll(lines as f32 * CODE_LINE_HEIGHT), ..quiet }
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
                if matches!(action, Action::Click(_)) {
                    self.dragging = true;
                    self.scrolling = (0, 0);
                    self.held = None;
                }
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
                // Escape closes the list of hints, then the find bar.
                Key::Close => {
                    self.escaped = true;
                    match self.popup.take() {
                        Some(_) => quiet,
                        None => self.find_event(FindEvent::Close),
                    }
                }
                Key::Find(replacing) => self.find_event(FindEvent::Open(replacing)),
                Key::Match(forward) => self.find_event(if forward { FindEvent::Next } else { FindEvent::Previous }),
                Key::Fold(fold) => {
                    self.run = Run::None;
                    if self.fold_at_caret(fold) { moved } else { quiet }
                }
                Key::Save => Outcome { save: true, ..quiet },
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
                iced::widget::operation::scroll_by(self.ids.scroll, scrollable::AbsoluteOffset { x: 0.0, y })
            }
            Effect::Reveal => operate(Reveal { target: Id::new(self.ids.scroll), caret: self.caret() }),
            Effect::Focus(id) => iced::widget::operation::focus(id),
            Effect::Pan(x, y) => {
                iced::widget::operation::scroll_by(self.ids.scroll, scrollable::AbsoluteOffset { x, y })
            }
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

/// Whether the keys are those of macOS: find and replace opens with
/// Cmd+Option+F instead of Ctrl+H, and Cmd+G and Shift+Cmd+G go to the
/// next and the previous match, beside F3.
pub const fn mac_keys() -> bool {
    cfg!(target_os = "macos")
}

/// The key bindings of the editor: its own keys first, then the usual
/// ones of a text field.
fn binding(press: KeyPress, hints_open: bool, finding: bool) -> Option<Binding<Key>> {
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
        keyboard::Key::Named(Named::Escape) if hints_open || finding => Some(Key::Close),
        keyboard::Key::Named(Named::F3) => Some(Key::Match(!modifiers.shift())),
        keyboard::Key::Character("[" | "{") if modifiers.command() && modifiers.shift() => Some(Key::Fold(true)),
        keyboard::Key::Character("]" | "}") if modifiers.command() && modifiers.shift() => Some(Key::Fold(false)),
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
            // Replace is Ctrl+H, but on macOS Cmd+H hides the application:
            // there it is Cmd+Option+F, as in every editor of that system.
            Some('f') if modifiers.command() && modifiers.alt() && mac_keys() => Some(Key::Find(true)),
            Some('f') if modifiers.command() && !modifiers.shift() && !modifiers.alt() => Some(Key::Find(false)),
            Some('h') if modifiers.command() && !modifiers.shift() && !mac_keys() => Some(Key::Find(true)),
            Some('g') if modifiers.command() && mac_keys() => Some(Key::Match(!modifiers.shift())),
            Some('s') if modifiers.command() && !modifiers.shift() => Some(Key::Save),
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

/// The worst problem of each line that has one, in line order: the
/// lines are lines as shown, each problem with its severity. A line in
/// `typing` is being written: that it is not YAML yet goes without a
/// mark until the caret leaves it (the strip says it all the same).
fn marks(problems: impl Iterator<Item = (usize, Severity)>, typing: Option<usize>) -> Vec<(usize, Severity)> {
    let unfinished = |(at, severity): &(usize, Severity)| {
        *severity == Severity::Error && typing.is_some_and(|line| (line..=line + 1).contains(at))
    };
    let mut problems: Vec<(usize, Severity)> = problems.filter(|problem| !unfinished(problem)).collect();
    problems.sort_by_key(|(line, severity)| (*line, *severity == Severity::Warning));
    problems.dedup_by_key(|(line, _)| *line);
    problems
}

/// A layer of the text's stack that only draws: a filled rectangle.
fn patch<'a, M: 'a>(theme: &'a Theme, token: T, width: Length) -> Element<'a, M> {
    container(Space::new())
        .width(width)
        .height(CODE_LINE_HEIGHT)
        .style(move |_| container::Style { background: Some(theme.color(token).into()), ..Default::default() })
        .into()
}

/// The editor: a gutter with problem marks, line numbers and fold
/// markers, the text, the list of hints at the caret, the find bar above
/// and a strip below that says what is wrong.
pub fn view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    editor: &'a Editor,
    on_event: impl Fn(Event) -> M + Clone + 'a,
) -> Element<'a, M> {
    let colors = YamlColors { key: theme.color(T::SyntaxKey), comment: theme.color(T::TextMuted) };
    let gutter_width = MARK_WIDTH + CODE_NUMBERS_WIDTH + CODE_FOLD_WIDTH;
    let typing = (editor.run != Run::None).then(|| editor.content.cursor().position.line);
    // A problem inside a folded block is marked on its first line.
    let marks =
        marks(editor.problems.iter().map(|problem| (editor.shown_line(problem.line), problem.severity)), typing);
    let send = on_event.clone();
    let body = responsive(move |size| {
        let lines = editor.content.line_count();
        let room = size.width - gutter_width;
        let text_height = (lines as f32 * CODE_LINE_HEIGHT + 2.0 * SPACE_2).max(size.height);
        let text_width = (editor.longest as f32 * CHAR + 2.0 * SPACE_3 + CHAR).max(room);
        let hints_open = editor.popup.is_some();
        let finding = editor.find.is_some();
        let on_action = send.clone();
        let on_key = send.clone();
        let field = text_editor(&editor.content)
            .id(editor.ids.text)
            .font(font::MONO)
            .size(MONO)
            .line_height(LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)))
            .padding(Padding::from([SPACE_2, SPACE_3]))
            .wrapping(Wrapping::None)
            .height(Length::Fixed(text_height))
            .on_action(move |action| on_action(Event::Action(action)))
            .key_binding(move |press| {
                Some(match binding(press, hints_open, finding)? {
                    Binding::Custom(key) => Binding::Custom(on_key(Event::Key(key))),
                    other => rebind(other)?,
                })
            })
            .style(style::selectable(theme))
            .highlight_with::<YamlHighlighter>(colors, |color, _| highlighter::Format {
                color: Some(*color),
                font: None,
            });
        let offset = editor.offset.y;
        let range = visible(offset, size.height, lines);
        let line_y = |line: usize| SPACE_2 + line as f32 * CODE_LINE_HEIGHT;
        let column_x =
            |text: &str, column: usize| SPACE_3 + text.get(..column).unwrap_or(text).chars().count() as f32 * CHAR;

        // Under the text: a band on every line that has a problem, and
        // the matches of the find bar on the lines in view.
        let mut layers = Stack::new().push(Space::new().width(text_width).height(text_height));
        for (line, severity) in &marks {
            let token = if *severity == Severity::Error { T::DangerSoft } else { T::WarningSoft };
            layers = layers.push(pin(patch(theme, token, Length::Fill)).y(line_y(*line)));
        }
        if let Some(find) = &editor.find {
            let first = editor.whole_line(range.start);
            // The match in hand is drawn here too, in the colour of
            // selected text: while the keyboard is in the find bar the
            // text draws no selection of its own.
            let in_hand = editor.match_in_hand();
            for (index, found) in find.matches.iter().enumerate().skip_while(|(_, found)| found.line < first) {
                let line = editor.shown_line(found.line);
                if line >= range.end {
                    break;
                }
                if editor.whole_line(line) != found.line {
                    continue;
                }
                let text = editor.line(line);
                let (from, to) = (column_x(&text, found.start), column_x(&text, found.end));
                let token = if in_hand == Some(index) { T::Selection } else { T::Selected };
                layers = layers.push(pin(patch(theme, token, Length::Fixed(to - from))).x(from).y(line_y(line)));
            }
        }
        layers = layers.push(field);
        // After the first line of a folded block, how many lines it hides.
        for (head, hidden) in editor.folds.range(range.clone()) {
            let note =
                container(text(fold_note(hidden.len())).size(MONO).font(font::MONO).color(theme.color(T::TextMuted)))
                    .center_y(CODE_LINE_HEIGHT);
            let after = editor.line(*head).chars().count() + 2;
            layers = layers.push(pin(note).x(SPACE_3 + after as f32 * CHAR).y(line_y(*head)));
        }
        if let Some(popup) = &editor.popup {
            let position = editor.content.cursor().position;
            let text = editor.line(position.line);
            let line_top = line_y(position.line);
            let below = line_top + CODE_LINE_HEIGHT + 2.0;
            let height = popup.height();
            let bottom = editor.offset.y + size.height;
            let y = if below + height > bottom && line_top - height - 2.0 >= editor.offset.y {
                line_top - height - 2.0
            } else {
                below
            };
            let x = (column_x(&text, popup.from) - SPACE_2 - SPACE_1)
                .min(editor.offset.x + room - HINT_WIDTH - SPACE_2)
                .max(editor.offset.x);
            layers = layers.push(pin(hint_list(theme, popup, send.clone())).x(x).y(y));
        }
        let on_scroll = send.clone();
        let code = scrollable(layers)
            .id(editor.ids.scroll)
            .direction(crate::scroll::both())
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(move |viewport| {
                let offset = viewport.absolute_offset();
                let bounds = viewport.bounds();
                on_scroll(Event::Scrolled { x: offset.x, y: offset.y, width: bounds.width, height: bounds.height })
            })
            .style(style::scroll(theme));
        // A selection dragged to an edge of the view scrolls it.
        let code: Element<'a, M> = Element::new(Held {
            content: code.into(),
            dragging: editor.dragging,
            scrolling: editor.scrolling,
            on_event: Box::new(send.clone()),
        });

        // The gutter does not scroll sideways. It is drawn for the lines
        // in view and shifted by what the body has scrolled.
        let top = line_y(range.start) - offset.max(0.0);
        let mut numbers = column![];
        for line in range {
            let mark: Element<'a, M> = match marks.binary_search_by_key(&line, |(line, _)| *line) {
                Ok(found) => widget::status_dot(theme, status_of(marks[found].1)),
                Err(_) => Space::new().into(),
            };
            let number = container(
                text(editor.whole_line(line) + 1).size(UI_SMALL).font(font::MONO).color(theme.color(T::TextMuted)),
            )
            .width(CODE_NUMBERS_WIDTH)
            .align_right(CODE_NUMBERS_WIDTH);
            let folded = editor.folds.contains_key(&line);
            let marker: Element<'a, M> = if folded || editor.ends.get(line).copied().flatten().is_some() {
                let glyph = svg(if folded { Icon::ChevronRight } else { Icon::ChevronDown }.handle())
                    .width(ICON_XS)
                    .height(ICON_XS)
                    .style(style::fold_glyph(theme, folded));
                button(container(glyph).center(Length::Fill))
                    .width(FOLD_MARKER)
                    .height(FOLD_MARKER)
                    .padding(0)
                    .style(style::fold_marker(theme))
                    .on_press(send(Event::Fold(line)))
                    .into()
            } else {
                Space::new().width(FOLD_MARKER).into()
            };
            numbers = numbers.push(
                row![
                    container(mark).center_x(MARK_WIDTH).align_right(MARK_WIDTH),
                    number,
                    container(marker).center_x(CODE_FOLD_WIDTH)
                ]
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
    let mut frame = column![];
    if let Some(find) = &editor.find {
        frame = frame.push(find_bar(theme, editor, find, on_event.clone())).push(widget::divider_h(theme));
    }
    frame = frame
        .push(container(body).height(Length::Fill))
        .push(widget::divider_h(theme))
        .push(strip(theme, editor, on_event));
    container(frame)
        .padding(BORDER_WIDTH)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::code_frame(theme))
        .into()
}

/// The find bar: the search, how many places it matches, the ways to go
/// through them, and under it the replace row when asked for.
fn find_bar<'a, M: Clone + 'a>(
    theme: &'a Theme,
    editor: &'a Editor,
    find: &'a Find,
    on_event: impl Fn(Event) -> M + Clone + 'a,
) -> Element<'a, M> {
    let send = move |event: FindEvent| on_event(Event::Find(event));
    let field = |placeholder: &str, value: &str, id: &'static str| {
        text_input(placeholder, value).id(id).size(UI).width(Length::Fill).style(style::text_field(theme))
    };
    let on_query = send.clone();
    let search = field("Find", &find.query, editor.ids.find)
        .padding(Padding { top: 5.0, bottom: 5.0, left: SPACE_2 + ICON_SM + SPACE_2, right: SPACE_2 })
        .on_input(move |query| on_query(FindEvent::Query(query)))
        .on_submit(send(FindEvent::Next));
    let glass = container(widget::icon(theme, Icon::Search, ICON_SM, T::TextSecondary))
        .padding(Padding { left: SPACE_2, ..Padding::ZERO })
        .center_y(Length::Fill);
    let count = match (&find.said, editor.match_in_hand(), find.matches.len()) {
        (Some(said), _, _) => said.clone(),
        (None, _, 0) if find.query.is_empty() => String::new(),
        (None, _, 0) => "No results".to_string(),
        (None, Some(at), all) => format!("{} of {all}", at + 1),
        (None, None, 1) => "1 result".to_string(),
        (None, None, all) => format!("{all} results"),
    };
    let some = !find.matches.is_empty();
    let case = button(container(text("Aa").size(UI).color(theme.color(T::Text))).center(Length::Fill))
        .width(ICON_BUTTON)
        .height(CONTROL_HEIGHT)
        .padding(0)
        .style(style::picker_row(theme, find.case))
        .on_press(send(FindEvent::Case));
    let mut bar = column![
        row![
            widget::icon_button(
                theme,
                if find.replacing { Icon::ChevronDown } else { Icon::ChevronRight },
                if find.replacing { "Hide replace" } else { "Replace" },
                Some(send(FindEvent::Replacing)),
            ),
            iced::widget::stack![search, glass],
            text(count).size(UI_SMALL).wrapping(Wrapping::None).color(theme.color(T::TextSecondary)),
            crate::tip::tip(theme, case, "Match case"),
            widget::icon_button(theme, Icon::ChevronUp, "Previous match", some.then(|| send(FindEvent::Previous))),
            widget::icon_button(theme, Icon::ChevronDown, "Next match", some.then(|| send(FindEvent::Next))),
            widget::icon_button(theme, Icon::Close, "Close", Some(send(FindEvent::Close))),
        ]
        .spacing(SPACE_1 + 2.0)
        .align_y(Alignment::Center)
    ]
    .spacing(SPACE_2);
    if find.replacing {
        let on_replacement = send.clone();
        let can = some && !editor.locked;
        bar = bar.push(
            row![
                Space::new().width(ICON_BUTTON),
                field("Replace with", &find.replacement, editor.ids.replace)
                    .padding(Padding::from([5.0, SPACE_2]))
                    .on_input(move |text| on_replacement(FindEvent::Replacement(text)))
                    .on_submit(send(FindEvent::Replace)),
                widget::text_button(theme, "Replace", style::Btn::Secondary, can.then(|| send(FindEvent::Replace))),
                widget::text_button(
                    theme,
                    "Replace all",
                    style::Btn::Secondary,
                    can.then(|| send(FindEvent::ReplaceAll))
                ),
            ]
            .spacing(SPACE_1 + 2.0)
            .align_y(Alignment::Center),
        );
    }
    container(bar)
        .padding(SPACE_2)
        .width(Length::Fill)
        .style(move |_| container::Style { background: Some(theme.color(T::BgSubtle).into()), ..Default::default() })
        .into()
}

/// Wraps the scrolling text to hear what the text itself does not while
/// a selection is dragged: the pointer at an edge of the view or past
/// it, and the button released wherever the pointer is by then.
struct Held<'a, M> {
    content: Element<'a, M>,
    dragging: bool,
    scrolling: (i8, i8),
    on_event: Box<dyn Fn(Event) -> M + 'a>,
}

impl<M: Clone> Widget<M, iced::Theme, iced::Renderer> for Held<'_, M> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        if !self.dragging {
            return;
        }
        if matches!(event, iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))) {
            shell.publish((self.on_event)(Event::Released));
            return;
        }
        let bounds = layout.bounds();
        let (Some(position), iced::Event::Mouse(mouse::Event::CursorMoved { .. })) = (cursor.position(), event) else {
            return;
        };
        // At an edge or past it the text scrolls: faster the further out.
        let wanted = crate::log::edge_speed(position, bounds, false);
        if wanted != self.scrolling {
            shell.publish((self.on_event)(Event::Edge(wanted)));
        }
        // There the text hears nothing of the pointer, or will soon move
        // under it: the selection reaches to the text nearest the pointer.
        if wanted != (0, 0) || !cursor.is_over(bounds) {
            let inside = Point::new(
                position.x.clamp(bounds.x, bounds.x + bounds.width - 1.0) - bounds.x,
                position.y.clamp(bounds.y, bounds.y + bounds.height - 1.0) - bounds.y,
            );
            shell.publish((self.on_event)(Event::Reach(inside)));
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
    }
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
    let place = format!("Ln {}, Col {}", editor.whole_line(position.line) + 1, column + 1);
    let short_place = format!("{}:{}", editor.whole_line(position.line) + 1, column + 1);
    let small =
        |content: String, token: T| text(content).size(UI_SMALL).wrapping(Wrapping::None).color(theme.color(token));
    let width = |content: &str, font| crate::measure::width(content, UI_SMALL, font);
    // The strip knows its width. The sentence gets the room: when it
    // would be cut the count goes first, then the place is written
    // short, and only then does the sentence end in an ellipsis, whole
    // in a tooltip.
    let strip = responsive(move |size| {
        let mut strip = row![].spacing(SPACE_2).align_y(Alignment::Center).height(Length::Fill);
        let (long, short) = (width(&place, font::MONO), width(&short_place, font::MONO));
        let place_of = |short: bool| if short { short_place.clone() } else { place.clone() };
        match editor.problems.get(editor.shown) {
            Some(problem) => {
                let whole = sentence(problem);
                let count = (editor.problems.len() > 1).then(|| tally(&editor.problems));
                let wanted = width(&whole, font::UI) + STATUS_DOT + MARK_GAP;
                let count_width = count.as_ref().map(|count| width(count, font::UI));
                let (counted, shortened) = strip_fit(wanted, count_width, long, size.width);
                let room = size.width - SPACE_2 - if shortened { short } else { long };
                let (said, cut) = crate::measure::fit(&whole, UI_SMALL, font::UI, room - STATUS_DOT - MARK_GAP);
                let shown = row![crate::status::mark(theme, status_of(problem.severity)), small(said, T::Text)]
                    .spacing(MARK_GAP)
                    .align_y(Alignment::Center);
                let pressed = mouse_area(container(shown).width(Length::Fill))
                    .interaction(iced::mouse::Interaction::Pointer)
                    .on_press(on_event(Event::Key(Key::Problem(true))));
                strip = strip.push(if cut {
                    let whole = container(text(whole).size(UI_SMALL).color(theme.color(T::Text))).max_width(HINT_WIDTH);
                    crate::tip::tip_at(theme, pressed, whole, iced::widget::tooltip::Position::Top, crate::tip::DELAY)
                } else {
                    pressed.into()
                });
                if let Some(count) = count.filter(|_| counted) {
                    strip = strip.push(small(count, T::TextSecondary));
                }
                strip.push(small(place_of(shortened), T::TextMuted).font(font::MONO)).into()
            }
            None => {
                let caption = editor.assist.as_ref().and_then(|assist| assist.caption()).unwrap_or_default();
                let (_, shortened) = strip_fit(width(&caption, font::UI), None, long, size.width);
                let room = size.width - SPACE_2 - if shortened { short } else { long };
                let (caption, _) = crate::measure::fit(&caption, UI_SMALL, font::UI, room);
                strip = strip.push(container(small(caption, T::TextMuted)).width(Length::Fill));
                strip.push(small(place_of(shortened), T::TextMuted).font(font::MONO)).into()
            }
        }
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

/// What a strip `room` pixels wide keeps beside a sentence `wanted`
/// pixels wide: whether it shows the count of the problems, and whether
/// it writes the caret's place short ("14:1"). The sentence gets the
/// room: the count goes first, then the long place.
fn strip_fit(wanted: f32, count: Option<f32>, long: f32, room: f32) -> (bool, bool) {
    let with_count = count.map_or(0.0, |count| count + SPACE_2);
    if wanted + with_count + SPACE_2 + long <= room {
        (count.is_some(), false)
    } else if wanted + SPACE_2 + long <= room {
        (false, false)
    } else {
        (false, true)
    }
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
        assert_eq!(marks(pairs(&editor), None), [(1, Severity::Warning), (3, Severity::Error)]);
        // The line being typed is not marked for being unfinished; a
        // warning on it is.
        assert_eq!(marks(pairs(&editor), Some(3)), [(1, Severity::Warning)]);
        assert_eq!(marks(pairs(&editor), Some(2)), [(1, Severity::Warning)], "nor the line after it");
        assert_eq!(marks(pairs(&editor), Some(1)).len(), 2);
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
        // A narrow strip gives the sentence the room: the count goes
        // first, then the place is written short.
        assert_eq!(strip_fit(200.0, Some(90.0), 80.0, 400.0), (true, false));
        assert_eq!(strip_fit(200.0, Some(90.0), 80.0, 300.0), (false, false));
        assert_eq!(strip_fit(200.0, Some(90.0), 80.0, 280.0), (false, true));
        assert_eq!(strip_fit(200.0, None, 80.0, 400.0), (false, false));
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

    #[test]
    fn blocks_fold_while_the_text_is_edited_around_them() {
        let mut editor = Editor::new(YAML);
        let shown = |editor: &Editor| editor.lines().join("\n");
        // Folding hides the lines and keeps them in the text.
        editor.update(Event::Fold(2));
        assert_eq!(editor.text(), YAML);
        assert_eq!(editor.folded(), [2]);
        assert!(shown(&editor).starts_with("apiVersion: v1\nkind: Pod\nmetadata:\nspec:\n"), "{}", shown(&editor));
        assert_eq!((editor.whole_line(3), editor.shown_line(3), editor.shown_line(4)), (4, 2, 3));
        // Typing below the fold leaves it alone.
        editor.move_caret(3, 5);
        key(&mut editor, Key::Enter);
        type_text(&mut editor, "replicas: 1");
        assert!(
            editor.text().contains("metadata:\n  name: web\nspec:\n  replicas: 1\n  containers:"),
            "{}",
            editor.text()
        );
        assert_eq!(editor.folded(), [2]);
        // A line added above it moves it down with its lines.
        editor.move_caret(0, 14);
        key(&mut editor, Key::Enter);
        type_text(&mut editor, "x: 1");
        assert_eq!(editor.folded(), [3]);
        assert!(editor.text().starts_with("apiVersion: v1\nx: 1\nkind: Pod\nmetadata:\n  name: web\nspec:"));
        // Typing on its first line opens it first; undo folds it again.
        editor.move_caret(3, 9);
        type_text(&mut editor, "x");
        assert_eq!(editor.folded(), Vec::<usize>::new());
        assert!(editor.text().contains("metadata:x\n  name: web\n"));
        key(&mut editor, Key::Undo);
        assert_eq!(editor.folded(), [3]);
        assert!(editor.text().contains("metadata:\n  name: web\nspec:"));
        // Joining the line after it onto it opens it: the line joins
        // the last one of the block, as in the text.
        editor.move_caret(4, 0);
        key(&mut editor, Key::Backspace);
        assert_eq!(editor.folded(), Vec::<usize>::new());
        assert!(editor.text().contains("  name: webspec:"), "{}", editor.text());
        key(&mut editor, Key::Undo);
        assert_eq!(editor.folded(), [3]);

        // Ctrl+Shift+[ folds the block the caret is in, then the one
        // around it; the caret goes to the first line of what folded.
        let mut editor = Editor::new(YAML);
        editor.move_caret(7, 8);
        assert_eq!(key(&mut editor, Key::Fold(true)).effect, Effect::Reveal);
        assert_eq!((editor.folded(), caret(&editor)), (vec![6], (6, 15)));
        key(&mut editor, Key::Fold(true));
        assert_eq!((editor.folded(), caret(&editor)), (vec![5], (5, 13)), "the fold inside is forgotten");
        assert_eq!(editor.text(), YAML);
        key(&mut editor, Key::Fold(false));
        assert_eq!(editor.folded(), Vec::<usize>::new());
        assert_eq!(shown(&editor), YAML);
        // A line that heads nothing does not fold.
        editor.move_caret(0, 0);
        assert_eq!(key(&mut editor, Key::Fold(true)).effect, Effect::None);

        // A problem in a folded block is marked on its first line, and
        // going to it opens the block.
        let mut editor = Editor::with_assist("a:\n  b: bad\nc: 1\n", Fake);
        editor.update(Event::Fold(0));
        assert_eq!(editor.shown_line(editor.problems()[0].line), 0);
        editor.move_caret(1, 0);
        key(&mut editor, Key::Problem(true));
        assert_eq!((editor.folded(), caret(&editor)), (Vec::new(), (1, 2)));
        // Lines moved by Tab under a fold are opened first.
        let mut editor = Editor::new(YAML);
        editor.update(Event::Fold(2));
        select(&mut editor, (2, 0), (3, 2));
        key(&mut editor, Key::Tab);
        assert!(editor.text().contains("  metadata:\n    name: web\n  spec:\n"), "{}", editor.text());
    }

    #[test]
    fn find_walks_the_matches_and_replaces_them() {
        const TEXT: &str = "name: web\nlabels:\n  app: web\n  tier: Web\n";
        let mut editor = Editor::new(TEXT);
        let find = |editor: &mut Editor, event: FindEvent| editor.update(Event::Find(event));
        let hand = |editor: &Editor| editor.match_in_hand().map(|at| at + 1);
        let count = |editor: &Editor| editor.find.as_ref().map_or(0, |find| find.matches.len());
        assert_eq!(key(&mut editor, Key::Find(false)).effect, Effect::Focus(FIND_ID));
        assert!(editor.is_finding());
        find(&mut editor, FindEvent::Query("web".into()));
        assert_eq!(count(&editor), 3, "whatever the case");
        find(&mut editor, FindEvent::Case);
        assert_eq!(count(&editor), 2);
        find(&mut editor, FindEvent::Case);
        // Next from the caret, round at the end; previous the other way.
        assert_eq!(find(&mut editor, FindEvent::Next).effect, Effect::Reveal);
        assert_eq!((hand(&editor), editor.content.selection().as_deref()), (Some(1), Some("web")));
        key(&mut editor, Key::Match(true));
        key(&mut editor, Key::Match(true));
        assert_eq!((hand(&editor), editor.content.selection().as_deref()), (Some(3), Some("Web")));
        key(&mut editor, Key::Match(true));
        assert_eq!(hand(&editor), Some(1));
        key(&mut editor, Key::Match(false));
        assert_eq!(hand(&editor), Some(3));
        // A match in a folded block counts, and going to it opens it.
        key(&mut editor, Key::Match(true));
        editor.update(Event::Fold(1));
        assert_eq!((editor.folded(), count(&editor)), (vec![1], 3));
        key(&mut editor, Key::Match(true));
        assert_eq!((editor.folded(), hand(&editor), caret(&editor)), (Vec::new(), Some(2), (2, 10)));
        // Replace changes the match in hand and goes on to the next.
        find(&mut editor, FindEvent::Replacement("api".into()));
        assert!(find(&mut editor, FindEvent::Replace).edited);
        assert_eq!(editor.text(), "name: web\nlabels:\n  app: api\n  tier: Web\n");
        assert_eq!((count(&editor), hand(&editor)), (2, Some(2)));
        // Replace all is one step of the history.
        assert!(find(&mut editor, FindEvent::ReplaceAll).edited);
        assert_eq!(editor.text(), "name: api\nlabels:\n  app: api\n  tier: api\n");
        assert_eq!(editor.find.as_ref().and_then(|find| find.said.as_deref()), Some("Replaced 2"));
        key(&mut editor, Key::Undo);
        assert_eq!(editor.text(), "name: web\nlabels:\n  app: api\n  tier: Web\n");
        // Nothing to find: nowhere to go, nothing to replace.
        find(&mut editor, FindEvent::Query("zzz".into()));
        assert_eq!(find(&mut editor, FindEvent::Next).effect, Effect::None);
        assert!(!find(&mut editor, FindEvent::ReplaceAll).edited);
        // Escape closes the bar and the text has the keyboard again.
        assert_eq!(key(&mut editor, Key::Close).effect, Effect::Focus(EDITOR_ID));
        assert!(!editor.is_finding());
        // The application's Escape, from the same key, closes nothing
        // more; one pressed in the bar's own field closes the bar.
        assert_eq!(editor.dismiss(), Effect::None);
        key(&mut editor, Key::Find(false));
        assert_eq!(editor.dismiss(), Effect::Focus(EDITOR_ID));
        assert!(!editor.is_finding());
        // What is selected when the bar opens is the search.
        select(&mut editor, (3, 2), (3, 6));
        key(&mut editor, Key::Find(true));
        let bar = editor.find.as_ref().unwrap();
        assert_eq!((bar.query.as_str(), bar.replacing, bar.matches.len()), ("tier", true, 1));
        // Ctrl+S asks for the view's own action and changes nothing.
        let saved = key(&mut editor, Key::Save);
        assert!(saved.save && !saved.edited);
    }

    #[test]
    fn what_the_server_refused_is_marked_until_the_text_changes() {
        let mut editor = Editor::with_assist(YAML, Fake);
        editor.update(Event::Fold(4));
        let remark = Problem { line: 7, severity: Severity::Warning, message: "Invalid value".into() };
        assert_eq!(editor.remark(vec![remark]), Effect::Reveal);
        assert_eq!(sentence(&editor.problems()[editor.shown]), "Error on line 8: Server: Invalid value");
        assert!(!editor.has_errors(), "the server's word does not keep the text from being sent again");
        assert_eq!((editor.folded(), caret(&editor)), (Vec::new(), (7, 6)), "its block is opened");
        type_text(&mut editor, "x");
        assert_eq!(editor.problems(), []);
        assert_eq!(editor.remark(Vec::new()), Effect::None);
    }

    #[test]
    fn a_selection_dragged_to_an_edge_scrolls_the_text() {
        let mut editor = Editor::new(&"a long line of text that goes on and on\n".repeat(50));
        let tick = |editor: &mut Editor| editor.update(Event::Tick).effect;
        // Nothing scrolls without a press in the text.
        editor.update(Event::Edge((2, 0)));
        assert!(!editor.is_scrolling());
        assert_eq!(tick(&mut editor), Effect::None);
        // After a press, the pointer at the right edge: the text goes
        // sideways on every tick, faster the further out it is.
        editor.update(Event::Action(Action::Click(Point::new(10.0, 10.0))));
        editor.update(Event::Edge((1, 0)));
        editor.update(Event::Reach(Point::new(299.0, 10.0)));
        assert!(editor.is_scrolling());
        assert_eq!(tick(&mut editor), Effect::Pan(6.0, 0.0));
        editor.update(Event::Edge((3, -2)));
        assert_eq!(tick(&mut editor), Effect::Pan(18.0, -12.0));
        // The view says where it scrolled to, and the selection follows
        // to the text now under the place the pointer is held at.
        editor.update(Event::Scrolled { x: 18.0, y: 0.0, width: 300.0, height: 180.0 });
        assert_eq!(editor.held, Some(Point::new(299.0, 10.0)));
        // Back inside it stops; the release ends the drag.
        editor.update(Event::Edge((0, 0)));
        assert_eq!(tick(&mut editor), Effect::None);
        editor.update(Event::Edge((1, 0)));
        editor.update(Event::Released);
        assert!(!editor.is_scrolling() && editor.held.is_none());
        assert_eq!(tick(&mut editor), Effect::None);
    }

    fn pairs(editor: &Editor) -> impl Iterator<Item = (usize, Severity)> + '_ {
        editor.problems().iter().map(|problem| (problem.line, problem.severity))
    }

    fn caret_line(editor: &Editor) -> usize {
        editor.content.cursor().position.line
    }
}
