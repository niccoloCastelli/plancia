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
    /// "From 2026-12-01 10:00:00 to 10:05:00", its moments as the
    /// clocks of `zone` show them.
    pub fn label(&self, zone: &Zone) -> String {
        let said = |moment: &str| match moment.parse::<jiff::Timestamp>() {
            Ok(at) => at.to_zoned(zone.0.clone()).strftime("%Y-%m-%d %H:%M:%S").to_string(),
            Err(_) => moment.trim_end_matches('Z').replace('T', " "),
        };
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

/// The time zone the times of a log are shown and typed in: the one of
/// this computer, unless a test says another.
#[derive(Debug, Clone)]
pub struct Zone(jiff::tz::TimeZone);

impl Zone {
    /// The time zone of this computer.
    pub fn local() -> Self {
        Self(jiff::tz::TimeZone::system())
    }

    pub fn utc() -> Self {
        Self(jiff::tz::TimeZone::UTC)
    }

    /// A zone so many hours east of UTC all year.
    pub fn fixed(hours: i8) -> Self {
        Self(jiff::tz::TimeZone::fixed(jiff::tz::offset(hours)))
    }

    /// The zone of this name in the time zone database, `Europe/Rome`.
    pub fn named(name: &str) -> Option<Self> {
        jiff::tz::TimeZone::get(name).ok().map(Self)
    }
}

/// A moment in time, as the clock of this computer gives it.
pub type Moment = jiff::Timestamp;

/// A moment as a person types it, by the clocks of `zone`: `10:05` or
/// `10:05:30` of the day it is at `now`, a day alone for its midnight,
/// or a day and a time with a space or a `T` between them. A moment
/// written whole with its offset, `2026-12-01T10:05:00+01:00` or with a
/// `Z`, is taken as it says. The answer is in UTC, as the API server is
/// asked: `2026-12-01T09:05:00Z`; the error says what is accepted.
///
/// Where the clocks go back, an hour comes twice: a start is then the
/// first time it came and an end (`end`) the second, so a range covers
/// both. Where they go forward, an hour does not come at all, and a
/// time in it is refused.
pub fn moment(typed: &str, now: Moment, zone: &Zone, end: bool) -> Result<String, String> {
    const HELP: &str =
        "Write a time as 10:05 or 10:05:30, with the day before it if it is not today: 2026-12-01 10:05.";
    let utc = |at: jiff::Timestamp| at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let typed = typed.trim();
    // Whole, with its offset: it says itself where it is.
    if let Ok(at) = typed.parse::<jiff::Timestamp>() {
        return Ok(utc(at));
    }
    let today = now.to_zoned(zone.0.clone()).strftime("%Y-%m-%d").to_string();
    let (day, time) = match typed.split_once([' ', 'T', 't']) {
        Some((day, time)) => (day.trim(), time.trim()),
        None if typed.contains(':') => (today.as_str(), typed),
        None => (typed, "00:00:00"),
    };
    let time = match time.split(':').count() {
        2 => format!("{time}:00"),
        _ => time.to_string(),
    };
    let whole = format!("{day}T{time}");
    // Fractions of a second are not asked of anybody.
    let exact = whole.len() == 19 && whole.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b'T'));
    let Some(civil) = whole.parse::<jiff::civil::DateTime>().ok().filter(|_| exact) else {
        return Err(HELP.to_string());
    };
    let placed = zone.0.to_ambiguous_zoned(civil);
    if matches!(placed.offset(), jiff::tz::AmbiguousOffset::Gap { .. }) {
        return Err(format!(
            "There was no {} on {day}: the clocks went forward over it.",
            time.strip_suffix(":00").unwrap_or(&time)
        ));
    }
    let placed = if end { placed.later() } else { placed.earlier() };
    placed.map(|at| utc(at.timestamp())).map_err(|_| HELP.to_string())
}

/// The moment it is now.
pub fn now() -> Moment {
    jiff::Timestamp::now()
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

    /// The time of day in UTC, to the second: `10:00:00`.
    pub fn clock(&self) -> &str {
        self.time.get(11..19).unwrap_or_default()
    }

    /// The time of day by the clocks of `zone`, to the second; none for
    /// a line without a time. A time that cannot be read shows as the
    /// server wrote it.
    pub fn clock_in(&self, zone: &Zone) -> Option<String> {
        if self.time.is_empty() {
            return None;
        }
        Some(match self.time.parse::<jiff::Timestamp>() {
            Ok(at) => at.to_zoned(zone.0.clone()).strftime("%H:%M:%S").to_string(),
            Err(_) => self.clock().to_string(),
        })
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
        // By the clocks of a zone; a line without a time has none.
        assert_eq!(line.clock_in(&Zone::utc()).as_deref(), Some("10:00:00"));
        assert_eq!(line.clock_in(&Zone::fixed(1)).as_deref(), Some("11:00:00"));
        assert_eq!(LogLine::parse("2026-12-01T23:30:00Z late").clock_in(&Zone::fixed(1)).as_deref(), Some("00:30:00"));
        assert_eq!(plain.clock_in(&Zone::utc()), None);
    }

    #[test]
    fn a_moment_is_read_as_it_is_typed_by_the_clocks_of_the_zone() {
        let now: Moment = "2026-12-01T12:00:00Z".parse().unwrap();
        let utc = Zone::utc();
        assert_eq!(moment("10:05", now, &utc, false).as_deref(), Ok("2026-12-01T10:05:00Z"));
        assert_eq!(moment(" 10:05:30 ", now, &utc, false).as_deref(), Ok("2026-12-01T10:05:30Z"));
        assert_eq!(moment("2026-11-30 23:59", now, &utc, false).as_deref(), Ok("2026-11-30T23:59:00Z"));
        assert_eq!(moment("2026-11-30", now, &utc, false).as_deref(), Ok("2026-11-30T00:00:00Z"));
        for wrong in ["", "soon", "25:00", "10:61", "2026-13-01 10:00", "2026-02-30", "10", "10:05:30.5", "1:5"] {
            assert!(moment(wrong, now, &utc, false).is_err(), "{wrong}");
        }

        // An hour east of UTC the same words are an hour earlier there.
        let east = Zone::fixed(1);
        assert_eq!(moment("10:05", now, &east, false).as_deref(), Ok("2026-12-01T09:05:00Z"));
        assert_eq!(moment("2026-11-30 00:30", now, &east, false).as_deref(), Ok("2026-11-29T23:30:00Z"));
        // Today is the day it is there: at 23:30 UTC it is already tomorrow.
        let late: Moment = "2026-12-01T23:30:00Z".parse().unwrap();
        assert_eq!(moment("00:15", late, &east, false).as_deref(), Ok("2026-12-01T23:15:00Z"));
        assert_eq!(moment("00:15", late, &utc, false).as_deref(), Ok("2026-12-01T00:15:00Z"));
        // Written whole with its offset, a moment is taken as it says.
        assert_eq!(moment("2026-11-30T23:59:10Z", now, &east, false).as_deref(), Ok("2026-11-30T23:59:10Z"));
        assert_eq!(moment("2026-12-01T10:05:00+05:00", now, &east, false).as_deref(), Ok("2026-12-01T05:05:00Z"));
        assert_eq!(moment("2026-12-01T10:05:00.75-02:00", now, &east, true).as_deref(), Ok("2026-12-01T12:05:00Z"));
    }

    #[test]
    fn a_moment_where_the_clocks_change_is_the_wider_one_or_refused() {
        // Without the time zone database there is nothing to try.
        let Some(rome) = Zone::named("Europe/Rome") else { return };
        let now: Moment = "2026-12-01T12:00:00Z".parse().unwrap();
        // Summer: two hours east.
        assert_eq!(moment("2026-07-01 10:00", now, &rome, false).as_deref(), Ok("2026-07-01T08:00:00Z"));
        // 25 October 2026, 03:00 goes back to 02:00: 02:30 comes twice.
        // A start is the first time, an end the second.
        assert_eq!(moment("2026-10-25 02:30", now, &rome, false).as_deref(), Ok("2026-10-25T00:30:00Z"));
        assert_eq!(moment("2026-10-25 02:30", now, &rome, true).as_deref(), Ok("2026-10-25T01:30:00Z"));
        assert_eq!(moment("2026-10-25 03:00", now, &rome, false).as_deref(), Ok("2026-10-25T02:00:00Z"));
        // 29 March 2026, 02:00 goes forward to 03:00: 02:30 never comes.
        let refused = moment("2026-03-29 02:30", now, &rome, false).unwrap_err();
        assert_eq!(refused, "There was no 02:30 on 2026-03-29: the clocks went forward over it.");
        assert_eq!(moment("2026-03-29 03:00", now, &rome, true).as_deref(), Ok("2026-03-29T01:00:00Z"));
        assert_eq!(moment("2026-03-29 01:59:59", now, &rome, false).as_deref(), Ok("2026-03-29T00:59:59Z"));

        // The times of a line and of a range follow the same clocks.
        let line = LogLine::parse("2026-07-01T08:00:00.5Z summer");
        assert_eq!(line.clock_in(&rome).as_deref(), Some("10:00:00"));
        let range =
            Range::Between { from: Some("2026-10-25T00:30:00Z".into()), to: Some("2026-10-25T01:30:00Z".into()) };
        assert_eq!(range.label(&rome), "From 2026-10-25 02:30:00 to 02:30:00");
    }

    #[test]
    fn a_range_says_what_it_is_and_whether_it_ends() {
        let (utc, east) = (Zone::utc(), Zone::fixed(1));
        let labels: Vec<String> = Range::PRESETS.iter().map(|range| range.label(&utc)).collect();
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
        assert_eq!(between.label(&utc), "From 2026-12-01 10:00:00 to 10:05:00");
        assert_eq!(between.label(&east), "From 2026-12-01 11:00:00 to 11:05:00");
        assert!(between.is_closed() && between.until() == Some("2026-12-01T10:05:00"));
        let days = Range::Between { from: at("2026-11-30T23:00:00Z"), to: at("2026-12-01T01:00:00Z") };
        assert_eq!(days.label(&utc), "From 2026-11-30 23:00:00 to 2026-12-01 01:00:00");
        // An hour east both moments are in the same day.
        assert_eq!(days.label(&east), "From 2026-12-01 00:00:00 to 02:00:00");
        let open = Range::Between { from: at("2026-12-01T10:00:00Z"), to: None };
        assert_eq!(open.label(&east), "Since 2026-12-01 11:00:00");
        assert!(!open.is_closed() && !Range::Everything.is_closed());
        assert_eq!(
            Range::Between { from: None, to: at("2026-12-01T10:05:00Z") }.label(&utc),
            "Until 2026-12-01 10:05:00"
        );
        assert_eq!(LogOptions::default().range, Range::Tail(TAIL));
    }
}
