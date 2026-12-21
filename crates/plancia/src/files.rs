//! The files of a container, as a tab of the dock: one directory at a
//! time, with the copies to and from this computer that were started
//! from it.
//!
//! The model asks for nothing itself. What the user does comes in as an
//! [`Event`] and goes out as [`Effect`]s the app runs: list a directory,
//! ask where to save, start a copy. What the cluster and the file
//! dialogs answer comes back as events too.

use std::path::PathBuf;

use plancia_core::files::listing::Column;
use plancia_core::files::{self, Entry, EntryKind, FilesError, Listing, Moved, Place};
use plancia_ui::code::CodeDoc;
use plancia_ui::toast::Kind;

/// The most of a file that is read to be looked at.
pub const PREVIEW_LIMIT: usize = 256 * 1024;
/// The largest file the View action is offered for.
pub const VIEWABLE: u64 = 1024 * 1024;
/// The height of a row of the list.
pub const ROW_HEIGHT: f32 = plancia_ui::space::ROW_HEIGHT;

/// Which way a copy goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Download,
    Upload,
}

/// How a copy stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    Running,
    /// It ended, with something to say that a toast has no room for:
    /// why it failed, or what was left out.
    Ended {
        failed: bool,
        said: String,
    },
}

/// One copy to or from the container.
pub struct Transfer {
    pub id: u64,
    pub way: Way,
    /// What is copied: a name, or a count of files.
    pub what: String,
    /// Where to, or where from, on this computer.
    pub local: PathBuf,
    /// The bytes it will move, where they are known beforehand.
    pub total: Option<u64>,
    pub moved: Moved,
    pub standing: Standing,
    /// The running task; the copy stops when this is dropped.
    handle: Option<iced::task::Handle>,
}

impl std::fmt::Debug for Transfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transfer")
            .field("id", &self.id)
            .field("way", &self.way)
            .field("what", &self.what)
            .field("moved", &self.moved)
            .field("standing", &self.standing)
            .finish_non_exhaustive()
    }
}

impl Transfer {
    /// How far it is, from 0 to 1, where the whole is known.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.filter(|total| *total > 0)?;
        Some((self.moved.bytes as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }

    /// One line about a running copy: `Downloading hosts: 1.5 KiB of 3.0 KiB`.
    pub fn line(&self) -> String {
        let verb = match self.way {
            Way::Download => "Downloading",
            Way::Upload => "Uploading",
        };
        let moved = files::human_size(self.moved.bytes);
        match self.total {
            Some(total) => format!("{verb} {}: {moved} of {}", self.what, files::human_size(total)),
            None => format!("{verb} {}: {moved}", self.what),
        }
    }
}

/// How a copy ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub moved: Moved,
    /// What was not copied, each with its reason.
    pub left_out: Vec<String>,
}

/// A text file being looked at.
#[derive(Debug)]
pub struct Preview {
    pub path: String,
    /// `None` while it is read.
    pub doc: Option<CodeDoc>,
    /// The file goes on after what is shown.
    pub cut: bool,
    pub offset: f32,
}

/// A key for the list of entries, while the tab has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    /// Enter the directory of the current row, or look at its file.
    Enter,
}

/// What the user does in the tab, and what comes back for it.
#[derive(Debug, Clone)]
pub enum Event {
    /// The path field.
    Typed(String),
    /// Enter in the path field.
    Go,
    Up,
    Refresh,
    /// A press on the name of an entry: into a directory or a link,
    /// a look at a file.
    Open(String),
    /// Look at this file.
    View(String),
    ClosePreview,
    PreviewAction(iced::widget::text_editor::Action),
    PreviewScrolled(f32),
    PreviewWheel(f32),
    /// Copy this entry to this computer; `None` is the directory shown.
    Download(Option<String>),
    /// Copy files, or a folder, of this computer into the directory shown.
    Upload {
        folder: bool,
    },
    /// Stop a running copy.
    Cancel(u64),
    /// Take the line of an ended copy away.
    Dismiss(u64),
    /// The list was scrolled to this offset; its view is this tall.
    Scrolled(f32, f32),
    /// The header of a column was pressed: sort by it.
    Sort(Column),
    /// A key for the list.
    Key(ListKey),
    /// Give the keyboard to the path field.
    EditPath,
    /// Escape in the path field: back to the path of the directory shown.
    RestorePath,
    // What comes back.
    Listed(u64, Result<Listing, FilesError>),
    Read(String, Result<files::Preview, FilesError>),
    /// Where to save `path` was chosen, or the dialog was closed.
    SavePicked {
        path: String,
        directory: bool,
        size: Option<u64>,
        to: Option<PathBuf>,
    },
    /// What to upload was chosen, or the dialog was closed.
    UploadPicked(Vec<PathBuf>),
    /// The upload was allowed (and confirmed, where it is asked about).
    StartUpload {
        dir: String,
        sources: Vec<PathBuf>,
    },
    /// The whole of an upload was measured.
    Total(u64, Moved),
    Progress(u64, Moved),
    Finished(u64, Result<Outcome, String>),
}

/// What the app has to do after a change to the tab.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Read this directory; the number comes back with the answer.
    List(String, u64),
    /// Read the start of this file.
    Read(String),
    /// Ask where to save this path of the container.
    PickSave {
        path: String,
        name: String,
        directory: bool,
        size: Option<u64>,
    },
    /// Ask what to upload.
    PickUpload {
        folder: bool,
    },
    /// Files were chosen for `dir`: ask the gate and, where the cluster
    /// or an existing name calls for it, the user. `replaced` are the
    /// names that are in the directory already.
    AskUpload {
        dir: String,
        sources: Vec<PathBuf>,
        replaced: Vec<String>,
    },
    /// Start the copy of this number.
    Download {
        transfer: u64,
        path: String,
        directory: bool,
        to: PathBuf,
    },
    Upload {
        transfer: u64,
        dir: String,
        sources: Vec<PathBuf>,
    },
    Toast(Kind, String),
    /// The list is new: show its top.
    ScrollTop,
    /// Scroll the preview by this much.
    ScrollPreview(f32),
    /// Scroll the list to this offset, to keep the current row in view.
    ScrollTo(f32),
    /// Give the keyboard to the path field, with its text selected.
    FocusPath,
}

/// Put the entries of a directory in the order of the sorted column, or
/// in that of a listing: directories first, then by name.
fn arrange(entries: &mut Vec<Entry>, sort: Option<(Column, bool)>) {
    match sort {
        Some((column, descending)) => files::listing::sort_by(entries, column, descending),
        None => files::listing::sort(entries),
    }
}

/// The files of one container.
#[derive(Debug)]
pub struct Files {
    pub place: Place,
    /// What is in the path field.
    pub typed: String,
    /// The directory being read, while it is.
    pub loading: Option<String>,
    /// The directory on screen.
    pub listing: Option<Listing>,
    /// Why the last directory asked for could not be shown.
    pub problem: Option<String>,
    /// The image has neither `ls` nor a shell: there is nothing to browse.
    pub no_tools: bool,
    pub preview: Option<Preview>,
    pub transfers: Vec<Transfer>,
    /// How far the list is scrolled, and how tall its view was when
    /// it last said.
    pub offset: f32,
    viewport: f32,
    /// The column the entries are sorted by and whether descending, in
    /// every directory of the tab; directories first, then by name,
    /// without one.
    pub sort: Option<(Column, bool)>,
    /// The row the keyboard is on, by its place in the list.
    pub current: Option<usize>,
    /// The directory that was left by going up: its row is the current
    /// one when the directory above arrives.
    came_from: Option<String>,
    /// The files of this directory that turned out not to be text.
    not_text: std::collections::BTreeSet<String>,
    request: u64,
    next_transfer: u64,
}

impl Files {
    /// The files of `place`, and the request for its root directory.
    pub fn open(place: Place) -> (Self, Vec<Effect>) {
        let mut files = Self {
            place,
            typed: "/".to_string(),
            loading: None,
            listing: None,
            problem: None,
            no_tools: false,
            preview: None,
            transfers: Vec::new(),
            offset: 0.0,
            // Until the list says: a dock of the usual height.
            viewport: 4.0 * ROW_HEIGHT,
            sort: None,
            current: None,
            came_from: None,
            not_text: Default::default(),
            request: 0,
            next_transfer: 0,
        };
        let effects = files.go("/");
        (files, effects)
    }

    /// The directory on screen; the root before the first answer.
    pub fn path(&self) -> &str {
        self.listing.as_ref().map_or("/", |listing| listing.path.as_str())
    }

    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.listing.as_ref()?.entries.iter().find(|entry| entry.name == name)
    }

    /// Whether an entry is the kind that can be looked at: a file, or a
    /// link to one (or to what is not known).
    pub fn is_file(entry: &Entry) -> bool {
        !entry.broken
            && matches!(
                (entry.kind, entry.opens_as()),
                (EntryKind::File, _) | (EntryKind::Link, EntryKind::File | EntryKind::Link)
            )
    }

    /// Why a file cannot be looked at here, with what to do instead:
    /// `None` for one that can. A link's own size is its target's
    /// length, not the file's, so only a file's size counts.
    pub fn unviewable(&self, entry: &Entry) -> Option<&'static str> {
        if self.not_text.contains(&entry.name) {
            Some("Not a text file, so it cannot be shown here. Download it instead.")
        } else if entry.kind == EntryKind::File && entry.size.is_some_and(|size| size > VIEWABLE) {
            Some("Larger than 1 MiB, so it is not shown here. Download it instead.")
        } else {
            None
        }
    }

    /// Whether the View action works for an entry.
    pub fn viewable(&self, entry: &Entry) -> bool {
        Self::is_file(entry) && self.unviewable(entry).is_none()
    }

    /// Whether an entry can be copied to this computer.
    pub fn downloadable(entry: &Entry) -> bool {
        entry.opens_as() != EntryKind::Other && !entry.broken
    }

    fn go(&mut self, path: &str) -> Vec<Effect> {
        let path = files::normalize(path);
        self.request += 1;
        self.loading = Some(path.clone());
        vec![Effect::List(path, self.request)]
    }

    fn transfer_mut(&mut self, id: u64) -> Option<&mut Transfer> {
        self.transfers.iter_mut().find(|transfer| transfer.id == id)
    }

    fn begin(&mut self, way: Way, what: String, local: PathBuf, total: Option<u64>) -> u64 {
        self.next_transfer += 1;
        let id = self.next_transfer;
        let (moved, standing) = (Moved::default(), Standing::Running);
        self.transfers.push(Transfer { id, way, what, local, total, moved, standing, handle: None });
        id
    }

    /// Keep the task of a copy, so that it stops when the copy is
    /// cancelled or the tab closed.
    pub fn hold(&mut self, id: u64, handle: iced::task::Handle) {
        if let Some(transfer) = self.transfer_mut(id) {
            transfer.handle = Some(handle.abort_on_drop());
        }
    }

    pub fn update(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Typed(typed) => {
                self.typed = typed;
                Vec::new()
            }
            Event::Go => {
                let typed = self.typed.trim().to_string();
                self.go(if typed.is_empty() { "/" } else { &typed })
            }
            Event::Up => {
                self.came_from = files::split(self.path()).map(|(_, name)| name);
                let above = files::parent(self.path());
                self.go(&above)
            }
            Event::Key(key) => self.key(key),
            Event::EditPath => {
                self.preview = None;
                vec![Effect::FocusPath]
            }
            Event::RestorePath => {
                self.typed = self.path().to_string();
                Vec::new()
            }
            Event::Refresh => {
                let path = self.path().to_string();
                self.go(&path)
            }
            Event::Open(name) => {
                // The row that was pressed is the current one.
                let at = self.listing.as_ref().and_then(|l| l.entries.iter().position(|entry| entry.name == name));
                self.current = at.or(self.current);
                match self.entry(&name).map(|entry| (entry.opens_as(), self.viewable(entry))) {
                    // A link whose end is not known may lead to a
                    // directory: the listing says.
                    // A link that leads nowhere has nothing to open.
                    Some((EntryKind::Link, _)) if self.entry(&name).is_some_and(|entry| entry.broken) => Vec::new(),
                    Some((EntryKind::Directory | EntryKind::Link, _)) => {
                        let path = files::join(self.path(), &name);
                        self.go(&path)
                    }
                    Some((EntryKind::File, true)) => self.update(Event::View(name)),
                    _ => Vec::new(),
                }
            }
            Event::View(name) => {
                let path = files::join(self.path(), &name);
                self.preview = Some(Preview { path: path.clone(), doc: None, cut: false, offset: 0.0 });
                vec![Effect::Read(path)]
            }
            Event::ClosePreview => {
                self.preview = None;
                Vec::new()
            }
            Event::PreviewAction(action) => {
                // Reading only: what would change the text is dropped.
                if action.is_edit() {
                    return Vec::new();
                }
                let Some(doc) = self.preview.as_mut().and_then(|preview| preview.doc.as_mut()) else {
                    return Vec::new();
                };
                let scroll = plancia_ui::code::scroll_delta(&action);
                doc.perform(action);
                scroll.map(Effect::ScrollPreview).into_iter().collect()
            }
            Event::PreviewScrolled(offset) => {
                if let Some(preview) = &mut self.preview {
                    preview.offset = offset;
                }
                Vec::new()
            }
            Event::PreviewWheel(delta) => vec![Effect::ScrollPreview(delta)],
            Event::Download(name) => {
                let (path, directory, size) = match &name {
                    Some(name) => match self.entry(name).filter(|entry| Self::downloadable(entry)) {
                        // A link is fetched as what it leads to.
                        Some(entry) => {
                            let directory = entry.opens_as() == EntryKind::Directory;
                            (
                                files::join(self.path(), name),
                                directory,
                                entry.size.filter(|_| entry.kind == EntryKind::File),
                            )
                        }
                        None => return Vec::new(),
                    },
                    None => (self.path().to_string(), true, None),
                };
                match files::split(&path) {
                    Some((_, name)) => {
                        vec![Effect::PickSave { path, name, directory, size: size.filter(|_| !directory) }]
                    }
                    None => vec![Effect::Toast(
                        Kind::Failure,
                        "The root directory is copied one directory at a time.".to_string(),
                    )],
                }
            }
            Event::Upload { folder } => vec![Effect::PickUpload { folder }],
            Event::Cancel(id) => {
                let Some(at) = self.transfers.iter().position(|transfer| transfer.id == id) else { return Vec::new() };
                // Dropping the handle stops the task.
                let transfer = self.transfers.remove(at);
                if transfer.standing != Standing::Running {
                    return Vec::new();
                }
                let said = match transfer.way {
                    Way::Download => format!(
                        "The download of {} was stopped. What had arrived is in {}.",
                        transfer.what,
                        plancia_core::display_path(&transfer.local)
                    ),
                    Way::Upload => {
                        format!("The upload of {} was stopped. What had arrived stays in the container.", transfer.what)
                    }
                };
                let mut effects = vec![Effect::Toast(Kind::Failure, said)];
                if transfer.way == Way::Upload {
                    effects.extend(self.update(Event::Refresh));
                }
                effects
            }
            Event::Dismiss(id) => {
                self.transfers.retain(|transfer| transfer.id != id || transfer.standing == Standing::Running);
                Vec::new()
            }
            Event::Scrolled(offset, viewport) => {
                (self.offset, self.viewport) = (offset, viewport);
                Vec::new()
            }
            Event::Sort(column) => {
                // As every header that sorts: ascending, then descending,
                // then back to the order of the listing.
                self.sort = match self.sort {
                    Some((sorted, false)) if sorted == column => Some((column, true)),
                    Some((sorted, true)) if sorted == column => None,
                    _ => Some((column, false)),
                };
                // The keyboard stays on its entry, wherever that goes.
                let current = self.current.and_then(|at| Some(self.listing.as_ref()?.entries.get(at)?.name.clone()));
                let sort = self.sort;
                if let Some(listing) = &mut self.listing {
                    arrange(&mut listing.entries, sort);
                    self.current = current.and_then(|name| listing.entries.iter().position(|entry| entry.name == name));
                }
                self.reveal().into_iter().collect()
            }
            Event::Listed(request, _) if request != self.request => Vec::new(),
            Event::Listed(_, Ok(mut listing)) => {
                // A listing arrives in its own order: directories first.
                if self.sort.is_some() {
                    arrange(&mut listing.entries, self.sort);
                }
                let moved = self.listing.as_ref().is_none_or(|shown| shown.path != listing.path);
                self.typed.clone_from(&listing.path);
                let rows = listing.entries.len();
                // Coming up from a directory, the keyboard is on its row.
                let left = self.came_from.take();
                let back = left.and_then(|name| listing.entries.iter().position(|entry| entry.name == name));
                self.listing = Some(listing);
                (self.loading, self.problem, self.no_tools) = (None, None, false);
                if moved {
                    self.not_text.clear();
                    self.offset = 0.0;
                    self.current = back;
                    match back {
                        Some(_) => self.reveal().into_iter().collect(),
                        None => vec![Effect::ScrollTop],
                    }
                } else {
                    self.current = self.current.filter(|at| *at < rows);
                    Vec::new()
                }
            }
            Event::Listed(_, Err(error)) => {
                self.loading = None;
                self.came_from = None;
                self.no_tools = error == FilesError::NoTools;
                self.problem = Some(plancia_ui::widget::sentence(format!("{error}.")));
                Vec::new()
            }
            Event::Read(path, read) => {
                let Some(preview) = self.preview.as_mut().filter(|preview| preview.path == path) else {
                    return Vec::new();
                };
                match read {
                    Ok(read) => {
                        preview.doc = Some(CodeDoc::new(&read.text));
                        preview.cut = read.cut;
                        Vec::new()
                    }
                    Err(error) => {
                        self.preview = None;
                        // Remembered, so that its row says so from now on.
                        let said = error.to_string();
                        if said.ends_with("is not a text file")
                            && let Some((dir, name)) = files::split(&path)
                            && dir == self.path()
                        {
                            self.not_text.insert(name);
                        }
                        vec![Effect::Toast(Kind::Failure, plancia_ui::widget::sentence(format!("{said}.")))]
                    }
                }
            }
            Event::SavePicked { to: None, .. } => Vec::new(),
            Event::SavePicked { path, directory, size, to: Some(to) } => {
                let name = files::split(&path).map_or_else(|| path.clone(), |(_, name)| name);
                let transfer = self.begin(Way::Download, name, to.clone(), size);
                vec![Effect::Download { transfer, path, directory, to }]
            }
            Event::UploadPicked(sources) if sources.is_empty() => Vec::new(),
            Event::UploadPicked(sources) => {
                let dir = self.path().to_string();
                let replaced = sources
                    .iter()
                    .filter_map(|source| files::tar::carried_name(source))
                    .filter(|name| self.entry(name).is_some())
                    .collect();
                vec![Effect::AskUpload { dir, sources, replaced }]
            }
            Event::StartUpload { dir, sources } => {
                let what = match sources.as_slice() {
                    [only] => files::tar::carried_name(only).unwrap_or_default(),
                    several => format!("{} items", several.len()),
                };
                let local = sources.first().and_then(|first| first.parent()).map(PathBuf::from).unwrap_or_default();
                let transfer = self.begin(Way::Upload, what, local, None);
                vec![Effect::Upload { transfer, dir, sources }]
            }
            Event::Total(id, total) => {
                if let Some(transfer) = self.transfer_mut(id) {
                    transfer.total = Some(total.bytes);
                }
                Vec::new()
            }
            Event::Progress(id, moved) => {
                if let Some(transfer) = self.transfer_mut(id).filter(|transfer| transfer.standing == Standing::Running)
                {
                    transfer.moved = moved;
                }
                Vec::new()
            }
            Event::Finished(id, ended) => self.finished(id, ended),
        }
    }

    /// A key for the list: move the current row and keep it in view, or
    /// open it.
    fn key(&mut self, key: ListKey) -> Vec<Effect> {
        if self.preview.is_some() {
            return Vec::new();
        }
        let Some(rows) = self.listing.as_ref().map(|listing| listing.entries.len()).filter(|rows| *rows > 0) else {
            return Vec::new();
        };
        let last = rows - 1;
        let page = ((self.viewport / ROW_HEIGHT).floor() as usize).max(1);
        let next = match (key, self.current) {
            (ListKey::Enter, Some(at)) => {
                let name = self.listing.as_ref().map(|listing| listing.entries[at].name.clone());
                return name.map_or_else(Vec::new, |name| self.update(Event::Open(name)));
            }
            (ListKey::Enter, None) => return Vec::new(),
            // The first key puts the keyboard on the first row, or the last.
            (ListKey::Up | ListKey::PageUp | ListKey::End, None) => last,
            (_, None) => 0,
            (ListKey::Up, Some(at)) => at.saturating_sub(1),
            (ListKey::Down, Some(at)) => (at + 1).min(last),
            (ListKey::PageUp, Some(at)) => at.saturating_sub(page),
            (ListKey::PageDown, Some(at)) => (at + page).min(last),
            (ListKey::Home, Some(_)) => 0,
            (ListKey::End, Some(_)) => last,
        };
        self.current = Some(next);
        self.reveal().into_iter().collect()
    }

    /// The scroll that brings the current row into view, when it is not.
    fn reveal(&mut self) -> Option<Effect> {
        let top = self.current? as f32 * ROW_HEIGHT;
        let to = if top < self.offset {
            top
        } else if top + ROW_HEIGHT > self.offset + self.viewport {
            top + ROW_HEIGHT - self.viewport
        } else {
            return None;
        };
        self.offset = to.max(0.0);
        Some(Effect::ScrollTo(self.offset))
    }

    /// A copy ended: say how, and read the directory again after an
    /// upload, which changed it.
    fn finished(&mut self, id: u64, ended: Result<Outcome, String>) -> Vec<Effect> {
        let Some(at) = self.transfers.iter().position(|transfer| transfer.id == id) else { return Vec::new() };
        let transfer = &mut self.transfers[at];
        transfer.handle = None;
        let way = transfer.way;
        let place = match way {
            Way::Download => plancia_core::display_path(&transfer.local),
            Way::Upload => String::new(),
        };
        let mut effects = Vec::new();
        match ended {
            Ok(outcome) => {
                let files = match outcome.moved.files {
                    1 => "1 file".to_string(),
                    count => format!("{count} files"),
                };
                let size = files::human_size(outcome.moved.bytes);
                let said = match way {
                    Way::Download => format!("Downloaded {} to {place} ({files}, {size}).", transfer.what),
                    Way::Upload => format!("Uploaded {} ({files}, {size}).", transfer.what),
                };
                if outcome.left_out.is_empty() {
                    self.transfers.remove(at);
                    effects.push(Effect::Toast(Kind::Success, said));
                } else {
                    // What was left out stays on screen until dismissed.
                    transfer.moved = outcome.moved;
                    transfer.standing =
                        Standing::Ended { failed: false, said: format!("{said} {}", left_out(&outcome.left_out)) };
                }
            }
            Err(error) => {
                let verb = match way {
                    Way::Download => "download",
                    Way::Upload => "upload",
                };
                let said = plancia_ui::widget::sentence(format!("{error}."));
                transfer.standing =
                    Standing::Ended { failed: true, said: format!("The {verb} of {} failed. {said}", transfer.what) };
            }
        }
        if way == Way::Upload {
            effects.extend(self.update(Event::Refresh));
        }
        effects
    }
}

/// What a copy left out, in a sentence: how many, and the first with
/// its reason.
pub fn left_out(entries: &[String]) -> String {
    match entries {
        [] => String::new(),
        [only] => format!("1 entry was left out: {only}."),
        [first, rest @ ..] => format!("{} entries were left out: {first}; and {} more.", entries.len(), rest.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plancia_core::ObjKey;
    use plancia_core::files::{Detail, Modified};

    fn place() -> Place {
        Place { pod: ObjKey::new(Some("shop"), "web-a"), container: "main".into() }
    }

    fn entry(name: &str, kind: EntryKind, size: Option<u64>) -> Entry {
        let (mode, modified) = (String::new(), Modified::Unknown);
        Entry { name: name.into(), kind, size, mode, modified, target: None, leads_to: None, broken: false }
    }

    fn listing(path: &str, entries: Vec<Entry>) -> Listing {
        Listing { path: path.into(), entries, detail: Detail::Full, remark: None }
    }

    fn etc() -> Listing {
        listing(
            "/etc",
            vec![
                entry("ssl", EntryKind::Directory, Some(4096)),
                entry("hosts", EntryKind::File, Some(120)),
                entry("huge.bin", EntryKind::File, Some(VIEWABLE + 1)),
                entry("mtab", EntryKind::Link, Some(12)),
                entry("null", EntryKind::Other, None),
            ],
        )
    }

    /// A tab that shows `/etc`.
    fn in_etc() -> Files {
        let (mut files, effects) = Files::open(place());
        assert_eq!(effects, [Effect::List("/".into(), 1)]);
        assert_eq!(files.loading.as_deref(), Some("/"));
        files.update(Event::Listed(1, Ok(listing("/", vec![entry("etc", EntryKind::Directory, None)]))));
        assert_eq!(files.update(Event::Open("etc".into())), [Effect::List("/etc".into(), 2)]);
        assert_eq!(files.update(Event::Listed(2, Ok(etc()))), [Effect::ScrollTop]);
        assert_eq!((files.path(), files.typed.as_str(), &files.loading), ("/etc", "/etc", &None));
        files
    }

    #[test]
    fn directories_are_walked_and_a_wrong_path_keeps_the_list() {
        let mut files = in_etc();
        // Into a directory, up again, and a typed path made plain.
        assert_eq!(files.update(Event::Open("ssl".into())), [Effect::List("/etc/ssl".into(), 3)]);
        // An answer that is not the latest asked for is dropped.
        assert_eq!(files.update(Event::Listed(2, Ok(listing("/old", vec![])))), []);
        files.update(Event::Listed(3, Ok(listing("/etc/ssl", vec![]))));
        assert_eq!(files.update(Event::Up), [Effect::List("/etc".into(), 4)]);
        files.update(Event::Listed(4, Ok(etc())));
        files.update(Event::Typed(" /var//log/../lib/ ".into()));
        assert_eq!(files.update(Event::Go), [Effect::List("/var/lib".into(), 5)]);
        // It is not there: the list stays, the field keeps what was
        // typed, and the reason is said.
        let gone = FilesError::NotFound("/var/lib".into());
        assert_eq!(files.update(Event::Listed(5, Err(gone))), []);
        assert_eq!((files.path(), files.typed.as_str()), ("/etc", " /var//log/../lib/ "));
        assert_eq!(files.problem.as_deref(), Some("/var/lib is not there."));
        assert!(!files.no_tools);
        // Reading the same directory again does not jump to its top.
        assert_eq!(files.update(Event::Refresh), [Effect::List("/etc".into(), 6)]);
        assert_eq!(files.update(Event::Listed(6, Ok(etc()))), []);
        assert_eq!((files.problem.as_deref(), files.typed.as_str()), (None, "/etc"));
        // A link is followed like a directory; a device is not opened.
        assert_eq!(files.update(Event::Open("mtab".into())), [Effect::List("/etc/mtab".into(), 7)]);
        assert_eq!(files.update(Event::Open("null".into())), []);
        // A link that is known to lead to a file is looked at, one to a
        // directory is entered and downloaded as a directory.
        let mut links = etc();
        links.entries[3].leads_to = Some(EntryKind::File);
        let mut to_dir = entry("certs", EntryKind::Link, Some(9));
        to_dir.leads_to = Some(EntryKind::Directory);
        links.entries.push(to_dir);
        files.update(Event::Listed(7, Ok(links)));
        assert_eq!(files.update(Event::Open("mtab".into())), [Effect::Read("/etc/mtab".into())]);
        files.update(Event::ClosePreview);
        assert_eq!(files.update(Event::Open("certs".into())), [Effect::List("/etc/certs".into(), 8)]);
        assert_eq!(
            files.update(Event::Download(Some("certs".into()))),
            [Effect::PickSave { path: "/etc/certs".into(), name: "certs".into(), directory: true, size: None }]
        );
        assert!(!files.viewable(files.entry("certs").unwrap()) && files.viewable(files.entry("mtab").unwrap()));
        // A link that leads nowhere is not opened, looked at or copied.
        let mut dead = entry("dead", EntryKind::Link, Some(4));
        dead.broken = true;
        files.update(Event::Listed(8, Ok(listing("/etc/certs", vec![dead]))));
        assert_eq!(files.update(Event::Open("dead".into())), []);
        assert_eq!(files.update(Event::Download(Some("dead".into()))), []);
        let dead = files.entry("dead").unwrap();
        assert!(!Files::is_file(dead) && !Files::downloadable(dead) && !files.viewable(dead));
        // The top has nothing above it.
        let (mut top, _) = Files::open(place());
        assert_eq!(top.update(Event::Up), [Effect::List("/".into(), 2)]);
    }

    #[test]
    fn a_header_sorts_the_entries_in_every_directory_of_the_tab() {
        let mut files = in_etc();
        let names = |files: &Files| -> Vec<String> {
            files.listing.as_ref().unwrap().entries.iter().map(|entry| entry.name.clone()).collect()
        };
        let unsorted = names(&files);
        assert_eq!(unsorted[0], "ssl", "the directory first");
        // The keyboard is on a file; it stays on it.
        files.update(Event::Key(ListKey::Down));
        files.update(Event::Key(ListKey::Down));
        let on = |files: &Files| files.current.map(|at| names(files)[at].clone());
        assert_eq!(on(&files).as_deref(), Some("hosts"));
        // By size: the directory stays first, the files by their bytes,
        // what has no size last.
        files.update(Event::Sort(Column::Size));
        assert_eq!(files.sort, Some((Column::Size, false)));
        assert_eq!(names(&files), ["ssl", "hosts", "huge.bin", "mtab", "null"]);
        assert_eq!(on(&files).as_deref(), Some("hosts"));
        files.update(Event::Sort(Column::Size));
        assert_eq!(names(&files), ["ssl", "mtab", "null", "huge.bin", "hosts"]);
        assert_eq!(on(&files).as_deref(), Some("hosts"));
        // Another directory arrives in the same order.
        let request = match files.update(Event::Open("ssl".into())).as_slice() {
            [Effect::List(_, request)] => *request,
            other => panic!("not a listing: {other:?}"),
        };
        let small = entry("small.pem", EntryKind::File, Some(10));
        let large = entry("large.pem", EntryKind::File, Some(9000));
        files.update(Event::Listed(request, Ok(listing("/etc/ssl", vec![small, large]))));
        assert_eq!(names(&files), ["large.pem", "small.pem"]);
        // By name, then a third press: the order of a listing again.
        files.update(Event::Sort(Column::Name));
        assert_eq!(names(&files), ["large.pem", "small.pem"]);
        files.update(Event::Sort(Column::Name));
        assert_eq!(names(&files), ["small.pem", "large.pem"]);
        files.update(Event::Sort(Column::Name));
        assert_eq!((files.sort, names(&files)), (None, vec!["large.pem".to_string(), "small.pem".into()]));
    }

    #[test]
    fn the_keyboard_walks_the_list_and_keeps_its_row_in_view() {
        let mut files = in_etc();
        let key = |files: &mut Files, key| files.update(Event::Key(key));
        assert_eq!(files.current, None);
        assert_eq!(key(&mut files, ListKey::Enter), [], "no row has the keyboard yet");
        // The first Down is the first row; Up from nothing is the last.
        assert_eq!((key(&mut files, ListKey::Down), files.current), (vec![], Some(0)));
        assert_eq!(key(&mut files, ListKey::Up), []);
        assert_eq!(files.current, Some(0), "it stops at the ends");
        // The list is four rows tall until it says otherwise: the fifth
        // row is brought into view.
        files.update(Event::Scrolled(0.0, 2.0 * ROW_HEIGHT));
        key(&mut files, ListKey::Down);
        assert_eq!(key(&mut files, ListKey::Down), [Effect::ScrollTo(ROW_HEIGHT)]);
        assert_eq!((files.current, files.offset), (Some(2), ROW_HEIGHT));
        assert_eq!(key(&mut files, ListKey::End), [Effect::ScrollTo(3.0 * ROW_HEIGHT)]);
        assert_eq!(files.current, Some(4));
        assert_eq!(key(&mut files, ListKey::PageUp), [Effect::ScrollTo(2.0 * ROW_HEIGHT)]);
        assert_eq!(files.current, Some(2));
        assert_eq!(key(&mut files, ListKey::Home), [Effect::ScrollTo(0.0)]);
        // Enter goes into the directory under the keyboard; its list
        // starts with no current row.
        assert_eq!(key(&mut files, ListKey::Enter), [Effect::List("/etc/ssl".into(), 3)]);
        files.update(Event::Listed(3, Ok(listing("/etc/ssl", vec![entry("a", EntryKind::File, Some(1))]))));
        assert_eq!(files.current, None);
        // Up one directory: the keyboard is on the row that was left.
        assert_eq!(files.update(Event::Up), [Effect::List("/etc".into(), 4)]);
        files.update(Event::Listed(4, Ok(etc())));
        assert_eq!(files.current, Some(0));
        // Enter on a file looks at it; keys then leave the list alone.
        key(&mut files, ListKey::Down);
        assert_eq!(key(&mut files, ListKey::Enter), [Effect::Read("/etc/hosts".into())]);
        assert_eq!((key(&mut files, ListKey::Down), files.current), (vec![], Some(1)));
        files.update(Event::ClosePreview);
        // A press on a row puts the keyboard there.
        files.update(Event::Open("null".into()));
        assert_eq!(files.current, Some(4));
        // The same directory read again keeps the row; a shorter list
        // that no longer has it lets it go.
        files.update(Event::Refresh);
        files.update(Event::Listed(5, Ok(etc())));
        assert_eq!(files.current, Some(4));
        files.update(Event::Refresh);
        files.update(Event::Listed(6, Ok(listing("/etc", vec![entry("only", EntryKind::File, None)]))));
        assert_eq!(files.current, None);

        // The path field: Ctrl+L takes the keyboard there, Escape puts
        // the path of the directory shown back.
        assert_eq!(files.update(Event::EditPath), [Effect::FocusPath]);
        files.update(Event::Typed("/var/lo".into()));
        files.update(Event::RestorePath);
        assert_eq!(files.typed, "/etc");
    }

    #[test]
    fn an_image_without_tools_says_so() {
        let (mut files, _) = Files::open(place());
        files.update(Event::Listed(1, Err(FilesError::NoTools)));
        assert!(files.no_tools && files.listing.is_none());
        assert!(files.problem.as_deref().unwrap().contains("no ls and no shell"));
    }

    #[test]
    fn a_small_file_is_looked_at_and_a_large_one_is_not() {
        let mut files = in_etc();
        assert_eq!(files.update(Event::Open("hosts".into())), [Effect::Read("/etc/hosts".into())]);
        assert!(files.preview.as_ref().is_some_and(|preview| preview.doc.is_none()));
        // Another file's answer is not this one's.
        files.update(Event::Read("/etc/other".into(), Ok(files::Preview { text: "x".into(), cut: false })));
        assert!(files.preview.as_ref().unwrap().doc.is_none());
        let read = files::Preview { text: "127.0.0.1 localhost\n".into(), cut: true };
        files.update(Event::Read("/etc/hosts".into(), Ok(read)));
        let preview = files.preview.as_ref().unwrap();
        assert_eq!((preview.doc.as_ref().unwrap().source(), preview.cut), ("127.0.0.1 localhost\n".into(), true));
        files.update(Event::ClosePreview);
        assert!(files.preview.is_none());

        assert_eq!(files.update(Event::Open("huge.bin".into())), [], "too large to look at");
        let huge = files.entry("huge.bin").unwrap();
        assert!(!files.viewable(huge));
        assert_eq!(files.unviewable(huge), Some("Larger than 1 MiB, so it is not shown here. Download it instead."));
        // What cannot be read closes the view and says why.
        files.update(Event::View("mtab".into()));
        let failed = files
            .update(Event::Read("/etc/mtab".into(), Err(FilesError::Failed("/etc/mtab is not a text file".into()))));
        assert_eq!(failed, [Effect::Toast(Kind::Failure, "/etc/mtab is not a text file.".into())]);
        assert!(files.preview.is_none());
        // From then on its row says why, and a press on it does nothing.
        let mtab = files.entry("mtab").unwrap();
        assert_eq!(files.unviewable(mtab), Some("Not a text file, so it cannot be shown here. Download it instead."));
        assert!(!files.viewable(mtab) && files.viewable(files.entry("hosts").unwrap()));
        // In another directory the name is another file.
        files.update(Event::Open("ssl".into()));
        let other = listing("/etc/ssl", vec![entry("mtab", EntryKind::File, Some(3))]);
        files.update(Event::Listed(3, Ok(other)));
        assert!(files.viewable(files.entry("mtab").unwrap()));
    }

    #[test]
    fn a_download_asks_where_then_runs_and_says_how_it_ended() {
        let mut files = in_etc();
        assert_eq!(
            files.update(Event::Download(Some("hosts".into()))),
            [Effect::PickSave { path: "/etc/hosts".into(), name: "hosts".into(), directory: false, size: Some(120) }]
        );
        assert_eq!(files.update(Event::Download(Some("null".into()))), [], "a device is not copied");
        // The dialog closed: nothing starts.
        let closed = Event::SavePicked { path: "/etc/hosts".into(), directory: false, size: Some(120), to: None };
        assert_eq!(files.update(closed), []);
        let to = PathBuf::from("/home/me/hosts");
        let picked =
            Event::SavePicked { path: "/etc/hosts".into(), directory: false, size: Some(120), to: Some(to.clone()) };
        assert_eq!(
            files.update(picked),
            [Effect::Download { transfer: 1, path: "/etc/hosts".into(), directory: false, to: to.clone() }]
        );
        assert_eq!(files.transfers[0].standing, Standing::Running);
        files.update(Event::Progress(1, Moved { files: 0, bytes: 60 }));
        let running = &files.transfers[0];
        assert_eq!((running.fraction(), running.line().as_str()), (Some(0.5), "Downloading hosts: 60 B of 120 B"));
        let done = Outcome { moved: Moved { files: 1, bytes: 120 }, left_out: vec![] };
        assert_eq!(
            files.update(Event::Finished(1, Ok(done))),
            [Effect::Toast(Kind::Success, "Downloaded hosts to /home/me/hosts (1 file, 120 B).".into())]
        );
        assert!(files.transfers.is_empty());

        // A directory: its size is not known beforehand, and what was
        // left out stays to be read.
        assert_eq!(
            files.update(Event::Download(Some("ssl".into()))),
            [Effect::PickSave { path: "/etc/ssl".into(), name: "ssl".into(), directory: true, size: None }]
        );
        // The directory on screen itself.
        assert_eq!(
            files.update(Event::Download(None)),
            [Effect::PickSave { path: "/etc".into(), name: "etc".into(), directory: true, size: None }]
        );
        let to = PathBuf::from("/home/me/Downloads");
        files.update(Event::SavePicked { path: "/etc/ssl".into(), directory: true, size: None, to: Some(to) });
        assert_eq!((files.transfers[0].fraction(), files.transfers[0].line().as_str()), (None, "Downloading ssl: 0 B"));
        let left: Vec<String> =
            (1..=5).map(|n| format!("certs/{n}.pem: a link to /usr/share/{n}.crt, outside the folder")).collect();
        let done = Outcome { moved: Moved { files: 2, bytes: 4096 }, left_out: left };
        assert_eq!(files.update(Event::Finished(2, Ok(done))), []);
        let Standing::Ended { failed: false, said } = &files.transfers[0].standing else { panic!("it stays") };
        assert!(said.starts_with(
            "Downloaded ssl to /home/me/Downloads (2 files, 4.0 KiB). 5 entries were left out: certs/1.pem"
        ));
        assert!(said.ends_with("outside the folder; and 4 more."), "{said}");
        files.update(Event::Dismiss(2));
        assert!(files.transfers.is_empty());

        // A failure stays too; the root cannot be copied whole.
        files.update(Event::SavePicked {
            path: "/etc/hosts".into(),
            directory: false,
            size: None,
            to: Some("/x".into()),
        });
        files.update(Event::Finished(3, Err("this container has no tar, which copying needs".into())));
        let Standing::Ended { failed: true, said } = &files.transfers[0].standing else { panic!("it stays") };
        assert_eq!(said, "The download of hosts failed. This container has no tar, which copying needs.");
        let (mut top, _) = Files::open(place());
        assert!(matches!(top.update(Event::Download(None)).as_slice(), [Effect::Toast(Kind::Failure, _)]));
    }

    #[test]
    fn an_upload_names_what_it_replaces_and_reads_the_directory_again() {
        let mut files = in_etc();
        assert_eq!(files.update(Event::Upload { folder: false }), [Effect::PickUpload { folder: false }]);
        assert_eq!(files.update(Event::UploadPicked(vec![])), [], "the dialog was closed");
        let sources = vec![PathBuf::from("/home/me/hosts"), PathBuf::from("/home/me/new.conf")];
        assert_eq!(
            files.update(Event::UploadPicked(sources.clone())),
            [Effect::AskUpload { dir: "/etc".into(), sources: sources.clone(), replaced: vec!["hosts".into()] }]
        );
        assert!(files.transfers.is_empty(), "nothing starts before it is allowed");
        assert_eq!(
            files.update(Event::StartUpload { dir: "/etc".into(), sources: sources.clone() }),
            [Effect::Upload { transfer: 1, dir: "/etc".into(), sources }]
        );
        files.update(Event::Total(1, Moved { files: 2, bytes: 2048 }));
        files.update(Event::Progress(1, Moved { files: 1, bytes: 512 }));
        assert_eq!(files.transfers[0].line(), "Uploading 2 items: 512 B of 2.0 KiB");
        assert_eq!(files.transfers[0].fraction(), Some(0.25));
        let done = Outcome { moved: Moved { files: 2, bytes: 2048 }, left_out: vec![] };
        assert_eq!(
            files.update(Event::Finished(1, Ok(done))),
            [
                Effect::Toast(Kind::Success, "Uploaded 2 items (2 files, 2.0 KiB).".into()),
                Effect::List("/etc".into(), 3)
            ]
        );

        // Stopped half way: said, and the directory is read again.
        let one = vec![PathBuf::from("/home/me/big.iso")];
        files.update(Event::StartUpload { dir: "/etc".into(), sources: one });
        let stopped = files.update(Event::Cancel(2));
        assert!(
            matches!(&stopped[0], Effect::Toast(Kind::Failure, said) if said.starts_with("The upload of big.iso was stopped."))
        );
        assert_eq!(stopped[1], Effect::List("/etc".into(), 4));
        assert!(files.transfers.is_empty());
        // Progress of a copy that is gone changes nothing.
        assert_eq!(files.update(Event::Progress(2, Moved::default())), []);
        assert_eq!(files.update(Event::Finished(2, Err("late".into()))), []);
    }
}
