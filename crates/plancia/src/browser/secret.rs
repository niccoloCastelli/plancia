//! The values of the Secret in the side panel, edited decoded.
//!
//! The Secret is read whole when the edit starts; each value that is
//! text becomes a text field and each that is not is kept as the bytes
//! it is. Saving sends only what changed (`plancia_core::secret::patch`)
//! with the resource version the edit started from, so a Secret that
//! changed meanwhile is not overwritten: the edit is told and can start
//! over from the latest.
//!
//! Decoded values live only here and in the panel, in memory: nothing in
//! this module prints, logs or stores one, and the `Debug` of its types
//! leaves them out.

use std::fmt;
use std::sync::Arc;

use iced::widget::text_editor::{self, Content};
use plancia_core::DynamicObject;
use plancia_core::secret::{self, Sealed, Value};

/// Where an edit of a Secret's values stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The Secret is being read whole.
    Loading,
    Editing,
    Saving,
    /// The Secret could not be read, or the server refused the change.
    Failed(String),
    /// The Secret changed in the cluster after the edit started.
    Conflict,
}

/// The value of a row.
pub enum Draft {
    Text {
        content: Content,
        /// The bytes it had when read; `None` for a new row.
        original: Option<Vec<u8>>,
        /// Something was typed in it: until then the original bytes are
        /// what is saved, whatever the field makes of them.
        edited: bool,
    },
    /// Not text: kept as it is, shown by its size.
    Binary(Vec<u8>),
}

/// One key of the Secret while it is edited.
pub struct Row {
    /// Names the row for as long as the edit lasts.
    pub id: u64,
    pub key: String,
    pub value: Draft,
    /// The value shows; otherwise it is hidden behind dots.
    pub shown: bool,
    /// What is wrong with the key, said when a save was tried.
    pub problem: Option<String>,
    /// The bin was pressed: the key goes when the edit is saved, and
    /// until then it can be brought back.
    pub removed: bool,
}

impl Row {
    /// The bytes to save.
    fn bytes(&self) -> Vec<u8> {
        match &self.value {
            Draft::Text { original: Some(original), edited: false, .. } => original.clone(),
            Draft::Text { content, .. } => content.text().into_bytes(),
            Draft::Binary(bytes) => bytes.clone(),
        }
    }

    /// A row that was added and holds nothing yet: no key, no value. It
    /// is not part of what is saved and has nothing wrong with it.
    pub fn is_blank(&self) -> bool {
        match &self.value {
            Draft::Text { content, original: None, .. } => self.key.is_empty() && content.text().is_empty(),
            _ => false,
        }
    }

    /// Whether the value is text whose last character is a line break:
    /// easy to miss in a field, and often not meant.
    pub fn ends_with_break(&self) -> bool {
        match &self.value {
            Draft::Text { original: Some(original), edited: false, .. } => original.ends_with(b"\n"),
            Draft::Text { content, .. } => content.text().ends_with('\n'),
            Draft::Binary(_) => false,
        }
    }

    /// "Binary, 2 bytes" for a value that is not text.
    pub fn binary(&self) -> Option<String> {
        match &self.value {
            Draft::Binary(bytes) => Some(Value::Binary(bytes.clone()).size_words()),
            Draft::Text { .. } => None,
        }
    }
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row").field("id", &self.id).field("key", &self.key).field("shown", &self.shown).finish()
    }
}

/// What the user does with the values of a Secret.
#[derive(Clone)]
pub enum Event {
    /// Show or hide the value at this position of the panel's data.
    Show(usize, bool),
    /// Start editing: the Secret is read whole first.
    Begin,
    Cancel,
    Save,
    /// After a conflict: start over from the Secret as it is now.
    Reload,
    Add,
    /// The rows below are named by their id. Mark the key as removed:
    /// it goes when the edit is saved.
    Remove(u64),
    /// Bring a removed key back.
    Restore(u64),
    Key(u64, String),
    Value(u64, text_editor::Action),
    Reveal(u64, bool),
}

impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Show(at, shown) => write!(f, "Show({at}, {shown})"),
            Event::Begin => f.write_str("Begin"),
            Event::Cancel => f.write_str("Cancel"),
            Event::Save => f.write_str("Save"),
            Event::Reload => f.write_str("Reload"),
            Event::Add => f.write_str("Add"),
            Event::Remove(id) => write!(f, "Remove({id})"),
            Event::Restore(id) => write!(f, "Restore({id})"),
            Event::Key(id, _) => write!(f, "Key({id}, ..)"),
            // What is typed into a value is never printed.
            Event::Value(id, _) => write!(f, "Value({id}, ..)"),
            Event::Reveal(id, shown) => write!(f, "Reveal({id}, {shown})"),
        }
    }
}

/// The values of the Secret in the side panel while they are edited.
#[derive(Debug)]
pub struct SecretEdit {
    pub state: State,
    pub rows: Vec<Row>,
    /// The Secret as it was read: what the change is worked out against.
    object: Option<Arc<DynamicObject>>,
    /// The change that waits for the answer to a question.
    pending: Option<Sealed>,
    next: u64,
    /// What owns the Secret and may write its values again, as
    /// "ExternalSecret/db".
    pub owner: Option<String>,
}

/// The widget id of the key field of a row, for focus and tests.
pub fn key_id(row: u64) -> String {
    format!("secret-key-{row}")
}

/// What trying to save came to.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Keys are wrong: they say so on their rows.
    Invalid,
    /// Nothing differs from the Secret as read.
    Unchanged,
    Change(Sealed),
}

impl SecretEdit {
    pub fn loading() -> Self {
        Self { state: State::Loading, rows: Vec::new(), object: None, pending: None, next: 0, owner: None }
    }

    /// The Secret arrived. `shown` says whether the value of a key was
    /// already showing in the panel. `Err` when it cannot be edited.
    pub fn load(&mut self, object: Arc<DynamicObject>, shown: impl Fn(&str) -> bool) -> Result<(), String> {
        if secret::is_immutable(&object) {
            return Err("This Secret is immutable: its values cannot be changed. To change them, delete it and create it again.".to_string());
        }
        let entries = secret::entries(&object);
        let stored = object.data.get("data").and_then(|data| data.as_object()).map_or(0, |data| data.len());
        if entries.len() != stored {
            return Err("This Secret holds a value that is not base64: it is not edited here.".to_string());
        }
        self.rows = entries
            .into_iter()
            .enumerate()
            .map(|(id, (key, value))| {
                let shown = shown(&key);
                let value = match value {
                    Value::Text(text) => Draft::Text {
                        content: Content::with_text(&text),
                        original: Some(text.into_bytes()),
                        edited: false,
                    },
                    Value::Binary(bytes) => Draft::Binary(bytes),
                };
                Row { id: id as u64, key, value, shown, problem: None, removed: false }
            })
            .collect();
        self.next = self.rows.len() as u64;
        self.owner = object
            .metadata
            .owner_references
            .iter()
            .flatten()
            .next()
            .map(|owner| format!("{}/{}", owner.kind, owner.name));
        self.object = Some(object);
        self.state = State::Editing;
        Ok(())
    }

    fn row(&mut self, id: u64) -> Option<&mut Row> {
        self.rows.iter_mut().find(|row| row.id == id)
    }

    /// Whether the rows can be changed now.
    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Editing | State::Failed(_)) && self.object.is_some()
    }

    /// Add an empty row, shown; its id.
    pub fn add(&mut self) -> Option<u64> {
        if !self.is_open() {
            return None;
        }
        let id = self.next;
        self.next += 1;
        let value = Draft::Text { content: Content::new(), original: None, edited: true };
        self.rows.push(Row { id, key: String::new(), value, shown: true, problem: None, removed: false });
        Some(id)
    }

    /// Mark a key as removed, or bring it back. It stays in its place,
    /// struck out, until the edit is saved; a row that was added here and
    /// never named has nothing to bring back and goes at once.
    pub fn remove(&mut self, id: u64, removed: bool) {
        if !self.is_open() {
            return;
        }
        if removed && self.rows.iter().any(|row| row.id == id && row.is_blank()) {
            self.rows.retain(|row| row.id != id);
        } else if let Some(row) = self.row(id) {
            row.removed = removed;
        }
        self.check();
    }

    pub fn rename(&mut self, id: u64, key: String) {
        if !self.is_open() {
            return;
        }
        if let Some(row) = self.row(id).filter(|row| !row.removed) {
            row.key = key.chars().filter(|c| !c.is_control()).collect();
        }
        self.check();
    }

    pub fn reveal(&mut self, id: u64, shown: bool) {
        if let Some(row) = self.row(id) {
            row.shown = shown;
        }
    }

    /// An action in the field of a value: typing, the caret, a selection.
    pub fn type_in(&mut self, id: u64, action: text_editor::Action) {
        let open = self.is_open();
        let Some(row) = self.row(id) else { return };
        let Draft::Text { content, edited, .. } = &mut row.value else { return };
        if action.is_edit() {
            if !open || row.removed {
                return;
            }
            *edited = true;
        }
        let edit = action.is_edit();
        content.perform(action);
        if edit {
            self.check();
        }
    }

    /// Whether leaving now would lose something: the rows differ from
    /// the Secret as it was read, and the change is not on its way.
    pub fn is_changed(&self) -> bool {
        let Some(object) = &self.object else { return false };
        if matches!(self.state, State::Loading | State::Saving) {
            return false;
        }
        let wanted: Vec<(String, Vec<u8>)> = self
            .rows
            .iter()
            .filter(|row| !row.removed && !row.is_blank())
            .map(|row| (row.key.clone(), row.bytes()))
            .collect();
        !matches!(secret::patch(object, &wanted), Ok(None))
    }

    /// Whether Save has something to send that the server can take: the
    /// rows differ from the Secret and no key is wrong.
    pub fn can_save(&self) -> bool {
        self.is_open() && self.rows.iter().all(|row| row.problem.is_none()) && self.is_changed()
    }

    /// Say on each row what is wrong with its key, as it is typed. A row
    /// that was added and holds nothing yet is left alone.
    pub fn check(&mut self) {
        let _ = self.seal();
    }

    /// Hide every value again.
    pub fn hide_all(&mut self) {
        for row in &mut self.rows {
            row.shown = false;
        }
    }

    /// Work out the change that makes the Secret what the rows say.
    pub fn seal(&mut self) -> Outcome {
        let Some(object) = self.object.clone() else { return Outcome::Invalid };
        // The keys marked as removed are not among what is wanted, nor
        // is a row that was added and left empty.
        let kept: Vec<usize> =
            (0..self.rows.len()).filter(|at| !self.rows[*at].removed && !self.rows[*at].is_blank()).collect();
        let wanted: Vec<(String, Vec<u8>)> =
            kept.iter().map(|at| (self.rows[*at].key.clone(), self.rows[*at].bytes())).collect();
        for row in &mut self.rows {
            row.problem = None;
        }
        match secret::patch(&object, &wanted) {
            Ok(Some(sealed)) => Outcome::Change(sealed),
            Ok(None) => Outcome::Unchanged,
            Err(problems) => {
                for (at, problem) in problems {
                    if let Some(row) = kept.get(at).and_then(|at| self.rows.get_mut(*at)) {
                        row.problem = Some(problem);
                    }
                }
                Outcome::Invalid
            }
        }
    }

    /// Keep a change until the question about it is answered.
    pub fn hold(&mut self, sealed: Sealed) {
        self.pending = Some(sealed);
    }

    /// The change that waited.
    pub fn take_held(&mut self) -> Option<Sealed> {
        self.pending.take()
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::text_editor::{Action, Edit};
    use serde_json::json;

    use super::*;

    fn secret(data: serde_json::Value) -> Arc<DynamicObject> {
        Arc::new(
            serde_json::from_value(json!({
                "apiVersion": "v1", "kind": "Secret", "type": "Opaque",
                "metadata": {"name": "db", "namespace": "shop", "resourceVersion": "7"},
                "data": data,
            }))
            .unwrap(),
        )
    }

    fn editing(data: serde_json::Value) -> SecretEdit {
        let mut edit = SecretEdit::loading();
        edit.load(secret(data), |key| key == "user").unwrap();
        edit
    }

    fn type_text(edit: &mut SecretEdit, id: u64, text: &str) {
        edit.type_in(id, Action::SelectAll);
        edit.type_in(id, Action::Edit(Edit::Paste(Arc::new(text.to_string()))));
    }

    #[test]
    fn a_value_goes_through_the_text_field_and_back_unchanged() {
        // What a field gives back for a text is that text: also with a
        // last newline, several lines, Windows line ends, and nothing.
        for text in ["secret", "line\n", "two\nlines", "a\r\nb\r\n", "", "  spaced  ", "tab\there", "\n"] {
            let content: Content = Content::with_text(text);
            assert_eq!(content.text(), text, "{text:?}");
        }
    }

    #[test]
    fn untouched_values_are_saved_as_they_were_read() {
        // "line\n", two bytes that are no text, "admin".
        let mut edit = editing(json!({"note": "bGluZQo=", "key": "/+8=", "user": "YWRtaW4="}));
        assert_eq!(edit.state, State::Editing);
        let shown: Vec<bool> = edit.rows.iter().map(|row| row.shown).collect();
        assert_eq!(shown, [false, false, true], "what showed in the panel shows in the edit");
        assert_eq!(edit.rows[1].binary().as_deref(), Some("Binary, 2 bytes"));
        // Moving the caret in a value is not a change.
        edit.type_in(0, Action::SelectAll);
        assert_eq!(edit.seal(), Outcome::Unchanged);
        assert!(!edit.is_changed(), "nothing to lose yet");
        // A value that ends with a line break says so, before and after
        // it is typed in.
        let breaks: Vec<bool> = edit.rows.iter().map(Row::ends_with_break).collect();
        assert_eq!(breaks, [true, false, false]);
        type_text(&mut edit, 2, "admin\n");
        assert!(edit.rows[2].ends_with_break() && edit.is_changed());
        type_text(&mut edit, 2, "admin");
        assert!(!edit.rows[2].ends_with_break() && !edit.is_changed());
        edit.remove(0, true);
        assert!(edit.is_changed());
        edit.remove(0, false);
        edit.hide_all();
        assert!(edit.rows.iter().all(|row| !row.shown));
        // Typing into a binary value does nothing.
        type_text(&mut edit, 1, "oops");
        assert_eq!(edit.seal(), Outcome::Unchanged);
    }

    #[test]
    fn values_are_edited_as_text_and_keys_added_renamed_and_removed() {
        let mut edit = editing(json!({"note": "bGluZQo=", "key": "/+8=", "user": "YWRtaW4="}));
        type_text(&mut edit, 0, "first\nsecond");
        edit.rename(1, "cert".into());
        edit.remove(2, true);
        // The key stays in its place, marked, and takes no typing.
        assert!(edit.rows[2].removed && edit.rows.len() == 3);
        type_text(&mut edit, 2, "ignored");
        edit.rename(2, "ignored".into());
        assert_eq!(edit.rows[2].key, "user");
        let added = edit.add().unwrap();
        assert!(edit.rows.last().unwrap().shown, "a new row shows what is typed in it");
        edit.rename(added, "token".into());
        type_text(&mut edit, added, "t-1");
        let Outcome::Change(sealed) = edit.seal() else { panic!("a change") };
        assert_eq!(
            sealed.patch(),
            &json!({
                "data": {"key": null, "user": null, "note": "Zmlyc3QKc2Vjb25k", "cert": "/+8=", "token": "dC0x"},
                "metadata": {"resourceVersion": "7"},
            })
        );
        // A removed key that is brought back is as it was.
        let mut edit = editing(json!({"user": "YWRtaW4=", "key": "/+8="}));
        edit.remove(0, true);
        edit.remove(1, true);
        let Outcome::Change(sealed) = edit.seal() else { panic!("a change") };
        assert_eq!(sealed.counts(), (0, 2));
        edit.remove(0, false);
        edit.remove(1, false);
        assert_eq!(edit.seal(), Outcome::Unchanged);
        // A removed key does not clash with a new one of its name, and a
        // row that was added and left empty simply goes.
        edit.remove(0, true);
        let again = edit.add().unwrap();
        edit.rename(again, "user".into());
        type_text(&mut edit, again, "root");
        let blank = edit.add().unwrap();
        edit.remove(blank, true);
        assert_eq!(edit.rows.len(), 3);
        let Outcome::Change(sealed) = edit.seal() else { panic!("a change") };
        assert_eq!(sealed.patch()["data"], json!({"user": "cm9vdA=="}));
        // Typed and then put back as it was: nothing to send for it.
        let mut edit = editing(json!({"user": "YWRtaW4="}));
        type_text(&mut edit, 0, "admin");
        assert_eq!(edit.seal(), Outcome::Unchanged);
    }

    #[test]
    fn wrong_keys_say_so_on_their_rows_and_nothing_is_sent() {
        let mut edit = editing(json!({"user": "YWRtaW4="}));
        assert!(!edit.can_save(), "nothing changed");
        // A row that was just added has nothing wrong with it, and is
        // not part of what would be saved.
        let empty = edit.add().unwrap();
        assert_eq!(edit.rows[1].problem, None);
        assert!(!edit.can_save() && !edit.is_changed());
        // Once it has a value and no key, it says so, as it is typed.
        type_text(&mut edit, empty, "secret");
        let twin = edit.add().unwrap();
        edit.rename(twin, "user".into());
        let problems: Vec<Option<&str>> = edit.rows.iter().map(|row| row.problem.as_deref()).collect();
        assert_eq!(problems, [None, Some("A key needs a name."), Some("There are two keys named user.")]);
        assert!(!edit.can_save() && edit.is_changed());
        assert_eq!(edit.seal(), Outcome::Invalid);
        // Naming the keys takes the remarks away, and Save can go.
        edit.rename(empty, "pass\tword".into());
        assert_eq!(edit.rows[1].key, "password");
        assert_eq!(edit.rows[1].problem, None);
        edit.rename(twin, "user2".into());
        assert!(edit.rows.iter().all(|row| row.problem.is_none()) && edit.can_save());
    }

    #[test]
    fn an_immutable_secret_is_not_edited_and_nothing_prints_a_value() {
        let object: DynamicObject = serde_json::from_value(json!({
            "metadata": {"name": "fixed"}, "immutable": true, "data": {"user": "YWRtaW4="},
        }))
        .unwrap();
        let mut edit = SecretEdit::loading();
        assert!(edit.load(Arc::new(object), |_| false).unwrap_err().contains("immutable"));
        let mut edit = editing(json!({"user": "YWRtaW4="}));
        assert_eq!(edit.owner, None);
        type_text(&mut edit, 0, "hunter2");
        let typed = Event::Value(0, Action::Edit(Edit::Paste(Arc::new("hunter2".to_string()))));
        let Outcome::Change(sealed) = edit.seal() else { panic!("a change") };
        let printed = format!("{:?} {typed:?} {sealed:?}", edit.rows);
        assert!(!printed.contains("hunter2") && !printed.contains("aHVudGVy"), "{printed}");
        // While it is being saved the rows are not changed.
        edit.state = State::Saving;
        type_text(&mut edit, 0, "later");
        edit.remove(0, true);
        assert!(edit.add().is_none());
        assert_eq!(edit.rows.len(), 1);
        edit.state = State::Editing;
        assert_eq!(edit.seal(), Outcome::Change(sealed));
    }
}
