//! Lines of a log that are JSON objects, read as fields.
//!
//! A program that logs JSON writes one object a line: `{"level":"info",
//! "msg":"listening","port":8080}`. Read as fields, the line can be shown
//! the way a person would write it (`INFO listening port=8080`), the
//! fields can be counted, and lines can be chosen by the value of one.
//! Objects inside objects become fields with dotted names (`http.status`);
//! lists stay as they are written.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde_json::Value;

use super::pattern::FieldFilter;

/// How deep objects inside objects become fields of their own; deeper
/// ones stay as they are written.
const DEPTH: usize = 4;
/// The most distinct values counted for a field, and the longest value
/// that is counted: a field of free text is not a thing to filter by.
const VALUES: usize = 200;
const VALUE_LENGTH: usize = 80;

/// The fields of a line that is a JSON object, in the order they are
/// written, each value as text. `None` for any other line.
pub fn fields(text: &str) -> Option<Vec<(String, String)>> {
    let text = text.trim_start();
    if !text.starts_with('{') {
        return None;
    }
    let object: serde_json::Map<String, Value> = serde_json::from_str(text).ok()?;
    let mut fields = Vec::with_capacity(object.len());
    flatten(String::new(), object, DEPTH, &mut fields);
    Some(fields)
}

fn flatten(prefix: String, object: serde_json::Map<String, Value>, depth: usize, into: &mut Vec<(String, String)>) {
    for (key, value) in object {
        let name = if prefix.is_empty() { key } else { format!("{prefix}.{key}") };
        match value {
            Value::Object(inner) if depth > 1 && !inner.is_empty() => flatten(name, inner, depth - 1, into),
            Value::String(text) => into.push((name, text)),
            other => into.push((name, other.to_string())),
        }
    }
}

/// How bad the level of a line says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Debug,
}

/// The level of a line as it is shown, and how bad it is. Words are
/// taken as they are (`warn`, `WARNING`, `err`); numbers are the levels
/// of pino and bunyan, where 30 is info.
pub fn level(value: &str) -> (String, Severity) {
    if let Ok(number) = value.parse::<f64>() {
        let (name, severity) = match number as i64 {
            ..=14 => ("TRACE", Severity::Debug),
            15..=24 => ("DEBUG", Severity::Debug),
            25..=34 => ("INFO", Severity::Info),
            35..=44 => ("WARN", Severity::Warning),
            45..=54 => ("ERROR", Severity::Error),
            _ => ("FATAL", Severity::Error),
        };
        return (name.to_string(), severity);
    }
    let lower = value.to_lowercase();
    let starts = |words: &[&str]| words.iter().any(|word| lower.starts_with(word));
    let severity = if starts(&["err", "fatal", "crit", "panic", "alert", "emerg", "severe"]) {
        Severity::Error
    } else if starts(&["warn"]) {
        Severity::Warning
    } else if starts(&["debug", "trace", "verbose", "fine"]) {
        Severity::Debug
    } else {
        Severity::Info
    };
    (value.to_uppercase(), severity)
}

fn is_named(name: &str, names: &[&str]) -> bool {
    names.iter().any(|known| name.eq_ignore_ascii_case(known))
}

const LEVEL: &[&str] = &["level", "lvl", "severity", "loglevel", "log.level", "levelname"];
const MESSAGE: &[&str] = &["msg", "message"];
/// The time the program wrote itself: the log has its own before the line.
const TIME: &[&str] = &["time", "ts", "timestamp", "@timestamp", "t", "asctime"];

/// A JSON line as it is shown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pretty {
    pub text: String,
    /// Where the level is in the text, and how bad it is.
    pub level: Option<(Range<usize>, Severity)>,
    /// Where the names of the fields are, each with its `=`.
    pub keys: Vec<Range<usize>>,
}

/// Write the fields of a line the way a person would: the level, the
/// message, then every other field as `name=value`, a value with spaces
/// in quotes. The time the program wrote is left out, as are the fields
/// in `hidden`.
pub fn pretty(fields: &[(String, String)], hidden: &BTreeSet<String>) -> Pretty {
    let shown = |names: &[&str]| fields.iter().find(|(name, _)| is_named(name, names) && !hidden.contains(name));
    let mut pretty = Pretty::default();
    let level_field = shown(LEVEL);
    if let Some((_, value)) = level_field {
        let (word, severity) = level(value);
        pretty.text.push_str(&word);
        pretty.level = Some((0..word.len(), severity));
    }
    let message_field = shown(MESSAGE);
    if let Some((_, message)) = message_field {
        if !pretty.text.is_empty() {
            pretty.text.push(' ');
        }
        pretty.text.push_str(message);
    }
    let used = |name: &String| {
        level_field.is_some_and(|(used, _)| used == name) || message_field.is_some_and(|(used, _)| used == name)
    };
    for (name, value) in fields {
        if used(name) || is_named(name, TIME) || hidden.contains(name) {
            continue;
        }
        if !pretty.text.is_empty() {
            pretty.text.push(' ');
        }
        let start = pretty.text.len();
        pretty.text.push_str(name);
        pretty.text.push('=');
        pretty.keys.push(start..pretty.text.len());
        // A list or an object reads as it is written; other text is
        // quoted where it would not read as one value.
        let plain = value.starts_with(['[', '{'])
            || (!value.is_empty() && !value.contains(|c: char| c.is_whitespace() || c == '"' || c == '='));
        if plain {
            pretty.text.push_str(value);
        } else {
            pretty.text.push_str(&Value::String(value.clone()).to_string());
        }
    }
    pretty
}

/// Whether a line shows under the filters: for every field that has
/// filters, the line has one of their values. A line that is not a JSON
/// object has no fields, so it shows only without filters.
pub fn passes(fields: Option<&[(String, String)]>, filters: &[FieldFilter]) -> bool {
    if filters.is_empty() {
        return true;
    }
    let Some(fields) = fields else { return false };
    let has = |filter: &FieldFilter| fields.iter().any(|(name, value)| *name == filter.field && *value == filter.value);
    // Each field's filters are alternatives: one of them is enough.
    filters.iter().all(|filter| has(filter) || filters.iter().any(|other| other.field == filter.field && has(other)))
}

/// What is known of one field over the lines read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Field {
    /// How many lines have it.
    pub count: u32,
    values: BTreeMap<String, u32>,
    /// Some values were not counted: there are too many, or they are long.
    pub more: bool,
}

impl Field {
    /// The values seen most often, with how often, at most `most`.
    pub fn top(&self, most: usize) -> Vec<(&str, u32)> {
        let mut values: Vec<(&str, u32)> = self.values.iter().map(|(value, count)| (value.as_str(), *count)).collect();
        values.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        values.truncate(most);
        values
    }

    /// How many distinct values were counted.
    pub fn distinct(&self) -> usize {
        self.values.len()
    }
}

/// The fields of the JSON lines of a log, counted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Fields {
    /// How many lines were JSON objects.
    pub lines: usize,
    fields: BTreeMap<String, Field>,
}

impl Fields {
    /// Count the fields of one more line.
    pub fn add(&mut self, fields: &[(String, String)]) {
        self.lines += 1;
        for (name, value) in fields {
            let field = self.fields.entry(name.clone()).or_default();
            field.count += 1;
            if value.len() > VALUE_LENGTH {
                field.more = true;
            } else if let Some(count) = field.values.get_mut(value) {
                *count += 1;
            } else if field.values.len() < VALUES {
                field.values.insert(value.clone(), 1);
            } else {
                field.more = true;
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&Field> {
        self.fields.get(name)
    }

    /// The fields, the ones most lines have first, then by name.
    pub fn list(&self) -> Vec<(&str, &Field)> {
        let mut list: Vec<(&str, &Field)> = self.fields.iter().map(|(name, field)| (name.as_str(), field)).collect();
        list.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(b.0)));
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(fields: &[(String, String)]) -> Vec<(&str, &str)> {
        fields.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect()
    }

    const LINE: &str = r#"{"ts":"2026-12-01T10:00:00Z","level":"warn","msg":"slow request","path":"/cart","took":1.5,"ok":false,"http":{"status":502,"peer":{"ip":"10.0.0.7"}},"tags":["a","b"],"note":"two words","none":null}"#;

    #[test]
    fn a_json_object_is_read_as_fields_and_nothing_else_is() {
        let fields = fields(LINE).unwrap();
        assert_eq!(
            named(&fields),
            [
                ("ts", "2026-12-01T10:00:00Z"),
                ("level", "warn"),
                ("msg", "slow request"),
                ("path", "/cart"),
                ("took", "1.5"),
                ("ok", "false"),
                ("http.status", "502"),
                ("http.peer.ip", "10.0.0.7"),
                ("tags", r#"["a","b"]"#),
                ("note", "two words"),
                ("none", "null"),
            ]
        );
        for other in ["plain text", "[1,2]", "{not json", "\"text\"", "12", "", "{\"a\":1} trailing"] {
            assert_eq!(super::fields(other), None, "{other}");
        }
        assert_eq!(super::fields("  {}"), Some(Vec::new()));
        // Past the depth an object stays as it is written; an empty one too.
        let deep = super::fields(r#"{"a":{"b":{"c":{"d":{"e":1}}}},"f":{}}"#).unwrap();
        assert_eq!(named(&deep), [("a.b.c.d", r#"{"e":1}"#), ("f", "{}")]);
    }

    #[test]
    fn a_json_line_shows_as_level_message_and_fields() {
        let fields = fields(LINE).unwrap();
        let shown = pretty(&fields, &BTreeSet::new());
        assert_eq!(
            shown.text,
            r#"WARN slow request path=/cart took=1.5 ok=false http.status=502 http.peer.ip=10.0.0.7 tags=["a","b"] note="two words" none=null"#
        );
        assert_eq!(shown.level, Some((0..4, Severity::Warning)));
        let keys: Vec<&str> = shown.keys.iter().map(|range| &shown.text[range.clone()]).collect();
        assert_eq!(keys, ["path=", "took=", "ok=", "http.status=", "http.peer.ip=", "tags=", "note=", "none="]);

        // Hidden fields are left out, the level and the message too.
        let hidden: BTreeSet<String> =
            ["level", "took", "tags", "note", "none", "http.peer.ip"].map(String::from).into();
        let shown = pretty(&fields, &hidden);
        assert_eq!(shown.text, "slow request path=/cart ok=false http.status=502");
        assert_eq!(shown.level, None);
        // A line with neither level nor message is its fields.
        let bare = super::fields(r#"{"a":"","b":"x=y"}"#).unwrap();
        assert_eq!(pretty(&bare, &BTreeSet::new()).text, r#"a="" b="x=y""#);
        assert_eq!(pretty(&[], &BTreeSet::new()), Pretty::default());
    }

    #[test]
    fn levels_are_words_or_numbers() {
        assert_eq!(level("error"), ("ERROR".to_string(), Severity::Error));
        assert_eq!(level("Warning"), ("WARNING".to_string(), Severity::Warning));
        assert_eq!(level("info"), ("INFO".to_string(), Severity::Info));
        assert_eq!(level("DEBUG").1, Severity::Debug);
        assert_eq!(level("critical").1, Severity::Error);
        assert_eq!(level("notice").1, Severity::Info);
        assert_eq!(level("30"), ("INFO".to_string(), Severity::Info));
        assert_eq!(level("40"), ("WARN".to_string(), Severity::Warning));
        assert_eq!(level("50"), ("ERROR".to_string(), Severity::Error));
        assert_eq!(level("60"), ("FATAL".to_string(), Severity::Error));
        assert_eq!(level("10"), ("TRACE".to_string(), Severity::Debug));
    }

    #[test]
    fn lines_are_chosen_by_the_values_of_their_fields() {
        let filter = |field: &str, value: &str| FieldFilter { field: field.into(), value: value.into() };
        let fields = fields(LINE).unwrap();
        let line = Some(fields.as_slice());
        assert!(passes(line, &[]) && passes(None, &[]));
        assert!(passes(line, &[filter("level", "warn")]));
        assert!(!passes(line, &[filter("level", "error")]));
        assert!(!passes(line, &[filter("level", "WARN")]), "a value is taken as it is written");
        // Two values of one field: either. Two fields: both.
        assert!(passes(line, &[filter("level", "error"), filter("level", "warn")]));
        assert!(passes(line, &[filter("level", "warn"), filter("http.status", "502")]));
        assert!(!passes(line, &[filter("level", "warn"), filter("http.status", "200")]));
        assert!(!passes(line, &[filter("missing", "x")]));
        assert!(!passes(None, &[filter("level", "warn")]), "a line that is not JSON has no fields");
    }

    #[test]
    fn fields_are_counted_with_their_values() {
        let mut counted = Fields::default();
        assert!(counted.is_empty());
        for line in [
            r#"{"level":"info","msg":"a","user":"ada"}"#,
            r#"{"level":"info","msg":"b"}"#,
            r#"{"level":"warn","msg":"c","user":"bob"}"#,
        ] {
            counted.add(&fields(line).unwrap());
        }
        assert_eq!(counted.lines, 3);
        let names: Vec<(&str, u32)> = counted.list().iter().map(|(name, field)| (*name, field.count)).collect();
        assert_eq!(names, [("level", 3), ("msg", 3), ("user", 2)]);
        let level = counted.get("level").unwrap();
        assert_eq!(level.top(5), [("info", 2), ("warn", 1)]);
        assert_eq!((level.top(1).len(), level.distinct(), level.more), (1, 2, false));

        // A long value is not counted, nor are values past the limit.
        let long = "x".repeat(VALUE_LENGTH + 1);
        counted.add(&[("msg".to_string(), long)]);
        assert!(counted.get("msg").unwrap().more && counted.get("msg").unwrap().distinct() == 3);
        for n in 0..VALUES + 5 {
            counted.add(&[("id".to_string(), n.to_string())]);
        }
        let id = counted.get("id").unwrap();
        assert_eq!((id.count as usize, id.distinct(), id.more), (VALUES + 5, VALUES, true));
    }
}
