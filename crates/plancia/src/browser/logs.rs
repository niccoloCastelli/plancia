//! The logs of a tab of the dock: the lines read so far from one
//! container or from every container under a workload, what of them
//! shows, and how the view follows them.

use plancia_core::{LogLine, LogOptions, ObjKey};

/// The most lines kept; the oldest go when there are more.
pub const MAX_LINES: usize = 10_000;
/// How many of the oldest lines go at once.
const DROP: usize = 2_000;
/// How often a view scrolls while the pointer is held at an edge with the
/// button down, in milliseconds, and by how many pixels for each step of
/// speed: from 200 to 1,600 pixels a second.
pub const AUTO_SCROLL_EVERY: u64 = 30;
pub const AUTO_SCROLL_STEP: f32 = 6.0;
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
    /// The pointer chose a place in the text: the selection starts
    /// there, reaches there, or takes the word or the line there.
    Pick(plancia_ui::log::Pick),
    /// The button was released after a press in the text.
    Release,
    /// With the button down the pointer came to an edge of the view,
    /// went further past it or came back: scroll this fast, sideways and
    /// down, in steps.
    Edge((i8, i8)),
    /// The timer of a view that scrolls by itself fired.
    AutoScroll,
    /// Select every line that shows.
    SelectAll,
    /// Copy the selected text.
    CopySelection,
}

/// A place in the text: a line, by its index among the lines read, and a
/// byte of the line as it shows (`plancia_ui::log::Line::whole`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mark {
    pub line: u32,
    pub offset: usize,
}

/// The selected text: from where it started to where it reaches, which
/// may be before. It names lines by what was read, not by where they
/// show, so lines that arrive leave it where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Mark,
    pub cursor: Mark,
}

impl Selection {
    /// The first and the last place, in reading order.
    pub fn ends(&self) -> (Mark, Mark) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }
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
    /// The text selected with the pointer, if any.
    pub selection: Option<Selection>,
    /// The button is down after a press in the text: the view stays
    /// where it is, and a move of the pointer extends the selection.
    pub dragging: bool,
    /// How far the view is scrolled sideways.
    pub sideways: f32,
    /// How fast the view scrolls by itself, sideways and down, while the
    /// pointer is held at an edge with the button down.
    pub scrolling: (i8, i8),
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
            selection: None,
            dragging: false,
            sideways: 0.0,
            scrolling: (0, 0),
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
        self.unselect();
    }

    fn unselect(&mut self) {
        self.selection = None;
        self.dragging = false;
        self.scrolling = (0, 0);
    }

    /// Where the selection reaches now, as a shown line and a byte of it.
    pub fn reach(&self) -> Option<(usize, usize)> {
        let cursor = self.selection?.cursor;
        let position = self.shown.binary_search(&cursor.line).ok()?;
        Some((position, cursor.offset))
    }

    /// How far the view should scroll now by itself, sideways and down,
    /// in pixels: nothing unless the button is down at an edge.
    pub fn auto_scroll(&self) -> Option<(f32, f32)> {
        let (across, down) = self.scrolling;
        (self.dragging && self.scrolling != (0, 0))
            .then(|| (f32::from(across) * AUTO_SCROLL_STEP, f32::from(down) * AUTO_SCROLL_STEP))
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
            // The selection moves up with its lines; what of it was in
            // the lines that went is gone.
            let shift = |mark: Mark| match mark.line.checked_sub(DROP as u32) {
                Some(line) => Mark { line, ..mark },
                None => Mark { line: 0, offset: 0 },
            };
            self.selection = self.selection.and_then(|selection| {
                let (_, last) = selection.ends();
                (last.line >= DROP as u32)
                    .then(|| Selection { anchor: shift(selection.anchor), cursor: shift(selection.cursor) })
            });
            if self.selection.is_none() {
                self.dragging = false;
                self.scrolling = (0, 0);
            }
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

    /// The shown line at a position as the view draws it: its time of
    /// day when times show, its source when several are read, its text.
    pub fn shown(&self, position: usize) -> Option<plancia_ui::log::Line<'_>> {
        let (source, line) = self.line(position)?;
        Some(plancia_ui::log::Line {
            clock: self.timestamps.then(|| line.clock()).filter(|clock| !clock.is_empty()),
            source: self.label(*source).map(std::borrow::Cow::Owned),
            text: &line.text,
        })
    }

    /// The selected bytes of the shown line at a position, if any.
    pub fn selected_in(&self, position: usize) -> Option<std::ops::Range<usize>> {
        let (first, last) = self.selection?.ends();
        let at = *self.shown.get(position)?;
        if at < first.line || at > last.line || first == last {
            return None;
        }
        let start = if at == first.line { first.offset } else { 0 };
        let end = if at == last.line { last.offset } else { usize::MAX };
        // A line selected from its start to beyond its end is whole;
        // an empty one between two others still counts as selected.
        Some(start..end)
    }

    /// The selected text as it shows: whole lines between the first and
    /// the last, which are cut where the selection starts and ends.
    pub fn selected_text(&self) -> Option<String> {
        let (first, last) = self.selection.filter(|selection| selection.anchor != selection.cursor)?.ends();
        let from = self.shown.partition_point(|&at| at < first.line);
        let mut text = String::new();
        for position in from..self.shown.len() {
            let at = self.shown[position];
            if at > last.line {
                break;
            }
            let whole = self.shown(position)?.whole();
            let start = if at == first.line { plancia_ui::log::floor_boundary(&whole, first.offset) } else { 0 };
            let end = if at == last.line { plancia_ui::log::floor_boundary(&whole, last.offset) } else { whole.len() };
            if position > from {
                text.push('\n');
            }
            text.push_str(&whole[start.min(end)..end]);
        }
        Some(text)
    }

    /// What a pick of the pointer does to the selection.
    fn pick(&mut self, pick: plancia_ui::log::Pick) {
        use plancia_ui::log::PickKind;
        let Some(&line) = self.shown.get(pick.line) else { return };
        let whole = self.shown(pick.line).map(|shown| shown.whole()).unwrap_or_default();
        let mark = Mark { line, offset: plancia_ui::log::floor_boundary(&whole, pick.offset) };
        match pick.kind {
            PickKind::Press => {
                self.selection = Some(Selection { anchor: mark, cursor: mark });
                self.dragging = true;
            }
            // Shift and a press, or a move while the button is down,
            // reach from where the selection began.
            PickKind::Extend => {
                if let Some(selection) = &mut self.selection {
                    selection.cursor = mark;
                }
            }
            PickKind::Word => {
                let word = plancia_ui::log::word_at(&whole, mark.offset);
                self.selection = Some(Selection {
                    anchor: Mark { line, offset: word.start },
                    cursor: Mark { line, offset: word.end },
                });
                self.dragging = false;
            }
            PickKind::Line => {
                self.selection =
                    Some(Selection { anchor: Mark { line, offset: 0 }, cursor: Mark { line, offset: whole.len() } });
                self.dragging = false;
            }
        }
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
                self.sideways = scrolled.sideways;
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
            // The offsets of a selection count the line as it shows: it
            // does not outlive a change of what shows.
            Event::Timestamps(timestamps) => {
                self.timestamps = timestamps;
                self.refilter();
                self.unselect();
                false
            }
            Event::Wrap(wrap) => {
                self.wrap = wrap;
                self.follow
            }
            Event::Search(search) => {
                self.search = search;
                self.refilter();
                self.unselect();
                self.follow
            }
            Event::Copy | Event::CopySelection => false,
            Event::Pick(pick) => {
                self.pick(pick);
                false
            }
            Event::Edge(speed) => {
                self.scrolling = if self.dragging { speed } else { (0, 0) };
                false
            }
            // The dock scrolls the view; nothing changes here.
            Event::AutoScroll => false,
            Event::Release => {
                self.dragging = false;
                self.scrolling = (0, 0);
                // A press that went nowhere selects nothing.
                if self.selection.is_some_and(|selection| selection.anchor == selection.cursor) {
                    self.selection = None;
                }
                false
            }
            Event::SelectAll => {
                self.dragging = false;
                self.selection = match (self.shown.first(), self.shown.last()) {
                    (Some(&first), Some(&last)) => Some(Selection {
                        anchor: Mark { line: first, offset: 0 },
                        cursor: Mark { line: last, offset: usize::MAX },
                    }),
                    _ => None,
                };
                false
            }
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

    fn pick(line: usize, offset: usize, kind: plancia_ui::log::PickKind) -> Event {
        Event::Pick(plancia_ui::log::Pick { line, offset, kind })
    }

    #[test]
    fn text_is_selected_across_lines_and_copied_as_it_shows() {
        use plancia_ui::log::PickKind::{Extend, Line, Press, Word};
        let mut logs = Logs::new(vec![source("web-a", "main")]);
        logs.update(Event::Timestamps(false));
        logs.receive(
            ["GET /health 200", "GET /cart 500", "", "POST /pay 502 caf\u{e9}"].map(|t| Item::Line(0, line(t))).into(),
        );
        assert_eq!(logs.selected_text(), None);

        // A press, a drag over three lines, a release: from the middle of
        // the first to the middle of the last, whole lines between, an
        // empty one included.
        logs.update(pick(0, 4, Press));
        assert!(logs.dragging);
        logs.update(pick(1, 3, Extend));
        logs.update(pick(3, 9, Extend));
        logs.update(Event::Release);
        assert!(!logs.dragging);
        assert_eq!(logs.selected_text().as_deref(), Some("/health 200\nGET /cart 500\n\nPOST /pay"));
        assert_eq!(logs.selected_in(0), Some(4..usize::MAX));
        assert_eq!(logs.selected_in(1), Some(0..usize::MAX));
        assert_eq!(logs.selected_in(3), Some(0..9));
        // Dragging upwards selects the same text.
        logs.update(pick(3, 9, Press));
        logs.update(pick(0, 4, Extend));
        logs.update(Event::Release);
        assert_eq!(logs.selected_text().as_deref(), Some("/health 200\nGET /cart 500\n\nPOST /pay"));
        // Shift and a press reach from where the selection began.
        logs.update(pick(3, 13, Extend));
        assert_eq!(logs.selected_text().as_deref(), Some(" 502"));
        // A press that goes nowhere selects nothing.
        logs.update(pick(1, 2, Press));
        logs.update(Event::Release);
        assert_eq!((logs.selection, logs.selected_text()), (None, None));
        // Without a selection Shift and a press, or a stray move, do nothing.
        logs.update(pick(1, 2, Extend));
        assert_eq!(logs.selection, None);

        // A double click takes the word, a triple click the line; an
        // offset inside a character goes back to its start.
        logs.update(pick(1, 6, Word));
        assert_eq!(logs.selected_text().as_deref(), Some("/cart"));
        logs.update(pick(3, 18, Word));
        assert_eq!(logs.selected_text().as_deref(), Some("caf\u{e9}"));
        logs.update(pick(1, 6, Line));
        assert_eq!(logs.selected_text().as_deref(), Some("GET /cart 500"));
        logs.update(Event::SelectAll);
        assert_eq!(logs.selected_text().as_deref(), Some("GET /health 200\nGET /cart 500\n\nPOST /pay 502 caf\u{e9}"));

        // With times and several sources the selection is of the line as
        // it shows: time of day, source, text.
        let mut logs = Logs::new(vec![source("web-a", "main"), source("web-b", "main")]);
        logs.receive(vec![Item::Line(0, line("one")), Item::Line(1, line("two"))]);
        logs.update(pick(0, 9, Press));
        logs.update(pick(1, 14, Extend));
        assert_eq!(logs.selected_text().as_deref(), Some("web-a one\n10:00:00 web-b"));
        // What shows changed: the offsets mean nothing any more.
        logs.update(Event::Timestamps(false));
        assert_eq!(logs.selection, None);
        logs.update(Event::SelectAll);
        logs.update(Event::Search("two".into()));
        assert_eq!(logs.selection, None);
    }

    #[test]
    fn a_selection_stays_on_its_lines_while_others_arrive_and_go() {
        use plancia_ui::log::PickKind::{Extend, Press};
        let mut logs = Logs::new(vec![source("web-a", "main")]);
        logs.update(Event::Timestamps(false));
        logs.receive((0..3000).map(|n| Item::Line(0, line(&format!("line {n}")))).collect());
        logs.update(pick(2500, 5, Press));
        logs.update(pick(2501, 4, Extend));
        logs.update(Event::Release);
        assert_eq!(logs.selected_text().as_deref(), Some("2500\nline"));
        // Lines arrive: the selection is the same text on the same lines.
        logs.receive((3000..9000).map(|n| Item::Line(0, line(&format!("line {n}")))).collect());
        assert_eq!(logs.selected_text().as_deref(), Some("2500\nline"));
        assert_eq!(logs.selected_in(2500), Some(5..usize::MAX));
        // The oldest lines go: the selection moves up with its own.
        logs.receive((9000..10_001).map(|n| Item::Line(0, line(&format!("line {n}")))).collect());
        assert_eq!(logs.total(), 10_001 - DROP);
        assert_eq!(logs.line(500).unwrap().1.text, "line 2500");
        assert_eq!(logs.selected_text().as_deref(), Some("2500\nline"));
        assert_eq!((logs.selected_in(500), logs.selected_in(2500)), (Some(5..usize::MAX), None));
        // A search that is on keeps it too, as long as it stays the same.
        // Once its lines are among those that go, it goes with them.
        logs.receive((0..DROP + 100).map(|n| Item::Line(0, line(&format!("more {n}")))).collect());
        assert_eq!((logs.selection, logs.selected_text()), (None, None));
        // One that reaches back into the lines that go keeps what is left.
        logs.update(pick(1990, 0, Press));
        logs.update(pick(2001, 4, Extend));
        logs.update(Event::Release);
        let kept = logs.line(2001).unwrap().1.text.clone();
        logs.receive((0..DROP).map(|n| Item::Line(0, line(&format!("again {n}")))).collect());
        let text = logs.selected_text().unwrap();
        assert!(text.starts_with(&logs.line(0).unwrap().1.text) && text.ends_with(&kept[..4]), "{text}");
        assert_eq!(text.lines().count(), 2);
    }

    #[test]
    fn following_stops_when_the_end_leaves_the_view() {
        let mut logs = Logs::new(vec![source("web-a", "main"), source("web-a", "proxy"), source("web-b", "main")]);
        assert!(logs.follow);
        let scrolled = |offset, at_end| {
            Event::Scrolled(plancia_ui::log::Scrolled { offset, sideways: 0.0, viewport: 300.0, at_end })
        };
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
