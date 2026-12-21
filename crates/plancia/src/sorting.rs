//! What the tables outside the resource browser share to sort like it:
//! a press on a column's header sorts by it ascending, a second press
//! descending, a third takes the sort away, and the order itself is
//! `plancia_core::sort`'s. Each table says what a row is worth in a
//! column; a tree keeps what is under a line under it.

use plancia_core::{CellValue, Level, sort};
use plancia_ui::Status;
use plancia_ui::table::Sort;

/// The sort after the header of `column` was pressed.
pub fn pressed(sort: &mut Option<Sort>, column: usize) {
    *sort = Sort::toggled(*sort, column);
}

/// Put the rows of a list in the order of the sorted column, if any.
/// `key` is the value of a row in a column, `name` what breaks ties.
pub fn rows<T>(rows: &mut Vec<T>, by: Option<Sort>, key: impl Fn(&T, usize) -> CellValue, name: impl Fn(&T) -> String) {
    if let Some(Sort { column, descending }) = by {
        sort::rows(rows, descending, |row| key(row, column), name);
    }
}

/// Put the lines of a tree in the order of the sorted column, if any:
/// each level among itself, what is under a line staying under it.
pub fn tree<T>(
    lines: &mut Vec<T>,
    by: Option<Sort>,
    depth: impl Fn(&T) -> usize,
    key: impl Fn(&T, usize) -> CellValue,
    name: impl Fn(&T) -> String,
) {
    if let Some(Sort { column, descending }) = by {
        sort::tree(lines, descending, depth, |line| key(line, column), name);
    }
}

/// How a mark of the widget library stands, for sorting by it.
pub fn level_of(status: Status) -> Level {
    match status {
        Status::Ok => Level::Ok,
        Status::Progress => Level::Progress,
        Status::Warning => Level::Warning,
        Status::Error => Level::Error,
        Status::Inactive => Level::Inactive,
        Status::Unknown => Level::Unknown,
    }
}
