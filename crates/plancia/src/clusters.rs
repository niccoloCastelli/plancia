//! Clusters in the app's own terms: the name and short name a cluster is
//! given here, its place in the cluster bar, and removing it from view.
//! All of it lives in the settings file, keyed by the kubeconfig file and
//! the context. One thing here edits a kubeconfig file, and says so
//! before it does: "Remove from kubeconfig", which takes a cluster out
//! of the file it comes from (`plancia_core::kubeconfig_remove`).

use std::path::PathBuf;

use iced::widget::{Space, column, operation, row, text, text_input};
use iced::{Alignment, Element, Length, Padding, Task};
use plancia_core::kubeconfig_remove::{self, Entry, Fate, Plan};
use plancia_core::prometheus::{Login, Secret, Source};
use plancia_core::{Favourite, display_path};
use plancia_ui::chrome;
use plancia_ui::space::*;
use plancia_ui::style::{self, Btn};
use plancia_ui::typography::*;
use plancia_ui::widget::{self, Field};
use plancia_ui::{ColorToken as T, detail, font, form};

use crate::app::{App, Message};
use crate::shell::Msg;

/// The widget ids of the fields of the cluster dialog.
pub const NAME_ID: &str = "cluster-name";
pub const SHORT_ID: &str = "cluster-short";
pub const PROMETHEUS_ID: &str = "cluster-prometheus";
pub const USERNAME_ID: &str = "cluster-prometheus-username";
pub const PASSWORD_ID: &str = "cluster-prometheus-password";
pub const TOKEN_ID: &str = "cluster-prometheus-token";
pub const ARGO_USERNAME_ID: &str = "cluster-argocd-username";
pub const ARGO_PASSWORD_ID: &str = "cluster-argocd-password";
pub const ARGO_TOKEN_ID: &str = "cluster-argocd-token";

/// What the dialog says under the login of Argo CD.
pub const ARGO_LOGIN_HELP: &str = "For the Diff tab of an Application, which is read from Argo CD's own API server: a \
                                   token of an Argo CD account, or its user name and password. It is sent only to \
                                   that server, over a connection through the cluster.";

/// The two settings of the dialog's Protection section, and what stands
/// under each.
pub const PROTECTED_LABEL: &str = "Protected cluster";
pub const PROTECTED_HELP: &str = "For production. The tile and the title bar are marked. Deleting, draining a node, \
                                  rolling back, uninstalling a release, a sync that prunes, applying edited YAML \
                                  and turning this off ask for the cluster's name to be typed first. A restart, \
                                  cordoning, scaling to zero and every automation ask a plain question.";
pub const READ_ONLY_LABEL: &str = "Read-only";
pub const READ_ONLY_HELP: &str = "Plancia changes nothing in this cluster: no edit, delete, scale, restart, drain or \
                                  cordon, no Helm or Argo CD action, no automation and no shell. Logs and \
                                  port-forwards still work.";

/// The row of a cluster's menu that takes it out of its kubeconfig file,
/// and the button that does it.
pub const REMOVE_ENTRY: &str = "Remove from kubeconfig...";
pub const REMOVE_ENTRY_ACTION: &str = "Remove from kubeconfig";
/// What that question says before anything else.
pub const REMOVE_ENTRY_LOSS: &str = "This edits the file and cannot be undone. Credentials kept in what is removed are lost, unless they are also kept somewhere else.";
/// What it says when the file cannot be edited in place.
pub const REMOVE_ENTRY_REWRITTEN: &str = "This file is not laid out the way kubectl writes it, so it will be written again whole: it will say the same, but its comments and layout are lost.";

/// The way a Prometheus is logged in to, as chosen in the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoginKind {
    #[default]
    None,
    Basic,
    Bearer,
}

/// The login of a cluster's Prometheus while it is typed. What was typed
/// for a kind stays when another is chosen, until the dialog is saved.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoginDraft {
    pub kind: LoginKind,
    pub username: String,
    pub password: Secret,
    pub token: Secret,
    /// The password or the token shows as typed, not as dots: the eye
    /// button was pressed. Off again whenever the kind changes, and with
    /// every dialog that opens.
    pub revealed: bool,
}

impl LoginDraft {
    fn of(login: Login) -> Self {
        match login {
            Login::None => Self::default(),
            Login::Basic { username, password } => {
                Self { kind: LoginKind::Basic, username, password, ..Self::default() }
            }
            Login::Bearer { token } => Self { kind: LoginKind::Bearer, token, ..Self::default() },
        }
    }

    /// The login that is kept: that of the kind chosen.
    fn login(self) -> Login {
        match self.kind {
            LoginKind::None => Login::None,
            LoginKind::Basic => Login::Basic { username: self.username, password: self.password },
            LoginKind::Bearer => Login::Bearer { token: self.token },
        }
        .typed()
    }
}

/// A change to a login while it is typed.
#[derive(Debug, Clone)]
pub enum LoginEdit {
    Kind(LoginKind),
    Username(String),
    Password(Secret),
    Token(Secret),
    /// Show the password or the token as typed, or hide it again.
    Reveal(bool),
}

impl LoginDraft {
    fn edit(&mut self, edit: LoginEdit) {
        match edit {
            LoginEdit::Kind(kind) => {
                self.kind = kind;
                self.revealed = false;
            }
            LoginEdit::Username(value) => self.username = value,
            LoginEdit::Password(value) => self.password = value,
            LoginEdit::Token(value) => self.token = value,
            LoginEdit::Reveal(shown) => self.revealed = shown,
        }
    }
}

/// The widget ids of the fields of a login.
#[derive(Debug, Clone, Copy)]
struct LoginIds {
    username: &'static str,
    password: &'static str,
    token: &'static str,
}

/// The change to the login of Prometheus as the message it has always
/// been.
fn prometheus_edit(edit: LoginEdit) -> ClusterMsg {
    match edit {
        LoginEdit::Kind(kind) => ClusterMsg::LoginKind(kind),
        LoginEdit::Username(value) => ClusterMsg::Username(value),
        LoginEdit::Password(value) => ClusterMsg::Password(value),
        LoginEdit::Token(value) => ClusterMsg::Token(value),
        LoginEdit::Reveal(shown) => ClusterMsg::Reveal(shown),
    }
}

/// The dialog of a cluster that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
// One dialog at a time: the size of the settings' fields costs nothing.
#[allow(clippy::large_enum_variant)]
pub enum ClusterDialog {
    /// Rename, or the cluster's settings when `full`: the same fields,
    /// with the favourite flag and the facts about the cluster.
    /// `prometheus` is where the cluster's Prometheus is, as typed, and
    /// `login` how it is logged in to.
    Edit {
        context: String,
        name: String,
        short: String,
        favourite: bool,
        full: bool,
        prometheus: String,
        login: LoginDraft,
        /// How the cluster's Argo CD is logged in to, for the diff of an
        /// Application.
        argo: LoginDraft,
        /// Marked as protected (production), and read-only in the app.
        protected: bool,
        read_only: bool,
    },
    /// Asking before the cluster leaves the bar and the catalog.
    Remove { context: String },
    /// Asking before the cluster is taken out of the kubeconfig file it
    /// comes from: `plan` is what goes and what stays. For a protected
    /// cluster the question wants its name, typed into `typed`.
    RemoveEntry { context: String, plan: Plan, typed: String },
    /// Asking before a cluster stops being protected or read-only:
    /// `protected` and `read_only` are what it will be. While it is
    /// protected the question wants its name, typed into `typed`. Asked
    /// from the settings dialog, `draft` is that dialog as it was left:
    /// a yes saves it, a no goes back to it.
    Unguard { context: String, protected: bool, read_only: bool, typed: String, draft: Option<Box<ClusterDialog>> },
}

/// The checkboxes of the cluster's settings, as they stand in the dialog.
#[derive(Debug, Clone, Copy)]
struct Ticks {
    favourite: bool,
    protected: bool,
    read_only: bool,
}

/// What removing a cluster from the app means for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removal {
    /// It comes from a kubeconfig file added in the app: the file leaves
    /// the settings, and every context of it with it.
    File { path: PathBuf, contexts: Vec<String> },
    /// It comes from a kubeconfig file Plancia always reads: it is hidden.
    Hide { path: PathBuf },
}

#[derive(Debug, Clone)]
pub enum ClusterMsg {
    /// Open the rename dialog of a context, or its settings (`true`).
    Edit(String, bool),
    Name(String),
    Short(String),
    Favourite(bool),
    /// The two checkboxes of the dialog's Protection section.
    Protected(bool),
    ReadOnly(bool),
    /// Mark a context as protected or not, or make it read-only or not:
    /// the rows of the tile's menu. On is at once; off asks first.
    Protect(String, bool),
    Lock(String, bool),
    /// The cluster's name, as typed into the question before it stops
    /// being protected.
    Typed(String),
    /// That question was answered with yes.
    Unguard,
    /// Where the cluster's Prometheus is, as typed.
    Prometheus(String),
    /// How the cluster's Prometheus is logged in to, and what is typed
    /// for it. The password and the token are not printed with the
    /// message.
    LoginKind(LoginKind),
    Username(String),
    Password(Secret),
    Token(Secret),
    /// Show the password or the token as typed, or hide it again.
    Reveal(bool),
    /// The same for the login of the cluster's Argo CD.
    Argo(LoginEdit),
    /// A toast of the shell was closed, or the pointer came onto it or
    /// left it.
    DismissToast(u64),
    HoverToast(u64, bool),
    Save,
    /// Ask before removing a context.
    AskRemove(String),
    /// The removal was confirmed.
    Remove,
    /// Ask before taking a context out of its kubeconfig file: the files
    /// are read first, to say what would go.
    AskRemoveEntry(String),
    /// They were read: what would go, or why it cannot be said.
    EntryPlanned(String, Result<Plan, String>),
    /// That question was answered with yes.
    RemoveEntry,
    /// The file was edited, or could not be.
    EntryRemoved(Plan, Result<(), String>),
    Close,
    /// Move a context one place up (`true`) or down in its group.
    Move(String, bool),
    /// Show a hidden cluster again.
    Show(Favourite),
    /// The tiles of the cluster bar were scrolled this far.
    Scrolled(f32),
}

fn msg(message: ClusterMsg) -> Message {
    Message::Shell(Msg::Cluster(message))
}

impl App {
    /// The name a cluster goes by in the app: the one it was given here,
    /// or its context name.
    pub fn cluster_label(&self, context: &str) -> String {
        self.catalog
            .get(context)
            .and_then(|entry| self.settings.cluster_name(&entry.source, context))
            .unwrap_or(context)
            .to_string()
    }

    /// The short name given to a cluster's tile, if it has one.
    pub fn cluster_short(&self, context: &str) -> Option<String> {
        let entry = self.catalog.get(context)?;
        self.settings.cluster_short(&entry.source, context).map(str::to_string)
    }

    /// What removing this context does: see [`Removal`].
    pub fn removal(&self, context: &str) -> Option<Removal> {
        let path = self.catalog.get(context)?.source.clone();
        let always_read = plancia_core::kubeconfig::default_paths().contains(&path);
        if self.settings.kubeconfigs.contains(&path) && !always_read {
            let contexts =
                self.catalog.entries().iter().filter(|e| e.source == path).map(|e| e.context.clone()).collect();
            Some(Removal::File { path, contexts })
        } else {
            Some(Removal::Hide { path })
        }
    }

    /// Whether a context can move one place up or down: it has a
    /// neighbour on that side in its own group.
    pub fn can_move_cluster(&self, context: &str, up: bool) -> bool {
        self.cluster_swap(context, up).is_some()
    }

    /// The positions to exchange in the bar's order to move `context`.
    fn cluster_swap(&self, context: &str, up: bool) -> Option<(usize, usize)> {
        let tiles = self.cluster_tiles();
        let at = tiles.iter().position(|(c, _)| *c == context)?;
        let other = if up { at.checked_sub(1)? } else { at + 1 };
        (tiles.get(other)?.1 == tiles[at].1).then_some((at, other))
    }

    pub(crate) fn update_cluster(&mut self, message: ClusterMsg) -> Task<Message> {
        match message {
            ClusterMsg::Edit(context, full) => {
                if self.catalog.get(&context).is_none() {
                    return Task::none();
                }
                let entry = self.catalog.get(&context);
                let name = entry.and_then(|e| self.settings.cluster_name(&e.source, &context)).unwrap_or_default();
                self.shell.cluster_dialog = Some(ClusterDialog::Edit {
                    name: name.to_string(),
                    short: self.cluster_short(&context).unwrap_or_default(),
                    favourite: self.is_favourite(&context),
                    prometheus: entry
                        .map(|e| self.settings.prometheus_of(&e.source, &context).to_string())
                        .unwrap_or_default(),
                    login: entry
                        .map(|e| LoginDraft::of(self.logins.prometheus_of(&e.source, &context)))
                        .unwrap_or_default(),
                    argo: entry.map(|e| LoginDraft::of(self.logins.argocd_of(&e.source, &context))).unwrap_or_default(),
                    protected: entry.is_some_and(|e| self.settings.is_protected(&e.source, &context)),
                    read_only: entry.is_some_and(|e| self.settings.is_read_only(&e.source, &context)),
                    context,
                    full,
                });
                operation::focus(NAME_ID)
            }
            ClusterMsg::Name(value) => {
                if let Some(ClusterDialog::Edit { name, .. }) = &mut self.shell.cluster_dialog {
                    *name = value;
                }
                Task::none()
            }
            ClusterMsg::Short(value) => {
                if let Some(ClusterDialog::Edit { short, .. }) = &mut self.shell.cluster_dialog {
                    *short = value.chars().take(plancia_core::settings::SHORT_NAME_LETTERS).collect();
                }
                Task::none()
            }
            ClusterMsg::Prometheus(value) => {
                if let Some(ClusterDialog::Edit { prometheus, .. }) = &mut self.shell.cluster_dialog {
                    *prometheus = value;
                }
                Task::none()
            }
            ClusterMsg::LoginKind(kind) => {
                if let Some(ClusterDialog::Edit { login, .. }) = &mut self.shell.cluster_dialog {
                    login.kind = kind;
                    login.revealed = false;
                }
                match kind {
                    LoginKind::None => Task::none(),
                    LoginKind::Basic => operation::focus(USERNAME_ID),
                    LoginKind::Bearer => operation::focus(TOKEN_ID),
                }
            }
            ClusterMsg::Username(value) => {
                if let Some(ClusterDialog::Edit { login, .. }) = &mut self.shell.cluster_dialog {
                    login.username = value;
                }
                Task::none()
            }
            ClusterMsg::Password(value) => {
                if let Some(ClusterDialog::Edit { login, .. }) = &mut self.shell.cluster_dialog {
                    login.password = value;
                }
                Task::none()
            }
            ClusterMsg::Token(value) => {
                if let Some(ClusterDialog::Edit { login, .. }) = &mut self.shell.cluster_dialog {
                    login.token = value;
                }
                Task::none()
            }
            ClusterMsg::Reveal(shown) => {
                if let Some(ClusterDialog::Edit { login, .. }) = &mut self.shell.cluster_dialog {
                    login.revealed = shown;
                }
                Task::none()
            }
            ClusterMsg::Argo(edit) => {
                let focus = match &edit {
                    LoginEdit::Kind(LoginKind::Basic) => operation::focus(ARGO_USERNAME_ID),
                    LoginEdit::Kind(LoginKind::Bearer) => operation::focus(ARGO_TOKEN_ID),
                    _ => Task::none(),
                };
                if let Some(ClusterDialog::Edit { argo, .. }) = &mut self.shell.cluster_dialog {
                    argo.edit(edit);
                }
                focus
            }
            ClusterMsg::DismissToast(id) => {
                self.shell.toasts.dismiss(id);
                Task::none()
            }
            ClusterMsg::HoverToast(id, hovered) => {
                self.shell.toasts.hover(id, hovered, self.now);
                Task::none()
            }
            ClusterMsg::Favourite(value) => {
                if let Some(ClusterDialog::Edit { favourite, .. }) = &mut self.shell.cluster_dialog {
                    *favourite = value;
                }
                Task::none()
            }
            ClusterMsg::Protected(value) => {
                if let Some(ClusterDialog::Edit { protected, .. }) = &mut self.shell.cluster_dialog {
                    *protected = value;
                }
                Task::none()
            }
            ClusterMsg::ReadOnly(value) => {
                if let Some(ClusterDialog::Edit { read_only, .. }) = &mut self.shell.cluster_dialog {
                    *read_only = value;
                }
                Task::none()
            }
            ClusterMsg::Protect(context, on) => {
                let Some(source) = self.catalog.get(&context).map(|entry| entry.source.clone()) else {
                    return Task::none();
                };
                let (protected, read_only) =
                    (self.settings.is_protected(&source, &context), self.settings.is_read_only(&source, &context));
                match (protected, on) {
                    // On at once; off only after a question.
                    (false, true) => self.set_guard(&context, true, read_only),
                    (true, false) => self.ask_unguard(context, false, read_only, None),
                    _ => Task::none(),
                }
            }
            ClusterMsg::Lock(context, on) => {
                let Some(source) = self.catalog.get(&context).map(|entry| entry.source.clone()) else {
                    return Task::none();
                };
                let (protected, read_only) =
                    (self.settings.is_protected(&source, &context), self.settings.is_read_only(&source, &context));
                match (read_only, on) {
                    (false, true) => self.set_guard(&context, protected, true),
                    (true, false) => self.ask_unguard(context, protected, false, None),
                    _ => Task::none(),
                }
            }
            ClusterMsg::Typed(value) => {
                if let Some(ClusterDialog::Unguard { typed, .. } | ClusterDialog::RemoveEntry { typed, .. }) =
                    &mut self.shell.cluster_dialog
                {
                    *typed = value;
                }
                Task::none()
            }
            ClusterMsg::AskRemoveEntry(context) => {
                let Some(entry) = self.catalog.get(&context) else { return Task::none() };
                let (files, source) = (self.catalog.files().to_vec(), entry.source.clone());
                // The files are read off the UI; the question follows.
                Task::perform(
                    async move {
                        let asked = context.clone();
                        let read = move || kubeconfig_remove::plan(&files, &source, &asked);
                        let plan = match tokio::task::spawn_blocking(read).await {
                            Ok(plan) => plan.map_err(|err| err.to_string()),
                            Err(err) => Err(err.to_string()),
                        };
                        (context, plan)
                    },
                    |(context, plan)| msg(ClusterMsg::EntryPlanned(context, plan)),
                )
            }
            ClusterMsg::EntryPlanned(context, plan) => {
                // Something else was opened meanwhile: it keeps the window.
                if self.shell.cluster_dialog.is_some() || self.catalog.get(&context).is_none() {
                    return Task::none();
                }
                match plan {
                    Ok(plan) => {
                        self.shell.cluster_dialog =
                            Some(ClusterDialog::RemoveEntry { context, plan, typed: String::new() });
                        match self.remove_entry_name() {
                            Some(_) => operation::focus(plancia_ui::confirm::TYPED_ID),
                            None => Task::none(),
                        }
                    }
                    Err(why) => {
                        self.shell.toasts.push(plancia_ui::toast::Kind::Failure, why, self.now);
                        Task::none()
                    }
                }
            }
            ClusterMsg::RemoveEntry => {
                // `App::confirm_withheld` let this through: the name was
                // typed, where one is wanted.
                let Some(ClusterDialog::RemoveEntry { plan, .. }) = self.shell.cluster_dialog.take() else {
                    return Task::none();
                };
                let files = self.catalog.files().to_vec();
                Task::perform(
                    async move {
                        let edited = plan.clone();
                        let edit = move || kubeconfig_remove::remove(&files, &edited);
                        let done = match tokio::task::spawn_blocking(edit).await {
                            Ok(done) => done.map_err(|err| err.to_string()),
                            Err(err) => Err(err.to_string()),
                        };
                        (plan, done)
                    },
                    |(plan, done)| msg(ClusterMsg::EntryRemoved(plan, done)),
                )
            }
            ClusterMsg::EntryRemoved(plan, done) => {
                use plancia_ui::toast::Kind;
                match done {
                    Ok(()) => {
                        let said =
                            format!("Removed {} from {}", self.cluster_label(&plan.context), display_path(&plan.path));
                        self.close_clusters(std::slice::from_ref(&plan.context));
                        self.shell.toasts.push(Kind::Success, said, self.now);
                        // The file is read again: the cluster is gone from
                        // the bar and the list.
                        self.update(Message::ReloadCatalog)
                    }
                    Err(why) => {
                        self.shell.toasts.push(Kind::Failure, why, self.now);
                        Task::none()
                    }
                }
            }
            ClusterMsg::Unguard => {
                // `App::confirm_withheld` let this through: the name was
                // typed, where one is wanted.
                let Some(ClusterDialog::Unguard { context, protected, read_only, draft, .. }) =
                    self.shell.cluster_dialog.take()
                else {
                    return Task::none();
                };
                match draft {
                    Some(draft) => {
                        self.shell.cluster_dialog = Some(*draft);
                        self.save_cluster(true)
                    }
                    None => self.set_guard(&context, protected, read_only),
                }
            }
            ClusterMsg::Save => self.save_cluster(false),
            ClusterMsg::AskRemove(context) => {
                if self.removal(&context).is_some() {
                    self.shell.cluster_dialog = Some(ClusterDialog::Remove { context });
                }
                Task::none()
            }
            ClusterMsg::Remove => {
                let Some(ClusterDialog::Remove { context }) = self.shell.cluster_dialog.take() else {
                    return Task::none();
                };
                match self.removal(&context) {
                    Some(Removal::File { path, contexts }) => {
                        self.close_clusters(&contexts);
                        self.update(Message::RemoveKubeconfig(path))
                    }
                    Some(Removal::Hide { path }) => {
                        self.close_clusters(std::slice::from_ref(&context));
                        self.settings.set_hidden(&path, &context, true);
                        self.drop_hidden();
                        self.save_shell_settings()
                    }
                    None => Task::none(),
                }
            }
            ClusterMsg::Close => {
                // A no to the question of the settings dialog goes back
                // to the dialog, as it was left.
                self.shell.cluster_dialog = match self.shell.cluster_dialog.take() {
                    Some(ClusterDialog::Unguard { draft: Some(draft), .. }) => Some(*draft),
                    _ => None,
                };
                Task::none()
            }
            ClusterMsg::Move(context, up) => {
                let Some((at, other)) = self.cluster_swap(&context, up) else { return Task::none() };
                let mut order: Vec<Favourite> = self
                    .cluster_tiles()
                    .into_iter()
                    .filter_map(|(context, _)| {
                        let entry = self.catalog.get(context)?;
                        Some(Favourite { kubeconfig: entry.source.clone(), context: context.to_string() })
                    })
                    .collect();
                if at.max(other) >= order.len() {
                    return Task::none();
                }
                order.swap(at, other);
                // The keyboard's place in the bar goes with the tile.
                if self.shell.cluster_cursor == Some(at) {
                    self.shell.cluster_cursor = Some(other);
                }
                if self.settings.set_cluster_order(order) { self.save_shell_settings() } else { Task::none() }
            }
            ClusterMsg::Show(hidden) => {
                if self.settings.set_hidden(&hidden.kubeconfig, &hidden.context, false) {
                    Task::batch([self.save_shell_settings(), self.update(Message::ReloadCatalog)])
                } else {
                    Task::none()
                }
            }
            ClusterMsg::Scrolled(offset) => {
                self.shell.cluster_scroll = offset.max(0.0);
                Task::none()
            }
        }
    }

    /// Set how careful Plancia is with a cluster, say what changed, and
    /// keep it.
    fn set_guard(&mut self, context: &str, protected: bool, read_only: bool) -> Task<Message> {
        let Some(source) = self.catalog.get(context).map(|entry| entry.source.clone()) else {
            return Task::none();
        };
        let was = (self.settings.is_protected(&source, context), self.settings.is_read_only(&source, context));
        if !self.settings.set_guard(&source, context, protected, read_only) {
            return Task::none();
        }
        let label = self.cluster_label(context);
        let mut say = |said: String| self.shell.toasts.push(plancia_ui::toast::Kind::Success, said, self.now);
        match (was.0, protected) {
            (false, true) => drop(say(format!("{label} is protected"))),
            (true, false) => drop(say(format!("{label} is no longer protected"))),
            _ => {}
        }
        match (was.1, read_only) {
            (false, true) => drop(say(format!("{label} is read-only"))),
            (true, false) => drop(say(format!("{label} can be changed again"))),
            _ => {}
        }
        self.save_shell_settings()
    }

    /// Ask before a cluster stops being protected or read-only. While it
    /// is protected the question wants its name, and its field takes the
    /// keyboard.
    fn ask_unguard(
        &mut self,
        context: String,
        protected: bool,
        read_only: bool,
        draft: Option<Box<ClusterDialog>>,
    ) -> Task<Message> {
        self.shell.cluster_dialog =
            Some(ClusterDialog::Unguard { context, protected, read_only, typed: String::new(), draft });
        match self.unguard_name() {
            Some(_) => operation::focus(plancia_ui::confirm::TYPED_ID),
            None => Task::none(),
        }
    }

    /// The name the question about a cluster's protection wants typed:
    /// the cluster's, while it is protected. Turning read-only off on a
    /// protected cluster wants it too; on any other it is a plain question.
    pub(crate) fn unguard_name(&self) -> Option<String> {
        let Some(ClusterDialog::Unguard { context, .. }) = &self.shell.cluster_dialog else { return None };
        let entry = self.catalog.get(context)?;
        self.settings.is_protected(&entry.source, context).then(|| self.cluster_label(context))
    }

    /// Whether that question is being confirmed before the name is typed.
    pub(crate) fn unguard_withheld(&self) -> bool {
        let Some(ClusterDialog::Unguard { typed, .. }) = &self.shell.cluster_dialog else { return false };
        self.unguard_name().is_some_and(|name| !plancia_ui::confirm::is_named(&name, typed))
    }

    /// The name the question about taking a cluster out of its
    /// kubeconfig file wants typed: the cluster's, when it is protected.
    pub(crate) fn remove_entry_name(&self) -> Option<String> {
        let Some(ClusterDialog::RemoveEntry { context, .. }) = &self.shell.cluster_dialog else { return None };
        let entry = self.catalog.get(context)?;
        self.settings.is_protected(&entry.source, context).then(|| self.cluster_label(context))
    }

    /// Whether that question is being confirmed before the name is typed.
    pub(crate) fn remove_entry_withheld(&self) -> bool {
        let Some(ClusterDialog::RemoveEntry { typed, .. }) = &self.shell.cluster_dialog else { return false };
        self.remove_entry_name().is_some_and(|name| !plancia_ui::confirm::is_named(&name, typed))
    }

    /// Save the settings dialog of a cluster. Unless it was `allowed`, a
    /// dialog that takes protection or read-only away asks first.
    fn save_cluster(&mut self, allowed: bool) -> Task<Message> {
        let Some(dialog) = self.shell.cluster_dialog.take() else { return Task::none() };
        let ClusterDialog::Edit {
            context,
            name,
            short,
            favourite,
            full,
            prometheus,
            login,
            argo,
            protected,
            read_only,
        } = dialog.clone()
        else {
            self.shell.cluster_dialog = Some(dialog);
            return Task::none();
        };
        let Some(source) = self.catalog.get(&context).map(|entry| entry.source.clone()) else {
            return Task::none();
        };
        let lowered = (self.settings.is_protected(&source, &context) && !protected)
            || (self.settings.is_read_only(&source, &context) && !read_only);
        if full && lowered && !allowed {
            return self.ask_unguard(context, protected, read_only, Some(Box::new(dialog)));
        }
        let mut changed = self.settings.set_cluster_names(&source, &context, &name, &short);
        if full && favourite != self.settings.is_favourite(&source, &context) {
            self.settings.toggle_favourite(&source, &context);
            changed = true;
        }
        // Where Prometheus is changed, or its login: an open tab
        // looks again, and reads what it shows again.
        let moved = full && self.settings.set_prometheus(&source, &context, &prometheus);
        let logged = full && self.logins.set_prometheus(&source, &context, login.login());
        // A diff that Argo CD refused is read again with the new login.
        let argo_logged = full && self.logins.set_argocd(&source, &context, argo.login());
        changed |= moved;
        changed |= full && self.settings.set_guard(&source, &context, protected, read_only);
        let mut looked = Task::none();
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.context == context).filter(|_| full) {
            let id = tab.id;
            tab.browser.usage_again();
            // Saved as it was, the charts on screen still ask
            // again: one that was refused draws, or says so again.
            looked = if moved || logged { self.find_prometheus(id) } else { self.ask_usage_again(id) };
            let refused = tab_argo_refused(self.tabs.iter().find(|tab| tab.id == id));
            if argo_logged && refused {
                looked = Task::batch([looked, Task::done(Message::Argo(id, crate::argo::Event::Compare))]);
            }
        }
        if full {
            let said = format!("Saved settings for {}", self.cluster_label(&context));
            self.shell.toasts.push(plancia_ui::toast::Kind::Success, said, self.now);
        }
        let saved = if changed { self.save_shell_settings() } else { Task::none() };
        let kept = if logged || argo_logged { self.save_logins() } else { Task::none() };
        Task::batch([saved, kept, looked])
    }

    /// Take the clusters the settings hide out of the catalog.
    pub(crate) fn drop_hidden(&mut self) {
        let settings = &self.settings;
        self.catalog.retain(|entry| !settings.is_hidden(&entry.source, &entry.context));
    }

    /// Disconnect and close the tabs of these contexts.
    fn close_clusters(&mut self, contexts: &[String]) {
        let ids: Vec<_> = self.tabs.iter().filter(|tab| contexts.contains(&tab.context)).map(|tab| tab.id).collect();
        for id in ids {
            let _ = self.update(Message::CloseTab(id));
        }
    }

    /// The open dialog of a cluster.
    pub(crate) fn cluster_dialog(&self) -> Option<Element<'_, Message>> {
        match self.shell.cluster_dialog.as_ref()? {
            ClusterDialog::Edit {
                context,
                name,
                short,
                favourite,
                full,
                prometheus,
                login,
                argo,
                protected,
                read_only,
            } => {
                let ticks = Ticks { favourite: *favourite, protected: *protected, read_only: *read_only };
                Some(self.cluster_edit_dialog(context, name, short, *full, (prometheus, login, argo), ticks))
            }
            ClusterDialog::Remove { context } => self.cluster_remove_dialog(context),
            ClusterDialog::RemoveEntry { context, plan, typed } => {
                Some(self.cluster_remove_entry_dialog(context, plan, typed))
            }
            ClusterDialog::Unguard { context, protected, read_only, typed, .. } => {
                Some(self.cluster_unguard_dialog(context, *protected, *read_only, typed))
            }
        }
    }

    fn cluster_unguard_dialog<'a>(
        &'a self,
        context: &'a str,
        protected: bool,
        read_only: bool,
        typed: &'a str,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let close = msg(ClusterMsg::Close);
        let label = self.cluster_label(context);
        let source = self.catalog.get(context).map(|entry| entry.source.clone()).unwrap_or_default();
        let stops = self.settings.is_protected(&source, context) && !protected;
        let allows = self.settings.is_read_only(&source, context) && !read_only;
        let (title, sentence, action) = unguard_words(&label, stops, allows);
        let mut body = column![text(sentence).size(UI).color(t.color(T::Text))].spacing(SPACE_4);
        // While the cluster is protected, the answer wants its name.
        let named = match self.unguard_name() {
            Some(_) => {
                let wanted = plancia_ui::confirm::Typed {
                    // The label is the name wanted: the dialog shows it.
                    name: self.label_of(context),
                    typed,
                    on_input: Box::new(|typed| msg(ClusterMsg::Typed(typed))),
                };
                let ready = wanted.is_ready();
                body = body.push(plancia_ui::confirm::typed_name(t, wanted, msg(ClusterMsg::Unguard)));
                ready
            }
            None => true,
        };
        body = body.push(
            row![
                Space::new().width(Length::Fill),
                chrome::dialog_button(t, "Cancel", Btn::Secondary, self.dialog_ring(0), Some(close.clone())),
                chrome::dialog_button(
                    t,
                    action,
                    Btn::Primary,
                    self.dialog_ring(1),
                    named.then(|| msg(ClusterMsg::Unguard))
                ),
            ]
            .spacing(SPACE_2),
        );
        chrome::modal(t, chrome::dialog(t, title, 480.0, body, close.clone()), close)
    }

    /// [`App::cluster_label`] without a copy: the name given in the app,
    /// or the context name.
    fn label_of<'a>(&'a self, context: &'a str) -> &'a str {
        self.catalog
            .get(context)
            .and_then(|entry| self.settings.cluster_name(&entry.source, context))
            .unwrap_or(context)
    }

    fn cluster_edit_dialog<'a>(
        &'a self,
        context: &'a str,
        name: &'a str,
        short: &'a str,
        full: bool,
        (prometheus, login, argo): (&'a str, &'a LoginDraft, &'a LoginDraft),
        Ticks { favourite, protected, read_only }: Ticks,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let close = msg(ClusterMsg::Close);
        let field = |id: &'static str, placeholder: &str, value: &str, on_input: fn(String) -> ClusterMsg| {
            text_input(placeholder, value)
                .id(id)
                .size(UI)
                .padding(Padding::from([5.0, SPACE_2]))
                .style(style::text_field(t))
                .on_input(move |value| msg(on_input(value)))
                .on_submit(msg(ClusterMsg::Save))
        };
        let initials = chrome::initials(if name.trim().is_empty() { context } else { name });
        let mut fields: Vec<Element<'a, Message>> = vec![
            form::Field::new("Name", field(NAME_ID, context, name, ClusterMsg::Name).width(Length::Fill)).view(t),
            form::Field::new("Short name", field(SHORT_ID, &initials, short, ClusterMsg::Short).width(64))
                .help(t, "Up to two letters, shown on the tile.")
                .view(t),
        ];
        if full {
            // A field without a label above it: the word is the checkbox's.
            let toggle = msg(ClusterMsg::Favourite(!favourite));
            fields.push(form::Field::bare(widget::checkbox(t, "Favourite", favourite, Some(toggle))).view(t));
        }
        let mut sections = vec![form::fields(fields)];
        // Prometheus: where it is and how it is logged in to, a section
        // like the ones after it.
        if full {
            let found = match self.tabs.iter().find(|tab| tab.context == context).map(|tab| &tab.prometheus) {
                Some(crate::app::Prometheus::Found(source)) => format!("In use: {}.", source.label()),
                Some(crate::app::Prometheus::Missing) => {
                    "None was found among the Services of the cluster.".to_string()
                }
                Some(crate::app::Prometheus::Failed(error)) => widget::sentence(format!("{error}.")),
                _ => String::new(),
            };
            let said = "Leave empty to look for it in the cluster. Or give an address, a Service as \
                        namespace/name:port, or off.";
            let mut where_it_is = form::Field::new(
                "Where it is",
                field(PROMETHEUS_ID, "looked for in the cluster", prometheus, ClusterMsg::Prometheus)
                    .width(Length::Fill),
            )
            .help(t, said);
            if !found.is_empty() {
                where_it_is = where_it_is.note(text(found).size(UI).color(t.color(T::Text)));
            }
            // The login, for a Prometheus that wants one.
            let ids = LoginIds { username: USERNAME_ID, password: PASSWORD_ID, token: TOKEN_ID };
            let mut held = vec![where_it_is.view(t)];
            held.extend(self.login_fields(login, ids, prometheus_edit, login_note(prometheus)));
            sections.push(form::section(t, "Prometheus", held));
        }
        // The login of Argo CD, in a cluster that has it (or had it when
        // the login was kept).
        let has_argo = self.tabs.iter().any(|tab| {
            tab.context == context
                && matches!(&tab.browser.api, crate::browser::Api::Loaded(catalog)
                    if catalog.find(plancia_argocd::GROUP, "Application").is_some())
        });
        if full && (has_argo || argo.kind != LoginKind::None) {
            let ids = LoginIds { username: ARGO_USERNAME_ID, password: ARGO_PASSWORD_ID, token: ARGO_TOKEN_ID };
            sections.push(form::section(t, "Argo CD", self.login_fields(argo, ids, ClusterMsg::Argo, ARGO_LOGIN_HELP)));
        }
        if full {
            let protect = msg(ClusterMsg::Protected(!protected));
            let lock = msg(ClusterMsg::ReadOnly(!read_only));
            sections.push(form::section(
                t,
                "Protection",
                [
                    form::Field::bare(widget::checkbox(t, PROTECTED_LABEL, protected, Some(protect)))
                        .help(t, PROTECTED_HELP)
                        .view(t),
                    form::Field::bare(widget::checkbox(t, READ_ONLY_LABEL, read_only, Some(lock)))
                        .help(t, READ_ONLY_HELP)
                        .view(t),
                ],
            ));
        }
        if full && let Some(entry) = self.catalog.get(context) {
            let facts = [
                Field::mono("Context", context),
                Field::mono("Server", entry.server.clone().unwrap_or_else(|| "not set".to_string())),
                Field::mono("Kubeconfig", display_path(&entry.source)),
            ];
            sections.push(widget::key_value(t, facts));
        }
        sections.push(widget::muted(t, "These are kept in Plancia's settings. The kubeconfig file is not changed."));
        sections.push(form::actions([
            chrome::dialog_button(t, "Cancel", Btn::Secondary, self.dialog_ring(0), Some(close.clone())),
            chrome::dialog_button(t, "Save", Btn::Primary, self.dialog_ring(1), Some(msg(ClusterMsg::Save))),
        ]));
        let title = if full { format!("Settings of {}", self.cluster_label(context)) } else { "Rename cluster".into() };
        chrome::modal(t, chrome::dialog(t, title, 480.0, form::body(sections), close.clone()), close)
    }

    /// The fields of a login: how it is given, and what that way wants
    /// typed. `said` stands under the last of them, before where the
    /// login is kept.
    fn login_fields<'a>(
        &'a self,
        login: &'a LoginDraft,
        ids: LoginIds,
        edit: fn(LoginEdit) -> ClusterMsg,
        said: &'static str,
    ) -> Vec<Element<'a, Message>> {
        let t = self.theme();
        let field = move |id: &'static str, value: &str, on_input: fn(String) -> LoginEdit| {
            text_input("", value)
                .id(id)
                .size(UI)
                .padding(Padding::from([5.0, SPACE_2]))
                .style(style::text_field(t))
                .on_input(move |value| msg(edit(on_input(value))))
                .on_submit(msg(ClusterMsg::Save))
        };
        let kind = |label: &'static str, kind: LoginKind| (label, login.kind == kind, msg(edit(LoginEdit::Kind(kind))));
        let kinds = detail::segmented(
            t,
            [kind("None", LoginKind::None), kind("Password", LoginKind::Basic), kind("Token", LoginKind::Bearer)],
        );
        let mut fields = vec![form::Field::new("Login", row![kinds]).view(t)];
        // The eye at the right of a secret: shows it as typed until
        // it is pressed again. Its tooltip names the field, never
        // what is in it.
        let eye = |what: &str| {
            let (glyph, tip) = match login.revealed {
                false => (plancia_ui::Icon::Eye, format!("Show the {what}")),
                true => (plancia_ui::Icon::EyeOff, format!("Hide the {what}")),
            };
            widget::icon_button(t, glyph, tip, Some(msg(edit(LoginEdit::Reveal(!login.revealed)))))
        };
        // What the last field of a login says under itself.
        let noted = |secret: form::Field<'a, Message>| {
            secret
                .help(t, said)
                .help(
                    t,
                    match &self.logins_place {
                        plancia_core::vault::Place::File(_) => {
                            "The login is kept in logins.toml beside Plancia's settings, as typed, in a file \
                             only you can read: the system keyring is not used (Settings says why)."
                        }
                        _ => "The login is kept in the system keyring.",
                    },
                )
                .view(t)
        };
        match login.kind {
            LoginKind::None => {}
            LoginKind::Basic => {
                let password = |value: String| LoginEdit::Password(Secret::new(value));
                fields.push(
                    form::Field::new(
                        "User name",
                        field(ids.username, &login.username, LoginEdit::Username).width(Length::Fill),
                    )
                    .view(t),
                );
                fields.push(noted(form::Field::new(
                    "Password",
                    row![
                        field(ids.password, login.password.expose(), password)
                            .secure(!login.revealed)
                            .width(Length::Fill),
                        eye("password"),
                    ]
                    .spacing(SPACE_1)
                    .align_y(Alignment::Center),
                )));
            }
            LoginKind::Bearer => {
                let token = |value: String| LoginEdit::Token(Secret::new(value));
                fields.push(noted(form::Field::new(
                    "Token",
                    row![
                        field(ids.token, login.token.expose(), token).secure(!login.revealed).width(Length::Fill),
                        eye("token"),
                    ]
                    .spacing(SPACE_1)
                    .align_y(Alignment::Center),
                )));
            }
        }
        fields
    }

    fn cluster_remove_dialog<'a>(&'a self, context: &'a str) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let close = msg(ClusterMsg::Close);
        let label = self.cluster_label(context);
        let (title, explain, listed, action, kind) = match self.removal(context)? {
            Removal::File { path, contexts } => (
                format!("Remove {label}?"),
                format!(
                    "{label} comes from {}, a kubeconfig file added in Plancia. Removing it takes that file \
                     out of Plancia, and with it every cluster the file defines:",
                    display_path(&path)
                ),
                contexts,
                "Remove",
                Btn::Danger,
            ),
            Removal::Hide { path } => (
                format!("Hide {label}?"),
                format!(
                    "{label} comes from {}, which Plancia always reads, so it cannot be removed: it is hidden \
                     from the cluster bar and the list of clusters instead. Settings can show it again.",
                    display_path(&path)
                ),
                Vec::new(),
                "Hide",
                Btn::Primary,
            ),
        };
        let mut body = column![text(explain).size(UI).color(t.color(T::Text))].spacing(SPACE_3);
        if !listed.is_empty() {
            let names = listed.into_iter().map(|context| {
                let label = self.cluster_label(&context);
                let shown = if label == context { context } else { format!("{label} ({context})") };
                text(shown).size(MONO).font(font::MONO).color(t.color(T::Text)).into()
            });
            body = body.push(column(names).spacing(SPACE_1).padding(Padding::from([0.0, SPACE_3])));
        }
        body = body.push(widget::muted(t, "The kubeconfig file itself is not changed or deleted."));
        body = body.push(
            row![
                Space::new().width(Length::Fill),
                chrome::dialog_button(t, "Cancel", Btn::Secondary, self.dialog_ring(0), Some(close.clone())),
                chrome::dialog_button(t, action, kind, self.dialog_ring(1), Some(msg(ClusterMsg::Remove))),
            ]
            .spacing(SPACE_2),
        );
        Some(chrome::modal(t, chrome::dialog(t, title, 520.0, body.spacing(SPACE_4), close.clone()), close))
    }

    /// The question before a cluster is taken out of its kubeconfig
    /// file: the file, what goes, what stays and why.
    fn cluster_remove_entry_dialog<'a>(
        &'a self,
        context: &'a str,
        plan: &'a Plan,
        typed: &'a str,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let close = msg(ClusterMsg::Close);
        let label = self.cluster_label(context);
        let named = |name: &str| if label == name { name.to_string() } else { format!("{label} ({name})") };
        let mut goes = vec![format!("context {}", named(context))];
        let mut stays = Vec::new();
        for (what, entry) in [("cluster", &plan.cluster), ("user", &plan.user)] {
            match entry {
                Some(Entry { name, fate: Fate::Removed }) => goes.push(format!("{what} {name}")),
                Some(Entry { name, fate: Fate::UsedBy(others) }) => {
                    stays.push(format!("{what} {name}, still used by {}", others.join(", ")));
                }
                Some(Entry { name, fate: Fate::Elsewhere }) => stays.push(format!("{what} {name}, not in this file")),
                None => {}
            }
        }
        let list = |title: String, lines: Vec<String>| {
            let lines =
                lines.into_iter().map(|line| text(line).size(MONO).font(font::MONO).color(t.color(T::Text)).into());
            column![
                text(title).size(UI).color(t.color(T::Text)),
                column(lines).spacing(SPACE_1).padding(Padding::from([0.0, SPACE_3])),
            ]
            .spacing(SPACE_2)
        };
        let mut body = column![
            text(REMOVE_ENTRY_LOSS).size(UI).color(t.color(T::Text)),
            list(format!("Removed from {}:", display_path(&plan.path)), goes),
        ]
        .spacing(SPACE_3);
        if !stays.is_empty() {
            body = body.push(list("Left where it is:".to_string(), stays));
        }
        if plan.current {
            body = body.push(widget::muted(
                t,
                "It is the file's current context: that is emptied, so kubectl has none until one is chosen.",
            ));
        }
        if self.tabs.iter().any(|tab| tab.context == context) {
            body = body.push(widget::muted(t, "The cluster is disconnected and its tab is closed."));
        }
        if plan.rewritten {
            body = body.push(widget::banner(t, style::Banner::Warning, REMOVE_ENTRY_REWRITTEN, None));
        }
        // A protected cluster wants its name.
        let ready = match self.remove_entry_name() {
            Some(_) => {
                let wanted = plancia_ui::confirm::Typed {
                    name: self.label_of(context),
                    typed,
                    on_input: Box::new(|typed| msg(ClusterMsg::Typed(typed))),
                };
                let ready = wanted.is_ready();
                body = body.push(plancia_ui::confirm::typed_name(t, wanted, msg(ClusterMsg::RemoveEntry)));
                ready
            }
            None => true,
        };
        body = body.push(
            row![
                Space::new().width(Length::Fill),
                chrome::dialog_button(t, "Cancel", Btn::Secondary, self.dialog_ring(0), Some(close.clone())),
                chrome::dialog_button(
                    t,
                    REMOVE_ENTRY_ACTION,
                    Btn::Danger,
                    self.dialog_ring(1),
                    ready.then(|| msg(ClusterMsg::RemoveEntry))
                ),
            ]
            .spacing(SPACE_2),
        );
        let title = format!("Remove {label} from its kubeconfig?");
        chrome::modal(t, chrome::dialog(t, title, 560.0, body.spacing(SPACE_4), close.clone()), close)
    }

    /// The hidden clusters, for Settings: each with a way back.
    pub(crate) fn hidden_clusters(&self) -> Option<Element<'_, Message>> {
        if self.settings.hidden.is_empty() {
            return None;
        }
        let t = self.theme();
        let rows = self.settings.hidden.iter().map(|hidden| {
            let name = self.settings.cluster_name(&hidden.kubeconfig, &hidden.context).unwrap_or(&hidden.context);
            row![
                column![
                    text(name.to_string()).size(UI).color(t.color(T::Text)),
                    text(display_path(&hidden.kubeconfig)).size(MONO).font(font::MONO).color(t.color(T::TextSecondary)),
                ]
                .width(Length::Fill),
                widget::text_button(t, "Show", Btn::Ghost, Some(msg(ClusterMsg::Show(hidden.clone())))),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .into()
        });
        Some(column(rows).spacing(SPACE_2).into())
    }
}

/// The question before a cluster stops being protected (`stops`), is
/// allowed to change again (`allows`), or both: its title, what it
/// means in a sentence or two, and the word on its button.
pub(crate) fn unguard_words(label: &str, stops: bool, allows: bool) -> (String, &'static str, &'static str) {
    const STOPS: &str = "Deleting, draining, rolling back, uninstalling, a sync that prunes and applying edited YAML \
                         will no longer ask for this cluster's name, and its tile and the title bar lose their mark.";
    const ALLOWS: &str = "Plancia will again edit, delete, scale, restart and run in this cluster whatever it is \
                          asked to.";
    const BOTH: &str = "Plancia will again change this cluster whenever it is asked to, and nothing will ask for \
                        the cluster's name first. Its tile and the title bar lose their marks.";
    match (stops, allows) {
        (true, true) => {
            (format!("Stop protecting {label} and allow changes?"), BOTH, "Stop protecting and allow changes")
        }
        (true, false) => (format!("Stop protecting {label}?"), STOPS, "Stop protecting"),
        _ => (format!("Allow changes to {label}?"), ALLOWS, "Allow changes"),
    }
}

/// Whether the diff on screen in a tab's Argo CD section was refused for
/// want of a login, or for the one it was given.
fn tab_argo_refused(tab: Option<&crate::app::ClusterTab>) -> bool {
    use plancia_argocd::server::Problem;
    let compared = tab.and_then(|tab| tab.argo.as_ref()).and_then(|argo| argo.compared());
    compared.is_some_and(|compared| matches!(compared.problem, Some(Problem::LoginWanted | Problem::LoginRefused)))
}

/// What the dialog says about a login, by where Prometheus is as typed:
/// a login goes only to an address.
pub(crate) fn login_note(prometheus: &str) -> &'static str {
    match Source::parse(prometheus) {
        Some(Source::Url(url)) if url.starts_with("http://") => {
            "The Prometheus login is sent with every question to this address. The address is not https, so the login \
             travels unprotected."
        }
        Some(Source::Url(_)) => "The Prometheus login is sent with every question to this address.",
        _ => {
            "Not sent now. The Prometheus login goes only to a Prometheus at an address (https://...): one inside the cluster \
             is asked through the API server, which reads the login header for itself and does not pass it on."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_login_kept_is_that_of_the_kind_chosen() {
        let mut draft = LoginDraft {
            kind: LoginKind::Basic,
            username: " ada ".into(),
            password: Secret::new("pw-9f3"),
            token: Secret::new("tk-77x"),
            revealed: false,
        };
        let basic = Login::Basic { username: "ada".into(), password: Secret::new("pw-9f3") };
        assert_eq!(draft.clone().login(), basic);
        assert_eq!(LoginDraft::of(basic).username, "ada");
        draft.kind = LoginKind::Bearer;
        assert_eq!(draft.clone().login(), Login::Bearer { token: Secret::new("tk-77x") });
        draft.kind = LoginKind::None;
        assert_eq!(draft.clone().login(), Login::None);
        // Chosen but left empty: no login.
        assert_eq!(LoginDraft { kind: LoginKind::Basic, ..LoginDraft::default() }.login(), Login::None);
        // What is typed never shows in what is printed of the dialog or its messages.
        let printed = format!("{draft:?} {:?}", ClusterMsg::Password(Secret::new("hunter2")));
        assert!(!printed.contains("9f3") && !printed.contains("77x") && !printed.contains("hunter2"), "{printed}");
    }

    #[test]
    fn the_dialog_says_where_a_login_goes() {
        assert!(login_note("https://prometheus.example").starts_with("The Prometheus login is sent"));
        assert!(login_note("http://prometheus.example").contains("unprotected"));
        assert!(login_note("").starts_with("Not sent now"));
        assert!(login_note("monitoring/prometheus:9090").starts_with("Not sent now"));
        assert!(login_note("off").starts_with("Not sent now"));
    }
}
