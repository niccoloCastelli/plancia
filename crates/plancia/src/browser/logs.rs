//! The logs of a tab of the dock: the lines read so far from one
//! container or from every container under a workload, what of them
//! shows, and how the view follows them.
//!
//! What shows is decided by the search (plain text or an expression),
//! by the range of time the log is read for, and, when the lines are
//! read as JSON, by the values of their fields. How a line shows is its
//! text, or its fields written out, with the highlights over it.

use std::borrow::Cow;
use std::collections::BTreeSet;

use plancia_core::logs::{export, json};
use plancia_core::{FieldFilter, Highlight, LogLine, LogOptions, LogRange, Marker, ObjKey, Pattern, SavedSearch};
use plancia_ui::ColorToken as T;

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
/// The most highlights kept.
pub const MAX_HIGHLIGHTS: usize = 20;

/// What the column beside the lines holds, when it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    /// The range of time the log is read for.
    Range,
    /// The fields of the JSON lines, and the filters on their values.
    Fields,
    /// The rules that colour lines and texts.
    Highlights,
    /// The searches kept under a name.
    Searches,
}

impl Panel {
    pub fn title(self) -> &'static str {
        match self {
            Panel::Range => "Range",
            Panel::Fields => "Fields",
            Panel::Highlights => "Highlights",
            Panel::Searches => "Saved searches",
        }
    }
}

/// A change to the highlights, which are the app's: every log has the
/// same ones.
#[derive(Debug, Clone, PartialEq)]
pub enum HighlightEdit {
    /// A new rule at the end, of the next colour.
    Add,
    Remove(usize),
    Pattern(usize, String),
    /// The next colour for this rule.
    Colour(usize),
    /// Whether the rule colours the whole line.
    Line(usize, bool),
}

impl HighlightEdit {
    /// Change the rules. Returns `false` if nothing changed.
    pub fn apply(self, rules: &mut Vec<Highlight>) -> bool {
        match self {
            HighlightEdit::Add => {
                if rules.len() >= MAX_HIGHLIGHTS {
                    return false;
                }
                // The colour after the last rule's, so two rules in a
                // row are told apart.
                let colour = rules.last().map(|rule| rule.colour.next()).unwrap_or_default();
                rules.push(Highlight { colour, ..Highlight::default() });
                true
            }
            HighlightEdit::Remove(at) => {
                if at >= rules.len() {
                    return false;
                }
                rules.remove(at);
                true
            }
            HighlightEdit::Pattern(at, pattern) => match rules.get_mut(at) {
                Some(rule) if rule.pattern != pattern => {
                    rule.pattern = pattern;
                    true
                }
                _ => false,
            },
            HighlightEdit::Colour(at) => match rules.get_mut(at) {
                Some(rule) => {
                    rule.colour = rule.colour.next();
                    true
                }
                None => false,
            },
            HighlightEdit::Line(at, line) => match rules.get_mut(at) {
                Some(rule) if rule.line != line => {
                    rule.line = line;
                    true
                }
                _ => false,
            },
        }
    }
}

/// The soft colour a highlight puts under what it finds.
pub fn ground(colour: plancia_core::Colour) -> T {
    use plancia_core::Colour;
    match colour {
        Colour::Yellow => T::WarningSoft,
        Colour::Red => T::DangerSoft,
        Colour::Green => T::SuccessSoft,
        Colour::Blue => T::InfoSoft,
        Colour::Ember => T::AccentSoft,
        Colour::Grey => T::NeutralSoft,
    }
}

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
    /// Open this column beside the lines, or close it if it is open.
    Panel(Panel),
    ClosePanel,
    /// Read the log for this range.
    Range(LogRange),
    /// What is typed as the start and the end of a range.
    RangeFrom(String),
    RangeTo(String),
    /// Read the log between the two moments typed.
    RangeApply,
    /// Read the lines that are JSON objects as fields, or not.
    Json(bool),
    /// Show or hide a field in the lines.
    FieldShown(String, bool),
    /// Open or close the values of a field in the column.
    FieldOpen(String),
    /// Put a filter on a value of a field, or take it off.
    Filter(FieldFilter),
    ClearFilters,
    /// What is typed as the name of the search to save.
    SearchName(String),
    /// Keep the search and the filters under the name typed.
    SaveSearch,
    /// Search as a saved search does.
    ApplySearch(SavedSearch),
    /// Forget the saved search of this name.
    RemoveSearch(String),
    /// Change the highlights.
    Highlight(HighlightEdit),
    /// Write the lines that show to a file.
    Export,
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
    /// The search, ready to be looked for; none while nothing is typed
    /// or what is typed cannot be used.
    pattern: Option<Pattern>,
    /// Why the search cannot be used, when it cannot.
    pub search_error: Option<String>,
    /// The time zone the times of the lines show in and the moments of
    /// a range are typed in: this computer's.
    pub zone: plancia_core::logs::Zone,
    /// The part of the log that is read.
    pub range: LogRange,
    /// The start and the end of a range as they are typed, and what is
    /// wrong with them.
    pub range_from: String,
    pub range_to: String,
    pub range_error: Option<String>,
    /// Lines that are JSON objects show as their fields.
    pub json: bool,
    /// The fields left out of the lines.
    pub hidden: BTreeSet<String>,
    /// The values lines must have in their fields to show.
    pub filters: Vec<FieldFilter>,
    /// The fields of the lines read, counted while `json` is on.
    pub fields: json::Fields,
    /// The fields whose values are listed in the column.
    pub opened: BTreeSet<String>,
    /// The column beside the lines, when one is open.
    pub panel: Option<Panel>,
    /// The name typed for the search to save.
    pub search_name: String,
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
            pattern: None,
            search_error: None,
            // Tests read the times as the fake server writes them.
            zone: if cfg!(test) { plancia_core::logs::Zone::utc() } else { plancia_core::logs::Zone::local() },
            range: LogRange::default(),
            range_from: String::new(),
            range_to: String::new(),
            range_error: None,
            json: false,
            hidden: BTreeSet::new(),
            filters: Vec::new(),
            fields: json::Fields::default(),
            opened: BTreeSet::new(),
            panel: None,
            search_name: String::new(),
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
        LogOptions { previous: self.previous, range: self.range.clone(), ..LogOptions::default() }
    }

    /// Start over: the streams are opened again.
    pub(crate) fn restart(&mut self) {
        self.generation += 1;
        self.lines.clear();
        self.shown.clear();
        self.longest = 0;
        self.fields = json::Fields::default();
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

    /// Whether a line shows: the search finds something in its text
    /// and, while lines are read as JSON, its fields pass the filters.
    fn admits(&self, line: &LogLine, fields: Option<&[(String, String)]>) -> bool {
        self.pattern.as_ref().is_none_or(|pattern| pattern.is_match(&line.text))
            && (!self.json || json::passes(fields, &self.filters))
    }

    /// The field filters that are in force: none while the lines are
    /// not read as JSON.
    pub fn active_filters(&self) -> &[FieldFilter] {
        if self.json { &self.filters } else { &[] }
    }

    /// Take a line that was read into what shows and, with `count`,
    /// into the count of the fields. A line the search leaves out is
    /// not read as JSON unless it is to be counted.
    fn admit(&mut self, at: usize, count: bool) {
        let (source, line) = &self.lines[at];
        let found = self.pattern.as_ref().is_none_or(|pattern| pattern.is_match(&line.text));
        let fields = if self.json && (found || count) { json::fields(&line.text) } else { None };
        if count && let Some(fields) = &fields {
            self.fields.add(fields);
        }
        if !found || !self.admits(line, fields.as_deref()) {
            return;
        }
        let text = match &fields {
            Some(fields) => json::pretty(fields, &self.hidden).text.chars().count(),
            None => line.text.chars().count(),
        };
        let width = self.width(*source, text);
        self.shown.push(at as u32);
        self.longest = self.longest.max(width);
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

    /// How many characters a line of `text` characters takes with its
    /// time and its source.
    fn width(&self, source: u16, text: usize) -> usize {
        let label = self.label(source).map_or(0, |label| label.chars().count() + 1);
        text + label + if self.timestamps { 9 } else { 0 }
    }

    /// Take in what arrived. Items of an earlier generation are ignored
    /// by the caller.
    pub fn receive(&mut self, items: Vec<Item>) {
        for item in items {
            match item {
                Item::Line(source, line) => {
                    self.lines.push((source, line));
                    self.admit(self.lines.len() - 1, true);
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
            self.refilter(true);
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

    /// Work out again what shows. With `count` the fields are counted
    /// again too: the lines read changed, or how they are read did.
    fn refilter(&mut self, count: bool) {
        self.shown.clear();
        self.longest = 0;
        if count {
            self.fields = json::Fields::default();
        }
        for at in 0..self.lines.len() {
            self.admit(at, count);
        }
    }

    /// The text of a line as it shows: its fields written out when it
    /// is a JSON object and lines are read so, else what was written.
    fn written<'a>(&self, line: &'a LogLine) -> (Cow<'a, str>, Option<json::Pretty>) {
        match self.json.then(|| json::fields(&line.text)).flatten() {
            Some(fields) => {
                let pretty = json::pretty(&fields, &self.hidden);
                (Cow::Owned(pretty.text.clone()), Some(pretty))
            }
            None => (Cow::Borrowed(&line.text), None),
        }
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
    /// day when times show, its source when several are read, its text,
    /// with the level and the names of the fields of a JSON line in
    /// their colours and what `marker` highlights on its ground.
    pub fn shown(&self, position: usize, marker: &Marker) -> Option<plancia_ui::log::Line<'_>> {
        use plancia_ui::log::Mark;
        let (source, line) = self.line(position)?;
        let (text, pretty) = self.written(line);
        let mut marks = Vec::new();
        let mut ground = None;
        if !marker.is_empty() {
            // A highlight comes before the colours of the fields, so
            // its ground is the one that shows.
            let found = marker.marks(&text);
            ground = found.line.map(self::ground);
            marks.extend(found.texts.into_iter().map(|(range, colour)| Mark {
                range,
                color: None,
                ground: Some(self::ground(colour)),
            }));
        }
        if let Some(pretty) = pretty {
            if let Some((range, severity)) = pretty.level {
                let color = match severity {
                    json::Severity::Error => Some(T::DangerText),
                    json::Severity::Warning => Some(T::Warning),
                    json::Severity::Info => None,
                    json::Severity::Debug => Some(T::TextMuted),
                };
                marks.push(Mark { range, color, ground: None });
            }
            marks.extend(pretty.keys.into_iter().map(|range| Mark { range, color: Some(T::SyntaxKey), ground: None }));
        }
        Some(plancia_ui::log::Line {
            clock: self.timestamps.then(|| line.clock_in(&self.zone)).flatten().map(Cow::Owned),
            source: self.label(*source).map(Cow::Owned),
            text,
            marks,
            ground,
        })
    }

    /// The shown line at a position as it reads: time, source and text.
    fn whole(&self, position: usize) -> Option<String> {
        self.shown(position, &Marker::default()).map(|shown| shown.whole())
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
            let whole = self.whole(position)?;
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
        let whole = self.whole(pick.line).unwrap_or_default();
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

    /// Write the lines that show to `out`: each with its whole
    /// timestamp, where it comes from and its text as the container
    /// wrote it. Returns how many were written.
    pub fn export(&self, out: &mut impl std::io::Write, format: export::Format) -> std::io::Result<usize> {
        let labels: Vec<Option<String>> = (0..self.sources.len()).map(|source| self.label(source as u16)).collect();
        let rows = self.shown.iter().filter_map(|&at| {
            let (source, line) = &self.lines[at as usize];
            let from = self.sources.get(*source as usize)?;
            Some(export::Row {
                time: &line.time,
                namespace: from.pod.namespace.as_deref(),
                pod: &from.pod.name,
                container: &from.container,
                label: labels.get(*source as usize).and_then(|label| label.as_deref()),
                text: &line.text,
            })
        });
        export::write(out, format, rows)
    }

    /// The search and the filters as a search to keep, under the name
    /// typed or, without one, under what the search looks for.
    pub fn search_to_save(&self) -> Option<SavedSearch> {
        let search =
            SavedSearch { name: String::new(), text: self.search.clone(), filters: self.active_filters().to_vec() };
        if search.text.is_empty() && search.filters.is_empty() {
            return None;
        }
        let name = match self.search_name.trim() {
            "" => search.summary(),
            name => name.to_string(),
        };
        Some(SavedSearch { name, ..search })
    }

    /// Take what is typed in the search field as the search.
    fn set_search(&mut self, search: String) {
        (self.pattern, self.search_error) = match Pattern::parse(&search) {
            Ok(pattern) => (pattern, None),
            Err(error) => (None, Some(error)),
        };
        self.search = search;
    }

    /// Read the log again for a range. A range that goes on is followed
    /// from its end, as a log is when it opens; one with an end starts
    /// at its first line.
    fn set_range(&mut self, range: LogRange) {
        self.follow = !range.is_closed();
        self.range = range;
        self.restart();
    }

    /// Read the log between the two moments typed, if they can be read.
    /// They are read by the clocks of the log's time zone, a time alone
    /// as one of the day it is at `now`.
    fn apply_range(&mut self, now: plancia_core::logs::Moment) -> bool {
        let read = |typed: &str, end: bool| match typed.trim() {
            "" => Ok(None),
            typed => plancia_core::logs::moment(typed, now, &self.zone, end).map(Some),
        };
        let range = match (read(&self.range_from, false), read(&self.range_to, true)) {
            (Ok(None), Ok(None)) => Err("Give a start, an end, or both.".to_string()),
            (Ok(Some(from)), Ok(Some(to))) if from > to => Err("The end is before the start.".to_string()),
            (Ok(from), Ok(to)) => Ok(LogRange::Between { from, to }),
            (Err(error), _) | (_, Err(error)) => Err(error),
        };
        match range {
            Ok(range) => {
                self.range_error = None;
                self.set_range(range);
                true
            }
            Err(error) => {
                self.range_error = Some(error);
                false
            }
        }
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
                self.refilter(false);
                self.unselect();
                false
            }
            Event::Wrap(wrap) => {
                self.wrap = wrap;
                self.follow
            }
            Event::Search(search) => {
                self.set_search(search);
                self.refilter(false);
                self.unselect();
                self.follow
            }
            Event::Panel(panel) => {
                self.panel = if self.panel == Some(panel) { None } else { Some(panel) };
                // The fields are those of lines read as JSON.
                if self.panel == Some(Panel::Fields) && !self.json {
                    return self.update(Event::Json(true));
                }
                false
            }
            Event::ClosePanel => {
                self.panel = None;
                false
            }
            Event::Range(range) => {
                self.range_error = None;
                if self.range == range {
                    return false;
                }
                self.set_range(range);
                self.follow
            }
            Event::RangeFrom(typed) => {
                self.range_from = typed;
                self.range_error = None;
                false
            }
            Event::RangeTo(typed) => {
                self.range_to = typed;
                self.range_error = None;
                false
            }
            Event::RangeApply => self.apply_range(plancia_core::logs::now()) && self.follow,
            // What shows changes with how lines are read: a selection
            // does not outlive it.
            Event::Json(json) => {
                self.json = json;
                self.refilter(true);
                self.unselect();
                self.follow
            }
            Event::FieldShown(field, shown) => {
                if shown {
                    self.hidden.remove(&field);
                } else {
                    self.hidden.insert(field);
                }
                self.refilter(false);
                self.unselect();
                false
            }
            Event::FieldOpen(field) => {
                if !self.opened.remove(&field) {
                    self.opened.insert(field);
                }
                false
            }
            Event::Filter(filter) => {
                match self.filters.iter().position(|other| *other == filter) {
                    Some(at) => {
                        self.filters.remove(at);
                    }
                    None => self.filters.push(filter),
                }
                // A filter is one on lines read as JSON.
                let counted = self.json;
                self.json = true;
                self.refilter(!counted);
                self.unselect();
                self.follow
            }
            Event::ClearFilters => {
                self.filters.clear();
                self.refilter(false);
                self.unselect();
                self.follow
            }
            Event::SearchName(name) => {
                self.search_name = name;
                false
            }
            Event::ApplySearch(saved) => {
                self.set_search(saved.text);
                // A search with filters is one of lines read as JSON.
                let counted = self.json;
                self.json |= !saved.filters.is_empty();
                self.filters = saved.filters;
                self.refilter(self.json != counted);
                self.unselect();
                self.follow
            }
            // These are the dock's and the app's to do.
            Event::SaveSearch | Event::RemoveSearch(_) | Event::Highlight(_) | Event::Export => false,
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

    const JSON_LINES: [&str; 5] = [
        r#"{"ts":"2026-12-01T10:00:00Z","level":"info","msg":"listening","port":8080}"#,
        r#"{"level":"warn","msg":"slow request","path":"/cart","took":1.5}"#,
        "plain text, not JSON",
        r#"{"level":"error","msg":"request failed","path":"/pay","http":{"status":502}}"#,
        r#"{"level":"info","msg":"request done","path":"/cart","http":{"status":200}}"#,
    ];

    fn json_log() -> Logs {
        let mut logs = Logs::new(vec![source("web-a", "main")]);
        logs.update(Event::Timestamps(false));
        logs.receive(JSON_LINES.map(|text| Item::Line(0, line(text))).into());
        logs
    }

    fn texts(logs: &Logs) -> Vec<String> {
        (0..logs.len()).map(|at| logs.shown(at, &Marker::default()).unwrap().text.into_owned()).collect()
    }

    fn filter(field: &str, value: &str) -> FieldFilter {
        FieldFilter { field: field.into(), value: value.into() }
    }

    #[test]
    fn the_search_is_plain_text_or_an_expression() {
        let mut logs = json_log();
        // Plain text, whatever its case.
        logs.update(Event::Search("REQUEST".into()));
        assert_eq!(logs.len(), 3);
        // An expression between slashes.
        logs.update(Event::Search("/\"status\":5\\d\\d/".into()));
        assert_eq!((logs.len(), logs.search_error.clone()), (1, None));
        assert!(logs.line(0).unwrap().1.text.contains("request failed"));
        // One that cannot be used says why and hides nothing.
        logs.update(Event::Search("/(/".into()));
        assert_eq!(logs.len(), 5);
        assert!(logs.search_error.as_deref().is_some_and(|error| error.starts_with("The expression cannot be used")));
        // Lines that arrive are searched with it once it is right again.
        logs.update(Event::Search("/^plain/".into()));
        assert_eq!((logs.len(), logs.search_error.clone()), (1, None));
        logs.receive(vec![Item::Line(0, line("plain again")), Item::Line(0, line("not plain"))]);
        assert_eq!(logs.len(), 2);
    }

    #[test]
    fn a_range_is_chosen_or_typed_and_reads_the_log_again() {
        let mut logs = json_log();
        assert_eq!(logs.options().range, LogRange::Tail(500));
        // A ready-made range: the log starts over, as another generation.
        logs.update(Event::Range(LogRange::Last(900)));
        assert_eq!((logs.total(), logs.generation, logs.options().range), (0, 1, LogRange::Last(900)));
        // The same again reads nothing again.
        logs.update(Event::Range(LogRange::Last(900)));
        assert_eq!(logs.generation, 1);

        let noon: plancia_core::logs::Moment = "2026-12-01T12:00:00Z".parse().unwrap();
        // Typed: nothing, a moment that cannot be read, an end before the start.
        assert!(!logs.apply_range(noon));
        assert_eq!(logs.range_error.as_deref(), Some("Give a start, an end, or both."));
        logs.update(Event::RangeFrom("soon".into()));
        assert_eq!(logs.range_error, None, "typing takes the complaint away");
        assert!(!logs.apply_range(noon));
        assert!(logs.range_error.as_deref().is_some_and(|error| error.starts_with("Write a time as")));
        logs.update(Event::RangeFrom("10:30".into()));
        logs.update(Event::RangeTo("10:00".into()));
        assert!(!logs.apply_range(noon));
        assert_eq!(logs.range_error.as_deref(), Some("The end is before the start."));
        assert_eq!((logs.generation, logs.options().range), (1, LogRange::Last(900)), "nothing was read again");

        // A time alone is of today; a day can be said.
        logs.update(Event::RangeFrom("2026-11-30 23:00".into()));
        logs.update(Event::RangeTo("10:00".into()));
        assert!(logs.apply_range(noon));
        let between =
            LogRange::Between { from: Some("2026-11-30T23:00:00Z".into()), to: Some("2026-12-01T10:00:00Z".into()) };
        assert_eq!((logs.generation, logs.options().range, logs.range_error.clone()), (2, between, None));
        assert!(!logs.follow, "a range with an end starts at its first line");
        // Without an end the log goes on.
        logs.update(Event::RangeTo(" ".into()));
        assert!(logs.apply_range(noon));
        assert_eq!(logs.range, LogRange::Between { from: Some("2026-11-30T23:00:00Z".into()), to: None });
        assert!(logs.follow, "one that goes on is followed");
        // The previous run keeps the range.
        logs.update(Event::Previous(true));
        assert_eq!(logs.options().range, logs.range);
        assert!(logs.options().previous);

        // The moments are typed by the clocks of the log's zone, and
        // the API server is asked in UTC. The lines show by them too.
        let mut logs = Logs::new(vec![source("web-a", "main")]);
        logs.zone = plancia_core::logs::Zone::fixed(1);
        logs.update(Event::RangeFrom("10:30".into()));
        logs.update(Event::RangeTo("2026-12-01 11:00".into()));
        assert!(logs.apply_range(noon));
        let between =
            LogRange::Between { from: Some("2026-12-01T09:30:00Z".into()), to: Some("2026-12-01T10:00:00Z".into()) };
        assert_eq!(logs.options().range, between);
        assert_eq!(logs.range.label(&logs.zone), "From 2026-12-01 10:30:00 to 11:00:00");
        logs.receive(vec![
            Item::Line(0, line("one")),
            Item::Line(0, LogLine { time: String::new(), text: "two".into() }),
        ]);
        let shown = logs.shown(0, &Marker::default()).unwrap();
        assert_eq!((shown.clock.as_deref(), shown.whole().as_str()), (Some("11:00:00"), "11:00:00 one"));
        assert_eq!(logs.shown(1, &Marker::default()).unwrap().clock, None, "a line without a time shows none");
        // A selection is copied as it shows; the whole lines keep the server's time.
        logs.update(Event::SelectAll);
        assert_eq!(logs.selected_text().as_deref(), Some("11:00:00 one\ntwo"));
        assert_eq!(logs.text(), "2026-12-01T10:00:00.000Z one\ntwo\n");
    }

    #[test]
    fn json_lines_show_as_fields_and_are_filtered_by_them() {
        let mut logs = json_log();
        assert!(!logs.json && logs.fields.is_empty());
        assert_eq!(texts(&logs)[0], JSON_LINES[0], "as written until asked");

        // Opening the fields reads the lines as JSON.
        logs.update(Event::Panel(Panel::Fields));
        assert!(logs.json && logs.panel == Some(Panel::Fields));
        assert_eq!(
            texts(&logs),
            [
                "INFO listening port=8080",
                "WARN slow request path=/cart took=1.5",
                "plain text, not JSON",
                "ERROR request failed path=/pay http.status=502",
                "INFO request done path=/cart http.status=200",
            ]
        );
        assert_eq!(logs.fields.lines, 4);
        let counted: Vec<(&str, u32)> = logs.fields.list().iter().map(|(name, field)| (*name, field.count)).collect();
        assert_eq!(
            counted,
            [("level", 4), ("msg", 4), ("path", 3), ("http.status", 2), ("port", 1), ("took", 1), ("ts", 1)]
        );
        // The longest line is measured as it shows, not as it was written.
        assert_eq!(logs.longest, "ERROR request failed path=/pay http.status=502".len());

        // The level and the names of the fields have their colours.
        let shown = logs.shown(3, &Marker::default()).unwrap();
        let marked: Vec<(&str, Option<T>)> =
            shown.marks.iter().map(|mark| (&shown.text[mark.range.clone()], mark.color)).collect();
        assert_eq!(
            marked,
            [("ERROR", Some(T::DangerText)), ("path=", Some(T::SyntaxKey)), ("http.status=", Some(T::SyntaxKey))]
        );
        let warn = logs.shown(1, &Marker::default()).unwrap();
        assert_eq!(warn.marks[0].color, Some(T::Warning));

        // A hidden field is left out of the lines; it is still counted.
        logs.update(Event::FieldShown("path".into(), false));
        assert_eq!(texts(&logs)[1], "WARN slow request took=1.5");
        assert_eq!(logs.fields.get("path").unwrap().count, 3);
        logs.update(Event::FieldShown("path".into(), true));
        assert_eq!(texts(&logs)[1], "WARN slow request path=/cart took=1.5");
        // The values of a field open and close.
        logs.update(Event::FieldOpen("level".into()));
        assert!(logs.opened.contains("level"));
        logs.update(Event::FieldOpen("level".into()));
        assert!(logs.opened.is_empty());

        // A filter on a value; a second value of the field is an
        // alternative, another field must match too.
        logs.update(Event::Filter(filter("path", "/cart")));
        assert_eq!(
            texts(&logs),
            ["WARN slow request path=/cart took=1.5", "INFO request done path=/cart http.status=200"]
        );
        logs.update(Event::Filter(filter("path", "/pay")));
        assert_eq!(logs.len(), 3);
        logs.update(Event::Filter(filter("level", "error")));
        assert_eq!(texts(&logs), ["ERROR request failed path=/pay http.status=502"]);
        assert_eq!(logs.fields.lines, 4, "the fields are counted over every line read");
        // Lines that arrive are read and filtered the same way.
        logs.receive(vec![
            Item::Line(0, line(r#"{"level":"error","msg":"again","path":"/cart"}"#)),
            Item::Line(0, line(r#"{"level":"debug","msg":"noise","path":"/cart"}"#)),
        ]);
        assert_eq!((logs.len(), logs.fields.lines), (2, 6));
        // The search and the filters work together.
        logs.update(Event::Search("again".into()));
        assert_eq!(texts(&logs), ["ERROR again path=/cart"]);
        logs.update(Event::Search(String::new()));
        // Pressing a filter again takes it off; all can go at once.
        logs.update(Event::Filter(filter("level", "error")));
        assert_eq!(logs.len(), 5);
        logs.update(Event::ClearFilters);
        assert_eq!((logs.len(), logs.filters.len()), (7, 0));

        // Not read as JSON, the filters are not in force and the lines
        // are as written; they are again when it is turned back on.
        logs.update(Event::Filter(filter("level", "warn")));
        assert_eq!(logs.len(), 1);
        logs.update(Event::Json(false));
        assert_eq!((logs.len(), logs.active_filters().len()), (7, 0));
        assert_eq!(texts(&logs)[0], JSON_LINES[0]);
        logs.update(Event::Json(true));
        assert_eq!(logs.len(), 1);
        // A selection does not outlive a change of how lines show.
        logs.update(Event::SelectAll);
        assert!(logs.selection.is_some());
        logs.update(Event::Json(false));
        assert_eq!(logs.selection, None);
        // The column closes on its own button, or on the one that opened it.
        logs.update(Event::ClosePanel);
        assert_eq!(logs.panel, None);
        logs.update(Event::Panel(Panel::Range));
        logs.update(Event::Panel(Panel::Highlights));
        assert_eq!(logs.panel, Some(Panel::Highlights));
        logs.update(Event::Panel(Panel::Highlights));
        assert_eq!(logs.panel, None);
        // The fields are counted from the start when the log is read again.
        logs.update(Event::Json(true));
        logs.update(Event::Previous(true));
        assert!(logs.fields.is_empty());
    }

    #[test]
    fn highlights_colour_what_they_find_in_the_line_as_it_shows() {
        use plancia_core::Colour;
        let mut rules = Vec::new();
        assert!(HighlightEdit::Add.apply(&mut rules));
        assert!(HighlightEdit::Pattern(0, "request".into()).apply(&mut rules));
        assert!(!HighlightEdit::Pattern(0, "request".into()).apply(&mut rules), "the same again changes nothing");
        assert!(HighlightEdit::Add.apply(&mut rules));
        assert_eq!(rules[1].colour, Colour::Red, "a new rule takes the next colour");
        assert!(HighlightEdit::Pattern(1, "/5\\d\\d/".into()).apply(&mut rules));
        assert!(HighlightEdit::Colour(1).apply(&mut rules));
        assert!(HighlightEdit::Add.apply(&mut rules));
        assert!(HighlightEdit::Pattern(2, "error".into()).apply(&mut rules));
        assert!(HighlightEdit::Line(2, true).apply(&mut rules) && !HighlightEdit::Line(2, true).apply(&mut rules));
        assert!(HighlightEdit::Add.apply(&mut rules));
        assert!(HighlightEdit::Remove(3).apply(&mut rules) && !HighlightEdit::Remove(3).apply(&mut rules));
        assert!(
            !HighlightEdit::Colour(9).apply(&mut rules) && !HighlightEdit::Pattern(9, "x".into()).apply(&mut rules)
        );
        assert_eq!(
            rules,
            [
                Highlight { pattern: "request".into(), colour: Colour::Yellow, line: false },
                Highlight { pattern: "/5\\d\\d/".into(), colour: Colour::Green, line: false },
                Highlight { pattern: "error".into(), colour: Colour::Blue, line: true },
            ]
        );
        let marker = Marker::new(&rules);

        // In the line as it was written.
        let logs = json_log();
        let shown = logs.shown(3, &marker).unwrap();
        let found: Vec<(&str, Option<T>)> =
            shown.marks.iter().map(|mark| (&shown.text[mark.range.clone()], mark.ground)).collect();
        assert_eq!(found, [("request", Some(T::WarningSoft)), ("502", Some(T::SuccessSoft))]);
        assert_eq!(shown.ground, Some(T::InfoSoft), "the whole line");
        assert_eq!(logs.shown(2, &marker).unwrap().ground, None);
        // In the line as it shows when it is read as JSON: the level is
        // upper case there, and found whatever its case.
        let mut logs = json_log();
        logs.update(Event::Json(true));
        let shown = logs.shown(3, &marker).unwrap();
        assert_eq!(shown.text, "ERROR request failed path=/pay http.status=502");
        let grounds: Vec<&str> = shown
            .marks
            .iter()
            .filter(|mark| mark.ground.is_some())
            .map(|mark| &shown.text[mark.range.clone()])
            .collect();
        assert_eq!((grounds, shown.ground), (vec!["request", "502"], Some(T::InfoSoft)));
        // There can only be so many rules.
        let mut many = vec![Highlight::default(); MAX_HIGHLIGHTS];
        assert!(!HighlightEdit::Add.apply(&mut many));
        assert_eq!(ground(Colour::Ember), T::AccentSoft);
    }

    #[test]
    fn a_search_is_saved_with_its_filters_and_applied_again() {
        let mut logs = json_log();
        assert_eq!(logs.search_to_save(), None, "nothing is looked for");
        logs.update(Event::Search("request".into()));
        // Without a name it is called by what it looks for.
        assert_eq!(logs.search_to_save().unwrap().name, "request");
        logs.update(Event::Json(true));
        logs.update(Event::Filter(filter("level", "error")));
        logs.update(Event::SearchName(" Failed requests ".into()));
        let saved = logs.search_to_save().unwrap();
        assert_eq!(
            saved,
            SavedSearch {
                name: "Failed requests".into(),
                text: "request".into(),
                filters: vec![filter("level", "error")]
            }
        );
        // Filters that are not in force are not saved.
        logs.update(Event::Json(false));
        assert!(logs.search_to_save().unwrap().filters.is_empty());

        // Applied to another log: its search, its filters, read as JSON.
        let mut other = json_log();
        other.update(Event::Search("something else".into()));
        other.update(Event::ApplySearch(saved.clone()));
        assert!(other.json && other.search == "request" && other.filters == saved.filters);
        assert_eq!(texts(&other), ["ERROR request failed path=/pay http.status=502"]);
        // One without filters takes them off and leaves how lines show.
        other.update(Event::ApplySearch(SavedSearch {
            name: "Slow".into(),
            text: "/slow|done/".into(),
            filters: vec![],
        }));
        assert!(other.json && other.filters.is_empty());
        assert_eq!(other.len(), 2);
    }

    #[test]
    fn the_lines_that_show_are_written_to_a_file_as_they_were_read() {
        let mut logs = Logs::new(vec![source("web-a", "main"), source("web-b", "main")]);
        logs.receive(vec![
            Item::Line(0, line(r#"{"level":"info","msg":"one"}"#)),
            Item::Line(1, line("two")),
            Item::Line(1, LogLine { time: String::new(), text: "three".into() }),
        ]);
        logs.update(Event::Json(true));
        logs.update(Event::Timestamps(false));
        let mut text = Vec::new();
        assert_eq!(logs.export(&mut text, export::Format::Text).unwrap(), 3);
        // Whole timestamps and the text as written, whatever shows.
        assert_eq!(
            String::from_utf8(text).unwrap(),
            "2026-12-01T10:00:00.000Z web-a {\"level\":\"info\",\"msg\":\"one\"}\n2026-12-01T10:00:00.000Z web-b two\nweb-b three\n"
        );
        // Only the lines that show.
        logs.update(Event::Search("t".into()));
        let mut json = Vec::new();
        assert_eq!(logs.export(&mut json, export::Format::JsonLines).unwrap(), 2);
        assert_eq!(
            String::from_utf8(json).unwrap(),
            "{\"time\":\"2026-12-01T10:00:00.000Z\",\"namespace\":\"shop\",\"pod\":\"web-b\",\"container\":\"main\",\"text\":\"two\"}\n\
             {\"namespace\":\"shop\",\"pod\":\"web-b\",\"container\":\"main\",\"text\":\"three\"}\n"
        );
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
