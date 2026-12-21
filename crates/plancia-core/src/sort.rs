//! Putting the rows of a table in the order of one of its columns.
//!
//! Every table sorts the same way: a row hands over the value of the
//! sorted column as a [`CellValue`], which knows how values of its kind
//! compare ([`CellValue::sort_cmp`]: numbers by value, times by age, a
//! status by how much it asks for attention, text without regard to
//! case), and the name of the row breaks ties, always ascending, so rows
//! that are equal in the column keep one order.
//!
//! [`rows`] sorts a plain list. [`tree`] sorts the lines of a tree that
//! is laid out flat, each line with its depth: the lines of the top level
//! among themselves, and the lines under a line among themselves, so what
//! is under a line stays under it.

use std::cmp::Ordering;

use crate::view::{CellValue, Level};

/// The value of a text cell; an empty text is an empty cell, which sorts
/// after every other.
pub fn text(value: &str) -> CellValue {
    if value.is_empty() { CellValue::Empty } else { CellValue::Text(value.to_string()) }
}

/// The value of a text that holds numbers, for sorting only: a version,
/// a port that may be a name, a revision. Each run of digits compares by
/// its value, so `1.9` comes before `1.10` and port `80` before `443`
/// and before `http`.
pub fn natural(value: &str) -> CellValue {
    if value.is_empty() {
        return CellValue::Empty;
    }
    let mut key = String::with_capacity(value.len() + 16);
    let mut digits = String::new();
    let flush = |digits: &mut String, key: &mut String| {
        if !digits.is_empty() {
            let run = digits.trim_start_matches('0');
            // Longer runs are larger numbers: the length goes first.
            key.push_str(&format!("{:04}{run}", run.len()));
            digits.clear();
        }
    };
    for letter in value.chars() {
        if letter.is_ascii_digit() {
            digits.push(letter);
        } else {
            flush(&mut digits, &mut key);
            key.extend(letter.to_lowercase());
        }
    }
    flush(&mut digits, &mut key);
    CellValue::Text(key)
}

/// The value of a status cell: how it stands and the word for it. One
/// that is not known yet is an empty cell.
pub fn status(standing: Option<(Level, &str)>) -> CellValue {
    match standing {
        Some((level, label)) => CellValue::Status { label: label.to_string(), level },
        None => CellValue::Empty,
    }
}

/// The value of a moment, in Unix seconds, shown as the time since then.
pub fn time(at: Option<i64>) -> CellValue {
    at.map_or(CellValue::Empty, CellValue::Time)
}

/// The value of a count written as `ready/desired`: by the share that is
/// ready, then by how many there are, so what is least ready comes first.
pub fn share(written: &str) -> CellValue {
    let Some((ready, desired)) = written.split_once('/') else { return natural(written) };
    match (ready.trim().parse::<i64>(), desired.trim().parse::<i64>()) {
        (Ok(ready), Ok(desired)) if desired > 0 => {
            CellValue::Number((ready.clamp(0, desired) * 1_000_000 / desired) * 1_000 + desired.min(999))
        }
        (Ok(ready), Ok(_)) => CellValue::Number(ready),
        _ => natural(written),
    }
}

/// An order as the header asks for it: as it is, or turned around.
pub fn directed(order: Ordering, descending: bool) -> Ordering {
    if descending { order.reverse() } else { order }
}

/// What a row is sorted by: the value of the column, and its name in
/// lower case for ties.
type Key = (CellValue, String);

fn compare(a: &Key, b: &Key, descending: bool) -> Ordering {
    directed(a.0.sort_cmp(&b.0), descending).then_with(|| a.1.cmp(&b.1))
}

fn keys<T>(rows: &[T], key: impl Fn(&T) -> CellValue, name: impl Fn(&T) -> String) -> Vec<Key> {
    rows.iter().map(|row| (key(row), name(row).to_lowercase())).collect()
}

/// Put `rows` in the order `order` names them in.
fn arrange<T>(rows: &mut Vec<T>, order: Vec<usize>) {
    let mut taken: Vec<Option<T>> = std::mem::take(rows).into_iter().map(Some).collect();
    rows.extend(order.into_iter().filter_map(|at| taken[at].take()));
}

/// Sort the rows of a list by `key`, the value each has in the sorted
/// column. Rows equal in it are ordered by `name`, and rows equal in
/// that too keep the order they came in.
pub fn rows<T>(rows: &mut Vec<T>, descending: bool, key: impl Fn(&T) -> CellValue, name: impl Fn(&T) -> String) {
    let keys = keys(rows, key, name);
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| compare(&keys[a], &keys[b], descending));
    arrange(rows, order);
}

/// Sort the lines of a tree by `key`. The lines come as the tree shows
/// them, each line followed by what is under it, and `depth` says how
/// deep a line is. The lines of the top level are put in order, and under
/// every line the lines one level down, so nothing leaves its parent.
pub fn tree<T>(
    lines: &mut Vec<T>,
    descending: bool,
    depth: impl Fn(&T) -> usize,
    key: impl Fn(&T) -> CellValue,
    name: impl Fn(&T) -> String,
) {
    let depths: Vec<usize> = lines.iter().map(depth).collect();
    let keys = keys(lines, key, name);
    let mut order = Vec::with_capacity(lines.len());
    level(&depths, &keys, descending, 0, lines.len(), &mut order);
    arrange(lines, order);
}

/// Order the lines from `start` to `end`, which are one line's children
/// with what is under each (or the whole tree).
fn level(depths: &[usize], keys: &[Key], descending: bool, start: usize, end: usize, order: &mut Vec<usize>) {
    if start >= end {
        return;
    }
    let here = depths[start];
    // Each line of this level with the lines under it.
    let mut spans = Vec::new();
    let mut at = start;
    while at < end {
        let mut next = at + 1;
        while next < end && depths[next] > here {
            next += 1;
        }
        spans.push((at, next));
        at = next;
    }
    spans.sort_by(|a, b| compare(&keys[a.0], &keys[b.0], descending));
    for (head, close) in spans {
        order.push(head);
        level(depths, keys, descending, head + 1, close, order);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted_by(values: &[&str], key: fn(&str) -> CellValue, descending: bool) -> Vec<String> {
        let mut values: Vec<String> = values.iter().map(|value| (*value).to_string()).collect();
        rows(&mut values, descending, |value| key(value), |value| value.clone());
        values
    }

    #[test]
    fn text_sorts_without_regard_to_case_and_empty_cells_come_last() {
        assert_eq!(
            sorted_by(&["beta", "", "Alpha", "alpha", "Gamma"], text, false),
            ["Alpha", "alpha", "beta", "Gamma", ""]
        );
        // Turned around, the whole order is: empty cells first.
        assert_eq!(sorted_by(&["beta", "", "Alpha"], text, true), ["", "beta", "Alpha"]);
    }

    #[test]
    fn numbers_inside_a_text_sort_by_their_value() {
        assert_eq!(
            sorted_by(&["1.10.0", "1.9.2", "1.9.10", "v2", "0.30"], natural, false),
            ["0.30", "1.9.2", "1.9.10", "1.10.0", "v2"]
        );
        assert_eq!(
            sorted_by(&["http", "8080", "443", "80", "007"], natural, false),
            ["007", "80", "443", "8080", "http"]
        );
    }

    #[test]
    fn a_status_sorts_by_how_much_it_asks_for_attention_then_by_its_word() {
        let standing = [
            (Level::Ok, "Running"),
            (Level::Error, "No endpoints"),
            (Level::Warning, "1 of 2 ready"),
            (Level::Ok, "Deployed"),
            (Level::Error, "CrashLoopBackOff"),
            (Level::Inactive, "Suspended"),
            (Level::Progress, "Syncing"),
            (Level::Unknown, "Unknown"),
        ];
        let mut lines: Vec<(Level, &str)> = standing.to_vec();
        rows(&mut lines, false, |line| status(Some(*line)), |line| line.1.to_string());
        let words: Vec<&str> = lines.iter().map(|line| line.1).collect();
        assert_eq!(
            words,
            [
                "CrashLoopBackOff",
                "No endpoints",
                "1 of 2 ready",
                "Unknown",
                "Syncing",
                "Deployed",
                "Running",
                "Suspended"
            ]
        );
        // One that is not known yet has no place among them: it is last.
        assert_eq!(status(None), CellValue::Empty);
    }

    #[test]
    fn times_sort_by_age_and_shares_by_how_much_is_ready() {
        let mut ages = vec![Some(100), None, Some(300), Some(200)];
        rows(&mut ages, false, |at| time(*at), |_| String::new());
        assert_eq!(ages, [Some(300), Some(200), Some(100), None], "the youngest first");
        assert_eq!(
            sorted_by(&["3/3", "0/1", "1/2", "10/10", "2/3", ""], share, false),
            ["0/1", "1/2", "2/3", "3/3", "10/10", ""]
        );
    }

    #[test]
    fn values_of_different_kinds_still_have_one_order() {
        // A column that mixes numbers and words must not confuse the sort.
        let mut cells = vec![
            CellValue::Text("5x".into()),
            CellValue::Number(10),
            CellValue::Text("9".into()),
            CellValue::Number(9),
            CellValue::Empty,
            CellValue::Time(5),
            CellValue::Status { label: "Ready".into(), level: Level::Ok },
        ];
        rows(&mut cells, false, CellValue::clone, |_| String::new());
        assert_eq!(
            cells,
            [
                CellValue::Number(9),
                CellValue::Number(10),
                CellValue::Time(5),
                CellValue::Status { label: "Ready".into(), level: Level::Ok },
                CellValue::Text("5x".into()),
                CellValue::Text("9".into()),
                CellValue::Empty,
            ]
        );
    }

    #[test]
    fn equal_rows_are_ordered_by_name_whatever_the_direction() {
        let rows_of = |descending| {
            let mut lines = vec![("web", 2), ("api", 1), ("Db", 2), ("cache", 2)];
            rows(&mut lines, descending, |line| CellValue::Number(line.1), |line| line.0.to_string());
            lines.into_iter().map(|line| line.0).collect::<Vec<_>>()
        };
        assert_eq!(rows_of(false), ["api", "cache", "Db", "web"]);
        assert_eq!(rows_of(true), ["cache", "Db", "web", "api"]);
    }

    /// A line of a tree: its depth, its name and a figure.
    type Line = (usize, &'static str, i64);

    fn names(lines: &[Line]) -> Vec<&'static str> {
        lines.iter().map(|line| line.1).collect()
    }

    fn by_figure(lines: &mut Vec<Line>, descending: bool) {
        tree(lines, descending, |line| line.0, |line| CellValue::Number(line.2), |line| line.1.to_string());
    }

    #[test]
    fn a_tree_sorts_each_level_and_keeps_children_under_their_parent() {
        let tree_lines: Vec<Line> = vec![
            (0, "route-b", 2),
            (1, "svc-b2", 9),
            (2, "pod-b2-z", 1),
            (2, "pod-b2-a", 5),
            (1, "svc-b1", 3),
            (0, "route-a", 7),
            (1, "svc-a1", 4),
            (0, "route-c", 1),
        ];
        let mut lines = tree_lines.clone();
        by_figure(&mut lines, false);
        assert_eq!(
            names(&lines),
            ["route-c", "route-b", "svc-b1", "svc-b2", "pod-b2-z", "pod-b2-a", "route-a", "svc-a1"]
        );
        let mut lines = tree_lines.clone();
        by_figure(&mut lines, true);
        assert_eq!(
            names(&lines),
            ["route-a", "svc-a1", "route-b", "svc-b2", "pod-b2-a", "pod-b2-z", "svc-b1", "route-c"]
        );
        // By name: every level alphabetically.
        let mut lines = tree_lines;
        tree(&mut lines, false, |line| line.0, |line| text(line.1), |line| line.1.to_string());
        assert_eq!(
            names(&lines),
            ["route-a", "svc-a1", "route-b", "svc-b1", "svc-b2", "pod-b2-a", "pod-b2-z", "route-c"]
        );
    }

    #[test]
    fn a_tree_whose_depths_jump_keeps_every_line() {
        // A line two levels under its parent, and a tree that starts deep.
        let mut lines: Vec<Line> = vec![(1, "b", 2), (3, "b-deep", 1), (1, "a", 1), (0, "top", 0)];
        by_figure(&mut lines, false);
        assert_eq!(names(&lines), ["top", "a", "b", "b-deep"]);
        let mut none: Vec<Line> = Vec::new();
        by_figure(&mut none, false);
        assert!(none.is_empty());
    }
}
