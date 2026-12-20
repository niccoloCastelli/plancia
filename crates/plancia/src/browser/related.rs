//! The Related section of the side panel: what the selected object owns,
//! names and is used by.
//!
//! `plancia-core` says what is related ([`plancia_core::related`]); this
//! holds what it needs for that. While the panel shows an object, the
//! kinds its relations are looked for in are watched in its namespace, a
//! handful of small lists (never the content of a Secret: Secrets and
//! ConfigMaps are watched as metadata, and only where an owner is looked
//! for). Closing the panel lets the watches go after the usual grace period.

use std::collections::HashMap;
use std::sync::Arc;

use plancia_core::related::{self, Group};
use plancia_core::{
    ApiCatalog, DynamicObject, ObjKey, Query, ResourceKind, ResourceStore, Update, WatchHandle, WatchStatus,
};

/// The objects of one kind the relations are looked for in.
#[derive(Debug)]
struct Held {
    query: Query,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    status: WatchStatus,
}

/// What is related to the object in the side panel.
#[derive(Debug, Default)]
pub struct Related {
    catalog: Option<ApiCatalog>,
    kind: Option<ResourceKind>,
    object: Option<DynamicObject>,
    held: Vec<Held>,
    /// The groups to show, in order; none when nothing is related.
    pub groups: Vec<Group>,
    /// Keep the watches running; dropping this releases them.
    handles: Vec<WatchHandle>,
}

impl Related {
    /// Start looking for what is related to the object of `kind` in
    /// `namespace`: watch the kinds it is looked for in, and take what the
    /// store already holds of them.
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog, kind: &ResourceKind, namespace: Option<&str>) -> Self {
        let mut related = Self { catalog: Some(catalog.clone()), kind: Some(kind.clone()), ..Self::default() };
        for needed in related::needs(kind, catalog) {
            // Owners are found by metadata alone: nothing of a Secret or
            // a ConfigMap but its name and owners is ever asked for.
            let metadata_only = needed.is("", "Secret") || needed.is("", "ConfigMap");
            // What attaches itself from any namespace is looked for in all.
            let within = namespace.filter(|_| !related::spans(kind, &needed));
            let query = Query::new(needed, within.map(str::to_string), metadata_only);
            related.handles.push(store.subscribe(query.clone()));
            let (objects, status) = store.snapshot(&query).unwrap_or((Vec::new(), WatchStatus::Loading));
            let objects = objects.into_iter().map(|object| (ObjKey::of(&object), object)).collect();
            related.held.push(Held { query, objects, status });
        }
        related
    }

    /// The object itself, in the version the panel shows.
    pub fn show(&mut self, object: &DynamicObject) {
        self.object = Some(object.clone());
        self.settle();
    }

    /// Merge a batch from the store. Returns whether it was for this panel.
    pub fn apply(&mut self, update: &Update) -> bool {
        let Some(held) = self.held.iter_mut().find(|held| held.query == update.query) else { return false };
        for object in &update.applied {
            held.objects.insert(ObjKey::of(object), object.clone());
        }
        for key in &update.deleted {
            held.objects.remove(key);
        }
        if let Some(status) = &update.status {
            held.status = status.clone();
        }
        self.settle();
        true
    }

    /// Work the groups out again from the object and what is held.
    fn settle(&mut self) {
        let (Some(catalog), Some(kind), Some(object)) = (&self.catalog, &self.kind, &self.object) else { return };
        let pool: Vec<(ResourceKind, Vec<Arc<DynamicObject>>)> =
            self.held.iter().map(|held| (held.query.kind.clone(), held.objects.values().cloned().collect())).collect();
        self.groups = related::related(kind, object, catalog, &pool);
    }

    /// Some of the kinds are still being read: more may show.
    pub fn loading(&self) -> bool {
        self.object.is_none() || self.held.iter().any(|held| held.status == WatchStatus::Loading)
    }

    /// The kinds that could not be read, and why, in the server's words.
    pub fn failures(&self) -> Vec<(&ResourceKind, &str)> {
        self.held
            .iter()
            .filter_map(|held| match &held.status {
                WatchStatus::Failed(error) => Some((&held.query.kind, error.as_str())),
                _ => None,
            })
            .collect()
    }

    /// The watches behind the section, as `(kind, namespace, metadata
    /// only)`, for tests.
    #[cfg(test)]
    pub fn watches(&self) -> Vec<(&str, Option<&str>, bool)> {
        self.held
            .iter()
            .map(|held| (held.query.kind.kind.as_str(), held.query.namespace.as_deref(), held.query.metadata_only))
            .collect()
    }
}
