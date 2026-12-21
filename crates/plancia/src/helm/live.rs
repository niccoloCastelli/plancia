//! The objects of a release as they are in the cluster right now.
//!
//! The Resources tab of a release lists what its manifest holds. This
//! file follows those objects live: whether each is there, how it stands
//! in the words of its kind (`plancia_helm::live`), and for a workload how
//! its pods stand, with their restarts and OOM kills rolled up. A line
//! opens into what the relation graph of `plancia-core` puts under it: a
//! Deployment into its ReplicaSets, those into their pods, a pod into its
//! containers.
//!
//! The watches are the store's, and scoped to the release: a namespaced
//! kind is watched in the namespaces the release has objects in (Secrets
//! and ConfigMaps as metadata only), an object without a namespace by its
//! name. Nothing is watched for the whole cluster. The watches are let go
//! when the tab closes.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use plancia_core::relation::{self, ChildIndex, Relation, Rollup};
use plancia_core::{
    ApiCatalog, CellValue, DynamicObject, Level, ObjKey, Query, ResourceKind, ResourceStore, Update, WatchHandle,
    WatchStatus, sort,
};
use plancia_helm::ManifestObject;
use plancia_helm::live::State;
use plancia_ui::table::Sort;

/// The slot number of a line that is a container of a pod, and of an
/// object whose kind the cluster does not serve.
const CONTAINER: u16 = u16::MAX;
const UNSERVED: u16 = u16::MAX - 1;

/// How deep a line can be opened; relations do not go further.
const MAX_DEPTH: usize = 6;

/// Identifies a line: the way from an object of the manifest down to it,
/// as the slot and the key of every object on the way.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LineId(Vec<(u16, ObjKey)>);

impl LineId {
    fn child(&self, slot: u16, key: ObjKey) -> Self {
        let mut path = self.0.clone();
        path.push((slot, key));
        Self(path)
    }
}

/// The objects of one kind the tab follows.
#[derive(Debug)]
struct Slot {
    kind: ResourceKind,
    /// The relations whose children roll up into objects of this kind,
    /// the slot of each child kind, and the index over its objects.
    relations: Vec<Relation>,
    children: Vec<Option<usize>>,
    indexes: Vec<Option<ChildIndex>>,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    queries: Vec<Query>,
    statuses: Vec<WatchStatus>,
    /// The objects changed since the indexes over them were built.
    dirty: bool,
}

impl Slot {
    fn is_pod(&self) -> bool {
        self.kind.is("", "Pod")
    }

    /// The status of the watch that would hold the object with this key.
    fn status_for(&self, key: &ObjKey) -> WatchStatus {
        let at = self.queries.iter().position(|query| match &query.name {
            Some(name) => *name == key.name,
            None => query.namespace == key.namespace,
        });
        at.map_or(WatchStatus::Loading, |at| self.statuses[at].clone())
    }
}

/// An object of the manifest: its kind as the cluster serves it, and
/// where it should be.
#[derive(Debug)]
struct Item {
    slot: Option<usize>,
    group: String,
    kind: String,
    key: ObjKey,
}

/// One line of the tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub id: LineId,
    pub depth: u8,
    /// `Some(open)` when the line has something under it.
    pub toggle: Option<bool>,
    /// The kind in words, and whether it is a custom one, for its icon.
    pub kind: String,
    pub custom: bool,
    pub name: String,
    /// The object a press on the line leads to: group, kind and key. A
    /// container leads to its pod.
    pub target: (String, String, ObjKey),
    /// Ready of desired, for the kinds that count.
    pub ready: Option<String>,
    /// How it stands; `None` while the cluster has not answered.
    pub status: Option<(Level, String)>,
    /// Restarts of the pods under it, where there are pods.
    pub restarts: Option<i64>,
    /// Pods under it (or itself) with an OOM-killed container.
    pub oom: usize,
    /// The line is one pod or one container, not a group of them.
    pub single: bool,
    /// The manifest holds it and the cluster does not.
    pub missing: bool,
    /// A container, and whether it is an init container.
    pub container: Option<bool>,
}

impl Line {
    /// What the line is worth in a column of the tab, for sorting by
    /// it: the columns are Name, Status, Ready, Restarts and Kind.
    fn sort_key(&self, column: usize) -> CellValue {
        match column {
            0 => sort::text(&self.name),
            1 => sort::status(self.status.as_ref().map(|(level, word)| (*level, word.as_str()))),
            2 => self.ready.as_deref().map_or(CellValue::Empty, sort::share),
            3 => self.restarts.map_or(CellValue::Empty, CellValue::Number),
            4 => sort::text(&self.kind),
            _ => CellValue::Empty,
        }
    }
}

/// The live state of the objects of one revision of a release.
#[derive(Debug)]
pub struct Live {
    /// The revision whose manifest is followed.
    pub revision: i64,
    slots: Vec<Slot>,
    items: Vec<Item>,
    expanded: BTreeSet<LineId>,
    lines: Vec<Line>,
    pub offset: f32,
    /// The column the lines are sorted by: the objects of the manifest
    /// by it, and under each what is under it.
    pub sort: Option<Sort>,
    /// Keep the watches running; dropping this lets them go.
    _handles: Vec<WatchHandle>,
}

impl Live {
    /// Follow `objects`, the manifest of a revision of a release in
    /// `namespace`. `before` is the tab as it was for another revision:
    /// what was open stays open.
    pub fn open(
        store: &ResourceStore,
        catalog: &ApiCatalog,
        namespace: &str,
        revision: i64,
        objects: &[ManifestObject],
        before: Option<Live>,
    ) -> Self {
        let mut slots: Vec<Slot> = Vec::new();
        let mut items = Vec::with_capacity(objects.len());
        for object in objects {
            // A manifest may name a kind by a group the cluster no longer
            // serves it under; the kind alone then finds it, when only one has it.
            let served = catalog.find(&object.group, &object.kind).or_else(|| {
                let mut same = catalog.kinds().iter().filter(|kind| kind.kind == object.kind);
                same.next().filter(|_| same.next().is_none())
            });
            let Some(kind) = served else {
                let key = ObjKey::new(Some(object.namespace.as_deref().unwrap_or(namespace)), &object.name);
                items.push(Item { slot: None, group: object.group.clone(), kind: object.kind.clone(), key });
                continue;
            };
            let home = kind.namespaced.then(|| object.namespace.as_deref().unwrap_or(namespace));
            let key = ObjKey::new(home, &object.name);
            let slot = slot_of(&mut slots, catalog, kind);
            let query = match home {
                Some(home) => {
                    let presence = plancia_helm::live::presence_only(&kind.group, &kind.kind);
                    Query::new(kind.clone(), Some(home.to_string()), presence)
                }
                None => Query::named(kind.clone(), None, &object.name),
            };
            want(&mut slots, slot, query);
            // What rolls up into it is watched beside it, in its namespace.
            if let Some(home) = home {
                let mut under = Vec::new();
                descendants(&slots, slot, &mut under);
                for child in under {
                    if slots[child].kind.namespaced {
                        let query = Query::new(slots[child].kind.clone(), Some(home.to_string()), false);
                        want(&mut slots, child, query);
                    }
                }
            }
            items.push(Item { slot: Some(slot), group: kind.group.clone(), kind: kind.kind.clone(), key });
        }
        // Take the new watches before the old ones are let go, so that one
        // both use keeps running.
        let mut handles = Vec::new();
        for slot in &mut slots {
            for query in &slot.queries {
                handles.push(store.subscribe(query.clone()));
                let (objects, status) = store.snapshot(query).unwrap_or((Vec::new(), WatchStatus::Loading));
                slot.statuses.push(status);
                slot.objects.extend(objects.into_iter().map(|object| (ObjKey::of(&object), object)));
            }
            slot.dirty = true;
        }
        let (expanded, offset) = before.map(|before| (before.expanded, before.offset)).unwrap_or_default();
        let mut live =
            Self { revision, slots, items, expanded, lines: Vec::new(), offset, sort: None, _handles: handles };
        live.settle();
        live
    }

    /// Merge a batch from the store. Returns whether it changed anything.
    pub fn apply(&mut self, updates: &[Update]) -> bool {
        let mut fed = false;
        for update in updates {
            for slot in &mut self.slots {
                let Some(at) = slot.queries.iter().position(|query| *query == update.query) else { continue };
                fed = true;
                for object in &update.applied {
                    slot.objects.insert(ObjKey::of(object), object.clone());
                }
                for key in &update.deleted {
                    slot.objects.remove(key);
                }
                if let Some(status) = &update.status {
                    slot.statuses[at] = status.clone();
                }
                slot.dirty = true;
            }
        }
        if fed {
            self.settle();
        }
        fed
    }

    /// Open or close the line at a position.
    pub fn toggle(&mut self, position: usize) {
        let Some(line) = self.lines.get(position).filter(|line| line.toggle.is_some()) else { return };
        let id = line.id.clone();
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.settle();
    }

    /// Sort the lines by this column from now on, or not at all.
    pub fn sort_by(&mut self, sort: Option<Sort>) {
        if self.sort != sort {
            self.sort = sort;
            self.settle();
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn line(&self, position: usize) -> Option<&Line> {
        self.lines.get(position)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// What is watched for the tab, as `(kind, namespace, name)` of each
    /// watch: for diagnostics and tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn watches(&self) -> Vec<(&str, Option<&str>, Option<&str>)> {
        self.slots
            .iter()
            .flat_map(|slot| &slot.queries)
            .map(|query| (query.kind.kind.as_str(), query.namespace.as_deref(), query.name.as_deref()))
            .collect()
    }

    /// Bring the indexes and the lines up to date with the objects.
    fn settle(&mut self) {
        let changed: Vec<bool> = self.slots.iter().map(|slot| slot.dirty).collect();
        for parent in 0..self.slots.len() {
            for index in 0..self.slots[parent].relations.len() {
                let Some(child) = self.slots[parent].children[index] else { continue };
                if !changed[child] {
                    continue;
                }
                let relation = self.slots[parent].relations[index];
                let built = ChildIndex::build(
                    &relation,
                    self.slots[parent].kind.namespaced,
                    self.slots[child].kind.namespaced,
                    self.slots[child].objects.values(),
                );
                self.slots[parent].indexes[index] = Some(built);
            }
        }
        for slot in &mut self.slots {
            slot.dirty = false;
        }
        let mut lines = Vec::with_capacity(self.items.len());
        for item in &self.items {
            let Some(slot) = item.slot else {
                let id = LineId(vec![(UNSERVED, item.key.clone())]);
                let status = Some((Level::Unknown, "Kind not served".to_string()));
                lines.push(self.plain_line(id, item, status, false));
                continue;
            };
            let id = LineId(vec![(slot as u16, item.key.clone())]);
            match self.slots[slot].objects.get(&item.key) {
                Some(object) => self.push_object(&mut lines, id, slot, object),
                None => {
                    let (status, missing) = match self.slots[slot].status_for(&item.key) {
                        WatchStatus::Loading => (None, false),
                        WatchStatus::Failed(_) => (Some((Level::Unknown, "Cannot be read".to_string())), false),
                        WatchStatus::Live => {
                            let state = plancia_helm::live::missing();
                            (Some((state.level, state.word)), true)
                        }
                    };
                    lines.push(self.plain_line(id, item, status, missing));
                }
            }
        }
        crate::sorting::tree(
            &mut lines,
            self.sort,
            |line| usize::from(line.depth),
            Line::sort_key,
            |line| line.name.clone(),
        );
        self.lines = lines;
    }

    /// A line for an object of the manifest the cluster shows nothing of.
    fn plain_line(&self, id: LineId, item: &Item, status: Option<(Level, String)>, missing: bool) -> Line {
        Line {
            id,
            depth: 0,
            toggle: None,
            kind: item.kind.clone(),
            custom: item.slot.is_some_and(|slot| self.slots[slot].kind.custom),
            name: item.key.name.clone(),
            target: (item.group.clone(), item.kind.clone(), item.key.clone()),
            ready: None,
            status,
            restarts: None,
            oom: 0,
            single: false,
            missing,
            container: None,
        }
    }

    /// The children of an object through the relations that roll up, as
    /// `(child slot, key)`, in relation order.
    fn related(&self, slot: usize, object: &DynamicObject) -> Vec<(usize, ObjKey)> {
        let parent = &self.slots[slot];
        let mut found = Vec::new();
        for ((relation, child), index) in parent.relations.iter().zip(&parent.children).zip(&parent.indexes) {
            if let (Some(child), Some(index)) = (child, index) {
                found.extend(index.children(relation, object).into_iter().map(|key| (*child, key)));
            }
        }
        found
    }

    /// The pods under an object: itself, or those its relations lead to.
    fn pods_under<'a>(
        &'a self,
        slot: usize,
        object: &'a Arc<DynamicObject>,
        depth: usize,
        into: &mut Vec<&'a Arc<DynamicObject>>,
    ) {
        if self.slots[slot].is_pod() {
            return into.push(object);
        }
        if depth >= MAX_DEPTH {
            return;
        }
        for (child, key) in self.related(slot, object) {
            if let Some(object) = self.slots[child].objects.get(&key) {
                self.pods_under(child, object, depth + 1, into);
            }
        }
    }

    /// The line of a live object and, when it is open, the lines under it.
    fn push_object(&self, lines: &mut Vec<Line>, id: LineId, slot: usize, object: &Arc<DynamicObject>) {
        let kind = &self.slots[slot].kind;
        let mut pods = Vec::new();
        self.pods_under(slot, object, 0, &mut pods);
        pods.sort_by_key(|pod| ObjKey::of(pod));
        pods.dedup_by_key(|pod| ObjKey::of(pod));
        let mut rollup = Rollup::default();
        for pod in &pods {
            rollup.add_pod(pod);
        }
        let State { ready, level, word } = plancia_helm::live::state(&kind.group, &kind.kind, object, &rollup);
        let restarts = (!pods.is_empty()).then(|| pods.iter().map(|pod| plancia_helm::live::pod_restarts(pod)).sum());
        let depth = id.0.len() - 1;
        let under = self.related(slot, object);
        let opens = depth < MAX_DEPTH && (self.slots[slot].is_pod() || !under.is_empty());
        let open = opens && self.expanded.contains(&id);
        let key = ObjKey::of(object);
        lines.push(Line {
            id: id.clone(),
            depth: depth as u8,
            toggle: opens.then_some(open),
            kind: kind.kind.clone(),
            custom: kind.custom,
            name: key.name.clone(),
            target: (kind.group.clone(), kind.kind.clone(), key.clone()),
            ready,
            status: Some((level, word)),
            restarts,
            oom: rollup.oom,
            single: self.slots[slot].is_pod(),
            missing: false,
            container: None,
        });
        if !open {
            return;
        }
        if self.slots[slot].is_pod() {
            for container in relation::containers(object) {
                lines.push(Line {
                    id: id.child(CONTAINER, ObjKey::new(key.namespace.as_deref(), &container.name)),
                    depth: depth as u8 + 1,
                    toggle: None,
                    kind: if container.init { "Init container" } else { "Container" }.to_string(),
                    custom: false,
                    name: container.name,
                    target: (kind.group.clone(), kind.kind.clone(), key.clone()),
                    ready: Some(if container.ready { "1/1" } else { "0/1" }.to_string()),
                    status: Some((container.level, container.status)),
                    restarts: Some(container.restarts),
                    oom: usize::from(container.oom_killed),
                    single: true,
                    missing: false,
                    container: Some(container.init),
                });
            }
        }
        for (child, key) in under {
            if let Some(object) = self.slots[child].objects.get(&key) {
                self.push_object(lines, id.child(child as u16, key), child, object);
            }
        }
    }
}

/// The slot of `kind`, made with the slots of everything that rolls up
/// into it when it is new.
fn slot_of(slots: &mut Vec<Slot>, catalog: &ApiCatalog, kind: &ResourceKind) -> usize {
    if let Some(at) = slots.iter().position(|slot| slot.kind == *kind) {
        return at;
    }
    let relations: Vec<Relation> = relation::relations(kind).into_iter().filter(|relation| relation.eager).collect();
    let at = slots.len();
    slots.push(Slot {
        kind: kind.clone(),
        children: vec![None; relations.len()],
        indexes: relations.iter().map(|_| None).collect(),
        relations,
        objects: HashMap::new(),
        queries: Vec::new(),
        statuses: Vec::new(),
        dirty: false,
    });
    for index in 0..slots[at].relations.len() {
        let relation = slots[at].relations[index];
        let child = catalog.find(relation.group, relation.kind).cloned();
        slots[at].children[index] = child.map(|child| slot_of(slots, catalog, &child));
    }
    at
}

/// Every slot that rolls up into `slot`, however far down.
fn descendants(slots: &[Slot], slot: usize, into: &mut Vec<usize>) {
    for child in slots[slot].children.iter().flatten() {
        if !into.contains(child) {
            into.push(*child);
            descendants(slots, *child, into);
        }
    }
}

fn want(slots: &mut [Slot], slot: usize, query: Query) {
    if !slots[slot].queries.contains(&query) {
        slots[slot].queries.push(query);
    }
}
