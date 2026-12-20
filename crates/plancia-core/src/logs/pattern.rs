//! What is looked for in the lines of a log: the text of the search, and
//! the highlights that colour what matches them.
//!
//! A pattern is plain text, found whatever its case, or, written between
//! slashes, a regular expression: `/timeout|refused/`. The expression is
//! taken as it is written, so it minds the case unless it says `(?i)`.

use std::ops::Range;

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// A pattern ready to be looked for.
#[derive(Debug, Clone)]
pub struct Pattern {
    /// As it was typed.
    source: String,
    regex: Regex,
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Pattern {
    /// Read a pattern as it is typed. Nothing typed is no pattern; a
    /// regular expression that cannot be used is an error in words.
    pub fn parse(typed: &str) -> Result<Option<Self>, String> {
        if typed.is_empty() {
            return Ok(None);
        }
        let expression = typed.strip_prefix('/').and_then(|rest| rest.strip_suffix('/')).filter(|e| !e.is_empty());
        let regex = match expression {
            Some(expression) => RegexBuilder::new(expression).size_limit(1 << 20).build().map_err(|err| {
                // The last line of the parser's report is the reason.
                let reason = err.to_string();
                let reason = reason.lines().last().unwrap_or_default().trim().trim_start_matches("error: ");
                format!("The expression cannot be used: {}.", reason.trim_end_matches('.'))
            })?,
            None => RegexBuilder::new(&regex::escape(typed))
                .case_insensitive(true)
                .build()
                .map_err(|_| "The text cannot be searched for.".to_string())?,
        };
        Ok(Some(Self { source: typed.to_string(), regex }))
    }

    /// The pattern as it was typed.
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.regex.is_match(text)
    }

    /// Where the pattern is in `text`, as byte ranges, in order. A match
    /// of nothing (`/x*/`) is none.
    pub fn find(&self, text: &str) -> impl Iterator<Item = Range<usize>> {
        self.regex.find_iter(text).map(|found| found.range()).filter(|range| !range.is_empty())
    }
}

/// The ground a highlight puts under what it matches. The app draws each
/// with the soft colour of its meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Colour {
    #[default]
    Yellow,
    Red,
    Green,
    Blue,
    Ember,
    Grey,
}

impl Colour {
    pub const ALL: [Colour; 6] =
        [Colour::Yellow, Colour::Red, Colour::Green, Colour::Blue, Colour::Ember, Colour::Grey];

    /// The colour after this one, round at the end.
    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|colour| *colour == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    pub fn name(self) -> &'static str {
        match self {
            Colour::Yellow => "yellow",
            Colour::Red => "red",
            Colour::Green => "green",
            Colour::Blue => "blue",
            Colour::Ember => "ember",
            Colour::Grey => "grey",
        }
    }
}

/// A highlight as it is kept in the settings: what to look for, the
/// colour, and whether the whole line takes it or only the text found.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Highlight {
    pub pattern: String,
    pub colour: Colour,
    #[serde(rename = "whole-line", skip_serializing_if = "std::ops::Not::not")]
    pub line: bool,
}

/// A value a field of a JSON line must have for the line to show.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldFilter {
    pub field: String,
    pub value: String,
}

/// A search kept under a name: the text of the search field and the
/// field filters that were on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSearch {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FieldFilter>,
}

impl SavedSearch {
    /// What the search looks for, in a line: `error · level=warn`.
    pub fn summary(&self) -> String {
        let filters = self.filters.iter().map(|filter| format!("{}={}", filter.field, filter.value));
        let parts: Vec<String> =
            (!self.text.is_empty()).then(|| self.text.clone()).into_iter().chain(filters).collect();
        parts.join(" \u{b7} ")
    }
}

/// What the highlights make of a line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Marks {
    /// The colour of the whole line, when a rule for whole lines matches.
    pub line: Option<Colour>,
    /// The texts found by the other rules, in order, none over another.
    pub texts: Vec<(Range<usize>, Colour)>,
}

/// The highlights, ready to mark lines. A rule without a pattern, or
/// with an expression that cannot be used, marks nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marker {
    rules: Vec<(Pattern, Colour, bool)>,
}

impl Marker {
    pub fn new(highlights: &[Highlight]) -> Self {
        let rules = highlights
            .iter()
            .filter_map(|rule| Some((Pattern::parse(&rule.pattern).ok()??, rule.colour, rule.line)))
            .collect();
        Self { rules }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Mark a line. Where two rules want the same text, the one that
    /// comes first in the list has it.
    pub fn marks(&self, text: &str) -> Marks {
        let mut marks = Marks::default();
        for (pattern, colour, line) in &self.rules {
            if *line {
                if marks.line.is_none() && pattern.is_match(text) {
                    marks.line = Some(*colour);
                }
                continue;
            }
            for found in pattern.find(text) {
                let free = marks.texts.iter().all(|(taken, _)| found.end <= taken.start || taken.end <= found.start);
                if free {
                    marks.texts.push((found, *colour));
                }
            }
        }
        marks.texts.sort_by_key(|(range, _)| range.start);
        marks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(typed: &str) -> Pattern {
        Pattern::parse(typed).unwrap().unwrap()
    }

    #[test]
    fn plain_text_is_found_whatever_its_case_and_an_expression_as_written() {
        assert_eq!(Pattern::parse(""), Ok(None));
        let plain = pattern("Error");
        assert!(plain.is_match("an ERROR here") && plain.is_match("errors") && !plain.is_match("fine"));
        assert_eq!(plain.find("Error, error").collect::<Vec<_>>(), [0..5, 7..12]);
        // What means something in an expression is plain text without the slashes.
        assert!(pattern("a.b (x)").is_match("A.B (X)") && !pattern("a.b").is_match("aXb"));
        // The places are those of the text as it is written.
        assert_eq!(pattern("caf\u{e9}").find("Un CAF\u{c9} qui").next(), Some(3..8));

        let expression = pattern("/time(out|d out)|refused/");
        assert!(expression.is_match("connection refused") && expression.is_match("timed out"));
        assert!(!expression.is_match("Refused"), "an expression minds the case");
        assert!(pattern("/(?i)refused/").is_match("Refused"));
        assert_eq!(pattern("/\\d+/").find("GET /cart 500 in 12ms").collect::<Vec<_>>(), [10..13, 17..19]);
        assert_eq!(pattern("/x*/").find("abc").count(), 0, "nothing found is no match");
        // One slash, or two with nothing between, is text.
        assert!(pattern("/").is_match("a/b") && pattern("//").is_match("http://x"));
        assert_eq!(expression.source(), "/time(out|d out)|refused/");

        let error = Pattern::parse("/(/").unwrap_err();
        assert!(error.starts_with("The expression cannot be used: ") && error.ends_with('.'), "{error}");
        assert!(!error.ends_with(".."), "{error}");
    }

    #[test]
    fn highlights_mark_texts_and_lines_and_the_first_rule_wins() {
        let rule = |pattern: &str, colour, line| Highlight { pattern: pattern.into(), colour, line };
        let marker = Marker::new(&[
            rule("error", Colour::Red, false),
            rule("/\\d{3}/", Colour::Blue, false),
            rule("", Colour::Green, false),
            rule("/(/", Colour::Green, false),
            rule("error 5", Colour::Yellow, false),
            rule("panic", Colour::Ember, true),
            rule("error", Colour::Grey, true),
        ]);
        assert!(!marker.is_empty() && Marker::new(&[rule("", Colour::Red, false)]).is_empty());
        let marks = marker.marks("GET /cart 500 Error 502");
        // "error 5" comes after the rules that already hold its text.
        assert_eq!(marks.texts, [(10..13, Colour::Blue), (14..19, Colour::Red), (20..23, Colour::Blue)]);
        assert_eq!(marks.line, Some(Colour::Grey));
        assert_eq!(marker.marks("panic: error").line, Some(Colour::Ember), "the first rule for lines wins");
        assert_eq!(marker.marks("all fine"), Marks::default());
        assert_eq!(Marker::default().marks("error"), Marks::default());
        assert_eq!(Colour::Grey.next(), Colour::Yellow);
        assert_eq!(Colour::Yellow.next().name(), "red");
    }

    #[test]
    fn a_saved_search_says_what_it_looks_for() {
        let filter = |field: &str, value: &str| FieldFilter { field: field.into(), value: value.into() };
        let search = SavedSearch { name: "Slow".into(), text: "took".into(), filters: vec![filter("level", "warn")] };
        assert_eq!(search.summary(), "took \u{b7} level=warn");
        assert_eq!(SavedSearch { text: "x".into(), ..Default::default() }.summary(), "x");
    }
}
