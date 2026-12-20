//! The Argo CD section of a cluster tab: the Applications, the one that
//! is selected, and what the user asks Argo CD to do with it.
//!
//! Applications are custom resources, watched through the store like any
//! kind; what they say is read by `plancia-argocd`. Asking for a sync, a
//! refresh, the end of an operation or a rollback is a patch of the
//! Application, which Argo CD's controller acts on.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use plancia_argocd::{Application, Resource, SyncOptions};
use plancia_core::{
    ApiCatalog, DynamicObject, ObjKey, Query, ResourceKind, ResourceStore, Update, WatchHandle, WatchStatus,
};
use plancia_ui::confirm::Confirm;
use plancia_ui::toast::{self, Toasts};
use serde_json::Value;

/// What the Applications are grouped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grouping {
    Project,
    /// The ApplicationSet that generated them.
    Set,
    None,
}

/// A line of the list: a group with its Applications under it, or an
/// Application, by its index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Group { name: String, count: usize, open: bool },
    App(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Summary,
    Resources,
    History,
}

/// The selected Application, as the side panel shows it.
#[derive(Debug)]
pub struct Detail {
    pub key: ObjKey,
    pub tab: Tab,
    /// The resources ticked for a sync of only some: `(group, kind,
    /// namespace, name)`.
    pub picked: BTreeSet<(String, String, Option<String>, String)>,
}

/// A question before Argo CD is asked for something.
#[derive(Debug)]
pub enum Ask {
    /// Sync: with pruning, as a dry run, all resources or the ticked ones.
    Sync {
        prune: bool,
        dry_run: bool,
        only_picked: bool,
    },
    Confirm {
        ask: Box<Confirm>,
        patch: Value,
        label: String,
    },
}

#[derive(Debug, Clone)]
pub enum Event {
    Filter(String),
    Group(Grouping),
    /// Open or close the group at this line.
    Toggle(usize),
    /// The line at this position was pressed.
    Select(usize),
    Close,
    Show(Tab),
    /// Tick or untick a resource of the Application.
    Pick(usize),
    Sync,
    SyncPrune(bool),
    SyncDryRun(bool),
    SyncOnlyPicked(bool),
    Refresh {
        hard: bool,
    },
    Terminate,
    Rollback(i64),
    Cancel,
    Confirm,
    /// The patch was sent, or could not be.
    Done(String, Result<(), String>),
    DismissToast(u64),
    HoverToast(u64, bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    /// Patch the Application: what for (in the words of an error), and
    /// what to say when it is done.
    Patch {
        key: ObjKey,
        patch: Value,
        action: String,
        label: String,
    },
}

#[derive(Debug)]
pub struct Argo {
    /// The kind of Applications in this cluster; `None` where Argo CD is
    /// not installed.
    pub kind: Option<ResourceKind>,
    query: Option<Query>,
    pub status: WatchStatus,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    apps: Vec<Application>,
    lines: Vec<Line>,
    pub grouping: Grouping,
    closed: BTreeSet<String>,
    pub filter: String,
    pub detail: Option<Detail>,
    pub ask: Option<Ask>,
    pub toasts: Toasts,
    pub table_offset: f32,
    _handle: Option<WatchHandle>,
}

impl Argo {
    /// Start watching the Applications of the cluster, if it has any.
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog) -> Self {
        let kind = catalog.find(plancia_argocd::GROUP, "Application").cloned();
        let query = kind.as_ref().map(|kind| Query::new(kind.clone(), None, false));
        let handle = query.as_ref().map(|query| store.subscribe(query.clone()));
        let (objects, status) =
            query.as_ref().and_then(|query| store.snapshot(query)).unwrap_or((Vec::new(), WatchStatus::Loading));
        let mut argo = Self {
            kind,
            query,
            status,
            objects: objects.into_iter().map(|object| (ObjKey::of(&object), object)).collect(),
            apps: Vec::new(),
            lines: Vec::new(),
            grouping: Grouping::Project,
            closed: BTreeSet::new(),
            filter: String::new(),
            detail: None,
            ask: None,
            toasts: Toasts::default(),
            table_offset: 0.0,
            _handle: handle,
        };
        argo.rebuild();
        argo
    }

    /// Merge a batch from the store.
    pub fn apply(&mut self, updates: &[Update]) {
        let mut changed = false;
        for update in updates.iter().filter(|update| Some(&update.query) == self.query.as_ref()) {
            for object in &update.applied {
                self.objects.insert(ObjKey::of(object), object.clone());
            }
            for key in &update.deleted {
                self.objects.remove(key);
            }
            if let Some(status) = &update.status {
                self.status = status.clone();
            }
            changed = true;
        }
        if changed {
            self.rebuild();
        }
    }

    /// Read the Applications again and lay the lines out.
    fn rebuild(&mut self) {
        let mut apps: Vec<Application> =
            self.objects.values().map(|object| plancia_argocd::application(object)).collect();
        apps.sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
        self.apps = apps;
        let filter = self.filter.trim().to_lowercase();
        let shown = (0..self.apps.len()).filter(|&at| {
            let app = &self.apps[at];
            filter.is_empty()
                || [&app.name, &app.project, &app.sync, &app.health, &app.destination_namespace]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&filter))
        });
        self.lines = match self.grouping {
            Grouping::None => shown.map(Line::App).collect(),
            grouping => {
                let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
                for at in shown {
                    let app = &self.apps[at];
                    let name = match grouping {
                        Grouping::Set => app.set.clone().unwrap_or_else(|| NO_SET.to_string()),
                        _ => app.project.clone(),
                    };
                    groups.entry(name).or_default().push(at);
                }
                let mut lines = Vec::new();
                for (name, members) in groups {
                    let open = !self.closed.contains(&name);
                    lines.push(Line::Group { name, count: members.len(), open });
                    if open {
                        lines.extend(members.into_iter().map(Line::App));
                    }
                }
                lines
            }
        };
        // The panel goes with its Application.
        if self.detail.as_ref().is_some_and(|detail| !self.objects.contains_key(&detail.key)) {
            self.detail = None;
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// All the Applications of the cluster.
    pub fn total(&self) -> usize {
        self.apps.len()
    }

    pub fn line(&self, position: usize) -> Option<&Line> {
        self.lines.get(position)
    }

    pub fn app(&self, index: usize) -> Option<&Application> {
        self.apps.get(index)
    }

    /// The Application in the side panel.
    pub fn selected(&self) -> Option<&Application> {
        let key = &self.detail.as_ref()?.key;
        self.apps.iter().find(|app| Some(&app.namespace) == key.namespace.as_ref() && app.name == key.name)
    }

    /// Whether the line at a position is the Application in the panel.
    pub fn is_selected(&self, position: usize) -> bool {
        match (self.lines.get(position), self.selected()) {
            (Some(Line::App(at)), Some(selected)) => std::ptr::eq(&self.apps[*at], selected),
            _ => false,
        }
    }

    /// The resources of the selected Application that are ticked.
    pub fn picked(&self) -> Vec<Resource> {
        let (Some(detail), Some(app)) = (&self.detail, self.selected()) else { return Vec::new() };
        app.resources.iter().filter(|resource| detail.picked.contains(&pick_key(resource))).cloned().collect()
    }

    fn patch(&self, patch: Value, verb: &str, label: &str) -> Effect {
        match &self.detail {
            Some(detail) => Effect::Patch {
                key: detail.key.clone(),
                patch,
                action: format!("{verb} Application {}", detail.key.name),
                label: label.to_string(),
            },
            None => Effect::None,
        }
    }

    /// Something the user did. `cluster` names the cluster, for questions.
    pub fn update(&mut self, event: Event, cluster: &str, now: i64) -> Effect {
        match event {
            Event::Filter(filter) => {
                self.filter = filter;
                self.rebuild();
            }
            Event::Group(grouping) => {
                self.grouping = grouping;
                self.rebuild();
            }
            Event::Toggle(position) => {
                if let Some(Line::Group { name, .. }) = self.lines.get(position).cloned() {
                    if !self.closed.remove(&name) {
                        self.closed.insert(name);
                    }
                    self.rebuild();
                }
            }
            Event::Select(position) => match self.lines.get(position).cloned() {
                Some(Line::Group { .. }) => return self.update(Event::Toggle(position), cluster, now),
                Some(Line::App(at)) => {
                    // A press on the open Application closes its panel.
                    if self.is_selected(position) {
                        self.detail = None;
                        return Effect::None;
                    }
                    let app = &self.apps[at];
                    let tab = self.detail.as_ref().map_or(Tab::Summary, |detail| detail.tab);
                    self.detail = Some(Detail {
                        key: ObjKey::new(Some(&app.namespace), &app.name),
                        tab,
                        picked: BTreeSet::new(),
                    });
                }
                None => {}
            },
            Event::Close => self.detail = None,
            Event::Show(tab) => {
                if let Some(detail) = &mut self.detail {
                    detail.tab = tab;
                }
            }
            Event::Pick(index) => {
                let key = self.selected().and_then(|app| app.resources.get(index)).map(pick_key);
                if let (Some(detail), Some(key)) = (&mut self.detail, key)
                    && !detail.picked.remove(&key)
                {
                    detail.picked.insert(key);
                }
            }
            Event::Sync => {
                if self.selected().is_some() {
                    let only_picked = !self.picked().is_empty();
                    self.ask = Some(Ask::Sync { prune: false, dry_run: false, only_picked });
                }
            }
            Event::SyncPrune(on) => {
                if let Some(Ask::Sync { prune, .. }) = &mut self.ask {
                    *prune = on;
                }
            }
            Event::SyncDryRun(on) => {
                if let Some(Ask::Sync { dry_run, .. }) = &mut self.ask {
                    *dry_run = on;
                }
            }
            Event::SyncOnlyPicked(on) => {
                if let Some(Ask::Sync { only_picked, .. }) = &mut self.ask {
                    *only_picked = on;
                }
            }
            Event::Refresh { hard } => {
                let label = if hard { "Asked for a hard refresh" } else { "Asked for a refresh" };
                return self.patch(plancia_argocd::refresh_patch(hard), "refresh", label);
            }
            Event::Terminate => {
                let Some(app) = self.selected() else { return Effect::None };
                let ask = Confirm {
                    title: format!("Stop the operation of {}?", app.name),
                    namespace: Some(app.namespace.clone()),
                    cluster: cluster.to_string(),
                    sentence: "Argo CD stops the sync that is running. What it already applied stays.".to_string(),
                    objects: vec![app.name.clone()],
                    action: "Stop the operation".to_string(),
                    destructive: true,
                };
                self.ask = Some(Ask::Confirm {
                    ask: Box::new(ask),
                    patch: plancia_argocd::terminate_patch(),
                    label: "Asked to stop the operation".to_string(),
                });
            }
            Event::Rollback(id) => {
                let Some(app) = self.selected() else { return Effect::None };
                match plancia_argocd::rollback_patch(app, id) {
                    Ok(patch) => {
                        let revision =
                            app.history.iter().find(|entry| entry.id == id).map(|entry| entry.revision.clone());
                        let ask = Confirm {
                            title: format!("Roll back {} to deployment {id}?", app.name),
                            namespace: Some(app.namespace.clone()),
                            cluster: cluster.to_string(),
                            sentence: "Argo CD syncs the Application to that deployment again, without pruning."
                                .to_string(),
                            objects: vec![format!("revision {}", revision.unwrap_or_default())],
                            action: format!("Roll back to deployment {id}"),
                            destructive: false,
                        };
                        self.ask = Some(Ask::Confirm {
                            ask: Box::new(ask),
                            patch,
                            label: format!("Asked to roll back to deployment {id}"),
                        });
                    }
                    Err(reason) => {
                        self.toasts.push(
                            toast::Kind::Failure,
                            plancia_ui::widget::sentence(format!("Not rolled back: {reason}")),
                            now,
                        );
                    }
                }
            }
            Event::Cancel => self.ask = None,
            Event::Confirm => match self.ask.take() {
                Some(Ask::Sync { prune, dry_run, only_picked }) => {
                    let resources = if only_picked { self.picked() } else { Vec::new() };
                    let label = match (dry_run, resources.len()) {
                        (true, _) => "Asked for a dry run of the sync".to_string(),
                        (false, 0) => "Asked for a sync".to_string(),
                        (false, count) => format!("Asked for a sync of {count} resources"),
                    };
                    let patch = plancia_argocd::sync_patch(&SyncOptions { prune, dry_run, resources });
                    return self.patch(patch, "sync", &label);
                }
                Some(Ask::Confirm { patch, label, .. }) => return self.patch(patch, "change", &label),
                None => {}
            },
            Event::Done(label, result) => match result {
                Ok(()) => {
                    self.toasts.push(toast::Kind::Success, label, now);
                }
                Err(error) => {
                    self.toasts.push(toast::Kind::Failure, plancia_ui::widget::sentence(error), now);
                }
            },
            Event::DismissToast(id) => self.toasts.dismiss(id),
            Event::HoverToast(id, hovered) => self.toasts.hover(id, hovered, now),
        }
        Effect::None
    }

    /// Time passed: toasts whose time is up go away.
    pub fn tick(&mut self, now: i64) {
        self.toasts.tick(now);
    }
}

/// The name of the group of Applications no ApplicationSet generated.
pub const NO_SET: &str = "No ApplicationSet";

fn pick_key(resource: &Resource) -> (String, String, Option<String>, String) {
    (resource.group.clone(), resource.kind.clone(), resource.namespace.clone(), resource.name.clone())
}

/// Whether a resource of the selected Application is ticked.
pub fn is_picked(detail: &Detail, resource: &Resource) -> bool {
    detail.picked.contains(&pick_key(resource))
}
