//! The settings file: what a person chose in the app and wants kept.
//!
//! It lives at `$XDG_CONFIG_HOME/plancia/settings.toml`, or
//! `~/.config/plancia/settings.toml` when that variable is not set. A
//! missing file means default settings; fields the file does not have take
//! their defaults and fields this version does not know are ignored, so
//! older and newer versions can read each other's files. Saving writes a
//! temporary file next to it and renames it over the old one.
//!
//! An imported kubeconfig is remembered by its path only. Credentials stay
//! in the kubeconfig file and are never copied here.
//!
//! The one secret Plancia keeps itself, the login of a Prometheus that
//! wants one, is not in the settings file either: it is in the desktop's
//! keyring ([`crate::vault`]), or, where there is none, in `logins.toml`
//! beside the settings ([`Logins`]), a file only its owner can read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::forward::SavedForward;
use crate::logs::pattern::{Highlight, SavedSearch};
use crate::prometheus::Login;
use crate::views::{Pin, SavedView};

/// Light, dark, or whatever the desktop uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

/// Who draws the window's title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleBar {
    /// Plancia's own bar everywhere except macOS.
    #[default]
    Auto,
    /// Plancia's own bar with the menus and window buttons in it.
    Custom,
    /// The desktop's title bar, with Plancia's menu bar under it.
    System,
}

impl TitleBar {
    /// Whether the app draws the bar itself (no desktop decorations).
    pub fn is_custom(self) -> bool {
        match self {
            TitleBar::Auto => !cfg!(target_os = "macos"),
            TitleBar::Custom => true,
            TitleBar::System => false,
        }
    }
}

/// A cluster marked as favourite: a context and the kubeconfig file that
/// defines it. The pair stays the same across restarts and reloads.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Favourite {
    pub kubeconfig: PathBuf,
    pub context: String,
}

/// What the user calls a cluster in the app. The kubeconfig keeps its own
/// names; these live in the settings only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterNames {
    pub kubeconfig: PathBuf,
    pub context: String,
    /// Shown instead of the context name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Up to two letters for the cluster's tile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<String>,
}

/// The namespaces chosen for a cluster, which every list of a namespaced
/// kind is limited to. No entry means all namespaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterNamespaces {
    pub kubeconfig: PathBuf,
    pub context: String,
    pub chosen: Vec<String>,
}

/// Where the Prometheus of a cluster is, when the user said: an address,
/// a Service as `namespace/name:port`, or `off` not to look for one.
/// Without an entry Plancia looks for it among the cluster's Services.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterPrometheus {
    pub kubeconfig: PathBuf,
    pub context: String,
    pub source: String,
}

/// The port-forwards kept for a cluster, in the order they were saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterForwards {
    pub kubeconfig: PathBuf,
    pub context: String,
    #[serde(default)]
    pub forwards: Vec<SavedForward>,
}

/// The saved views of one cluster, in the order they were saved. The
/// views of every cluster are in [`Settings::views`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterViews {
    pub kubeconfig: PathBuf,
    pub context: String,
    #[serde(default)]
    pub views: Vec<SavedView>,
}

/// The objects pinned in one cluster, in the order they were pinned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterPins {
    pub kubeconfig: PathBuf,
    pub context: String,
    #[serde(default)]
    pub pins: Vec<Pin>,
}

/// How careful Plancia is with a cluster: the clusters the user marked
/// as protected (production), or made read-only. No entry means neither.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterGuard {
    pub kubeconfig: PathBuf,
    pub context: String,
    /// Its tile and its pages are marked, and what removes or moves
    /// things asks for the cluster's name to be typed first.
    #[serde(default, skip_serializing_if = "is_false")]
    pub protected: bool,
    /// Nothing in it is changed from Plancia.
    #[serde(default, rename = "read-only", skip_serializing_if = "is_false")]
    pub read_only: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The login of a cluster's Prometheus, or of its Argo CD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterLogin {
    pub kubeconfig: PathBuf,
    pub context: String,
    #[serde(flatten)]
    pub login: Login,
}

/// The logins Plancia keeps: those of the Prometheus of the clusters
/// that have one. They are kept apart from the settings, so that the
/// settings can be shown, copied or kept in a repository without a
/// password in them: in the desktop's keyring ([`crate::vault`]), and
/// only where there is none in `logins.toml` beside the settings file.
/// In that file the passwords and tokens are as they were typed, not
/// encrypted: what protects them is that the file is written for its
/// owner alone (mode 0600 on Unix). It is removed when the last login
/// is.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Logins {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub prometheus: Vec<ClusterLogin>,
    /// The logins of Argo CD's API server, which the rendered diff of an
    /// Application is read from: a token, or a username and password.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub argocd: Vec<ClusterLogin>,
    /// The logins of Helm's chart repositories that want one, by the
    /// name the repository was added under.
    #[serde(rename = "helm-repository", skip_serializing_if = "Vec::is_empty")]
    pub helm_repositories: Vec<HelmLogin>,
    /// The logins of the registries charts are pulled from (`oci://`),
    /// by host.
    #[serde(rename = "helm-registry", skip_serializing_if = "Vec::is_empty")]
    pub helm_registries: Vec<HelmLogin>,
}

/// What a Helm login is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelmKind {
    /// A chart repository, by the name it was added to Helm under.
    Repository,
    /// An OCI registry, by host (and port, when it has one).
    Registry,
}

/// A user name and a password for a chart repository or a registry.
/// They are not tied to a cluster: Helm's repositories are the user's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelmLogin {
    pub name: String,
    pub username: String,
    pub password: crate::prometheus::Secret,
}

/// The host of a registry as it was typed: `oci://ghcr.io/org/chart`,
/// `https://ghcr.io/` and `ghcr.io` all name `ghcr.io`.
pub fn registry_host(typed: &str) -> String {
    let typed = typed.trim();
    let rest = typed.split_once("://").map_or(typed, |(_, rest)| rest);
    rest.split('/').next().unwrap_or_default().to_ascii_lowercase()
}

impl Logins {
    /// The logins file that goes with the settings file at `settings`.
    pub fn path_beside(settings: &Path) -> PathBuf {
        settings.with_file_name("logins.toml")
    }

    /// Read the logins at `path`. A missing file is no logins; one that
    /// cannot be used is no logins either, with a message for the user
    /// that says nothing of what is in it.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            Err(err) => {
                let warning = format!("the logins file {} could not be read: {err}", path.display());
                return (Self::default(), Some(warning));
            }
        };
        match toml::from_str::<Logins>(&text) {
            Ok(logins) => (logins, None),
            // The parser's message can quote the line it stopped at,
            // which may hold a password: it is not passed on.
            Err(_) => {
                let warning =
                    format!("the logins file {} is not valid, so the logins in it are not used", path.display());
                (Self::default(), Some(warning))
            }
        }
    }

    /// The logins as the text that is kept: in the keyring's entry, or
    /// in the file.
    pub fn to_text(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    /// The logins a kept text holds; `None` for a text that is not one.
    pub fn from_text(text: &str) -> Option<Self> {
        toml::from_str(text).ok()
    }

    /// Every list of logins there is, by what they log in to.
    fn lists(&self) -> [&Vec<ClusterLogin>; 2] {
        [&self.prometheus, &self.argocd]
    }

    fn lists_mut(&mut self) -> [&mut Vec<ClusterLogin>; 2] {
        [&mut self.prometheus, &mut self.argocd]
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many logins there are.
    pub fn len(&self) -> usize {
        self.lists().iter().map(|list| list.len()).sum::<usize>()
            + self.helm_repositories.len()
            + self.helm_registries.len()
    }

    /// The logins Helm is given, of one kind.
    pub fn helm(&self, kind: HelmKind) -> &Vec<HelmLogin> {
        match kind {
            HelmKind::Repository => &self.helm_repositories,
            HelmKind::Registry => &self.helm_registries,
        }
    }

    fn helm_mut(&mut self, kind: HelmKind) -> &mut Vec<HelmLogin> {
        match kind {
            HelmKind::Repository => &mut self.helm_repositories,
            HelmKind::Registry => &mut self.helm_registries,
        }
    }

    /// Keep a login for Helm in place of the one of its name. Returns
    /// `false` if nothing changed.
    pub fn set_helm(&mut self, kind: HelmKind, login: HelmLogin) -> bool {
        let list = self.helm_mut(kind);
        if list.contains(&login) {
            return false;
        }
        list.retain(|kept| kept.name != login.name);
        list.push(login);
        list.sort_by(|a, b| a.name.cmp(&b.name));
        true
    }

    /// Forget the login for Helm of this name. Returns `false` if there
    /// was none.
    pub fn forget_helm(&mut self, kind: HelmKind, name: &str) -> bool {
        let list = self.helm_mut(kind);
        let before = list.len();
        list.retain(|kept| kept.name != name);
        list.len() != before
    }

    /// These logins and those of `newer`, whose login wins where both
    /// have one for the same cluster.
    pub fn with(mut self, newer: &Logins) -> Logins {
        for (list, new) in self.lists_mut().into_iter().zip(newer.lists()) {
            list.retain(|l| !new.iter().any(|n| n.kubeconfig == l.kubeconfig && n.context == l.context));
            list.extend(new.iter().cloned());
        }
        for kind in [HelmKind::Repository, HelmKind::Registry] {
            for login in newer.helm(kind) {
                self.set_helm(kind, login.clone());
            }
        }
        self
    }

    /// Write the logins to `path`, readable by its owner alone, or
    /// remove the file when there are none.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if self.is_empty() {
            return match std::fs::remove_file(path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            };
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        write_atomic(path, dir, text.as_bytes(), true)
    }

    /// The login of a cluster's Prometheus; none when it has none.
    pub fn prometheus_of(&self, kubeconfig: &Path, context: &str) -> Login {
        let found = self.prometheus.iter().find(|l| l.kubeconfig == kubeconfig && l.context == context);
        found.map(|l| l.login.clone()).unwrap_or_default()
    }

    /// Keep the login of a cluster's Prometheus; no login forgets it.
    /// Returns `false` if nothing changed.
    pub fn set_prometheus(&mut self, kubeconfig: &Path, context: &str, login: Login) -> bool {
        let login = login.typed();
        if self.prometheus_of(kubeconfig, context) == login {
            return false;
        }
        self.prometheus.retain(|l| !(l.kubeconfig == kubeconfig && l.context == context));
        if login != Login::None {
            self.prometheus.push(ClusterLogin {
                kubeconfig: kubeconfig.to_path_buf(),
                context: context.to_string(),
                login,
            });
        }
        true
    }

    /// The login of a cluster's Argo CD; none when it has none.
    pub fn argocd_of(&self, kubeconfig: &Path, context: &str) -> Login {
        let found = self.argocd.iter().find(|l| l.kubeconfig == kubeconfig && l.context == context);
        found.map(|l| l.login.clone()).unwrap_or_default()
    }

    /// Keep the login of a cluster's Argo CD; no login forgets it.
    /// Returns `false` if nothing changed.
    pub fn set_argocd(&mut self, kubeconfig: &Path, context: &str, login: Login) -> bool {
        let login = login.typed();
        if self.argocd_of(kubeconfig, context) == login {
            return false;
        }
        self.argocd.retain(|l| !(l.kubeconfig == kubeconfig && l.context == context));
        if login != Login::None {
            self.argocd.push(ClusterLogin {
                kubeconfig: kubeconfig.to_path_buf(),
                context: context.to_string(),
                login,
            });
        }
        true
    }
}

/// What the user made of the columns of a kind's list: the ones hidden,
/// the widths set by dragging and the order they were dragged into, by
/// column title.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnSettings {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// Widths in pixels.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub widths: BTreeMap<String, u16>,
    /// The columns after the name, in the order they show; empty for the
    /// order the kind comes with. A file written before columns could be
    /// moved has no such line and reads as that.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}

impl ColumnSettings {
    pub fn is_empty(&self) -> bool {
        self.hidden.is_empty() && self.widths.is_empty() && self.order.is_empty()
    }
}

/// The places of `titles`, the columns of a list as their kind gives
/// them, once the user's `order` is applied. The first, the name, stays
/// first. A column `order` does not name (the kind gained it since, or
/// the order was written for another version of a custom resource) stands
/// right after the column that precedes it in `titles`; names in `order`
/// that are no column are passed over.
pub fn arranged_columns(titles: &[&str], order: &[String]) -> Vec<usize> {
    let mut placed: Vec<usize> = Vec::with_capacity(titles.len());
    if titles.is_empty() {
        return placed;
    }
    placed.push(0);
    for name in order {
        if let Some(index) = titles.iter().position(|title| title == name)
            && !placed.contains(&index)
        {
            placed.push(index);
        }
    }
    for index in 1..titles.len() {
        if !placed.contains(&index) {
            let after = placed.iter().position(|&at| at == index - 1).unwrap_or(0);
            placed.insert(after + 1, index);
        }
    }
    placed
}

/// The most letters a short name has.
pub const SHORT_NAME_LETTERS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    #[serde(rename = "title-bar")]
    pub title_bar: TitleBar,
    /// The groups of the sidebar that are open, by key (`workloads`,
    /// `config`, ...). The same for every cluster.
    #[serde(rename = "sidebar-open")]
    pub sidebar_open: Vec<String>,
    /// The width of the sidebar in pixels, as it was last dragged.
    #[serde(rename = "sidebar-width")]
    pub sidebar_width: u16,
    /// Whether the sidebar is collapsed to icons.
    #[serde(rename = "sidebar-collapsed")]
    pub sidebar_collapsed: bool,
    /// The height of the dock of shells and logs in pixels, as it was
    /// last dragged. The same for every cluster.
    #[serde(rename = "dock-height")]
    pub dock_height: u16,
    /// How large everything in the window is drawn, in percent of the
    /// normal size. The same for every cluster.
    pub zoom: u16,
    /// How many runs go at the same time when an automation is started
    /// on several resources. The same for every cluster.
    #[serde(rename = "automation-runs")]
    pub automation_runs: u16,
    /// The image of the pod a shell on a node runs through; empty for
    /// the default (`node_shell::DEFAULT_IMAGE`). The same for every
    /// cluster.
    #[serde(rename = "node-shell-image", skip_serializing_if = "String::is_empty")]
    pub node_shell_image: String,
    /// The namespace that pod is made in; empty for the default
    /// (`node_shell::DEFAULT_NAMESPACE`).
    #[serde(rename = "node-shell-namespace", skip_serializing_if = "String::is_empty")]
    pub node_shell_namespace: String,
    /// Whether closing the window leaves Plancia running in the system
    /// tray, where the desktop has one.
    #[serde(rename = "close-to-tray")]
    pub close_to_tray: bool,
    /// Kubeconfig files added in the app, read after the default ones.
    pub kubeconfigs: Vec<PathBuf>,
    pub favourites: Vec<Favourite>,
    /// The names given to clusters in the app.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clusters: Vec<ClusterNames>,
    /// Clusters of the always-read kubeconfig files that are not shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<Favourite>,
    /// The order of the cluster bar as it was last arranged. Clusters that
    /// are not listed come after, in kubeconfig order.
    #[serde(rename = "cluster-order", skip_serializing_if = "Vec::is_empty")]
    pub cluster_order: Vec<Favourite>,
    /// The namespaces chosen for each cluster that has a choice.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub namespaces: Vec<ClusterNamespaces>,
    /// Where Prometheus is, for each cluster where the user said.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub prometheus: Vec<ClusterPrometheus>,
    /// The port-forwards saved for each cluster that has some.
    #[serde(rename = "port-forwards", skip_serializing_if = "Vec::is_empty")]
    pub port_forwards: Vec<ClusterForwards>,
    /// The clusters that are protected or read-only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<ClusterGuard>,
    /// The column layout of each kind that has one, by the name `kubectl`
    /// gives the kind (`pods`, `deployments.apps`). The same for every
    /// cluster.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub columns: BTreeMap<String, ColumnSettings>,
    /// The widths the user dragged the columns of the other tables to
    /// (Helm, Argo CD, Traffic paths, the Clusters page and so on): by
    /// the table's name, then by column title, in pixels. The same for
    /// every cluster.
    #[serde(rename = "table-widths", skip_serializing_if = "BTreeMap::is_empty")]
    pub table_widths: BTreeMap<String, BTreeMap<String, u16>>,
    /// What is coloured in the lines of a log, in the order the rules
    /// are tried. The same for every log of every cluster.
    #[serde(rename = "log-highlights", skip_serializing_if = "Vec::is_empty")]
    pub log_highlights: Vec<Highlight>,
    /// The searches of a log kept under a name. The same for every log
    /// of every cluster.
    #[serde(rename = "log-searches", skip_serializing_if = "Vec::is_empty")]
    pub log_searches: Vec<SavedSearch>,
    /// The saved views that every cluster has.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<SavedView>,
    /// The saved views of each cluster that has some of its own.
    #[serde(rename = "cluster-views", skip_serializing_if = "Vec::is_empty")]
    pub cluster_views: Vec<ClusterViews>,
    /// The objects pinned in each cluster that has some.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<ClusterPins>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            title_bar: TitleBar::default(),
            // A first start shows where the everyday kinds are.
            sidebar_open: vec!["workloads".to_string()],
            sidebar_width: 208,
            sidebar_collapsed: false,
            dock_height: 280,
            zoom: 100,
            automation_runs: 4,
            node_shell_image: String::new(),
            node_shell_namespace: String::new(),
            close_to_tray: true,
            kubeconfigs: Vec::new(),
            favourites: Vec::new(),
            clusters: Vec::new(),
            hidden: Vec::new(),
            cluster_order: Vec::new(),
            namespaces: Vec::new(),
            prometheus: Vec::new(),
            port_forwards: Vec::new(),
            guards: Vec::new(),
            columns: BTreeMap::new(),
            table_widths: BTreeMap::new(),
            log_highlights: Vec::new(),
            log_searches: Vec::new(),
            views: Vec::new(),
            cluster_views: Vec::new(),
            pins: Vec::new(),
        }
    }
}

/// What [`Settings::load`] found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Loaded {
    pub settings: Settings,
    /// Set when the file exists but could not be used; the settings are
    /// then the defaults. A message for the user.
    pub warning: Option<String>,
}

/// The settings file for this process.
pub fn default_path() -> Option<PathBuf> {
    path_from(std::env::var_os("XDG_CONFIG_HOME").as_deref().map(Path::new), std::env::home_dir().as_deref())
}

/// [`default_path`] with the environment passed in. A relative or empty
/// `XDG_CONFIG_HOME` is ignored, as the XDG specification says.
pub fn path_from(xdg_config_home: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let base = match xdg_config_home.filter(|p| p.is_absolute()) {
        Some(dir) => dir.to_path_buf(),
        None => home?.join(".config"),
    };
    Some(base.join("plancia").join("settings.toml"))
}

impl Settings {
    /// Read the settings at `path`. Never fails: a missing file gives the
    /// defaults, and so does an unreadable or invalid one, with a warning.
    /// An invalid file is first copied to `settings.toml.invalid`, so the
    /// next save does not destroy what was in it.
    pub fn load(path: &Path) -> Loaded {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Loaded::default(),
            Err(err) => {
                return Loaded {
                    settings: Settings::default(),
                    warning: Some(format!("the settings file {} could not be read: {err}", path.display())),
                };
            }
        };
        match toml::from_str::<Settings>(&text) {
            Ok(settings) => Loaded { settings, warning: None },
            Err(err) => {
                let backup = invalid_copy_path(path);
                let kept = match std::fs::copy(path, &backup) {
                    Ok(_) => format!("a copy was kept at {}", backup.display()),
                    Err(_) => "it will be replaced the next time settings change".to_string(),
                };
                let reason = err.message().to_string();
                Loaded {
                    settings: Settings::default(),
                    warning: Some(format!(
                        "the settings file {} is not valid ({reason}), so default settings are used; {kept}",
                        path.display()
                    )),
                }
            }
        }
    }

    /// Write the settings to `path`, creating its folder. The file is
    /// replaced in one step, so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        write_atomic(path, dir, text.as_bytes(), false)
    }

    /// Remember a kubeconfig file. Returns `false` if it was already there.
    /// The path should be absolute; it is stored as given.
    pub fn add_kubeconfig(&mut self, path: PathBuf) -> bool {
        if path.as_os_str().is_empty() || self.kubeconfigs.contains(&path) {
            return false;
        }
        self.kubeconfigs.push(path);
        true
    }

    /// Forget a kubeconfig file. Favourites that point into it are kept:
    /// they show again if the file comes back. Returns `false` if the file
    /// was not in the list.
    pub fn remove_kubeconfig(&mut self, path: &Path) -> bool {
        let before = self.kubeconfigs.len();
        self.kubeconfigs.retain(|p| p != path);
        self.kubeconfigs.len() != before
    }

    pub fn is_sidebar_open(&self, group: &str) -> bool {
        self.sidebar_open.iter().any(|g| g == group)
    }

    /// Open or close a group of the sidebar. Returns `false` if it was
    /// already that way.
    pub fn set_sidebar_open(&mut self, group: &str, open: bool) -> bool {
        match (self.sidebar_open.iter().position(|g| g == group), open) {
            (None, true) => self.sidebar_open.push(group.to_string()),
            (Some(at), false) => drop(self.sidebar_open.remove(at)),
            _ => return false,
        }
        true
    }

    pub fn is_favourite(&self, kubeconfig: &Path, context: &str) -> bool {
        self.favourites.iter().any(|f| f.kubeconfig == kubeconfig && f.context == context)
    }

    /// Mark or unmark a cluster as favourite. Returns whether it is one now.
    pub fn toggle_favourite(&mut self, kubeconfig: &Path, context: &str) -> bool {
        if self.is_favourite(kubeconfig, context) {
            self.favourites.retain(|f| !(f.kubeconfig == kubeconfig && f.context == context));
            false
        } else {
            self.favourites.push(Favourite { kubeconfig: kubeconfig.to_path_buf(), context: context.to_string() });
            true
        }
    }

    fn names(&self, kubeconfig: &Path, context: &str) -> Option<&ClusterNames> {
        self.clusters.iter().find(|c| c.kubeconfig == kubeconfig && c.context == context)
    }

    /// The name given to a cluster in the app, if it has one.
    pub fn cluster_name(&self, kubeconfig: &Path, context: &str) -> Option<&str> {
        self.names(kubeconfig, context)?.name.as_deref()
    }

    /// The short name given to a cluster's tile, if it has one.
    pub fn cluster_short(&self, kubeconfig: &Path, context: &str) -> Option<&str> {
        self.names(kubeconfig, context)?.short.as_deref()
    }

    /// Name a cluster in the app. Both names are trimmed; an empty one is
    /// forgotten, and the short name keeps its first
    /// [`SHORT_NAME_LETTERS`] letters. Returns `false` if nothing changed.
    pub fn set_cluster_names(&mut self, kubeconfig: &Path, context: &str, name: &str, short: &str) -> bool {
        let name = Some(name.trim().to_string()).filter(|n| !n.is_empty() && n != context);
        let short: String = short.trim().chars().take(SHORT_NAME_LETTERS).collect();
        let short = Some(short).filter(|s| !s.is_empty());
        let named = (name.is_some() || short.is_some()).then(|| ClusterNames {
            kubeconfig: kubeconfig.to_path_buf(),
            context: context.to_string(),
            name,
            short,
        });
        let at = self.clusters.iter().position(|c| c.kubeconfig == kubeconfig && c.context == context);
        match (at, named) {
            (Some(at), Some(named)) if self.clusters[at] == named => return false,
            (Some(at), Some(named)) => self.clusters[at] = named,
            (Some(at), None) => drop(self.clusters.remove(at)),
            (None, Some(named)) => self.clusters.push(named),
            (None, None) => return false,
        }
        true
    }

    /// Where the user said the Prometheus of a cluster is; empty when
    /// they did not.
    pub fn prometheus_of(&self, kubeconfig: &Path, context: &str) -> &str {
        let found = self.prometheus.iter().find(|p| p.kubeconfig == kubeconfig && p.context == context);
        found.map_or("", |p| p.source.as_str())
    }

    /// Say where the Prometheus of a cluster is. An empty text forgets
    /// it. Returns `false` if nothing changed.
    pub fn set_prometheus(&mut self, kubeconfig: &Path, context: &str, source: &str) -> bool {
        let source = source.trim();
        if self.prometheus_of(kubeconfig, context) == source {
            return false;
        }
        self.prometheus.retain(|p| !(p.kubeconfig == kubeconfig && p.context == context));
        if !source.is_empty() {
            self.prometheus.push(ClusterPrometheus {
                kubeconfig: kubeconfig.to_path_buf(),
                context: context.to_string(),
                source: source.to_string(),
            });
        }
        true
    }

    /// The port-forwards saved for a cluster.
    pub fn forwards_of(&self, kubeconfig: &Path, context: &str) -> &[SavedForward] {
        let found = self.port_forwards.iter().find(|f| f.kubeconfig == kubeconfig && f.context == context);
        found.map(|f| f.forwards.as_slice()).unwrap_or_default()
    }

    /// Keep these port-forwards for a cluster; none forgets the cluster's
    /// entry. Returns `false` if nothing changed.
    pub fn set_forwards(&mut self, kubeconfig: &Path, context: &str, forwards: Vec<SavedForward>) -> bool {
        if self.forwards_of(kubeconfig, context) == forwards {
            return false;
        }
        let at = self.port_forwards.iter().position(|f| f.kubeconfig == kubeconfig && f.context == context);
        match (at, forwards.is_empty()) {
            (Some(at), true) => drop(self.port_forwards.remove(at)),
            (Some(at), false) => self.port_forwards[at].forwards = forwards,
            (None, true) => return false,
            (None, false) => self.port_forwards.push(ClusterForwards {
                kubeconfig: kubeconfig.to_path_buf(),
                context: context.to_string(),
                forwards,
            }),
        }
        true
    }

    fn guard(&self, kubeconfig: &Path, context: &str) -> Option<&ClusterGuard> {
        self.guards.iter().find(|g| g.kubeconfig == kubeconfig && g.context == context)
    }

    /// Whether a cluster is marked as protected (production).
    pub fn is_protected(&self, kubeconfig: &Path, context: &str) -> bool {
        self.guard(kubeconfig, context).is_some_and(|guard| guard.protected)
    }

    /// Whether a cluster is read-only in Plancia.
    pub fn is_read_only(&self, kubeconfig: &Path, context: &str) -> bool {
        self.guard(kubeconfig, context).is_some_and(|guard| guard.read_only)
    }

    /// Mark a cluster as protected and as read-only, or neither: a
    /// cluster that is neither is forgotten. Returns `false` if nothing
    /// changed.
    pub fn set_guard(&mut self, kubeconfig: &Path, context: &str, protected: bool, read_only: bool) -> bool {
        if self.is_protected(kubeconfig, context) == protected && self.is_read_only(kubeconfig, context) == read_only {
            return false;
        }
        self.guards.retain(|g| !(g.kubeconfig == kubeconfig && g.context == context));
        if protected || read_only {
            self.guards.push(ClusterGuard {
                kubeconfig: kubeconfig.to_path_buf(),
                context: context.to_string(),
                protected,
                read_only,
            });
        }
        true
    }

    pub fn is_hidden(&self, kubeconfig: &Path, context: &str) -> bool {
        self.hidden.iter().any(|h| h.kubeconfig == kubeconfig && h.context == context)
    }

    /// Hide a cluster or show it again. Returns `false` if it was already
    /// that way.
    pub fn set_hidden(&mut self, kubeconfig: &Path, context: &str, hidden: bool) -> bool {
        match (self.is_hidden(kubeconfig, context), hidden) {
            (false, true) => {
                self.hidden.push(Favourite { kubeconfig: kubeconfig.to_path_buf(), context: context.to_string() })
            }
            (true, false) => self.hidden.retain(|h| !(h.kubeconfig == kubeconfig && h.context == context)),
            _ => return false,
        }
        true
    }

    /// The namespaces chosen for a cluster; none means all of them.
    pub fn namespaces_of(&self, kubeconfig: &Path, context: &str) -> &[String] {
        let found = self.namespaces.iter().find(|n| n.kubeconfig == kubeconfig && n.context == context);
        found.map(|n| n.chosen.as_slice()).unwrap_or_default()
    }

    /// Remember the namespaces chosen for a cluster; an empty choice (all
    /// namespaces) is forgotten. Returns `false` if nothing changed.
    pub fn set_namespaces(&mut self, kubeconfig: &Path, context: &str, chosen: Vec<String>) -> bool {
        if self.namespaces_of(kubeconfig, context) == chosen {
            return false;
        }
        self.namespaces.retain(|n| !(n.kubeconfig == kubeconfig && n.context == context));
        if !chosen.is_empty() {
            self.namespaces.push(ClusterNamespaces {
                kubeconfig: kubeconfig.to_path_buf(),
                context: context.to_string(),
                chosen,
            });
        }
        true
    }

    /// Remember the column layout of a kind; an empty one is forgotten.
    /// Returns `false` if nothing changed.
    pub fn set_columns(&mut self, kind: &str, columns: ColumnSettings) -> bool {
        if self.columns.get(kind).is_some_and(|kept| *kept == columns)
            || (columns.is_empty() && !self.columns.contains_key(kind))
        {
            return false;
        }
        if columns.is_empty() {
            self.columns.remove(kind);
        } else {
            self.columns.insert(kind.to_string(), columns);
        }
        true
    }

    /// Remember the widths the columns of a table were dragged to; a
    /// table with none is forgotten. Returns `false` if nothing changed.
    pub fn set_table_widths(&mut self, table: &str, widths: BTreeMap<String, u16>) -> bool {
        if self.table_widths.get(table).map_or(widths.is_empty(), |kept| *kept == widths) {
            return false;
        }
        if widths.is_empty() {
            self.table_widths.remove(table);
        } else {
            self.table_widths.insert(table.to_string(), widths);
        }
        true
    }

    /// Keep a search of a log under its name: a search of the same name
    /// is replaced where it is, a new one goes last. A search without a
    /// name, or that looks for nothing, is not kept. Returns `false` if
    /// nothing changed.
    pub fn save_log_search(&mut self, search: SavedSearch) -> bool {
        let search = SavedSearch { name: search.name.trim().to_string(), ..search };
        if search.name.is_empty() || (search.text.is_empty() && search.filters.is_empty()) {
            return false;
        }
        match self.log_searches.iter_mut().find(|kept| kept.name == search.name) {
            Some(kept) if *kept == search => false,
            Some(kept) => {
                *kept = search;
                true
            }
            None => {
                self.log_searches.push(search);
                true
            }
        }
    }

    /// Forget the saved search of this name. Returns `false` if there
    /// was none.
    pub fn remove_log_search(&mut self, name: &str) -> bool {
        let before = self.log_searches.len();
        self.log_searches.retain(|kept| kept.name != name);
        self.log_searches.len() != before
    }

    /// The saved views a cluster has: its own first, then the ones of
    /// every cluster, each in the order they were saved. `true` marks a
    /// view of every cluster.
    pub fn views_of(&self, kubeconfig: &Path, context: &str) -> Vec<(bool, &SavedView)> {
        let own = self.cluster_views.iter().filter(|c| c.kubeconfig == kubeconfig && c.context == context);
        own.flat_map(|c| &c.views).map(|view| (false, view)).chain(self.views.iter().map(|view| (true, view))).collect()
    }

    /// The views of `cluster`, or of every cluster when there is none.
    fn views_in(&self, cluster: Option<(&Path, &str)>) -> &[SavedView] {
        match cluster {
            None => &self.views,
            Some((kubeconfig, context)) => self
                .cluster_views
                .iter()
                .find(|c| c.kubeconfig == kubeconfig && c.context == context)
                .map(|c| c.views.as_slice())
                .unwrap_or_default(),
        }
    }

    fn views_in_mut(&mut self, cluster: Option<(&Path, &str)>) -> &mut Vec<SavedView> {
        let Some((kubeconfig, context)) = cluster else { return &mut self.views };
        let at = self.cluster_views.iter().position(|c| c.kubeconfig == kubeconfig && c.context == context);
        let at = at.unwrap_or_else(|| {
            self.cluster_views.push(ClusterViews {
                kubeconfig: kubeconfig.to_path_buf(),
                context: context.to_string(),
                views: Vec::new(),
            });
            self.cluster_views.len() - 1
        });
        &mut self.cluster_views[at].views
    }

    /// A cluster that has no view of its own left has no entry.
    fn drop_empty_views(&mut self) {
        self.cluster_views.retain(|c| !c.views.is_empty());
    }

    /// The view of `kind` called `name` among those of `cluster`, or
    /// among those of every cluster when there is none.
    pub fn view(&self, cluster: Option<(&Path, &str)>, kind: &str, name: &str) -> Option<&SavedView> {
        self.views_in(cluster).iter().find(|view| view.kind == kind && view.name == name)
    }

    /// Keep a view for `cluster`, or for every cluster when there is
    /// none. A view of the same kind and name there is replaced where it
    /// is; a new one goes last. A view without a name is not kept.
    /// Returns `false` if nothing changed.
    pub fn save_view(&mut self, cluster: Option<(&Path, &str)>, view: SavedView) -> bool {
        let Some(name) = crate::views::view_name(&view.name) else { return false };
        let view = SavedView { name, ..view };
        let views = self.views_in_mut(cluster);
        let changed = match views.iter_mut().find(|kept| kept.kind == view.kind && kept.name == view.name) {
            Some(kept) if *kept == view => false,
            Some(kept) => {
                *kept = view;
                true
            }
            None => {
                views.push(view);
                true
            }
        };
        self.drop_empty_views();
        changed
    }

    /// Forget a view. Returns `false` if there was none.
    pub fn remove_view(&mut self, cluster: Option<(&Path, &str)>, kind: &str, name: &str) -> bool {
        if self.view(cluster, kind, name).is_none() {
            return false;
        }
        self.views_in_mut(cluster).retain(|view| !(view.kind == kind && view.name == name));
        self.drop_empty_views();
        true
    }

    /// Call a view something else. Returns `false` if there is no such
    /// view, the new name is none, or another view of the kind has it.
    pub fn rename_view(&mut self, cluster: Option<(&Path, &str)>, kind: &str, name: &str, to: &str) -> bool {
        let Some(to) = crate::views::view_name(to) else { return false };
        if to == name || self.view(cluster, kind, &to).is_some() {
            return false;
        }
        match self.views_in_mut(cluster).iter_mut().find(|view| view.kind == kind && view.name == name) {
            Some(view) => {
                view.name = to;
                true
            }
            None => false,
        }
    }

    /// Make a view of a cluster a view of every cluster (`global`), or
    /// a view of every cluster one of this cluster alone. Returns `false`
    /// if there is no such view, or where it would go already has one
    /// of its kind and name.
    pub fn move_view(&mut self, kubeconfig: &Path, context: &str, kind: &str, name: &str, global: bool) -> bool {
        let cluster = Some((kubeconfig, context));
        let (from, to) = if global { (cluster, None) } else { (None, cluster) };
        if self.view(to, kind, name).is_some() {
            return false;
        }
        let Some(view) = self.view(from, kind, name).cloned() else { return false };
        self.views_in_mut(from).retain(|kept| !(kept.kind == kind && kept.name == name));
        self.views_in_mut(to).push(view);
        self.drop_empty_views();
        true
    }

    /// The objects pinned in a cluster, in the order they were pinned.
    pub fn pins_of(&self, kubeconfig: &Path, context: &str) -> &[Pin] {
        let found = self.pins.iter().find(|p| p.kubeconfig == kubeconfig && p.context == context);
        found.map(|p| p.pins.as_slice()).unwrap_or_default()
    }

    pub fn is_pinned(&self, kubeconfig: &Path, context: &str, pin: &Pin) -> bool {
        self.pins_of(kubeconfig, context).iter().any(|kept| kept.same(pin))
    }

    /// Pin an object in a cluster. Returns `false` if it was pinned.
    pub fn pin(&mut self, kubeconfig: &Path, context: &str, pin: Pin) -> bool {
        if self.is_pinned(kubeconfig, context, &pin) {
            return false;
        }
        match self.pins.iter_mut().find(|p| p.kubeconfig == kubeconfig && p.context == context) {
            Some(kept) => kept.pins.push(pin),
            None => self.pins.push(ClusterPins {
                kubeconfig: kubeconfig.to_path_buf(),
                context: context.to_string(),
                pins: vec![pin],
            }),
        }
        true
    }

    /// Take the pin off an object. Returns `false` if it had none.
    pub fn unpin(&mut self, kubeconfig: &Path, context: &str, pin: &Pin) -> bool {
        if !self.is_pinned(kubeconfig, context, pin) {
            return false;
        }
        for kept in self.pins.iter_mut().filter(|p| p.kubeconfig == kubeconfig && p.context == context) {
            kept.pins.retain(|kept| !kept.same(pin));
        }
        self.pins.retain(|p| !p.pins.is_empty());
        true
    }

    /// Where a cluster stands in the arranged order, if it was arranged.
    pub fn cluster_rank(&self, kubeconfig: &Path, context: &str) -> Option<usize> {
        self.cluster_order.iter().position(|o| o.kubeconfig == kubeconfig && o.context == context)
    }

    /// Put `clusters`, given in kubeconfig order, in the arranged order:
    /// the arranged ones first as they were arranged, then the others as
    /// they came.
    pub fn arranged<T>(&self, mut clusters: Vec<T>, key: impl Fn(&T) -> (&Path, &str)) -> Vec<T> {
        clusters.sort_by_key(|cluster| {
            let (kubeconfig, context) = key(cluster);
            self.cluster_rank(kubeconfig, context).unwrap_or(usize::MAX)
        });
        clusters
    }

    /// Remember the order of the cluster bar. Returns `false` if it is the
    /// order already kept.
    pub fn set_cluster_order(&mut self, order: Vec<Favourite>) -> bool {
        if self.cluster_order == order {
            return false;
        }
        self.cluster_order = order;
        true
    }
}

fn invalid_copy_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".invalid");
    path.with_file_name(name)
}

/// Temporary file in the same folder, flushed to disk, then renamed.
/// A `private` file is created for its owner alone.
fn write_atomic(path: &Path, dir: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp{}", std::process::id()));
    let temporary = dir.join(name);
    let result = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            options.mode(0o600);
            // One left behind by a run that was cut short keeps the
            // mode it had: make sure of it before anything is written.
            if temporary.exists() {
                std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))?;
            }
        }
        #[cfg(not(unix))]
        let _ = private;
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}
