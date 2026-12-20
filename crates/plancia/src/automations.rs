//! The Automations section of a cluster tab: the library of automations
//! available in the cluster, the editor of one, and the runs.
//!
//! Automations are YAML files (`plancia-automation` reads them); this is
//! what the user does with them: write, copy to another cluster or to all,
//! delete, and run. A run is a terminal that runs Plancia itself with
//! `--run-plan`; when it ends its record is read from the history.
//! Unlike the other sections this one lives as long as its tab, so that a
//! run goes on while the user looks elsewhere.

use std::collections::BTreeMap;
use std::path::PathBuf;

use iced::widget::text_editor;
use plancia_automation::history::{self, Record};
use plancia_automation::library::{self, Entry, Scope};
use plancia_automation::{Automation, Input, Plan, Target};
use plancia_ui::confirm::Confirm;
use plancia_ui::toast::{self, Toasts};

use crate::browser::Terminal;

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
    pub content: text_editor::Content,
    /// The text as it is in the file.
    saved: String,
    /// What is wrong with the text, when something is.
    pub error: Option<String>,
}

impl Editor {
    fn new(path: Option<PathBuf>, scope: Scope, text: &str) -> Self {
        let saved = if path.is_some() { text.to_string() } else { String::new() };
        let error = Automation::parse(text).err();
        Self { path, scope, content: text_editor::Content::with_text(text), saved, error }
    }

    pub fn text(&self) -> String {
        let mut text = self.content.text();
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
}

/// The run on screen in the Runs view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    Live(u64),
    Past(PathBuf),
}

/// A line of the list of runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunLine {
    pub shown: Shown,
    pub automation: String,
    pub target: Option<String>,
    pub started: i64,
    /// "Running", "Exited with 0"...
    pub outcome: String,
    /// `None` while it runs.
    pub succeeded: Option<bool>,
}

/// A question before something is done.
#[derive(Debug)]
pub enum Ask {
    /// The values an automation asks for, and the command they give.
    Run {
        automation: Box<Automation>,
        target: Option<Target>,
        inputs: Vec<Input>,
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

#[derive(Debug, Clone)]
pub enum Event {
    Filter(String),
    Show(View),
    /// The automation at this position of the list was pressed.
    Select(usize),
    Close,
    New,
    /// Make a new automation from the YAML on the clipboard.
    Paste,
    Pasted(Option<String>),
    Edit(text_editor::Action),
    Save,
    Revert,
    /// Read the folders again.
    Reload,
    /// Run the selected automation, which needs no resource.
    Run,
    /// Run the automation of this name on a resource.
    RunOn(String, Target),
    /// A value typed or chosen in the question before a run.
    Input(usize, String),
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
    /// Run again what the shown run ran, on the same resource.
    Again,
    DismissToast(u64),
    HoverToast(u64, bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    Copy(String),
    ReadClipboard,
    /// A run started: show the section, and give its terminal the keyboard.
    Started(Option<iced::widget::Id>),
    FocusEditor,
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
    pub view: View,
    pub editor: Option<Editor>,
    pub ask: Option<Ask>,
    pub runs: Vec<Run>,
    history: Vec<(PathBuf, Record)>,
    pub shown: Option<Shown>,
    /// What the shown run of the history wrote: its last lines.
    pub output: String,
    pub toasts: Toasts,
    /// Ticks left in which the history is read again: a run that was
    /// stopped writes its record a moment later.
    reread: u8,
    next_run: u64,
}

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
            view: View::Library,
            editor: None,
            ask: None,
            runs: Vec::new(),
            history: Vec::new(),
            shown: None,
            output: String::new(),
            toasts: Toasts::default(),
            reread: 0,
            next_run: 1,
        };
        automations.reload();
        automations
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
        self.output = match &self.shown {
            Some(Shown::Past(path)) => self
                .history
                .iter()
                .find(|(held, _)| held == path)
                .map(|(_, record)| last_lines(&record.output, SHOWN_LINES))
                .unwrap_or_default(),
            _ => String::new(),
        };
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
    }

    /// How many automations the filter lets through.
    pub fn len(&self) -> usize {
        self.shown_entries.len()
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

    /// The runs, the newest first: those of this tab, then the history.
    pub fn run_lines(&self) -> Vec<RunLine> {
        let live = self.runs.iter().map(|run| {
            let record = self.record_of(run);
            RunLine {
                shown: Shown::Live(run.id),
                automation: run.plan.automation.clone(),
                target: run.plan.target.clone(),
                started: run.started,
                outcome: match record {
                    Some(record) => record.outcome(),
                    None => if run.ended { "Ended" } else { "Running" }.to_string(),
                },
                succeeded: record.map(Record::succeeded),
            }
        });
        let own: Vec<&PathBuf> = self.runs.iter().filter_map(|run| run.record.as_ref()).collect();
        let past = self.history.iter().filter(|(path, _)| !own.contains(&path)).map(|(path, record)| RunLine {
            shown: Shown::Past(path.clone()),
            automation: record.automation.clone(),
            target: record.target.clone(),
            started: record.started,
            outcome: record.outcome(),
            succeeded: Some(record.succeeded()),
        });
        live.chain(past).collect()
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
        self.toasts.tick(now);
        if self.reread > 0 {
            self.reread -= 1;
            self.reread_history();
        }
    }

    /// Whether the terminal with this id is the one of a run.
    pub fn owns_terminal(&self, id: u64) -> bool {
        self.terminals().any(|terminal| terminal.term.id == id)
    }

    /// Something happened in the terminal of a run: a key, output, a
    /// resize, the end of the run.
    pub fn terminal_event(&mut self, event: iced_term::Event) {
        let iced_term::Event::BackendCall(id, command) = event;
        let Some(run) = self.runs.iter_mut().find(|run| run.terminal.as_ref().is_some_and(|t| t.term.id == id)) else {
            return;
        };
        let Some(terminal) = &mut run.terminal else { return };
        if terminal.term.handle(iced_term::Command::ProxyToBackend(command)) == iced_term::actions::Action::Shutdown {
            terminal.ended = true;
            run.ended = true;
            self.reread = 2;
        }
    }

    fn fail(&mut self, error: String, now: i64) -> Effect {
        self.toasts.push(toast::Kind::Failure, said(&error), now);
        Effect::None
    }

    /// Start a run of a plan.
    fn start(&mut self, mut plan: Plan, now: i64) -> Effect {
        let id = self.next_run;
        self.next_run += 1;
        let millis = now_millis();
        let dir = self.runs_dir.clone().unwrap_or_else(std::env::temp_dir);
        plan.record = self.runs_dir.as_deref().map(|dir| history::path_for(dir, &plan.automation, millis));
        // The plan goes to the run in a file that the run removes.
        let file = dir.join(format!("{millis}-{}-{id}.plan", std::process::id()));
        let written = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&file, serde_json::to_string(&plan).unwrap_or_default()));
        if let Err(error) = written {
            return self.fail(format!("cannot write {}: {error}", file.display()), now);
        }
        let terminal = Terminal::start(vec!["--run-plan".to_string(), file.to_string_lossy().into_owned()]);
        let focus = terminal.as_ref().map(|terminal| terminal.term.widget_id().clone());
        let record = plan.record.clone();
        self.runs.insert(0, Run { id, plan, record, terminal, ended: false, started: now });
        self.view = View::Runs;
        self.shown = Some(Shown::Live(id));
        self.output.clear();
        Effect::Started(focus)
    }

    /// Run an automation on a resource, or on none: at once when it asks
    /// nothing, else after the question.
    fn begin(&mut self, automation: Automation, target: Option<Target>, now: i64) -> Effect {
        let inputs = match automation.inputs(target.as_ref(), &self.context) {
            Ok(inputs) => inputs,
            Err(error) => return self.fail(error, now),
        };
        if automation.asks(&inputs) {
            let preview = preview(&automation, target.as_ref(), &self.context, &inputs);
            self.ask = Some(Ask::Run { automation: Box::new(automation), target, inputs, preview });
            return Effect::None;
        }
        match automation.plan(target.as_ref(), &self.context, &BTreeMap::new()) {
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
        match event {
            Event::Filter(filter) => {
                self.filter = filter;
                self.refilter();
            }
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
            Event::Edit(action) => {
                if let Some(editor) = &mut self.editor {
                    let edits = action.is_edit();
                    editor.content.perform(action);
                    if edits {
                        editor.error = Automation::parse(&editor.text()).err();
                    }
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
                return self.begin(automation, None, now);
            }
            Event::RunOn(name, target) => {
                let found = self.entries.iter().find(|entry| entry.is_usable() && entry.name() == name);
                let Some(automation) = found.and_then(|entry| entry.automation.clone().ok()) else {
                    return self.fail(format!("there is no automation named {name}"), now);
                };
                return self.begin(automation, Some(target), now);
            }
            Event::Input(index, value) => {
                if let Some(Ask::Run { automation, target, inputs, preview: shown }) = &mut self.ask
                    && let Some(input) = inputs.get_mut(index)
                {
                    input.value = value;
                    *shown = preview(automation, target.as_ref(), &self.context, inputs);
                }
            }
            Event::Cancel => self.ask = None,
            Event::Confirm => match self.ask.take() {
                Some(Ask::Run { automation, target, inputs, preview }) => {
                    let values = inputs.iter().map(|input| (input.param.name.clone(), input.value.clone())).collect();
                    match automation.plan(target.as_ref(), &self.context, &values) {
                        Ok(plan) => return self.start(plan, now),
                        // The question stays, with what is wrong in it.
                        Err(_) => self.ask = Some(Ask::Run { automation, target, inputs, preview }),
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
                    self.reread = 4;
                }
            }
            Event::Again => {
                let name = match (self.live(), self.past()) {
                    (Some(run), _) => run.plan.automation.clone(),
                    (None, Some(record)) => record.automation.clone(),
                    _ => return Effect::None,
                };
                let found = self.entries.iter().find(|entry| entry.is_usable() && entry.name() == name);
                match found.and_then(|entry| entry.automation.clone().ok()) {
                    Some(automation) if automation.is_free() => return self.begin(automation, None, now),
                    Some(_) => {
                        return self.fail(format!("{name} runs on a resource: start it from the resource's menu"), now);
                    }
                    None => return self.fail(format!("there is no automation named {name} any more"), now),
                }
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
