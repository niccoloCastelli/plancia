//! The logs of a tab of the dock: the lines read so far from one
//! container or from every container under a workload, what of them
//! shows, and how the view follows them.

use plancia_core::{LogLine, LogOptions, ObjKey};

/// The most lines kept; the oldest go when there are more.
pub const MAX_LINES: usize = 10_000;
/// How many of the oldest lines go at once.
const DROP: usize = 2_000;
/// The most containers read together.
pub const MAX_SOURCES: usize = 20;

/// A container whose log is read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Source {
    pub pod: ObjKey,
    pub container: String,
}

/// What arrives from the log streams.
#[derive(Debug, Clone)]
pub enum Item {
    /// A line of the source at this index.
    Line(u16, LogLine),
    /// The log of a source could not be read, or broke off.
    Failed(String),
    /// Every stream has ended: nothing is followed any more.
    Ended,
}

/// What the user does in the log view.
#[derive(Debug, Clone)]
pub enum Event {
    Scrolled(plancia_ui::log::Scrolled),
    Follow(bool),
    Previous(bool),
    Timestamps(bool),
    Wrap(bool),
    Search(String),
    Copy,
}

#[derive(Debug)]
pub struct Logs {
    pub sources: Vec<Source>,
    /// More containers than are read: how many were left out.
    pub left_out: usize,
    lines: Vec<(u16, LogLine)>,
    /// The lines that match the search, by index.
    shown: Vec<u32>,
    /// The length of the longest shown line, with its time and source.
    pub longest: usize,
    pub search: String,
    /// Keep the end of the log in view as lines arrive.
    pub follow: bool,
    pub previous: bool,
    pub timestamps: bool,
    pub wrap: bool,
    pub offset: f32,
    /// Counts restarts of the streams: lines of an earlier one are dropped.
    pub generation: u64,
    pub ended: bool,
    /// The first failure of each source that has one.
    pub failures: Vec<String>,
}

impl Logs {
    pub fn new(mut sources: Vec<Source>) -> Self {
        let left_out = sources.len().saturating_sub(MAX_SOURCES);
        sources.truncate(MAX_SOURCES);
        Self {
            sources,
            left_out,
            lines: Vec::new(),
            shown: Vec::new(),
            longest: 0,
            search: String::new(),
            follow: true,
            previous: false,
            timestamps: true,
            wrap: false,
            offset: 0.0,
            generation: 0,
            ended: false,
            failures: Vec::new(),
        }
    }

    /// What to ask the cluster for.
    pub fn options(&self) -> LogOptions {
        LogOptions { previous: self.previous, ..LogOptions::default() }
    }

    /// Start over: the streams are opened again.
    pub(crate) fn restart(&mut self) {
        self.generation += 1;
        self.lines.clear();
        self.shown.clear();
        self.longest = 0;
        self.ended = false;
        self.failures.clear();
        self.offset = 0.0;
    }

    fn matches(&self, line: &LogLine) -> bool {
        self.search.is_empty() || line.text.to_lowercase().contains(&self.search.to_lowercase())
    }

    /// The name a source goes by before its lines: the pod, and the
    /// container when the pods have several.
    pub fn label(&self, source: u16) -> Option<String> {
        if self.sources.len() < 2 {
            return None;
        }
        let source = self.sources.get(source as usize)?;
        let several = self.sources.iter().filter(|other| other.pod == source.pod).count() > 1;
        let pods = self.sources.iter().any(|other| other.pod != source.pod);
        Some(match (pods, several) {
            (true, true) => format!("{}/{}", source.pod.name, source.container),
            (true, false) => source.pod.name.clone(),
            (false, _) => source.container.clone(),
        })
    }

    fn width(&self, source: u16, line: &LogLine) -> usize {
        let label = self.label(source).map_or(0, |label| label.chars().count() + 1);
        line.text.chars().count() + label + if self.timestamps { 9 } else { 0 }
    }

    /// Take in what arrived. Items of an earlier generation are ignored
    /// by the caller.
    pub fn receive(&mut self, items: Vec<Item>) {
        for item in items {
            match item {
                Item::Line(source, line) => {
                    if self.matches(&line) {
                        self.shown.push(self.lines.len() as u32);
                        self.longest = self.longest.max(self.width(source, &line));
                    }
                    self.lines.push((source, line));
                }
                Item::Failed(error) => {
                    if !self.failures.contains(&error) {
                        self.failures.push(error);
                    }
                }
                Item::Ended => self.ended = true,
            }
        }
        if self.lines.len() > MAX_LINES {
            self.lines.drain(..DROP);
            self.refilter();
        }
    }

    fn refilter(&mut self) {
        self.shown = (0..self.lines.len() as u32).filter(|&at| self.matches(&self.lines[at as usize].1)).collect();
        self.longest = self
            .shown
            .iter()
            .map(|&at| &self.lines[at as usize])
            .map(|(source, line)| self.width(*source, line))
            .max()
            .unwrap_or(0);
    }

    /// How many lines show, and how many were read.
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn total(&self) -> usize {
        self.lines.len()
    }

    /// The shown line at a position: its source and the line.
    pub fn line(&self, position: usize) -> Option<&(u16, LogLine)> {
        self.shown.get(position).map(|&at| &self.lines[at as usize])
    }

    /// The shown lines as text, for copying.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for (source, line) in self.shown.iter().map(|&at| &self.lines[at as usize]) {
            if self.timestamps && !line.time.is_empty() {
                text.push_str(&line.time);
                text.push(' ');
            }
            if let Some(label) = self.label(*source) {
                text.push_str(&label);
                text.push(' ');
            }
            text.push_str(&line.text);
            text.push('\n');
        }
        text
    }

    /// Apply what the user did. Returns whether the view should be taken
    /// to the end of the log now.
    pub fn update(&mut self, event: Event) -> bool {
        match event {
            Event::Scrolled(scrolled) => {
                self.offset = scrolled.offset;
                // Leaving the end stops following; coming back resumes it.
                self.follow = scrolled.at_end;
                false
            }
            Event::Follow(follow) => {
                self.follow = follow;
                follow
            }
            Event::Previous(previous) => {
                self.previous = previous;
                self.restart();
                false
            }
            Event::Timestamps(timestamps) => {
                self.timestamps = timestamps;
                self.refilter();
                false
            }
            Event::Wrap(wrap) => {
                self.wrap = wrap;
                self.follow
            }
            Event::Search(search) => {
                self.search = search;
                self.refilter();
                self.follow
            }
            Event::Copy => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> LogLine {
        LogLine { time: "2026-12-01T10:00:00.000Z".into(), text: text.into() }
    }

    fn source(pod: &str, container: &str) -> Source {
        Source { pod: ObjKey::new(Some("shop"), pod), container: container.into() }
    }

    #[test]
    fn lines_are_kept_searched_and_capped() {
        let mut logs = Logs::new(vec![source("web-a", "main")]);
        logs.receive(vec![Item::Line(0, line("GET /health 200")), Item::Line(0, line("GET /cart 500"))]);
        assert_eq!((logs.len(), logs.total()), (2, 2));
        assert_eq!(logs.label(0), None, "one container needs no name before its lines");
        logs.update(Event::Search("500".into()));
        assert_eq!((logs.len(), logs.line(0).unwrap().1.text.as_str()), (1, "GET /cart 500"));
        // Lines that arrive are searched too.
        logs.receive(vec![Item::Line(0, line("POST /pay 500")), Item::Line(0, line("ok"))]);
        assert_eq!(logs.len(), 2);
        assert_eq!(logs.text(), "2026-12-01T10:00:00.000Z GET /cart 500\n2026-12-01T10:00:00.000Z POST /pay 500\n");
        logs.update(Event::Timestamps(false));
        assert!(logs.text().starts_with("GET /cart 500\n"));
        logs.update(Event::Search(String::new()));

        // The oldest lines go once there are too many.
        logs.receive((0..MAX_LINES).map(|n| Item::Line(0, line(&format!("line {n}")))).collect());
        assert!(logs.total() <= MAX_LINES && logs.total() > MAX_LINES - DROP);
        assert_eq!(logs.line(logs.len() - 1).unwrap().1.text, format!("line {}", MAX_LINES - 1));

        // The previous run is another log: it starts empty, as a new generation.
        let before = logs.generation;
        logs.update(Event::Previous(true));
        assert_eq!((logs.total(), logs.generation, logs.options().previous), (0, before + 1, true));
        logs.receive(vec![Item::Failed("no previous container".into()), Item::Ended]);
        assert!(logs.ended && logs.failures == ["no previous container"]);
    }

    #[test]
    fn following_stops_when_the_end_leaves_the_view() {
        let mut logs = Logs::new(vec![source("web-a", "main"), source("web-a", "proxy"), source("web-b", "main")]);
        assert!(logs.follow);
        let scrolled = |offset, at_end| Event::Scrolled(plancia_ui::log::Scrolled { offset, viewport: 300.0, at_end });
        logs.update(scrolled(120.0, false));
        assert!(!logs.follow && logs.offset == 120.0);
        logs.update(scrolled(900.0, true));
        assert!(logs.follow);
        assert!(logs.update(Event::Follow(true)), "asking to follow goes to the end");
        // With several containers each line says where it is from.
        assert_eq!(logs.label(1).as_deref(), Some("web-a/proxy"));
        assert_eq!(logs.label(2).as_deref(), Some("web-b"));
        let many: Vec<Source> = (0..MAX_SOURCES + 3).map(|n| source(&format!("p{n}"), "main")).collect();
        let logs = Logs::new(many);
        assert_eq!((logs.sources.len(), logs.left_out), (MAX_SOURCES, 3));
    }
}
