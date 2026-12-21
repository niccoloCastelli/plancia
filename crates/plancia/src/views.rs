//! Saved views: a list as it was arranged, kept under a name.
//!
//! A view keeps, for one kind, the namespaces chosen, the text of the
//! filter and the columns (which show, in which order, how wide, and
//! what the list is sorted by). Applying it goes to the list of that
//! kind and arranges it in one step. A view belongs to the cluster it
//! was saved in, or to every cluster.
//!
//! The views live in the settings (`plancia_core::views`); each open
//! cluster's browser holds a copy of the ones it has, which this file
//! keeps in step. The browser knows how to take the list as a view and
//! how to arrange it as one; this file is what the user does with them:
//! the menu of the view header, the dialogs, and the settings file.

use std::path::PathBuf;

use iced::Task;
use iced::widget::operation;
use plancia_core::{ResourceKind, SavedView};
use plancia_ui::toast::Kind;

use crate::app::{Active, App, ClusterTab, Message, Namespaces, TabId};
use crate::browser::{ViewChoice, ViewRef};

/// The widget id of the name field of the dialogs of a view.
pub const NAME_ID: &str = "view-name";

/// A dialog of the saved views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// Keep the list as it is under this name, for this cluster or for
    /// every cluster.
    SaveAs { name: String, global: bool },
    /// Call this view something else.
    Rename { view: ViewRef, name: String },
    /// Forget this view?
    Delete { view: ViewRef },
}

impl Ask {
    /// The name being typed, in the dialogs that have one.
    pub fn name(&self) -> Option<&str> {
        match self {
            Ask::SaveAs { name, .. } | Ask::Rename { name, .. } => Some(name),
            Ask::Delete { .. } => None,
        }
    }
}

/// What the user does with the saved views.
#[derive(Debug, Clone)]
pub enum Event {
    /// Open the menu of the view header, or close it.
    Menu(bool),
    /// A row of that menu.
    Choose(ViewChoice),
    /// Go to the list of this view and arrange it as the view says: a
    /// view of the left menu or of the command palette.
    Apply(ViewRef),
    // The dialogs.
    Name(String),
    Everywhere(bool),
    Cancel,
    Confirm,
}

/// The namespaces a cluster has, when it said.
pub fn namespace_names(tab: &ClusterTab) -> Option<Vec<String>> {
    match &tab.namespaces {
        Namespaces::Loaded(list) => Some(list.iter().map(|namespace| namespace.name.clone()).collect()),
        _ => None,
    }
}

/// What the left menu and the palette call the kind of a view: the name
/// the left menu gives the kind where the cluster serves it, else the
/// name `kubectl` gives it.
pub fn kind_words(tab: &ClusterTab, view: &SavedView) -> String {
    match kind_of(tab, &view.kind) {
        Some(kind) => crate::section::kind_label(&kind).to_string(),
        None => view.kind.clone(),
    }
}

/// The kind a view lists, as this cluster serves it.
pub fn kind_of(tab: &ClusterTab, id: &str) -> Option<ResourceKind> {
    tab.browser.catalog()?.kinds().iter().find(|kind| kind.id() == id).cloned()
}

impl App {
    /// The kubeconfig file that defines a cluster.
    fn source_of(&self, context: &str) -> Option<PathBuf> {
        self.catalog.get(context).map(|entry| entry.source.clone())
    }

    /// The saved views a cluster has, as the settings keep them: its
    /// own, then the ones of every cluster.
    pub(crate) fn kept_views(&self, context: &str) -> Vec<(bool, SavedView)> {
        match self.source_of(context) {
            Some(source) => self
                .settings
                .views_of(&source, context)
                .into_iter()
                .map(|(global, view)| (global, view.clone()))
                .collect(),
            None => self.settings.views.iter().map(|view| (true, view.clone())).collect(),
        }
    }

    /// Bring every open cluster in step with the views and the pins the
    /// settings keep: a view of every cluster shows in all of them.
    pub(crate) fn sync_kept(&mut self) {
        let kept: Vec<_> =
            self.tabs.iter().map(|tab| (self.kept_views(&tab.context), self.kept_pins(&tab.context))).collect();
        for (tab, (views, pins)) in self.tabs.iter_mut().zip(kept) {
            tab.browser.views = views;
            // A view that is gone, or went to every cluster from another
            // one, is no longer the one applied here.
            let applied = tab.browser.applied.take();
            tab.browser.applied = applied.filter(|applied| {
                tab.browser.views.iter().any(|(global, view)| {
                    *global == applied.global && view.kind == applied.kind && view.name == applied.name
                })
            });
            tab.pins.set(&pins, tab.browser.store.as_ref(), tab.browser.catalog());
            tab.browser.pins = pins;
        }
    }

    fn say(&mut self, kind: Kind, text: impl Into<String>) {
        self.shell.toasts.push(kind, text, self.now);
    }

    pub(crate) fn update_views(&mut self, id: TabId, event: Event) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
        match event {
            Event::Menu(open) => {
                tab.browser.close_popups();
                tab.browser.views_menu = open.then_some(None);
                Task::none()
            }
            Event::Apply(view) => self.apply_view(id, view),
            Event::Choose(choice) => {
                tab.browser.views_menu = None;
                let applied = tab.browser.applied_view().map(|(view, _)| view);
                match (choice, applied) {
                    (ViewChoice::Apply(view), _) => self.apply_view(id, view),
                    (ViewChoice::SaveAs, _) => {
                        tab.view_ask = Some(Ask::SaveAs { name: String::new(), global: false });
                        operation::focus(NAME_ID)
                    }
                    (ViewChoice::Update, Some(view)) => self.keep_list_as(id, view, "Saved the changes to"),
                    (ViewChoice::Rename, Some(view)) => {
                        let name = view.name.clone();
                        tab.view_ask = Some(Ask::Rename { view, name });
                        Task::batch([operation::focus(NAME_ID), operation::select_all(NAME_ID)])
                    }
                    (ViewChoice::Global(global), Some(view)) => self.move_view(id, view, global),
                    (ViewChoice::Delete, Some(view)) => {
                        tab.view_ask = Some(Ask::Delete { view });
                        Task::none()
                    }
                    // What acts on the applied view, with none applied.
                    (_, None) => Task::none(),
                }
            }
            Event::Name(typed) => {
                if let Some(Ask::SaveAs { name, .. } | Ask::Rename { name, .. }) = &mut tab.view_ask {
                    *name = typed;
                }
                Task::none()
            }
            Event::Everywhere(everywhere) => {
                if let Some(Ask::SaveAs { global, .. }) = &mut tab.view_ask {
                    *global = everywhere;
                }
                Task::none()
            }
            Event::Cancel => {
                tab.view_ask = None;
                Task::none()
            }
            Event::Confirm => match tab.view_ask.clone() {
                None => Task::none(),
                Some(Ask::SaveAs { name, global }) => {
                    let (Some(name), Some(list)) = (plancia_core::views::view_name(&name), &tab.browser.list) else {
                        return Task::none();
                    };
                    let view = ViewRef { global, kind: list.kind.id(), name };
                    tab.view_ask = None;
                    self.keep_list_as(id, view, "Saved the view")
                }
                Some(Ask::Rename { view, name }) => {
                    let context = tab.context.clone();
                    let source = self.source_of(&context);
                    let cluster = source.as_deref().filter(|_| !view.global).map(|source| (source, context.as_str()));
                    if !view.global && cluster.is_none() {
                        return Task::none();
                    }
                    // A name that is taken, or none: the dialog stays and says so.
                    if !self.settings.rename_view(cluster, &view.kind, &view.name, &name) {
                        return Task::none();
                    }
                    let name = plancia_core::views::view_name(&name).unwrap_or(name);
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                        tab.view_ask = None;
                        tab.browser.applied = Some(ViewRef { name: name.clone(), ..view.clone() });
                    }
                    self.sync_kept();
                    // The view stays the applied one under its new name.
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                        tab.browser.applied = Some(ViewRef { name: name.clone(), ..view.clone() });
                    }
                    self.say(Kind::Success, format!("Renamed the view {} to {name}", view.name));
                    self.save_settings()
                }
                Some(Ask::Delete { view }) => {
                    tab.view_ask = None;
                    let context = tab.context.clone();
                    let source = self.source_of(&context);
                    let cluster = source.as_deref().filter(|_| !view.global).map(|source| (source, context.as_str()));
                    if !self.settings.remove_view(cluster, &view.kind, &view.name) {
                        return Task::none();
                    }
                    self.sync_kept();
                    self.say(Kind::Success, format!("Deleted the view {}", view.name));
                    self.save_settings()
                }
            },
        }
    }

    /// Whether the name typed in the dialog on screen is the name of a
    /// view of the same kind already kept where this one would go.
    pub(crate) fn view_name_taken(&self, tab: &ClusterTab) -> bool {
        let (global, kind, name, own) = match &tab.view_ask {
            Some(Ask::SaveAs { name, global }) => {
                let Some(list) = &tab.browser.list else { return false };
                (*global, list.kind.id(), name, None)
            }
            Some(Ask::Rename { view, name }) => (view.global, view.kind.clone(), name, Some(view.name.as_str())),
            _ => return false,
        };
        let Some(name) = plancia_core::views::view_name(name) else { return false };
        if own == Some(name.as_str()) {
            return false;
        }
        tab.browser
            .views
            .iter()
            .any(|(everywhere, view)| *everywhere == global && view.kind == kind && view.name == name)
    }

    /// Keep the list on screen as the view `view` names: a new view, or
    /// the one of that kind and name, replaced.
    fn keep_list_as(&mut self, id: TabId, view: ViewRef, said: &str) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
        let Some(mut kept) = tab.browser.capture_view().filter(|kept| kept.kind == view.kind) else {
            return Task::none();
        };
        kept.name.clone_from(&view.name);
        let context = tab.context.clone();
        let source = self.source_of(&context);
        let cluster = source.as_deref().filter(|_| !view.global).map(|source| (source, context.as_str()));
        if !view.global && cluster.is_none() {
            let why = "This cluster is no longer in a kubeconfig file, so a view can only be saved for every cluster";
            self.say(Kind::Failure, why);
            return Task::none();
        }
        let changed = self.settings.save_view(cluster, kept)
            // What was just saved shows: its group of the left menu opens.
            | self.settings.set_sidebar_open(crate::views_view::VIEWS_KEY, true);
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.browser.applied = Some(view.clone());
        }
        self.sync_kept();
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.browser.applied = Some(view.clone());
        }
        self.say(Kind::Success, format!("{said} {}", view.name));
        if changed { self.save_settings() } else { Task::none() }
    }

    /// Make the applied view one of every cluster, or of this one alone.
    fn move_view(&mut self, id: TabId, view: ViewRef, global: bool) -> Task<Message> {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else { return Task::none() };
        let context = tab.context.clone();
        let Some(source) = self.source_of(&context) else { return Task::none() };
        if view.global == global {
            return Task::none();
        }
        if !self.settings.move_view(&source, &context, &view.kind, &view.name, global) {
            let said = match global {
                true => format!("Every cluster already has a view called {}", view.name),
                false => format!("This cluster already has a view called {}", view.name),
            };
            self.say(Kind::Failure, said);
            return Task::none();
        }
        let moved = ViewRef { global, ..view };
        self.sync_kept();
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.browser.applied = Some(moved.clone());
        }
        let said = match global {
            true => format!("{} is now a view of every cluster", moved.name),
            false => format!("{} is now a view of this cluster only", moved.name),
        };
        self.say(Kind::Success, said);
        self.save_settings()
    }

    /// Go to the list of a view and arrange it as the view says.
    fn apply_view(&mut self, id: TabId, view: ViewRef) -> Task<Message> {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else { return Task::none() };
        let kept = tab
            .browser
            .views
            .iter()
            .find(|(global, kept)| *global == view.global && kept.kind == view.kind && kept.name == view.name);
        let Some((_, kept)) = kept.cloned() else {
            self.say(Kind::Failure, format!("The view {} is not kept any more", view.name));
            return Task::none();
        };
        let Some(kind) = kind_of(tab, &kept.kind) else {
            let said = match tab.browser.catalog() {
                Some(_) => format!("This cluster does not serve {}, the kind of the view {}", kept.kind, kept.name),
                None => "The cluster has not said what it serves yet".to_string(),
            };
            self.say(Kind::Failure, said);
            return Task::none();
        };
        let existing = namespace_names(tab);
        let section = crate::pins::section_of(&kind);
        self.active = Active::Cluster(id);
        // Going to a kind opens the groups of the left menu that list it.
        let inner = self.open_subgroup_of(id, section, &kind);
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
        tab.section = section;
        let (effect, note) = tab.browser.apply_view(section, kind, view.global, &kept, existing.as_deref());
        if let Some(note) = note {
            self.say(Kind::Success, note);
        }
        let page = self.sync_overview(id);
        let opened = self.open_group(section);
        let saved = self.keep_view(id);
        let saved_inner = if inner { self.save_settings() } else { Task::none() };
        Task::batch([self.run(id, effect), page, opened, saved, saved_inner])
    }
}
