//! A log written to a file: as text, the way `kubectl logs --timestamps`
//! prints it, or as JSON Lines, one object a line, for a program to read.
//!
//! The times in the file are the server's own, whole and in UTC
//! (`2026-12-01T10:00:00.123456789Z`), whatever zone the window shows
//! them in: a file is read elsewhere, by other programs, and a time
//! with its `Z` means the same everywhere.

use std::io::Write;
use std::path::Path;

/// One line to write, with where it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row<'a> {
    /// The server's timestamp of the line, empty when it has none.
    pub time: &'a str,
    pub namespace: Option<&'a str>,
    pub pod: &'a str,
    pub container: &'a str,
    /// What the line is called in a log of several containers; none in
    /// the log of one.
    pub label: Option<&'a str>,
    pub text: &'a str,
}

/// How a log is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// A line of text for each line: its time, its source when there are
    /// several, its text.
    Text,
    /// An object for each line: `time`, `namespace`, `pod`, `container`
    /// and `text`.
    JsonLines,
}

impl Format {
    /// The format a file of this name asks for: JSON Lines for `.jsonl`,
    /// `.ndjson` and `.json`, text for anything else.
    pub fn of(path: &Path) -> Self {
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        match extension.as_str() {
            "jsonl" | "ndjson" | "json" => Format::JsonLines,
            _ => Format::Text,
        }
    }
}

/// Write `rows` to `out`. Returns how many lines were written.
pub fn write<'a>(out: &mut impl Write, format: Format, rows: impl Iterator<Item = Row<'a>>) -> std::io::Result<usize> {
    let mut written = 0;
    for row in rows {
        match format {
            Format::Text => {
                for part in [Some(row.time).filter(|time| !time.is_empty()), row.label].into_iter().flatten() {
                    out.write_all(part.as_bytes())?;
                    out.write_all(b" ")?;
                }
                out.write_all(row.text.as_bytes())?;
            }
            Format::JsonLines => {
                let mut object = serde_json::Map::new();
                if !row.time.is_empty() {
                    object.insert("time".into(), row.time.into());
                }
                if let Some(namespace) = row.namespace {
                    object.insert("namespace".into(), namespace.into());
                }
                object.insert("pod".into(), row.pod.into());
                object.insert("container".into(), row.container.into());
                object.insert("text".into(), row.text.into());
                serde_json::to_writer(&mut *out, &object)?;
            }
        }
        out.write_all(b"\n")?;
        written += 1;
    }
    Ok(written)
}

/// The name offered for the file of a log called `title` and saved at
/// `now`, by the clocks of `zone`: `web-7d9f-20261201-100000.log`. What
/// a file name cannot hold becomes a dash.
pub fn file_name(title: &str, now: jiff::Timestamp, zone: &super::Zone) -> String {
    let safe: String =
        title.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).collect();
    let safe = safe.trim_matches(['-', '.']);
    let name = if safe.is_empty() { "log" } else { safe };
    format!("{name}-{}.log", now.to_zoned(zone.0.clone()).strftime("%Y%m%d-%H%M%S"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Row<'static>> {
        let row = Row {
            time: "2026-12-01T10:00:00.123456789Z",
            namespace: Some("shop"),
            pod: "web-a",
            container: "main",
            label: None,
            text: "GET /cart 500",
        };
        vec![
            row,
            Row { time: "", label: Some("web-b"), pod: "web-b", text: "say \"hi\"\ttab", ..row },
            Row { namespace: None, text: "", ..row },
        ]
    }

    #[test]
    fn a_log_is_written_as_text_or_as_json_lines() {
        let mut text = Vec::new();
        assert_eq!(write(&mut text, Format::Text, rows().into_iter()).unwrap(), 3);
        assert_eq!(
            String::from_utf8(text).unwrap(),
            "2026-12-01T10:00:00.123456789Z GET /cart 500\nweb-b say \"hi\"\ttab\n2026-12-01T10:00:00.123456789Z \n"
        );

        let mut json = Vec::new();
        assert_eq!(write(&mut json, Format::JsonLines, rows().into_iter()).unwrap(), 3);
        let json = String::from_utf8(json).unwrap();
        let lines: Vec<&str> = json.lines().collect();
        assert_eq!(
            lines[0],
            r#"{"time":"2026-12-01T10:00:00.123456789Z","namespace":"shop","pod":"web-a","container":"main","text":"GET /cart 500"}"#
        );
        assert_eq!(lines[1], r#"{"namespace":"shop","pod":"web-b","container":"main","text":"say \"hi\"\ttab"}"#);
        // Every line is an object that reads back.
        for line in &lines {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            assert!(value["pod"].is_string() && value["text"].is_string());
        }
        assert_eq!(lines.len(), 3);
        assert_eq!(write(&mut Vec::new(), Format::Text, std::iter::empty()).unwrap(), 0);
    }

    #[test]
    fn the_name_of_the_file_says_the_format_and_the_log() {
        assert_eq!(Format::of(Path::new("/tmp/web.log")), Format::Text);
        assert_eq!(Format::of(Path::new("web.txt")), Format::Text);
        assert_eq!(Format::of(Path::new("web")), Format::Text);
        assert_eq!(Format::of(Path::new("web.JSONL")), Format::JsonLines);
        assert_eq!(Format::of(Path::new("web.ndjson")), Format::JsonLines);
        assert_eq!(Format::of(Path::new("web.json")), Format::JsonLines);

        let now: jiff::Timestamp = "2026-12-01T10:00:00Z".parse().unwrap();
        let utc = crate::logs::Zone::utc();
        assert_eq!(file_name("web-7d9f", now, &utc), "web-7d9f-20261201-100000.log");
        assert_eq!(file_name("web-a/proxy", now, &crate::logs::Zone::fixed(1)), "web-a-proxy-20261201-110000.log");
        assert_eq!(file_name("../..", now, &utc), "log-20261201-100000.log");
        assert_eq!(file_name("", now, &utc), "log-20261201-100000.log");
    }
}
