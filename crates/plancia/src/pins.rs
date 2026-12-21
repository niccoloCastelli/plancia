//! The pinned objects of a cluster: the ones kept in the settings, and
//! how each stands, for as long as the cluster's tab is open.
//!
//! A pin is one object (a pod, a config map, a release of Helm), kept at
//! hand in the Pinned group of the left menu. It is not a favourite: a
//! favourite is a cluster, kept first in the cluster bar.
//!
//! Each pin is followed through the store with a watch of that one
//! object, so the left menu can say how it stands and whether it is
//! still there. A pin whose object is gone stays, shown as missing,
//! until it is taken off: the object may come back under the same name.
//! Nothing here changes the cluster.

use std::collections::HashMap;
use std::sync::Arc;

use plancia_core::{
    ApiCatalog, DynamicObject, Level, ListView, ObjKey, Pin, Query, ResourceKind, ResourceStore, Update, WatchHandle,
    WatchStatus,
};

use crate::section::Section;

/// How a pinned object stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Not known yet: the cluster is not connected, or has not answered.
    Unknown,
    /// It is there, with its status in the words of its kind where the
    /// kind has one.
    Found(Option<(Level, String)>),
    /// The cluster has no object of that name now.
    Missing,
    /// The cluster does not serve the kind of the object.
    Unserved,
    /// The cluster would not say, for this reason.
    Unreadable(String),
}

impl Standing {
    /// Whether the object cannot be opened: it is gone, or its kind is.
    pub fn is_missing(&self) -> bool {
        matches!(self, Standing::Missing | Standing::Unserved)
    }
}

/// What is watched for a pin, once the cluster said what it serves.
#[derive(Debug)]
struct Watch {
    /// The kind of the object; for a release of Helm, Secret.
    kind: ResourceKind,
    query: Query,
    /// The columns of the kind, for the status of the object.
    view: ListView,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    status: WatchStatus,
    _handle: WatchHandle,
}

/// One pinned object.
#[derive(Debug)]
pub struct Entry {
    pub pin: Pin,
    pub standing: Standing,
    watch: Option<Watch>,
}

impl Entry {
    /// The kind of the object as the cluster serves it, once known. None
    /// for a release of Helm, which is no kind of the cluster.
    pub fn kind(&self) -> Option<&ResourceKind> {
        self.watch.as_ref().map(|watch| &watch.kind).filter(|_| !self.pin.is_release())
    }

    /// What the left menu says about the pin in a tooltip: its name,
    /// its kind, where it is and how it stands, in words.
    pub fn words(&self) -> String {
        let what = if self.pin.is_release() { "Helm release" } else { self.pin.kind.as_str() };
        let mut words = vec![self.pin.name.clone(), what.to_string()];
        words.extend(self.pin.namespace.clone());
        match &self.standing {
            Standing::Unknown | Standing::Found(None) => {}
            Standing::Found(Some((_, word))) => words.push(word.clone()),
            Standing::Missing => words.push("not in the cluster any more".to_string()),
            Standing::Unserved => words.push("this cluster does not serve the kind".to_string()),
            Standing::Unreadable(why) => words.push(format!("could not be read: {why}")),
        }
        words.join(", ")
    }

    fn settle(&mut self) {
        let Some(watch) = &self.watch else { return };
        self.standing = match newest(&self.pin, watch) {
            Some(object) if self.pin.is_release() => {
                let status = plancia_helm::revision(object).map(|revision| revision.status).unwrap_or_default();
                Standing::Found(
                    Some((plancia_helm::status_level(&status), status)).filter(|(_, word)| !word.is_empty()),
                )
            }
            Some(object) => Standing::Found(crate::browser::row_status(&watch.view, &watch.view.cells(object))),
            None => match &watch.status {
                WatchStatus::Live => Standing::Missing,
                WatchStatus::Loading => Standing::Unknown,
                WatchStatus::Failed(why) => Standing::Unreadable(why.clone()),
            },
        };
    }
}

/// The object a pin stands for among what its watch holds: the object
/// itself, or the Secret of the newest revision of a release.
fn newest<'a>(pin: &Pin, watch: &'a Watch) -> Option<&'a DynamicObject> {
    if !pin.is_release() {
        return watch.objects.values().next().map(|object| &**object);
    }
    watch
        .objects
        .values()
        .filter_map(|secret| Some((plancia_helm::revision(secret)?.revision, &**secret)))
        .max_by_key(|(revision, _)| *revision)
        .map(|(_, secret)| secret)
}

/// The pins of one cluster.
#[derive(Debug, Default)]
pub struct Pins {
    pub entries: Vec<Entry>,
    /// The pin whose object is gone and that was pressed: the question
    /// whether to take it off.
    pub ask: Option<Pin>,
    /// The Pinned group lists every pin, not only the first few: "N
    /// more" was pressed. Kept while the tab is open.
    pub expanded: bool,
}

impl Pins {
    /// The pins of a cluster as they were kept, none followed yet.
    pub fn open(kept: &[Pin]) -> Self {
        let mut pins = Self::default();
        pins.set(kept, None, None);
        pins
    }

    /// The pins are these now, in this order. The ones that stay keep
    /// what is known of them; new ones are followed at once when the
    /// cluster is connected.
    pub fn set(&mut self, kept: &[Pin], store: Option<&ResourceStore>, catalog: Option<&ApiCatalog>) {
        let mut before = std::mem::take(&mut self.entries);
        for pin in kept {
            let entry = match before.iter().position(|entry| entry.pin.same(pin)) {
                Some(at) => before.remove(at),
                None => {
                    let mut entry = Entry { pin: pin.clone(), standing: Standing::Unknown, watch: None };
                    if let (Some(store), Some(catalog)) = (store, catalog) {
                        follow(&mut entry, store, catalog);
                    }
                    entry
                }
            };
            self.entries.push(entry);
        }
        if self.ask.as_ref().is_some_and(|asked| !kept.iter().any(|pin| pin.same(asked))) {
            self.ask = None;
        }
    }

    /// The cluster said what it serves: follow every pin.
    pub fn connected(&mut self, store: &ResourceStore, catalog: &ApiCatalog) {
        for entry in &mut self.entries {
            follow(entry, store, catalog);
        }
    }

    /// The connection is gone: nothing is known of the pins until the
    /// next one.
    pub fn disconnected(&mut self) {
        for entry in &mut self.entries {
            entry.watch = None;
            entry.standing = Standing::Unknown;
        }
    }

    /// Merge a batch from the store. Whether a pin changed.
    pub fn apply(&mut self, updates: &[Update]) -> bool {
        let mut changed = false;
        for update in updates {
            for entry in &mut self.entries {
                let Some(watch) = entry.watch.as_mut().filter(|watch| watch.query == update.query) else { continue };
                for object in &update.applied {
                    watch.objects.insert(ObjKey::of(object), object.clone());
                }
                for key in &update.deleted {
                    watch.objects.remove(key);
                }
                if let Some(status) = &update.status {
                    watch.status = status.clone();
                }
                let before = entry.standing.clone();
                entry.settle();
                changed |= entry.standing != before;
            }
        }
        changed
    }

    pub fn find(&self, pin: &Pin) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.pin.same(pin))
    }
}

/// Start following the object of a pin.
fn follow(entry: &mut Entry, store: &ResourceStore, catalog: &ApiCatalog) {
    let pin = &entry.pin;
    let found = match pin.is_release() {
        // Helm keeps a release in Secrets that say whose they are.
        true => catalog.find("", "Secret").map(|kind| {
            let selector = format!("{},name={}", plancia_helm::SELECTOR, pin.name);
            (kind.clone(), Query::labelled(kind.clone(), pin.namespace.clone(), &selector))
        }),
        false => catalog
            .find(&pin.group, &pin.kind)
            .map(|kind| (kind.clone(), Query::named(kind.clone(), pin.namespace.clone(), &pin.name))),
    };
    let Some((kind, query)) = found else {
        entry.watch = None;
        entry.standing = Standing::Unserved;
        return;
    };
    let handle = store.subscribe(query.clone());
    let (objects, status) = store.snapshot(&query).unwrap_or((Vec::new(), WatchStatus::Loading));
    entry.watch = Some(Watch {
        // A custom kind is read without its printer columns: it has a
        // status here only where the kind is one Plancia knows.
        view: ListView::for_kind(&kind, &[]),
        kind,
        query,
        objects: objects.into_iter().map(|object| (ObjKey::of(&object), object)).collect(),
        status,
        _handle: handle,
    });
    entry.settle();
}

/// The section of the left menu that lists a kind; a custom kind, or
/// one no section lists, is under Custom Resources.
pub fn section_of(kind: &ResourceKind) -> Section {
    Section::ALL
        .into_iter()
        .find(|section| section.builtin_kinds().iter().any(|(group, name, _)| kind.is(group, name)))
        .unwrap_or(Section::CustomResources)
}

/// The pin of an object of the cluster.
pub fn pin_of(kind: &ResourceKind, key: &ObjKey) -> Pin {
    Pin::new(&kind.group, &kind.version, &kind.kind, key.namespace.as_deref(), &key.name)
}

/// What is said when objects are pinned or their pins taken off.
pub fn said(pins: &[Pin], pinned: bool) -> String {
    let what = match pins {
        [only] => only.name.clone(),
        several => format!("{} resources", several.len()),
    };
    if pinned { format!("Pinned {what} to the left menu") } else { format!("Unpinned {what}") }
}

/// What the user does with the pins.
#[derive(Debug, Clone)]
pub enum Event {
    /// A pin of the left menu was pressed: show its object.
    Open(Pin),
    /// Pin these objects, or take their pins off.
    Set(Vec<Pin>, bool),
    /// The question about a pin whose object is gone: leave it.
    Keep,
    /// List every pin in the Pinned group, not only the first few.
    ShowAll,
}

impl crate::app::App {
    /// The objects pinned in a cluster, as the settings keep them.
    pub(crate) fn kept_pins(&self, context: &str) -> Vec<Pin> {
        match self.catalog.get(context) {
            Some(entry) => self.settings.pins_of(&entry.source, context).to_vec(),
            None => Vec::new(),
        }
    }

    pub(crate) fn update_pins(&mut self, id: crate::app::TabId, event: Event) -> iced::Task<crate::app::Message> {
        use crate::app::Message;
        use iced::Task;
        use plancia_ui::toast::Kind;
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
        match event {
            Event::Keep => {
                tab.pins.ask = None;
                Task::none()
            }
            Event::ShowAll => {
                tab.pins.expanded = true;
                Task::none()
            }
            Event::Set(pins, pinned) => {
                tab.pins.ask = None;
                let context = tab.context.clone();
                let Some(source) = self.catalog.get(&context).map(|entry| entry.source.clone()) else {
                    let said = "This cluster is no longer in a kubeconfig file, so nothing can be pinned in it";
                    self.shell.toasts.push(Kind::Failure, said, self.now);
                    return Task::none();
                };
                let changed: Vec<Pin> = pins
                    .into_iter()
                    .filter(|pin| match pinned {
                        true => self.settings.pin(&source, &context, pin.clone()),
                        false => self.settings.unpin(&source, &context, pin),
                    })
                    .collect();
                if changed.is_empty() {
                    return Task::none();
                }
                self.shell.toasts.push(Kind::Success, said(&changed, pinned), self.now);
                // What was just pinned shows: its group opens.
                if pinned {
                    self.settings.set_sidebar_open(crate::views_view::PINNED_KEY, true);
                }
                self.sync_kept();
                self.save_settings()
            }
            Event::Open(pin) => {
                let Some(entry) = tab.pins.find(&pin) else { return Task::none() };
                if entry.standing.is_missing() {
                    tab.pins.ask = Some(pin);
                    return Task::none();
                }
                // Its namespace joins the ones chosen, or its list would
                // not hold it.
                if let Some(namespace) = &pin.namespace
                    && !tab.browser.namespaces.is_empty()
                    && !tab.browser.namespaces.contains(namespace)
                {
                    tab.browser.namespaces.insert(namespace.clone());
                    tab.browser.unsaved = true;
                    self.shell.toasts.push(Kind::Success, format!("Also showing namespace {namespace}"), self.now);
                }
                let shown = if pin.is_release() {
                    let shown = self.update(Message::SelectSection(id, Section::Helm));
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
                        && let Some(helm) = &mut tab.helm
                    {
                        helm.open_when_listed(
                            pin.namespace.as_deref().unwrap_or_default(),
                            &pin.name,
                            &tab.browser.namespaces,
                        );
                    }
                    shown
                } else {
                    let key = ObjKey { namespace: pin.namespace.clone(), name: pin.name.clone() };
                    self.update(Message::OpenObject(id, pin.group.clone(), pin.kind.clone(), key))
                };
                Task::batch([shown, self.keep_view(id)])
            }
        }
    }
}
