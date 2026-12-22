//! A `helm` command while it runs, and after: an install, an upgrade, a
//! rollback or an uninstall, followed from two sides.
//!
//! Helm says what it does as it goes (`plancia_helm::cli::follow`), and
//! the objects of the release are followed in the cluster the way the
//! Resources tab follows them ([`Live`]): those of the revision Helm is
//! deploying as soon as it has stored it, with the chart's hooks, or
//! those of the release that is being uninstalled. What holds the
//! command back is read from them: an object the cluster will not let go
//! because of a finalizer, a pod that cannot start, a hook that does not
//! end.

use plancia_core::Level;
use plancia_helm::cli::{Action as CliAction, Target};

use super::live::{Line, Live};

/// How many lines of what Helm said are kept.
const SAID_KEPT: usize = 400;

/// Something that holds a command back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub kind: String,
    pub name: String,
    /// In the words of its line: `1 ImagePullBackOff`, `Deleting, held
    /// by finalizer example.com/hold`.
    pub word: String,
    pub level: Level,
}

#[derive(Debug)]
pub struct Run {
    pub action: CliAction,
    pub target: Target,
    /// When it started, and when and how it ended.
    pub started: i64,
    pub ended: Option<(i64, Result<String, String>)>,
    /// What Helm said, line by line.
    pub said: Vec<String>,
    /// The same as text that can be selected and copied.
    pub output: plancia_ui::output::Output,
    /// The objects of the release, as they are in the cluster.
    pub live: Option<Live>,
    /// The user went back to the releases while it goes on.
    pub hidden: bool,
}

impl Run {
    pub fn new(action: CliAction, target: Target, now: i64) -> Self {
        Self {
            action,
            target,
            started: now,
            ended: None,
            said: Vec::new(),
            output: plancia_ui::output::Output::default(),
            live: None,
            hidden: false,
        }
    }

    pub fn is_uninstall(&self) -> bool {
        matches!(self.action, CliAction::Uninstall)
    }

    pub fn is_running(&self) -> bool {
        self.ended.is_none()
    }

    /// What is going on, as the page's title: "Upgrading web". Once it
    /// is over the title says how it went: "Installed web", "Install of
    /// web failed", "Uninstalled web, one object left".
    pub fn title(&self) -> String {
        let name = &self.target.name;
        let (doing, done, noun) = match self.action {
            CliAction::Install { .. } => ("Installing", "Installed", "Install"),
            CliAction::Upgrade { .. } => ("Upgrading", "Upgraded", "Upgrade"),
            CliAction::Rollback(_) => ("Rolling back", "Rolled back", "Rollback"),
            CliAction::Uninstall => ("Uninstalling", "Uninstalled", "Uninstall"),
        };
        match &self.ended {
            None => format!("{doing} {name}"),
            Some((_, Err(_))) => format!("{noun} of {name} failed"),
            Some((_, Ok(_))) => match (self.is_uninstall(), self.remaining()) {
                (true, 1) => format!("{done} {name}, one object left"),
                (true, left) if left > 1 => format!("{done} {name}, {left} objects left"),
                _ => format!("{done} {name}"),
            },
        }
    }

    /// How long it has been going, or how long it took, in seconds.
    pub fn seconds(&self, now: i64) -> i64 {
        (self.ended.as_ref().map_or(now, |(at, _)| *at) - self.started).max(0)
    }

    /// A line Helm logged. What it repeats while it waits is kept once.
    pub fn hear(&mut self, line: String) {
        if line.is_empty() || self.said.last() == Some(&line) {
            return;
        }
        if self.said.len() >= SAID_KEPT {
            self.said.remove(0);
        }
        self.said.push(line);
        self.output.set(&self.said.join("\n"));
    }

    /// How a line reads here. An object the cluster does not have is not
    /// "missing" while a command runs: it was not created yet, or, for
    /// an uninstall, it is gone as it should be.
    pub fn word(&self, line: &Line) -> Option<(Level, String)> {
        if !line.missing {
            return line.status.clone();
        }
        Some(if self.is_uninstall() {
            (Level::Inactive, "Deleted".to_string())
        } else if self.is_running() {
            (Level::Progress, "Not created yet".to_string())
        } else {
            (Level::Warning, "Missing".to_string())
        })
    }

    /// The objects of the release themselves, without what is under them.
    fn objects(&self) -> impl Iterator<Item = &Line> {
        self.live.iter().flat_map(|live| live.lines()).filter(|line| line.depth == 0)
    }

    /// What holds the command back right now: the objects that are
    /// stuck on their way out, and those that say something is wrong.
    pub fn held(&self) -> Vec<Held> {
        let held = self.objects().filter(|line| !line.missing).filter_map(|line| {
            let (level, word) = line.status.clone()?;
            matches!(level, Level::Warning | Level::Error).then(|| Held {
                kind: line.kind.clone(),
                name: line.name.clone(),
                word,
                level,
            })
        });
        held.collect()
    }

    /// How long Helm waits for what it installed to be ready before it
    /// gives up, when it said so: `5m`.
    pub fn patience(&self) -> Option<String> {
        let line = self.said.iter().rev().find(|line| line.starts_with("waiting for resources"))?;
        let given = line.split_whitespace().find_map(|field| field.strip_prefix("timeout="))?;
        // Helm writes a duration in full: 5m0s is 5m, 1h0m0s is 1h.
        let short = given.trim_end_matches("0s").trim_end_matches("0m");
        Some(if short.is_empty() { given.to_string() } else { short.to_string() })
    }

    /// The objects of the release that the cluster still has, by kind
    /// and name, with how each stands.
    pub fn left(&self) -> Vec<Held> {
        let left = self.objects().filter(|line| !line.missing).filter_map(|line| {
            let (level, word) = line.status.clone()?;
            Some(Held { kind: line.kind.clone(), name: line.name.clone(), word, level })
        });
        left.collect()
    }

    /// After an uninstall: how many objects of the release the cluster
    /// still has.
    pub fn remaining(&self) -> usize {
        self.objects().filter(|line| !line.missing && line.status.is_some()).count()
    }

    /// Whether everything the release installed was read and is gone.
    pub fn all_gone(&self) -> bool {
        self.live.is_some() && self.objects().all(|line| line.missing)
    }
}
