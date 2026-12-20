//! A few kinds of a cluster, watched whole through the store the lists
//! use: what the cluster page and the fleet page work their figures out
//! from. The store runs one watch per kind however many ask for it, so a
//! page that opens beside another costs no second connection.

use std::collections::HashMap;
use std::sync::Arc;

use plancia_core::{ApiCatalog, DynamicObject, ObjKey, Query, ResourceStore, Update, WatchHandle, WatchStatus};

#[derive(Debug)]
struct Watched {
    kind: &'static str,
    query: Query,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    status: WatchStatus,
    _handle: WatchHandle,
}

/// The objects of some kinds, kept up to date from the batches of the
/// store. Dropping it lets the watches go.
#[derive(Debug, Default)]
pub struct Watches {
    watched: Vec<Watched>,
}

impl Watches {
    /// Start watching `kinds`, each `(group, kind)`, in every namespace.
    /// Kinds the cluster does not serve are left out.
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog, kinds: &[(&str, &'static str)]) -> Self {
        let watched = kinds
            .iter()
            .filter_map(|(group, kind)| {
                let query = Query::new(catalog.find(group, kind)?.clone(), None, false);
                let handle = store.subscribe(query.clone());
                let (objects, status) = store.snapshot(&query).unwrap_or((Vec::new(), WatchStatus::Loading));
                let objects = objects.into_iter().map(|object| (ObjKey::of(&object), object)).collect();
                Some(Watched { kind, query, objects, status, _handle: handle })
            })
            .collect();
        Self { watched }
    }

    /// Merge a batch from the store. Whether anything here changed.
    pub fn apply(&mut self, updates: &[Update]) -> bool {
        let mut changed = false;
        for update in updates {
            let Some(watched) = self.watched.iter_mut().find(|watched| watched.query == update.query) else { continue };
            for object in &update.applied {
                watched.objects.insert(ObjKey::of(object), object.clone());
            }
            for key in &update.deleted {
                watched.objects.remove(key);
            }
            if let Some(status) = &update.status {
                watched.status = status.clone();
            }
            changed = true;
        }
        changed
    }

    /// The objects of a kind, in no order.
    pub fn objects(&self, kind: &str) -> impl Iterator<Item = &DynamicObject> {
        let watched = self.watched.iter().find(|watched| watched.kind == kind);
        watched.into_iter().flat_map(|watched| watched.objects.values()).map(|object| &**object)
    }

    /// Whether the first list of a kind has arrived.
    pub fn is_live(&self, kind: &str) -> bool {
        self.watched.iter().any(|watched| watched.kind == kind && watched.status == WatchStatus::Live)
    }

    /// Why a kind cannot be read, when it cannot.
    pub fn failure(&self, kind: &str) -> Option<&str> {
        self.watched.iter().find(|watched| watched.kind == kind).and_then(|watched| match &watched.status {
            WatchStatus::Failed(error) => Some(error.as_str()),
            _ => None,
        })
    }
}
