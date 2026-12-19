//! The resource table: a list of any length with a fixed header, sortable
//! columns and one selected row. Each row ends in a hairline; the hovered
//! and the selected row are filled. The look comes from
//! [`style::table_row`] and [`style::divider`], so it is set in one place.
//!
//! Rows are virtualised: only the ones in view (plus a few above and
//! below) are built, between two spacers that stand in for the rest, so a
//! list of thousands costs the same to draw as a list of fifty. The table
//! keeps no state: the application holds the scroll offset it reports and
//! hands it back on the next `view`.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use iced::widget::text::Wrapping;
use iced::widget::{Id, Space, button, column, container, mouse_area, responsive, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::status::Status;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style, widget};

/// Rows built above and below the visible ones, so a fast scroll does not
/// show a gap before the next `view`.
const OVERSCAN: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColumnWidth {
    /// Logical pixels.
    Fixed(f32),
    /// A share of the width the fixed columns leave.
    Fill(u16),
}

impl From<ColumnWidth> for Length {
    fn from(width: ColumnWidth) -> Self {
        match width {
            ColumnWidth::Fixed(pixels) => Length::Fixed(pixels),
            ColumnWidth::Fill(portion) => Length::FillPortion(portion),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub title: String,
    pub width: ColumnWidth,
}

impl Column {
    pub fn new(title: impl Into<String>, width: ColumnWidth) -> Self {
        Self { title: title.into(), width }
    }
}

/// The content of one cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell<'a> {
    Empty,
    Text(Cow<'a, str>),
    /// Secondary text, e.g. an age.
    Muted(Cow<'a, str>),
    /// Monospace text, e.g. a name.
    Mono(Cow<'a, str>),
    /// A status dot and its label.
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

/// A table. Build it with [`Table::new`], then [`Table::view`].
pub struct Table<'a, M> {
    theme: &'a Theme,
    columns: &'a [Column],
    rows: usize,
    cells: Box<dyn Fn(usize) -> Vec<Cell<'a>> + 'a>,
    offset: f32,
    sort: Option<Sort>,
    selected: Option<usize>,
    id: Option<Id>,
    on_sort: Option<Box<dyn Fn(usize) -> M + 'a>>,
    on_select: Option<Box<dyn Fn(usize) -> M + 'a>>,
    on_scroll: Option<Rc<dyn Fn(f32) -> M + 'a>>,
    on_copy: Option<Box<dyn Fn(usize, usize) -> M + 'a>>,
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
            selected: None,
            id: None,
            on_sort: None,
            on_select: None,
            on_scroll: None,
            on_copy: None,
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

    pub fn selected(mut self, row: Option<usize>) -> Self {
        self.selected = row;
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

    /// Called with the new vertical offset when the body scrolls. Without
    /// it the table cannot know which rows are in view.
    pub fn on_scroll(mut self, f: impl Fn(f32) -> M + 'a) -> Self {
        self.on_scroll = Some(Rc::new(f));
        self
    }

    /// Called with the row and the column of a cell that was pressed with
    /// the right button, for copying its text: the text of a cell cannot
    /// be selected.
    pub fn on_copy(mut self, f: impl Fn(usize, usize) -> M + 'a) -> Self {
        self.on_copy = Some(Box::new(f));
        self
    }

    pub fn view(self) -> Element<'a, M> {
        let Table { theme, columns, rows, cells, offset, sort, selected, id, on_sort, on_select, on_scroll, on_copy } =
            self;
        let padding = Padding::from([0.0, SPACE_3]);

        let mut header = row![].spacing(SPACE_3).padding(padding).height(TABLE_HEADER_HEIGHT);
        for (index, column) in columns.iter().enumerate() {
            let sorted = sort.filter(|s| s.column == index);
            let mut label =
                row![text(column.title.to_uppercase()).size(EYEBROW).font(font::UI_SEMIBOLD).wrapping(Wrapping::None)]
                    .spacing(SPACE_1)
                    .align_y(Alignment::Center);
            if let Some(sorted) = sorted {
                let arrow = if sorted.descending { Icon::ArrowDown } else { Icon::ArrowUp };
                label = label.push(widget::icon(theme, arrow, 12.0, T::Text));
            }
            let title = button(container(label).center_y(Length::Fill))
                .padding(0)
                .height(Length::Fill)
                .style(style::table_header(theme, sorted.is_some()))
                .on_press_maybe(on_sort.as_ref().map(|f| f(index)));
            header = header.push(container(title).width(column.width).clip(true));
        }

        let body = responsive(move |size| {
            let range = visible_rows(offset, size.height, rows);
            let above = range.start as f32 * ROW_HEIGHT;
            let below = (rows - range.end) as f32 * ROW_HEIGHT;
            let mut list = column![Space::new().height(above)];
            for index in range {
                let mut line = row![].spacing(SPACE_3).padding(padding).align_y(Alignment::Center);
                for (at, (column, cell)) in columns.iter().zip(cells(index)).enumerate() {
                    let cell = container(cell_view(theme, cell)).width(column.width).clip(true);
                    line = match &on_copy {
                        Some(on_copy) => line.push(mouse_area(cell).on_right_press(on_copy(index, at))),
                        None => line.push(cell),
                    };
                }
                // The fill and the hairline under it make up ROW_HEIGHT.
                let fill = button(container(line).center_y(Length::Fill))
                    .width(Length::Fill)
                    .height(ROW_HEIGHT - BORDER_WIDTH)
                    .padding(0)
                    .style(style::table_row(theme, selected == Some(index)))
                    .on_press_maybe(on_select.as_ref().map(|f| f(index)));
                list = list.push(column![fill, widget::divider_h(theme)]);
            }
            list = list.push(Space::new().height(below));
            let mut body = scrollable(list).width(Length::Fill).height(Length::Fill).style(style::scroll(theme));
            if let Some(id) = &id {
                body = body.id(id.clone());
            }
            if let Some(on_scroll) = on_scroll.clone() {
                body = body.on_scroll(move |viewport| on_scroll(viewport.absolute_offset().y));
            }
            body.into()
        });

        column![header, widget::divider_h(theme), body].width(Length::Fill).height(Length::Fill).into()
    }
}

fn cell_view<'a, M: 'a>(theme: &'a Theme, cell: Cell<'a>) -> Element<'a, M> {
    let plain = |value: Cow<'a, str>, token: T| text(value).size(UI).color(theme.color(token)).wrapping(Wrapping::None);
    match cell {
        Cell::Empty => Space::new().into(),
        Cell::Text(value) => plain(value, T::Text).into(),
        Cell::Muted(value) => plain(value, T::TextSecondary).into(),
        Cell::Mono(value) => plain(value, T::Text).size(MONO).font(font::MONO).into(),
        Cell::Status(status, label) => {
            row![widget::status_dot(theme, status), plain(label, T::Text)].spacing(6).align_y(Alignment::Center).into()
        }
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
    fn pressing_a_header_cycles_the_sort() {
        let ascending = Sort::toggled(None, 2);
        assert_eq!(ascending, Some(Sort { column: 2, descending: false }));
        let descending = Sort::toggled(ascending, 2);
        assert_eq!(descending, Some(Sort { column: 2, descending: true }));
        assert_eq!(Sort::toggled(descending, 2), None);
        assert_eq!(Sort::toggled(descending, 0), Some(Sort { column: 0, descending: false }));
    }
}
