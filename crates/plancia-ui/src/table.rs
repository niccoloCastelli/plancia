//! The resource table: a list of any length with a fixed header, sortable
//! columns and selected rows. Each row ends in a hairline; the hovered
//! and the selected rows are filled, and a selected row carries an accent
//! line while the table has the keyboard. The look comes from
//! [`style::table_row_in`], [`style::table_head`] and [`style::divider`],
//! so it is set in one place.
//!
//! Rows are virtualised: only the ones in view (plus a few above and
//! below) are built, between two spacers that stand in for the rest, so a
//! list of thousands costs the same to draw as a list of fifty. The table
//! keeps no state: the application holds the scroll offset it reports and
//! hands it back on the next `view`. (One exception: a header remembers
//! where it was pressed, to tell a press that sorts from a drag that moves
//! its column.)
//!
//! Text in a cell never wraps. iced cannot cut text with an ellipsis, so
//! the table works out the width of each column, cuts what will not fit
//! by an estimate of the font's character width, and shows the whole text
//! in a tooltip.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use iced::widget::text::Wrapping;
use iced::widget::{Id, Space, button, column, container, hover, mouse_area, responsive, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding, Point};

use crate::icon::Icon;
use crate::space::*;
use crate::status::{self, Status};
use crate::style::RowState;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{focus, font, scroll, style, tip, widget};

/// Rows built above and below the visible ones, so a fast scroll does not
/// show a gap before the next `view`.
const OVERSCAN: usize = 6;
/// The narrowest a column that shares the free width is drawn.
const MIN_FILL: f32 = 48.0;
/// The width of the line that marks where a dragged column would go.
const DROP_LINE: f32 = 2.0;
/// How far one line of the wheel moves the table sideways, as iced's
/// scrollable moves for it.
const WHEEL_LINE: f32 = 60.0;
/// The mean advance of a character of the UI font, as a share of its
/// size, a little on the wide side so that cut text never overflows.
const UI_ADVANCE: f32 = 0.53;
/// The advance of a character of the monospace font.
pub(crate) const MONO_ADVANCE: f32 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColumnWidth {
    /// Logical pixels.
    Fixed(f32),
    /// A share of the width the fixed columns leave.
    Fill(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    /// For numbers: the header and the cells end at the column's right.
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub title: String,
    pub width: ColumnWidth,
    pub align: Align,
    /// The least a column that shares the free room gets, when the table
    /// is too narrow for all of them: the columns after it are cut off.
    pub min: f32,
    /// The width such a column takes once the table scrolls sideways
    /// anyway: there is no reason to squeeze it then.
    pub roomy: f32,
}

impl Column {
    pub fn new(title: impl Into<String>, width: ColumnWidth) -> Self {
        Self { title: title.into(), width, align: Align::Left, min: MIN_FILL, roomy: MIN_FILL }
    }

    /// A column that keeps at least `min` pixels in a narrow table, e.g.
    /// the name, which says which row it is.
    pub fn at_least(mut self, min: f32) -> Self {
        self.min = min.max(MIN_FILL);
        self.roomy = self.roomy.max(self.min);
        self
    }

    /// The width a column that shares the free room takes in a table that
    /// scrolls sideways, where its content should read whole.
    pub fn roomy(mut self, width: f32) -> Self {
        self.roomy = width.max(self.min);
        self
    }

    /// A column of numbers: right-aligned, header too.
    pub fn right(mut self) -> Self {
        self.align = Align::Right;
        self
    }
}

/// The content of one cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell<'a> {
    Empty,
    Text(Cow<'a, str>),
    /// Secondary text, e.g. a namespace.
    Secondary(Cow<'a, str>),
    /// Monospace text, e.g. an image or a version.
    Mono(Cow<'a, str>),
    /// A number or an age: figures of equal width, for right-aligned columns.
    Number(Cow<'a, str>),
    /// A status mark and its word.
    Status(Status, Cow<'a, str>),
    /// The name of a row of a tree: indented, with a chevron when the row
    /// has children and the icon of its kind.
    Tree(TreeCell<'a>),
}

/// The first cell of a row in a table whose rows expand into their
/// children. The application says how deep the row is and whether it is
/// open; the table draws it and reports a press on the chevron through
/// [`Table::on_toggle`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TreeCell<'a> {
    /// 0 for a row of the list itself; each level is indented further.
    pub depth: u8,
    /// `Some(open)` when the row has children; `None` for a leaf, which
    /// keeps the chevron's room so names stay aligned.
    pub toggle: Option<bool>,
    /// The icon of the row's kind, and the kind in words for its tooltip.
    /// For the rows under a row, where kinds are mixed; the rows of the
    /// list itself are all of the list's kind and take none, which leaves
    /// no empty room: the name follows the chevron.
    pub icon: Option<Icon>,
    pub kind: Cow<'a, str>,
    pub label: Cow<'a, str>,
    /// A count that must not be missed, on the soft danger ground with
    /// the OOM mark: `OOM` on a pod, `2 OOM` on what holds it.
    pub badge: Option<Cow<'a, str>>,
    /// What is wrong with the row or under it, in a few words, in a
    /// badge like the OOM one with the mark of an error: `No endpoints`
    /// on a Service, and how many of them on what sends to it.
    pub flag: Option<Cow<'a, str>>,
    /// The row's status, when no column of the table shows it: its mark
    /// and word follow the name.
    pub status: Option<(Status, Cow<'a, str>)>,
    /// The row says something ("Nothing related") rather than naming an
    /// object: muted text, no icon.
    pub note: bool,
    /// A remark after the name, muted, and the sentence its tooltip
    /// explains it with: why the row does not open ("back to start").
    pub aside: Option<(Cow<'a, str>, Cow<'a, str>)>,
}

/// How far each level of a tree is indented.
pub const TREE_INDENT: f32 = SPACE_5;

/// The room a tree cell needs beside its label: the indent, the chevron,
/// the icon and the badge, with their gaps.
fn tree_chrome(tree: &TreeCell<'_>) -> f32 {
    let icon = if tree.icon.is_some() && !tree.note { ICON_MD + NAV_GAP } else { 0.0 };
    // The flag is not counted: the name comes before it, and it is cut
    // to what the name leaves.
    let badge = tree.badge.as_ref().map_or(0.0, |badge| badge_width(badge) + NAV_GAP);
    let status = tree
        .status
        .as_ref()
        .map_or(0.0, |(_, word)| SPACE_3 + STATUS_DOT + 6.0 + word.chars().count() as f32 * UI * UI_ADVANCE);
    tree.depth as f32 * TREE_INDENT + FOLD_MARKER + NAV_GAP + icon + badge + status
}

/// The room the remark after the name takes when it shows whole.
fn aside_width(tree: &TreeCell<'_>) -> f32 {
    tree.aside.as_ref().map_or(0.0, |(words, _)| SPACE_2 + words.chars().count() as f32 * UI_SMALL * UI_ADVANCE)
}

/// The width of a badge with this text.
fn badge_width(label: &str) -> f32 {
    ICON_XS + SPACE_1 + label.chars().count() as f32 * UI_SMALL * UI_ADVANCE + 2.0 * SPACE_1
}

/// The width that shows a tree cell whole, for fitting its column.
pub fn tree_width(tree: &TreeCell<'_>) -> f32 {
    let flag = tree.flag.as_ref().map_or(0.0, |flag| badge_width(flag) + NAV_GAP);
    (tree_chrome(tree) + aside_width(tree) + flag + tree.label.chars().count() as f32 * UI * UI_ADVANCE + SPACE_2)
        .ceil()
}

/// The title of a column in the header of a table: its name in small
/// capitals, the arrow of the sort when the table is sorted by it
/// (`sorted` says whether descending), and on hover the mark that says
/// an unsorted column can be sorted. A press sends `on_press`; without
/// it the title is plain. [`Table`] draws its header with it, and so
/// does a list that lays its rows out itself, so that every header that
/// sorts looks and behaves the same.
pub fn header_title<'a, M: Clone + 'a>(
    theme: &'a Theme,
    title: &str,
    align: Align,
    sorted: Option<bool>,
    dragged: bool,
    on_press: Option<M>,
) -> Element<'a, M> {
    let name = text(title.to_uppercase()).size(TABLE_HEADER).font(font::UI_SEMIBOLD).wrapping(Wrapping::None);
    let mut label = row![name].spacing(SPACE_1).align_y(Alignment::Center);
    if let Some(descending) = sorted {
        let arrow = if descending { Icon::ArrowDown } else { Icon::ArrowUp };
        label = label.push(widget::icon(theme, arrow, ICON_XS, T::Text));
    }
    let sortable = on_press.is_some();
    let end = Padding { right: end_gap(align), ..Padding::ZERO };
    // Cut inside the gap, so a title too long for its column
    // never reaches the line either.
    let label = container(label).center_y(Length::Fill).width(Length::Fill).clip(true);
    let label = match align {
        Align::Left => label,
        Align::Right => label.align_right(Length::Fill),
    };
    let label = container(label).width(Length::Fill).height(Length::Fill).padding(end);
    let title: Element<'a, M> = button(label)
        .padding(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::table_header(theme, sorted.is_some() || dragged))
        .on_press_maybe(on_press)
        .into();
    // An unsorted column that can be sorted says so on hover.
    if sortable && sorted.is_none() {
        let hint = container(widget::icon(theme, Icon::ArrowUpDown, ICON_XS, T::TextMuted))
            .center_y(Length::Fill)
            .width(Length::Fill);
        // At the right it keeps clear of the line and its handle.
        let hint = match align {
            Align::Left => hint.align_right(Length::Fill).padding(Padding { right: SPACE_3, ..Padding::ZERO }),
            Align::Right => hint.align_left(Length::Fill),
        };
        hover(title, hint)
    } else {
        title
    }
}

/// The column a table is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub column: usize,
    pub descending: bool,
}

impl Sort {
    /// The sort after the header of `column` is pressed: ascending first,
    /// then descending, then back to unsorted.
    pub fn toggled(current: Option<Sort>, column: usize) -> Option<Sort> {
        match current {
            Some(Sort { column: c, descending: false }) if c == column => Some(Sort { column, descending: true }),
            Some(Sort { column: c, descending: true }) if c == column => None,
            _ => Some(Sort { column, descending: false }),
        }
    }
}

/// What happened to the resize handle on the right edge of a header cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resize {
    /// It was pressed: a drag starts. Carries the column's width now.
    Grab(f32),
    /// The pointer moved to this x of the table while dragging.
    Drag(f32),
    /// The button was released.
    Drop,
    /// It was double-clicked: fit the column to its content.
    Fit,
}

/// The narrowest and the widest a column can be dragged.
pub const MIN_COLUMN: f32 = 48.0;
pub const MAX_COLUMN: f32 = 900.0;

/// The width of a column being dragged: it started `start` wide when the
/// pointer was at `anchor`, and the pointer is at `x` now.
pub fn dragged_width(start: f32, anchor: f32, x: f32) -> f32 {
    (start + x - anchor).clamp(MIN_COLUMN, MAX_COLUMN)
}

/// The edge of a header cell that resizes its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// The right edge: the column grows to the right, as in [`Table`].
    Right,
    /// The left edge, for a column that is held to the right side of its
    /// list: it grows to the left, into the column that takes the rest.
    Left,
}

/// The cell of a column's header, `width` wide, with the handle that
/// resizes the column on its `edge`: a short line, in the accent colour
/// while `active` (the column is being dragged). A press on the handle
/// sends `grab`, a double click `fit`. [`Table`] draws its header with
/// it, and so does a list that lays its rows out itself, so that every
/// column is resized the same way. While a column is dragged the list
/// goes under [`resize_tracker`].
pub fn resizable<'a, M: Clone + 'a>(
    theme: &'a Theme,
    title: impl Into<Element<'a, M>>,
    width: f32,
    edge: Edge,
    active: bool,
    grab: M,
    fit: M,
) -> Element<'a, M> {
    let line = container(Space::new())
        .width(BORDER_WIDTH)
        .height(TABLE_HEADER_HEIGHT * 0.5)
        .style(style::resize_line(theme, true, active));
    let line = container(line).width(RESIZE_HANDLE_WIDTH).height(Length::Fill).center_y(Length::Fill);
    let line = match edge {
        Edge::Right => line.align_right(RESIZE_HANDLE_WIDTH),
        Edge::Left => line.align_left(RESIZE_HANDLE_WIDTH),
    };
    let handle = mouse_area(line)
        .interaction(iced::mouse::Interaction::ResizingHorizontally)
        .on_press(grab)
        .on_double_click(fit);
    let handle = container(handle).width(width);
    let handle = match edge {
        Edge::Right => handle.align_right(width),
        Edge::Left => handle.align_left(width),
    };
    iced::widget::stack![container(title).width(width).clip(true), handle].into()
}

/// `content` while one of its columns is being resized: the whole of it
/// follows the pointer, so the drag goes on when the pointer leaves the
/// handle. `drag` is called with the pointer's x as it moves, and
/// `release` is sent when the button is let go.
pub fn resize_tracker<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    release: M,
    drag: impl Fn(f32) -> M + 'a,
) -> Element<'a, M> {
    let tracker = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
        .interaction(iced::mouse::Interaction::ResizingHorizontally)
        .on_release(release)
        .on_move(move |point| drag(point.x));
    iced::widget::stack![content.into(), tracker].into()
}

/// The room a cell's content takes when it shows whole, for fitting a
/// column to its content: a rough measure, by the number of characters.
pub fn cell_width(cell: &Cell<'_>) -> f32 {
    let ui = |value: &str| value.chars().count() as f32 * UI * UI_ADVANCE;
    match cell {
        Cell::Empty => 0.0,
        Cell::Text(value) | Cell::Secondary(value) | Cell::Number(value) => ui(value),
        Cell::Mono(value) => value.chars().count() as f32 * MONO * MONO_ADVANCE,
        // The mark stands before the word.
        Cell::Status(_, word) => STATUS_DOT + 6.0 + ui(word),
        Cell::Tree(tree) => tree_width(tree),
    }
}

/// The width that shows the title of a column and the widest of `cells`
/// whole, in a column aligned to `align`.
pub fn fitted_width<'c>(title: &str, align: Align, cells: impl Iterator<Item = Cell<'c>>) -> f32 {
    // The title in small capitals, and the arrow of a sort after it.
    let title = (title.chars().count() + 3) as f32 * UI * UI_ADVANCE;
    let widest = cells.map(|cell| cell_width(&cell)).fold(title, f32::max);
    (widest + UI * UI_ADVANCE + SPACE_2 + end_gap(align)).ceil().clamp(MIN_COLUMN, MAX_COLUMN)
}

/// What happens to a header that is dragged sideways to move its column.
/// The first column, the name, stays where it is: it is never dragged and
/// nothing is dropped before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reorder {
    /// The header of `column` is being dragged and the pointer is nearest
    /// the gap before column `gap` (the number of columns for the gap
    /// after the last). Sent with every move of the pointer.
    Over { column: usize, gap: usize },
    /// The button was released: the column goes to the gap last reported.
    Drop,
    /// Escape was pressed during the drag: nothing moves.
    Cancel,
}

/// How far the pointer travels sideways from where a header was pressed
/// before the press is a drag. A press that stays within it sorts.
pub const DRAG_THRESHOLD: f32 = 4.0;

/// The gap a dragged header is dropped in when the pointer is `x` pixels
/// from the left edge of a table with columns `widths` wide (not scrolled
/// sideways): the gap before the first column whose middle is right of
/// the pointer, never the one before the name.
pub fn drop_gap(widths: &[f32], x: f32) -> usize {
    let mut left = SPACE_3;
    let mut gap = 1;
    for (index, width) in widths.iter().enumerate() {
        if index > 0 && left + width / 2.0 < x {
            gap = index + 1;
        }
        left += width + SPACE_3;
    }
    gap.min(widths.len().max(1))
}

/// Where `column` stands once it is dropped in `gap`, among the same
/// columns; `None` when that is where it stands already, or when the
/// name's place is asked for.
pub fn moved(column: usize, gap: usize) -> Option<usize> {
    if column == 0 || gap == 0 {
        return None;
    }
    let to = if gap > column { gap - 1 } else { gap };
    (to != column).then_some(to)
}

/// `items` with the one at `from` moved to stand at `to`.
pub fn reordered<T>(mut items: Vec<T>, from: usize, to: usize) -> Vec<T> {
    if from < items.len() {
        let item = items.remove(from);
        items.insert(to.min(items.len()), item);
    }
    items
}

/// The width that shows `chars` characters of UI text in a cell of a
/// column aligned to `align`, for fitting a column to its content.
pub fn width_for(chars: usize, align: Align) -> f32 {
    (chars as f32 * UI * UI_ADVANCE + SPACE_2 + end_gap(align)).ceil().clamp(MIN_COLUMN, MAX_COLUMN)
}

/// The space a cell keeps free at its right end. Columns are [`SPACE_3`]
/// apart and the line between two columns is at the right edge of the
/// left one, so text aligned to the left starts that far from the line
/// before it. Text aligned to the right gets the same distance from the
/// line after it.
pub fn end_gap(align: Align) -> f32 {
    match align {
        Align::Left => 0.0,
        Align::Right => SPACE_3,
    }
}

/// Where the line at the right edge of column `index` is, from the left
/// edge of a table with columns `widths` wide.
pub fn separator_x(widths: &[f32], index: usize) -> f32 {
    SPACE_3 + widths[..=index].iter().sum::<f32>() + index as f32 * SPACE_3
}

/// What moves a table sideways. `max` is the furthest it can go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sideways {
    /// The wheel turned over the rows by this many pixels each way. A
    /// sideways turn, or any turn with Shift held, moves the table.
    Wheel { x: f32, y: f32, max: f32 },
    /// The scrollbar was pressed: a drag starts.
    Grab,
    /// The pointer is at `x` while dragging; the table moves `scale`
    /// pixels for each pixel of the pointer.
    Drag { x: f32, scale: f32, max: f32 },
    /// The button was released.
    Drop,
}

impl Sideways {
    /// The offset after this, from `offset`. `shift` is whether Shift is
    /// held; `drag` is the application's memory of the drag in progress:
    /// where the pointer was when it started and the offset then.
    pub fn apply(self, offset: f32, shift: bool, drag: &mut Option<(Option<f32>, f32)>) -> f32 {
        match self {
            // The wheel reports how far the content moves, so the offset
            // goes the other way.
            Sideways::Wheel { x, y, max } => {
                let turn = if x != 0.0 {
                    x
                } else if shift {
                    y
                } else {
                    0.0
                };
                (offset.min(max) - turn).clamp(0.0, max)
            }
            Sideways::Grab => {
                *drag = Some((None, offset));
                offset
            }
            Sideways::Drag { x, scale, max } => match drag {
                Some((anchor, start)) => {
                    let anchor = *anchor.get_or_insert(x);
                    (start.min(max) + (x - anchor) * scale).clamp(0.0, max)
                }
                None => offset,
            },
            Sideways::Drop => {
                *drag = None;
                offset
            }
        }
    }
}

/// How a table `total` pixels wide lays out columns `widths` wide: whole,
/// or with the first in place and the rest scrolling sideways.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// The room the columns after the first have, and how wide they are
    /// with the padding that ends the row.
    pub view: f32,
    pub content: f32,
}

impl Span {
    pub fn new(widths: &[f32], total: f32) -> Self {
        let first = widths.first().copied().unwrap_or(0.0);
        let rest = &widths[widths.len().min(1)..];
        let content = rest.iter().sum::<f32>() + rest.len().saturating_sub(1) as f32 * SPACE_3 + SPACE_3;
        Self { view: (total - SPACE_3 - first - SPACE_3).max(0.0), content }
    }

    /// Whether the columns do not fit, so the table scrolls sideways.
    pub fn scrolls(&self) -> bool {
        self.content > self.view + 0.5
    }

    /// The furthest the table scrolls sideways.
    pub fn max(&self) -> f32 {
        (self.content - self.view).max(0.0)
    }
}

/// Whether a list `content` pixels long seen through `viewport` pixels is
/// so long that the thumb of a plain scrollbar would be shorter than
/// [`scroll::MIN_THUMB`]: the table then draws the thumb itself.
pub fn needs_own_thumb(viewport: f32, content: f32) -> bool {
    content > viewport && viewport > 0.0 && viewport * viewport / content < scroll::MIN_THUMB
}

/// The rows to build for a viewport `height` pixels tall scrolled down by
/// `offset` pixels, out of `rows`: the visible ones plus the overscan.
pub fn visible_rows(offset: f32, height: f32, rows: usize) -> Range<usize> {
    let total = rows as f32 * ROW_HEIGHT;
    // The application's offset can be stale after the list shrank.
    let offset = offset.clamp(0.0, (total - height).max(0.0));
    let first = (offset / ROW_HEIGHT).floor() as usize;
    let count = (height / ROW_HEIGHT).ceil() as usize + 1;
    first.saturating_sub(OVERSCAN).min(rows)..(first + count + OVERSCAN).min(rows)
}

/// The width of each column, in pixels, in a table `total` pixels wide:
/// fixed columns as given, the rest shared out by portion.
pub fn column_widths(columns: &[Column], total: f32) -> Vec<f32> {
    let gaps = columns.len().saturating_sub(1) as f32 * SPACE_3;
    let mut widths: Vec<Option<f32>> =
        columns.iter().map(|c| if let ColumnWidth::Fixed(width) = c.width { Some(width) } else { None }).collect();
    // A column whose share would be under its minimum takes the minimum,
    // and the others share what is left: again, until none falls short.
    loop {
        let taken: f32 = widths.iter().flatten().sum();
        let portions: u32 = columns
            .iter()
            .zip(&widths)
            .map(|(c, width)| match (c.width, width) {
                (ColumnWidth::Fill(portion), None) => portion as u32,
                _ => 0,
            })
            .sum();
        let share = ((total - 2.0 * SPACE_3 - gaps - taken) / portions.max(1) as f32).max(0.0);
        let mut short = false;
        for (c, width) in columns.iter().zip(&mut widths) {
            if let (ColumnWidth::Fill(portion), None) = (c.width, &width)
                && portion as f32 * share < c.min
            {
                *width = Some(c.min);
                short = true;
            }
        }
        if !short {
            let shared: Vec<f32> = columns
                .iter()
                .zip(widths)
                .map(|(c, width)| match (c.width, width) {
                    (_, Some(width)) => width,
                    (ColumnWidth::Fill(portion), None) => portion as f32 * share,
                    (ColumnWidth::Fixed(width), None) => width,
                })
                .collect();
            if !Span::new(&shared, total).scrolls() {
                return shared;
            }
            // Even at their minimum the columns do not fit: the table
            // scrolls sideways, and the sharing columns take their roomy
            // width instead of being squeezed for nothing.
            return columns
                .iter()
                .zip(shared)
                .map(|(c, width)| if matches!(c.width, ColumnWidth::Fill(_)) { c.roomy.max(width) } else { width })
                .collect();
        }
    }
}

/// `value` as it fits in `width` pixels at `advance` pixels a character:
/// whole, or cut and ended with an ellipsis. The flag says it was cut.
pub fn fit(value: Cow<'_, str>, width: f32, advance: f32) -> (Cow<'_, str>, bool) {
    let room = (width / advance).floor().max(1.0) as usize;
    if value.chars().count() <= room {
        return (value, false);
    }
    let kept: String = value.chars().take(room.saturating_sub(1)).collect();
    (Cow::Owned(format!("{}\u{2026}", kept.trim_end())), true)
}

/// Like [`fit`], but cut at the start, so the end stays: for a path,
/// whose last part (the file's name) says the most.
pub fn fit_end(value: Cow<'_, str>, width: f32, advance: f32) -> (Cow<'_, str>, bool) {
    let room = (width / advance).floor().max(1.0) as usize;
    let length = value.chars().count();
    if length <= room {
        return (value, false);
    }
    let kept: String = value.chars().skip(length - room.saturating_sub(1)).collect();
    (Cow::Owned(format!("\u{2026}{}", kept.trim_start())), true)
}

/// How wide a character of UI text is taken to be, as a share of its size.
pub const UI_TEXT_ADVANCE: f32 = UI_ADVANCE;

/// A table. Build it with [`Table::new`], then [`Table::view`].
pub struct Table<'a, M> {
    theme: &'a Theme,
    columns: &'a [Column],
    rows: usize,
    cells: Box<dyn Fn(usize) -> Vec<Cell<'a>> + 'a>,
    offset: f32,
    sort: Option<Sort>,
    selected: Box<dyn Fn(usize) -> bool + 'a>,
    focused: bool,
    /// The row with the focus ring: the one the keyboard is on.
    ring: Option<usize>,
    /// The column whose edge is being dragged.
    resizing: Option<usize>,
    /// Rows drawn dimmed: gone, and only kept so that nothing moves.
    dimmed: Box<dyn Fn(usize) -> bool + 'a>,
    /// A line under the header, e.g. "4 new", and what pressing it sends.
    notice: Option<(String, M)>,
    on_hover: Option<Rc<dyn Fn(bool) -> M + 'a>>,
    /// The pointer is over the table: the scrollbar shows.
    hovered: bool,
    /// How far the columns after the first are scrolled sideways.
    sideways: f32,
    /// The sideways scrollbar is being dragged.
    sideways_dragging: bool,
    on_sideways: Option<Rc<dyn Fn(Sideways) -> M + 'a>>,
    /// Draw bars in place of rows: the first list is still being read.
    loading: bool,
    /// Draw a line along the top: the list is being read again.
    refreshing: bool,
    id: Option<Id>,
    on_sort: Option<Box<dyn Fn(usize) -> M + 'a>>,
    on_select: Option<Box<dyn Fn(usize) -> M + 'a>>,
    on_scroll: Option<Rc<dyn Fn(f32, f32) -> M + 'a>>,
    on_context: Option<Box<dyn Fn(usize) -> M + 'a>>,
    on_pointer: Option<Rc<dyn Fn(Point) -> M + 'a>>,
    on_resize: Option<Rc<dyn Fn(usize, Resize) -> M + 'a>>,
    on_toggle: Option<Rc<dyn Fn(usize) -> M + 'a>>,
    /// The column whose header is being dragged and the gap it is over.
    reordering: Option<(usize, usize)>,
    on_reorder: Option<Rc<dyn Fn(Reorder) -> M + 'a>>,
}

impl<'a, M: Clone + 'a> Table<'a, M> {
    /// A table of `rows` rows. `cells` returns the cells of a row, in
    /// column order; it is only called for the rows in view.
    pub fn new(
        theme: &'a Theme,
        columns: &'a [Column],
        rows: usize,
        cells: impl Fn(usize) -> Vec<Cell<'a>> + 'a,
    ) -> Self {
        Self {
            theme,
            columns,
            rows,
            cells: Box::new(cells),
            offset: 0.0,
            sort: None,
            selected: Box::new(|_| false),
            focused: true,
            ring: None,
            resizing: None,
            dimmed: Box::new(|_| false),
            notice: None,
            on_hover: None,
            hovered: false,
            sideways: 0.0,
            sideways_dragging: false,
            on_sideways: None,
            loading: false,
            refreshing: false,
            id: None,
            on_sort: None,
            on_select: None,
            on_scroll: None,
            on_context: None,
            on_pointer: None,
            on_resize: None,
            on_toggle: None,
            reordering: None,
            on_reorder: None,
        }
    }

    /// Let the columns be put in another order: a header that is pressed
    /// and dragged sideways reports where its column would go, and a
    /// plain press still sorts. The application keeps the order, hands
    /// the columns back in it, and says with [`Table::reordering`] what
    /// is being dragged, for the line that marks the gap.
    pub fn on_reorder(mut self, f: impl Fn(Reorder) -> M + 'a) -> Self {
        self.on_reorder = Some(Rc::new(f));
        self
    }

    /// The column being dragged and the gap it is over, as
    /// [`Reorder::Over`] last said; `None` when no header is dragged.
    pub fn reordering(mut self, reordering: Option<(usize, usize)>) -> Self {
        self.reordering = reordering;
        self
    }

    /// Called with the row whose chevron was pressed, in a table whose
    /// first cells are [`Cell::Tree`]. The application opens or closes the
    /// row and hands back the rows as they are then.
    pub fn on_toggle(mut self, f: impl Fn(usize) -> M + 'a) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    /// The vertical scroll offset last reported through [`Table::on_scroll`].
    pub fn offset(mut self, offset: f32) -> Self {
        self.offset = offset;
        self
    }

    /// The sort to show in the header. The application orders the rows.
    pub fn sort(mut self, sort: Option<Sort>) -> Self {
        self.sort = sort;
        self
    }

    /// The one selected row, if any.
    pub fn selected(mut self, row: Option<usize>) -> Self {
        self.selected = Box::new(move |index| row == Some(index));
        self
    }

    /// Which rows are selected; asked only for the rows in view.
    pub fn selection(mut self, selected: impl Fn(usize) -> bool + 'a) -> Self {
        self.selected = Box::new(selected);
        self
    }

    /// Whether the table has the keyboard focus. Without it selected rows
    /// are filled more quietly and lose their accent line.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// The id of the scrolling body, for scroll operations.
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Called with the column whose header was pressed.
    pub fn on_sort(mut self, f: impl Fn(usize) -> M + 'a) -> Self {
        self.on_sort = Some(Box::new(f));
        self
    }

    /// Called with the row that was pressed.
    pub fn on_select(mut self, f: impl Fn(usize) -> M + 'a) -> Self {
        self.on_select = Some(Box::new(f));
        self
    }

    /// The row the keyboard is on, which gets the focus ring. Pass it only
    /// while the keyboard is in use: a press does not show a ring.
    pub fn ring(mut self, row: Option<usize>) -> Self {
        self.ring = row;
        self
    }

    /// Which rows are dimmed to 45 %; asked only for the rows in view.
    pub fn dimmed(mut self, dimmed: impl Fn(usize) -> bool + 'a) -> Self {
        self.dimmed = Box::new(dimmed);
        self
    }

    /// A line under the header that says something about the list, e.g.
    /// how many new rows wait, and the message pressing it sends.
    pub fn notice(mut self, notice: Option<(String, M)>) -> Self {
        self.notice = notice;
        self
    }

    /// Called when the pointer comes over the table and when it leaves,
    /// so the application can keep rows from moving under it.
    pub fn on_hover(mut self, f: impl Fn(bool) -> M + 'a) -> Self {
        self.on_hover = Some(Rc::new(f));
        self
    }

    /// How far the table is scrolled sideways, in pixels. A table whose
    /// columns do not fit its width keeps their widths and scrolls: the
    /// first column stays in place and the others move under its edge.
    /// The table keeps no state, so the application holds the offset and
    /// changes it as [`Table::on_sideways`] reports; an offset past the
    /// end is drawn as the end.
    pub fn sideways(mut self, offset: f32, dragging: bool) -> Self {
        self.sideways = offset.max(0.0);
        self.sideways_dragging = dragging;
        self
    }

    /// Called for what moves the table sideways: the wheel over its rows
    /// and the scrollbar along its bottom.
    pub fn on_sideways(mut self, f: impl Fn(Sideways) -> M + 'a) -> Self {
        self.on_sideways = Some(Rc::new(f));
        self
    }

    /// Whether the pointer is over the table, as [`Table::on_hover`] last
    /// said. A very long list draws its own scrollbar thumb, which like
    /// every scrollbar shows only under the pointer.
    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    /// Make the columns resizable: the right edge of each header cell is
    /// a handle that reports what happens to it. The application keeps
    /// the widths and says with [`Table::resizing`] which column is being
    /// dragged.
    pub fn on_resize(mut self, f: impl Fn(usize, Resize) -> M + 'a) -> Self {
        self.on_resize = Some(Rc::new(f));
        self
    }

    /// The column whose edge is being dragged, if any.
    pub fn resizing(mut self, column: Option<usize>) -> Self {
        self.resizing = column;
        self
    }

    /// Show the table as loading for the first time: the header, and in
    /// place of rows as many skeleton rows as fit, with flat bars where
    /// the cells will be. Rows that are already shown are never replaced
    /// by this: use [`Table::refreshing`] for them.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// The list is being read again: the rows stay and a line in the info
    /// colour runs along the top edge.
    pub fn refreshing(mut self, refreshing: bool) -> Self {
        self.refreshing = refreshing;
        self
    }

    /// Called with the new vertical offset and the height of the rows in
    /// view when the body scrolls. Without it the table cannot know which
    /// rows are in view.
    pub fn on_scroll(mut self, f: impl Fn(f32, f32) -> M + 'a) -> Self {
        self.on_scroll = Some(Rc::new(f));
        self
    }

    /// Called with the row that was pressed with the right button, for a
    /// context menu.
    pub fn on_context(mut self, f: impl Fn(usize) -> M + 'a) -> Self {
        self.on_context = Some(Box::new(f));
        self
    }

    /// Called with the pointer's position in the table as it moves over
    /// the rows, so a context menu can open where the pointer is.
    pub fn on_pointer(mut self, f: impl Fn(Point) -> M + 'a) -> Self {
        self.on_pointer = Some(Rc::new(f));
        self
    }

    pub fn view(self) -> Element<'a, M> {
        let Table {
            theme,
            columns,
            rows,
            cells,
            offset,
            sort,
            selected,
            focused,
            ring,
            resizing,
            dimmed,
            notice,
            hovered,
            sideways,
            sideways_dragging,
            on_sideways,
            on_hover,
            loading,
            refreshing,
            id,
            on_sort,
            on_select,
            on_scroll,
            on_context,
            on_pointer,
            on_resize,
            on_toggle,
            reordering,
            on_reorder,
        } = self;
        let padding = Padding::from([0.0, SPACE_3]);

        responsive(move |size| {
            let widths = column_widths(columns, size.width);
            // Columns that do not fit keep their widths: the first stays
            // and the others scroll sideways under its edge.
            let span = Span::new(&widths, size.width);
            let shift = sideways.min(span.max());
            let line_of = move |cells: Vec<Element<'a, M>>| -> iced::widget::Row<'a, M> {
                if !span.scrolls() {
                    return row(cells).spacing(SPACE_3).padding(padding);
                }
                let mut cells = cells.into_iter();
                let first = cells.next().unwrap_or_else(|| Space::new().into());
                let rest: Element<'a, M> = row(cells).spacing(SPACE_3).into();
                row![first, slide(rest, shift, span.view)]
                    .spacing(SPACE_3)
                    .padding(Padding { left: SPACE_3, ..Padding::ZERO })
            };

            let column_edges: Rc<[f32]> = widths.as_slice().into();
            // The header stays in place above the scrolling rows.
            let mut header: Vec<Element<'a, M>> = Vec::with_capacity(columns.len());
            for (index, (column, width)) in columns.iter().zip(&widths).enumerate() {
                let sorted = sort.filter(|s| s.column == index).map(|s| s.descending);
                let dragged = reordering.is_some_and(|(column, _)| column == index);
                let on_press = on_sort.as_ref().map(|f| f(index));
                let title = header_title(theme, &column.title, column.align, sorted, dragged, on_press);
                // Dragged sideways, the header moves its column. The name
                // stays first.
                let title = match on_reorder.clone().filter(|_| index > 0) {
                    Some(on_reorder) => {
                        let left = separator_x(&widths, index) - *width;
                        let all = column_edges.clone();
                        let over = on_reorder.clone();
                        grip(
                            title,
                            Box::new(move |x| over(Reorder::Over { column: index, gap: drop_gap(&all, left + x) })),
                            on_reorder(Reorder::Drop),
                            on_reorder(Reorder::Cancel),
                        )
                    }
                    None => title,
                };
                // The right edge of the cell resizes the column.
                let cell: Element<'a, M> = match &on_resize {
                    Some(on_resize) => resizable(
                        theme,
                        title,
                        *width,
                        Edge::Right,
                        resizing == Some(index),
                        on_resize(index, Resize::Grab(*width)),
                        on_resize(index, Resize::Fit),
                    ),
                    None => container(title).width(*width).clip(true).into(),
                };
                header.push(cell);
            }
            let header = line_of(header).height(TABLE_HEADER_HEIGHT);
            let header = container(header).width(Length::Fill).style(style::table_head(theme));
            // The edge under the header: a hairline, or the refresh line.
            let edge: Element<'a, M> = if refreshing {
                container(Space::new()).width(Length::Fill).height(2).style(style::refresh_line(theme)).into()
            } else {
                widget::divider_h(theme)
            };
            if loading {
                let fit = ((size.height - TABLE_HEADER_HEIGHT) / ROW_HEIGHT).floor().max(1.0) as usize;
                let mut bars = column![];
                for index in 0..fit {
                    let mut line: Vec<Element<'a, M>> = Vec::with_capacity(columns.len());
                    for (at, (column, width)) in columns.iter().zip(&widths).enumerate() {
                        // Bars of varied length, the same on every draw.
                        let share = [0.72, 0.5, 0.86, 0.6, 0.44][(index * 3 + at) % 5];
                        let bar = container(Space::new()).width(width * share).height(8).style(style::skeleton(theme));
                        let end = Padding { right: end_gap(column.align), ..Padding::ZERO };
                        let cell = container(bar).width(*width).padding(end);
                        line.push(match column.align {
                            Align::Left => cell.into(),
                            Align::Right => cell.align_right(*width).into(),
                        });
                    }
                    let line = line_of(line).align_y(Alignment::Center);
                    bars =
                        bars.push(container(line).center_y(ROW_HEIGHT - BORDER_WIDTH)).push(widget::divider_h(theme));
                }
                return column![header, edge, bars].width(Length::Fill).height(Length::Fill).into();
            }

            let range = visible_rows(offset, size.height - TABLE_HEADER_HEIGHT - BORDER_WIDTH, rows);
            let above = range.start as f32 * ROW_HEIGHT;
            let below = (rows - range.end) as f32 * ROW_HEIGHT;
            let mut list = column![Space::new().height(above)];
            for index in range {
                let state = RowState { selected: selected(index), focused };
                let mut line: Vec<Element<'a, M>> = Vec::with_capacity(columns.len());
                let alpha = if dimmed(index) { DISABLED_ALPHA } else { 1.0 };
                let mut row_cells = cells(index);
                // A row that only says something is not held to the name
                // column: it has the width of the table for its sentence.
                let says = matches!(row_cells.first(), Some(Cell::Tree(tree)) if tree.note);
                if says {
                    row_cells.truncate(1);
                }
                for ((column, width), cell) in columns.iter().zip(&widths).zip(row_cells) {
                    let whole = (size.width - 2.0 * SPACE_3).max(*width);
                    let width = if says { &whole } else { width };
                    let gap = end_gap(column.align);
                    let end = Padding { right: gap, ..Padding::ZERO };
                    let toggle = on_toggle.as_ref().map(|f| f(index));
                    let cell =
                        container(cell_view(theme, cell, *width - gap, alpha, toggle)).width(Length::Fill).clip(true);
                    let cell = match column.align {
                        Align::Left => cell,
                        Align::Right => cell.align_right(Length::Fill),
                    };
                    let cell = container(cell).width(*width).padding(end);
                    line.push(match column.align {
                        Align::Left => cell.into(),
                        Align::Right => cell.align_right(*width).into(),
                    });
                }
                let line =
                    if says { row(line).padding(Padding { left: SPACE_3, ..Padding::ZERO }) } else { line_of(line) };
                let line = line.align_y(Alignment::Center);
                // The fill and the hairline under it make up ROW_HEIGHT.
                let fill = button(container(line).center_y(Length::Fill))
                    .width(Length::Fill)
                    .height(ROW_HEIGHT - BORDER_WIDTH)
                    .padding(0)
                    .style(style::table_row_in(theme, state))
                    .on_press_maybe(on_select.as_ref().map(|f| f(index)));
                let accent = container(Space::new())
                    .width(2)
                    .height(ROW_HEIGHT - BORDER_WIDTH)
                    .style(style::table_row_line(theme, state));
                let fill = focus::ring_inside(theme, fill, ring == Some(index), RADIUS_SM);
                let line: Element<'a, M> = iced::widget::stack![fill, accent].into();
                let line = match &on_context {
                    Some(on_context) => mouse_area(line).on_right_press(on_context(index)).into(),
                    None => line,
                };
                list = list.push(column![line, widget::divider_h(theme)]);
            }
            list = list.push(Space::new().height(below));
            // The wheel over the rows is reported for the application to
            // move the columns on a sideways turn, or on one with Shift.
            // It is only overheard: the scrollable around the rows must
            // still get it, to scroll up and down. (A mouse area would
            // keep the wheel to itself and the list would stand still.)
            let list: Element<'a, M> = match on_sideways.clone().filter(|_| span.scrolls()) {
                Some(on_sideways) => overhear_wheel(
                    list.into(),
                    Box::new(move |delta| {
                        let (x, y) = match delta {
                            iced::mouse::ScrollDelta::Lines { x, y } => (x * WHEEL_LINE, y * WHEEL_LINE),
                            iced::mouse::ScrollDelta::Pixels { x, y } => (x, y),
                        };
                        on_sideways(Sideways::Wheel { x, y, max: span.max() })
                    }),
                ),
                None => list.into(),
            };
            // In a very long list the thumb of iced's scrollbar shrinks to
            // a sliver. Its bar then stays in use but unseen, and a thumb
            // of at least the minimum length is drawn over it.
            let content = rows as f32 * ROW_HEIGHT;
            let own_thumb = needs_own_thumb(size.height - TABLE_HEADER_HEIGHT - BORDER_WIDTH, content);
            let mut body =
                scrollable(list).direction(scroll::vertical()).width(Length::Fill).height(Length::Fill).style(
                    move |base: &iced::Theme, status| {
                        let mut style = scroll::style(theme)(base, status);
                        if own_thumb {
                            style.vertical_rail.scroller.background = iced::Color::TRANSPARENT.into();
                        }
                        style
                    },
                );
            if let Some(id) = &id {
                body = body.id(id.clone());
            }
            if let Some(on_scroll) = on_scroll.clone() {
                body =
                    body.on_scroll(move |viewport| on_scroll(viewport.absolute_offset().y, viewport.bounds().height));
            }
            // iced keeps how far the rows are scrolled by the place of the
            // scrollable in the page, and forgets it when the page around
            // the table changes shape (a panel opens beside it, a menu
            // over it, a line above it). The application's offset is then
            // what the rows go back to.
            let body = keep_place(body.into(), offset);
            let body: Element<'a, M> = if own_thumb && hovered {
                let thumb = responsive(move |track| {
                    let Some((start, length)) = scroll::thumb(track.height, content, offset, track.height) else {
                        return Space::new().into();
                    };
                    let color = scroll::thumb_color(theme, scroll::Show::Resting);
                    let thumb =
                        container(Space::new()).width(scroll::WIDTH).height(length).style(move |_| container::Style {
                            background: color.map(Into::into),
                            border: iced::border::rounded(RADIUS_FULL),
                            ..container::Style::default()
                        });
                    container(column![Space::new().height(start), thumb]).align_right(Length::Fill).into()
                });
                iced::widget::stack![body, thumb].into()
            } else {
                body
            };
            // The sideways scrollbar lies along the bottom, under the
            // columns that scroll, while the pointer is on the table.
            let bar = on_sideways.clone().filter(|_| span.scrolls() && (hovered || sideways_dragging));
            let body: Element<'a, M> = match bar {
                Some(on_sideways) => {
                    let track = (span.view - scroll::WIDTH - SPACE_1).max(0.0);
                    let (start, length) = scroll::thumb(span.view, span.content, shift, track).unwrap_or((0.0, track));
                    let show = if sideways_dragging { scroll::Show::Active } else { scroll::Show::Resting };
                    let color = scroll::thumb_color(theme, show);
                    let thumb =
                        container(Space::new()).width(length).height(scroll::WIDTH).style(move |_| container::Style {
                            background: color.map(Into::into),
                            border: iced::border::rounded(RADIUS_FULL),
                            ..container::Style::default()
                        });
                    let rail = mouse_area(
                        container(row![Space::new().width(start), thumb])
                            .width(track)
                            .padding(Padding::from([2.0, 0.0])),
                    )
                    .on_press(on_sideways(Sideways::Grab));
                    let left = size.width - span.view;
                    let placed = container(rail).padding(Padding { left, ..Padding::ZERO }).align_bottom(Length::Fill);
                    iced::widget::stack![body, placed].into()
                }
                None => body,
            };
            // The pointer is reported in the table's own coordinates.
            let body: Element<'a, M> = match on_pointer.clone() {
                Some(on_pointer) => mouse_area(body)
                    .on_move(move |point| on_pointer(Point::new(point.x, point.y + TABLE_HEADER_HEIGHT + BORDER_WIDTH)))
                    .into(),
                None => body,
            };
            // What the list has to say goes between the header and the rows.
            let mut table = column![header, edge].width(Length::Fill).height(Length::Fill);
            if let Some((label, on_press)) = notice.clone() {
                let line = button(text(label).size(UI_SMALL).font(font::UI_MEDIUM).color(theme.color(T::AccentText)))
                    .width(Length::Fill)
                    .padding(Padding::from([SPACE_1, SPACE_3]))
                    .style(style::table_header(theme, false))
                    .on_press(on_press);
                table = table.push(line).push(widget::divider_h(theme));
            }
            let table: Element<'a, M> = table.push(body).into();
            let table: Element<'a, M> = match on_hover.clone() {
                Some(on_hover) => mouse_area(table).on_enter(on_hover(true)).on_exit(on_hover(false)).into(),
                None => table,
            };
            // An accent line marks the gap a dragged header would be
            // dropped in, down the whole table. The layer is always there,
            // empty when nothing is dragged, so that the header keeps its
            // memory of the press while the line comes and goes.
            let mark: Element<'a, M> = match reordering.filter(|(column, gap)| moved(*column, *gap).is_some()) {
                Some((_, gap)) => {
                    let at = separator_x(&widths, gap.clamp(1, widths.len()) - 1) - shift;
                    // Under the name's edge the gap is out of view: the
                    // line stands at that edge.
                    let at = at.max(separator_x(&widths, 0)).min(size.width - DROP_LINE);
                    let line = container(Space::new())
                        .width(DROP_LINE)
                        .height(Length::Fill)
                        .style(style::resize_line(theme, true, true));
                    container(line).padding(Padding { left: (at - DROP_LINE / 2.0).max(0.0), ..Padding::ZERO }).into()
                }
                None => Space::new().into(),
            };
            let table: Element<'a, M> = iced::widget::stack![table, mark].into();
            // While the sideways scrollbar is dragged the whole table
            // follows the pointer too.
            let table: Element<'a, M> = match on_sideways.clone().filter(|_| sideways_dragging && span.scrolls()) {
                Some(on_sideways) => {
                    let track = (span.view - scroll::WIDTH - SPACE_1).max(0.0);
                    let length =
                        scroll::thumb(span.view, span.content, shift, track).map_or(track, |(_, length)| length);
                    let scale = if track > length { span.max() / (track - length) } else { 0.0 };
                    let release = on_sideways(Sideways::Drop);
                    let tracker = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
                        .on_release(release)
                        .on_move(move |point| on_sideways(Sideways::Drag { x: point.x, scale, max: span.max() }));
                    iced::widget::stack![table, tracker].into()
                }
                None => table,
            };
            // While a column is dragged the whole table follows the
            // pointer, so the drag goes on when it leaves the handle.
            match on_resize.clone().zip(resizing) {
                Some((on_resize, column)) => {
                    resize_tracker(table, on_resize(column, Resize::Drop), move |x| on_resize(column, Resize::Drag(x)))
                }
                None => table,
            }
        })
        .into()
    }
}

/// A cell `width` pixels wide. Text that does not fit is cut, and the
/// whole of it shows in a tooltip.
fn cell_view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    cell: Cell<'a>,
    width: f32,
    alpha: f32,
    toggle: Option<M>,
) -> Element<'a, M> {
    let plain = |value: Cow<'a, str>, token: T| {
        let color = theme.color(token);
        text(value).size(UI).color(iced::Color { a: color.a * alpha, ..color }).wrapping(Wrapping::None)
    };
    let (shown, whole): (Element<'a, M>, Option<String>) = match cell {
        Cell::Empty => (Space::new().into(), None),
        Cell::Text(value) | Cell::Secondary(value) if value.is_empty() => {
            let _ = value;
            (Space::new().into(), None)
        }
        Cell::Text(value) => {
            let whole = value.to_string();
            let (value, cut) = fit(value, width, UI * UI_ADVANCE);
            (plain(value, T::Text).into(), cut.then_some(whole))
        }
        Cell::Secondary(value) => {
            let whole = value.to_string();
            let (value, cut) = fit(value, width, UI * UI_ADVANCE);
            (plain(value, T::TextSecondary).into(), cut.then_some(whole))
        }
        Cell::Mono(value) => {
            let whole = value.to_string();
            let (value, cut) = fit(value, width, MONO * MONO_ADVANCE);
            (plain(value, T::Text).size(MONO).font(font::MONO).into(), cut.then_some(whole))
        }
        // Figures of one width, so the digits of a column line up.
        Cell::Number(value) => (plain(value, T::TextSecondary).size(MONO).font(font::MONO).into(), None),
        Cell::Status(state, word) => {
            let whole = word.to_string();
            let (word, cut) = fit(word, width - STATUS_DOT - 6.0, UI * UI_ADVANCE);
            (status::status(theme, state, word), cut.then_some(whole))
        }
        Cell::Tree(tree) => {
            let room = (width - tree_chrome(&tree)).max(0.0);
            let TreeCell { depth, toggle: open, icon, kind, label, badge, flag, status: trailing, note, aside } = tree;
            let chevron: Element<'a, M> = match open {
                Some(open) => {
                    let glyph = if open { Icon::ChevronDown } else { Icon::ChevronRight };
                    button(widget::icon(theme, glyph, ICON_SM, T::TextSecondary))
                        .padding((FOLD_MARKER - ICON_SM) / 2.0)
                        .style(style::fold_marker(theme))
                        .on_press_maybe(toggle)
                        .into()
                }
                None => Space::new().width(FOLD_MARKER).into(),
            };
            let mut line =
                row![Space::new().width(depth as f32 * TREE_INDENT), chevron].spacing(0).align_y(Alignment::Center);
            line = line.push(Space::new().width(NAV_GAP));
            if let Some(icon) = icon.filter(|_| !note) {
                let glyph = widget::icon(theme, icon, ICON_MD, T::TextSecondary);
                let glyph = if kind.is_empty() { glyph } else { tip::tip(theme, glyph, kind.into_owned()) };
                line = line.push(glyph).push(Space::new().width(NAV_GAP));
            }
            let whole = label.to_string();
            let (label, cut) = fit(label, room, UI * UI_ADVANCE);
            // The name comes first: the remark has what the name leaves,
            // cut if need be, and its tooltip says it whole.
            let left = room - label.chars().count() as f32 * UI * UI_ADVANCE - SPACE_2;
            let label: Element<'a, M> = plain(label, if note { T::TextMuted } else { T::Text }).into();
            line = line.push(if cut { tip::tip(theme, label, whole) } else { label });
            // What is wrong has what the name leaves, before the remark
            // does: cut if need be, whole in its tooltip, and left out
            // when there is no room for a few letters of it.
            let flag_chrome = NAV_GAP + ICON_XS + 3.0 * SPACE_1;
            let flag = flag.filter(|_| left - flag_chrome >= 6.0 * UI_SMALL * UI_ADVANCE).map(|flag| {
                let whole = flag.to_string();
                let (shown, cut) = fit(flag, left - flag_chrome, UI_SMALL * UI_ADVANCE);
                (shown, cut.then_some(whole))
            });
            let taken = |(shown, _): &(Cow<'a, str>, Option<String>)| {
                flag_chrome + shown.chars().count() as f32 * UI_SMALL * UI_ADVANCE
            };
            let left = left - flag.as_ref().map_or(0.0, taken);
            if let Some((words, why)) = aside.filter(|_| left >= 3.0 * UI_SMALL * UI_ADVANCE) {
                let (words, _) = fit(words, left, UI_SMALL * UI_ADVANCE);
                let words = text(words).size(UI_SMALL).color(theme.color(T::TextMuted)).wrapping(Wrapping::None);
                line = line.push(Space::new().width(SPACE_2)).push(tip::tip(theme, words, why.into_owned()));
            }
            if let Some((state, word)) = trailing {
                line = line.push(Space::new().width(SPACE_3)).push(status::status(theme, state, word));
            }
            // The OOM count first, then what else is wrong.
            let badges = [(badge.map(|badge| (badge, None)), Icon::OomKilled), (flag, Icon::CircleAlert)];
            for ((badge, whole), glyph) in badges.into_iter().filter_map(|(badge, glyph)| Some((badge?, glyph))) {
                let mark = widget::icon(theme, glyph, ICON_XS, T::DangerText);
                let word = text(badge).size(UI_SMALL).font(font::UI_MEDIUM).color(theme.color(T::DangerText));
                let badge: Element<'a, M> =
                    container(row![mark, word.wrapping(Wrapping::None)].spacing(SPACE_1).align_y(Alignment::Center))
                        .padding(Padding::from([0.0, SPACE_1]))
                        .style(style::danger_badge(theme))
                        .into();
                let badge = match whole {
                    Some(whole) => tip::tip(theme, badge, whole),
                    None => badge,
                };
                line = line.push(Space::new().width(NAV_GAP)).push(badge);
            }
            (line.into(), None)
        }
    };
    match whole {
        Some(whole) => tip::tip(theme, shown, whole),
        None => shown,
    }
}

/// The scrollable `content`, scrolled down to `offset` whenever it starts
/// anew: iced starts a scrollable at its top each time the widgets around
/// it change shape, since it remembers the position by the scrollable's
/// place among them. Once it has started, the scrollable moves as the
/// user scrolls it and `offset` only follows.
fn keep_place<'a, M: 'a>(content: Element<'a, M>, offset: f32) -> Element<'a, M> {
    Element::new(KeepPlace { content, offset })
}

struct KeepPlace<'a, M> {
    content: Element<'a, M>,
    offset: f32,
}

/// Whether the scrollable has been put where the application has it.
#[derive(Default)]
struct Placed(bool);

/// Scrolls every scrollable it meets down to `offset`; the table has one.
struct ScrollDown(f32);

impl iced::advanced::widget::Operation for ScrollDown {
    fn traverse(&mut self, _operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {}

    fn scrollable(
        &mut self,
        _id: Option<&iced::widget::Id>,
        _bounds: iced::Rectangle,
        _content_bounds: iced::Rectangle,
        _translation: iced::Vector,
        state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        state.scroll_to(iced::widget::scrollable::AbsoluteOffset { x: None, y: Some(self.0) });
    }
}

impl<M> iced::advanced::Widget<M, iced::Theme, iced::Renderer> for KeepPlace<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        iced::advanced::widget::tree::Tag::of::<Placed>()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        iced::advanced::widget::tree::State::new(Placed::default())
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        vec![iced::advanced::widget::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> iced::Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        let node = self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits);
        let placed = tree.state.downcast_mut::<Placed>();
        if !placed.0 {
            // A scrollable that has just started is at its top, which is
            // also where a list that has just opened is.
            placed.0 = true;
            if self.offset > 0.0 {
                let layout = iced::advanced::Layout::new(&node);
                let mut down = ScrollDown(self.offset);
                self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, &mut down);
            }
        }
        node
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, M>,
        viewport: &iced::Rectangle,
    ) {
        let tree = &mut tree.children[0];
        self.content.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

/// `content`, with every turn of the wheel over it reported through
/// `on_wheel` and left for the widgets around it to use.
fn overhear_wheel<'a, M: 'a>(
    content: Element<'a, M>,
    on_wheel: Box<dyn Fn(iced::mouse::ScrollDelta) -> M + 'a>,
) -> Element<'a, M> {
    Element::new(Overhear { content, on_wheel })
}

struct Overhear<'a, M> {
    content: Element<'a, M>,
    on_wheel: Box<dyn Fn(iced::mouse::ScrollDelta) -> M + 'a>,
}

impl<M> iced::advanced::Widget<M, iced::Theme, iced::Renderer> for Overhear<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> iced::Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        self.content.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content.as_widget_mut().operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, M>,
        viewport: &iced::Rectangle,
    ) {
        self.content.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        // Published, never captured: the wheel goes on to the scrollable.
        if let iced::Event::Mouse(iced::mouse::Event::WheelScrolled { delta }) = event
            && cursor.is_over(layout.bounds())
            && cursor.is_over(*viewport)
        {
            shell.publish((self.on_wheel)(*delta));
        }
    }

    fn mouse_interaction(
        &self,
        tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        self.content.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
    }
}

/// `content`, a header, that can be dragged sideways. A press that goes
/// further than [`DRAG_THRESHOLD`] before the button is let go is a drag:
/// `on_over` is called with the pointer's distance from the left edge of
/// the header at every move, `on_drop` when the button is released, and
/// the content never hears of that release, so it does not sort. Escape
/// ends the drag with `on_cancel`. Any other press is the content's own.
fn grip<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    on_over: Box<dyn Fn(f32) -> M + 'a>,
    on_drop: M,
    on_cancel: M,
) -> Element<'a, M> {
    Element::new(Grip { content, on_over, on_drop, on_cancel })
}

struct Grip<'a, M> {
    content: Element<'a, M>,
    on_over: Box<dyn Fn(f32) -> M + 'a>,
    on_drop: M,
    on_cancel: M,
}

/// What a header remembers of the pointer between two events.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Grabbed {
    #[default]
    No,
    /// Pressed with the pointer at this x of the window.
    Pressed(f32),
    Dragging,
    /// Escape ended the drag and the button is still down.
    Cancelled,
}

impl<M: Clone> iced::advanced::Widget<M, iced::Theme, iced::Renderer> for Grip<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        iced::advanced::widget::tree::Tag::of::<Grabbed>()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        iced::advanced::widget::tree::State::new(Grabbed::default())
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        vec![iced::advanced::widget::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> iced::Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, M>,
        viewport: &iced::Rectangle,
    ) {
        use iced::mouse::{Button, Event as Mouse};
        let bounds = layout.bounds();
        let grabbed = *tree.state.downcast_ref::<Grabbed>();
        // The content does not see the pointer once the press is a drag,
        // so letting go over the header does not sort.
        let mut seen = cursor;
        let next = match (event, grabbed) {
            (iced::Event::Mouse(Mouse::ButtonPressed(Button::Left)), was) => {
                // A release that never came here (it fell on something
                // above the table) leaves a drag behind: it ends now.
                if was == Grabbed::Dragging {
                    shell.publish(self.on_cancel.clone());
                }
                cursor.position_over(bounds).map_or(Grabbed::No, |at| Grabbed::Pressed(at.x))
            }
            // The event says where the pointer is even when the table,
            // scrolled sideways, hides it from this header.
            (iced::Event::Mouse(Mouse::CursorMoved { position }), Grabbed::Pressed(start))
                if (position.x - start).abs() > DRAG_THRESHOLD =>
            {
                shell.publish((self.on_over)(position.x - bounds.x));
                Grabbed::Dragging
            }
            (iced::Event::Mouse(Mouse::CursorMoved { position }), Grabbed::Dragging) => {
                shell.publish((self.on_over)(position.x - bounds.x));
                Grabbed::Dragging
            }
            (iced::Event::Mouse(Mouse::ButtonReleased(Button::Left)), Grabbed::Dragging) => {
                shell.publish(self.on_drop.clone());
                seen = iced::mouse::Cursor::Unavailable;
                Grabbed::No
            }
            (iced::Event::Mouse(Mouse::ButtonReleased(Button::Left)), Grabbed::Cancelled) => {
                seen = iced::mouse::Cursor::Unavailable;
                Grabbed::No
            }
            (iced::Event::Mouse(Mouse::ButtonReleased(Button::Left)), _) => Grabbed::No,
            (
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                    ..
                }),
                Grabbed::Dragging,
            ) => {
                // The key is used up: it does not also close what is open.
                shell.publish(self.on_cancel.clone());
                shell.capture_event();
                Grabbed::Cancelled
            }
            (_, grabbed) => grabbed,
        };
        *tree.state.downcast_mut::<Grabbed>() = next;
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            seen,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        if *tree.state.downcast_ref::<Grabbed>() == Grabbed::Dragging {
            return iced::mouse::Interaction::Grabbing;
        }
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

/// `content` laid out as wide as it wants and moved `offset` pixels to
/// the left, seen through a window `width` pixels wide: what scrolls a
/// row of cells sideways. Nothing outside the window is drawn or hears
/// the pointer.
fn slide<'a, M: 'a>(content: Element<'a, M>, offset: f32, width: f32) -> Element<'a, M> {
    Element::new(Slide { content, offset, width })
}

struct Slide<'a, M> {
    content: Element<'a, M>,
    offset: f32,
    width: f32,
}

impl<M> Slide<'_, M> {
    /// The pointer as the content may see it: away when it is outside
    /// the window, so a cell scrolled out of view cannot be pressed.
    fn pointer(layout: iced::advanced::Layout<'_>, cursor: iced::mouse::Cursor) -> iced::mouse::Cursor {
        if cursor.is_over(layout.bounds()) { cursor } else { iced::mouse::Cursor::Unavailable }
    }
}

impl<M> iced::advanced::Widget<M, iced::Theme, iced::Renderer> for Slide<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(Length::Fixed(self.width), Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        use iced::advanced::layout::{Limits, Node};
        // The content is as wide as its cells: never squeezed.
        let room = iced::Size::new(f32::INFINITY, limits.max().height);
        let content = self
            .content
            .as_widget_mut()
            .layout(tree, renderer, &Limits::new(iced::Size::ZERO, room))
            .move_to(Point::new(-self.offset, 0.0));
        let height = content.size().height;
        Node::with_children(iced::Size::new(self.width.min(limits.max().width), height), vec![content])
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let Some(window) = layout.bounds().intersection(viewport) else { return };
        let Some(content) = layout.children().next() else { return };
        let cursor = Self::pointer(layout, cursor);
        renderer.with_layer(window, |renderer| {
            self.content.as_widget().draw(tree, renderer, theme, style, content, cursor, &window);
        });
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        if let Some(content) = layout.children().next() {
            self.content.as_widget_mut().operate(tree, content, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, M>,
        viewport: &iced::Rectangle,
    ) {
        let Some(content) = layout.children().next() else { return };
        let cursor = Self::pointer(layout, cursor);
        self.content.as_widget_mut().update(tree, event, content, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        let Some(content) = layout.children().next() else { return iced::mouse::Interaction::None };
        let cursor = Self::pointer(layout, cursor);
        self.content.as_widget().mouse_interaction(tree, content, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        let content = layout.children().next()?;
        self.content.as_widget_mut().overlay(tree, content, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rows_in_view_are_built() {
        // 5,000 rows in a 640 px viewport: 21 visible, 6 extra on each side.
        assert_eq!(visible_rows(0.0, 640.0, 5000), 0..27);
        assert_eq!(visible_rows(32.0 * 1000.0, 640.0, 5000), 994..1027);
        assert_eq!(visible_rows(32.0 * 1000.0 + 10.0, 640.0, 5000), 994..1027);
        // At the very end, and with an offset left over from a longer list.
        assert_eq!(visible_rows(32.0 * 5000.0 - 640.0, 640.0, 5000), 4974..5000);
        assert_eq!(visible_rows(1.0e9, 640.0, 5000), 4974..5000);
        assert_eq!(visible_rows(5000.0, 640.0, 10), 0..10);
        assert_eq!(visible_rows(0.0, 640.0, 0), 0..0);
        assert_eq!(visible_rows(-5.0, 0.0, 3), 0..3);
    }

    #[test]
    fn columns_share_the_width_and_text_is_cut_to_fit() {
        let columns = [
            Column::new("Name", ColumnWidth::Fill(3)),
            Column::new("Namespace", ColumnWidth::Fill(1)),
            Column::new("Restarts", ColumnWidth::Fixed(76.0)).right(),
        ];
        // 1000 px: 24 of padding, 24 of gaps, 76 fixed, 876 shared 3 to 1.
        assert_eq!(column_widths(&columns, 1000.0), [657.0, 219.0, 76.0]);
        // Too narrow for everything: shared columns keep a minimum.
        assert_eq!(column_widths(&columns, 100.0), [MIN_FILL, MIN_FILL, 76.0]);
        // A name keeps its minimum when the table is too narrow.
        let named = [
            Column::new("Name", ColumnWidth::Fill(3)).at_least(160.0).roomy(220.0),
            Column::new("Node", ColumnWidth::Fill(1)).at_least(70.0).roomy(120.0),
            Column::new("Age", ColumnWidth::Fixed(76.0)),
        ];
        // Room for the minimums and more: shared three to one.
        assert_eq!(column_widths(&named, 524.0), [300.0, 100.0, 76.0]);
        // A share under a minimum: that column takes it, the other the rest.
        assert_eq!(column_widths(&named, 364.0), [170.0, 70.0, 76.0]);
        // Too narrow for the minimums: the table scrolls, with roomy columns.
        assert_eq!(column_widths(&named, 300.0), [220.0, 120.0, 76.0]);
        assert!(Span::new(&column_widths(&named, 300.0), 300.0).scrolls());
        assert_eq!(columns[2].align, Align::Right);

        let (whole, cut) = fit(Cow::Borrowed("web-1"), 100.0, 7.0);
        assert_eq!((whole.as_ref(), cut), ("web-1", false));
        let (shown, cut) = fit(Cow::Borrowed("argocd-application-controller-0"), 70.0, 7.0);
        assert_eq!((shown.as_ref(), cut), ("argocd-ap\u{2026}", true));
        assert_eq!(shown.chars().count(), 10, "ten characters fit in 70 px at 7 px each");
        let (shown, cut) = fit(Cow::Borrowed("abc"), 1.0, 7.0);
        assert_eq!((shown.as_ref(), cut), ("\u{2026}", true));
    }

    #[test]
    fn a_dragged_column_follows_the_pointer_within_limits() {
        assert_eq!(dragged_width(120.0, 400.0, 460.0), 180.0);
        assert_eq!(dragged_width(120.0, 400.0, 300.0), MIN_COLUMN);
        assert_eq!(dragged_width(120.0, 400.0, 5000.0), MAX_COLUMN);
        // Fitting: wide enough for the longest text, never below the minimum.
        // 5,000 rows in 600 px would have a 2 px thumb; 40 rows do not.
        assert!(needs_own_thumb(600.0, 5000.0 * ROW_HEIGHT));
        assert!(!needs_own_thumb(600.0, 40.0 * ROW_HEIGHT));
        assert!(!needs_own_thumb(600.0, 300.0));
        let (start, length) = scroll::thumb(600.0, 5000.0 * ROW_HEIGHT, 0.0, 600.0).unwrap();
        assert_eq!((start, length), (0.0, scroll::MIN_THUMB));
        // A path keeps its end.
        let (cut, was_cut) = fit_end("~/.kube/clusters/staging.yaml".into(), 100.0, 7.0);
        assert!(was_cut);
        assert_eq!(cut, "\u{2026}/staging.yaml");
        assert_eq!(fit_end("config".into(), 100.0, 7.0), ("config".into(), false));
        assert!(width_for(40, Align::Left) > 40.0 * UI * 0.5);
        assert_eq!(width_for(1, Align::Left), MIN_COLUMN);
        // A fitted column of numbers includes the gap to the line.
        assert_eq!(width_for(40, Align::Right), width_for(40, Align::Left) + SPACE_3);
    }

    #[test]
    fn a_dragged_header_is_dropped_in_the_nearest_gap() {
        // Columns at 12..112, 124..184, 196..276 and 288..328.
        let widths = [100.0, 60.0, 80.0, 40.0];
        // Left of the middle of the second column, and anywhere over the
        // name: the gap after the name, never the one before it.
        assert_eq!(drop_gap(&widths, 0.0), 1);
        assert_eq!(drop_gap(&widths, 60.0), 1);
        assert_eq!(drop_gap(&widths, 153.0), 1);
        // Past a column's middle: the gap after it.
        assert_eq!(drop_gap(&widths, 155.0), 2);
        assert_eq!(drop_gap(&widths, 235.0), 2);
        assert_eq!(drop_gap(&widths, 237.0), 3);
        assert_eq!(drop_gap(&widths, 309.0), 4);
        assert_eq!(drop_gap(&widths, 5000.0), 4);
        assert_eq!(drop_gap(&[100.0], 500.0), 1);

        // The gaps on either side of a column leave it where it is.
        assert_eq!(moved(2, 2), None);
        assert_eq!(moved(2, 3), None);
        assert_eq!(moved(2, 1), Some(1));
        assert_eq!(moved(2, 4), Some(3));
        assert_eq!(moved(1, 4), Some(3));
        assert_eq!(moved(3, 1), Some(1));
        // The name does not move and nothing goes before it.
        assert_eq!(moved(0, 3), None);
        assert_eq!(moved(2, 0), None);

        assert_eq!(reordered(vec!['a', 'b', 'c', 'd'], 1, 3), ['a', 'c', 'd', 'b']);
        assert_eq!(reordered(vec!['a', 'b', 'c', 'd'], 3, 1), ['a', 'd', 'b', 'c']);
        assert_eq!(reordered(vec!['a', 'b'], 5, 0), ['a', 'b']);
    }

    #[test]
    fn pressing_a_header_cycles_the_sort() {
        let ascending = Sort::toggled(None, 2);
        assert_eq!(ascending, Some(Sort { column: 2, descending: false }));
        let descending = Sort::toggled(ascending, 2);
        assert_eq!(descending, Some(Sort { column: 2, descending: true }));
        assert_eq!(Sort::toggled(descending, 2), None);
        assert_eq!(Sort::toggled(descending, 0), Some(Sort { column: 0, descending: false }));
    }
}
