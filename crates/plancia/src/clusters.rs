//! Clusters in the app's own terms: the name and short name a cluster is
//! given here, its place in the cluster bar, and removing it from view.
//! All of it lives in the settings file, keyed by the kubeconfig file and
//! the context. Nothing here edits or deletes a kubeconfig file.

use std::path::PathBuf;

use iced::widget::{Space, column, operation, row, text, text_input};
use iced::{Alignment, Element, Length, Padding, Task};
use plancia_core::{Favourite, display_path};
use plancia_ui::chrome;
use plancia_ui::space::*;
use plancia_ui::style::{self, Btn};
use plancia_ui::typography::*;
use plancia_ui::widget::{self, Field};
use plancia_ui::{ColorToken as T, detail, font};

use crate::app::{App, Message};
use crate::shell::Msg;

/// The widget ids of the fields of the cluster dialog.
pub const NAME_ID: &str = "cluster-name";
pub const SHORT_ID: &str = "cluster-short";
pub const PROMETHEUS_ID: &str = "cluster-prometheus";

/// The dialog of a cluster that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClusterDialog {
    /// Rename, or the cluster's settings when `full`: the same fields,
    /// with the favourite flag and the facts about the cluster.
    /// `prometheus` is where the cluster's Prometheus is, as typed.
    Edit { context: String, name: String, short: String, favourite: bool, full: bool, prometheus: String },
    /// Asking before the cluster leaves the bar and the catalog.
    Remove { context: String },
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
    /// Where the cluster's Prometheus is, as typed.
    Prometheus(String),
    Save,
    /// Ask before removing a context.
    AskRemove(String),
    /// The removal was confirmed.
    Remove,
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
            ClusterMsg::Favourite(value) => {
                if let Some(ClusterDialog::Edit { favourite, .. }) = &mut self.shell.cluster_dialog {
                    *favourite = value;
                }
                Task::none()
            }
            ClusterMsg::Save => {
                let Some(ClusterDialog::Edit { context, name, short, favourite, full, prometheus }) =
                    self.shell.cluster_dialog.take()
                else {
                    return Task::none();
                };
                let Some(source) = self.catalog.get(&context).map(|entry| entry.source.clone()) else {
                    return Task::none();
                };
                let mut changed = self.settings.set_cluster_names(&source, &context, &name, &short);
                if full && favourite != self.settings.is_favourite(&source, &context) {
                    self.settings.toggle_favourite(&source, &context);
                    changed = true;
                }
                // Where Prometheus is changed: an open tab looks again.
                let mut looked = Task::none();
                if full && self.settings.set_prometheus(&source, &context, &prometheus) {
                    changed = true;
                    if let Some(id) = self.tabs.iter().find(|tab| tab.context == context).map(|tab| tab.id) {
                        looked = self.find_prometheus(id);
                    }
                }
                let saved = if changed { self.save_shell_settings() } else { Task::none() };
                Task::batch([saved, looked])
            }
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
                self.shell.cluster_dialog = None;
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
            ClusterDialog::Edit { context, name, short, favourite, full, prometheus } => {
                Some(self.cluster_edit_dialog(context, name, short, *favourite, *full, prometheus))
            }
            ClusterDialog::Remove { context } => self.cluster_remove_dialog(context),
        }
    }

    fn cluster_edit_dialog<'a>(
        &'a self,
        context: &'a str,
        name: &'a str,
        short: &'a str,
        favourite: bool,
        full: bool,
        prometheus: &'a str,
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
        let labelled = |label: &'static str, control: Element<'a, Message>| {
            row![text(label).size(UI).color(t.color(T::TextSecondary)).width(96), control]
                .spacing(SPACE_3)
                .align_y(Alignment::Center)
        };
        let mut body = column![
            labelled("Name", field(NAME_ID, context, name, ClusterMsg::Name).width(Length::Fill).into()),
            labelled(
                "Short name",
                row![
                    field(SHORT_ID, &initials, short, ClusterMsg::Short).width(64),
                    widget::muted(t, "Up to two letters, shown on the tile."),
                ]
                .spacing(SPACE_3)
                .align_y(Alignment::Center)
                .into()
            ),
        ]
        .spacing(SPACE_3);
        if full {
            let choice = detail::segmented(
                t,
                [
                    ("Yes", favourite, msg(ClusterMsg::Favourite(true))),
                    ("No", !favourite, msg(ClusterMsg::Favourite(false))),
                ],
            );
            body = body.push(labelled("Favourite", choice));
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
            let mut block = column![
                labelled(
                    "Prometheus",
                    field(PROMETHEUS_ID, "looked for in the cluster", prometheus, ClusterMsg::Prometheus)
                        .width(Length::Fill)
                        .into()
                ),
                widget::muted(t, said),
            ]
            .spacing(SPACE_1);
            if !found.is_empty() {
                block = block.push(text(found).size(UI).color(t.color(T::Text)));
            }
            body = body.push(block);
            if let Some(entry) = self.catalog.get(context) {
                let facts = [
                    Field::mono("Context", context),
                    Field::mono("Server", entry.server.clone().unwrap_or_else(|| "not set".to_string())),
                    Field::mono("Kubeconfig", display_path(&entry.source)),
                ];
                body = body.push(widget::key_value(t, facts));
            }
        }
        body = body.push(widget::muted(t, "These are kept in Plancia's settings. The kubeconfig file is not changed."));
        body = body.push(
            row![
                Space::new().width(Length::Fill),
                chrome::dialog_button(t, "Cancel", Btn::Secondary, self.dialog_ring(0), Some(close.clone())),
                chrome::dialog_button(t, "Save", Btn::Primary, self.dialog_ring(1), Some(msg(ClusterMsg::Save))),
            ]
            .spacing(SPACE_2),
        );
        let title = if full { format!("Settings of {}", self.cluster_label(context)) } else { "Rename cluster".into() };
        chrome::modal(t, chrome::dialog(t, title, 480.0, body.spacing(SPACE_4), close.clone()), close)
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
