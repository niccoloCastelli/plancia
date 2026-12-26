//! The port-forwards of a cluster: the ones saved for it in the settings
//! and the ones that run, for as long as its tab is open.
//!
//! A forward is started from the side panel of a pod or a Service, or
//! from the Port forwards view, which lists them all. A saved forward
//! with autostart on starts by itself when the cluster connects, and so
//! does one that was running when the connection was made again. Running
//! forwards look after themselves in `plancia-core`: this model shows how
//! each stands and says so in toasts.
//!
//! The model touches neither the cluster nor the settings file: it
//! answers what happened with an [`Effect`] for the app to carry out,
//! and raises `unsaved` when what is kept in the settings changed.

use plancia_core::forward::{Scheme, Status, Target, TargetKind};
use plancia_core::{CellValue, Forward, Level, SavedForward, sort};
use plancia_ui::confirm::Confirm;
use plancia_ui::table::Sort;
use plancia_ui::toast::{self, Toasts};

/// How a forward of the list stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Not running: saved, and stopped or not started yet.
    Stopped,
    /// Asked for; the local port is being taken, or the pod looked for.
    Starting,
    /// Connections are carried to this pod.
    Active { pod: String },
    /// It lost its pod, or found none, for this reason; it tries again by
    /// itself.
    Retrying { reason: String, attempt: u32 },
    /// It could not start, for this reason, and does not try again.
    Failed(String),
}

impl State {
    /// Whether the forward holds its local port.
    pub fn is_running(&self) -> bool {
        matches!(self, State::Starting | State::Active { .. } | State::Retrying { .. })
    }

    /// How it stands, in the vocabulary of every screen.
    pub fn level(&self) -> Level {
        match self {
            State::Stopped => Level::Inactive,
            State::Starting => Level::Progress,
            State::Active { .. } => Level::Ok,
            State::Retrying { .. } => Level::Warning,
            State::Failed(_) => Level::Error,
        }
    }

    /// The word of the Status column.
    pub fn word(&self) -> &'static str {
        match self {
            State::Stopped => "Stopped",
            State::Starting => "Starting",
            State::Active { .. } => "Active",
            State::Retrying { .. } => "Retrying",
            State::Failed(_) => "Failed",
        }
    }
}

/// One forward of the list.
#[derive(Debug, Clone)]
pub struct Entry {
    /// Its name for as long as the tab is open.
    pub id: u64,
    pub spec: SavedForward,
    /// Whether it is kept in the settings.
    pub saved: bool,
    pub state: State,
    /// The local port it holds while it runs.
    pub local: Option<u16>,
    /// The running forward; dropping it stops it.
    forward: Option<Forward>,
    /// Counts its starts: what an earlier one reports is ignored.
    run: u64,
    /// It started by itself: its success is not announced.
    quiet: bool,
    /// It was running when the cluster was disconnected, and starts
    /// again with the next connection.
    resume: bool,
    /// The toast that says it lost its pod, replaced when it has one again.
    lost: Option<u64>,
}

impl Entry {
    /// What the list calls it: its label, or the name of its target.
    pub fn name(&self) -> &str {
        if self.spec.label.is_empty() { &self.spec.target.name } else { &self.spec.label }
    }

    /// `localhost:8080` while it runs; the fixed port it would take
    /// otherwise, or nothing for any free port.
    pub fn address(&self) -> Option<String> {
        self.local.or(self.spec.local).map(|port| format!("localhost:{port}"))
    }

    /// The address a browser opens, while it runs.
    pub fn url(&self) -> Option<String> {
        self.local.filter(|_| self.state.is_running()).map(|port| self.spec.scheme.url(port))
    }

    /// The number of its current start.
    #[cfg(test)]
    pub fn run(&self) -> u64 {
        self.run
    }

    /// What the Target column says: `Service shop/web`.
    pub fn target_words(&self) -> String {
        let target = &self.spec.target;
        format!("{} {}/{}", target.kind.word(), target.namespace, target.name)
    }

    /// What the On connect column says.
    pub fn starts(&self) -> &'static str {
        match (self.saved, self.spec.autostart) {
            (false, _) => "Not saved",
            (true, true) => "Starts",
            (true, false) => "Manual",
        }
    }

    /// What the Detail column says: the pod a Service is reached
    /// through, or why the forward waits or failed.
    pub fn detail(&self) -> String {
        match &self.state {
            State::Active { pod } if *pod != self.spec.target.name => format!("Through pod {pod}"),
            State::Retrying { reason, attempt } => {
                plancia_ui::widget::sentence(format!("{reason}; trying again (attempt {attempt})"))
            }
            State::Failed(reason) => plancia_ui::widget::sentence(reason.clone()),
            _ => String::new(),
        }
    }

    /// What the forward is worth in a column of the list, for sorting
    /// by it: the columns are Name, Target, Port, Local address, Status,
    /// On connect and Detail.
    fn sort_key(&self, column: usize) -> CellValue {
        match column {
            0 => sort::text(self.name()),
            1 => sort::text(&self.target_words()),
            2 => CellValue::Number(i64::from(self.spec.port)),
            // Any free port has no address yet: after those that have.
            3 => self.local.or(self.spec.local).map_or(CellValue::Empty, |port| CellValue::Number(i64::from(port))),
            4 => sort::status(Some((self.state.level(), self.state.word()))),
            5 => sort::text(self.starts()),
            6 => sort::text(&self.detail()),
            _ => CellValue::Empty,
        }
    }

    /// `web-0:8080`: where it leads, briefly.
    fn place(&self) -> String {
        format!("{}:{}", self.spec.target.name, self.spec.port)
    }
}

/// The fields of the dialog that edits a forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub id: u64,
    /// `Service shop/web, port 80`.
    pub place: String,
    pub label: String,
    /// The local port as typed; empty for any free port.
    pub local: String,
    pub scheme: Scheme,
    pub autostart: bool,
}

impl Draft {
    /// The local port typed: `Ok(None)` for any free port, or what is
    /// wrong with it.
    pub fn local_port(&self) -> Result<Option<u16>, &'static str> {
        match self.local.trim() {
            "" => Ok(None),
            typed => match typed.parse::<u16>() {
                Ok(port) if port > 0 => Ok(Some(port)),
                _ => Err("A port is a number from 1 to 65535."),
            },
        }
    }
}

/// A dialog of the Port forwards view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Edit(Draft),
    Delete { id: u64, ask: Confirm },
}

/// What the user did, or what a forward reported.
#[derive(Debug, Clone)]
pub enum Event {
    /// Forward a port of this target, from its side panel: the port and
    /// the name it was declared with.
    Forward(Target, u16, String),
    Start(u64),
    Stop(u64),
    /// Start it if it does not run, stop it if it does.
    Toggle(u64),
    /// Open its local address in the browser.
    Open(u64),
    /// Copy its local address.
    Copy(u64),
    /// Keep it in the settings.
    Save(u64),
    /// Open the dialog that edits it.
    Edit(u64),
    /// Forget it, after a question when it is saved.
    Delete(u64),
    /// A row of the list was pressed, by position.
    Select(usize),
    /// The header of a column was pressed: sort by it.
    Sort(usize),
    /// The table was scrolled to this offset.
    Scrolled(f32),
    /// Move the selection by this many rows.
    Step(i32),
    // The dialog.
    Label(String),
    Local(String),
    Scheme(Scheme),
    Autostart(bool),
    Cancel,
    Confirm,
    /// A start was answered: the forward, or why there is none.
    Started(u64, u64, Result<Forward, String>),
    /// A running forward changed.
    Status(u64, u64, Status),
    /// The browser was asked to open an address, and could not be.
    NotOpened(String),
}

/// What the app is to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    /// Start the forward `id`, of start number `run`, on this local port
    /// (0 for any free one).
    Start {
        id: u64,
        run: u64,
        target: Target,
        port: u16,
        local: u16,
    },
    /// Report every change of this forward as [`Event::Status`].
    Follow(u64, u64, Forward),
    /// Open this address in the browser.
    Open(String),
    Copy(String),
}

/// The port-forwards of one cluster.
#[derive(Debug, Default)]
pub struct Forwards {
    pub entries: Vec<Entry>,
    /// The column the list is sorted by; in the order the forwards were
    /// made in without one. `entries` keeps that order either way: it is
    /// the one the settings keep.
    pub sort: Option<Sort>,
    /// How far the table is scrolled, as it reports: what it goes back
    /// to when the page around it changes.
    pub offset: f32,
    /// The selected row of the view, by id.
    pub selected: Option<u64>,
    pub ask: Option<Ask>,
    /// What is kept in the settings changed and is to be written.
    pub unsaved: bool,
    connected: bool,
    next: u64,
}

impl Forwards {
    /// The forwards of a cluster as they were saved, none running.
    pub fn open(saved: &[SavedForward]) -> Self {
        let mut forwards = Self::default();
        for spec in saved {
            forwards.add(spec.clone(), true);
        }
        forwards
    }

    fn add(&mut self, spec: SavedForward, saved: bool) -> u64 {
        let id = self.next;
        self.next += 1;
        self.entries.push(Entry {
            id,
            spec,
            saved,
            state: State::Stopped,
            local: None,
            forward: None,
            run: 0,
            quiet: false,
            resume: false,
            lost: None,
        });
        id
    }

    /// What is to be kept in the settings, in the order of the list.
    pub fn saved(&self) -> Vec<SavedForward> {
        self.entries.iter().filter(|entry| entry.saved).map(|entry| entry.spec.clone()).collect()
    }

    /// The id the next forward added to the list gets.
    #[cfg(feature = "screenshot")]
    pub fn next_id(&self) -> u64 {
        self.next
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    pub fn entry(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// The forward to this port of this target, if the list has one.
    pub fn find(&self, target: &Target, port: u16) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.spec.is(target, port))
    }

    /// The forwards that hold a local port now.
    pub fn running(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|entry| entry.state.is_running())
    }

    /// The forward the buttons of the view act on: the row that was
    /// chosen, or the first one while none was.
    pub fn selected_entry(&self) -> Option<&Entry> {
        self.selected.and_then(|id| self.entry(id)).or_else(|| self.listed().first().copied())
    }

    /// The forwards as the list shows them: in the order of the sorted
    /// column, or as they were made.
    pub fn listed(&self) -> Vec<&Entry> {
        let mut listed: Vec<&Entry> = self.entries.iter().collect();
        crate::sorting::rows(
            &mut listed,
            self.sort,
            |entry, column| entry.sort_key(column),
            |entry| entry.name().to_string(),
        );
        listed
    }

    /// The row of the list the selected forward is on.
    pub fn selected_position(&self) -> Option<usize> {
        let id = self.selected_entry()?.id;
        self.listed().iter().position(|entry| entry.id == id)
    }

    fn entry_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.id == id)
    }

    /// Start `id`. `quiet` for a start nobody asked for just now.
    fn begin(&mut self, id: u64, quiet: bool) -> Effect {
        let Some(entry) = self.entry_mut(id).filter(|entry| !entry.state.is_running()) else { return Effect::None };
        entry.run += 1;
        entry.state = State::Starting;
        entry.forward = None;
        entry.local = None;
        entry.quiet = quiet;
        entry.resume = false;
        Effect::Start {
            id,
            run: entry.run,
            target: entry.spec.target.clone(),
            port: entry.spec.port,
            local: entry.spec.local.unwrap_or(0),
        }
    }

    /// Stop `id` without a word; a forward that was not saved leaves the
    /// list. Returns the address it was on.
    fn halt(&mut self, id: u64) -> Option<String> {
        let entry = self.entry_mut(id)?;
        let address = entry.local.map(|port| format!("localhost:{port}"));
        entry.run += 1;
        entry.forward = None;
        entry.local = None;
        entry.state = State::Stopped;
        entry.resume = false;
        if !entry.saved {
            self.remove(id);
        }
        address
    }

    fn remove(&mut self, id: u64) {
        let at = self.listed().iter().position(|entry| entry.id == id);
        self.entries.retain(|entry| entry.id != id);
        if self.selected == Some(id) {
            // The row that took its place, else the one before.
            let listed = self.listed();
            let next = at.and_then(|at| listed.get(at).or(at.checked_sub(1).and_then(|at| listed.get(at))));
            self.selected = next.map(|entry| entry.id);
        }
    }

    /// The cluster connected: start the saved forwards with autostart on
    /// and those that ran when it was disconnected.
    pub fn connected(&mut self, toasts: &mut Toasts, now: i64) -> Vec<Effect> {
        self.connected = true;
        let due: Vec<u64> = self
            .entries
            .iter()
            .filter(|entry| entry.resume || (entry.saved && entry.spec.autostart))
            .map(|entry| entry.id)
            .collect();
        let effects: Vec<Effect> =
            due.into_iter().map(|id| self.begin(id, true)).filter(|effect| *effect != Effect::None).collect();
        let said = match effects.len() {
            0 => return effects,
            1 => "Starting 1 port forward".to_string(),
            count => format!("Starting {count} port forwards"),
        };
        toasts.push(toast::Kind::Success, said, now);
        effects
    }

    /// The cluster is no longer connected: every forward stops. Those
    /// that ran start again with the next connection.
    pub fn disconnected(&mut self) {
        self.connected = false;
        for entry in &mut self.entries {
            entry.resume = entry.state.is_running();
            entry.run += 1;
            entry.forward = None;
            entry.local = None;
            entry.state = State::Stopped;
            entry.lost = None;
        }
    }

    /// Apply `event`. `cluster` is what the cluster is called, for the
    /// question before a delete.
    pub fn update(&mut self, event: Event, cluster: &str, toasts: &mut Toasts, now: i64) -> Effect {
        match event {
            Event::Forward(target, port, name) => {
                if !self.connected {
                    return Effect::None;
                }
                let id = match self.find(&target, port) {
                    Some(entry) => entry.id,
                    None => self.add(SavedForward::new(target, port, &name), false),
                };
                self.begin(id, false)
            }
            Event::Start(id) => {
                if !self.connected {
                    toasts.push(toast::Kind::Failure, "The cluster is not connected", now);
                    return Effect::None;
                }
                self.begin(id, false)
            }
            Event::Stop(id) => {
                let running = self.entry(id).is_some_and(|entry| entry.state.is_running());
                let lost = self.entry_mut(id).and_then(|entry| entry.lost.take());
                if let Some(lost) = lost {
                    toasts.dismiss(lost);
                }
                let place = self.entry(id).map(Entry::place);
                // One that failed only leaves the list, without a word.
                let said = match (self.halt(id), place) {
                    (Some(address), _) => format!("Stopped forwarding {address}"),
                    (None, Some(place)) if running => format!("Stopped the forward to {place}"),
                    _ => return Effect::None,
                };
                toasts.push(toast::Kind::Success, said, now);
                Effect::None
            }
            Event::Toggle(id) => match self.entry(id).map(|entry| entry.state.is_running()) {
                Some(true) => self.update(Event::Stop(id), cluster, toasts, now),
                Some(false) => self.update(Event::Start(id), cluster, toasts, now),
                None => Effect::None,
            },
            Event::Open(id) => match self.entry(id).and_then(Entry::url) {
                Some(url) => Effect::Open(url),
                None => Effect::None,
            },
            Event::Copy(id) => match self.entry(id).and_then(Entry::address) {
                Some(address) => Effect::Copy(address),
                None => Effect::None,
            },
            Event::Save(id) => {
                let Some(entry) = self.entry_mut(id).filter(|entry| !entry.saved) else { return Effect::None };
                entry.saved = true;
                let said = format!("Saved the forward to {}: it starts when the cluster connects", entry.place());
                toasts.push(toast::Kind::Success, said, now);
                self.unsaved = true;
                Effect::None
            }
            Event::Edit(id) => {
                let Some(entry) = self.entry(id) else { return Effect::None };
                let spec = &entry.spec;
                self.ask = Some(Ask::Edit(Draft {
                    id,
                    place: format!(
                        "{} {}/{}, port {}",
                        spec.target.kind.word(),
                        spec.target.namespace,
                        spec.target.name,
                        spec.port
                    ),
                    label: spec.label.clone(),
                    local: spec.local.map(|port| port.to_string()).unwrap_or_default(),
                    scheme: spec.scheme,
                    autostart: spec.autostart,
                }));
                Effect::None
            }
            Event::Delete(id) => {
                let Some(entry) = self.entry(id) else { return Effect::None };
                if !entry.saved {
                    // Nothing is kept of it: stopping it is all there is.
                    return self.update(Event::Stop(id), cluster, toasts, now);
                }
                let running = entry.state.is_running();
                let ask = Confirm {
                    title: "Delete this port forward?".to_string(),
                    namespace: Some(entry.spec.target.namespace.clone()),
                    cluster: cluster.to_string(),
                    sentence: if running {
                        "It stops now and is no longer started when the cluster connects.".to_string()
                    } else {
                        "It is no longer started when the cluster connects.".to_string()
                    },
                    objects: vec![format!(
                        "{} {} port {}",
                        entry.spec.target.kind.word(),
                        entry.spec.target.name,
                        entry.spec.port
                    )],
                    action: "Delete port forward".to_string(),
                    destructive: true,
                };
                self.ask = Some(Ask::Delete { id, ask });
                Effect::None
            }
            Event::Select(position) => {
                self.selected = self.listed().get(position).map(|entry| entry.id);
                Effect::None
            }
            Event::Sort(column) => {
                crate::sorting::pressed(&mut self.sort, column);
                Effect::None
            }
            Event::Scrolled(offset) => {
                self.offset = offset;
                Effect::None
            }
            Event::Step(by) => {
                if self.entries.is_empty() {
                    return Effect::None;
                }
                let last = self.entries.len() as i64 - 1;
                let at = (self.selected_position().unwrap_or(0) as i64 + i64::from(by)).clamp(0, last);
                self.selected = Some(self.listed()[at as usize].id);
                Effect::None
            }
            Event::Label(label) => self.draft(|draft| draft.label = label),
            Event::Local(local) => {
                // A port is digits; nothing else can be typed.
                let local: String = local.chars().filter(char::is_ascii_digit).take(5).collect();
                self.draft(|draft| draft.local = local)
            }
            Event::Scheme(scheme) => self.draft(|draft| draft.scheme = scheme),
            Event::Autostart(autostart) => self.draft(|draft| draft.autostart = autostart),
            Event::Cancel => {
                self.ask = None;
                Effect::None
            }
            Event::Confirm => match self.ask.take() {
                Some(Ask::Edit(draft)) => self.apply(draft, toasts, now),
                Some(Ask::Delete { id, .. }) => {
                    let place = self.entry(id).map(Entry::place);
                    let lost = self.entry_mut(id).and_then(|entry| entry.lost.take());
                    if let Some(lost) = lost {
                        toasts.dismiss(lost);
                    }
                    self.halt(id);
                    self.remove(id);
                    self.unsaved = true;
                    if let Some(place) = place {
                        toasts.push(toast::Kind::Success, format!("Deleted the forward to {place}"), now);
                    }
                    Effect::None
                }
                None => Effect::None,
            },
            Event::Started(id, run, result) => {
                let Some(entry) = self.entry_mut(id).filter(|entry| entry.run == run) else { return Effect::None };
                match result {
                    Ok(forward) => {
                        entry.local = Some(forward.local());
                        entry.forward = Some(forward.clone());
                        // It may have found its pod already.
                        let status = forward.status();
                        self.status(id, status, toasts, now);
                        Effect::Follow(id, run, forward)
                    }
                    Err(reason) => {
                        let said = plancia_ui::widget::sentence(reason.clone());
                        // The row has its target beside it: it keeps
                        // what went wrong, without "could not forward
                        // a port to ...".
                        let brief = match reason.split_once(": ") {
                            Some((start, rest)) if start.starts_with("could not forward a port to") => rest,
                            _ => reason.as_str(),
                        };
                        entry.state = State::Failed(brief.to_string());
                        entry.forward = None;
                        entry.local = None;
                        toasts.push(toast::Kind::Failure, said, now);
                        Effect::None
                    }
                }
            }
            Event::Status(id, run, status) => {
                if self.entry(id).is_some_and(|entry| entry.run == run && entry.state.is_running()) {
                    self.status(id, status, toasts, now);
                }
                Effect::None
            }
            Event::NotOpened(reason) => {
                toasts.push(toast::Kind::Failure, plancia_ui::widget::sentence(reason), now);
                Effect::None
            }
        }
    }

    fn draft(&mut self, change: impl FnOnce(&mut Draft)) -> Effect {
        if let Some(Ask::Edit(draft)) = &mut self.ask {
            change(draft);
        }
        Effect::None
    }

    /// Take what the edit dialog holds. A forward that runs on another
    /// local port than the one now wanted starts again on that one.
    fn apply(&mut self, draft: Draft, toasts: &mut Toasts, now: i64) -> Effect {
        let Ok(local) = draft.local_port() else {
            // The dialog stays open on what is wrong.
            self.ask = Some(Ask::Edit(draft));
            return Effect::None;
        };
        let connected = self.connected;
        let Some(entry) = self.entry_mut(draft.id) else { return Effect::None };
        let moved = entry.spec.local != local && local.is_some_and(|port| entry.local != Some(port));
        entry.spec.label = draft.label.trim().to_string();
        entry.spec.local = local;
        entry.spec.scheme = draft.scheme;
        entry.spec.autostart = draft.autostart;
        entry.saved = true;
        let restart = moved && entry.state.is_running() && connected;
        let said = format!("Saved the forward to {}", entry.place());
        self.unsaved = true;
        toasts.push(toast::Kind::Success, said, now);
        if restart {
            self.halt(draft.id);
            return self.begin(draft.id, false);
        }
        Effect::None
    }

    /// A running forward says how it stands.
    fn status(&mut self, id: u64, status: Status, toasts: &mut Toasts, now: i64) {
        let Some(entry) = self.entry_mut(id) else { return };
        let address = entry.local.map(|port| format!("localhost:{port}")).unwrap_or_default();
        let place = entry.place();
        let next = match status {
            Status::Starting => State::Starting,
            Status::Active { pod } => State::Active { pod },
            Status::Retrying { reason, attempt } => State::Retrying { reason, attempt },
        };
        match (&entry.state, &next) {
            (State::Active { .. }, State::Active { pod }) => {
                // Another pod of the Service took over.
                let _ = pod;
            }
            (_, State::Active { pod }) => {
                let through = match entry.spec.target.kind {
                    TargetKind::Service => format!(" (pod {pod})"),
                    TargetKind::Pod => String::new(),
                };
                match entry.lost.take() {
                    Some(lost) => {
                        let said = format!("Forwarding {address} to {place} again{through}");
                        toasts.update(lost, toast::Kind::Success, said, now);
                    }
                    None if !entry.quiet => {
                        let said = format!("Forwarding {address} to {place}{through}");
                        toasts.push(toast::Kind::Success, said, now);
                    }
                    None => {}
                }
                entry.quiet = false;
            }
            (State::Retrying { .. }, State::Retrying { .. }) => {}
            (_, State::Retrying { reason, .. }) => {
                let said = plancia_ui::widget::sentence(format!("The forward to {place} waits: {reason}"));
                match entry.lost {
                    Some(lost) => toasts.update(lost, toast::Kind::Failure, said, now),
                    None => entry.lost = Some(toasts.push(toast::Kind::Failure, said, now)),
                }
            }
            _ => {}
        }
        entry.state = next;
    }
}

/// Open `url` with the desktop's default browser: `xdg-open` on Linux and
/// the other Unix desktops, `open` on macOS. Returns once the command has
/// started; it is waited for on a thread of its own, so it leaves no
/// zombie behind.
pub fn open_in_browser(url: &str) -> Result<(), String> {
    // A test opens no browser: it finds the address in `OPENED`.
    #[cfg(test)]
    if true {
        OPENED.with_borrow_mut(|opened| opened.push(url.to_string()));
        return Ok(());
    }
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let mut command = std::process::Command::new(program);
    command.arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
    command.stderr(std::process::Stdio::null());
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
        Err(err) => Err(format!("{url} could not be opened in the browser: {program}: {err}")),
    }
}

#[cfg(test)]
thread_local! {
    /// The addresses a test asked the browser for.
    pub static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web() -> Target {
        Target::service("shop", "web")
    }

    fn saved(local: Option<u16>, autostart: bool) -> SavedForward {
        SavedForward { local, autostart, ..SavedForward::new(web(), 80, "http") }
    }

    fn texts(toasts: &Toasts) -> Vec<&str> {
        toasts.shown().iter().map(|toast| toast.text.as_str()).collect()
    }

    /// Answer a start as the app would after the port was taken.
    fn started(forwards: &mut Forwards, effect: &Effect, local: u16, toasts: &mut Toasts) -> Forward {
        let Effect::Start { id, run, target, port, .. } = effect else { panic!("not a start: {effect:?}") };
        let forward = Forward::idle(target.clone(), *port, local);
        let follow = forwards.update(Event::Started(*id, *run, Ok(forward.clone())), "dev", toasts, 0);
        assert_eq!(follow, Effect::Follow(*id, *run, forward.clone()));
        forward
    }

    #[test]
    fn a_header_sorts_the_list_and_leaves_the_saved_order_alone() {
        let named = |label: &str, target: Target, port: u16, local: Option<u16>| SavedForward {
            label: label.to_string(),
            local,
            autostart: false,
            ..SavedForward::new(target, port, "")
        };
        let saved = [
            named("Web", web(), 80, Some(8080)),
            named("", Target::pod("shop", "db-0"), 5432, None),
            named("admin", Target::service("ops", "admin"), 443, Some(9443)),
        ];
        let mut forwards = Forwards::open(&saved);
        let mut toasts = Toasts::default();
        let names = |forwards: &Forwards| -> Vec<String> {
            forwards.listed().iter().map(|entry| entry.name().to_string()).collect()
        };
        assert_eq!(names(&forwards), ["Web", "db-0", "admin"], "as they were made");
        // The second row is chosen; it stays chosen wherever it goes.
        forwards.update(Event::Select(1), "dev", &mut toasts, 0);
        forwards.update(Event::Sort(0), "dev", &mut toasts, 0);
        assert_eq!(forwards.sort, Some(Sort { column: 0, descending: false }));
        assert_eq!(names(&forwards), ["admin", "db-0", "Web"], "by name, whatever its case");
        assert_eq!((forwards.selected_position(), forwards.selected_entry().unwrap().name()), (Some(1), "db-0"));
        // By port, as a number; by local address, any free port last.
        forwards.update(Event::Sort(2), "dev", &mut toasts, 0);
        assert_eq!(names(&forwards), ["Web", "admin", "db-0"]);
        forwards.update(Event::Sort(2), "dev", &mut toasts, 0);
        assert_eq!(names(&forwards), ["db-0", "admin", "Web"]);
        forwards.update(Event::Sort(3), "dev", &mut toasts, 0);
        assert_eq!(names(&forwards), ["Web", "admin", "db-0"]);
        // By status: the one that failed first, then the stopped by name.
        forwards.entries[2].state = State::Failed("the local port 9443 is already in use".to_string());
        forwards.update(Event::Sort(4), "dev", &mut toasts, 0);
        assert_eq!(names(&forwards), ["admin", "db-0", "Web"]);
        // A press and the keys go by the rows as they show.
        forwards.update(Event::Select(0), "dev", &mut toasts, 0);
        assert_eq!(forwards.selected_entry().unwrap().name(), "admin");
        forwards.update(Event::Step(2), "dev", &mut toasts, 0);
        assert_eq!(forwards.selected_entry().unwrap().name(), "Web");
        // What the settings keep is in the order the forwards were made.
        let kept: Vec<String> = forwards.saved().iter().map(|spec| spec.target.name.clone()).collect();
        assert_eq!(kept, ["web", "db-0", "admin"]);
        // A third press: that order on screen again.
        forwards.update(Event::Sort(4), "dev", &mut toasts, 0);
        forwards.update(Event::Sort(4), "dev", &mut toasts, 0);
        assert_eq!((forwards.sort, names(&forwards)), (None, vec!["Web".to_string(), "db-0".into(), "admin".into()]));
    }

    #[test]
    fn saved_forwards_with_autostart_start_when_the_cluster_connects() {
        let pod = SavedForward::new(Target::pod("shop", "db-0"), 5432, "");
        let mut forwards = Forwards::open(&[saved(Some(8080), true), saved(None, false), pod.clone()]);
        // The second is to the same port of the same Service: fine for
        // this test, which only looks at who starts.
        let mut toasts = Toasts::default();
        assert!(forwards.entries.iter().all(|entry| entry.state == State::Stopped && entry.saved));
        // Nothing starts before the cluster is connected.
        assert_eq!(forwards.update(Event::Start(0), "dev", &mut toasts, 0), Effect::None);
        assert_eq!(texts(&toasts), ["The cluster is not connected"]);

        let mut toasts = Toasts::default();
        let effects = forwards.connected(&mut toasts, 0);
        assert_eq!(
            effects,
            [
                Effect::Start { id: 0, run: 1, target: web(), port: 80, local: 8080 },
                Effect::Start { id: 2, run: 1, target: pod.target.clone(), port: 5432, local: 0 },
            ]
        );
        assert_eq!(texts(&toasts), ["Starting 2 port forwards"]);
        assert_eq!(forwards.entries[0].state, State::Starting);
        assert_eq!(forwards.entries[1].state, State::Stopped, "autostart is off");

        // A start nobody asked for is not announced when it works.
        started(&mut forwards, &effects[0], 8080, &mut toasts);
        assert_eq!(forwards.entries[0].state, State::Active { pod: "web".to_string() });
        assert_eq!(forwards.entries[0].url().as_deref(), Some("http://localhost:8080"));
        assert_eq!(texts(&toasts), ["Starting 2 port forwards"]);
    }

    #[test]
    fn a_taken_local_port_fails_and_is_not_tried_again() {
        let mut forwards = Forwards::open(&[saved(Some(8080), true)]);
        let mut toasts = Toasts::default();
        let effects = forwards.connected(&mut toasts, 0);
        let refused = "could not forward a port to svc/shop/web: the local port 8080 is already in use";
        let effect = forwards.update(Event::Started(0, 1, Err(refused.to_string())), "dev", &mut toasts, 0);
        assert_eq!((effects.len(), effect), (1, Effect::None));
        assert_eq!(forwards.entries[0].state, State::Failed("the local port 8080 is already in use".to_string()));
        assert_eq!(forwards.entries[0].url(), None);
        assert!(texts(&toasts).iter().any(|text| text.contains("the local port 8080 is already in use")));
        // It stays in the list, failed, and can be started again by hand.
        let again = forwards.update(Event::Start(0), "dev", &mut toasts, 0);
        assert_eq!(again, Effect::Start { id: 0, run: 2, target: web(), port: 80, local: 8080 });
        // What the first start says later is ignored.
        let stale = Forward::idle(web(), 80, 8080);
        assert_eq!(forwards.update(Event::Started(0, 1, Ok(stale)), "dev", &mut toasts, 0), Effect::None);
        assert_eq!(forwards.entries[0].state, State::Starting);
    }

    #[test]
    fn a_forward_that_loses_its_pod_waits_and_comes_back() {
        let mut forwards = Forwards::default();
        let mut toasts = Toasts::default();
        let _ = forwards.connected(&mut toasts, 0);
        let start = forwards.update(Event::Forward(web(), 80, "http".to_string()), "dev", &mut toasts, 0);
        assert_eq!(start, Effect::Start { id: 0, run: 1, target: web(), port: 80, local: 0 });
        // The same port is not forwarded twice.
        assert_eq!(forwards.update(Event::Forward(web(), 80, String::new()), "dev", &mut toasts, 0), Effect::None);
        started(&mut forwards, &start, 41234, &mut toasts);
        assert_eq!(texts(&toasts), ["Forwarding localhost:41234 to web:80 (pod web)"]);

        let lost = Status::Retrying { reason: "the pod web-1 is gone".to_string(), attempt: 1 };
        let _ = forwards.update(Event::Status(0, 1, lost), "dev", &mut toasts, 5);
        assert!(matches!(forwards.entries[0].state, State::Retrying { attempt: 1, .. }));
        assert!(forwards.entries[0].state.is_running(), "it keeps its local port");
        assert_eq!(texts(&toasts).last().copied(), Some("The forward to web:80 waits: the pod web-1 is gone"));
        // More tries change the row, not the toasts.
        let count = toasts.shown().len();
        let later = Status::Retrying { reason: "no pod of the Service web is ready".to_string(), attempt: 2 };
        let _ = forwards.update(Event::Status(0, 1, later), "dev", &mut toasts, 6);
        assert!(matches!(forwards.entries[0].state, State::Retrying { attempt: 2, .. }));
        assert_eq!(toasts.shown().len(), count);

        // Another pod: the toast that said it waited says it is back.
        let back = Status::Active { pod: "web-2".to_string() };
        let _ = forwards.update(Event::Status(0, 1, back), "dev", &mut toasts, 9);
        assert_eq!(forwards.entries[0].state, State::Active { pod: "web-2".to_string() });
        assert_eq!(toasts.shown().len(), count);
        assert_eq!(texts(&toasts).last().copied(), Some("Forwarding localhost:41234 to web:80 again (pod web-2)"));

        // A status of an earlier start, or after a stop, changes nothing.
        let _ = forwards.update(Event::Stop(0), "dev", &mut toasts, 10);
        assert!(forwards.entries.is_empty(), "a forward that was not saved leaves the list when it stops");
        assert_eq!(texts(&toasts).last().copied(), Some("Stopped forwarding localhost:41234"));
    }

    #[test]
    fn forwards_stop_with_the_connection_and_the_running_ones_come_back() {
        let mut forwards = Forwards::open(&[saved(Some(8080), false)]);
        let mut toasts = Toasts::default();
        assert!(forwards.connected(&mut toasts, 0).is_empty(), "autostart is off");
        let start = forwards.update(Event::Start(0), "dev", &mut toasts, 0);
        let forward = started(&mut forwards, &start, 8080, &mut toasts);
        // An unsaved one beside it.
        let other =
            forwards.update(Event::Forward(Target::pod("shop", "db-0"), 5432, String::new()), "dev", &mut toasts, 0);
        started(&mut forwards, &other, 40001, &mut toasts);
        assert_eq!(forwards.running().count(), 2);
        drop(forward);

        forwards.disconnected();
        assert!(!forwards.is_connected());
        assert_eq!(forwards.running().count(), 0);
        assert!(forwards.entries.iter().all(|entry| entry.state == State::Stopped && entry.local.is_none()));
        // What the old connection still reports is ignored.
        let _ = forwards.update(Event::Status(0, 1, Status::Active { pod: "web-1".into() }), "dev", &mut toasts, 1);
        assert_eq!(forwards.entries[0].state, State::Stopped);

        // Both ran, so both start with the next connection, each on the
        // port it is meant to have.
        let effects = forwards.connected(&mut toasts, 2);
        assert_eq!(
            effects,
            [
                Effect::Start { id: 0, run: 3, target: web(), port: 80, local: 8080 },
                Effect::Start { id: 1, run: 3, target: Target::pod("shop", "db-0"), port: 5432, local: 0 },
            ]
        );
        // One the user stopped stays stopped.
        started(&mut forwards, &effects[0], 8080, &mut toasts);
        let _ = forwards.update(Event::Stop(0), "dev", &mut toasts, 3);
        forwards.disconnected();
        let effects = forwards.connected(&mut toasts, 4);
        assert_eq!(effects.len(), 1, "only the one that was still starting: {effects:?}");
    }

    #[test]
    fn a_running_forward_is_saved_edited_and_deleted() {
        let mut forwards = Forwards::default();
        let mut toasts = Toasts::default();
        let _ = forwards.connected(&mut toasts, 0);
        let start = forwards.update(Event::Forward(web(), 8443, "admin".to_string()), "dev", &mut toasts, 0);
        started(&mut forwards, &start, 41234, &mut toasts);
        assert!(forwards.saved().is_empty() && !forwards.unsaved);
        // The scheme came from the port; the address opens with it.
        assert_eq!(
            forwards.update(Event::Open(0), "dev", &mut toasts, 0),
            Effect::Open("https://localhost:41234".into())
        );
        assert_eq!(forwards.update(Event::Copy(0), "dev", &mut toasts, 0), Effect::Copy("localhost:41234".into()));

        let _ = forwards.update(Event::Save(0), "dev", &mut toasts, 0);
        assert!(std::mem::take(&mut forwards.unsaved));
        assert_eq!(forwards.saved(), [SavedForward::new(web(), 8443, "admin")]);

        // Edit: a label, HTTP after all, a fixed local port, no autostart.
        let _ = forwards.update(Event::Edit(0), "dev", &mut toasts, 0);
        let Some(Ask::Edit(draft)) = &forwards.ask else { panic!("no dialog") };
        assert_eq!((draft.place.as_str(), draft.local.as_str()), ("Service shop/web, port 8443", ""));
        let _ = forwards.update(Event::Label(" Admin ".into()), "dev", &mut toasts, 0);
        let _ = forwards.update(Event::Scheme(Scheme::Http), "dev", &mut toasts, 0);
        let _ = forwards.update(Event::Autostart(false), "dev", &mut toasts, 0);
        // Only digits can be typed; 0 and numbers past 65535 are no port.
        let _ = forwards.update(Event::Local("99x999".into()), "dev", &mut toasts, 0);
        assert_eq!(forwards.update(Event::Confirm, "dev", &mut toasts, 0), Effect::None);
        let Some(Ask::Edit(draft)) = &forwards.ask else { panic!("the dialog closed on a wrong port") };
        assert_eq!((draft.local.as_str(), draft.local_port().is_err()), ("99999", true));
        let _ = forwards.update(Event::Local("9443".into()), "dev", &mut toasts, 0);
        // It runs on another port: it starts again on the one asked for.
        let restart = forwards.update(Event::Confirm, "dev", &mut toasts, 0);
        assert_eq!(restart, Effect::Start { id: 0, run: 3, target: web(), port: 8443, local: 9443 });
        assert!(forwards.ask.is_none() && std::mem::take(&mut forwards.unsaved));
        let kept = &forwards.saved()[0];
        assert_eq!(
            (kept.label.as_str(), kept.local, kept.scheme, kept.autostart),
            ("Admin", Some(9443), Scheme::Http, false)
        );
        assert_eq!(forwards.entries[0].name(), "Admin");
        started(&mut forwards, &restart, 9443, &mut toasts);
        assert_eq!(
            forwards.update(Event::Open(0), "dev", &mut toasts, 0),
            Effect::Open("http://localhost:9443".into())
        );

        // Delete asks first, since it is saved; Cancel keeps it.
        let _ = forwards.update(Event::Delete(0), "dev", &mut toasts, 0);
        let Some(Ask::Delete { ask, .. }) = &forwards.ask else { panic!("no question") };
        assert_eq!(
            (ask.cluster.as_str(), ask.objects.as_slice()),
            ("dev", ["Service web port 8443".to_string()].as_slice())
        );
        let _ = forwards.update(Event::Cancel, "dev", &mut toasts, 0);
        assert_eq!(forwards.entries.len(), 1);
        let _ = forwards.update(Event::Delete(0), "dev", &mut toasts, 0);
        let _ = forwards.update(Event::Confirm, "dev", &mut toasts, 0);
        assert!(forwards.entries.is_empty() && forwards.saved().is_empty() && forwards.unsaved);
        assert_eq!(texts(&toasts).last().copied(), Some("Deleted the forward to web:8443"));
    }

    #[test]
    fn the_selection_moves_with_the_keys_and_follows_what_is_left() {
        let specs: Vec<SavedForward> =
            (0..3).map(|i| SavedForward::new(Target::pod("shop", format!("web-{i}")), 8080, "")).collect();
        let mut forwards = Forwards::open(&specs);
        let mut toasts = Toasts::default();
        let mut step = |forwards: &mut Forwards, by| {
            let _ = forwards.update(Event::Step(by), "dev", &mut toasts, 0);
            forwards.selected_position()
        };
        assert_eq!(forwards.selected_position(), Some(0), "the first row, while none was chosen");
        assert_eq!(step(&mut forwards, 1), Some(1));
        assert_eq!(step(&mut forwards, 5), Some(2), "it stops at the last row");
        assert_eq!(step(&mut forwards, -1), Some(1));
        // The selected row is deleted: the one that takes its place is selected.
        forwards.remove(1);
        assert_eq!(forwards.selected_entry().map(Entry::name), Some("web-2"));
        forwards.remove(2);
        assert_eq!(forwards.selected_entry().map(Entry::name), Some("web-0"));
    }
}
