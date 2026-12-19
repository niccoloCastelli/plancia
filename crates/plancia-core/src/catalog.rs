//! The cluster catalog: every kubeconfig context as one entry with a
//! connection state.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kube::config::Kubeconfig;

use crate::kubeconfig::{self, LoadWarning, LoadedKubeconfig};

/// Where a catalog entry stands. The application moves an entry through
/// these states as it opens and closes a [`crate::ClusterSession`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ConnectionState {
    /// No session is open.
    #[default]
    Disconnected,
    /// A session is being opened.
    Connecting,
    /// A session is open; `version` is the server's git version, e.g. `v1.34.1`.
    Connected { version: String },
    /// The last attempt failed; `error` is a message for the user.
    Failed { error: String },
}

impl ConnectionState {
    pub fn is_connected(&self) -> bool {
        matches!(self, ConnectionState::Connected { .. })
    }
}

/// One kubeconfig context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterEntry {
    /// The context name; unique in the catalog.
    pub context: String,
    /// The cluster the context points at.
    pub cluster: String,
    pub user: Option<String>,
    /// The context's default namespace, if it sets one.
    pub namespace: Option<String>,
    /// The API server URL; `None` when the kubeconfig does not define the
    /// context's cluster.
    pub server: Option<String>,
    /// The kubeconfig file that defined this context.
    pub source: PathBuf,
    /// Whether this is the kubeconfig's `current-context`.
    pub is_current: bool,
    pub state: ConnectionState,
}

/// Every context found in the kubeconfig files, in file order.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    entries: Vec<ClusterEntry>,
    current_context: Option<String>,
    searched: Vec<PathBuf>,
    files: Vec<PathBuf>,
    warnings: Vec<LoadWarning>,
    credentials: Credentials,
}

/// The merged kubeconfig, shared with sessions. Its `Debug` prints nothing.
#[derive(Clone, Default)]
struct Credentials(Arc<Kubeconfig>);

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credentials(..)")
    }
}

impl Catalog {
    /// Load the catalog from the default kubeconfig locations
    /// ([`kubeconfig::default_paths`]). Reads files: call off the UI thread.
    pub fn load() -> Self {
        Self::from_paths(&kubeconfig::default_paths())
    }

    /// Load the catalog from these kubeconfig files, merged in order.
    pub fn from_paths(paths: &[PathBuf]) -> Self {
        Self::from_loaded(kubeconfig::load(paths))
    }

    /// Load the catalog from the default kubeconfig locations followed by
    /// `extras`, the kubeconfig files added in the settings.
    pub fn load_with_extras(extras: &[PathBuf]) -> Self {
        Self::from_sources(&kubeconfig::default_paths(), extras)
    }

    /// Load the catalog from `paths` followed by the added files `extras`
    /// ([`kubeconfig::load_with_extras`]).
    pub fn from_sources(paths: &[PathBuf], extras: &[PathBuf]) -> Self {
        Self::from_loaded(kubeconfig::load_with_extras(paths, extras))
    }

    pub fn from_loaded(loaded: LoadedKubeconfig) -> Self {
        let LoadedKubeconfig { kubeconfig, searched, files, context_sources, warnings } = loaded;
        let current_context = kubeconfig.current_context.clone().filter(|c| !c.is_empty());
        let entries = kubeconfig
            .contexts
            .iter()
            .map(|named| {
                let context = named.context.as_ref();
                let cluster = context.map(|c| c.cluster.clone()).unwrap_or_default();
                let server = kubeconfig
                    .clusters
                    .iter()
                    .find(|c| c.name == cluster)
                    .and_then(|c| c.cluster.as_ref())
                    .and_then(|c| c.server.clone());
                ClusterEntry {
                    context: named.name.clone(),
                    user: context.and_then(|c| c.user.clone()).filter(|u| !u.is_empty()),
                    namespace: context.and_then(|c| c.namespace.clone()).filter(|n| !n.is_empty()),
                    cluster,
                    server,
                    source: context_sources.get(&named.name).cloned().unwrap_or_default(),
                    is_current: current_context.as_deref() == Some(named.name.as_str()),
                    state: ConnectionState::Disconnected,
                }
            })
            .collect();
        Self { entries, current_context, searched, files, warnings, credentials: Credentials(Arc::new(kubeconfig)) }
    }

    pub fn entries(&self) -> &[ClusterEntry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, context: &str) -> Option<&ClusterEntry> {
        self.entries.iter().find(|e| e.context == context)
    }

    /// The kubeconfig's `current-context`, if it names a context that exists.
    pub fn current(&self) -> Option<&ClusterEntry> {
        self.current_context.as_deref().and_then(|c| self.get(c))
    }

    /// The `current-context` value as written, even if no such context exists.
    pub fn current_context(&self) -> Option<&str> {
        self.current_context.as_deref()
    }

    /// Every kubeconfig path that was looked at, existing or not.
    pub fn searched(&self) -> &[PathBuf] {
        &self.searched
    }

    /// The kubeconfig files that were merged, in order.
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Kubeconfig files that were skipped, and why.
    pub fn warnings(&self) -> &[LoadWarning] {
        &self.warnings
    }

    /// Drop the contexts `keep` refuses, e.g. the ones hidden in the
    /// settings. Their kubeconfig entries are untouched.
    pub fn retain(&mut self, keep: impl Fn(&ClusterEntry) -> bool) {
        self.entries.retain(|entry| keep(entry));
    }

    /// Record the connection state of a context. Returns `false` if the
    /// catalog has no such context.
    pub fn set_state(&mut self, context: &str, state: ConnectionState) -> bool {
        match self.entries.iter_mut().find(|e| e.context == context) {
            Some(entry) => {
                entry.state = state;
                true
            }
            None => false,
        }
    }

    /// Keep the connection states of `previous` for contexts that still
    /// exist, after reloading the kubeconfig.
    pub fn carry_states_from(&mut self, previous: &Catalog) {
        for entry in &mut self.entries {
            if let Some(old) = previous.get(&entry.context) {
                entry.state = old.state.clone();
            }
        }
    }

    pub(crate) fn kubeconfig(&self) -> Arc<Kubeconfig> {
        self.credentials.0.clone()
    }
}

/// A path with the home directory shortened to `~`, for display.
pub fn display_path(path: &Path) -> String {
    if let Some(home) = std::env::home_dir()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    path.display().to_string()
}
