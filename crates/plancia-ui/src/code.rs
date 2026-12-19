//! A read-only code view: text that can be selected and copied, with line
//! numbers, sideways scrolling for long lines, and blocks that fold.
//!
//! The application keeps a [`CodeDoc`] per document and a scroll offset,
//! and forwards what the view reports. Folding goes by indentation, which
//! suits YAML: a line whose following lines are indented deeper heads a
//! block, and a key followed by a sequence at its own indentation heads
//! that sequence.

use std::collections::BTreeSet;

use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{
    Id, Space, button, column, container, mouse_area, pin, responsive, row, scrollable, svg, text, text_editor,
};
use iced::{Alignment, Element, Length, Padding, Pixels};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme, ThemeKind};
use crate::typography::*;
use crate::{font, style};

/// The advance of one character of the monospace font, as a share of the
/// font size (JetBrains Mono: 600 units of 1000).
const ADVANCE: f32 = 0.6;
/// Lines built above and below the visible ones in the gutter.
const OVERSCAN: usize = 8;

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
    let highlight = match theme.kind {
        ThemeKind::Dark => iced::highlighter::Theme::Base16Ocean,
        ThemeKind::Light => iced::highlighter::Theme::InspiredGitHub,
    };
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
            .highlight(syntax, highlight)
            .style(style::selectable(theme));
        let on_scroll = on_scroll.clone();
        let rail = || Scrollbar::new().width(8).scroller_width(8).margin(2);
        let code = scrollable(container(editor).width(Length::Fixed(text_width.max(size.width - gutter_width))))
            .id(id.clone())
            .direction(Direction::Both { vertical: rail(), horizontal: rail() })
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
    fn only_the_gutter_lines_in_view_are_built() {
        assert_eq!(visible(0.0, 180.0, 1000), 0..19);
        assert_eq!(visible(18.0 * 500.0, 180.0, 1000), 492..519);
        assert_eq!(visible(18.0 * 5000.0, 180.0, 10), 10..10);
        assert_eq!(scroll_delta(&text_editor::Action::Scroll { lines: 3 }), Some(54.0));
        assert_eq!(scroll_delta(&text_editor::Action::SelectAll), None);
    }
}
