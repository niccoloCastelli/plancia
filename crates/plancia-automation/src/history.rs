//! The record of the runs: one JSON file for each, with what ran, on
//! what, with which values, how it ended and what it wrote.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Plan;
use crate::library::slug;

/// How much of a run's output is kept: the end of it.
pub const OUTPUT_LIMIT: usize = 256 * 1024;

/// How many runs are kept.
pub const KEPT: usize = 200;

/// The error of a run that the user stopped.
pub const STOPPED: &str = "stopped";

/// One run of an automation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub automation: String,
    pub context: String,
    /// The resource it ran on, in words.
    pub target: Option<String>,
    /// Where it ran, in words.
    pub place: String,
    /// The command as it ran.
    pub command: String,
    pub params: BTreeMap<String, String>,
    /// When it started and ended, in seconds since 1970.
    pub started: i64,
    pub ended: Option<i64>,
    pub exit_code: Option<i32>,
    /// Why it could not run or did not end well, when the exit code does
    /// not say.
    pub error: Option<String>,
    /// What it wrote. Cut at the start when it is long; escape sequences
    /// are taken out.
    pub output: String,
    /// The runs started together on several resources share this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    /// The resource it ran on, whole: what running it again needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<crate::Target>,
}

impl Record {
    /// A run that starts now.
    pub fn start(plan: &Plan, now: i64) -> Self {
        Self {
            automation: plan.automation.clone(),
            context: plan.context.clone(),
            target: plan.target.clone(),
            place: plan.place(),
            command: plan.command_line(),
            params: plan.params.clone(),
            started: now,
            ended: None,
            exit_code: None,
            error: None,
            output: String::new(),
            batch: plan.batch.clone(),
            resource: plan.resource.clone(),
        }
    }

    /// "Exited with 0", "Failed: ...", "Running".
    pub fn outcome(&self) -> String {
        match (&self.error, self.exit_code, self.ended) {
            (Some(error), ..) if error == STOPPED => "Stopped".to_string(),
            (Some(error), ..) => format!("Failed: {error}"),
            (None, Some(code), _) => format!("Exited with {code}"),
            (None, None, Some(_)) => "Ended".to_string(),
            (None, None, None) => "Did not end".to_string(),
        }
    }

    /// Whether it ended well.
    pub fn succeeded(&self) -> bool {
        self.error.is_none() && self.exit_code == Some(0)
    }

    /// Write the record to its file.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|err| format!("cannot make {}: {err}", dir.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|err| err.to_string())?;
        std::fs::write(path, text).map_err(|err| format!("cannot write {}: {err}", path.display()))
    }
}

/// The folder of the records for this process: beside the settings.
pub fn default_dir() -> Option<PathBuf> {
    Some(plancia_core::settings::default_path()?.parent()?.join("runs"))
}

/// The file for a run that starts at `now_millis`.
pub fn path_for(dir: &Path, automation: &str, now_millis: u128) -> PathBuf {
    dir.join(format!("{now_millis:015}-{}.json", slug(automation)))
}

/// The record in a file, when it can be read.
pub fn read(path: &Path) -> Option<Record> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// The recorded runs, the newest first. Files that cannot be read are
/// left out.
pub fn list(dir: &Path) -> Vec<(PathBuf, Record)> {
    let Ok(files) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut paths: Vec<PathBuf> =
        files.flatten().map(|file| file.path()).filter(|path| path.extension().is_some_and(|e| e == "json")).collect();
    paths.sort();
    paths.reverse();
    paths
        .into_iter()
        .filter_map(|path| {
            let record = read(&path)?;
            Some((path, record))
        })
        .collect()
}

/// Remove the oldest records beyond `keep`.
pub fn prune(dir: &Path, keep: usize) {
    for (path, _) in list(dir).into_iter().skip(keep) {
        let _ = std::fs::remove_file(path);
    }
}

/// What a terminal showed, as plain text: escape sequences and carriage
/// returns are taken out, and only the last `limit` bytes are kept.
pub fn plain(bytes: &[u8], limit: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // A control sequence ends at its first letter-like byte.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // An operating system command ends at a bell or `ESC \`.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {}
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    if out.len() > limit {
        let mut cut = out.len() - limit;
        while !out.is_char_boundary(cut) {
            cut += 1;
        }
        out = format!("[the start is cut]\n{}", &out[cut..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Automation, Target};

    #[test]
    fn runs_are_recorded_listed_newest_first_and_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let automation =
            Automation::parse("name: List Files\nappliesTo: [Pod]\nmode: exec\ncommand: [ls, /]\n").unwrap();
        let target = Target {
            kind: "Pod".into(),
            name: "web-1".into(),
            namespace: Some("shop".into()),
            containers: vec!["web".into()],
            ..Target::default()
        };
        let plan = automation.plan(Some(&target), "lab", &BTreeMap::new()).unwrap();
        for (at, code) in [(100, 0), (200, 3), (300, 0)] {
            let mut record = Record::start(&plan, at);
            assert_eq!(record.outcome(), "Did not end");
            record.ended = Some(at + 1);
            record.exit_code = Some(code);
            record.output = "bin\netc\n".to_string();
            record.write(&path_for(dir.path(), &plan.automation, at as u128 * 1000)).unwrap();
        }
        std::fs::write(dir.path().join("000-broken.json"), "{").unwrap();
        let runs = list(dir.path());
        let seen: Vec<_> = runs.iter().map(|(_, record)| (record.started, record.outcome())).collect();
        assert_eq!(
            seen,
            [
                (300, "Exited with 0".to_string()),
                (200, "Exited with 3".to_string()),
                (100, "Exited with 0".to_string())
            ]
        );
        assert_eq!(runs[0].1.command, "ls /");
        assert_eq!(runs[0].1.place, "In container web of pod shop/web-1");
        assert!(runs[0].1.succeeded() && !runs[1].1.succeeded());
        assert!(runs[0].0.to_string_lossy().ends_with("-list-files.json"));

        prune(dir.path(), 2);
        assert_eq!(list(dir.path()).len(), 2);
        assert_eq!(list(dir.path())[1].1.started, 200, "the oldest went");
    }

    #[test]
    fn terminal_output_is_kept_as_plain_text() {
        let raw = b"\x1b[1;32mok\x1b[0m\r\n\x1b]0;title\x07done\x07\r\n";
        assert_eq!(plain(raw, 100), "ok\ndone\n");
        let long = "0123456789\n".repeat(10);
        let cut = plain(long.as_bytes(), 22);
        assert_eq!(cut, "[the start is cut]\n0123456789\n0123456789\n");
    }
}
