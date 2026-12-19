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
//! hands it back on the next `view`.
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
}

impl Column {
    pub fn new(title: impl Into<String>, width: ColumnWidth) -> Self {
        Self { title: title.into(), width, align: Align::Left, min: MIN_FILL }
    }

    /// A column that keeps at least `min` pixels in a narrow table, e.g.
    /// the name, which says which row it is.
    pub fn at_least(mut self, min: f32) -> Self {
        self.min = min.max(MIN_FILL);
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
    let fixed: f32 = columns.iter().map(|c| if let ColumnWidth::Fixed(w) = c.width { w } else { 0.0 }).sum();
    let portions: u32 = columns.iter().map(|c| if let ColumnWidth::Fill(p) = c.width { p as u32 } else { 0 }).sum();
    let share = ((total - 2.0 * SPACE_3 - gaps - fixed) / portions.max(1) as f32).max(0.0);
    columns
        .iter()
        .map(|c| match c.width {
            ColumnWidth::Fixed(width) => width,
            ColumnWidth::Fill(portion) => (portion as f32 * share).max(c.min),
        })
        .collect()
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
            loading: false,
            refreshing: false,
            id: None,
            on_sort: None,
            on_select: None,
            on_scroll: None,
            on_context: None,
            on_pointer: None,
            on_resize: None,
        }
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
        } = self;
        let padding = Padding::from([0.0, SPACE_3]);

        responsive(move |size| {
            let widths = column_widths(columns, size.width);

            // The header stays in place above the scrolling rows.
            let mut header = row![].spacing(SPACE_3).padding(padding).height(TABLE_HEADER_HEIGHT);
            for (index, (column, width)) in columns.iter().zip(&widths).enumerate() {
                let sorted = sort.filter(|s| s.column == index);
                let title = text(column.title.to_uppercase())
                    .size(TABLE_HEADER)
                    .font(font::UI_SEMIBOLD)
                    .wrapping(Wrapping::None);
                let mut label = row![title].spacing(SPACE_1).align_y(Alignment::Center);
                if let Some(sorted) = sorted {
                    let arrow = if sorted.descending { Icon::ArrowDown } else { Icon::ArrowUp };
                    label = label.push(widget::icon(theme, arrow, ICON_XS, T::Text));
                }
                let on_press = on_sort.as_ref().map(|f| f(index));
                let sortable = on_press.is_some();
                let end = Padding { right: end_gap(column.align), ..Padding::ZERO };
                // Cut inside the gap, so a title too long for its column
                // never reaches the line either.
                let label = container(label).center_y(Length::Fill).width(Length::Fill).clip(true);
                let label = match column.align {
                    Align::Left => label,
                    Align::Right => label.align_right(Length::Fill),
                };
                let label = container(label).width(Length::Fill).height(Length::Fill).padding(end);
                let title: Element<'a, M> = button(label)
                    .padding(0)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(style::table_header(theme, sorted.is_some()))
                    .on_press_maybe(on_press)
                    .into();
                // An unsorted column that can be sorted says so on hover.
                let title = if sortable && sorted.is_none() {
                    let hint = container(widget::icon(theme, Icon::ArrowUpDown, ICON_XS, T::TextMuted))
                        .center_y(Length::Fill)
                        .width(Length::Fill);
                    // At the right it keeps clear of the line and its handle.
                    let hint = match column.align {
                        Align::Left => {
                            hint.align_right(Length::Fill).padding(Padding { right: SPACE_3, ..Padding::ZERO })
                        }
                        Align::Right => hint.align_left(Length::Fill),
                    };
                    hover(title, hint)
                } else {
                    title
                };
                // The right edge of the cell resizes the column.
                let cell: Element<'a, M> = match &on_resize {
                    Some(on_resize) => {
                        let line = container(Space::new())
                            .width(BORDER_WIDTH)
                            .height(TABLE_HEADER_HEIGHT * 0.5)
                            .style(style::resize_line(theme, true, resizing == Some(index)));
                        let handle = mouse_area(
                            container(line)
                                .width(RESIZE_HANDLE_WIDTH)
                                .height(Length::Fill)
                                .align_right(RESIZE_HANDLE_WIDTH)
                                .center_y(Length::Fill),
                        )
                        .interaction(iced::mouse::Interaction::ResizingHorizontally)
                        .on_press(on_resize(index, Resize::Grab(*width)))
                        .on_double_click(on_resize(index, Resize::Fit));
                        iced::widget::stack![
                            container(title).width(*width).clip(true),
                            container(handle).width(*width).align_right(*width)
                        ]
                        .into()
                    }
                    None => container(title).width(*width).clip(true).into(),
                };
                header = header.push(cell);
            }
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
                    let mut line = row![].spacing(SPACE_3).padding(padding).align_y(Alignment::Center);
                    for (at, (column, width)) in columns.iter().zip(&widths).enumerate() {
                        // Bars of varied length, the same on every draw.
                        let share = [0.72, 0.5, 0.86, 0.6, 0.44][(index * 3 + at) % 5];
                        let bar = container(Space::new()).width(width * share).height(8).style(style::skeleton(theme));
                        let end = Padding { right: end_gap(column.align), ..Padding::ZERO };
                        let cell = container(bar).width(*width).padding(end);
                        line = line.push(match column.align {
                            Align::Left => cell,
                            Align::Right => cell.align_right(*width),
                        });
                    }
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
                let mut line = row![].spacing(SPACE_3).padding(padding).align_y(Alignment::Center);
                let alpha = if dimmed(index) { DISABLED_ALPHA } else { 1.0 };
                for ((column, width), cell) in columns.iter().zip(&widths).zip(cells(index)) {
                    let gap = end_gap(column.align);
                    let end = Padding { right: gap, ..Padding::ZERO };
                    let cell = container(cell_view(theme, cell, *width - gap, alpha)).width(Length::Fill).clip(true);
                    let cell = match column.align {
                        Align::Left => cell,
                        Align::Right => cell.align_right(Length::Fill),
                    };
                    let cell = container(cell).width(*width).padding(end);
                    line = line.push(match column.align {
                        Align::Left => cell,
                        Align::Right => cell.align_right(*width),
                    });
                }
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
                body.into()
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
            // While a column is dragged the whole table follows the
            // pointer, so the drag goes on when it leaves the handle.
            match on_resize.clone().filter(|_| resizing.is_some()) {
                Some(on_resize) => {
                    let column = resizing.unwrap_or_default();
                    let release = on_resize(column, Resize::Drop);
                    let tracker = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
                        .interaction(iced::mouse::Interaction::ResizingHorizontally)
                        .on_release(release)
                        .on_move(move |point| on_resize(column, Resize::Drag(point.x)));
                    iced::widget::stack![table, tracker].into()
                }
                None => table,
            }
        })
        .into()
    }
}

/// A cell `width` pixels wide. Text that does not fit is cut, and the
/// whole of it shows in a tooltip.
fn cell_view<'a, M: 'a>(theme: &'a Theme, cell: Cell<'a>, width: f32, alpha: f32) -> Element<'a, M> {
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
    };
    match whole {
        Some(whole) => tip::tip(theme, shown, whole),
        None => shown,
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
        let named =
            [Column::new("Name", ColumnWidth::Fill(3)).at_least(160.0), Column::new("Age", ColumnWidth::Fixed(76.0))];
        assert_eq!(column_widths(&named, 100.0), [160.0, 76.0]);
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
    fn pressing_a_header_cycles_the_sort() {
        let ascending = Sort::toggled(None, 2);
        assert_eq!(ascending, Some(Sort { column: 2, descending: false }));
        let descending = Sort::toggled(ascending, 2);
        assert_eq!(descending, Some(Sort { column: 2, descending: true }));
        assert_eq!(Sort::toggled(descending, 2), None);
        assert_eq!(Sort::toggled(descending, 0), Some(Sort { column: 0, descending: false }));
    }
}
