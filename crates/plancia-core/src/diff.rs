//! The difference between two texts, line by line: two revisions of a
//! Helm release, or what Argo CD wants of a resource against what the
//! cluster has.

/// A line of the difference between two texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
    /// Lines that are the same on both sides and were left out: how many.
    Skipped(usize),
}

/// The difference between two texts, line by line, keeping `context`
/// unchanged lines around each change. Empty when the texts are the same.
pub fn diff(old: &str, new: &str, context: usize) -> Vec<DiffLine> {
    let changes = similar::TextDiff::from_lines(old, new);
    let mut lines = Vec::new();
    let mut last_end = 0;
    for group in changes.grouped_ops(context) {
        let start = group.first().map_or(0, |op| op.old_range().start);
        if start > last_end {
            lines.push(DiffLine::Skipped(start - last_end));
        }
        for op in &group {
            for change in changes.iter_changes(op) {
                let text = change.value().trim_end_matches('\n').to_string();
                lines.push(match change.tag() {
                    similar::ChangeTag::Equal => DiffLine::Same(text),
                    similar::ChangeTag::Delete => DiffLine::Removed(text),
                    similar::ChangeTag::Insert => DiffLine::Added(text),
                });
            }
        }
        last_end = group.last().map_or(last_end, |op| op.old_range().end);
    }
    let total = old.lines().count();
    if !lines.is_empty() && total > last_end {
        lines.push(DiffLine::Skipped(total - last_end));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_keep_their_context_and_say_what_was_left_out() {
        let old = "a: 1\nb: 2\nc: 3\nd: 4\n";
        let new = "a: 1\nb: 2\nc: 3\nd: 40\n";
        assert_eq!(
            diff(old, new, 1),
            [
                DiffLine::Skipped(2),
                DiffLine::Same("c: 3".into()),
                DiffLine::Removed("d: 4".into()),
                DiffLine::Added("d: 40".into()),
            ]
        );
        assert!(diff(old, old, 3).is_empty());
        // One side empty: every line is new, or every line goes.
        assert_eq!(diff("", "a: 1\n", 3), [DiffLine::Added("a: 1".into())]);
        assert_eq!(diff("a: 1\n", "", 3), [DiffLine::Removed("a: 1".into())]);
    }
}
