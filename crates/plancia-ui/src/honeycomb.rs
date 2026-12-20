//! The honeycomb: many things of one kind, each a hexagon cell in the
//! colour of its state, so the state of all of them reads at a glance.
//! Plancia draws the pods of a cluster or of a node with it.
//!
//! The caller gives the cells in the order they show (cells of one group
//! side by side) and keeps a [`State`]: the cell under the pointer and the
//! one the keyboard is on. The comb reports what happens as [`Event`]s.
//!
//! A cell is a pointy-top hexagon [`CELL`] pixels tall, [`GAP`] apart, in
//! rows offset by half a cell. Above [`SMALL_ABOVE`] cells they shrink to
//! [`CELL_SMALL`]; above [`GROUP_ABOVE`] the cells of a group become one
//! cell that shows the worst of them.

use std::cell::Cell as Slot;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::canvas::{self, Frame, Geometry, LineDash, LineJoin, Path, Stroke};
use iced::widget::text::Wrapping;
use iced::widget::{column, row, text};
use iced::{Alignment, Element, Length, Point, Rectangle, Renderer, Size, Vector, mouse};

use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{Icon, Status, font, tip, widget};

/// The height of a cell, corner to corner, and of a cell of a crowded comb.
pub const CELL: f32 = 22.0;
pub const CELL_SMALL: f32 = 12.0;
/// The room between two cells.
pub const GAP: f32 = 2.0;
/// Above this many cells they are drawn small.
pub const SMALL_ABOVE: usize = 400;
/// Above this many cells the cells of a group become one.
pub const GROUP_ABOVE: usize = 2000;
/// The room around the comb, for the outline of the cells at its edge and
/// the focus ring.
const PAD: f32 = 3.0;
const OUTLINE: f32 = 1.5;

/// The order the legend counts the states in.
const COUNTED: [Status; 6] =
    [Status::Ok, Status::Warning, Status::Error, Status::Progress, Status::Inactive, Status::Unknown];

/// One thing of the comb, as the caller knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// What it is called: the pod's name.
    pub name: String,
    /// Where it lives: the pod's namespace.
    pub context: String,
    /// How it stands, in words: `Running`, `CrashLoopBackOff`.
    pub state: String,
    pub status: Status,
    /// The one state that is drawn solid, to be seen first: OOM-killed.
    pub solid: bool,
    /// What it belongs to: the pod's workload. Cells of one group and
    /// context are expected side by side.
    pub group: String,
}

/// A hexagon of the comb: one cell, or the cells of a group as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub name: String,
    pub context: String,
    pub state: String,
    pub status: Status,
    pub solid: bool,
    /// The cells it stands for, as positions among those given.
    pub members: Range<usize>,
}

/// What a comb shows: its hexagons, how large they are, and the counts
/// of its legend.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Comb {
    marks: Vec<Mark>,
    size: f32,
    grouped: bool,
    total: usize,
    /// How many cells are in each state of [`COUNTED`]; solid ones are
    /// counted apart.
    counts: [usize; 6],
    solid: usize,
    /// Changes when what is drawn does.
    stamp: u64,
}

impl Comb {
    pub fn new(cells: Vec<Cell>) -> Self {
        let total = cells.len();
        let mut counts = [0; 6];
        let mut solid = 0;
        for cell in &cells {
            match COUNTED.iter().position(|status| *status == cell.status) {
                _ if cell.solid => solid += 1,
                Some(at) => counts[at] += 1,
                None => {}
            }
        }
        let grouped = total > GROUP_ABOVE;
        let mut marks: Vec<Mark> = Vec::with_capacity(if grouped { 0 } else { total });
        // The cells of the group being gathered, with their states.
        let mut gathered: Vec<(String, usize)> = Vec::new();
        let mut key: Option<(String, String)> = None;
        for (at, cell) in cells.into_iter().enumerate() {
            if !grouped {
                marks.push(Mark {
                    name: cell.name,
                    context: cell.context,
                    state: cell.state,
                    status: cell.status,
                    solid: cell.solid,
                    members: at..at + 1,
                });
                continue;
            }
            let same = key.as_ref().is_some_and(|(context, group)| *context == cell.context && *group == cell.group);
            if !same {
                if let Some(last) = marks.last_mut() {
                    last.state = said(&gathered);
                }
                gathered.clear();
                key = Some((cell.context.clone(), cell.group.clone()));
                marks.push(Mark {
                    name: cell.group,
                    context: cell.context,
                    state: String::new(),
                    status: cell.status,
                    solid: cell.solid,
                    members: at..at,
                });
            }
            let mark = marks.last_mut().expect("a mark was just pushed");
            mark.members.end = at + 1;
            mark.status = mark.status.worst(cell.status);
            mark.solid |= cell.solid;
            match gathered.iter_mut().find(|(state, _)| *state == cell.state) {
                Some(found) => found.1 += 1,
                None => gathered.push((cell.state, 1)),
            }
        }
        if grouped && let Some(last) = marks.last_mut() {
            last.state = said(&gathered);
        }
        let size = if total > SMALL_ABOVE { CELL_SMALL } else { CELL };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for mark in &marks {
            (mark.status, mark.solid).hash(&mut hasher);
        }
        (marks.len(), size.to_bits()).hash(&mut hasher);
        Self { marks, size, grouped, total, counts, solid, stamp: hasher.finish() }
    }

    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    pub fn mark(&self, index: usize) -> Option<&Mark> {
        self.marks.get(index)
    }

    /// How many cells were given, whatever the number of hexagons.
    pub fn total(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// Whether a hexagon stands for the cells of a group.
    pub fn is_grouped(&self) -> bool {
        self.grouped
    }

    /// The height of a hexagon.
    pub fn size(&self) -> f32 {
        self.size
    }

    /// How many cells are in `status`, the solid ones left out.
    pub fn count(&self, status: Status) -> usize {
        COUNTED.iter().position(|counted| *counted == status).map_or(0, |at| self.counts[at])
    }

    /// How many cells are solid.
    pub fn solid(&self) -> usize {
        self.solid
    }

    /// Where the hexagons fall in `width` pixels.
    pub fn grid(&self, width: f32) -> Grid {
        Grid::fit(self.marks.len(), self.size, width)
    }
}

/// The states of a group in words, the most common first: `10 Running,
/// 2 CrashLoopBackOff`.
fn said(states: &[(String, usize)]) -> String {
    let mut states: Vec<&(String, usize)> = states.iter().collect();
    states.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    states.iter().map(|(state, count)| format!("{count} {state}")).collect::<Vec<_>>().join(", ")
}

/// A move of the keyboard inside the comb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
    First,
    Last,
}

/// Where the hexagons of a comb fall: rows of `columns`, every other one
/// moved half a cell to the right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub count: usize,
    pub size: f32,
    pub columns: usize,
}

impl Grid {
    pub fn fit(count: usize, size: f32, width: f32) -> Self {
        let (across, pitch) = (Self::across(size), Self::across(size) + GAP);
        // Every row keeps room for the half cell the odd ones are moved by.
        let room = width - 2.0 * PAD - across - pitch / 2.0;
        let columns = if room > 0.0 { (room / pitch).floor() as usize + 1 } else { 1 };
        Self { count, size, columns }
    }

    /// The width of a hexagon `size` tall.
    fn across(size: f32) -> f32 {
        size * 0.866_025_4
    }

    /// From one cell to the next, across and down.
    fn pitch(&self) -> (f32, f32) {
        (Self::across(self.size) + GAP, self.size * 0.75 + GAP)
    }

    pub fn rows(&self) -> usize {
        self.count.div_ceil(self.columns)
    }

    pub fn height(&self) -> f32 {
        match self.rows() {
            0 => 0.0,
            rows => (rows - 1) as f32 * self.pitch().1 + self.size + 2.0 * PAD,
        }
    }

    /// The centre of the hexagon at `index`.
    pub fn centre(&self, index: usize) -> Point {
        let (row, column) = (index / self.columns, index % self.columns);
        let (across, down) = self.pitch();
        let shift = if row % 2 == 1 { across / 2.0 } else { 0.0 };
        Point::new(
            PAD + Self::across(self.size) / 2.0 + column as f32 * across + shift,
            PAD + self.size / 2.0 + row as f32 * down,
        )
    }

    /// The hexagon at a point: the one whose centre is nearest, so the
    /// gaps between cells belong to a cell too.
    pub fn at(&self, point: Point) -> Option<usize> {
        let (across, down) = self.pitch();
        let row = ((point.y - PAD - self.size / 2.0) / down).round().max(0.0) as usize;
        let reach = self.size / 2.0 + GAP;
        let mut nearest: Option<(f32, usize)> = None;
        for row in row.saturating_sub(1)..=row + 1 {
            let shift = if row % 2 == 1 { across / 2.0 } else { 0.0 };
            let column = ((point.x - PAD - Self::across(self.size) / 2.0 - shift) / across).round().max(0.0) as usize;
            for column in column.saturating_sub(1)..=(column + 1).min(self.columns - 1) {
                let index = row * self.columns + column;
                if index >= self.count {
                    continue;
                }
                let distance = self.centre(index).distance(point);
                if distance <= reach && nearest.is_none_or(|(least, _)| distance < least) {
                    nearest = Some((distance, index));
                }
            }
        }
        nearest.map(|(_, index)| index)
    }

    /// Where a step from `from` leads. Left and Right run on through the
    /// rows; Up and Down stay in the column, and Down from above a short
    /// last row goes to its last cell.
    pub fn step(&self, from: usize, step: Step) -> usize {
        let last = self.count.saturating_sub(1);
        let from = from.min(last);
        match step {
            Step::Left => from.saturating_sub(1),
            Step::Right => (from + 1).min(last),
            Step::Up if from >= self.columns => from - self.columns,
            Step::Up => from,
            Step::Down if from + self.columns <= last => from + self.columns,
            Step::Down if from / self.columns < last / self.columns => last,
            Step::Down => from,
            Step::First => 0,
            Step::Last => last,
        }
    }
}

/// What the caller keeps of a comb between frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    /// The hexagon under the pointer.
    pub hovered: Option<usize>,
    /// The hexagon the keyboard is on.
    pub current: Option<usize>,
}

impl State {
    /// Take in an event of the comb.
    pub fn on(&mut self, event: Event) {
        match event {
            Event::Hover(hovered) => self.hovered = hovered,
            Event::Move(index) | Event::Press(index) => self.current = Some(index),
            Event::Open(_) => {}
        }
    }

    /// Keep what is remembered inside a comb of `count` hexagons.
    pub fn keep_within(&mut self, count: usize) {
        self.hovered = self.hovered.filter(|index| *index < count);
        self.current = self.current.filter(|index| *index < count);
    }
}

/// Something that happened in a comb. An index is that of a hexagon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The pointer came onto a hexagon, or left them all.
    Hover(Option<usize>),
    /// The keyboard moved to a hexagon.
    Move(usize),
    /// A hexagon was pressed with the pointer: it is to be opened.
    Press(usize),
    /// Enter on the hexagon the keyboard is on: it is to be opened.
    Open(usize),
}

/// The outline and the fill of a hexagon.
fn colours(mark: &Mark) -> (T, T) {
    match mark.status {
        _ if mark.solid => (T::Danger, T::DangerFill),
        Status::Ok => (T::Success, T::SuccessSoft),
        Status::Warning => (T::Warning, T::WarningSoft),
        Status::Progress => (T::Info, T::InfoSoft),
        Status::Error => (T::Danger, T::DangerSoft),
        Status::Inactive => (T::BorderStrong, T::NeutralSoft),
        Status::Unknown => (T::TextMuted, T::NeutralSoft),
    }
}

/// A pointy-top hexagon `size` tall around `centre`.
fn hexagon(centre: Point, size: f32) -> Path {
    let (half, radius) = (Grid::across(size) / 2.0, size / 2.0);
    Path::new(|path| {
        path.move_to(Point::new(centre.x, centre.y - radius));
        path.line_to(Point::new(centre.x + half, centre.y - radius / 2.0));
        path.line_to(Point::new(centre.x + half, centre.y + radius / 2.0));
        path.line_to(Point::new(centre.x, centre.y + radius));
        path.line_to(Point::new(centre.x - half, centre.y + radius / 2.0));
        path.line_to(Point::new(centre.x - half, centre.y - radius / 2.0));
        path.close();
    })
}

struct Program<'a, M> {
    theme: &'a Theme,
    comb: &'a Comb,
    state: State,
    /// The comb has keyboard focus, and shows it.
    focused: bool,
    ring: bool,
    on_event: Box<dyn Fn(Event) -> M + 'a>,
}

/// The hexagons as drawn last, and what they were drawn from.
#[derive(Default)]
struct Drawn {
    cache: canvas::Cache,
    of: Slot<Option<(u64, u32, &'static str)>>,
}

impl<M> canvas::Program<M> for Program<'_, M> {
    type State = Drawn;

    fn update(
        &self,
        _: &mut Drawn,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        let grid = self.comb.grid(bounds.width);
        let under = cursor.position_in(bounds).and_then(|point| grid.at(point));
        match event {
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                under.map(|index| canvas::Action::publish((self.on_event)(Event::Press(index))).and_capture())
            }
            iced::Event::Mouse(_) if under != self.state.hovered => {
                Some(canvas::Action::publish((self.on_event)(Event::Hover(under))))
            }
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. })
                if self.focused && !self.comb.is_empty() && !modifiers.command() && !modifiers.alt() =>
            {
                let step = match key.as_ref() {
                    Key::Named(Named::ArrowLeft) => Step::Left,
                    Key::Named(Named::ArrowRight) => Step::Right,
                    Key::Named(Named::ArrowUp) => Step::Up,
                    Key::Named(Named::ArrowDown) => Step::Down,
                    Key::Named(Named::Home) => Step::First,
                    Key::Named(Named::End) => Step::Last,
                    Key::Named(Named::Enter) => {
                        let current = self.state.current.filter(|index| *index < grid.count)?;
                        return Some(canvas::Action::publish((self.on_event)(Event::Open(current))).and_capture());
                    }
                    _ => return None,
                };
                // The first key lands on the first cell.
                let to = match self.state.current {
                    Some(current) => grid.step(current, step),
                    None if step == Step::Last => grid.step(0, step),
                    None => 0,
                };
                Some(canvas::Action::publish((self.on_event)(Event::Move(to))).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        drawn: &Drawn,
        renderer: &Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let (theme, comb) = (self.theme, self.comb);
        let grid = comb.grid(bounds.width);
        let of = Some((comb.stamp, bounds.width.to_bits(), theme.name));
        if drawn.of.get() != of {
            drawn.cache.clear();
            drawn.of.set(of);
        }
        let cells = drawn.cache.draw(renderer, bounds.size(), |frame| {
            for (index, mark) in comb.marks.iter().enumerate() {
                let (outline, fill) = colours(mark);
                let shape = hexagon(grid.centre(index), grid.size);
                frame.fill(&shape, theme.color(fill));
                let mut stroke = Stroke::default().with_color(theme.color(outline)).with_width(OUTLINE);
                stroke.line_join = LineJoin::Round;
                if mark.status == Status::Unknown && !mark.solid {
                    stroke.line_dash = LineDash { segments: &[2.0, 1.6], offset: 0 };
                }
                frame.stroke(&shape, stroke);
            }
        });
        // What the pointer rests on is outlined in `text`; what the
        // keyboard is on wears the focus ring.
        let mut over = Frame::new(renderer, bounds.size());
        let mut outline = |index: Option<usize>, grow: f32, token: T, width: f32| {
            if let Some(index) = index.filter(|index| *index < grid.count) {
                let mut stroke = Stroke::default().with_color(theme.color(token)).with_width(width);
                stroke.line_join = LineJoin::Round;
                over.stroke(&hexagon(grid.centre(index), grid.size + grow), stroke);
            }
        };
        outline(self.state.hovered, 0.0, T::Text, OUTLINE);
        if self.ring {
            let grow = OUTLINE + 2.0 * FOCUS_RING_OFFSET + FOCUS_RING_WIDTH;
            outline(self.state.current, grow, T::FocusRing, FOCUS_RING_WIDTH);
        }
        vec![cells, over.into_geometry()]
    }

    fn mouse_interaction(&self, _: &Drawn, bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        let grid = self.comb.grid(bounds.width);
        match cursor.position_in(bounds).and_then(|point| grid.at(point)) {
            Some(_) => mouse::Interaction::Pointer,
            None => mouse::Interaction::default(),
        }
    }
}

/// The canvas of a comb, as tall as its hexagons need in the width it is
/// given.
struct Fitted<'a, M> {
    content: Element<'a, M>,
    comb: &'a Comb,
}

impl<M> Widget<M, iced::Theme, Renderer> for Fitted<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let width = limits.max().width;
        layout::Node::new(Size::new(width, self.comb.grid(width).height()))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, Renderer>> {
        self.content.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
    }
}

/// The comb: its hexagons, as wide as the room it is given. `focused`
/// says that it has keyboard focus and takes the arrow keys, Home, End
/// and Enter; `ring` that it shows where the keyboard is. The hexagon
/// under the pointer has a tooltip with its name, context and state.
pub fn honeycomb<'a, M: 'a>(
    theme: &'a Theme,
    comb: &'a Comb,
    state: State,
    focused: bool,
    ring: bool,
    on_event: impl Fn(Event) -> M + 'a,
) -> Element<'a, M> {
    let program = Program { theme, comb, state, focused, ring, on_event: Box::new(on_event) };
    let canvas: Element<'a, M> = iced::widget::canvas(program).width(Length::Fill).height(Length::Fill).into();
    let cells = Element::new(Fitted { content: canvas, comb });
    // With the keyboard on a cell and the pointer on none, the tooltip
    // would have nothing to follow: it is the pointer's.
    let Some(mark) = state.hovered.and_then(|index| comb.mark(index)) else { return cells };
    let mut said =
        column![text(mark.name.clone()).size(UI_SMALL).font(font::UI_MEDIUM).wrapping(Wrapping::None)].spacing(2);
    if !mark.context.is_empty() {
        said = said.push(
            text(mark.context.clone()).size(UI_SMALL).color(theme.color(T::TextSecondary)).wrapping(Wrapping::None),
        );
    }
    let status = if mark.solid { Status::Error } else { mark.status };
    said = said.push(
        row![crate::status::mark(theme, status), text(mark.state.clone()).size(UI_SMALL).wrapping(Wrapping::None)]
            .spacing(6)
            .align_y(Alignment::Center),
    );
    tip::tip_at(theme, cells, said, tip::Position::FollowCursor, tip::DELAY)
}

/// The legend under a comb: every state that has cells as its status mark
/// and their number, `word` naming the state for the tooltip, and the
/// solid cells with `alarm`, their icon and what they are called ("OOM").
pub fn legend<'a, M: 'a>(
    theme: &'a Theme,
    comb: &Comb,
    word: impl Fn(Status) -> &'static str,
    alarm: (Icon, &'static str),
) -> Element<'a, M> {
    let number = |count: usize| text(count.to_string()).size(UI).font(font::MONO).color(theme.color(T::Text));
    let mut entries = row![].spacing(SPACE_4 + SPACE_1).align_y(Alignment::Center);
    for status in COUNTED {
        let count = comb.count(status);
        // The first state stays, so a comb of nothing still says "0".
        if count == 0 && status != Status::Ok {
            continue;
        }
        let entry = row![crate::status::mark(theme, status), number(count)].spacing(6).align_y(Alignment::Center);
        entries = entries.push(tip::tip(theme, entry, word(status)));
    }
    if comb.solid() > 0 {
        let (icon, name) = alarm;
        entries = entries.push(
            row![
                widget::icon(theme, icon, ICON_SM, T::DangerText),
                text(format!("{} {name}", comb.solid()))
                    .size(UI)
                    .font(font::UI_SEMIBOLD)
                    .color(theme.color(T::DangerText))
                    .wrapping(Wrapping::None),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    entries.wrap().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(name: &str, group: &str, status: Status) -> Cell {
        Cell {
            name: name.to_string(),
            context: "shop".to_string(),
            state: format!("{status:?}"),
            status,
            solid: false,
            group: group.to_string(),
        }
    }

    fn cells(count: usize, per_group: usize) -> Vec<Cell> {
        (0..count).map(|at| cell(&format!("pod-{at}"), &format!("web-{}", at / per_group), Status::Ok)).collect()
    }

    #[test]
    fn rows_are_offset_and_fit_the_width() {
        // The comb of the design system: 41 cells in 260 pixels, 11 a row.
        let grid = Grid::fit(41, CELL, 260.0);
        assert_eq!((grid.columns, grid.rows()), (11, 4));
        let (first, second, below) = (grid.centre(0), grid.centre(1), grid.centre(11));
        assert!((second.x - first.x - (19.05 + GAP)).abs() < 0.01, "cells are 2 px apart");
        assert!((below.x - first.x - (19.05 + GAP) / 2.0).abs() < 0.01, "the second row is moved half a cell");
        assert!((below.y - first.y - 18.5).abs() < 0.01);
        assert!((grid.height() - (3.0 * 18.5 + CELL + 2.0 * PAD)).abs() < 0.01);
        // The last cell of an odd row still ends inside the width.
        assert!(grid.centre(21).x + 19.05 / 2.0 <= 260.0 - PAD + 0.01);
        // Too narrow for two: one column; nothing to show: no height.
        assert_eq!(Grid::fit(5, CELL, 10.0).columns, 1);
        assert_eq!(Grid::fit(0, CELL, 260.0).height(), 0.0);
    }

    #[test]
    fn a_point_finds_its_cell_and_the_gaps_belong_to_one() {
        let grid = Grid::fit(41, CELL, 260.0);
        for index in 0..41 {
            assert_eq!(grid.at(grid.centre(index)), Some(index));
        }
        // Between two cells of a row: one of the two, never nothing.
        let (a, b) = (grid.centre(3), grid.centre(4));
        let between = grid.at(Point::new((a.x + b.x) / 2.0, a.y));
        assert!(between == Some(3) || between == Some(4), "{between:?}");
        // Past the last cell of the last row there is none.
        assert_eq!(grid.at(Point::new(grid.centre(40).x + 60.0, grid.centre(40).y)), None);
        assert_eq!(grid.at(Point::new(-40.0, -40.0)), None);
    }

    #[test]
    fn the_arrows_move_between_cells() {
        let grid = Grid::fit(41, CELL, 260.0);
        assert_eq!(grid.step(0, Step::Right), 1);
        assert_eq!(grid.step(0, Step::Left), 0);
        assert_eq!(grid.step(10, Step::Right), 11, "Right runs on into the next row");
        assert_eq!(grid.step(0, Step::Down), 11);
        assert_eq!(grid.step(11, Step::Up), 0);
        assert_eq!(grid.step(3, Step::Up), 3);
        assert_eq!(grid.step(30, Step::Down), 40, "above the short last row: its last cell");
        assert_eq!(grid.step(40, Step::Down), 40);
        assert_eq!(grid.step(40, Step::Right), 40);
        assert_eq!((grid.step(7, Step::First), grid.step(7, Step::Last)), (0, 40));
    }

    #[test]
    fn a_crowded_comb_shrinks_and_then_groups() {
        let few = Comb::new(cells(SMALL_ABOVE, 4));
        assert_eq!((few.size(), few.marks().len(), few.is_grouped()), (CELL, SMALL_ABOVE, false));
        let many = Comb::new(cells(SMALL_ABOVE + 1, 4));
        assert_eq!((many.size(), many.marks().len(), many.is_grouped()), (CELL_SMALL, SMALL_ABOVE + 1, false));
        // Past the second limit a group is one cell: the worst of its
        // cells, solid when one of them is, its states in words.
        let mut crowd = cells(GROUP_ABOVE + 1, 3);
        crowd[4].status = Status::Error;
        crowd[4].state = "CrashLoopBackOff".to_string();
        crowd[7].solid = true;
        let grouped = Comb::new(crowd);
        assert!(grouped.is_grouped());
        assert_eq!((grouped.size(), grouped.marks().len(), grouped.total()), (CELL_SMALL, 667, GROUP_ABOVE + 1));
        let second = &grouped.marks()[1];
        assert_eq!((second.name.as_str(), second.members.clone(), second.status), ("web-1", 3..6, Status::Error));
        assert_eq!(second.state, "2 Ok, 1 CrashLoopBackOff");
        assert!(grouped.marks()[2].solid && !second.solid);
        assert_eq!(grouped.marks().last().unwrap().members, 1998..2001);
    }

    #[test]
    fn the_legend_counts_solid_cells_apart() {
        let mut given = cells(6, 2);
        given[1].status = Status::Warning;
        given[2].status = Status::Error;
        given[2].solid = true;
        given[3].status = Status::Inactive;
        let comb = Comb::new(given.clone());
        assert_eq!(
            COUNTED.map(|status| comb.count(status)),
            [3, 1, 0, 0, 1, 0],
            "Ok, Warning, Error, Progress, Inactive, Unknown"
        );
        assert_eq!((comb.solid(), comb.total()), (1, 6));
        assert_eq!(colours(&comb.marks()[2]), (T::Danger, T::DangerFill), "the one solid cell");
        assert_eq!(colours(&comb.marks()[0]), (T::Success, T::SuccessSoft));
        assert_eq!(colours(&comb.marks()[3]), (T::BorderStrong, T::NeutralSoft));
        // What is drawn changed, and the stamp with it.
        given[0].status = Status::Progress;
        assert_ne!(Comb::new(given).stamp, comb.stamp);
    }

    #[test]
    fn the_state_follows_the_events() {
        let mut state = State::default();
        state.on(Event::Hover(Some(3)));
        state.on(Event::Move(5));
        assert_eq!(state, State { hovered: Some(3), current: Some(5) });
        state.on(Event::Press(2));
        state.on(Event::Hover(None));
        assert_eq!(state, State { hovered: None, current: Some(2) });
        state.keep_within(2);
        assert_eq!(state.current, None);
    }
}
