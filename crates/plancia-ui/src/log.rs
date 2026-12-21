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
//!
//! A line can carry [`Mark`]s: parts of its text in a colour of their own
//! (the level of a line, the names of its fields) or on a ground (what a
//! highlight found), and a ground for the whole line, which reaches from
//! edge to edge of the view.

use std::borrow::Cow;

use std::ops::Range;

use iced::advanced::Renderer as _;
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
    pub clock: Option<Cow<'a, str>>,
    /// Where the line comes from, when several logs are read together.
    pub source: Option<Cow<'a, str>>,
    pub text: Cow<'a, str>,
    /// Parts of the text that are drawn differently.
    pub marks: Vec<Mark>,
    /// The ground under the whole line, from edge to edge of the view.
    pub ground: Option<T>,
}

/// A part of the text of a line, as bytes of [`Line::text`], and how it
/// is drawn. Where marks lie over each other, the first one that says a
/// colour gives the colour and the first that says a ground the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub range: Range<usize>,
    /// The colour of the text; the usual one without.
    pub color: Option<T>,
    /// The fill behind the text; none without.
    pub ground: Option<T>,
}

impl<'a> Line<'a> {
    /// A line of plain text.
    pub fn plain(clock: Option<&'a str>, source: Option<Cow<'a, str>>, text: impl Into<Cow<'a, str>>) -> Self {
        Self { clock: clock.map(Cow::Borrowed), source, text: text.into(), marks: Vec::new(), ground: None }
    }
}

/// What a scroll of the view reports: the vertical offset, the height of
/// what shows, and whether the end of the log is in view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scrolled {
    pub offset: f32,
    /// How far the view is scrolled sideways.
    pub sideways: f32,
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
        for part in [self.clock.as_deref(), self.source.as_deref()].into_iter().flatten() {
            whole.push_str(part);
            whole.push(' ');
        }
        whole.push_str(&self.text);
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
    /// How far the view is scrolled sideways, as last reported.
    pub sideways: f32,
    /// Where the selection reaches now, as a line of the view and a byte
    /// of it: a pick of the same place is not told again.
    pub reach: Option<(usize, usize)>,
    /// How fast the view scrolls by itself while the pointer is held at
    /// or past an edge with the button down, sideways and down (negative
    /// to the left and up), as the application was last told.
    pub scrolling: (i8, i8),
    /// The pointer came to an edge, went further past it, or came back:
    /// the view should now scroll this fast. The application scrolls on
    /// a timer of its own, so the view moves while the pointer is still.
    pub on_scrolling: Box<dyn Fn((i8, i8)) -> M + 'a>,
    /// The right button was pressed in the view, at this point counted
    /// from its corner: the place for a context menu. The selection
    /// stays as it is.
    pub on_context: Option<Box<dyn Fn(Point) -> M + 'a>>,
}

/// The edge of the view where a drag starts to scroll it, and how far
/// past it the pointer goes for each step of speed.
pub const EDGE: f32 = 16.0;
pub const EDGE_STEP: f32 = 24.0;
/// The fastest the view scrolls by itself, in steps.
pub const EDGE_FASTEST: i8 = 8;

/// How fast a view with these bounds scrolls by itself with the pointer
/// at `point` and the button down: nothing inside, one step within
/// [`EDGE`] of an edge, and one more for every [`EDGE_STEP`] past it.
/// Wrapped lines do not scroll sideways.
pub fn edge_speed(point: Point, bounds: Rectangle, wrap: bool) -> (i8, i8) {
    let along = |at: f32, start: f32, length: f32| -> i8 {
        let (before, after) = (start + EDGE - at, at - (start + length - EDGE));
        let past = before.max(after);
        if past <= 0.0 {
            return 0;
        }
        let speed = (1.0 + ((past - EDGE).max(0.0) / EDGE_STEP).floor()).min(f32::from(EDGE_FASTEST)) as i8;
        if before > after { -speed } else { speed }
    };
    (if wrap { 0 } else { along(point.x, bounds.x, bounds.width) }, along(point.y, bounds.y, bounds.height))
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
    let line = std::rc::Rc::new(line);
    let (range, dragging, on_pick, edge) = match selecting {
        Some(Selecting {
            range,
            dragging,
            on_pick,
            on_release,
            sideways,
            reach,
            scrolling,
            on_scrolling,
            on_context,
        }) => {
            let on_pick: OnPick<'a, M> = std::rc::Rc::new(on_pick);
            // The place in the text under a point of the view, for the
            // pointer at or past an edge, where no line hears it. Lines
            // that wrap have no height known here: they are left out.
            let at_point: Option<AtPoint<'a>> = (!wrap && lines > 0).then(|| {
                let line = line.clone();
                Box::new(move |point: Point, view: Size| {
                    let furthest = (lines as f32 * CODE_LINE_HEIGHT + 2.0 * SPACE_2 - view.height).max(0.0);
                    let down = point.y + offset.clamp(0.0, furthest) - SPACE_2;
                    let at = ((down / CODE_LINE_HEIGHT).floor().max(0.0) as usize).min(lines - 1);
                    let along = Point::new(point.x + sideways - SPACE_3, CODE_LINE_HEIGHT / 2.0);
                    let offset = offset_at(&line(at).whole(), false, f32::INFINITY, along);
                    Some(Pick { line: at, offset, kind: PickKind::Extend })
                }) as AtPoint<'a>
            });
            let edge = Edge {
                dragging,
                wrap,
                reach,
                scrolling,
                on_release,
                on_scrolling,
                on_pick: on_pick.clone(),
                at_point,
                on_context,
            };
            (Some(range), dragging, Some(on_pick), Some(edge))
        }
        None => (None, false, None, None),
    };
    let draw = move |at: usize, wrap: bool| -> Element<'a, M> {
        let shown = line(at);
        let whole = shown.whole();
        // The parts in their colours, cut where the selection starts and ends.
        let clock = shown.clock.as_ref().map_or(0, |clock| clock.len() + 1);
        let source = clock + shown.source.as_ref().map_or(0, |source| source.len() + 1);
        let selected = range
            .as_ref()
            .and_then(|range| range(at))
            .map(|selected| floor_boundary(&whole, selected.start)..floor_boundary(&whole, selected.end));
        // The marks count bytes of the text: here they count the line.
        let marks: Vec<(Range<usize>, Option<T>, Option<T>)> = shown
            .marks
            .iter()
            .map(|mark| {
                let at = |byte: usize| floor_boundary(&whole, source + byte);
                (at(mark.range.start)..at(mark.range.end), mark.color, mark.ground)
            })
            .filter(|(range, ..)| !range.is_empty())
            .collect();
        let mut cuts = vec![0, clock, source, whole.len()];
        cuts.extend(selected.iter().flat_map(|selected| [selected.start, selected.end]));
        cuts.extend(marks.iter().flat_map(|(range, ..)| [range.start, range.end]));
        cuts.sort_unstable();
        cuts.dedup();
        let spans: Vec<_> = cuts
            .windows(2)
            .map(|cut| {
                let over = || marks.iter().filter(|(range, ..)| range.start <= cut[0] && cut[1] <= range.end);
                let token = if cut[0] < clock {
                    T::TextMuted
                } else if cut[0] < source {
                    T::AccentText
                } else {
                    over().find_map(|(_, color, _)| *color).unwrap_or(T::Text)
                };
                let inside =
                    selected.as_ref().is_some_and(|selected| selected.start <= cut[0] && cut[1] <= selected.end);
                // The selection shows over a highlight.
                let ground = if inside { Some(T::Selection) } else { over().find_map(|(_, _, ground)| *ground) };
                span::<(), _>(whole[cut[0]..cut[1]].to_string())
                    .color(theme.color(token))
                    .background_maybe(ground.map(|ground| theme.color(ground)))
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
            ground: shown.ground.map(|ground| theme.color(ground)),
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
                sideways: viewport.absolute_offset().x,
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
    match edge {
        Some(edge) => Element::new(Released { content: framed.into(), edge }),
        None => framed.into(),
    }
}

/// Says which place in the text is under a point of a view of a size.
type AtPoint<'a> = Box<dyn Fn(Point, Size) -> Option<Pick> + 'a>;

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
    /// The fill under the whole line, from edge to edge of the view.
    ground: Option<iced::Color>,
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
        if let Some(ground) = self.ground {
            // A short line is as wide as its text: the ground goes on to
            // the edge of what shows.
            let bounds = layout.bounds();
            let right = (bounds.x + bounds.width).max(viewport.x + viewport.width);
            let band = Rectangle { width: right - bounds.x, ..bounds };
            renderer.fill_quad(renderer::Quad { bounds: band, ..renderer::Quad::default() }, ground);
        }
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
    edge: Edge<'a, M>,
}

/// What the view does around its lines while text is selected: it hears
/// the release, and at its edges it asks to be scrolled and says where
/// the selection reaches, since the lines hear nothing of a pointer that
/// is outside the view.
struct Edge<'a, M> {
    dragging: bool,
    wrap: bool,
    reach: Option<(usize, usize)>,
    scrolling: (i8, i8),
    on_release: M,
    on_scrolling: Box<dyn Fn((i8, i8)) -> M + 'a>,
    on_pick: OnPick<'a, M>,
    at_point: Option<AtPoint<'a>>,
    on_context: Option<Box<dyn Fn(Point) -> M + 'a>>,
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
        let (edge, bounds) = (&self.edge, layout.bounds());
        if matches!(event, Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)))
            && (edge.dragging || cursor.is_over(bounds))
        {
            shell.publish(edge.on_release.clone());
        }
        // The right button asks for the context menu where it was pressed.
        if matches!(event, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)))
            && let Some(on_context) = &edge.on_context
            && let Some(position) = cursor.position_over(bounds)
        {
            shell.publish(on_context(Point::new(position.x - bounds.x, position.y - bounds.y)));
            shell.capture_event();
            return;
        }
        let Some(position) = cursor.position().filter(|_| edge.dragging) else { return };
        // At an edge or past it the view scrolls: faster the further out.
        let wanted = edge_speed(position, bounds, edge.wrap);
        let moved = matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. }));
        if moved && wanted != edge.scrolling {
            shell.publish((edge.on_scrolling)(wanted));
        }
        // There, the selection reaches to the text nearest the pointer:
        // when the pointer moves outside the view, and after every step
        // the view scrolled under a pointer that is held still.
        let outside = !cursor.is_over(bounds);
        let scrolled = matches!(event, Event::Window(iced::window::Event::RedrawRequested(_)))
            && (edge.scrolling != (0, 0) || outside);
        if ((moved && outside) || scrolled)
            && let Some(at_point) = &edge.at_point
        {
            let inside = Point::new(
                position.x.clamp(bounds.x, bounds.x + bounds.width) - bounds.x,
                position.y.clamp(bounds.y, bounds.y + bounds.height - 1.0) - bounds.y,
            );
            if let Some(pick) =
                at_point(inside, bounds.size()).filter(|pick| Some((pick.line, pick.offset)) != edge.reach)
            {
                shell.publish((edge.on_pick)(pick));
            }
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
        let line = Line::plain(Some("10:00:00"), Some("web-a".into()), "GET /cart 500");
        assert_eq!(line.whole(), "10:00:00 web-a GET /cart 500");
        assert_eq!(Line::plain(None, None, "ok").whole(), "ok");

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
