//! Where automations are kept: YAML files in a folder, so that they can
//! be put in Git and shared.
//!
//! `automations/` holds the global ones, available in every cluster.
//! `automations/clusters/<context>/` holds those of one cluster, which
//! show only there. When both have an automation of the same name, the
//! cluster's wins.

use std::path::{Path, PathBuf};

use crate::Automation;

/// Where an automation is available.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    /// In every cluster.
    Global,
    /// In the cluster of this context.
    Cluster(String),
}

impl Scope {
    pub fn label(&self) -> &'static str {
        match self {
            Scope::Global => "Global",
            Scope::Cluster(_) => "This cluster",
        }
    }
}

/// One file of the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub scope: Scope,
    pub path: PathBuf,
    /// The file as it is.
    pub text: String,
    /// What it says, or why it cannot be read.
    pub automation: Result<Automation, String>,
    /// A global automation that the cluster has its own version of.
    pub overridden: bool,
}

impl Entry {
    /// Its name; the file's when it cannot be read.
    pub fn name(&self) -> String {
        match &self.automation {
            Ok(automation) => automation.name.clone(),
            Err(_) => self.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }

    /// Whether it is the one that runs under its name.
    pub fn is_usable(&self) -> bool {
        self.automation.is_ok() && !self.overridden
    }
}

/// The folder of the automations for this process: beside the settings.
pub fn default_root() -> Option<PathBuf> {
    Some(plancia_core::settings::default_path()?.parent()?.join("automations"))
}

/// A name as a part of a path: letters, digits, `-`, `_` and `.` stay.
pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches(['-', '.']).to_string();
    if slug.is_empty() { "automation".to_string() } else { slug }
}

/// The folder of a scope under `root`.
pub fn folder(root: &Path, scope: &Scope) -> PathBuf {
    match scope {
        Scope::Global => root.to_path_buf(),
        Scope::Cluster(context) => root.join("clusters").join(slug(context)),
    }
}

fn read_folder(root: &Path, scope: Scope, entries: &mut Vec<Entry>) {
    let Ok(files) = std::fs::read_dir(folder(root, &scope)) else { return };
    let mut paths: Vec<PathBuf> = files
        .flatten()
        .map(|file| file.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "yaml" || ext == "yml"))
        .collect();
    paths.sort();
    for path in paths {
        let (text, automation) = match std::fs::read_to_string(&path) {
            Ok(text) => {
                let automation = Automation::parse(&text);
                (text, automation)
            }
            Err(err) => (String::new(), Err(err.to_string())),
        };
        entries.push(Entry { scope: scope.clone(), path, text, automation, overridden: false });
    }
}

/// The automations available in the cluster of `context`: its own, then
/// the global ones, each sorted by name.
pub fn load(root: &Path, context: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    read_folder(root, Scope::Cluster(context.to_string()), &mut entries);
    let own: Vec<String> = entries.iter().filter(|entry| entry.automation.is_ok()).map(Entry::name).collect();
    read_folder(root, Scope::Global, &mut entries);
    for entry in entries.iter_mut().filter(|entry| entry.scope == Scope::Global) {
        entry.overridden = entry.automation.is_ok() && own.contains(&entry.name());
    }
    entries.sort_by_key(|entry| (entry.scope == Scope::Global, entry.name().to_lowercase()));
    entries
}

/// Write an automation to a scope, as the YAML it is given: comments and
/// layout stay. The text must be a valid automation. `replaces` is the
/// file it was read from, removed when the name, and so the file, changed.
/// Fails when another automation of the scope already has the name.
pub fn save(root: &Path, scope: &Scope, text: &str, replaces: Option<&Path>) -> Result<PathBuf, String> {
    let automation = Automation::parse(text)?;
    let dir = folder(root, scope);
    let path = dir.join(format!("{}.yaml", slug(&automation.name)));
    if path.exists() && replaces != Some(path.as_path()) {
        return Err(match scope {
            Scope::Global => format!("there is already a global automation named {}", automation.name),
            Scope::Cluster(context) => format!("cluster {context} already has an automation named {}", automation.name),
        });
    }
    std::fs::create_dir_all(&dir).map_err(|err| format!("cannot make {}: {err}", dir.display()))?;
    std::fs::write(&path, text).map_err(|err| format!("cannot write {}: {err}", path.display()))?;
    if let Some(old) = replaces.filter(|old| *old != path) {
        let _ = std::fs::remove_file(old);
    }
    Ok(path)
}

/// Copy an automation to another scope, where it must not exist yet.
pub fn copy(root: &Path, entry: &Entry, to: &Scope) -> Result<PathBuf, String> {
    save(root, to, &entry.text, None)
}

/// Remove an automation's file.
pub fn remove(path: &Path) -> Result<(), String> {
    std::fs::remove_file(path).map_err(|err| format!("cannot remove {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str, what: &str) -> String {
        format!("# kept as written\nname: {name}\nmode: local\ncommand: echo {what}\n")
    }

    #[test]
    fn a_cluster_automation_wins_over_a_global_one_of_the_same_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lab = Scope::Cluster("lab/eu".to_string());
        save(root, &Scope::Global, &text("Tail logs", "global"), None).unwrap();
        save(root, &Scope::Global, &text("Zeta", "z"), None).unwrap();
        save(root, &lab, &text("Tail logs", "lab"), None).unwrap();
        save(root, &lab, &text("Alpha", "a"), None).unwrap();
        std::fs::write(root.join("broken.yaml"), "name: [").unwrap();
        std::fs::write(root.join("notes.txt"), "not an automation").unwrap();

        let entries = load(root, "lab/eu");
        let seen: Vec<_> = entries.iter().map(|entry| (entry.name(), entry.scope.label(), entry.is_usable())).collect();
        assert_eq!(
            seen,
            [
                ("Alpha".to_string(), "This cluster", true),
                ("Tail logs".to_string(), "This cluster", true),
                ("broken.yaml".to_string(), "Global", false),
                ("Tail logs".to_string(), "Global", false),
                ("Zeta".to_string(), "Global", true),
            ]
        );
        assert!(entries[3].overridden);
        assert!(entries[1].text.starts_with("# kept as written"), "the file is kept as it was written");
        assert!(entries[1].path.ends_with("clusters/lab-eu/tail-logs.yaml"));

        // Another cluster sees only the global ones.
        let other = load(root, "prod");
        assert_eq!(other.iter().filter(|entry| entry.is_usable()).count(), 2);
    }

    #[test]
    fn automations_are_copied_renamed_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lab = Scope::Cluster("lab".to_string());
        let path = save(root, &lab, &text("Tail", "one"), None).unwrap();
        let entry = load(root, "lab").remove(0);

        // To another cluster, and to every cluster.
        copy(root, &entry, &Scope::Cluster("prod".to_string())).unwrap();
        copy(root, &entry, &Scope::Global).unwrap();
        assert_eq!(load(root, "prod").len(), 2);
        assert!(copy(root, &entry, &Scope::Global).unwrap_err().contains("already a global automation named Tail"));

        // Saved under another name the file moves; an invalid text is refused.
        let renamed = save(root, &lab, &text("Follow", "two"), Some(&path)).unwrap();
        assert!(!path.exists() && renamed.ends_with("follow.yaml"));
        assert!(save(root, &lab, "name: X\n", Some(&renamed)).is_err());
        assert!(renamed.exists());
        // Saved again under its own name it is replaced.
        save(root, &lab, &text("Follow", "three"), Some(&renamed)).unwrap();
        assert!(std::fs::read_to_string(&renamed).unwrap().contains("three"));

        remove(&renamed).unwrap();
        assert!(load(root, "lab").iter().all(|entry| entry.scope == Scope::Global));
        assert_eq!(slug("  Postgres shell (prod)! "), "postgres-shell-prod");
        assert_eq!(slug("///"), "automation");
    }
}
