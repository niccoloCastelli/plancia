//! Finding, reading and merging kubeconfig files.
//!
//! The rules follow `kubectl`: `KUBECONFIG` is a list of files separated by
//! the platform's path separator (`:` on Unix); when it is unset or empty the
//! default `~/.kube/config` is used. Files are merged in order and the first
//! file to define a context, cluster, user or `current-context` wins. Files
//! that do not exist are skipped.
//!
//! Unlike `kubectl`, a file that cannot be parsed does not abort the load:
//! it becomes a [`LoadWarning`] and the remaining files are still used, so
//! one broken file does not hide every cluster in a desktop app.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use kube::config::Kubeconfig;

/// The environment variable listing kubeconfig files.
pub const KUBECONFIG_ENV: &str = "KUBECONFIG";

/// A kubeconfig file that was skipped, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadWarning {
    pub path: PathBuf,
    pub message: String,
}

/// The merged kubeconfig and where its parts came from.
#[derive(Clone, Default)]
pub struct LoadedKubeconfig {
    /// All files merged, first definition wins.
    pub kubeconfig: Kubeconfig,
    /// Every path that was looked at, in order, whether or not it exists.
    pub searched: Vec<PathBuf>,
    /// The files that were read and merged, in order.
    pub files: Vec<PathBuf>,
    /// For each context name, the file that defined it.
    pub context_sources: HashMap<String, PathBuf>,
    /// Files that were skipped.
    pub warnings: Vec<LoadWarning>,
}

// Not derived: a kubeconfig holds credentials, and although kube redacts the
// secret fields, nothing here should end up in a log by accident.
impl std::fmt::Debug for LoadedKubeconfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedKubeconfig")
            .field("files", &self.files)
            .field("contexts", &self.kubeconfig.contexts.len())
            .field("warnings", &self.warnings)
            .finish_non_exhaustive()
    }
}

/// The kubeconfig files to read for this process: `KUBECONFIG` if set,
/// else `~/.kube/config`.
pub fn default_paths() -> Vec<PathBuf> {
    paths_from(std::env::var_os(KUBECONFIG_ENV).as_deref(), std::env::home_dir().as_deref())
}

/// [`default_paths`] with the environment passed in. Empty entries in
/// `kubeconfig_env` are ignored and duplicates are dropped; an unset or
/// empty variable falls back to `<home>/.kube/config`.
pub fn paths_from(kubeconfig_env: Option<&OsStr>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(value) = kubeconfig_env {
        for path in std::env::split_paths(value) {
            if !path.as_os_str().is_empty() && !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    if paths.is_empty()
        && let Some(home) = home
    {
        paths.push(home.join(".kube").join("config"));
    }
    paths
}

/// Read and merge `paths` in order. Never fails: problems are reported in
/// [`LoadedKubeconfig::warnings`].
///
/// This reads files, so call it off the UI thread.
pub fn load(paths: &[PathBuf]) -> LoadedKubeconfig {
    let mut loaded = LoadedKubeconfig { searched: paths.to_vec(), ..Default::default() };
    let mut merged: Option<Kubeconfig> = None;
    for path in paths {
        if !path.exists() {
            continue;
        }
        let config = match Kubeconfig::read_from(path) {
            Ok(config) => config,
            Err(err) => {
                loaded.warnings.push(LoadWarning { path: path.clone(), message: error_chain(&err) });
                continue;
            }
        };
        let contexts: Vec<String> = config.contexts.iter().map(|c| c.name.clone()).collect();
        merged = match merged.take() {
            None => Some(config),
            Some(base) => match base.clone().merge(config) {
                Ok(m) => Some(m),
                Err(err) => {
                    loaded.warnings.push(LoadWarning { path: path.clone(), message: error_chain(&err) });
                    merged = Some(base);
                    continue;
                }
            },
        };
        for name in contexts {
            loaded.context_sources.entry(name).or_insert_with(|| path.clone());
        }
        loaded.files.push(path.clone());
    }
    loaded.kubeconfig = merged.unwrap_or_default();
    loaded
}

/// An error and its sources on one line, without repeating a source whose
/// text the parent already includes.
pub(crate) fn error_chain(err: &dyn std::error::Error) -> String {
    let mut out = err.to_string();
    let mut source = err.source();
    while let Some(s) = source {
        let text = s.to_string();
        if !out.contains(&text) {
            out.push_str(": ");
            out.push_str(&text);
        }
        source = s.source();
    }
    out
}
