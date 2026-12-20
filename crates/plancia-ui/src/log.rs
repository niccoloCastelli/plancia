//! The log viewer: lines in the monospace face, one per row, as many as
//! there are without costing more than the ones in view.
//!
//! Like the table it keeps no state: the application holds the scroll
//! offset it reports and hands it back. Lines are not wrapped and the view
//! scrolls sideways, unless `wrap` is set: then the last
//! [`WRAPPED_LINES`] lines are laid out whole, since wrapped lines have
//! no height that is known before they are drawn.
//!
//! The text can be selected. iced has no selectable text outside its
//! editor, and an editor over ten thousand lines that change all the time
//! would lay them all out again and again, so the view does it itself: a
//! line reports where the pointer pressed or dragged in it as a [`Pick`]
//! (the line and the byte offset in [`Line::whole`]), the application
//! keeps the selection and hands each line its selected range back, which
//! is filled with the `selection` colour. Only the lines in view take
//! part, so a long log costs nothing more.

use std::borrow::Cow;

use std::ops::Range;

use iced::advanced::mouse::click::{self, Click};
use iced::advanced::text::Paragraph as _;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::text::{LineHeight, Shaping, Wrapping};
use iced::widget::{Id, Space, column, container, responsive, rich_text, scrollable, span};
use iced::{Element, Event, Length, Padding, Point, Rectangle, Size, Vector};

use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style};

/// How many of the last lines show while lines are wrapped.
pub const WRAPPED_LINES: usize = 500;
/// Lines built above and below the visible ones.
const OVERSCAN: usize = 10;
/// The advance of a character of the monospace face, as a share of its size.
const ADVANCE: f32 = 0.6;

/// One line of a log, as it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Line<'a> {
    /// The time of day the line was written, when times show.
    pub clock: Option<&'a str>,
    /// Where the line comes from, when several logs are read together.
    pub source: Option<Cow<'a, str>>,
    pub text: &'a str,
}

/// What a scroll of the view reports: the vertical offset, the height of
/// what shows, and whether the end of the log is in view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scrolled {
    pub offset: f32,
    pub viewport: f32,
    pub at_end: bool,
}

/// The lines to build for a viewport `height` pixels tall scrolled down by
/// `offset`, out of `lines`.
pub fn visible(offset: f32, height: f32, lines: usize) -> std::ops::Range<usize> {
    let total = lines as f32 * CODE_LINE_HEIGHT;
    let offset = offset.clamp(0.0, (total - height).max(0.0));
    let first = (offset / CODE_LINE_HEIGHT).floor() as usize;
    let count = (height / CODE_LINE_HEIGHT).ceil() as usize + 1;
    first.saturating_sub(OVERSCAN).min(lines)..(first + count + OVERSCAN).min(lines)
}

impl Line<'_> {
    /// The line as it reads on screen and as it is copied: the time, the
    /// source and the text, a space between them. A [`Pick`] and a
    /// selected range count bytes of this.
    pub fn whole(&self) -> String {
        let mut whole = String::new();
        for part in [self.clock, self.source.as_deref()].into_iter().flatten() {
            whole.push_str(part);
            whole.push(' ');
        }
        whole.push_str(self.text);
        whole
    }
}

/// What the pointer did to the text of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickKind {
    /// A press: the selection starts here.
    Press,
    /// A press with Shift held, or a move while the button is down: the
    /// selection reaches to here.
    Extend,
    /// A double click: the word here.
    Word,
    /// A triple click: the whole line.
    Line,
}

/// A place in the text the pointer chose: the line by its position in the
/// view, and the byte offset in [`Line::whole`], on a character boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub line: usize,
    pub offset: usize,
    pub kind: PickKind,
}

/// What a view tells the application about the selection, and what it is
/// told back.
pub struct Selecting<'a, M> {
    /// The selected bytes of the line at a position, if any are.
    pub range: Box<dyn Fn(usize) -> Option<Range<usize>> + 'a>,
    /// The button is down after a press in the text: moves extend.
    pub dragging: bool,
    pub on_pick: Box<dyn Fn(Pick) -> M + 'a>,
    /// The button was released while `dragging`.
    pub on_release: M,
}

/// The byte range of the word around `offset` in `text`: letters, digits
/// and what holds names and paths together. Between words, the one
/// character there.
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let wordy = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '@');
    let offset = floor_boundary(text, offset);
    let at = text[offset..].chars().next().filter(|c| wordy(*c)).map(|_| offset).or_else(|| {
        // Just after a word: the click was on its last half character.
        text[..offset].chars().next_back().filter(|c| wordy(*c)).map(|c| offset - c.len_utf8())
    });
    let Some(at) = at else {
        let end = text[offset..].chars().next().map_or(offset, |c| offset + c.len_utf8());
        return offset..end;
    };
    let start = text[..at].char_indices().rev().take_while(|(_, c)| wordy(*c)).last().map_or(at, |(i, _)| i);
    let end = text[at..].char_indices().find(|(_, c)| !wordy(*c)).map_or(text.len(), |(i, _)| at + i);
    start..end
}

/// The last character boundary of `text` at or before `offset`.
pub fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The byte of `text` nearest to `point`, when it is laid out as a line
/// of the view `width` wide (which only matters while lines wrap).
fn offset_at(text: &str, wrap: bool, width: f32, point: Point) -> usize {
    type Paragraph = <iced::Renderer as iced::advanced::text::Renderer>::Paragraph;
    let paragraph = Paragraph::with_text(iced::advanced::Text {
        content: text,
        bounds: Size::new(if wrap { width } else { f32::INFINITY }, f32::INFINITY),
        size: MONO.into(),
        line_height: LineHeight::Absolute(CODE_LINE_HEIGHT.into()),
        font: font::MONO,
        align_x: iced::advanced::text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: if wrap { Wrapping::WordOrGlyph } else { Wrapping::None },
    });
    let bounds = paragraph.min_bounds();
    // Left of the text is its start, right of it or under it its end.
    let point = Point::new(point.x.max(0.0), point.y.clamp(0.0, (bounds.height - 1.0).max(0.0)));
    match paragraph.hit_test(point) {
        Some(hit) => floor_boundary(text, hit.cursor()),
        None => text.len(),
    }
}

/// A view of `lines` lines. `line` returns one of them and is only called
/// for those in view; `longest` is the length in characters of the longest
/// line, source and time included, which sets how far the view scrolls
/// sideways. `id` names the scrolling body, so the application can keep it
/// at the end while it follows the log. With `selecting` the text can be
/// selected with the pointer.
#[allow(clippy::too_many_arguments)]
pub fn log_view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    lines: usize,
    line: impl Fn(usize) -> Line<'a> + 'a,
    longest: usize,
    wrap: bool,
    offset: f32,
    id: Id,
    on_scroll: impl Fn(Scrolled) -> M + Clone + 'a,
    selecting: Option<Selecting<'a, M>>,
) -> Element<'a, M> {
    let (range, dragging, on_pick, on_release) = match selecting {
        Some(Selecting { range, dragging, on_pick, on_release }) => {
            (Some(range), dragging, Some(std::rc::Rc::new(on_pick)), Some(on_release))
        }
        None => (None, false, None, None),
    };
    let draw = move |at: usize, wrap: bool| -> Element<'a, M> {
        let shown = line(at);
        let whole = shown.whole();
        // The parts in their colours, cut where the selection starts and ends.
        let clock = shown.clock.map_or(0, |clock| clock.len() + 1);
        let source = clock + shown.source.as_ref().map_or(0, |source| source.len() + 1);
        let selected = range
            .as_ref()
            .and_then(|range| range(at))
            .map(|selected| floor_boundary(&whole, selected.start)..floor_boundary(&whole, selected.end));
        let mut cuts = vec![0, clock, source, whole.len()];
        cuts.extend(selected.iter().flat_map(|selected| [selected.start, selected.end]));
        cuts.sort_unstable();
        cuts.dedup();
        let spans: Vec<_> = cuts
            .windows(2)
            .map(|cut| {
                let token = if cut[0] < clock {
                    T::TextMuted
                } else if cut[0] < source {
                    T::AccentText
                } else {
                    T::Text
                };
                let inside =
                    selected.as_ref().is_some_and(|selected| selected.start <= cut[0] && cut[1] <= selected.end);
                span::<(), _>(whole[cut[0]..cut[1]].to_string())
                    .color(theme.color(token))
                    .background_maybe(inside.then(|| theme.color(T::Selection)))
            })
            .collect();
        let text = rich_text(spans)
            .size(MONO)
            .font(font::MONO)
            .line_height(LineHeight::Absolute(CODE_LINE_HEIGHT.into()))
            .wrapping(if wrap { Wrapping::WordOrGlyph } else { Wrapping::None })
            .width(if wrap { Length::Fill } else { Length::Shrink });
        Element::new(Row {
            content: text.into(),
            whole,
            parts: [0..clock.saturating_sub(1), clock..source.saturating_sub(1).max(clock)],
            text: source,
            line: at,
            wrap,
            dragging,
            on_pick: on_pick.clone(),
        })
    };
    let padding = Padding::from([SPACE_2, SPACE_3]);
    let body = responsive(move |size| {
        let on_scroll = on_scroll.clone();
        let report = move |viewport: scrollable::Viewport| {
            let (offset, height) = (viewport.absolute_offset().y, viewport.bounds().height);
            on_scroll(Scrolled {
                offset,
                viewport: height,
                at_end: offset + height >= viewport.content_bounds().height - 2.0,
            })
        };
        if wrap {
            let first = lines.saturating_sub(WRAPPED_LINES);
            let content = column((first..lines).map(|at| draw(at, true))).padding(padding).width(Length::Fill);
            return scrollable(content)
                .id(id.clone())
                .direction(crate::scroll::vertical())
                .width(Length::Fill)
                .height(Length::Fill)
                .on_scroll(report)
                .style(style::scroll(theme))
                .into();
        }
        let range = visible(offset, size.height, lines);
        let above = range.start as f32 * CODE_LINE_HEIGHT;
        let below = (lines - range.end) as f32 * CODE_LINE_HEIGHT;
        let mut content = column![Space::new().height(above)];
        for at in range {
            content = content.push(draw(at, false));
        }
        let width = (longest as f32 * MONO * ADVANCE + 2.0 * SPACE_3).max(size.width);
        let content = container(content.push(Space::new().height(below))).padding(padding).width(width);
        scrollable(content)
            .id(id.clone())
            .direction(crate::scroll::both())
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(report)
            .style(style::scroll(theme))
            .into()
    });
    let framed = container(body).width(Length::Fill).height(Length::Fill).style(style::code_frame(theme));
    match on_release {
        Some(on_release) => Element::new(Released { content: framed.into(), dragging, on_release }),
        None => framed.into(),
    }
}

/// What a line calls with a pick; every line in view shares it.
type OnPick<'a, M> = std::rc::Rc<Box<dyn Fn(Pick) -> M + 'a>>;

/// One line of the view, which reports where the pointer pressed in its
/// text and, while the button is down, where it moved to.
struct Row<'a, M> {
    content: Element<'a, M>,
    whole: String,
    /// Where the time and the source are in `whole`, and where the text
    /// starts: each is a text of its own to whoever reads the screen.
    parts: [Range<usize>; 2],
    text: usize,
    line: usize,
    wrap: bool,
    dragging: bool,
    /// Without it the text is only shown.
    on_pick: Option<OnPick<'a, M>>,
}

/// What a line remembers: the last click, to tell a double and a triple
/// click, and whether Shift is held.
#[derive(Default)]
struct RowState {
    click: Option<Click>,
    shift: bool,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Row<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<RowState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(RowState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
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
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let Some(on_pick) = &self.on_pick else { return };
        let state = tree.state.downcast_mut::<RowState>();
        if let Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)) = event {
            state.shift = modifiers.shift();
            return;
        }
        let bounds = layout.bounds();
        // The line is as tall as its text and as wide as the view: a
        // press right of a short line is a press at its end.
        let Some(position) = cursor.position().filter(|position| {
            viewport.contains(*position) && position.y >= bounds.y && position.y < bounds.y + bounds.height
        }) else {
            return;
        };
        let offset = || offset_at(&self.whole, self.wrap, bounds.width, position - Vector::new(bounds.x, bounds.y));
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let click = Click::new(position, mouse::Button::Left, state.click);
                let kind = match click.kind() {
                    click::Kind::Single if state.shift => PickKind::Extend,
                    click::Kind::Single => PickKind::Press,
                    click::Kind::Double => PickKind::Word,
                    click::Kind::Triple => PickKind::Line,
                };
                state.click = Some(click);
                shell.publish(on_pick(Pick { line: self.line, offset: offset(), kind }));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if self.dragging => {
                shell.publish(on_pick(Pick { line: self.line, offset: offset(), kind: PickKind::Extend }));
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if self.on_pick.is_some() && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        // The spans are one paragraph; the time, the source and the text
        // are told apart here, as the three texts they are.
        for part in self.parts.iter().filter(|part| !part.is_empty()) {
            operation.text(None, layout.bounds(), &self.whole[part.clone()]);
        }
        operation.text(None, layout.bounds(), &self.whole[self.text..]);
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }
}

/// Wraps the view to hear the button released: over the view, where a
/// press and its release may come together, and wherever the pointer is
/// by then while the button is down after a press in the text.
struct Released<'a, M> {
    content: Element<'a, M>,
    dragging: bool,
    on_release: M,
}

impl<M: Clone> Widget<M, iced::Theme, iced::Renderer> for Released<'_, M> {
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
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        // After the lines: the release of a click follows its press.
        if matches!(event, Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)))
            && (self.dragging || cursor.is_over(layout.bounds()))
        {
            shell.publish(self.on_release.clone());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_lines_in_view_are_built() {
        // 10,000 lines of 18 px in 360 px: 20 in view, one more, ten on each side.
        assert_eq!(visible(0.0, 360.0, 10_000), 0..31);
        assert_eq!(visible(18.0 * 5000.0, 360.0, 10_000), 4990..5031);
        // At the end, and with an offset left from a longer log.
        assert_eq!(visible(1.0e9, 360.0, 10_000), 9970..10_000);
        assert_eq!(visible(0.0, 360.0, 3), 0..3);
        assert_eq!(visible(50.0, 360.0, 0), 0..0);
    }
    #[test]
    fn a_line_reads_as_time_source_and_text_and_words_are_found() {
        let line = Line { clock: Some("10:00:00"), source: Some("web-a".into()), text: "GET /cart 500" };
        assert_eq!(line.whole(), "10:00:00 web-a GET /cart 500");
        assert_eq!(Line { clock: None, source: None, text: "ok" }.whole(), "ok");

        let text = "pod web-7d9f/main failed: caf\u{e9} 500";
        assert_eq!(&text[word_at(text, 0)], "pod");
        assert_eq!(&text[word_at(text, 3)], "pod", "just after a word is still the word");
        assert_eq!(&text[word_at(text, 6)], "web-7d9f/main", "names and paths hold together");
        assert_eq!(&text[word_at(text, 27)], "caf\u{e9}");
        assert_eq!(&text[word_at(text, text.len())], "500");
        assert_eq!(word_at("a  b", 2), 2..3, "between words: the one character");
        assert_eq!(word_at("", 0), 0..0);
        // An offset inside a character goes back to its start.
        assert_eq!(floor_boundary("caf\u{e9}", 4), 3);
        assert_eq!(floor_boundary("abc", 9), 3);
    }
}
