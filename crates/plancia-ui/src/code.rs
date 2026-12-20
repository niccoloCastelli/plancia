//! A read-only code view: text that can be selected and copied, with line
//! numbers, sideways scrolling for long lines, and blocks that fold.
//!
//! The application keeps a [`CodeDoc`] per document and a scroll offset,
//! and forwards what the view reports. Folding goes by indentation, which
//! suits YAML: a line whose following lines are indented deeper heads a
//! block, and a key followed by a sequence at its own indentation heads
//! that sequence.

use std::collections::BTreeSet;

use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{
    Id, Space, button, column, container, mouse_area, pin, responsive, row, scrollable, svg, text, text_editor,
};
use std::ops::Range;

use iced::advanced::text::highlighter::{self, Highlighter};
use iced::{Alignment, Color, Element, Length, Padding, Pixels};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style};

/// The advance of one character of the monospace font, as a share of the
/// font size (JetBrains Mono: 600 units of 1000).
const ADVANCE: f32 = 0.6;
/// Lines built above and below the visible ones in the gutter.
const OVERSCAN: usize = 8;

/// The colours of a YAML view: keys and comments. Values keep the text
/// colour whatever their type, and nothing is ember.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YamlColors {
    pub key: Color,
    pub comment: Color,
}

/// The parts of a YAML line that are coloured: the key before a colon,
/// and a comment. Byte ranges into the line.
pub fn yaml_spans(line: &str, colors: YamlColors) -> Vec<(Range<usize>, Color)> {
    let mut spans = Vec::new();
    let body = line.trim_start_matches(' ');
    let mut start = line.len() - body.len();
    // "- " starts a sequence item; the key, if any, comes after it.
    let mut rest = body;
    while let Some(item) = rest.strip_prefix("- ") {
        start += 2;
        rest = item;
    }
    if rest.starts_with('#') {
        spans.push((start..line.len(), colors.comment));
        return spans;
    }
    let mut quote: Option<char> = None;
    let mut key_end = None;
    let mut comment = None;
    let mut previous = ' ';
    for (at, c) in rest.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, ':') if key_end.is_none() => {
                let after = rest[at + 1..].chars().next();
                if after.is_none() || after == Some(' ') {
                    key_end = Some(at);
                }
            }
            (None, '#') if previous == ' ' => {
                comment = Some(at);
                break;
            }
            _ => {}
        }
        previous = c;
    }
    // A fold note ends the line; it is not a key even if it has a colon.
    if let Some(end) = key_end.filter(|end| *end > 0 && comment.is_none_or(|c| *end < c)) {
        spans.push((start..start + end, colors.key));
    }
    if let Some(at) = comment {
        spans.push((start + at..line.len(), colors.comment));
    }
    spans
}

/// Colours YAML line by line for the editor. It keeps no state between
/// lines, so a change anywhere costs only the lines redrawn.
pub struct YamlHighlighter {
    colors: YamlColors,
    line: usize,
}

impl Highlighter for YamlHighlighter {
    type Settings = YamlColors;
    type Highlight = Color;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Color)>;

    fn new(settings: &YamlColors) -> Self {
        Self { colors: *settings, line: 0 }
    }

    fn update(&mut self, settings: &YamlColors) {
        self.colors = *settings;
        self.line = 0;
    }

    fn change_line(&mut self, line: usize) {
        self.line = self.line.min(line);
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        self.line += 1;
        yaml_spans(line, self.colors).into_iter()
    }

    fn current_line(&self) -> usize {
        self.line
    }
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// For each line, the line after the last one of the block it heads, or
/// `None` when it heads no block. Blank lines belong to the block around
/// them, never to its end.
pub fn fold_regions(lines: &[String]) -> Vec<Option<usize>> {
    let mut ends = vec![None; lines.len()];
    for (index, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let own = indent(line);
        let item = line.trim_start().starts_with("- ");
        // A key with nothing after the colon may head a sequence written
        // at its own indentation.
        let heads_flush_sequence = !item && line.trim_end().ends_with(':');
        let mut last = index;
        for (next, other) in lines.iter().enumerate().skip(index + 1) {
            if other.trim().is_empty() {
                continue;
            }
            let depth = indent(other);
            let inside = depth > own || (heads_flush_sequence && depth == own && other.trim_start().starts_with("- "));
            if !inside {
                break;
            }
            last = next;
        }
        if last > index {
            ends[index] = Some(last + 1);
        }
    }
    ends
}

/// What the gutter shows beside a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// The line heads no block.
    None,
    /// The line heads a block that is shown.
    Open,
    /// The line heads a folded block.
    Folded,
}

/// A document in a code view: its text, which blocks are folded, and the
/// text as shown.
#[derive(Debug)]
pub struct CodeDoc {
    lines: Vec<String>,
    ends: Vec<Option<usize>>,
    folded: BTreeSet<usize>,
    /// The source line of each line shown.
    shown: Vec<usize>,
    content: text_editor::Content,
    /// The longest shown line, in characters.
    longest: usize,
}

impl Default for CodeDoc {
    fn default() -> Self {
        Self::new("")
    }
}

impl CodeDoc {
    pub fn new(source: &str) -> Self {
        let lines: Vec<String> = source.lines().map(str::to_string).collect();
        let mut doc = Self {
            ends: fold_regions(&lines),
            lines,
            folded: BTreeSet::new(),
            shown: Vec::new(),
            content: text_editor::Content::new(),
            longest: 0,
        };
        doc.render();
        doc
    }

    /// Replace the text, keeping folded the blocks whose first line is
    /// still there (the n-th line with that text stays folded).
    pub fn set_source(&mut self, source: &str) {
        let key = |lines: &[String], index: usize| {
            let nth = lines[..index].iter().filter(|l| **l == lines[index]).count();
            (lines[index].clone(), nth)
        };
        let kept: BTreeSet<(String, usize)> = self.folded.iter().map(|&i| key(&self.lines, i)).collect();
        self.lines = source.lines().map(str::to_string).collect();
        self.ends = fold_regions(&self.lines);
        self.folded =
            (0..self.lines.len()).filter(|&i| self.ends[i].is_some() && kept.contains(&key(&self.lines, i))).collect();
        self.render();
    }

    /// The whole text, folded blocks included.
    pub fn source(&self) -> String {
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }

    /// The text as shown: folded blocks are their first line and a note.
    pub fn shown_text(&self) -> String {
        self.content.text()
    }

    /// The number of lines shown.
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// The source line (from 0) of the `position`-th line shown.
    pub fn source_line(&self, position: usize) -> Option<usize> {
        self.shown.get(position).copied()
    }

    pub fn marker(&self, source_line: usize) -> Marker {
        match self.ends.get(source_line) {
            Some(Some(_)) if self.folded.contains(&source_line) => Marker::Folded,
            Some(Some(_)) => Marker::Open,
            _ => Marker::None,
        }
    }

    /// How many lines folding the block headed by `source_line` hides.
    pub fn hidden(&self, source_line: usize) -> usize {
        self.ends.get(source_line).copied().flatten().map_or(0, |end| end - source_line - 1)
    }

    /// Fold or unfold the block a line heads.
    pub fn toggle(&mut self, source_line: usize) {
        if self.marker(source_line) == Marker::None {
            return;
        }
        if !self.folded.remove(&source_line) {
            self.folded.insert(source_line);
        }
        self.render();
    }

    /// Fold or unfold the block the caret is in: the one its line heads,
    /// else the nearest one around it.
    pub fn fold_at_caret(&mut self, fold: bool) {
        let caret = self.content.cursor().position.line;
        let Some(mut line) = self.source_line(caret) else { return };
        loop {
            match self.marker(line) {
                Marker::Open if fold => return self.toggle_keeping_caret(line),
                Marker::Folded if !fold => return self.toggle_keeping_caret(line),
                _ => {}
            }
            // The block around this line: the nearest earlier line that
            // is indented less.
            let own = indent(&self.lines[line]);
            match (0..line).rev().find(|&at| !self.lines[at].trim().is_empty() && indent(&self.lines[at]) < own) {
                Some(parent) => line = parent,
                None => return,
            }
        }
    }

    /// Fold or unfold a block and leave the caret on its first line, so
    /// the next shortcut acts on the same block.
    fn toggle_keeping_caret(&mut self, source_line: usize) {
        self.toggle(source_line);
        if let Some(shown) = self.shown.iter().position(|&line| line == source_line) {
            self.move_caret(shown);
        }
    }

    /// Put the caret on a line of the text as shown, for tests and for
    /// opening a view at a place.
    pub fn move_caret(&mut self, shown_line: usize) {
        self.content.move_to(text_editor::Cursor {
            position: text_editor::Position { line: shown_line, column: 0 },
            selection: None,
        });
    }

    /// Fold every block below the top level, or unfold everything.
    pub fn fold_all(&mut self, fold: bool) {
        self.folded = if fold {
            (0..self.lines.len()).filter(|&i| self.ends[i].is_some() && indent(&self.lines[i]) == 0).collect()
        } else {
            BTreeSet::new()
        };
        self.render();
    }

    pub fn has_folds(&self) -> bool {
        !self.folded.is_empty()
    }

    /// The selected text, if any.
    pub fn selection(&self) -> Option<String> {
        self.content.selection()
    }

    /// Apply an action of the view unless it would change the text.
    /// Scrolling is not applied either: the view scrolls as a whole, see
    /// [`scroll_delta`].
    pub fn perform(&mut self, action: text_editor::Action) {
        if !action.is_edit() && !matches!(action, text_editor::Action::Scroll { .. }) {
            self.content.perform(action);
        }
    }

    fn render(&mut self) {
        self.shown.clear();
        let mut text = String::new();
        let mut index = 0;
        self.longest = 0;
        while index < self.lines.len() {
            self.shown.push(index);
            let mut line = self.lines[index].clone();
            let next = match self.ends[index] {
                Some(end) if self.folded.contains(&index) => {
                    let hidden = end - index - 1;
                    line.push_str(&format!("  \u{2026} {hidden} {}", if hidden == 1 { "line" } else { "lines" }));
                    end
                }
                _ => index + 1,
            };
            self.longest = self.longest.max(line.chars().count());
            text.push_str(&line);
            text.push('\n');
            index = next;
        }
        self.content = text_editor::Content::with_text(&text);
    }
}

/// The vertical distance a view should scroll for an editor action, in
/// pixels: the wheel over the text arrives as a scroll action in lines.
pub fn scroll_delta(action: &text_editor::Action) -> Option<f32> {
    match action {
        text_editor::Action::Scroll { lines } => Some(*lines as f32 * CODE_LINE_HEIGHT),
        _ => None,
    }
}

/// The lines of the gutter to build for a view `height` pixels tall
/// scrolled down by `offset`.
fn visible(offset: f32, height: f32, lines: usize) -> std::ops::Range<usize> {
    let first = (offset.max(0.0) / CODE_LINE_HEIGHT).floor() as usize;
    let count = (height / CODE_LINE_HEIGHT).ceil() as usize + 1;
    first.saturating_sub(OVERSCAN).min(lines)..(first + count + OVERSCAN).min(lines)
}

/// The widget id of the editor of [`code_editor`], to give it the keyboard.
pub const EDITOR_ID: &str = "code-editor";

/// An editor for YAML: the same face and colours as [`code_view`], but
/// the text can be changed. It scrolls by itself and wraps nothing. The
/// application holds the content and applies the actions it reports.
pub fn code_editor<'a, M: Clone + 'a>(
    theme: &'a Theme,
    content: &'a text_editor::Content,
    on_action: impl Fn(text_editor::Action) -> M + 'a,
) -> Element<'a, M> {
    let colors = YamlColors { key: theme.color(T::SyntaxKey), comment: theme.color(T::TextMuted) };
    text_editor(content)
        .id(EDITOR_ID)
        .font(font::MONO)
        .size(MONO)
        .line_height(LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)))
        .padding(Padding::from([SPACE_2, SPACE_3]))
        .wrapping(Wrapping::None)
        .height(Length::Fill)
        .on_action(on_action)
        .style(style::code(theme))
        .highlight_with::<YamlHighlighter>(colors, |color, _| highlighter::Format { color: Some(*color), font: None })
        .into()
}

/// A code view of `doc`. `offset` is the vertical scroll offset last
/// reported through `on_scroll`; `id` names the scrolling body, for
/// scroll operations. `on_toggle` gets the source line whose marker was
/// pressed, `on_wheel` the pixels to scroll when the wheel turns over the
/// gutter.
#[allow(clippy::too_many_arguments)]
pub fn code_view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    doc: &'a CodeDoc,
    syntax: &'a str,
    id: Id,
    offset: f32,
    on_action: impl Fn(text_editor::Action) -> M + Clone + 'a,
    on_toggle: impl Fn(usize) -> M + Clone + 'a,
    on_scroll: impl Fn(f32) -> M + Clone + 'a,
    on_wheel: impl Fn(f32) -> M + Clone + 'a,
) -> Element<'a, M> {
    // Keys in their own colour, comments muted, values plain: YAML is the
    // only syntax so far, and anything else is shown without colours.
    let colors = YamlColors { key: theme.color(T::SyntaxKey), comment: theme.color(T::TextMuted) };
    let coloured = syntax == "yaml";
    let gutter_width = CODE_NUMBERS_WIDTH + CODE_FOLD_WIDTH;
    let body = responsive(move |size| {
        let text_height = doc.len() as f32 * CODE_LINE_HEIGHT + 2.0 * SPACE_2;
        let text_width = doc.longest as f32 * MONO * ADVANCE + 2.0 * SPACE_3;
        let editor = text_editor(&doc.content)
            .font(font::MONO)
            .size(MONO)
            .line_height(LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)))
            .padding(Padding::from([SPACE_2, SPACE_3]))
            .wrapping(Wrapping::None)
            .height(Length::Fixed(text_height.max(size.height)))
            .on_action(on_action.clone())
            .style(style::selectable(theme));
        let editor: Element<'a, M> = if coloured {
            editor
                .highlight_with::<YamlHighlighter>(colors, |color, _| highlighter::Format {
                    color: Some(*color),
                    font: None,
                })
                .into()
        } else {
            editor.into()
        };
        let on_scroll = on_scroll.clone();
        let code = scrollable(container(editor).width(Length::Fixed(text_width.max(size.width - gutter_width))))
            .id(id.clone())
            .direction(crate::scroll::both())
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(move |viewport| on_scroll(viewport.absolute_offset().y))
            .style(style::scroll(theme));

        // The gutter does not scroll sideways. It is drawn for the lines
        // in view and shifted by what the body has scrolled.
        let range = visible(offset, size.height, doc.len());
        let top = SPACE_2 + range.start as f32 * CODE_LINE_HEIGHT - offset.max(0.0);
        let mut lines = column![];
        for position in range {
            let Some(source_line) = doc.source_line(position) else { break };
            let number =
                container(text(source_line + 1).size(UI_SMALL).font(font::MONO).color(theme.color(T::TextMuted)))
                    .width(CODE_NUMBERS_WIDTH)
                    .align_right(CODE_NUMBERS_WIDTH);
            let marker: Element<'a, M> = match doc.marker(source_line) {
                Marker::None => Space::new().width(FOLD_MARKER).into(),
                marker => {
                    let folded = marker == Marker::Folded;
                    let glyph = svg(if folded { Icon::ChevronRight } else { Icon::ChevronDown }.handle())
                        .width(ICON_XS)
                        .height(ICON_XS)
                        .style(style::fold_glyph(theme, folded));
                    button(container(glyph).center(Length::Fill))
                        .width(FOLD_MARKER)
                        .height(FOLD_MARKER)
                        .padding(0)
                        .style(style::fold_marker(theme))
                        .on_press(on_toggle(source_line))
                        .into()
                }
            };
            lines = lines.push(
                row![number, container(marker).center_x(CODE_FOLD_WIDTH)]
                    .height(CODE_LINE_HEIGHT)
                    .align_y(Alignment::Center),
            );
        }
        let on_wheel = on_wheel.clone();
        let gutter = mouse_area(
            container(pin(lines).y(top))
                .width(gutter_width)
                .height(Length::Fill)
                .clip(true)
                .style(style::code_gutter(theme)),
        )
        .on_scroll(move |delta| {
            on_wheel(match delta {
                iced::mouse::ScrollDelta::Lines { y, .. } => -y * 3.0 * CODE_LINE_HEIGHT,
                iced::mouse::ScrollDelta::Pixels { y, .. } => -y,
            })
        });
        row![gutter, code].into()
    });
    container(body)
        .padding(BORDER_WIDTH)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::code_frame(theme))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = "\
apiVersion: v1
kind: Pod
metadata:
  name: web
  labels:
    app: web
    tier: front

  finalizers:
  - one
  - two
spec:
  containers:
  - name: web
    image: web:1
    env:
    - name: A
      value: b
  - name: proxy
status:
  phase: Running
";

    fn lines() -> Vec<String> {
        YAML.lines().map(str::to_string).collect()
    }

    #[test]
    fn blocks_follow_the_indentation() {
        let ends = fold_regions(&lines());
        let end = |text: &str| ends[lines().iter().position(|l| l == text).unwrap()];
        assert_eq!(end("apiVersion: v1"), None);
        assert_eq!(end("metadata:"), Some(11), "up to the next top-level key");
        assert_eq!(end("  labels:"), Some(7), "the blank line after it is not part of the block");
        assert_eq!(end("  finalizers:"), Some(11), "a sequence written at the key's indentation");
        assert_eq!(end("  - one"), None);
        assert_eq!(end("spec:"), Some(19));
        assert_eq!(end("  containers:"), Some(19));
        assert_eq!(end("  - name: web"), Some(18), "an item ends where the next one starts");
        assert_eq!(end("    env:"), Some(18));
        assert_eq!(end("    - name: A"), Some(18));
        assert_eq!(end("  - name: proxy"), None);
        assert_eq!(end("status:"), Some(21));
        assert_eq!(end("  phase: Running"), None);
    }

    #[test]
    fn folding_hides_a_block_and_keeps_the_line_numbers() {
        let mut doc = CodeDoc::new(YAML);
        assert_eq!(doc.len(), 21);
        assert_eq!(doc.source(), YAML);
        assert_eq!(doc.shown_text(), YAML);
        assert_eq!(doc.marker(2), Marker::Open);
        assert_eq!(doc.marker(0), Marker::None);

        doc.toggle(2); // metadata:
        assert_eq!(doc.marker(2), Marker::Folded);
        assert_eq!(doc.hidden(2), 8);
        assert_eq!(doc.len(), 13);
        assert!(doc.shown_text().contains("metadata:  \u{2026} 8 lines\nspec:\n"), "{}", doc.shown_text());
        // The line after the fold keeps its real number.
        assert_eq!(doc.source_line(3), Some(11));
        assert_eq!(doc.source(), YAML, "copying everything still gives the whole text");

        // A line that heads nothing cannot be folded.
        doc.toggle(0);
        assert_eq!(doc.len(), 13);

        // Folding inside a folded block shows once the outer one opens.
        doc.toggle(4); // labels, hidden right now
        doc.toggle(2);
        assert_eq!(doc.marker(4), Marker::Folded);
        assert!(doc.shown_text().contains("  labels:  \u{2026} 2 lines\n"));
        assert_eq!(doc.len(), 19);

        doc.fold_all(true);
        assert_eq!(doc.shown_text().lines().count(), 5);
        assert!(doc.has_folds());
        doc.fold_all(false);
        assert_eq!(doc.shown_text(), YAML);
    }

    #[test]
    fn folds_survive_a_new_version_of_the_text() {
        let mut doc = CodeDoc::new(YAML);
        doc.toggle(11); // spec:
        doc.toggle(4); // labels:
        let changed =
            YAML.replace("  name: web\n", "  name: web\n  namespace: shop\n").replace("  labels:\n", "  tags:\n");
        doc.set_source(&changed);
        let spec = changed.lines().position(|l| l == "spec:").unwrap();
        assert_eq!(doc.marker(spec), Marker::Folded, "found again one line further down");
        assert_eq!(doc.folded.len(), 1, "the block whose first line is gone is unfolded");
        assert_eq!(doc.source(), changed);
    }

    #[test]
    fn keys_and_comments_are_coloured_values_are_not() {
        let key = Color::from_rgb(0.0, 0.0, 1.0);
        let comment = Color::from_rgb(0.5, 0.5, 0.5);
        let colors = YamlColors { key, comment };
        let spans = |line: &str| -> Vec<(String, Color)> {
            yaml_spans(line, colors).into_iter().map(|(range, color)| (line[range].to_string(), color)).collect()
        };
        assert_eq!(spans("kind: Pod"), [("kind".to_string(), key)]);
        assert_eq!(spans("  labels:"), [("labels".to_string(), key)]);
        assert_eq!(spans("  - name: web"), [("name".to_string(), key)]);
        assert_eq!(spans("    - - nested: 1"), [("nested".to_string(), key)]);
        assert_eq!(spans("  app.kubernetes.io/name: db"), [("app.kubernetes.io/name".to_string(), key)]);
        // A colon inside a value or a quoted string is not a key's colon.
        assert_eq!(spans("  image: registry:5000/web:1.2"), [("image".to_string(), key)]);
        assert_eq!(spans("  - \"a: b\""), []);
        assert_eq!(spans("  - registry:5000/web"), []);
        assert_eq!(spans("  - plain value"), []);
        // Comments, alone or after a value; a # inside a value is not one.
        assert_eq!(spans("# a note"), [("# a note".to_string(), comment)]);
        assert_eq!(spans("  port: 80 # http"), [("port".to_string(), key), ("# http".to_string(), comment)]);
        assert_eq!(spans("  colour: a#b"), [("colour".to_string(), key)]);
        // The note of a folded block is not coloured as a key.
        assert_eq!(spans("metadata:  \u{2026} 8 lines"), [("metadata".to_string(), key)]);
    }

    #[test]
    fn the_block_at_the_caret_folds_and_unfolds() {
        let mut doc = CodeDoc::new(YAML);
        // The caret on a line inside "labels" folds labels; again from
        // there, the block around it.
        doc.move_caret(5); // "    app: web"
        doc.fold_at_caret(true);
        assert_eq!(doc.marker(4), Marker::Folded);
        doc.move_caret(4);
        doc.fold_at_caret(true);
        assert_eq!(doc.marker(2), Marker::Folded, "labels is folded already: its parent folds");
        doc.move_caret(2);
        doc.fold_at_caret(false);
        assert_eq!(doc.marker(2), Marker::Open);
        assert_eq!(doc.marker(4), Marker::Folded, "the inner fold is kept");
        // On a line that is in no block nothing happens.
        doc.move_caret(0);
        doc.fold_at_caret(true);
        assert_eq!(doc.folded.len(), 1);
    }

    #[test]
    fn only_the_gutter_lines_in_view_are_built() {
        assert_eq!(visible(0.0, 180.0, 1000), 0..19);
        assert_eq!(visible(18.0 * 500.0, 180.0, 1000), 492..519);
        assert_eq!(visible(18.0 * 5000.0, 180.0, 10), 10..10);
        assert_eq!(scroll_delta(&text_editor::Action::Scroll { lines: 3 }), Some(54.0));
        assert_eq!(scroll_delta(&text_editor::Action::SelectAll), None);
    }
}
