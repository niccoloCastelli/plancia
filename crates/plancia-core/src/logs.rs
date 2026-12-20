//! Container logs: the last lines of a container, or what it wrote in a
//! range of time, and, when following, every line it writes from then on.
//!
//! What is made of the lines once they are read is in the modules under
//! this one: [`pattern`] finds text in them and marks it, [`json`] reads
//! the lines that are JSON objects as fields, [`export`] writes them to
//! a file.

pub mod export;
pub mod json;
pub mod pattern;

use futures::stream::{BoxStream, StreamExt};
use futures::{AsyncBufReadExt, TryStreamExt};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, LogParams};

use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, classify};

/// Which lines of a container to read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LogOptions {
    /// Keep the stream open and deliver new lines as they are written.
    pub follow: bool,
    /// The container's previous run, when it was restarted: what it wrote
    /// before it died. Never followed.
    pub previous: bool,
    /// Which part of the log to read.
    pub range: Range,
}

impl Default for LogOptions {
    fn default() -> Self {
        Self { follow: true, previous: false, range: Range::default() }
    }
}

/// How many of the last lines a log starts with, unless a range says
/// otherwise.
pub const TAIL: i64 = 500;

/// The part of a log to read. The API server is asked for it, so a range
/// reaches as far back as the node keeps the log, not only as far as the
/// lines already read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Range {
    /// This many of the last lines.
    Tail(i64),
    /// What was written in the last so many seconds.
    Last(i64),
    /// From the start of the container.
    Everything,
    /// Between two moments, each as `2026-12-01T10:00:00Z` ([`moment`]).
    /// Without a start, from the start of the container; without an
    /// end, up to now and on. With an end the log is not followed.
    Between { from: Option<String>, to: Option<String> },
}

impl Default for Range {
    fn default() -> Self {
        Range::Tail(TAIL)
    }
}

impl Range {
    /// The ranges offered ready made, in the order they are listed.
    pub const PRESETS: [Range; 7] = [
        Range::Tail(TAIL),
        Range::Last(5 * 60),
        Range::Last(15 * 60),
        Range::Last(60 * 60),
        Range::Last(6 * 60 * 60),
        Range::Last(24 * 60 * 60),
        Range::Everything,
    ];

    /// The range in words: "Last 500 lines", "Last 15 minutes",
    /// "From 2026-12-01 10:00:00 to 10:05:00".
    pub fn label(&self) -> String {
        let said = |moment: &str| moment.trim_end_matches('Z').replace('T', " ");
        match self {
            Range::Tail(lines) => format!("Last {lines} lines"),
            Range::Last(seconds) => match seconds {
                3600 => "Last hour".to_string(),
                s if s % 3600 == 0 => format!("Last {} hours", s / 3600),
                60 => "Last minute".to_string(),
                s if s % 60 == 0 => format!("Last {} minutes", s / 60),
                s => format!("Last {s} seconds"),
            },
            Range::Everything => "Everything".to_string(),
            Range::Between { from: None, to: None } => "Everything".to_string(),
            Range::Between { from: Some(from), to: None } => format!("Since {}", said(from)),
            Range::Between { from: None, to: Some(to) } => format!("Until {}", said(to)),
            Range::Between { from: Some(from), to: Some(to) } => {
                // The day is said once when both moments are in it.
                let (from, to) = (said(from), said(to));
                match (from.split_once(' '), to.split_once(' ')) {
                    (Some((day, _)), Some((other, time))) if day == other => format!("From {from} to {time}"),
                    _ => format!("From {from} to {to}"),
                }
            }
        }
    }

    /// The log ends where the range does: there is nothing to follow.
    pub fn is_closed(&self) -> bool {
        matches!(self, Range::Between { to: Some(_), .. })
    }

    /// The moment after which lines are left out, to the second.
    fn until(&self) -> Option<&str> {
        match self {
            Range::Between { to: Some(to), .. } => to.get(..19),
            _ => None,
        }
    }
}

/// A moment as a person types it, in UTC, as the times of a log are:
/// `10:05` or `10:05:30` of the day `today` (`2026-12-01`), a day alone
/// for its midnight, or a day and a time with a space or a `T` between
/// them. The answer is `2026-12-01T10:05:00Z`; the error says what is
/// accepted.
pub fn moment(typed: &str, today: &str) -> Result<String, String> {
    const HELP: &str =
        "Write a time as 10:05 or 10:05:30, with the day before it if it is not today: 2026-12-01 10:05.";
    let typed = typed.trim().trim_end_matches(['Z', 'z']);
    let (day, time) = match typed.split_once([' ', 'T', 't']) {
        Some((day, time)) => (day.trim(), time.trim()),
        None if typed.contains(':') => (today, typed),
        None => (typed, "00:00:00"),
    };
    let time = match time.split(':').count() {
        2 => format!("{time}:00"),
        _ => time.to_string(),
    };
    let whole = format!("{day}T{time}Z");
    // Fractions of a second are not asked of anybody.
    let exact =
        whole.len() == 20 && whole.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b'T' | b'Z'));
    match whole.parse::<jiff::Timestamp>() {
        Ok(_) if exact => Ok(whole),
        _ => Err(HELP.to_string()),
    }
}

/// The moment it is now.
pub fn now() -> jiff::Timestamp {
    jiff::Timestamp::now()
}

/// The day it is now in UTC, as `2026-12-01`.
pub fn today() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%d").to_string()
}

/// A line of a log: when the container runtime received it, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// The RFC 3339 timestamp the server put before the line.
    pub time: String,
    pub text: String,
}

impl LogLine {
    /// Split a line as the server sends it with `timestamps=true`:
    /// `2026-12-01T10:00:00.123456789Z the text`.
    pub fn parse(raw: &str) -> Self {
        let raw = raw.trim_end_matches(['\r', '\n']);
        match raw.split_once(' ') {
            Some((time, text)) if time.len() >= 20 && time.as_bytes()[4] == b'-' && time.ends_with('Z') => {
                Self { time: time.to_string(), text: text.to_string() }
            }
            _ => Self { time: String::new(), text: raw.to_string() },
        }
    }

    /// The time of day, to the second: `10:00:00`.
    pub fn clock(&self) -> &str {
        self.time.get(11..19).unwrap_or_default()
    }

    /// The moment to the second, `2026-12-01T10:00:00`: two of them
    /// compare as text the way they do in time.
    pub fn second(&self) -> &str {
        self.time.get(..19).unwrap_or_default()
    }
}

impl ClusterSession {
    /// The log of one container of a pod, line by line. The stream ends
    /// when the log does (never, while following a running container), and
    /// yields one error if the log cannot be read.
    pub fn logs(
        &self,
        pod: &ObjKey,
        container: &str,
        options: &LogOptions,
    ) -> BoxStream<'static, Result<LogLine, SessionError>> {
        let api: Api<Pod> = match &pod.namespace {
            Some(namespace) => Api::namespaced(self.client.clone(), namespace),
            None => Api::default_namespaced(self.client.clone()),
        };
        let range = &options.range;
        let params = LogParams {
            container: Some(container.to_string()),
            follow: options.follow && !options.previous && !range.is_closed(),
            previous: options.previous,
            tail_lines: match range {
                Range::Tail(lines) => Some(*lines),
                _ => None,
            },
            since_seconds: match range {
                Range::Last(seconds) => Some(*seconds),
                _ => None,
            },
            since_time: match range {
                Range::Between { from: Some(from), .. } => from.parse().ok(),
                _ => None,
            },
            timestamps: true,
            ..LogParams::default()
        };
        let until = range.until().map(str::to_string);
        let (name, server) = (pod.name.clone(), self.server.clone());
        let action = format!("read the log of {container} in {pod}");
        let opened = async move {
            let fail = move |err: kube::Error| classify(err, &server, &action);
            match api.log_stream(&name, &params).await {
                Ok(reader) => {
                    let fail = fail.clone();
                    let lines = reader
                        .lines()
                        .map_ok(|line| LogLine::parse(&line))
                        .map_err(move |err| fail(kube::Error::ReadEvents(err)));
                    match until {
                        // The server knows no end: the log is read up to
                        // the first line written after it.
                        Some(until) => lines
                            .take_while(move |line| {
                                let after =
                                    matches!(line, Ok(line) if !line.time.is_empty() && line.second() > until.as_str());
                                std::future::ready(!after)
                            })
                            .boxed(),
                        None => lines.boxed(),
                    }
                }
                Err(err) => futures::stream::once(async move { Err(fail(err)) }).boxed(),
            }
        };
        futures::stream::once(opened).flatten().boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_split_into_its_time_and_text() {
        let line = LogLine::parse("2026-12-01T10:00:00.123456789Z listening on :8080\n");
        assert_eq!((line.clock(), line.text.as_str()), ("10:00:00", "listening on :8080"));
        // Without a timestamp the whole line is text; so is one that only looks like it.
        let plain = LogLine::parse("no time here");
        assert_eq!((plain.time.as_str(), plain.text.as_str(), plain.clock()), ("", "no time here", ""));
        assert_eq!(LogLine::parse("2026-12-01T10:00:00Z").text, "2026-12-01T10:00:00Z");
        assert_eq!(LogLine::parse("2026-12-01T10:00:00Z ").text, "");
        assert_eq!(line.second(), "2026-12-01T10:00:00");
    }

    #[test]
    fn a_moment_is_read_as_it_is_typed() {
        let today = "2026-12-01";
        assert_eq!(moment("10:05", today).as_deref(), Ok("2026-12-01T10:05:00Z"));
        assert_eq!(moment(" 10:05:30 ", today).as_deref(), Ok("2026-12-01T10:05:30Z"));
        assert_eq!(moment("2026-11-30 23:59", today).as_deref(), Ok("2026-11-30T23:59:00Z"));
        assert_eq!(moment("2026-11-30T23:59:10Z", today).as_deref(), Ok("2026-11-30T23:59:10Z"));
        assert_eq!(moment("2026-11-30", today).as_deref(), Ok("2026-11-30T00:00:00Z"));
        for wrong in ["", "soon", "25:00", "10:61", "2026-13-01 10:00", "2026-02-30", "10", "10:05:30.5", "1:5"] {
            assert!(moment(wrong, today).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_range_says_what_it_is_and_whether_it_ends() {
        let labels: Vec<String> = Range::PRESETS.iter().map(Range::label).collect();
        assert_eq!(
            labels,
            [
                "Last 500 lines",
                "Last 5 minutes",
                "Last 15 minutes",
                "Last hour",
                "Last 6 hours",
                "Last 24 hours",
                "Everything"
            ]
        );
        let at = |text: &str| Some(text.to_string());
        let between = Range::Between { from: at("2026-12-01T10:00:00Z"), to: at("2026-12-01T10:05:00Z") };
        assert_eq!(between.label(), "From 2026-12-01 10:00:00 to 10:05:00");
        assert!(between.is_closed() && between.until() == Some("2026-12-01T10:05:00"));
        let days = Range::Between { from: at("2026-11-30T23:00:00Z"), to: at("2026-12-01T01:00:00Z") };
        assert_eq!(days.label(), "From 2026-11-30 23:00:00 to 2026-12-01 01:00:00");
        let open = Range::Between { from: at("2026-12-01T10:00:00Z"), to: None };
        assert_eq!(open.label(), "Since 2026-12-01 10:00:00");
        assert!(!open.is_closed() && !Range::Everything.is_closed());
        assert_eq!(Range::Between { from: None, to: at("2026-12-01T10:05:00Z") }.label(), "Until 2026-12-01 10:05:00");
        assert_eq!(LogOptions::default().range, Range::Tail(TAIL));
    }
}
