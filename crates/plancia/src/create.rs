//! Create resource: a YAML text, from a template or a file, that is
//! checked by the server and applied document by document.
//!
//! It belongs to a cluster tab and is shown in a tab of the dock, so
//! that the cluster stays in reach; it lives while that tab is open. It
//! holds the editor, the templates (the built-in ones of
//! `plancia_core::create` and the ones the user saved beside the
//! settings), and what the server said to each document of the text.
//! Sending is the app's: [`Effect::Send`] goes to
//! `ClusterSession::apply_manifest`, one document after the other, and
//! comes back as [`Event::Sent`].
//!
//! As every change: nothing is created in a read-only cluster, and on
//! a protected cluster Apply first asks for the cluster's name
//! ([`Create::guarded`]). Objects that exist are asked about before
//! they are changed, and a text that was typed in before it is dropped.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::text_editor::{Action as TextAction, Edit as TextEdit};
use plancia_core::create::{self, Applied, Change, DEFAULT_NAMESPACE, Manifest, Template};
use plancia_core::{ObjKey, ResourceKind};
use plancia_ui::confirm::Confirm;
use plancia_ui::editor::{self, Assist, Editor, Hints, Problem, Severity};

use crate::protect::Protection;

/// The widget id of the field a template is named in.
pub const NAME_ID: &str = "create-template-name";

/// The widget ids of its editor: its own, since the YAML editor of the
/// side panel can be on screen above the dock.
pub const EDITOR_IDS: editor::Ids = editor::Ids {
    text: "create-editor",
    scroll: "create-editor-scroll",
    find: "create-editor-find",
    replace: "create-editor-replace",
};

/// The largest file read into the editor, in bytes.
const FILE_LIMIT: u64 = 2 * 1024 * 1024;

/// The file names a drop is taken from.
pub fn is_manifest_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| ["yaml", "yml", "json"].iter().any(|known| extension.eq_ignore_ascii_case(known)))
}

/// Read a dropped or picked file for the editor.
pub async fn read_file(path: PathBuf) -> Result<String, String> {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
    let unread = |err: std::io::Error| format!("The file {name} cannot be read: {err}.");
    let size = tokio::fs::metadata(&path).await.map_err(unread)?.len();
    if size > FILE_LIMIT {
        return Err(format!("The file {name} is larger than 2 MB: too much for one apply."));
    }
    let bytes = tokio::fs::read(&path).await.map_err(unread)?;
    String::from_utf8(bytes).map_err(|_| format!("The file {name} is not text."))
}

/// The check of the editor: every document must be an object with an
/// `apiVersion`, a `kind` and a name. The schema of each kind is the
/// server's to check, with Validate.
#[derive(Debug, Default)]
struct Manifests;

impl Assist for Manifests {
    fn check(&self, text: &str) -> Vec<Problem> {
        create::documents(text)
            .into_iter()
            .filter_map(|document| {
                let message = plancia_ui::widget::sentence(document.manifest.err()?);
                Some(Problem { line: document.line.saturating_sub(1), severity: Severity::Error, message })
            })
            .collect()
    }

    fn hints(&self, _text: &str, _line: usize, _column: usize) -> Hints {
        Hints::default()
    }

    fn caption(&self) -> Option<String> {
        None
    }
}

/// Where the text in the editor came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The template at this position of [`Create::templates`].
    Template(usize),
    File(PathBuf),
}

/// What the dialog is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Editing,
    /// A file is being read.
    Reading,
    /// The server is asked to check the documents.
    Checking,
    Applying,
}

/// How one document went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The line of the text the document starts at, from 1.
    pub line: usize,
    /// "Deployment shop/web".
    pub title: String,
    pub outcome: Result<Applied, String>,
}

/// How the sentence over the results reads: what it says is good, is
/// to be read before going on, or is bad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    /// A dry run that would change objects that exist.
    Heed,
    Bad,
}

/// What a template's row asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Said(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Put this template's text in the editor.
    Choose(usize),
    Editor(editor::Event),
    /// Ask the desktop for a file.
    OpenFile,
    /// The file dialog closed, with a file or without.
    Picked(Option<PathBuf>),
    /// A file was dropped on the window, or picked: read it.
    File(PathBuf),
    /// What the file holds, or why it could not be read.
    Read(PathBuf, Result<Arc<String>, String>),
    Validate,
    Apply,
    /// The answer to the question of a protected cluster.
    Confirm,
    /// Escape, or Cancel of a question: leave the question, the name
    /// being typed, the question about a template, or the find bar.
    Cancel,
    /// The tab is being closed: it goes; a text that was typed in is
    /// asked about first.
    Close,
    /// The answer to that question: the text goes.
    Discard,
    /// What the server said to each document sent, for the run of this number.
    Sent(u64, bool, Vec<(usize, Result<Applied, String>)>),
    /// Open the object of this line of the results in its list.
    Show(usize),
    /// Start naming a template for the text, or stop.
    Naming(bool),
    Name(String),
    SaveTemplate,
    /// Ask before the saved template at this position is deleted; `None` keeps it.
    Removing(Option<usize>),
    RemoveTemplate,
}

/// What the app does after an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    Editor(editor::Effect),
    FocusEditor,
    FocusName,
    PickFile,
    ReadFile(PathBuf),
    /// Send these documents, by their position in the text, one after
    /// the other; objects without a namespace go to the one given.
    Send {
        run: u64,
        dry_run: bool,
        manifests: Vec<(usize, Manifest)>,
        namespace: String,
    },
    /// Close the dialog and show this object in the list of its kind.
    Show(ResourceKind, ObjKey),
    Close,
}

#[derive(Debug)]
pub struct Create {
    pub editor: Editor,
    /// The built-in templates, then the user's.
    pub templates: Vec<Template>,
    pub source: Option<Source>,
    /// Where templates and objects without a namespace go: the one
    /// namespace the view is on, else `default`.
    pub namespace: String,
    pub state: State,
    /// What the server said to the documents last sent, and whether that
    /// was a dry run. Emptied when the text changes.
    pub results: Vec<Line>,
    pub dry_run: bool,
    /// The question before an apply: with the cluster's name on a
    /// protected cluster, else a plain one when objects that exist would
    /// be changed.
    pub ask: Option<Confirm>,
    /// The question before a text that was typed in is dropped.
    pub discarding: bool,
    /// The dry run on its way was asked by Apply, to learn which
    /// objects exist: the apply follows it.
    applying: bool,
    /// The name being typed for a new template.
    pub naming: Option<String>,
    /// The saved template the user is asked about before it is deleted.
    pub removing: Option<usize>,
    /// What happened to a template or a file.
    pub note: Option<Note>,
    pub protect: Protection,
    /// The cluster, for the question.
    context: String,
    /// The folder of the saved templates.
    root: Option<PathBuf>,
    /// Counts sends: an answer to an older one is ignored.
    run: u64,
    /// The text was changed by hand since a template or a file filled it.
    touched: bool,
}

impl Create {
    /// The dialog on the first template. `namespaces` is the choice of
    /// the cluster's views.
    pub fn new<'a>(
        namespaces: impl IntoIterator<Item = &'a String>,
        context: &str,
        protect: Protection,
        root: Option<PathBuf>,
    ) -> Self {
        let mut chosen = namespaces.into_iter();
        let namespace = match (chosen.next(), chosen.next()) {
            (Some(only), None) => only.clone(),
            _ => DEFAULT_NAMESPACE.to_string(),
        };
        let mut create = Self {
            editor: Editor::with_assist("", Manifests).with_ids(EDITOR_IDS),
            templates: Vec::new(),
            source: None,
            namespace,
            state: State::Editing,
            results: Vec::new(),
            dry_run: false,
            ask: None,
            discarding: false,
            applying: false,
            naming: None,
            removing: None,
            note: None,
            protect,
            context: context.to_string(),
            root,
            run: 0,
            touched: false,
        };
        create.load_templates();
        create.editor =
            Editor::with_assist(&create.templates[0].render(&create.namespace), Manifests).with_ids(EDITOR_IDS);
        create.source = Some(Source::Template(0));
        create
    }

    fn load_templates(&mut self) {
        self.templates = create::built_in();
        if let Some(root) = &self.root {
            self.templates.extend(create::saved(root));
        }
    }

    /// Whether the question on screen wants the cluster's name typed.
    pub fn guarded(&self) -> bool {
        self.protect.is_protected() && self.ask.is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.state != State::Editing
    }

    /// The documents of the text that can be sent, by position.
    fn manifests(&self) -> Vec<(usize, Manifest)> {
        create::documents(self.editor.text())
            .into_iter()
            .enumerate()
            .filter_map(|(at, document)| Some((at, document.manifest.ok()?)))
            .collect()
    }

    /// How many documents the text holds.
    pub fn count(&self) -> usize {
        create::documents(self.editor.text()).len()
    }

    /// Whether the text can be sent: it holds something and nothing in
    /// it is wrong.
    pub fn can_send(&self) -> bool {
        !self.is_busy() && !self.editor.has_errors() && self.count() > 0
    }

    /// Replace the text as one step the editor can undo.
    fn put(&mut self, text: String) -> editor::Effect {
        self.editor.lock(false);
        let _ = self.editor.update(editor::Event::Action(TextAction::SelectAll));
        let _ = self.editor.update(editor::Event::Action(TextAction::Edit(TextEdit::Paste(Arc::new(text)))));
        self.editor.move_caret(0, 0);
        self.results.clear();
        self.touched = false;
        editor::Effect::Reveal
    }

    fn send(&mut self, dry_run: bool) -> Effect {
        let manifests = self.manifests();
        if manifests.is_empty() || !self.can_send() {
            return Effect::None;
        }
        self.state = if dry_run { State::Checking } else { State::Applying };
        self.dry_run = dry_run;
        self.results.clear();
        self.note = None;
        // What is on its way to be stored is not changed under it.
        self.editor.lock(!dry_run);
        self.run += 1;
        Effect::Send { run: self.run, dry_run, manifests, namespace: self.namespace.clone() }
    }

    pub fn update(&mut self, event: Event) -> Effect {
        match event {
            Event::Choose(at) => {
                let Some(template) = self.templates.get(at).filter(|_| !self.is_busy()) else { return Effect::None };
                let text = template.render(&self.namespace);
                self.source = Some(Source::Template(at));
                self.note = None;
                self.removing = None;
                Effect::Editor(self.put(text))
            }
            Event::Editor(event) => {
                let outcome = self.editor.update(event);
                if outcome.edited {
                    // What the server said was about another text.
                    self.results.clear();
                    self.touched = true;
                }
                if outcome.save {
                    return self.update(Event::Apply);
                }
                Effect::Editor(outcome.effect)
            }
            Event::OpenFile if !self.is_busy() => Effect::PickFile,
            Event::OpenFile | Event::Picked(None) => Effect::None,
            Event::Picked(Some(path)) | Event::File(path) => {
                if self.is_busy() {
                    return Effect::None;
                }
                self.state = State::Reading;
                self.note = None;
                Effect::ReadFile(path)
            }
            Event::Read(path, result) => {
                if self.state != State::Reading {
                    return Effect::None;
                }
                self.state = State::Editing;
                match result {
                    Ok(text) => {
                        self.source = Some(Source::File(path));
                        let effect = self.put(text.as_ref().clone());
                        match self.count() {
                            0 => self.note = Some(Note::Failed("The file holds no object.".to_string())),
                            1 => {}
                            count => self.note = Some(Note::Said(format!("The file holds {count} documents."))),
                        }
                        Effect::Editor(effect)
                    }
                    Err(error) => {
                        self.note = Some(Note::Failed(error));
                        Effect::None
                    }
                }
            }
            Event::Validate => self.send(true),
            Event::Apply => {
                if self.protect.read_only {
                    self.note = Some(Note::Failed(crate::protect::refusal("Not applied")));
                    return Effect::None;
                }
                if !self.can_send() {
                    return Effect::None;
                }
                // On a protected cluster the text is sent only after a
                // question with the cluster's name.
                if self.protect.is_protected() {
                    let manifests = self.manifests();
                    let what = match manifests.as_slice() {
                        [(_, only)] => only.title(),
                        many => format!("{} objects", many.len()),
                    };
                    let namespace = manifests.first().and_then(|(_, first)| first.namespace.clone()).filter(|first| {
                        manifests.iter().all(|(_, manifest)| manifest.namespace.as_ref() == Some(first))
                    });
                    self.ask = Some(Confirm {
                        title: format!("Apply {what}?"),
                        namespace,
                        cluster: self.context.clone(),
                        sentence: "Each is created, or changed to what the text says if it exists.".to_string(),
                        objects: manifests.iter().map(|(_, manifest)| manifest.title()).collect(),
                        action: format!("Apply {what}"),
                        destructive: false,
                    });
                    return Effect::None;
                }
                // Which objects exist is the server's to say: the last
                // dry run of this text said it, or one is asked for now.
                if !self.results.is_empty() && self.dry_run {
                    return self.apply_checked();
                }
                self.applying = true;
                self.send(true)
            }
            Event::Confirm => match self.ask.take() {
                Some(_) => self.send(false),
                None => Effect::None,
            },
            Event::Cancel => {
                // The question goes first, then the name being typed,
                // then the find bar of the editor; then the dialog.
                if self.ask.take().is_some() || std::mem::take(&mut self.discarding) {
                    return Effect::FocusEditor;
                }
                if self.naming.take().is_some() || self.removing.take().is_some() {
                    return Effect::None;
                }
                // Escape closes what is open in the tab, never the tab.
                match self.editor.dismiss() {
                    editor::Effect::None => Effect::None,
                    effect => Effect::Editor(effect),
                }
            }
            Event::Close => {
                if self.state == State::Applying {
                    return Effect::None;
                }
                // A text that was typed in is not dropped unasked.
                if self.touched {
                    self.discarding = true;
                    return Effect::None;
                }
                Effect::Close
            }
            Event::Discard => {
                if std::mem::take(&mut self.discarding) {
                    Effect::Close
                } else {
                    Effect::None
                }
            }
            Event::Sent(run, dry_run, outcomes) => {
                if run != self.run || !self.is_busy() {
                    return Effect::None;
                }
                self.state = State::Editing;
                self.editor.lock(false);
                self.dry_run = dry_run;
                let applying = std::mem::take(&mut self.applying) && dry_run;
                let documents = create::documents(self.editor.text());
                self.results = outcomes
                    .into_iter()
                    .filter_map(|(at, outcome)| {
                        let document = documents.get(at)?;
                        let title = document.manifest.as_ref().ok()?.title();
                        Some(Line { line: document.line, title, outcome })
                    })
                    .collect();
                // What the server refused is marked where it starts.
                let remarks = self
                    .results
                    .iter()
                    .filter_map(|line| {
                        let error = line.outcome.as_ref().err()?;
                        Some(Problem {
                            line: line.line.saturating_sub(1),
                            severity: Severity::Error,
                            message: plancia_ui::widget::sentence(error.clone()),
                        })
                    })
                    .collect::<Vec<_>>();
                // The dry run Apply asked for: now the apply, or its question.
                if applying {
                    return self.apply_checked();
                }
                if remarks.is_empty() { Effect::None } else { Effect::Editor(self.editor.remark(remarks)) }
            }
            Event::Show(at) => match self.results.get(at).and_then(|line| line.outcome.as_ref().ok()) {
                Some(applied) if !self.dry_run => Effect::Show(applied.kind.clone(), applied.key.clone()),
                _ => Effect::None,
            },
            Event::Naming(true) => {
                self.naming = Some(String::new());
                self.note = None;
                Effect::FocusName
            }
            Event::Naming(false) => {
                self.naming = None;
                Effect::None
            }
            Event::Name(name) => {
                if self.naming.is_some() {
                    self.naming = Some(name.chars().filter(|c| !c.is_control()).take(60).collect());
                }
                Effect::None
            }
            Event::SaveTemplate => {
                let (Some(name), Some(root)) = (self.naming.clone(), self.root.clone()) else { return Effect::None };
                if name.trim().is_empty() {
                    return Effect::None;
                }
                match create::save(&root, &name, self.editor.text()) {
                    Ok(path) => {
                        self.naming = None;
                        self.load_templates();
                        self.source = self
                            .templates
                            .iter()
                            .position(|template| template.path.as_ref() == Some(&path))
                            .map(Source::Template);
                        self.note = Some(Note::Said(format!("Saved the template {}.", name.trim())));
                    }
                    Err(error) => self.note = Some(Note::Failed(plancia_ui::widget::sentence(format!("{error}.")))),
                }
                Effect::None
            }
            Event::Removing(at) => {
                // Only a saved template can go.
                self.removing = at.filter(|at| self.templates.get(*at).is_some_and(|template| !template.is_built_in()));
                Effect::None
            }
            Event::RemoveTemplate => {
                let Some(at) = self.removing.take() else { return Effect::None };
                let Some(template) = self.templates.get(at) else { return Effect::None };
                let Some(path) = template.path.clone() else { return Effect::None };
                let name = template.name.clone();
                match create::remove(&path) {
                    Ok(()) => {
                        // The text stays in the editor; it is no longer
                        // the text of a template.
                        if self.source == Some(Source::Template(at)) {
                            self.source = None;
                        } else if let Some(Source::Template(chosen)) = &mut self.source
                            && *chosen > at
                        {
                            *chosen -= 1;
                        }
                        self.load_templates();
                        self.note = Some(Note::Said(format!("Deleted the template {name}.")));
                    }
                    Err(error) => self.note = Some(Note::Failed(plancia_ui::widget::sentence(format!("{error}.")))),
                }
                Effect::None
            }
        }
    }

    /// The sentence over the results: how the last send went.
    /// Apply, now that the server said which objects exist: at once
    /// when all are new, after a plain question when some would change.
    fn apply_checked(&mut self) -> Effect {
        let existing: Vec<String> = self
            .results
            .iter()
            .filter(|line| matches!(&line.outcome, Ok(applied) if applied.change == Change::Accepted { exists: true }))
            .map(|line| line.title.clone())
            .collect();
        if existing.is_empty() {
            return self.send(false);
        }
        // The namespace they are all in, where there is one.
        let mut places = self.results.iter().filter_map(|line| match &line.outcome {
            Ok(applied) if applied.change == (Change::Accepted { exists: true }) => Some(applied.key.namespace.clone()),
            _ => None,
        });
        let namespace = places.next().flatten().filter(|first| places.all(|place| place.as_ref() == Some(first)));
        let others = self.manifests().len().saturating_sub(existing.len());
        let (title, mut sentence) = match existing.len() {
            1 => ("Update 1 existing object?".to_string(), "It is changed to what the text says.".to_string()),
            count => {
                (format!("Update {count} existing objects?"), "They are changed to what the text says.".to_string())
            }
        };
        match others {
            0 => {}
            1 => sentence.push_str(" 1 other object is created."),
            count => sentence.push_str(&format!(" {count} other objects are created.")),
        }
        self.ask = Some(Confirm {
            title,
            namespace,
            cluster: self.context.clone(),
            sentence,
            objects: existing,
            action: "Apply".to_string(),
            destructive: false,
        });
        Effect::None
    }

    /// The sentence over the results: how the last send went.
    pub fn summary(&self) -> Option<(Tone, String)> {
        if self.results.is_empty() {
            return None;
        }
        let failed = self.results.iter().filter(|line| line.outcome.is_err()).count();
        let done = self.results.len() - failed;
        let objects = |count: usize| if count == 1 { "1 object".to_string() } else { format!("{count} objects") };
        // What a dry run would do: how many created, how many updated.
        let would = |exists: bool| {
            self.results
                .iter()
                .filter(|line| matches!(&line.outcome, Ok(applied) if applied.change == Change::Accepted { exists }))
                .count()
        };
        let parts: Vec<String> = [(would(false), "would be created"), (would(true), "would be updated")]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, word)| format!("{count} {word}"))
            .collect();
        let parts = parts.join(", ");
        Some(match (self.dry_run, failed) {
            // Green only when all of it is new: an update of what exists
            // is to be read first.
            (true, 0) => (
                if would(true) == 0 { Tone::Good } else { Tone::Heed },
                format!("The server accepts {}: {parts}. Nothing was changed yet.", objects(done)),
            ),
            (true, _) if parts.is_empty() => {
                (Tone::Bad, format!("The server refuses {} of {}. Nothing was changed.", failed, self.results.len()))
            }
            (true, _) => (
                Tone::Bad,
                format!("The server refuses {} of {}; {parts}. Nothing was changed.", failed, self.results.len()),
            ),
            (false, 0) => (Tone::Good, format!("Applied {}.", objects(done))),
            (false, _) if done == 0 => (Tone::Bad, "Nothing was applied.".to_string()),
            (false, _) => (Tone::Bad, format!("Applied {}; {} could not be.", objects(done), failed)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog(namespaces: &[&str], protect: Protection, root: Option<PathBuf>) -> Create {
        let namespaces: Vec<String> = namespaces.iter().map(|name| (*name).to_string()).collect();
        Create::new(&namespaces, "prod", protect, root)
    }

    fn applied(kind: &str, name: &str, change: Change) -> Applied {
        Applied {
            kind: ResourceKind::new("", "v1", kind, &format!("{}s", kind.to_lowercase()), true),
            key: ObjKey::new(Some("shop"), name),
            change,
        }
    }

    #[test]
    fn a_template_fills_the_editor_with_the_namespace_of_the_view() {
        let mut create = dialog(&["shop"], Protection::default(), None);
        assert_eq!(create.namespace, "shop");
        assert!(create.editor.text().contains("kind: Deployment") && create.editor.text().contains("namespace: shop"));
        assert_eq!((create.source.clone(), create.count(), create.can_send()), (Some(Source::Template(0)), 1, true));
        let service = create.templates.iter().position(|template| template.name == "Service").unwrap();
        assert_eq!(create.update(Event::Choose(service)), Effect::Editor(editor::Effect::Reveal));
        assert!(create.editor.text().starts_with("apiVersion: v1\nkind: Service"), "{}", create.editor.text());
        assert_eq!(create.source, Some(Source::Template(service)));
        // Several namespaces, or all of them: the default one.
        assert_eq!(dialog(&["a", "b"], Protection::default(), None).namespace, "default");
        assert!(dialog(&[], Protection::default(), None).editor.text().contains("namespace: default"));
    }

    #[test]
    fn a_file_is_read_into_the_editor_and_its_documents_are_sent_in_order() {
        let mut create = dialog(&["shop"], Protection::default(), None);
        let path = PathBuf::from("/tmp/all.yaml");
        assert_eq!(create.update(Event::File(path.clone())), Effect::ReadFile(path.clone()));
        assert_eq!(create.state, State::Reading);
        let text = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: a\n---\nkind: Oops\n---\napiVersion: v1\nkind: Secret\nmetadata:\n  name: b\n";
        let _ = create.update(Event::Read(path.clone(), Ok(Arc::new(text.to_string()))));
        assert_eq!((create.state, create.source.clone()), (State::Editing, Some(Source::File(path))));
        assert_eq!(create.editor.text(), text);
        assert_eq!(create.note, Some(Note::Said("The file holds 3 documents.".into())));
        // A document that is no object stops the send, and says where.
        assert!(create.editor.has_errors() && !create.can_send());
        assert_eq!(create.editor.problems()[0].line, 5);
        assert_eq!(create.update(Event::Validate), Effect::None);
        let fixed = text.replace("kind: Oops\n", "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: team\n");
        let _ = create.put(fixed);
        let Effect::Send { run, dry_run: true, manifests, namespace } = create.update(Event::Validate) else {
            panic!("a dry run is sent")
        };
        let titles: Vec<String> = manifests.iter().map(|(_, manifest)| manifest.title()).collect();
        assert_eq!(titles, ["ConfigMap a", "Namespace team", "Secret b"]);
        assert_eq!((namespace.as_str(), create.state), ("shop", State::Checking));
        // An answer to an older send is not this one's.
        assert_eq!(create.update(Event::Sent(run - 1, true, Vec::new())), Effect::None);
        assert_eq!(create.state, State::Checking);
        let outcomes = vec![
            (0, Ok(applied("ConfigMap", "a", Change::Accepted { exists: false }))),
            (1, Err("namespaces \"team\" is forbidden".to_string())),
            (2, Ok(applied("Secret", "b", Change::Accepted { exists: true }))),
        ];
        let _ = create.update(Event::Sent(run, true, outcomes));
        assert_eq!(create.state, State::Editing);
        assert_eq!(create.results.len(), 3);
        assert_eq!((create.results[1].line, create.results[1].title.as_str()), (6, "Namespace team"));
        assert_eq!(
            create.summary(),
            Some((
                Tone::Bad,
                "The server refuses 1 of 3; 1 would be created, 1 would be updated. Nothing was changed.".into()
            ))
        );
        // The refusal is marked on the document's first line.
        assert!(
            create.editor.problems().iter().any(|problem| problem.line == 5 && problem.message.starts_with("Server:"))
        );
        // A dry run leads nowhere.
        assert_eq!(create.update(Event::Show(0)), Effect::None);
        // A file that cannot be read says so and leaves the text.
        let _ = create.update(Event::File(PathBuf::from("/tmp/x.yaml")));
        let _ = create.update(Event::Read(PathBuf::from("/tmp/x.yaml"), Err("The file x.yaml is not text.".into())));
        assert_eq!(create.note, Some(Note::Failed("The file x.yaml is not text.".into())));
        assert!(create.editor.text().contains("kind: Namespace"));
    }

    #[test]
    fn applying_reports_each_document_and_leads_to_what_it_made() {
        let mut create = dialog(&["shop"], Protection::default(), None);
        // Apply first asks the server which objects exist. All new: the
        // apply follows at once.
        let Effect::Send { run, dry_run: true, .. } = create.update(Event::Apply) else {
            panic!("a dry run is sent first")
        };
        let new = applied("Deployment", "my-app", Change::Accepted { exists: false });
        let Effect::Send { run, dry_run: false, manifests, .. } =
            create.update(Event::Sent(run, true, vec![(0, Ok(new))]))
        else {
            panic!("an apply is sent")
        };
        assert_eq!((manifests.len(), create.state, create.ask.is_some()), (1, State::Applying, false));
        // Nothing else starts while it is on its way.
        assert_eq!(create.update(Event::Validate), Effect::None);
        assert_eq!(create.update(Event::Choose(3)), Effect::None);
        let made = applied("Deployment", "my-app", Change::Created);
        let _ = create.update(Event::Sent(run, false, vec![(0, Ok(made.clone()))]));
        assert_eq!(create.summary(), Some((Tone::Good, "Applied 1 object.".into())));
        assert_eq!(create.update(Event::Show(0)), Effect::Show(made.kind, made.key));
        // Typing makes what the server said stale.
        let _ = create.update(Event::Editor(editor::Event::Action(TextAction::Edit(TextEdit::Insert('#')))));
        assert!(create.results.is_empty() && create.summary().is_none());
        // Escape never closes the tab. Closing it with a text that was
        // typed in asks first: Cancel keeps it, Discard lets it go.
        assert_eq!(create.update(Event::Cancel), Effect::None);
        assert!(!create.discarding);
        assert_eq!(create.update(Event::Discard), Effect::None, "nothing was asked");
        assert_eq!(create.update(Event::Close), Effect::None);
        assert!(create.discarding);
        assert_eq!(create.update(Event::Cancel), Effect::FocusEditor);
        assert!(!create.discarding);
        let _ = create.update(Event::Close);
        assert_eq!(create.update(Event::Discard), Effect::Close);
        // Untouched, it closes at once.
        let _ = create.update(Event::Choose(1));
        assert_eq!(create.update(Event::Cancel), Effect::None);
        assert_eq!(create.update(Event::Close), Effect::Close);
    }

    #[test]
    fn objects_that_exist_are_counted_and_asked_about_before_they_are_updated() {
        let mut create = dialog(&["shop"], Protection::default(), None);
        let text = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: a\n---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: b\n---\napiVersion: v1\nkind: Secret\nmetadata:\n  name: c\n";
        let _ = create.put(text.to_string());
        let checked = || {
            vec![
                (0, Ok(applied("ConfigMap", "a", Change::Accepted { exists: false }))),
                (1, Ok(applied("ConfigMap", "b", Change::Accepted { exists: true }))),
                (2, Ok(applied("Secret", "c", Change::Accepted { exists: false }))),
            ]
        };
        // Validate says how many of each.
        let Effect::Send { run, dry_run: true, .. } = create.update(Event::Validate) else { panic!("a dry run") };
        let _ = create.update(Event::Sent(run, true, checked()));
        let said = "The server accepts 3 objects: 2 would be created, 1 would be updated. Nothing was changed yet.";
        assert_eq!(create.summary(), Some((Tone::Heed, said.into())));
        // Apply after it needs no second dry run: it asks at once.
        assert_eq!(create.update(Event::Apply), Effect::None);
        let ask = create.ask.clone().expect("a question");
        assert_eq!(ask.title, "Update 1 existing object?");
        assert_eq!(ask.namespace.as_deref(), Some("shop"));
        assert_eq!(ask.sentence, "It is changed to what the text says. 2 other objects are created.");
        assert_eq!(
            (ask.objects, ask.action.as_str(), ask.destructive),
            (vec!["ConfigMap b".to_string()], "Apply", false)
        );
        assert!(!create.guarded(), "a plain question");
        // Cancelled, nothing is sent; confirmed, the apply goes.
        assert_eq!(create.update(Event::Cancel), Effect::FocusEditor);
        let _ = create.update(Event::Apply);
        assert!(matches!(create.update(Event::Confirm), Effect::Send { dry_run: false, .. }));
        let run = create.run;
        let _ = create.update(Event::Sent(run, false, Vec::new()));

        // Without a Validate before it, Apply asks the server first and
        // then the user.
        let _ = create.put(text.to_string());
        let Effect::Send { run, dry_run: true, .. } = create.update(Event::Apply) else { panic!("a dry run") };
        assert_eq!(create.update(Event::Sent(run, true, checked())), Effect::None);
        assert_eq!(create.ask.as_ref().map(|ask| ask.title.as_str()), Some("Update 1 existing object?"));
        // Several: the plural.
        let _ = create.update(Event::Cancel);
        let both = vec![
            (0, Ok(applied("ConfigMap", "a", Change::Accepted { exists: true }))),
            (1, Ok(applied("ConfigMap", "b", Change::Accepted { exists: true }))),
            (2, Ok(applied("Secret", "c", Change::Accepted { exists: false }))),
        ];
        let Effect::Send { run, .. } = create.update(Event::Validate) else { panic!("a dry run") };
        let _ = create.update(Event::Sent(run, true, both));
        let _ = create.update(Event::Apply);
        let ask = create.ask.clone().unwrap();
        assert_eq!(ask.title, "Update 2 existing objects?");
        assert_eq!(ask.sentence, "They are changed to what the text says. 1 other object is created.");
    }

    #[test]
    fn a_protected_cluster_asks_first_and_a_read_only_one_only_validates() {
        let protected = Protection { name: Some("Prod EU".into()), read_only: false };
        let mut create = dialog(&["shop"], protected, None);
        assert!(!create.guarded());
        // The server's dry run is not asked about.
        assert!(matches!(create.update(Event::Validate), Effect::Send { dry_run: true, .. }));
        let run = create.run;
        let _ = create.update(Event::Sent(run, true, Vec::new()));
        assert_eq!(create.update(Event::Apply), Effect::None);
        let ask = create.ask.clone().expect("a question");
        assert_eq!(ask.title, "Apply Deployment shop/my-app?");
        assert_eq!((ask.namespace.as_deref(), ask.cluster.as_str()), (Some("shop"), "prod"));
        assert!(create.guarded());
        // Cancel leaves the question, not the dialog.
        assert_eq!(create.update(Event::Cancel), Effect::FocusEditor);
        assert!(create.ask.is_none() && !create.guarded());
        let _ = create.update(Event::Apply);
        assert!(matches!(create.update(Event::Confirm), Effect::Send { dry_run: false, .. }));

        let mut create = dialog(&["shop"], Protection { name: None, read_only: true }, None);
        assert!(matches!(create.update(Event::Validate), Effect::Send { dry_run: true, .. }));
        let run = create.run;
        let _ = create.update(Event::Sent(run, true, Vec::new()));
        assert_eq!(create.update(Event::Apply), Effect::None);
        assert!(matches!(&create.note, Some(Note::Failed(said)) if said.contains("read-only in Plancia")));
        assert_eq!(create.state, State::Editing);
    }

    #[test]
    fn the_text_is_kept_as_a_template_and_a_saved_template_can_be_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("templates");
        let mut create = dialog(&["shop"], Protection::default(), Some(root.clone()));
        let built_in = create.templates.len();
        assert_eq!(create.update(Event::Naming(true)), Effect::FocusName);
        let _ = create.update(Event::Name("Web\tapp".into()));
        assert_eq!(create.naming.as_deref(), Some("Webapp"), "no control characters in a name");
        let _ = create.update(Event::Name("Web app".into()));
        let _ = create.update(Event::SaveTemplate);
        assert_eq!(create.note, Some(Note::Said("Saved the template Web app.".into())));
        assert_eq!(create.templates.len(), built_in + 1);
        assert_eq!(create.source, Some(Source::Template(built_in)));
        assert!(create.naming.is_none() && root.join("web-app.yaml").is_file());
        // The same name again is refused and the field stays.
        let _ = create.update(Event::Naming(true));
        let _ = create.update(Event::Name("web app".into()));
        let _ = create.update(Event::SaveTemplate);
        assert!(matches!(&create.note, Some(Note::Failed(said)) if said.contains("already a template")));
        assert!(create.naming.is_some());
        let _ = create.update(Event::Naming(false));

        // The next dialog has it, and it fills the editor.
        let mut create = dialog(&["other"], Protection::default(), Some(root.clone()));
        assert_eq!(create.templates[built_in].name, "Web app");
        let _ = create.update(Event::Choose(built_in));
        assert!(create.editor.text().contains("kind: Deployment"));
        // A built-in template cannot be deleted; a saved one asks first.
        let _ = create.update(Event::Removing(Some(0)));
        assert_eq!(create.removing, None);
        let _ = create.update(Event::Removing(Some(built_in)));
        assert_eq!(create.removing, Some(built_in));
        let _ = create.update(Event::Removing(None));
        assert!(root.join("web-app.yaml").is_file(), "kept");
        let _ = create.update(Event::Removing(Some(built_in)));
        let _ = create.update(Event::RemoveTemplate);
        assert_eq!(create.note, Some(Note::Said("Deleted the template Web app.".into())));
        assert!(!root.join("web-app.yaml").exists() && create.templates.len() == built_in);
        assert!(create.source.is_none() && create.editor.text().contains("kind: Deployment"), "the text stays");
    }

    #[test]
    fn only_yaml_and_json_files_are_taken_from_a_drop() {
        for name in ["a.yaml", "b.YML", "c.json", "/x/y/all.Yaml"] {
            assert!(is_manifest_file(Path::new(name)), "{name}");
        }
        for name in ["a.txt", "yaml", "b.yaml.bak", "c", "d.png"] {
            assert!(!is_manifest_file(Path::new(name)), "{name}");
        }
    }
}
