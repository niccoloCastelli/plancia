//! The Automations section of a cluster tab: the library of automations
//! available in the cluster, the editor of one, and the runs.
//!
//! Automations are YAML files (`plancia-automation` reads them); this is
//! what the user does with them: write, copy to another cluster or to all,
//! delete, and run. A run is a terminal that runs Plancia itself with
//! `--run-plan`; when it ends its record is read from the history.
//! Unlike the other sections this one lives as long as its tab, so that a
//! run goes on while the user looks elsewhere.
//!
//! An automation started on several resources is a [`Batch`]: one run for
//! each, a few at a time, each with its terminal and its record.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use iced::widget::text_editor;
use plancia_automation::batch::{self, State, Summary};
use plancia_automation::history::{self, Record};
use plancia_automation::library::{self, Entry, Scope};
use plancia_automation::{Automation, Input, ParamType, Plan, Target};
use plancia_core::{CellValue, Level, sort};
use plancia_ui::confirm::Confirm;
use plancia_ui::table::Sort;
use plancia_ui::toast::{self, Toasts};

use crate::dock::{TermEffect, Terminal, TextCommand, TextMenu};

/// What the page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Library,
    Runs,
}

/// The automation being written.
#[derive(Debug)]
pub struct Editor {
    /// The file it was read from; `None` for a new one.
    pub path: Option<PathBuf>,
    pub scope: Scope,
    /// The text, in an editor that checks it as YAML while it is typed.
    pub code: plancia_ui::editor::Editor,
    /// The text as it is in the file.
    saved: String,
    /// What is wrong with the text, when something is.
    pub error: Option<String>,
}

impl Editor {
    fn new(path: Option<PathBuf>, scope: Scope, text: &str) -> Self {
        let saved = if path.is_some() { text.to_string() } else { String::new() };
        let error = Automation::parse(text).err();
        let code = plancia_ui::editor::Editor::with_assist(text, crate::assist::Yaml::plain());
        Self { path, scope, code, saved, error }
    }

    pub fn text(&self) -> String {
        let mut text = self.code.text().to_string();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text
    }

    /// Whether the text differs from the file.
    pub fn is_dirty(&self) -> bool {
        self.text().trim_end() != self.saved.trim_end()
    }
}

/// A run started in this tab.
#[derive(Debug)]
pub struct Run {
    pub id: u64,
    pub plan: Plan,
    /// Where the run records itself.
    pub record: Option<PathBuf>,
    /// `None` once it was stopped or closed (and in tests, which start no
    /// processes).
    pub terminal: Option<Terminal>,
    pub ended: bool,
    pub started: i64,
    /// Stop was pressed, and the run has until then (in seconds since
    /// 1970) to record how it ended: meanwhile it is stopping.
    pub stopping: Option<i64>,
}

/// One resource of a batch.
#[derive(Debug)]
pub struct Item {
    /// The resource, in words.
    pub target: String,
    /// What will run on it, while it waits for its turn.
    plan: Option<Plan>,
    /// Its run in this tab, once it has started.
    pub run: Option<u64>,
    /// Where its run records itself.
    pub record: Option<PathBuf>,
    /// How it ended or why it could not start, in words.
    pub outcome: Option<String>,
}

/// An automation started on several resources at once: a run for each.
#[derive(Debug)]
pub struct Batch {
    /// What the records of its runs carry.
    pub id: String,
    /// Its place among the runs of the tab: a number of the same series
    /// as theirs.
    order: u64,
    pub automation: String,
    pub started: i64,
    /// The resources, whole: what running it again needs.
    targets: Vec<Target>,
    pub items: Vec<Item>,
    /// Which run, which wait and how each ended.
    pub state: batch::Batch,
    /// Whether its end was said.
    told: bool,
}

/// What is on screen in the Runs view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    Live(u64),
    Past(PathBuf),
    /// The runs of one automation on several resources, together.
    Batch(String),
    /// A resource of a batch that has no run: it waits, or it could not
    /// be started.
    Unstarted(String, usize),
}

/// Why a run cannot be run again from the Runs view: it ran on a
/// resource, and its record does not say which one, whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoResource;

/// What the disabled Run again says when the pointer rests on it.
pub const NO_RESOURCE_TIP: &str = "Recorded before runs could be repeated. Start it from the resource's menu.";

/// What a line of the list of runs is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// A run by itself.
    Run,
    /// The head of a batch, with how many resources it has.
    Batch(usize),
    /// The run on one resource of the batch above it.
    Member,
}

/// A line of the list of runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunLine {
    pub shown: Shown,
    pub kind: LineKind,
    pub automation: String,
    pub target: Option<String>,
    pub started: i64,
    /// "Running", "Exited with 0", "3 succeeded, 1 failed"...
    pub outcome: String,
    pub state: State,
    /// The batch it is, or is part of.
    pub batch: Option<String>,
    /// For a line of a batch: the name of its resource alone, and its
    /// namespace when the resources of the batch are not all in one.
    pub member: Option<(Option<String>, String)>,
    /// Stop was pressed and the run has not ended yet; for the head of a
    /// batch, one of its runs is at that point.
    pub stopping: bool,
}

/// The kind, the namespace and the name in the words a run keeps of its
/// resource ("Pod shop/web-1", "Node worker-2").
fn resource_words(title: &str) -> (&str, Option<&str>, &str) {
    let (kind, rest) = title.split_once(' ').unwrap_or(("", title));
    match rest.split_once('/') {
        Some((namespace, name)) => (kind, Some(namespace), name),
        None => (kind, None, rest),
    }
}

/// "6 Pods", "1 Ingress", "3 NetworkPolicies": a count of a kind.
pub fn counted(count: usize, kind: &str) -> String {
    if count == 1 {
        return format!("1 {kind}");
    }
    let hisses = ["s", "x", "ch", "sh"].iter().any(|end| kind.ends_with(end));
    let vowel_y = ["ay", "ey", "oy", "uy"].iter().any(|end| kind.ends_with(end));
    match kind.strip_suffix('y') {
        Some(stem) if !vowel_y => format!("{count} {stem}ies"),
        _ if hisses => format!("{count} {kind}es"),
        _ => format!("{count} {kind}s"),
    }
}

/// What the head of a batch says it ran on: the kind once when its
/// resources are of one kind ("6 Pods"), else "6 resources".
fn batch_on<'a>(titles: impl IntoIterator<Item = &'a str>) -> String {
    let kinds: Vec<&str> = titles.into_iter().map(|title| resource_words(title).0).collect();
    match kinds.first() {
        Some(first) if !first.is_empty() && kinds.iter().all(|kind| kind == first) => counted(kinds.len(), first),
        _ => format!("{} resources", kinds.len()),
    }
}

/// Give the lines of a batch (its head first) what they show of their
/// resources: the name alone, with the namespace only when they differ.
fn name_members(lines: &mut [RunLine]) {
    let titles: Vec<String> = lines[1..].iter().map(|line| line.target.clone().unwrap_or_default()).collect();
    let namespaces: BTreeSet<Option<&str>> = titles.iter().map(|title| resource_words(title).1).collect();
    let mixed = namespaces.len() > 1;
    lines[0].target = Some(batch_on(titles.iter().map(String::as_str)));
    for (line, title) in lines[1..].iter_mut().zip(&titles) {
        let (_, namespace, name) = resource_words(title);
        line.member = Some((namespace.filter(|_| mixed).map(str::to_string), name.to_string()));
    }
}

/// How a recorded run stands.
fn record_state(record: &Record) -> State {
    match (&record.error, record.ended) {
        (Some(error), _) if error == history::STOPPED => State::Stopped,
        // A record that never got its end: the run was cut off.
        (None, None) => State::Failed,
        _ if record.succeeded() => State::Succeeded,
        _ => State::Failed,
    }
}

/// A question before something is done.
#[derive(Debug)]
pub enum Ask {
    /// The values an automation asks for, and the command they give.
    Run {
        automation: Box<Automation>,
        /// The resources it runs on: none for one that needs none, one,
        /// or several, which each get a run.
        targets: Vec<Target>,
        /// The values asked for, with those of the first resource.
        inputs: Vec<Input>,
        /// What is typed in the inputs that take several lines, by the
        /// input's place in `inputs`.
        areas: BTreeMap<usize, text_editor::Content>,
        /// The inputs left as offered. With several resources each gets
        /// its own default for these.
        offered: BTreeSet<String>,
        /// The command as it will run, or why it cannot.
        preview: Result<(String, String), String>,
    },
    Delete {
        ask: Box<Confirm>,
        path: PathBuf,
    },
    /// Where to copy the selected automation to.
    CopyTo {
        name: String,
        text: String,
    },
}

/// The words of the On column: the kinds an automation runs on.
pub fn applies_words(automation: &Automation) -> String {
    match automation.applies_to.as_slice() {
        [] => "No resource".to_string(),
        kinds => kinds.join(", "),
    }
}

/// What an automation is worth in a column of the library, for sorting
/// by it: the columns are Name, Runs, On, Available in and Description.
/// In the last, one that cannot be read comes first, by its error.
fn entry_sort_key(entry: &Entry, column: usize) -> CellValue {
    let read = entry.automation.as_ref();
    match column {
        0 => sort::text(&entry.name()),
        1 => read.map_or(CellValue::Empty, |automation| sort::text(automation.mode.label())),
        2 => read.map_or(CellValue::Empty, |automation| sort::text(&applies_words(automation))),
        3 => sort::text(entry.scope.label()),
        4 => match read {
            Err(error) => sort::status(Some((Level::Error, error.as_str()))),
            Ok(_) if entry.overridden => sort::status(Some((Level::Inactive, OVERRIDDEN))),
            Ok(automation) => sort::text(&automation.description),
        },
        _ => CellValue::Empty,
    }
}

/// What the Description column says of an automation of every cluster
/// that this cluster has its own of.
pub const OVERRIDDEN: &str = "This cluster has its own";

#[derive(Debug, Clone)]
pub enum Event {
    Filter(String),
    /// The header of a column of the library was pressed: sort by it.
    Sort(usize),
    Show(View),
    /// The automation at this position of the list was pressed.
    Select(usize),
    /// The table was scrolled to this offset.
    Scrolled(f32),
    Close,
    New,
    /// Make a new automation from the YAML on the clipboard.
    Paste,
    Pasted(Option<String>),
    Edit(plancia_ui::editor::Event),
    Save,
    Revert,
    /// Read the folders again.
    Reload,
    /// Run the selected automation, which needs no resource.
    Run,
    /// Run the automation of this name on these resources: on one, or on
    /// several, each with a run of its own.
    RunOn(String, Vec<Target>),
    /// A value typed or chosen in the question before a run.
    Input(usize, String),
    /// Something done in an input of several lines: typed, selected,
    /// pasted.
    Area(usize, text_editor::Action),
    Cancel,
    Confirm,
    CopyYaml,
    AskCopy,
    /// Copy the selected automation there.
    CopyTo(Scope),
    AskDelete,
    /// Show this run.
    Open(Shown),
    Stop(u64),
    /// Stop the runs of a batch, and give up those that wait.
    StopBatch(String),
    /// Run again what the shown run ran, on the same resource.
    Again,
    DismissToast(u64),
    HoverToast(u64, bool),
    /// The right button was pressed in the terminal of this run, at this
    /// point counted from its corner: open its context menu.
    TermMenu(u64, iced::Point),
    CloseTermMenu,
    /// A key while the context menu of a terminal is open.
    TermMenuKey(plancia_ui::menu::MenuKey),
    /// A row of the context menu of the terminal of this run was chosen.
    Term(u64, TextCommand),
    /// The clipboard was read for a paste into the terminal of this run.
    TermPasted(u64, Option<String>),
    /// Something done in what a past run wrote: a selection, its menu.
    Output(plancia_ui::output::Event),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    Copy(String),
    ReadClipboard,
    /// Read the clipboard, to paste it into the terminal of this run.
    ReadClipboardFor(u64),
    /// Scroll what a past run wrote down by this many pixels.
    ScrollOutput(f32),
    /// A run started: show the section, and give its terminal the keyboard.
    Started(Option<iced::widget::Id>),
    FocusEditor,
    /// Scroll the editor: to its caret, or by the wheel.
    Editor(plancia_ui::editor::Effect),
}

#[derive(Debug)]
pub struct Automations {
    /// The folder of the automations; `None` when there is nowhere to
    /// keep them.
    root: Option<PathBuf>,
    runs_dir: Option<PathBuf>,
    pub context: String,
    entries: Vec<Entry>,
    /// The positions in `entries` of what the filter lets through.
    shown_entries: Vec<usize>,
    pub filter: String,
    /// The column the library is sorted by; in the order of its
    /// folders without one.
    pub sort: Option<Sort>,
    /// How far the table is scrolled, as it reports: what it goes back
    /// to when the page around it changes.
    pub offset: f32,
    pub view: View,
    pub editor: Option<Editor>,
    pub ask: Option<Ask>,
    /// Whether the cluster is protected or read-only.
    pub protect: crate::protect::Protection,
    /// What every run asks before it starts: shut for a read-only cluster.
    pub gate: plancia_core::Gate,
    pub runs: Vec<Run>,
    /// The automations started on several resources in this tab.
    pub batches: Vec<Batch>,
    history: Vec<(PathBuf, Record)>,
    pub shown: Option<Shown>,
    /// What the shown run of the history wrote: its last lines, as text
    /// that can be selected and copied.
    pub output: plancia_ui::output::Output,
    /// The context menu of the terminal of a run, while it is open; its
    /// `tab` is the run.
    pub menu: Option<TextMenu>,
    pub toasts: Toasts,
    /// Ticks left in which the history is read again: a run that was
    /// stopped writes its record a moment later.
    reread: u8,
    next_run: u64,
    /// The time the last record was named after: no two share a file.
    last_stamp: u128,
    /// How many runs go at the same time when an automation is started
    /// on several resources: what the settings say.
    pub limit: usize,
    /// The time of the last thing that happened, in seconds since 1970.
    now: i64,
}

/// How long a stopped run is given to record its end, in seconds. It
/// removes its temporary pod first, which the cluster may take a moment
/// over; after this it counts as stopped whatever it recorded.
const STOPPING: i64 = 8;

/// How many lines of a recorded run are put on screen.
const SHOWN_LINES: usize = 2000;

/// The end of a text: its last `count` lines.
fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    // Tabs become spaces: the text is drawn as it is, without tab stops.
    lines[lines.len().saturating_sub(count)..].iter().map(|line| expand_tabs(line)).collect::<Vec<_>>().join("\n")
}

/// A line with its tabs replaced by spaces up to the next multiple of 8.
fn expand_tabs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        match c {
            '\t' => {
                let pad = 8 - out.chars().count() % 8;
                out.extend(std::iter::repeat_n(' ', pad));
            }
            c => out.push(c),
        }
    }
    out
}

fn now_millis() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

impl Automations {
    /// The automations of the cluster of `context`, read from `root`.
    pub fn open(root: Option<PathBuf>, runs_dir: Option<PathBuf>, context: &str) -> Self {
        let mut automations = Self {
            root,
            runs_dir,
            context: context.to_string(),
            entries: Vec::new(),
            shown_entries: Vec::new(),
            filter: String::new(),
            sort: None,
            offset: 0.0,
            view: View::Library,
            editor: None,
            ask: None,
            protect: Default::default(),
            gate: Default::default(),
            runs: Vec::new(),
            batches: Vec::new(),
            history: Vec::new(),
            shown: None,
            output: plancia_ui::output::Output::default(),
            menu: None,
            toasts: Toasts::default(),
            reread: 0,
            next_run: 1,
            last_stamp: 0,
            limit: batch::CONCURRENCY,
            now: 0,
        };
        automations.reload();
        automations
    }

    /// The settings say how many runs go at the same time. The batches
    /// that run follow: with more room those that wait start now, with
    /// less no new one starts until enough have ended.
    pub fn set_limit(&mut self, limit: usize, now: i64) {
        self.limit = batch::limit(limit);
        for batch in &mut self.batches {
            batch.state.set_limit(self.limit);
        }
        self.settle(now);
    }

    /// Read the folders and the history again.
    pub fn reload(&mut self) {
        self.entries = self.root.as_deref().map(|root| library::load(root, &self.context)).unwrap_or_default();
        self.refilter();
        self.reread_history();
    }

    fn reread_history(&mut self) {
        self.history = self.runs_dir.as_deref().map(history::list).unwrap_or_default();
        self.history.retain(|(_, record)| record.context == self.context);
        // A run without its terminal shows what was recorded of it.
        if let Some(Shown::Live(id)) = &self.shown
            && let Some(run) = self.runs.iter().find(|run| run.id == *id && run.terminal.is_none())
            && let Some(path) = run.record.clone().filter(|path| self.history.iter().any(|(held, _)| held == path))
        {
            self.shown = Some(Shown::Past(path));
        }
        self.runs.retain(|run| {
            run.terminal.is_some() || !self.history.iter().any(|(path, _)| Some(path) == run.record.as_ref())
        });
        // The same text again keeps what is selected in it.
        let output = match &self.shown {
            Some(Shown::Past(path)) => self
                .history
                .iter()
                .find(|(held, _)| held == path)
                .map(|(_, record)| last_lines(&record.output, SHOWN_LINES))
                .unwrap_or_default(),
            _ => String::new(),
        };
        self.output.set(&output);
    }

    fn refilter(&mut self) {
        let filter = self.filter.trim().to_lowercase();
        self.shown_entries = (0..self.entries.len())
            .filter(|&at| {
                let entry = &self.entries[at];
                let description = entry.automation.as_ref().map(|a| a.description.as_str()).unwrap_or_default();
                filter.is_empty()
                    || entry.name().to_lowercase().contains(&filter)
                    || description.to_lowercase().contains(&filter)
            })
            .collect();
        let entries = &self.entries;
        crate::sorting::rows(
            &mut self.shown_entries,
            self.sort,
            |&at, column| entry_sort_key(&entries[at], column),
            |&at| entries[at].name(),
        );
    }

    /// How many automations the filter lets through.
    pub fn len(&self) -> usize {
        self.shown_entries.len()
    }

    /// How many runs there are, a batch counting as one.
    pub fn run_count(&self) -> usize {
        self.run_lines().iter().filter(|line| line.kind != LineKind::Member).count()
    }

    /// The batch what is on screen is, or is part of: the one whose
    /// resources the list of runs shows.
    pub fn open_batch(&self) -> Option<String> {
        let shown = self.shown.as_ref()?;
        if let Shown::Batch(id) | Shown::Unstarted(id, _) = shown {
            return Some(id.clone());
        }
        self.run_lines().into_iter().find(|line| &line.shown == shown)?.batch
    }

    /// How many automations there are.
    pub fn total(&self) -> usize {
        self.entries.len()
    }

    pub fn has_folder(&self) -> bool {
        self.root.is_some()
    }

    /// The automation at a position of the list.
    pub fn entry(&self, position: usize) -> Option<&Entry> {
        self.entries.get(*self.shown_entries.get(position)?)
    }

    /// The automation in the editor, when it is one of the library.
    pub fn selected(&self) -> Option<&Entry> {
        let path = self.editor.as_ref()?.path.as_ref()?;
        self.entries.iter().find(|entry| &entry.path == path)
    }

    pub fn is_selected(&self, position: usize) -> bool {
        match (self.entry(position), self.selected()) {
            (Some(entry), Some(selected)) => entry.path == selected.path,
            _ => false,
        }
    }

    /// The automations that can run, for the menus of the lists.
    pub fn recipes(&self) -> Vec<Automation> {
        self.entries
            .iter()
            .filter(|entry| entry.is_usable())
            .filter_map(|entry| entry.automation.clone().ok())
            .collect()
    }

    /// The line of a run of this tab.
    fn live_line(&self, run: &Run, kind: LineKind) -> RunLine {
        let record = self.record_of(run);
        let stopping = self.is_stopping(run);
        RunLine {
            shown: Shown::Live(run.id),
            kind,
            automation: run.plan.automation.clone(),
            target: run.plan.target.clone(),
            started: run.started,
            outcome: match record {
                Some(record) => record.outcome(),
                None if stopping => "Stopping".to_string(),
                None => if run.ended { "Ended" } else { "Running" }.to_string(),
            },
            state: match record {
                Some(record) => record_state(record),
                None if run.ended && !stopping => State::Stopped,
                None => State::Running,
            },
            batch: run.plan.batch.clone(),
            member: None,
            stopping,
        }
    }

    /// Whether a run of this tab is between Stop and its end: the user
    /// stopped it, and it has not recorded how it ended yet.
    pub fn is_stopping(&self, run: &Run) -> bool {
        run.stopping.is_some_and(|until| self.now < until) && self.record_of(run).is_none()
    }

    fn past_line(path: &std::path::Path, record: &Record, kind: LineKind) -> RunLine {
        RunLine {
            shown: Shown::Past(path.to_path_buf()),
            kind,
            automation: record.automation.clone(),
            target: record.target.clone(),
            started: record.started,
            outcome: record.outcome(),
            state: record_state(record),
            batch: record.batch.clone(),
            member: None,
            stopping: false,
        }
    }

    /// The head of a batch.
    fn batch_line(id: &str, automation: &str, started: i64, summary: Summary) -> RunLine {
        RunLine {
            shown: Shown::Batch(id.to_string()),
            kind: LineKind::Batch(summary.total()),
            automation: automation.to_string(),
            target: Some(format!("{} resources", summary.total())),
            started,
            outcome: summary.to_string(),
            state: summary.state(),
            batch: Some(id.to_string()),
            member: None,
            stopping: false,
        }
    }

    /// The lines of a batch of this tab: its head, then its resources in
    /// the order they were selected in.
    fn live_batch_lines(&self, batch: &Batch) -> Vec<RunLine> {
        let mut lines = vec![Self::batch_line(&batch.id, &batch.automation, batch.started, batch.state.summary())];
        for (index, item) in batch.items.iter().enumerate() {
            let state = batch.state.state(index).unwrap_or(State::Waiting);
            let run = item.run.and_then(|id| self.runs.iter().find(|run| run.id == id));
            let recorded = item.record.as_ref().and_then(|path| self.history.iter().find(|(held, _)| held == path));
            let mut line = match (run, recorded) {
                (Some(run), _) => self.live_line(run, LineKind::Member),
                (None, Some((path, record))) => Self::past_line(path, record, LineKind::Member),
                (None, None) => RunLine {
                    shown: Shown::Unstarted(batch.id.clone(), index),
                    kind: LineKind::Member,
                    automation: batch.automation.clone(),
                    target: Some(item.target.clone()),
                    started: batch.started,
                    outcome: state.label().to_string(),
                    state,
                    batch: Some(batch.id.clone()),
                    member: None,
                    stopping: false,
                },
            };
            // The batch knows how each ended as soon as it does; a run
            // that was stopped is stopping until it has ended.
            if !line.stopping {
                line.state = state;
                if let Some(outcome) = &item.outcome {
                    line.outcome = outcome.clone();
                }
            }
            line.target = Some(item.target.clone());
            line.batch = Some(batch.id.clone());
            lines.push(line);
        }
        lines[0].stopping = lines[1..].iter().any(|line| line.stopping);
        if lines[0].stopping {
            lines[0].state = State::Running;
        }
        name_members(&mut lines);
        lines
    }

    /// The runs, the newest first: those of this tab, then the history.
    /// The runs of a batch follow its head.
    pub fn run_lines(&self) -> Vec<RunLine> {
        let in_batch = |id: u64| self.batches.iter().any(|batch| batch.items.iter().any(|item| item.run == Some(id)));
        let alone = self.runs.iter().filter(|run| !in_batch(run.id));
        let mut live: Vec<(u64, Vec<RunLine>)> =
            alone.map(|run| (run.id, vec![self.live_line(run, LineKind::Run)])).collect();
        live.extend(self.batches.iter().map(|batch| (batch.order, self.live_batch_lines(batch))));
        live.sort_by_key(|(order, _)| std::cmp::Reverse(*order));
        let mut lines: Vec<RunLine> = live.into_iter().flat_map(|(_, lines)| lines).collect();

        let own: Vec<&PathBuf> = self.runs.iter().filter_map(|run| run.record.as_ref()).collect();
        let here =
            |batch: &Option<String>| batch.as_ref().is_some_and(|id| self.batches.iter().any(|batch| &batch.id == id));
        let past: Vec<&(PathBuf, Record)> =
            self.history.iter().filter(|(path, record)| !own.contains(&path) && !here(&record.batch)).collect();
        let mut told: BTreeSet<&str> = BTreeSet::new();
        for (path, record) in &past {
            let Some(id) = record.batch.as_deref() else {
                lines.push(Self::past_line(path, record, LineKind::Run));
                continue;
            };
            if !told.insert(id) {
                continue;
            }
            // The runs of a batch of the history, in the order they
            // started in: the history is the newest first.
            let members: Vec<_> = past.iter().rev().filter(|(_, held)| held.batch.as_deref() == Some(id)).collect();
            let summary = Summary::of(members.iter().map(|(_, record)| record_state(record)));
            let started = members.first().map_or(record.started, |(_, first)| first.started);
            let mut group = vec![Self::batch_line(id, &record.automation, started, summary)];
            group.extend(members.iter().map(|(path, record)| Self::past_line(path, record, LineKind::Member)));
            name_members(&mut group);
            lines.extend(group);
        }
        lines
    }

    /// The batch on screen: its head and the lines of its resources.
    pub fn shown_batch(&self) -> Option<(RunLine, Vec<RunLine>)> {
        let Some(Shown::Batch(id)) = &self.shown else { return None };
        let lines = match self.batches.iter().find(|batch| &batch.id == id) {
            Some(batch) => self.live_batch_lines(batch),
            None => {
                let lines = self.run_lines();
                let head = lines.iter().position(|line| &line.shown == self.shown.as_ref().unwrap())?;
                let members = lines[head + 1..].iter().take_while(|line| line.kind == LineKind::Member).count();
                lines[head..=head + members].to_vec()
            }
        };
        let mut lines = lines.into_iter();
        Some((lines.next()?, lines.collect()))
    }

    /// The automation of a batch and the resources it ran on, in their
    /// order: those of this tab's batch, or those the history has a
    /// record for.
    fn batch_targets(&self, id: &str) -> (String, Vec<Target>) {
        if let Some(batch) = self.batch(id) {
            return (batch.automation.clone(), batch.targets.clone());
        }
        let records = || self.history.iter().rev().filter(|(_, record)| record.batch.as_deref() == Some(id));
        let name = records().next().map(|(_, record)| record.automation.clone()).unwrap_or_default();
        (name, records().filter_map(|(_, record)| record.resource.clone()).collect())
    }

    /// What Run again would run for what is on screen: the automation
    /// and the resources it ran on (none for one that needs none).
    /// `Ok(None)` when no run is on screen; `Err` when it ran on a
    /// resource that was not recorded with it, as runs were before
    /// resources were kept whole, so that it cannot be run again from
    /// here.
    pub fn again(&self) -> Result<Option<(String, Vec<Target>)>, NoResource> {
        let (name, targets, on_resource) = match (&self.shown, self.live(), self.past()) {
            (Some(Shown::Batch(id)), ..) => {
                let (name, targets) = self.batch_targets(id);
                (name, targets, true)
            }
            (_, Some(run), _) => {
                (run.plan.automation.clone(), run.plan.resource.iter().cloned().collect(), run.plan.target.is_some())
            }
            (_, None, Some(record)) => {
                (record.automation.clone(), record.resource.iter().cloned().collect(), record.target.is_some())
            }
            _ => return Ok(None),
        };
        if on_resource && targets.is_empty() { Err(NoResource) } else { Ok(Some((name, targets))) }
    }

    /// The batch of this tab with this id.
    pub fn batch(&self, id: &str) -> Option<&Batch> {
        self.batches.iter().find(|batch| batch.id == id)
    }

    /// The resource on screen that has no run, with how it stands.
    pub fn unstarted(&self) -> Option<(&Batch, &Item, State)> {
        let Some(Shown::Unstarted(id, index)) = &self.shown else { return None };
        let batch = self.batch(id)?;
        Some((batch, batch.items.get(*index)?, batch.state.state(*index)?))
    }

    /// The run of this tab that is on screen.
    pub fn live(&self) -> Option<&Run> {
        match &self.shown {
            Some(Shown::Live(id)) => self.runs.iter().find(|run| run.id == *id),
            _ => None,
        }
    }

    /// What a run of this tab recorded, once it has.
    pub fn record_of(&self, run: &Run) -> Option<&Record> {
        let path = run.record.as_ref()?;
        self.history.iter().find(|(held, _)| held == path).map(|(_, record)| record).filter(|r| r.ended.is_some())
    }

    /// The run of the history that is on screen.
    pub fn past(&self) -> Option<&Record> {
        match &self.shown {
            Some(Shown::Past(path)) => self.history.iter().find(|(held, _)| held == path).map(|(_, record)| record),
            _ => None,
        }
    }

    /// The terminals of the runs, which must be listened to while they run.
    pub fn terminals(&self) -> impl Iterator<Item = &Terminal> {
        self.runs.iter().filter_map(|run| run.terminal.as_ref())
    }

    pub fn tick(&mut self, now: i64) {
        self.now = now;
        self.toasts.tick(now);
        if self.reread > 0 {
            self.reread -= 1;
            self.reread_history();
        }
    }

    /// The run whose terminal has this id.
    pub fn run_of_terminal(&self, id: u64) -> Option<u64> {
        self.runs.iter().find(|run| run.terminal.as_ref().is_some_and(|t| t.term.id == id)).map(|run| run.id)
    }

    /// The rows of the context menu of the terminal it is open on.
    pub fn term_menu_items(&self) -> Vec<plancia_ui::menu::MenuItem<TextCommand>> {
        let run = self.menu.as_ref().and_then(|menu| self.runs.iter().find(|run| run.id == menu.tab));
        run.and_then(|run| run.terminal.as_ref())
            .map_or_else(|| crate::dock::shell_menu_items(false, false), Terminal::menu_items)
    }

    /// Do what a row of the context menu of a run's terminal says.
    fn term_command(&mut self, id: u64, command: TextCommand) -> Effect {
        let terminal = self.runs.iter_mut().find(|run| run.id == id).and_then(|run| run.terminal.as_mut());
        match terminal.map(|terminal| terminal.menu_command(command)) {
            Some(TermEffect::Copy(text)) => {
                self.toasts.push(toast::Kind::Success, "Copied", self.now);
                Effect::Copy(text)
            }
            Some(TermEffect::ReadClipboard) => Effect::ReadClipboardFor(id),
            Some(TermEffect::None) | None => Effect::None,
        }
    }

    /// Whether the terminal with this id is the one of a run.
    pub fn owns_terminal(&self, id: u64) -> bool {
        self.terminals().any(|terminal| terminal.term.id == id)
    }

    /// Something happened in the terminal of a run: a key, output, a
    /// resize, the end of the run.
    pub fn terminal_event(&mut self, event: iced_term::Event, now: i64) {
        // The right button: the app opens the menu (`run_of_terminal`).
        let iced_term::Event::BackendCall(id, command) = event else { return };
        let Some(run) = self.runs.iter_mut().find(|run| run.terminal.as_ref().is_some_and(|t| t.term.id == id)) else {
            return;
        };
        let Some(terminal) = &mut run.terminal else { return };
        if terminal.term.handle(iced_term::Command::ProxyToBackend(command)) == iced_term::actions::Action::Shutdown {
            terminal.ended = true;
            let run = run.id;
            self.run_ended(run, now);
        }
    }

    /// The process of a run ended by itself. Its record is written by
    /// then; a batch it is part of starts the next that waits.
    pub fn run_ended(&mut self, id: u64, now: i64) {
        if let Some(run) = self.runs.iter_mut().find(|run| run.id == id) {
            run.ended = true;
            self.reread = 2;
            self.settle(now);
        }
    }

    /// Bring the batches up to date: note how the runs that ended did,
    /// start those whose turn it is, and say so when a batch is over.
    fn settle(&mut self, now: i64) {
        for at in 0..self.batches.len() {
            // The runs that ended since the last look.
            for index in 0..self.batches[at].items.len() {
                let batch = &self.batches[at];
                let item = &batch.items[index];
                let (Some(State::Running), Some(run)) = (batch.state.state(index), item.run) else { continue };
                if self.runs.iter().any(|held| held.id == run && !held.ended) {
                    continue;
                }
                let record = item.record.as_deref().and_then(history::read);
                let batch = &mut self.batches[at];
                match record {
                    Some(record) if record_state(&record) == State::Stopped => batch.state.stop(index),
                    Some(record) => {
                        batch.state.finish(index, record.succeeded());
                        batch.items[index].outcome = Some(record.outcome());
                    }
                    // Nothing says how it ended: it is not counted as a success.
                    None => {
                        batch.state.finish(index, false);
                        batch.items[index].outcome = Some("Ended without a record".to_string());
                    }
                }
            }
            // Those whose turn it is.
            while let Some(index) = self.batches[at].state.start_next() {
                let Some(plan) = self.batches[at].items[index].plan.take() else { continue };
                let started = self.launch(plan, now);
                let batch = &mut self.batches[at];
                match started {
                    Ok(run) => {
                        batch.items[index].run = Some(run);
                        batch.items[index].record =
                            self.runs.iter().find(|held| held.id == run).and_then(|run| run.record.clone());
                    }
                    Err(error) => {
                        batch.state.finish(index, false);
                        batch.items[index].outcome = Some(format!("Failed: {error}"));
                    }
                }
            }
            let batch = &mut self.batches[at];
            if batch.state.is_done() && !batch.told {
                batch.told = true;
                let summary = batch.state.summary();
                let kind = if summary.succeeded() { toast::Kind::Success } else { toast::Kind::Failure };
                // The words of the batch's head: the kind, once.
                let on = batch_on(batch.items.iter().map(|item| item.target.as_str()));
                let said = format!("{} on {on}: {summary}.", batch.automation);
                self.toasts.push(kind, said, now);
            }
        }
    }

    /// A run was stopped: the batch it is part of knows it at once, and
    /// does not wait for its record.
    fn stopped_in_batch(&mut self, run: u64) {
        for batch in &mut self.batches {
            if let Some(index) = batch.items.iter().position(|item| item.run == Some(run)) {
                batch.state.stop(index);
                batch.items[index].outcome = Some(State::Stopped.label().to_string());
            }
        }
    }

    fn fail(&mut self, error: String, now: i64) -> Effect {
        self.toasts.push(toast::Kind::Failure, said(&error), now);
        Effect::None
    }

    /// Start a run of a plan: its number among the runs of this tab.
    fn launch(&mut self, mut plan: Plan, now: i64) -> Result<u64, String> {
        // Every run starts here, alone or in a batch. What an automation
        // does is its author's, so a read-only cluster runs none.
        self.gate.allow(&format!("run {}", plan.automation)).map_err(|refused| refused.to_string())?;
        let id = self.next_run;
        self.next_run += 1;
        // Runs started in the same instant must not share a record.
        let millis = now_millis().max(self.last_stamp + 1);
        self.last_stamp = millis;
        let dir = self.runs_dir.clone().unwrap_or_else(std::env::temp_dir);
        plan.record = self.runs_dir.as_deref().map(|dir| history::path_for(dir, &plan.automation, millis));
        // The plan goes to the run in a file that the run removes.
        let file = dir.join(format!("{millis}-{}-{id}.plan", std::process::id()));
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&file, serde_json::to_string(&plan).unwrap_or_default()))
            .map_err(|error| format!("cannot write {}: {error}", file.display()))?;
        let terminal = Terminal::start(vec!["--run-plan".to_string(), file.to_string_lossy().into_owned()]);
        // A run without its terminal has no process: it would show as
        // running for ever. (Tests start no processes, and end their
        // runs themselves.)
        if terminal.is_none() && !cfg!(test) {
            let _ = std::fs::remove_file(&file);
            return Err("cannot start the terminal the run shows in".to_string());
        }
        let record = plan.record.clone();
        self.runs.insert(0, Run { id, plan, record, terminal, ended: false, started: now, stopping: None });
        Ok(id)
    }

    /// Start a run of a plan and show it.
    fn start(&mut self, plan: Plan, now: i64) -> Effect {
        let id = match self.launch(plan, now) {
            Ok(id) => id,
            Err(error) => return self.fail(error, now),
        };
        let run = self.runs.iter().find(|run| run.id == id);
        let focus = run.and_then(|run| run.terminal.as_ref()).map(|terminal| terminal.term.widget_id().clone());
        self.view = View::Runs;
        self.shown = Some(Shown::Live(id));
        self.output.clear();
        Effect::Started(focus)
    }

    /// Start an automation on several resources: a run for each, a few
    /// at a time. One that cannot be planned fails by itself.
    fn start_batch(
        &mut self,
        automation: &Automation,
        targets: &[Target],
        values: &BTreeMap<String, String>,
        offered: &BTreeSet<String>,
        now: i64,
    ) -> Effect {
        let order = self.next_run;
        self.next_run += 1;
        let id = format!("{}-{}-{order}", now_millis(), std::process::id());
        let mut state = batch::Batch::new(targets.len(), self.limit);
        let mut items = Vec::new();
        let plans = automation.plan_each(targets, &self.context, values, offered);
        for (index, (target, plan)) in targets.iter().zip(plans).enumerate() {
            let mut item = Item { target: target.title(), plan: None, run: None, record: None, outcome: None };
            match plan {
                Ok(mut plan) => {
                    plan.batch = Some(id.clone());
                    item.plan = Some(plan);
                }
                Err(error) => {
                    state.finish(index, false);
                    item.outcome = Some(format!("Failed: {error}"));
                }
            }
            items.push(item);
        }
        let batch = Batch {
            id: id.clone(),
            order,
            automation: automation.name.clone(),
            started: now,
            targets: targets.to_vec(),
            items,
            state,
            told: false,
        };
        self.batches.push(batch);
        self.settle(now);
        self.view = View::Runs;
        self.shown = Some(Shown::Batch(id));
        self.output.clear();
        Effect::Started(None)
    }

    /// Run an automation on a resource, on several, or on none: at once
    /// when it asks nothing, else after the question. On several it
    /// always asks: that is many runs for one press.
    fn begin(&mut self, automation: Automation, targets: Vec<Target>, now: i64) -> Effect {
        if self.protect.read_only {
            self.toasts.push(toast::Kind::Failure, crate::protect::refusal("The automation was not run"), now);
            return Effect::None;
        }
        let target = targets.first();
        let inputs = match automation.inputs(target, &self.context) {
            Ok(inputs) => inputs,
            Err(error) => return self.fail(error, now),
        };
        // On a protected cluster every run asks first.
        if automation.asks(&inputs) || targets.len() > 1 || self.protect.is_protected() {
            let preview = preview(&automation, target, &self.context, &inputs);
            let offered = inputs.iter().map(|input| input.param.name.clone()).collect();
            let areas = areas(&inputs);
            self.ask = Some(Ask::Run { automation: Box::new(automation), targets, inputs, areas, offered, preview });
            return Effect::None;
        }
        match automation.plan(target, &self.context, &BTreeMap::new()) {
            Ok(plan) => self.start(plan, now),
            Err(error) => self.fail(error, now),
        }
    }

    fn edit(&mut self, path: Option<PathBuf>, scope: Scope, text: &str) {
        self.view = View::Library;
        self.editor = Some(Editor::new(path, scope, text));
    }

    /// Something the user did.
    pub fn update(&mut self, event: Event, now: i64) -> Effect {
        self.now = now;
        // A read-only cluster runs nothing: said before anything else is
        // looked at. Writing and keeping automations goes on.
        if self.protect.read_only && matches!(event, Event::Run | Event::RunOn(..) | Event::Again) {
            self.toasts.push(toast::Kind::Failure, crate::protect::refusal("The automation was not run"), now);
            return Effect::None;
        }
        // The menu of a terminal closes on anything else that is done
        // here. (A toast under the pointer and the editor's timer are
        // not something done.)
        if !matches!(
            event,
            Event::TermMenu(..)
                | Event::TermMenuKey(_)
                | Event::HoverToast(..)
                | Event::DismissToast(_)
                | Event::Edit(_)
        ) {
            self.menu = None;
        }
        match event {
            Event::TermMenu(run, at) => {
                if self.live().is_some_and(|live| live.id == run && live.terminal.is_some()) {
                    self.menu = Some(TextMenu { tab: run, at, highlighted: None });
                }
            }
            Event::CloseTermMenu => {}
            Event::TermMenuKey(key) => {
                use plancia_ui::menu::{MenuOutcome, handle_key};
                let Some((run, mut highlighted)) = self.menu.as_ref().map(|menu| (menu.tab, menu.highlighted)) else {
                    return Effect::None;
                };
                let outcome = handle_key(&mut highlighted, &self.term_menu_items(), key);
                if let Some(menu) = &mut self.menu {
                    menu.highlighted = highlighted;
                }
                match outcome {
                    MenuOutcome::Moved => {}
                    MenuOutcome::Close => self.menu = None,
                    MenuOutcome::Run(command) => {
                        self.menu = None;
                        return self.term_command(run, command);
                    }
                }
            }
            Event::Term(run, command) => return self.term_command(run, command),
            Event::TermPasted(run, text) => {
                if let Some(terminal) = self.runs.iter_mut().find(|r| r.id == run).and_then(|r| r.terminal.as_mut()) {
                    terminal.paste(text);
                }
            }
            Event::Output(event) => {
                use plancia_ui::output::Effect as Did;
                return match self.output.update(event) {
                    Did::None => Effect::None,
                    Did::Copy(text) => {
                        self.toasts.push(toast::Kind::Success, "Copied", now);
                        Effect::Copy(text)
                    }
                    Did::Scroll(pixels) => Effect::ScrollOutput(pixels),
                };
            }
            Event::Filter(filter) => {
                self.filter = filter;
                self.refilter();
            }
            Event::Sort(column) => {
                crate::sorting::pressed(&mut self.sort, column);
                self.refilter();
            }
            Event::Scrolled(offset) => self.offset = offset,
            Event::Show(view) => {
                self.view = view;
                if view == View::Runs {
                    self.reread_history();
                    if self.shown.is_none() {
                        self.shown = self.run_lines().first().map(|line| line.shown.clone());
                        self.reread_history();
                    }
                }
            }
            Event::Select(position) => {
                if self.is_selected(position) {
                    self.editor = None;
                    return Effect::None;
                }
                if let Some(entry) = self.entry(position).cloned() {
                    self.edit(Some(entry.path), entry.scope, &entry.text);
                }
            }
            Event::Close => self.editor = None,
            Event::New => {
                self.edit(None, Scope::Cluster(self.context.clone()), plancia_automation::TEMPLATE);
                return Effect::FocusEditor;
            }
            Event::Paste => return Effect::ReadClipboard,
            Event::Pasted(text) => match text.filter(|text| !text.trim().is_empty()) {
                Some(text) => {
                    self.edit(None, Scope::Cluster(self.context.clone()), &text);
                    return Effect::FocusEditor;
                }
                None => return self.fail("the clipboard holds no text".to_string(), now),
            },
            Event::Edit(event) => {
                if let Some(editor) = &mut self.editor {
                    let outcome = editor.code.update(event);
                    if outcome.edited {
                        editor.error = Automation::parse(&editor.text()).err();
                    }
                    // Ctrl+S is Save, when Save can be pressed.
                    if outcome.save && editor.is_dirty() && editor.error.is_none() {
                        return self.update(Event::Save, now);
                    }
                    return Effect::Editor(outcome.effect);
                }
            }
            Event::Revert => {
                if let Some(editor) = &mut self.editor {
                    let text = if editor.path.is_some() { editor.saved.clone() } else { String::new() };
                    *editor = Editor::new(editor.path.clone(), editor.scope.clone(), &text);
                    if editor.path.is_none() {
                        self.editor = None;
                    }
                }
            }
            Event::Save => {
                let Some(editor) = &self.editor else { return Effect::None };
                let Some(root) = self.root.clone() else {
                    return self.fail("there is no folder to keep automations in".to_string(), now);
                };
                let (text, scope) = (editor.text(), editor.scope.clone());
                match library::save(&root, &scope, &text, editor.path.as_deref()) {
                    Ok(path) => {
                        self.reload();
                        self.edit(Some(path), scope, &text);
                        let name = self.selected().map(Entry::name).unwrap_or_default();
                        self.toasts.push(toast::Kind::Success, format!("Saved {name}"), now);
                    }
                    Err(error) => return self.fail(error, now),
                }
            }
            Event::Reload => self.reload(),
            Event::Run => {
                let Some(automation) = self.selected().and_then(|entry| entry.automation.clone().ok()) else {
                    return Effect::None;
                };
                return self.begin(automation, Vec::new(), now);
            }
            Event::RunOn(name, targets) => {
                let found = self.entries.iter().find(|entry| entry.is_usable() && entry.name() == name);
                let Some(automation) = found.and_then(|entry| entry.automation.clone().ok()) else {
                    return self.fail(format!("there is no automation named {name}"), now);
                };
                // One that needs no resource runs on none.
                let free = automation.is_free() && targets.is_empty();
                if !free && !automation.applies_to_all(&targets) {
                    return self.fail(format!("{name} does not run on everything selected"), now);
                }
                return self.begin(automation, targets, now);
            }
            Event::Input(index, value) => {
                if let Some(Ask::Run { automation, targets, inputs, areas, offered, preview: shown }) = &mut self.ask
                    && let Some(input) = inputs.get_mut(index)
                {
                    if let Some(area) = areas.get_mut(&index) {
                        *area = text_editor::Content::with_text(&value);
                    }
                    input.value = value;
                    // A value the user gave is the same for every resource.
                    offered.remove(&input.param.name);
                    *shown = preview(automation, targets.first(), &self.context, inputs);
                }
            }
            Event::Area(index, action) => {
                if let Some(Ask::Run { automation, targets, inputs, areas, offered, preview: shown }) = &mut self.ask
                    && let (Some(input), Some(area)) = (inputs.get_mut(index), areas.get_mut(&index))
                {
                    let edit = action.is_edit();
                    area.perform(action);
                    // Moving the caret or selecting changes no value.
                    if edit {
                        input.value = typed(area);
                        offered.remove(&input.param.name);
                        *shown = preview(automation, targets.first(), &self.context, inputs);
                    }
                }
            }
            Event::Cancel => self.ask = None,
            Event::Confirm => match self.ask.take() {
                Some(Ask::Run { automation, targets, inputs, areas, offered, preview }) => {
                    let values = inputs.iter().map(|input| (input.param.name.clone(), input.value.clone())).collect();
                    match automation.plan(targets.first(), &self.context, &values) {
                        Ok(_) if targets.len() > 1 => {
                            return self.start_batch(&automation, &targets, &values, &offered, now);
                        }
                        Ok(plan) => return self.start(plan, now),
                        // The question stays, with what is wrong in it.
                        Err(_) => self.ask = Some(Ask::Run { automation, targets, inputs, areas, offered, preview }),
                    }
                }
                Some(Ask::Delete { path, .. }) => match library::remove(&path) {
                    Ok(()) => {
                        if self.editor.as_ref().is_some_and(|editor| editor.path.as_ref() == Some(&path)) {
                            self.editor = None;
                        }
                        self.reload();
                        self.toasts.push(toast::Kind::Success, "Deleted the automation".to_string(), now);
                    }
                    Err(error) => return self.fail(error, now),
                },
                Some(ask @ Ask::CopyTo { .. }) => self.ask = Some(ask),
                None => {}
            },
            Event::CopyYaml => {
                if let Some(editor) = &self.editor {
                    self.toasts.push(toast::Kind::Success, "Copied the YAML".to_string(), now);
                    return Effect::Copy(editor.text());
                }
            }
            Event::AskCopy => {
                if let Some(entry) = self.selected() {
                    self.ask = Some(Ask::CopyTo { name: entry.name(), text: entry.text.clone() });
                }
            }
            Event::CopyTo(scope) => {
                let (Some(Ask::CopyTo { name, text }), Some(root)) = (self.ask.take(), self.root.clone()) else {
                    return Effect::None;
                };
                match library::save(&root, &scope, &text, None) {
                    Ok(_) => {
                        let place = match &scope {
                            Scope::Global => "every cluster".to_string(),
                            Scope::Cluster(context) => context.clone(),
                        };
                        self.reload();
                        self.toasts.push(toast::Kind::Success, format!("Copied {name} to {place}"), now);
                    }
                    Err(error) => return self.fail(error, now),
                }
            }
            Event::AskDelete => {
                if let Some(entry) = self.selected() {
                    let ask = Confirm {
                        title: format!("Delete automation {}?", entry.name()),
                        namespace: None,
                        cluster: match &entry.scope {
                            Scope::Global => "every cluster".to_string(),
                            Scope::Cluster(context) => context.clone(),
                        },
                        sentence: "Its file is removed. The runs stay in the history.".to_string(),
                        objects: vec![entry.name()],
                        action: "Delete the automation".to_string(),
                        destructive: true,
                    };
                    self.ask = Some(Ask::Delete { ask: Box::new(ask), path: entry.path.clone() });
                }
            }
            Event::Open(shown) => {
                self.shown = Some(shown);
                self.reread_history();
                if let Some(terminal) = self.live().and_then(|run| run.terminal.as_ref()) {
                    return Effect::Started(Some(terminal.term.widget_id().clone()));
                }
            }
            Event::Stop(id) => {
                if let Some(run) = self.runs.iter_mut().find(|run| run.id == id) {
                    // Closing the terminal hangs the run up: it cleans up
                    // after itself and writes its record.
                    run.terminal = None;
                    run.ended = true;
                    run.stopping = Some(now + STOPPING);
                    self.reread = 4;
                    self.stopped_in_batch(id);
                    self.settle(now);
                }
            }
            Event::StopBatch(id) => {
                let Some(batch) = self.batches.iter_mut().find(|batch| batch.id == id) else { return Effect::None };
                // Those that wait are given up first, so that stopping
                // one that runs does not start them.
                batch.state.stop_waiting();
                let running: Vec<u64> = (0..batch.items.len())
                    .filter(|index| batch.state.state(*index) == Some(State::Running))
                    .filter_map(|index| batch.items[index].run)
                    .collect();
                for item in &mut batch.items {
                    item.plan = None;
                }
                for run in running {
                    if let Some(run) = self.runs.iter_mut().find(|held| held.id == run) {
                        run.terminal = None;
                        run.ended = true;
                        run.stopping = Some(now + STOPPING);
                    }
                    self.stopped_in_batch(run);
                }
                self.reread = 4;
                self.settle(now);
            }
            Event::Again => {
                // A run recorded without its resource has no button to
                // press: nothing to do, and nothing to say.
                let Some((name, targets)) = self.again().ok().flatten() else { return Effect::None };
                let found = self.entries.iter().find(|entry| entry.is_usable() && entry.name() == name);
                let Some(automation) = found.and_then(|entry| entry.automation.clone().ok()) else {
                    return self.fail(format!("there is no automation named {name} any more"), now);
                };
                // Known only now: the automation may have changed since.
                if !targets.is_empty() && !automation.applies_to_all(&targets) {
                    return self.fail(format!("{name} no longer runs on what it ran on then"), now);
                }
                return self.begin(automation, targets, now);
            }
            Event::DismissToast(id) => self.toasts.dismiss(id),
            Event::HoverToast(id, hovered) => self.toasts.hover(id, hovered, now),
        }
        Effect::None
    }
}

/// An error as a sentence: its first line, with a capital and a full stop.
pub fn said(error: &str) -> String {
    let line = error.lines().next().unwrap_or_default().trim_end_matches('.');
    format!("{}.", plancia_ui::widget::sentence(line.to_string()))
}

/// A field of several lines for each input that takes them, holding the
/// value offered.
fn areas(inputs: &[Input]) -> BTreeMap<usize, text_editor::Content> {
    let several = |(_, input): &(usize, &Input)| input.param.kind == ParamType::Text;
    inputs
        .iter()
        .enumerate()
        .filter(several)
        .map(|(index, input)| (index, text_editor::Content::with_text(&input.value)))
        .collect()
}

/// The text of a field of several lines, without the line end the field
/// closes it with.
fn typed(area: &text_editor::Content) -> String {
    let text = area.text();
    text.strip_suffix('\n').map(str::to_string).unwrap_or(text)
}

/// Where and what an automation would run with these answers.
fn preview(
    automation: &Automation,
    target: Option<&Target>,
    context: &str,
    inputs: &[Input],
) -> Result<(String, String), String> {
    let values = inputs.iter().map(|input| (input.param.name.clone(), input.value.clone())).collect();
    automation.plan(target, context, &values).map(|plan| (plan.place(), plan.command_line()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = "\
name: Dump
appliesTo: [Pod]
mode: exec
params:
  - { name: file, default: \"/tmp/{{ resource.name }}.sql\" }
command: [dump, \"{{ params.file }}\"]
";

    fn pod(name: &str, containers: &[&str]) -> Target {
        Target {
            kind: "Pod".into(),
            name: name.into(),
            namespace: Some("shop".into()),
            containers: containers.iter().map(|c| c.to_string()).collect(),
            ..Target::default()
        }
    }

    /// The automations of a folder of the test with `DUMP` in it, and
    /// where the runs are recorded.
    fn library() -> (tempfile::TempDir, Automations, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("automations");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("dump.yaml"), DUMP).unwrap();
        let runs = dir.path().join("runs");
        let model = Automations::open(Some(root), Some(runs.clone()), "lab");
        (dir, model, runs)
    }

    /// What the process of a run does at its end: write the record, then
    /// go, which the terminal reports.
    fn end(model: &mut Automations, target: &str, code: i32) {
        let run = run_of(model, target);
        let plan = model.runs.iter().find(|held| held.id == run).unwrap().plan.clone();
        let mut record = Record::start(&plan, 10);
        record.ended = Some(12);
        record.exit_code = Some(code);
        record.write(plan.record.as_ref().unwrap()).unwrap();
        model.run_ended(run, 12);
    }

    fn running(model: &Automations) -> Vec<String> {
        let batch = &model.batches[0];
        (0..batch.items.len())
            .filter(|at| batch.state.state(*at) == Some(State::Running))
            .map(|at| batch.items[at].target.clone())
            .collect()
    }

    fn run_of(model: &Automations, target: &str) -> u64 {
        model.batches[0].items.iter().find(|item| item.target == target).and_then(|item| item.run).unwrap()
    }

    #[test]
    fn a_header_sorts_the_library() {
        let (dir, _, _) = library();
        let root = dir.path().join("automations");
        let local = "name: audit\ndescription: Lists what changed\nmode: local\ncommand: [audit]\n";
        let pod = "name: Backup\ndescription: Copies the data away\nappliesTo: [Pod]\nmode: exec\n\
                   command: [backup]\n";
        std::fs::write(root.join("audit.yaml"), local).unwrap();
        std::fs::write(root.join("backup.yaml"), pod).unwrap();
        std::fs::write(root.join("wrong.yaml"), "name: [").unwrap();
        let mut model = Automations::open(Some(root), None, "lab");
        let names = |model: &Automations| -> Vec<String> {
            (0..model.len()).map(|at| model.entry(at).unwrap().name()).collect()
        };
        let unsorted = names(&model);
        assert_eq!(unsorted.len(), 4);
        // By name, whatever its case; the editor stays on its automation.
        model.update(Event::Sort(0), 0);
        assert_eq!(names(&model), ["audit", "Backup", "Dump", "wrong.yaml"]);
        model.update(Event::Select(1), 0);
        model.update(Event::Sort(0), 0);
        assert_eq!(names(&model), ["wrong.yaml", "Dump", "Backup", "audit"]);
        assert!(model.is_selected(2) && !model.is_selected(1));
        // By how it runs: one that cannot be read has no mode, and is last.
        model.update(Event::Sort(1), 0);
        assert_eq!(names(&model), ["Backup", "Dump", "audit", "wrong.yaml"]);
        // By description: the one that is broken first, by its error.
        model.update(Event::Sort(4), 0);
        assert_eq!(names(&model)[0], "wrong.yaml");
        assert_eq!(names(&model)[1..3], ["Backup", "audit"]);
        // The filter keeps the order, and a third press gives it up.
        model.update(Event::Filter("a".into()), 0);
        assert_eq!(names(&model), ["wrong.yaml", "Backup", "audit"]);
        model.update(Event::Filter(String::new()), 0);
        model.update(Event::Sort(4), 0);
        model.update(Event::Sort(4), 0);
        assert_eq!((model.sort, names(&model)), (None, unsorted));
    }

    #[test]
    fn an_automation_on_several_resources_is_a_run_for_each_a_few_at_a_time() {
        let (_dir, mut model, runs) = library();
        let names: Vec<String> = (0..7).map(|at| format!("db-{at}")).collect();
        let mut targets: Vec<Target> = names.iter().map(|name| pod(name, &["postgres"])).collect();
        // One has no container to run in: it cannot be planned.
        targets[5].containers.clear();

        // On several it asks first, whatever the automation.
        assert_eq!(model.update(Event::RunOn("Dump".into(), targets.clone()), 10), Effect::None);
        let Some(Ask::Run { targets: asked, offered, preview, .. }) = &model.ask else { panic!("a question") };
        assert_eq!((asked.len(), offered.len()), (7, 1));
        assert_eq!(preview.as_ref().unwrap().1, "dump /tmp/db-0.sql", "the command of the first");
        assert!(model.runs.is_empty(), "nothing runs before the answer");

        // Confirmed: the batch is on screen, four run, the rest wait.
        assert_eq!(model.update(Event::Confirm, 10), Effect::Started(None));
        assert_eq!(model.batches.len(), 1);
        let id = model.batches[0].id.clone();
        assert_eq!((model.view, model.shown.clone()), (View::Runs, Some(Shown::Batch(id.clone()))));
        assert_eq!(batch::CONCURRENCY, 4);
        assert_eq!(running(&model), ["Pod shop/db-0", "Pod shop/db-1", "Pod shop/db-2", "Pod shop/db-3"]);
        assert_eq!(model.batches[0].state.summary().to_string(), "1 failed, 4 running, 2 waiting");
        // Each has its own plan, with its own default, its own record
        // and the batch they share.
        let commands: Vec<String> = model.runs.iter().rev().map(|run| run.plan.command_line()).collect();
        assert_eq!(commands, (0..4).map(|at| format!("dump /tmp/db-{at}.sql")).collect::<Vec<_>>());
        let records: BTreeSet<&PathBuf> = model.runs.iter().filter_map(|run| run.record.as_ref()).collect();
        assert_eq!(records.len(), 4, "no two runs share a record");
        assert!(model.runs.iter().all(|run| run.plan.batch.as_ref() == Some(&id)));
        assert_eq!(std::fs::read_dir(&runs).unwrap().count(), 4, "a plan file for each run that started");

        // The list: the head of the batch, then a line for each resource.
        let lines = model.run_lines();
        assert_eq!(lines.len(), 8);
        assert_eq!((lines[0].kind, lines[0].state), (LineKind::Batch(7), State::Running));
        assert_eq!(lines[0].target.as_deref(), Some("7 Pods"), "the kind is said once, on the head");
        assert_eq!(lines[1].member, Some((None, "db-0".to_string())), "one namespace: the name alone");
        assert_eq!(model.run_count(), 1, "a batch counts as one run");
        assert_eq!(model.open_batch(), Some(id.clone()));
        assert!(lines[1..].iter().all(|line| line.kind == LineKind::Member));
        let states: Vec<State> = lines[1..].iter().map(|line| line.state).collect();
        let (run, wait) = (State::Running, State::Waiting);
        assert_eq!(states, [run, run, run, run, wait, State::Failed, wait]);
        assert_eq!(lines[6].outcome, "Failed: the pod has no container to run in");
        assert_eq!(lines[6].shown, Shown::Unstarted(id.clone(), 5));
        assert_eq!(lines[5].outcome, "Waiting");

        // One fails: the others go on, and the next one starts.
        end(&mut model, "Pod shop/db-1", 3);
        assert_eq!(running(&model), ["Pod shop/db-0", "Pod shop/db-2", "Pod shop/db-3", "Pod shop/db-4"]);
        assert_eq!(model.batches[0].state.summary().to_string(), "2 failed, 4 running, 1 waiting");
        assert_eq!(model.batches[0].items[1].outcome.as_deref(), Some("Exited with 3"));
        // One succeeds: the last one starts, past the one that could not.
        end(&mut model, "Pod shop/db-0", 0);
        assert_eq!(running(&model), ["Pod shop/db-2", "Pod shop/db-3", "Pod shop/db-4", "Pod shop/db-6"]);
        // One is stopped by the user: it is stopped at once, not failed.
        let stopped = run_of(&model, "Pod shop/db-2");
        let _ = model.update(Event::Stop(stopped), 12);
        assert_eq!(model.batches[0].state.state(2), Some(State::Stopped));
        assert!(model.toasts.is_empty(), "not over yet: nothing is said");
        for target in ["Pod shop/db-3", "Pod shop/db-4", "Pod shop/db-6"] {
            end(&mut model, target, 0);
        }

        // Over: the summary is said once, as a failure since some failed.
        let batch = &model.batches[0];
        assert!(batch.state.is_done());
        assert_eq!(batch.state.summary().to_string(), "4 succeeded, 2 failed, 1 stopped");
        let said: Vec<_> = model.toasts.shown().iter().map(|toast| (toast.kind, toast.text.clone())).collect();
        assert_eq!(said, [(toast::Kind::Failure, "Dump on 7 Pods: 4 succeeded, 2 failed, 1 stopped.".to_string())]);
        model.tick(13);
        model.tick(14);
        assert_eq!(model.toasts.shown().len(), 1, "said once");
        // The run that was stopped has had its time to end.
        model.tick(12 + STOPPING);
        let (head, members) = model.shown_batch().unwrap();
        assert_eq!((head.state, head.outcome.as_str()), (State::Failed, "4 succeeded, 2 failed, 1 stopped"));
        let outcomes: Vec<&str> = members.iter().map(|line| line.outcome.as_str()).collect();
        assert_eq!(
            outcomes,
            [
                "Exited with 0",
                "Exited with 3",
                "Stopped",
                "Exited with 0",
                "Exited with 0",
                "Failed: the pod has no container to run in",
                "Exited with 0"
            ]
        );
        // A resource opens its own run.
        let _ = model.update(Event::Open(members[1].shown.clone()), 14);
        assert_eq!(model.past().map(|record| record.exit_code), Some(Some(3)));
    }

    #[test]
    fn a_field_of_several_lines_gives_its_text_to_the_command() {
        let (dir, mut model, _runs) = library();
        let query = "name: Query\nmode: local\nparams: [{name: query, type: text, default: select 1}]\n\
                     command: [psql, \"--command={{ params.query }}\"]\n";
        std::fs::write(dir.path().join("automations/query.yaml"), query).unwrap();
        let _ = model.update(Event::Reload, 10);
        let _ = model.update(Event::RunOn("Query".into(), Vec::new()), 10);
        let Some(Ask::Run { areas, .. }) = &model.ask else { panic!("it asks for the query") };
        assert_eq!(areas.get(&0).map(typed).as_deref(), Some("select 1"), "the field holds what is offered");

        // Typed at the end: a line end, then more.
        let edit =
            |text: &str| text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(text.to_string())));
        let _ = model.update(Event::Area(0, text_editor::Action::Move(text_editor::Motion::DocumentEnd)), 10);
        let Some(Ask::Run { offered, .. }) = &model.ask else { panic!() };
        assert!(offered.contains("query"), "moving the caret changes no value");
        let _ = model.update(Event::Area(0, edit(",\n  'it''s' as b;")), 10);
        let Some(Ask::Run { inputs, preview, offered, .. }) = &model.ask else { panic!() };
        assert_eq!(inputs[0].value, "select 1,\n  'it''s' as b;");
        assert!(!offered.contains("query"));
        assert!(preview.as_ref().is_ok_and(|(_, command)| command.contains("select 1,\n")), "{preview:?}");

        // A value set whole is in the field too.
        let _ = model.update(Event::Input(0, "select 2\nfrom t".into()), 10);
        let Some(Ask::Run { areas, .. }) = &model.ask else { panic!() };
        assert_eq!(areas.get(&0).map(typed).as_deref(), Some("select 2\nfrom t"));
        let _ = model.update(Event::Confirm, 10);
        assert_eq!(model.runs[0].plan.command, ["psql", "--command=select 2\nfrom t"]);
    }

    #[test]
    fn a_batch_of_the_history_is_listed_together_and_stop_all_gives_up_the_rest() {
        let (dir, mut model, runs) = library();
        let targets: Vec<Target> = (0..6).map(|at| pod(&format!("db-{at}"), &["postgres"])).collect();
        let _ = model.update(Event::RunOn("Dump".into(), targets), 10);
        // A typed value is the same for every resource.
        let _ = model.update(Event::Input(0, "/tmp/all.sql".into()), 10);
        let _ = model.update(Event::Confirm, 10);
        assert!(model.runs.iter().all(|run| run.plan.command_line() == "dump /tmp/all.sql"));
        let id = model.batches[0].id.clone();
        end(&mut model, "Pod shop/db-0", 0);
        assert_eq!(model.batches[0].state.summary().to_string(), "1 succeeded, 4 running, 1 waiting");

        // Stop all: what waits never starts, what runs is stopped.
        let _ = model.update(Event::StopBatch(id.clone()), 12);
        assert_eq!(model.batches[0].state.summary().to_string(), "1 succeeded, 5 stopped");
        assert_eq!(model.runs.len(), 5, "the one that waited was not started");
        assert!(model.runs.iter().all(|run| run.ended));
        let said: Vec<_> = model.toasts.shown().iter().map(|toast| toast.text.clone()).collect();
        assert_eq!(said, ["Dump on 6 Pods: 1 succeeded, 5 stopped."]);
        // The stopped runs record themselves a moment later.
        for run in model.runs.iter().filter(|run| run.plan.target.as_deref() != Some("Pod shop/db-0")) {
            let mut record = Record::start(&run.plan, 10);
            record.ended = Some(12);
            record.error = Some(history::STOPPED.to_string());
            record.write(run.record.as_ref().unwrap()).unwrap();
        }

        // Another day: the runs are in the history, under one head.
        let again = Automations::open(Some(dir.path().join("automations")), Some(runs), "lab");
        let lines = again.run_lines();
        assert_eq!(lines.len(), 6, "a head and the five that have a record");
        assert_eq!(lines[0].shown, Shown::Batch(id));
        assert_eq!((lines[0].kind, lines[0].outcome.as_str()), (LineKind::Batch(5), "1 succeeded, 4 stopped"));
        assert_eq!(lines[0].state, State::Stopped);
        let targets: Vec<_> = lines[1..].iter().map(|line| line.target.clone().unwrap()).collect();
        assert_eq!(targets, (0..5).map(|at| format!("Pod shop/db-{at}")).collect::<Vec<_>>(), "in their order");
        assert!(lines[1..].iter().all(|line| line.kind == LineKind::Member && matches!(line.shown, Shown::Past(_))));
    }

    #[test]
    fn a_batch_and_a_run_on_a_resource_run_again_on_the_same_resources() {
        let (dir, mut model, runs) = library();
        let targets: Vec<Target> = (0..3).map(|at| pod(&format!("db-{at}"), &["postgres"])).collect();
        let _ = model.update(Event::RunOn("Dump".into(), targets.clone()), 10);
        let _ = model.update(Event::Confirm, 10);
        for target in ["Pod shop/db-0", "Pod shop/db-1", "Pod shop/db-2"] {
            end(&mut model, target, 0);
        }
        // Again, from the head of the batch: the same resources, asked
        // first like any run on several.
        assert_eq!(model.update(Event::Again, 20), Effect::None);
        let Some(Ask::Run { targets: asked, .. }) = &model.ask else { panic!("a question") };
        assert_eq!(asked, &targets);
        let _ = model.update(Event::Confirm, 20);
        assert_eq!(model.batches.len(), 2);
        assert_eq!(model.batches[1].state.summary().to_string(), "3 running");
        let second = model.batches[1].id.clone();
        let _ = model.update(Event::StopBatch(second), 21);

        // Again, from one resource of it: that resource alone.
        let first = model.batches[0].id.clone();
        let _ = model.update(Event::Open(Shown::Batch(first.clone())), 22);
        let (_, members) = model.shown_batch().unwrap();
        let _ = model.update(Event::Open(members[1].shown.clone()), 22);
        let _ = model.update(Event::Again, 22);
        let Some(Ask::Run { targets: asked, .. }) = &model.ask else { panic!("a question: Dump has a parameter") };
        assert_eq!(asked, &targets[1..2]);
        let _ = model.update(Event::Cancel, 22);

        // Another day the batch is in the history, and runs again from
        // there on the resources it has a record for.
        let mut again = Automations::open(Some(dir.path().join("automations")), Some(runs.clone()), "lab");
        let _ = again.update(Event::Open(Shown::Batch(first)), 30);
        let _ = again.update(Event::Again, 30);
        let Some(Ask::Run { targets: asked, .. }) = &again.ask else { panic!("a question") };
        assert_eq!(asked, &targets);
        let _ = again.update(Event::Cancel, 30);

        let old = runs.join("000000000000001-dump.json");
        let mut record = history::list(&runs).pop().unwrap().1;
        record.resource = None;
        record.batch = None;
        record.write(&old).unwrap();
        again.reload();
        // A record from before resources were kept whole cannot be run
        // again from here: the button is disabled, and should the event
        // come all the same nothing happens and nothing is said.
        let _ = again.update(Event::Open(Shown::Past(old)), 31);
        assert_eq!(again.again(), Err(NoResource));
        assert_eq!(again.update(Event::Again, 31), Effect::None);
        assert!(again.ask.is_none() && again.toasts.is_empty());
        // The same for a batch of which no record has its resource.
        for (path, mut record) in history::list(&runs) {
            record.resource = None;
            record.write(&path).unwrap();
        }
        again.reload();
        let head = again.run_lines().into_iter().find(|line| matches!(line.kind, LineKind::Batch(_))).unwrap();
        let _ = again.update(Event::Open(head.shown), 32);
        assert_eq!(again.again(), Err(NoResource));
        assert_eq!(again.update(Event::Again, 32), Effect::None);
        assert!(again.toasts.is_empty());

        // An automation that changed since: known only on the press, so
        // the button stays and the reason is said.
        let (_dir, mut model, _runs) = library();
        let _ = model.update(Event::RunOn("Dump".into(), vec![pod("db-0", &["postgres"])]), 40);
        let _ = model.update(Event::Confirm, 40);
        let root = model.root.clone().unwrap();
        std::fs::write(
            root.join("dump.yaml"),
            DUMP.replace("appliesTo: [Pod]", "appliesTo: [Pod]\nmatchLabels: { tier: db }"),
        )
        .unwrap();
        model.reload();
        assert!(model.again().is_ok());
        let _ = model.update(Event::Again, 41);
        assert_eq!(model.toasts.shown().last().unwrap().text, "Dump no longer runs on what it ran on then.");
    }

    #[test]
    fn the_lines_of_a_batch_name_their_resources_as_briefly_as_they_can() {
        let (_dir, mut model, _runs) = library();
        // Two namespaces: the namespace is said, before the name.
        let mut targets: Vec<Target> = (0..3).map(|at| pod(&format!("db-{at}"), &["postgres"])).collect();
        targets[2].namespace = Some("billing".into());
        let _ = model.update(Event::RunOn("Dump".into(), targets), 10);
        let _ = model.update(Event::Confirm, 10);
        let lines = model.run_lines();
        assert_eq!(lines[0].target.as_deref(), Some("3 Pods"));
        let members: Vec<_> = lines[1..].iter().map(|line| line.member.clone().unwrap()).collect();
        assert_eq!(members[0], (Some("shop".to_string()), "db-0".to_string()));
        assert_eq!(members[2], (Some("billing".to_string()), "db-2".to_string()));
        // The words a record keeps of its resource, taken apart.
        assert_eq!(resource_words("Pod shop/web-1"), ("Pod", Some("shop"), "web-1"));
        assert_eq!(resource_words("Node worker-2"), ("Node", None, "worker-2"));
        // Kinds that differ are resources; one kind is named, in the plural.
        assert_eq!(batch_on(["Pod shop/a", "Deployment shop/b"]), "2 resources");
        assert_eq!(batch_on(["Node a", "Node b", "Node c"]), "3 Nodes");
        assert_eq!(counted(1, "Pod"), "1 Pod");
        assert_eq!(counted(2, "Ingress"), "2 Ingresses");
        assert_eq!(counted(3, "NetworkPolicy"), "3 NetworkPolicies");
        assert_eq!(counted(4, "Gateway"), "4 Gateways");
        // A second batch and a run by itself: three runs, however many lines.
        let _ =
            model.update(Event::RunOn("Dump".into(), vec![pod("db-7", &["postgres"]), pod("db-8", &["postgres"])]), 11);
        let _ = model.update(Event::Confirm, 11);
        let _ = model.update(Event::RunOn("Dump".into(), vec![pod("db-9", &["postgres"])]), 12);
        let _ = model.update(Event::Confirm, 12);
        assert_eq!((model.run_count(), model.run_lines().len()), (3, 8));
        // The run by itself is on screen: no batch shows its resources.
        assert_eq!(model.open_batch(), None);
        // One resource of a batch is on screen: its batch is the open one.
        let second = model.batches[1].id.clone();
        let member = model.run_lines().into_iter().find(|line| line.member.as_ref().is_some_and(|m| m.1 == "db-8"));
        let _ = model.update(Event::Open(member.unwrap().shown), 13);
        assert_eq!(model.open_batch(), Some(second));
    }

    #[test]
    fn a_run_is_stopping_between_stop_and_its_end() {
        let (_dir, mut model, _runs) = library();
        let _ = model.update(Event::RunOn("Dump".into(), vec![pod("db-0", &["postgres"])]), 10);
        let _ = model.update(Event::Confirm, 10);
        let run = model.runs[0].id;
        let line = |model: &Automations| model.run_lines().remove(0);
        assert_eq!((line(&model).outcome.as_str(), line(&model).stopping), ("Running", false));

        // Stop: it is stopping, which is still something under way.
        let _ = model.update(Event::Stop(run), 20);
        assert!(model.is_stopping(&model.runs[0]));
        assert_eq!(
            (line(&model).outcome.as_str(), line(&model).state, line(&model).stopping),
            ("Stopping", State::Running, true)
        );
        // It records its end: stopped.
        let plan = model.runs[0].plan.clone();
        let mut record = Record::start(&plan, 10);
        record.ended = Some(22);
        record.error = Some(history::STOPPED.to_string());
        record.write(plan.record.as_ref().unwrap()).unwrap();
        model.tick(22);
        assert_eq!(
            (line(&model).outcome.as_str(), line(&model).state, line(&model).stopping),
            ("Stopped", State::Stopped, false)
        );

        // One that never records its end is stopped all the same, after
        // the time it is given.
        let _ = model.update(Event::RunOn("Dump".into(), vec![pod("db-1", &["postgres"])]), 30);
        let _ = model.update(Event::Confirm, 30);
        let run = model.runs[0].id;
        let _ = model.update(Event::Stop(run), 31);
        model.tick(31 + STOPPING - 1);
        assert!(line(&model).stopping);
        model.tick(31 + STOPPING);
        assert_eq!(
            (line(&model).outcome.as_str(), line(&model).state, line(&model).stopping),
            ("Ended", State::Stopped, false)
        );

        // In a batch: the stopped run is stopping, and so is the head,
        // while the summary already counts it as stopped.
        let targets: Vec<Target> = (0..2).map(|at| pod(&format!("db-{at}"), &["postgres"])).collect();
        let _ = model.update(Event::RunOn("Dump".into(), targets), 50);
        let _ = model.update(Event::Confirm, 50);
        let id = model.batches[0].id.clone();
        let _ = model.update(Event::StopBatch(id), 51);
        let (head, members) = model.shown_batch().unwrap();
        assert!(head.stopping && head.state == State::Running);
        assert_eq!(head.outcome, "2 stopped");
        assert!(members.iter().all(|line| line.stopping && line.outcome == "Stopping"));
        model.tick(51 + STOPPING);
        let (head, members) = model.shown_batch().unwrap();
        assert!(!head.stopping && head.state == State::Stopped);
        assert!(members.iter().all(|line| !line.stopping && line.outcome == "Stopped"));
    }

    #[test]
    fn the_settings_say_how_many_run_at_a_time() {
        let (_dir, mut model, _runs) = library();
        assert_eq!(model.limit, 4, "the default");
        model.set_limit(2, 10);
        let targets: Vec<Target> = (0..6).map(|at| pod(&format!("db-{at}"), &["postgres"])).collect();
        let _ = model.update(Event::RunOn("Dump".into(), targets), 10);
        let _ = model.update(Event::Confirm, 10);
        assert_eq!(running(&model), ["Pod shop/db-0", "Pod shop/db-1"]);
        // Changed while it runs: more start at once.
        model.set_limit(5, 11);
        assert_eq!(running(&model).len(), 5);
        // Fewer: what runs goes on, and the last waits until there is room.
        model.set_limit(1, 12);
        end(&mut model, "Pod shop/db-0", 0);
        assert_eq!(running(&model).len(), 4);
        assert_eq!(model.batches[0].state.summary().to_string(), "1 succeeded, 4 running, 1 waiting");
        // A number out of range is brought within it.
        model.set_limit(0, 13);
        assert_eq!(model.limit, 1);
        model.set_limit(500, 13);
        assert_eq!(model.limit, batch::MOST);
        assert_eq!(model.batches[0].state.summary().to_string(), "1 succeeded, 5 running");
    }

    #[test]
    fn a_protected_cluster_always_asks_and_a_read_only_one_runs_nothing() {
        const TOP: &str = "name: Top\nappliesTo: [Pod]\nmode: exec\ncommand: [top]\n";
        let (dir, mut model, _runs) = library();
        std::fs::write(dir.path().join("automations/top.yaml"), TOP).unwrap();
        model.reload();
        let target = || vec![pod("db-0", &["postgres"])];
        // Top asks nothing: on a cluster like any other it runs at once.
        assert!(matches!(model.update(Event::RunOn("Top".into(), target()), 10), Effect::Started(_)));
        assert_eq!(model.runs.len(), 1);

        // Protected, every run is a question.
        model.protect.name = Some("lab".into());
        assert_eq!(model.update(Event::RunOn("Top".into(), target()), 20), Effect::None);
        assert!(matches!(model.ask, Some(Ask::Run { .. })));
        assert_eq!(model.runs.len(), 1, "not started yet");
        let _ = model.update(Event::Cancel, 20);

        // Read-only: nothing is asked and nothing starts.
        model.protect = crate::protect::Protection { name: None, read_only: true };
        assert_eq!(model.update(Event::RunOn("Top".into(), target()), 30), Effect::None);
        assert!(model.ask.is_none());
        assert_eq!(model.runs.len(), 1);
        assert!(model.toasts.shown().last().unwrap().text.contains("read-only in Plancia"));

        // The page was not told (a button that was missed), but the gate
        // is shut: the run is refused where it would start.
        model.protect = Default::default();
        model.gate.set_read_only(true);
        assert_eq!(model.update(Event::RunOn("Top".into(), target()), 40), Effect::None);
        assert_eq!(model.runs.len(), 1);
        let refused = &model.toasts.shown().last().unwrap().text;
        assert!(refused.contains("Could not run Top") && refused.contains("read-only in Plancia"), "{refused}");
        // A batch too: each of its runs asks the gate.
        let _ =
            model.update(Event::RunOn("Top".into(), vec![pod("db-0", &["postgres"]), pod("db-1", &["postgres"])]), 50);
        let _ = model.update(Event::Confirm, 50);
        assert_eq!(model.runs.len(), 1, "no run of the batch started");
        model.gate.set_read_only(false);
        assert!(matches!(model.update(Event::RunOn("Top".into(), target()), 60), Effect::Started(_)));
    }

    #[test]
    fn one_resource_runs_as_before_and_a_selection_must_match_whole() {
        let (_dir, mut model, _runs) = library();
        // One resource: the question of the automation, then one run.
        let _ = model.update(Event::RunOn("Dump".into(), vec![pod("db-0", &["postgres"])]), 10);
        assert!(matches!(model.update(Event::Confirm, 10), Effect::Started(_)));
        assert!(model.batches.is_empty());
        assert_eq!(model.runs[0].plan.batch, None);
        assert_eq!(model.shown, Some(Shown::Live(model.runs[0].id)));
        assert_eq!(model.run_lines().iter().map(|line| line.kind).collect::<Vec<_>>(), [LineKind::Run]);

        // A selection with something it does not apply to is refused.
        let service = Target { kind: "Service".into(), name: "db".into(), ..Target::default() };
        let _ = model.update(Event::RunOn("Dump".into(), vec![pod("db-1", &["postgres"]), service]), 10);
        assert!(model.ask.is_none());
        assert_eq!(model.toasts.shown().last().unwrap().text, "Dump does not run on everything selected.");
        assert_eq!(model.runs.len(), 1);
    }
}
