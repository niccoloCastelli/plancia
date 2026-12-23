//! Taking a cluster out of a kubeconfig file: the one place Plancia
//! edits a kubeconfig.
//!
//! What goes is the context, from the file that defines it, and with it
//! the cluster entry and the user entry it names, each only when it is
//! in that same file and no other context of any file Plancia reads
//! still names it. `current-context` is emptied when it named the
//! context. Nothing else in the file changes: the entries are cut out of
//! the text as it was written, so comments, order and layout stay.
//!
//! A file whose layout the cut cannot follow (a kubeconfig written as
//! JSON, lists in flow style) is written again whole from what it says,
//! which loses its comments and layout; [`Plan::rewritten`] says so
//! before anything is done.
//!
//! Either way the new text is read back and compared with what the old
//! one said less the entries: a file is only ever replaced by exactly
//! that. It is replaced in one step (written beside itself, then moved
//! over itself), with the permissions it had.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Why a cluster could not be taken out of its kubeconfig file.
#[derive(Debug, thiserror::Error)]
pub enum RemoveError {
    #[error("{} could not be read: {message}", path.display())]
    Read { path: PathBuf, message: String },
    #[error("{} has no context named {context} any more", path.display())]
    Missing { path: PathBuf, context: String },
    #[error("{} changed since the question was asked: nothing was removed", path.display())]
    Changed { path: PathBuf },
    #[error("{} could not be edited safely: {message}. Nothing was changed", path.display())]
    Unsafe { path: PathBuf, message: String },
    #[error("{} could not be written: {message}", path.display())]
    Write { path: PathBuf, message: String },
}

/// What happens to the cluster entry or the user entry a context names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    /// It is in the file and nothing else names it: it goes too.
    Removed,
    /// Other contexts name it, so it stays: their names.
    UsedBy(Vec<String>),
    /// It is not in this file, so there is nothing to remove here.
    Elsewhere,
}

/// A cluster entry or a user entry, and what happens to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub fate: Fate,
}

/// What taking a context out of its file does, worked out from the
/// files as they are now. It holds names only, never a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The file that is edited.
    pub path: PathBuf,
    pub context: String,
    /// The cluster and the user the context names, where it names one.
    pub cluster: Option<Entry>,
    pub user: Option<Entry>,
    /// The file's `current-context` names the context and is emptied.
    pub current: bool,
    /// The file is written again whole: its comments and layout are lost.
    pub rewritten: bool,
}

const SECTIONS: [&str; 3] = ["contexts", "clusters", "users"];

/// What removing `context` from `source` would do. `files` are all the
/// kubeconfig files Plancia reads: a cluster or a user entry stays when
/// a context of any of them still names it.
///
/// This reads files, so call it off the UI thread.
pub fn plan(files: &[PathBuf], source: &Path, context: &str) -> Result<Plan, RemoveError> {
    prepare(files, source, context).map(|(plan, _)| plan)
}

/// Do what `plan` says. The files are read again first: when they no
/// longer give the same plan, nothing is written.
pub fn remove(files: &[PathBuf], plan: &Plan) -> Result<(), RemoveError> {
    let (now, text) = prepare(files, &plan.path, &plan.context)?;
    if now != *plan {
        return Err(RemoveError::Changed { path: plan.path.clone() });
    }
    replace(&plan.path, &text)
        .map_err(|err| RemoveError::Write { path: plan.path.clone(), message: crate::kubeconfig::error_chain(&err) })
}

/// The plan, and the text the file is replaced with.
fn prepare(files: &[PathBuf], source: &Path, context: &str) -> Result<(Plan, String), RemoveError> {
    let read = |message: String| RemoveError::Read { path: source.to_path_buf(), message };
    let risky = |message: &str| RemoveError::Unsafe { path: source.to_path_buf(), message: message.to_string() };
    let text = std::fs::read_to_string(source).map_err(|err| read(crate::kubeconfig::error_chain(&err)))?;
    let before: Value = serde_saphyr::from_str(&text).map_err(|err| read(err.to_string()))?;
    let Some((cluster, user)) = contexts_of(&before).into_iter().find(|(name, ..)| name == context).map(|c| (c.1, c.2))
    else {
        return Err(RemoveError::Missing { path: source.to_path_buf(), context: context.to_string() });
    };

    // Every other context of every file, with the cluster and the user
    // it names.
    let mut others: Vec<(String, String, String)> =
        contexts_of(&before).into_iter().filter(|(name, ..)| name != context).collect();
    for file in files.iter().filter(|file| file.as_path() != source) {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let Ok(value) = serde_saphyr::from_str::<Value>(&text) else { continue };
        others.extend(contexts_of(&value));
    }
    let fate = |section: &str, name: &str, of: fn(&(String, String, String)) -> &String| {
        if name.is_empty() {
            return None;
        }
        let mut users: Vec<String> = others.iter().filter(|other| of(other) == name).map(|o| o.0.clone()).collect();
        users.dedup();
        let fate = if !names_of(&before, section).iter().any(|n| n == name) {
            Fate::Elsewhere
        } else if users.is_empty() {
            Fate::Removed
        } else {
            Fate::UsedBy(users)
        };
        Some(Entry { name: name.to_string(), fate })
    };
    let cluster = fate("clusters", &cluster, |other| &other.1);
    let user = fate("users", &user, |other| &other.2);
    let current = before.get("current-context").and_then(Value::as_str) == Some(context);

    // What goes: (section, name).
    let mut cuts = vec![("contexts", context.to_string())];
    for (section, entry) in [("clusters", &cluster), ("users", &user)] {
        if let Some(Entry { name, fate: Fate::Removed }) = entry {
            cuts.push((section, name.clone()));
        }
    }
    // What the file has to say afterwards.
    let mut wanted = before.clone();
    for (section, name) in &cuts {
        if let Some(Value::Array(items)) = wanted.get_mut(*section) {
            items.retain(|item| item.get("name").and_then(Value::as_str) != Some(name));
        }
    }
    if current && let Some(object) = wanted.as_object_mut() {
        object.insert("current-context".into(), Value::String(String::new()));
    }

    // Cut out of the text as written; failing that, written again whole.
    let cut = || {
        let mut text = text.clone();
        for (section, name) in &cuts {
            text = strike(&text, section, name)?;
        }
        if current {
            text = empty_current(&text)?;
        }
        says(&text, &wanted).then_some(text)
    };
    let (text, rewritten) = match cut() {
        Some(text) => (text, false),
        None => {
            let text = serde_saphyr::to_string(&wanted).map_err(|err| risky(&err.to_string()))?;
            if !says(&text, &wanted) {
                return Err(risky("what would be written does not read back as the same kubeconfig"));
            }
            (text, true)
        }
    };
    // It was a kubeconfig, and still is one.
    if kube::config::Kubeconfig::from_yaml(&text).is_err() {
        return Err(risky("what would be written is not a kubeconfig"));
    }
    let plan = Plan { path: source.to_path_buf(), context: context.to_string(), cluster, user, current, rewritten };
    Ok((plan, text))
}

/// The contexts of a kubeconfig document: name, cluster, user. A name
/// that is not there is empty.
fn contexts_of(config: &Value) -> Vec<(String, String, String)> {
    let Some(Value::Array(items)) = config.get("contexts") else { return Vec::new() };
    let text = |value: Option<&Value>| value.and_then(Value::as_str).unwrap_or_default().to_string();
    items
        .iter()
        .map(|item| {
            let context = item.get("context");
            (
                text(item.get("name")),
                text(context.and_then(|c| c.get("cluster"))),
                text(context.and_then(|c| c.get("user"))),
            )
        })
        .collect()
}

/// The names of the entries of a section.
fn names_of(config: &Value, section: &str) -> Vec<String> {
    let Some(Value::Array(items)) = config.get(section) else { return Vec::new() };
    items.iter().filter_map(|item| item.get("name").and_then(Value::as_str)).map(str::to_string).collect()
}

/// Whether `text` is one YAML document that says `wanted`. A section
/// with nothing in it may be an empty list or left without a value.
fn says(text: &str, wanted: &Value) -> bool {
    fn plain(mut value: Value) -> Value {
        if let Some(object) = value.as_object_mut() {
            for section in SECTIONS {
                if object.get(section).is_some_and(Value::is_null) {
                    object.insert(section.into(), Value::Array(Vec::new()));
                }
            }
        }
        value
    }
    serde_saphyr::from_str::<Value>(text).is_ok_and(|value| plain(value) == plain(wanted.clone()))
}

/// How far a line is indented, and whether it holds nothing (blank, or
/// a comment alone).
fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn hollow(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#')
}

/// Whether a line starts an item of a block list.
fn is_item(line: &str) -> bool {
    let line = line.trim_start_matches(' ');
    line.starts_with("- ") || line.trim_end() == "-"
}

/// The value of a `name:` key as written, where it is written simply:
/// plain, or in quotes with nothing escaped.
fn scalar(written: &str) -> Option<String> {
    let written = written.trim();
    let quoted = |quote: char| {
        let rest = &written[1..];
        let end = rest.find(quote)?;
        let after = rest[end + 1..].trim();
        (after.is_empty() || after.starts_with('#')).then(|| rest[..end].to_string())
    };
    match written.chars().next()? {
        '"' if written.contains('\\') => None,
        '"' => quoted('"'),
        '\'' if written.contains("''") => None,
        '\'' => quoted('\''),
        '&' | '*' | '!' | '|' | '>' | '{' | '[' => None,
        _ => Some(written.split(" #").next().unwrap_or_default().trim().to_string()),
    }
}

/// `text` without the entries called `name` of the top-level list
/// `section`, everything else as it was written. `None` when the list
/// is not laid out as a block list of entries with a plain `name:`, or
/// has no such entry.
fn strike(text: &str, section: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let key = format!("{section}:");
    let head = lines.iter().position(|line| {
        line.strip_prefix(key.as_str()).is_some_and(|rest| rest.trim().is_empty() || rest.trim().starts_with('#'))
    })?;
    // The list goes on until the next top-level key or document mark.
    // Its items may stand at the margin, as kubectl writes them.
    let end = (head + 1..lines.len())
        .find(|at| {
            let line = lines[*at];
            !hollow(line) && indent(line) == 0 && !is_item(line)
        })
        .unwrap_or(lines.len());
    let first = (head + 1..end).find(|at| !hollow(lines[*at]))?;
    let depth = indent(lines[first]);
    if !is_item(lines[first]) {
        return None;
    }
    let starts: Vec<usize> =
        (first..end).filter(|at| !hollow(lines[*at]) && indent(lines[*at]) == depth && is_item(lines[*at])).collect();
    // Nothing of the list may stand left of its items.
    if (first..end).any(|at| !hollow(lines[at]) && indent(lines[at]) < depth) {
        return None;
    }
    let mut gone = vec![false; lines.len()];
    let mut struck = 0;
    for (nth, start) in starts.iter().enumerate() {
        let mut stop = starts.get(nth + 1).copied().unwrap_or(end);
        // Blank lines and comments at the items' depth after an entry
        // belong to what follows it.
        while stop > start + 1 && hollow(lines[stop - 1]) && indent(lines[stop - 1]) <= depth {
            stop -= 1;
        }
        // The keys of the entry stand where the first one does.
        let opening = lines[*start].trim_start_matches(' ').strip_prefix('-')?;
        let inside = match opening.trim().is_empty() {
            false => depth + 1 + (opening.len() - opening.trim_start_matches(' ').len()),
            true => indent(lines[(start + 1..stop).find(|at| !hollow(lines[*at]))?]),
        };
        let named = (*start..stop).find_map(|at| {
            let line = if at == *start { opening.trim_start_matches(' ') } else { lines[at] };
            let here = if at == *start { inside } else { indent(line) };
            let value = line.trim_start_matches(' ').strip_prefix("name:")?;
            (here == inside && (value.is_empty() || value.starts_with([' ', '\n', '\r']))).then(|| scalar(value))
        })??;
        if named == name {
            gone[*start..stop].fill(true);
            struck += 1;
        }
    }
    if struck == 0 {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    for (at, line) in lines.iter().enumerate() {
        if at == head && struck == starts.len() {
            // Nothing is left of the list: it is written as empty.
            let ending = &line[line.trim_end_matches(['\n', '\r']).len()..];
            out.push_str(&format!("{key} []{ending}"));
        } else if !gone[at] {
            out.push_str(line);
        }
    }
    Some(out)
}

/// `text` with its top-level `current-context` emptied.
fn empty_current(text: &str) -> Option<String> {
    let mut found = false;
    let out: String = text
        .split_inclusive('\n')
        .map(|line| match line.strip_prefix("current-context:") {
            Some(_) if !found => {
                found = true;
                let ending = &line[line.trim_end_matches(['\n', '\r']).len()..];
                format!("current-context: \"\"{ending}")
            }
            _ => line.to_string(),
        })
        .collect();
    found.then_some(out)
}

/// Put `text` in place of the file at `path` in one step, with the
/// permissions the file had. A link is followed: the file it points to
/// is the one replaced.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let real = std::fs::canonicalize(path)?;
    let permissions = std::fs::metadata(&real)?.permissions();
    let name = real.file_name().unwrap_or_default().to_string_lossy();
    let beside = real.with_file_name(format!(".{name}.plancia-{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    // It holds credentials from its first byte: nobody else reads it.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = (|| {
        let mut file = options.open(&beside)?;
        file.write_all(text.as_bytes())?;
        file.set_permissions(permissions)?;
        file.sync_all()?;
        std::fs::rename(&beside, &real)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    const KUBECTL: &str = "\
apiVersion: v1
clusters:
- cluster:
    certificate-authority-data: Q0E=
    server: https://dev.example.test:6443
  name: dev
- cluster:
    server: https://prod.example.test:6443
  name: prod
contexts:
- context:
    cluster: dev
    namespace: team
    user: dev-admin
  name: dev
# the one that matters
- context:
    cluster: prod
    user: admin
  name: prod
- context:
    cluster: prod
    user: admin
  name: prod-readonly
current-context: dev
kind: Config
preferences: {}
users:
- name: dev-admin
  user:
    token: placeholder-dev
- name: admin
  user:
    exec:
      apiVersion: client.authentication.k8s.io/v1
      command: get-token
      args:
      - --name
      - prod
";

    fn file(dir: &tempfile::TempDir, name: &str, text: &str) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_context_goes_with_the_entries_only_it_uses_and_the_rest_stays_as_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, "config", KUBECTL);
        let files = [path.clone()];
        let plan = plan(&files, &path, "dev").unwrap();
        assert_eq!(plan.cluster, Some(Entry { name: "dev".into(), fate: Fate::Removed }));
        assert_eq!(plan.user, Some(Entry { name: "dev-admin".into(), fate: Fate::Removed }));
        assert!(plan.current && !plan.rewritten);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), KUBECTL, "a plan changes nothing");
        remove(&files, &plan).unwrap();
        let expected = "\
apiVersion: v1
clusters:
- cluster:
    server: https://prod.example.test:6443
  name: prod
contexts:
# the one that matters
- context:
    cluster: prod
    user: admin
  name: prod
- context:
    cluster: prod
    user: admin
  name: prod-readonly
current-context: \"\"
kind: Config
preferences: {}
users:
- name: admin
  user:
    exec:
      apiVersion: client.authentication.k8s.io/v1
      command: get-token
      args:
      - --name
      - prod
";
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        assert!(!dir.path().read_dir().unwrap().any(|e| e.unwrap().file_name() != "config"), "nothing left beside");
    }

    #[test]
    fn what_another_context_still_names_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, "config", KUBECTL);
        let files = [path.clone()];
        let plan = plan(&files, &path, "prod").unwrap();
        let kept = Fate::UsedBy(vec!["prod-readonly".into()]);
        assert_eq!(plan.cluster.as_ref().unwrap().fate, kept);
        assert_eq!(plan.user.as_ref().unwrap().fate, kept);
        assert!(!plan.current);
        remove(&files, &plan).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(!after.contains("  name: prod\n# ") && after.contains("name: prod-readonly"));
        assert!(after.contains("server: https://prod.example.test:6443") && after.contains("command: get-token"));
        assert!(after.contains("# the one that matters"), "the comment stays with what follows it");
        // The last context that names them takes them along.
        let plan = super::plan(&files, &path, "prod-readonly").unwrap();
        assert_eq!(plan.cluster.as_ref().unwrap().fate, Fate::Removed);
        remove(&files, &plan).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(!after.contains("prod") && after.contains("name: dev-admin"));
    }

    #[test]
    fn a_context_of_another_file_keeps_an_entry_and_an_entry_of_another_file_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let first = file(&dir, "first.yaml", KUBECTL);
        let second = file(
            &dir,
            "second.yaml",
            "apiVersion: v1\nkind: Config\ncontexts:\n  - name: other\n    context:\n      cluster: dev\n      user: someone\n  \
             - name: lone\n    context: {cluster: prod, user: admin}\n",
        );
        let files = [first.clone(), second.clone()];
        let plan = plan(&files, &first, "dev").unwrap();
        assert_eq!(plan.cluster.as_ref().unwrap().fate, Fate::UsedBy(vec!["other".into()]));
        assert_eq!(plan.user.as_ref().unwrap().fate, Fate::Removed);
        // Its cluster and user are in the first file: they are not looked for here.
        let lone = super::plan(&files, &second, "lone").unwrap();
        assert_eq!(lone.cluster.as_ref().unwrap().fate, Fate::Elsewhere);
        assert_eq!(lone.user.as_ref().unwrap().fate, Fate::Elsewhere);
        let before = std::fs::read_to_string(&first).unwrap();
        remove(&files, &lone).unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), before, "only the context's own file is edited");
        let after = std::fs::read_to_string(&second).unwrap();
        assert!(after.contains("name: other") && !after.contains("lone"));
    }

    #[test]
    fn the_last_entry_leaves_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let text = "apiVersion: v1\nkind: Config\nclusters:\n  - name: \"only\"  # mine\n    cluster:\n      server: https://x.test\n\
                    contexts:\n  - name: only\n    context:\n      cluster: only\n      user: me\nusers:\n  - name: 'me'\n    user:\n      token: t\n";
        let path = file(&dir, "config", text);
        let plan = plan(std::slice::from_ref(&path), &path, "only").unwrap();
        assert!(!plan.rewritten && !plan.current);
        remove(std::slice::from_ref(&path), &plan).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "apiVersion: v1\nkind: Config\nclusters: []\ncontexts: []\nusers: []\n"
        );
    }

    #[test]
    fn a_file_the_cut_cannot_follow_is_written_again_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let json = r#"{"apiVersion":"v1","kind":"Config","current-context":"b",
            "clusters":[{"name":"a","cluster":{"server":"https://a.test"}},{"name":"b","cluster":{"server":"https://b.test"}}],
            "contexts":[{"name":"a","context":{"cluster":"a","user":"a"}},{"name":"b","context":{"cluster":"b","user":"b"}}],
            "users":[{"name":"a","user":{"token":"012345"}},{"name":"b","user":{"token":"yes"}}]}"#;
        let path = file(&dir, "config", json);
        let files = [path.clone()];
        let plan = plan(&files, &path, "a").unwrap();
        assert!(plan.rewritten);
        remove(&files, &plan).unwrap();
        let config = kube::config::Kubeconfig::read_from(&path).unwrap();
        assert_eq!(config.contexts.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["b"]);
        assert_eq!(config.clusters.len(), 1);
        assert_eq!(config.current_context.as_deref(), Some("b"));
        let after: Value = serde_saphyr::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after["users"][0]["user"]["token"], "yes", "a text stays a text");
    }

    #[test]
    fn nothing_is_written_when_the_file_changed_or_the_context_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, "config", KUBECTL);
        let files = [path.clone()];
        let plan = plan(&files, &path, "prod").unwrap();
        // Meanwhile the other context that used the cluster went away.
        let changed = KUBECTL.replace("  name: prod-readonly\n", "  name: prod\n");
        let changed = changed.replacen("- context:\n    cluster: prod\n    user: admin\n  name: prod\n", "", 1);
        std::fs::write(&path, &changed).unwrap();
        assert!(matches!(remove(&files, &plan), Err(RemoveError::Changed { .. })));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
        assert!(matches!(super::plan(&files, &path, "nowhere"), Err(RemoveError::Missing { .. })));
        assert!(matches!(super::plan(&files, &dir.path().join("absent"), "dev"), Err(RemoveError::Read { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn the_file_keeps_its_permissions_and_a_link_keeps_pointing_at_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let real = file(&dir, "real-config", KUBECTL);
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.path().join("config");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let files = [link.clone()];
        let plan = plan(&files, &link, "dev").unwrap();
        remove(&files, &plan).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
        assert!(!std::fs::read_to_string(&real).unwrap().contains("dev"));
    }

    #[test]
    fn a_plan_never_shows_a_credential() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, "config", KUBECTL);
        let printed = format!("{:?}", plan(std::slice::from_ref(&path), &path, "dev").unwrap());
        assert!(!printed.contains("placeholder") && !printed.contains("Q0E="), "{printed}");
    }
}
