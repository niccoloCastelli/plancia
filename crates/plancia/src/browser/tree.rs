//! The tree inside a list: rows that expand into their related resources.
//!
//! The relation graph of `plancia-core` says which kinds are children of
//! which. This file holds what a list needs to follow it: for every kind
//! that can appear under its rows a [`Slot`] with the objects of that kind
//! the store is asked for, the watches that feed it, and an index per
//! relation. From the rows of the list and the set of open rows it builds
//! the [`Line`]s the table shows, and it rolls the pods under a row up
//! into the row.
//!
//! Watches follow what is on screen: the kinds a list rolls up are watched
//! with the list, in the namespaces chosen for it; every other kind only
//! while a row that leads to it is open, in that row's namespace.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use plancia_core::relation::{self, ChildIndex, Relation, Rollup};
use plancia_core::{
    ApiCatalog, CellValue, DynamicObject, Level, ListView, ObjKey, Query, ResourceKind, ResourceStore, Scope, Update,
    WatchHandle, WatchStatus,
};

use super::{List, combined};

/// The slot number of a line that is a container of a pod, and of one that
/// only says something ("Nothing related"). Neither is an object of a kind.
pub const CONTAINER: u16 = u16::MAX;
pub const NOTE: u16 = u16::MAX - 1;
/// The slot number of a line that is a part of the object it is under and
/// holds some of its children: a listener of a Gateway, with the routes
/// attached to it ([`relation::Part`]).
pub const PART: u16 = u16::MAX - 2;

/// How deep a tree goes. Relations lead in circles (a pod, its ConfigMap,
/// the pods that use it); a line that is one of the objects it is under
/// does not open ([`Again`]), so this only keeps a mistake from running
/// away.
const MAX_DEPTH: usize = 8;

/// The key of the note that says a line shows every namespace.
const EVERYWHERE: &str = "everywhere";

/// What the note under a node says while the namespaces are narrowed.
pub const EVERYWHERE_NOTE: &str = "Shown from all namespaces.";

/// A line that is the same object as one it is under: relations led back
/// to it. It shows, and can be selected, but does not open again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    /// It is the row of the list this tree started from.
    Start,
    /// It is another line on the way down from that row.
    Above,
}

impl Again {
    /// The words that follow the name of the line.
    pub fn words(self) -> &'static str {
        match self {
            Again::Start => "back to start",
            Again::Above => "already shown above",
        }
    }

    /// And the sentence that explains them.
    pub fn explanation(self) -> &'static str {
        match self {
            Again::Start => "Back to start: this is the resource this tree started from, so it does not open again.",
            Again::Above => {
                "Already shown above: this resource is open further up in this tree, so it does not open again."
            }
        }
    }
}

/// Identifies a line of the list: the way from a row of the list down to
/// it, as the slot and the key of every object on the way. The same pod
/// under two parents is two lines.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LineId(Vec<(u16, ObjKey)>);

impl LineId {
    /// A row of the list itself.
    pub fn top(key: ObjKey) -> Self {
        Self(vec![(0, key)])
    }

    pub fn child(&self, slot: u16, key: ObjKey) -> Self {
        let mut path = self.0.clone();
        path.push((slot, key));
        Self(path)
    }

    /// The line this one is under; `None` for a row of the list.
    pub fn parent(&self) -> Option<Self> {
        (self.0.len() > 1).then(|| Self(self.0[..self.0.len() - 1].to_vec()))
    }

    pub fn is_top(&self) -> bool {
        self.0.len() == 1
    }

    /// 0 for a row of the list.
    pub fn depth(&self) -> usize {
        self.0.len() - 1
    }

    pub fn slot(&self) -> u16 {
        self.0.last().map_or(0, |(slot, _)| *slot)
    }

    /// The key of the line's own object (for a container, its name).
    pub fn key(&self) -> &ObjKey {
        &self.0.last().expect("a line id has at least one step").1
    }

    /// The object a line stands for: itself, or for a container its pod.
    fn object_step(&self) -> Option<&(u16, ObjKey)> {
        match self.slot() {
            NOTE => None,
            CONTAINER | PART => self.0.iter().rev().nth(1),
            _ => self.0.last(),
        }
    }
}

impl std::ops::Deref for LineId {
    type Target = ObjKey;

    fn deref(&self) -> &ObjKey {
        self.key()
    }
}

impl PartialEq<ObjKey> for LineId {
    fn eq(&self, other: &ObjKey) -> bool {
        self.is_top() && self.key() == other
    }
}

/// The objects of one kind that can appear under the rows of a list.
/// Slot 0 is the kind of the list itself; its objects are the rows.
#[derive(Debug)]
pub struct Slot {
    pub kind: ResourceKind,
    pub view: ListView,
    /// The children objects of this kind have, and for each the slot of
    /// the child kind; `None` when the cluster does not serve it.
    relations: Vec<Relation>,
    children: Vec<Option<usize>>,
    /// The index of each relation, over the objects of its child slot.
    indexes: Vec<Option<ChildIndex>>,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    /// What is watched for this slot; `None` while nothing on screen
    /// leads to it.
    scope: Option<Scope>,
    statuses: Vec<WatchStatus>,
    /// Watches beside those of `scope`, of every namespace: the pods of
    /// each open node while the namespaces are narrowed. What they bring
    /// is kept whatever its namespace.
    extra: Vec<Query>,
    extra_statuses: Vec<WatchStatus>,
    /// The objects changed since the indexes over them were built.
    dirty: bool,
    handles: Vec<WatchHandle>,
}

impl Slot {
    fn new(kind: ResourceKind) -> Self {
        let view = ListView::for_kind(&kind, &[]);
        let relations = relation::relations(&kind);
        Self {
            children: vec![None; relations.len()],
            indexes: relations.iter().map(|_| None).collect(),
            relations,
            kind,
            view,
            objects: HashMap::new(),
            scope: None,
            statuses: Vec::new(),
            extra: Vec::new(),
            extra_statuses: Vec::new(),
            dirty: false,
            handles: Vec::new(),
        }
    }

    /// The relation whose children are found in every namespace, and the
    /// slot of their kind, when that kind lives in namespaces.
    fn everywhere(&self, slots: &[Slot]) -> Option<(&'static str, usize)> {
        self.relations.iter().zip(&self.children).find_map(|(relation, child)| {
            let child = (*child)?;
            slots[child].kind.namespaced.then_some((relation.everywhere?, child))
        })
    }

    pub(super) fn is_pod(&self) -> bool {
        self.kind.is("", "Pod")
    }

    /// Whether a row of this kind can always be opened: it has containers,
    /// or children that are only known once they are asked for.
    fn opens_blind(&self) -> bool {
        self.is_pod() || self.relations.iter().zip(&self.children).any(|(r, child)| !r.eager && child.is_some())
    }

    /// The worst of the watches behind the relations followed on demand.
    fn status(&self) -> WatchStatus {
        if self.scope.is_none() { WatchStatus::Loading } else { combined(&self.statuses) }
    }
}

/// What a slot is asked to hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Demand {
    /// The namespaces chosen for the list.
    list: bool,
    /// And these, of rows that were opened.
    names: BTreeSet<String>,
    /// Every namespace: what attaches itself to an open row from anywhere.
    all: bool,
}

impl Demand {
    fn covers(&self, other: &Demand) -> bool {
        self.all || (!other.all && (self.list || !other.list) && other.names.is_subset(&self.names))
    }

    fn of(names: impl IntoIterator<Item = String>) -> Self {
        Self { list: false, names: names.into_iter().collect(), all: false }
    }

    fn everywhere() -> Self {
        Self { list: false, names: BTreeSet::new(), all: true }
    }
}

/// A line under a row: a related object, a container, or a note.
#[derive(Debug, Clone)]
pub struct Child {
    pub id: LineId,
    /// `Some(open)` when the line has children.
    pub toggle: Option<bool>,
    /// Its cells under the columns of the list.
    pub cells: Vec<CellValue>,
    /// Its status, when no column shows it: it then follows the name.
    pub trailing: Option<(Level, String)>,
    /// The object went away while the pointer was on the table.
    pub gone: bool,
    /// Pods under it (or itself) with an OOM-killed container.
    pub oom: usize,
    /// What a note says.
    pub note: Option<String>,
    /// An init container, for the tooltip of its icon.
    pub init: bool,
    /// The line is an object it is under: it does not open.
    pub again: Option<Again>,
    /// The line is a part of the object it is under: what it is, in a word.
    pub part: Option<&'static str>,
}

/// One line of the table.
#[derive(Debug, Clone)]
pub enum Line {
    /// A row of the list, by its index among the rows.
    Top(u32),
    Child(Box<Child>),
}

/// A line as the view and the commands need it.
#[derive(Debug, Clone, Copy)]
pub struct LineRef<'a> {
    /// The kind and key of the object the line stands for; a container
    /// stands for its pod.
    pub kind: &'a ResourceKind,
    pub key: &'a ObjKey,
    /// What the line is called: the object's name, or the container's.
    pub name: &'a str,
    pub object: &'a Arc<DynamicObject>,
    /// Whether the line is a row of the list itself.
    pub top: bool,
    /// The line is a container of the pod: its name.
    pub container: Option<&'a str>,
    /// The slot of the object, for looking under it.
    slot: usize,
}

/// How a line shows in the first column.
#[derive(Debug, Clone)]
pub struct LineLook<'a> {
    pub depth: usize,
    pub toggle: Option<bool>,
    pub kind: Option<&'a ResourceKind>,
    /// A container, and whether it is an init container.
    pub container: Option<bool>,
    /// A part of the object above it, in a word: `Listener`.
    pub part: Option<&'static str>,
    pub oom: usize,
    /// The line stands for one pod or container, not for a group of them.
    pub single: bool,
    pub note: Option<&'a str>,
    pub trailing: Option<&'a (Level, String)>,
    /// The line is an object it is under, and so does not open.
    pub again: Option<Again>,
    /// The namespace of a line under a row, when no column of the list
    /// shows it: the pods under a node come from many.
    pub namespace: Option<&'a str>,
}

impl List {
    /// One slot for the list's kind and one for every kind its relations
    /// can reach. Nothing is watched yet.
    pub(super) fn make_slots(kind: &ResourceKind, view: &ListView, catalog: &ApiCatalog) -> Vec<Slot> {
        let mut first = Slot::new(kind.clone());
        first.view = view.clone();
        let mut slots = vec![first];
        let mut at = 0;
        while at < slots.len() {
            for index in 0..slots[at].relations.len() {
                let relation = slots[at].relations[index];
                let found = slots.iter().skip(1).position(|slot| slot.kind.is(relation.group, relation.kind));
                let child = match found {
                    Some(position) => Some(position + 1),
                    None => catalog.find(relation.group, relation.kind).map(|kind| {
                        slots.push(Slot::new(kind.clone()));
                        slots.len() - 1
                    }),
                };
                slots[at].children[index] = child;
            }
            at += 1;
        }
        slots
    }

    /// Whether the rows of this list can expand: its first column then
    /// shows chevrons and the icons of the kinds.
    pub fn is_tree(&self) -> bool {
        let slot = &self.slots[0];
        slot.is_pod() || slot.children.iter().any(Option::is_some)
    }

    /// Bring the watches in line with what is on screen: the kinds the
    /// list rolls up, and the kinds the open rows lead to.
    pub(super) fn sync_watches(&mut self, store: &ResourceStore) {
        let mut wants: Vec<Option<Demand>> = vec![None; self.slots.len()];
        let mut extras: Vec<Vec<Query>> = vec![Vec::new(); self.slots.len()];
        let listed = Demand { list: true, names: BTreeSet::new(), all: false };
        for (relation, child) in self.slots[0].relations.iter().zip(&self.slots[0].children) {
            if let (true, Some(child)) = (relation.eager || relation.listed, child) {
                self.demand(&mut wants, *child, &listed);
            }
        }
        // An open line under a closed one shows nothing and asks for nothing.
        let shown = |id: &LineId| {
            let mut up = id.parent();
            while let Some(parent) = up {
                if !self.expanded.contains(&parent) {
                    return false;
                }
                up = parent.parent();
            }
            true
        };
        for id in self.expanded.iter().filter(|id| shown(id)) {
            let slot = id.slot() as usize;
            let Some(parent) = self.slots.get(slot) else { continue };
            // What an open line holds in every namespace is asked for by
            // itself while the namespaces are narrowed: the server picks
            // the pods of that one node.
            if let Some((field, child)) = parent.everywhere(&self.slots).filter(|_| self.narrowed()) {
                let query = Query::with_field(self.slots[child].kind.clone(), &format!("{field}={}", id.key().name));
                if !extras[child].contains(&query) {
                    extras[child].push(query);
                }
            }
            for (relation, child) in parent.relations.iter().zip(&parent.children) {
                let Some(child) = *child else { continue };
                // What a kind rolls up is asked for with the kind itself.
                if relation.eager {
                    continue;
                }
                let demand = if !self.slots[child].kind.namespaced {
                    listed.clone()
                } else if parent.kind.is("", "Namespace") {
                    Demand::of([id.key().name.clone()])
                } else if !relation.reach.is_own() {
                    // Children that live elsewhere: in the namespaces the
                    // open object says, or in any.
                    let Some(object) = self.object(slot, id.key()) else { continue };
                    match relation.reach.namespaces(relation, object) {
                        Some(places) if places.is_empty() => continue,
                        Some(places) => Demand::of(places),
                        None => Demand::everywhere(),
                    }
                } else {
                    match &id.key().namespace {
                        Some(namespace) => Demand::of([namespace.clone()]),
                        None => listed.clone(),
                    }
                };
                self.demand(&mut wants, child, &demand);
            }
        }
        for ((slot, want), extra) in self.slots.iter_mut().zip(wants).zip(extras).skip(1) {
            let scope = want.map(|want| {
                let mut namespaces = want.names;
                match (want.list, self.namespaces.is_empty()) {
                    // Every namespace is asked for, or chosen: that covers
                    // the opened rows too.
                    _ if want.all => namespaces.clear(),
                    (true, true) => namespaces.clear(),
                    (true, false) => namespaces.extend(self.namespaces.iter().cloned()),
                    (false, _) => {}
                }
                Scope::new(&slot.kind, &namespaces, slot.view.metadata_only)
            });
            if scope == slot.scope && extra == slot.extra {
                continue;
            }
            // The new watches are taken before the old ones are let go, so
            // one that both use keeps running.
            let queries = scope.iter().flat_map(|scope| &scope.queries).chain(&extra);
            let handles: Vec<WatchHandle> = queries.map(|query| store.subscribe(query.clone())).collect();
            slot.objects.clear();
            slot.statuses.clear();
            slot.extra_statuses.clear();
            for query in &extra {
                let (objects, status) = store.snapshot(query).unwrap_or((Vec::new(), WatchStatus::Loading));
                slot.extra_statuses.push(status);
                slot.objects.extend(objects.into_iter().map(|object| (ObjKey::of(&object), object)));
            }
            slot.extra = extra;
            for query in scope.iter().flat_map(|scope| &scope.queries) {
                let (objects, status) = store.snapshot(query).unwrap_or((Vec::new(), WatchStatus::Loading));
                slot.statuses.push(status);
                let scope = scope.as_ref().expect("a query comes from a scope");
                for object in objects.into_iter().filter(|o| scope.keeps(o.metadata.namespace.as_deref())) {
                    slot.objects.insert(ObjKey::of(&object), object);
                }
            }
            slot.handles = handles;
            slot.scope = scope;
            slot.dirty = true;
            self.rollup_dirty = true;
        }
    }

    /// Ask for `slot` to hold `demand`, and with it the kinds it rolls up.
    fn demand(&self, wants: &mut [Option<Demand>], slot: usize, demand: &Demand) {
        match &mut wants[slot] {
            Some(have) if have.covers(demand) => return,
            Some(have) => {
                have.list |= demand.list;
                have.all |= demand.all;
                have.names.extend(demand.names.iter().cloned());
            }
            none => *none = Some(demand.clone()),
        }
        for (relation, child) in self.slots[slot].relations.iter().zip(&self.slots[slot].children) {
            if let (true, Some(child)) = (relation.eager, child) {
                self.demand(wants, *child, demand);
            }
        }
    }

    /// Merge a batch into the slots it feeds. Returns whether it fed any.
    pub(super) fn apply_related(&mut self, update: &Update) -> bool {
        let mut fed = false;
        for slot in self.slots.iter_mut().skip(1) {
            let listed = slot.scope.as_ref().and_then(|scope| scope.queries.iter().position(|q| *q == update.query));
            let beside = slot.extra.iter().position(|query| *query == update.query);
            if listed.is_none() && beside.is_none() {
                continue;
            }
            fed = true;
            // Only what the scope's own watches bring is held to its namespaces.
            let keeps = |namespace: Option<&str>| match (&slot.scope, beside) {
                (Some(scope), None) => scope.keeps(namespace),
                _ => true,
            };
            for object in &update.applied {
                if keeps(object.metadata.namespace.as_deref()) {
                    slot.objects.insert(ObjKey::of(object), object.clone());
                }
            }
            for key in &update.deleted {
                slot.objects.remove(key);
            }
            if let Some(status) = &update.status {
                if let Some(at) = listed {
                    slot.statuses[at] = status.clone();
                }
                if let Some(at) = beside {
                    slot.extra_statuses[at] = status.clone();
                }
            }
            slot.dirty = true;
        }
        self.rollup_dirty |= fed;
        fed
    }

    /// Bring the indexes and the roll-ups up to date with the objects.
    pub(super) fn settle(&mut self) {
        let changed: Vec<bool> = self.slots.iter().map(|slot| slot.dirty).collect();
        for parent in 0..self.slots.len() {
            for index in 0..self.slots[parent].relations.len() {
                let Some(child) = self.slots[parent].children[index] else { continue };
                if !changed[child] {
                    continue;
                }
                let relation = self.slots[parent].relations[index];
                let watched = self.slots[child].scope.is_some() || !self.slots[child].extra.is_empty();
                let built = watched.then(|| {
                    ChildIndex::build(
                        &relation,
                        self.slots[parent].kind.namespaced,
                        self.slots[child].kind.namespaced,
                        self.slots[child].objects.values(),
                    )
                });
                self.slots[parent].indexes[index] = built;
            }
        }
        for slot in &mut self.slots {
            slot.dirty = false;
        }
        if !std::mem::take(&mut self.rollup_dirty) {
            return;
        }
        // A list of pods has nothing under its rows to roll up: what a
        // pod says of itself is read when it arrives.
        let (column, problems_in) = (self.view.rollup_column(), self.view.problems_in);
        let endpoints = self.view.endpoints_column();
        if column.is_none() && problems_in.is_none() && endpoints.is_none() {
            return;
        }
        for at in 0..self.rows.len() {
            if let Some(column) = endpoints {
                let cell = self.endpoints_cell(&self.rows[at].object);
                self.rows[at].cells[column] = cell;
            }
            let rollup = self.rollup(0, &self.rows[at].object);
            // A workload's own status gives way to a problem of its pods.
            let status = problems_in.map(|column| {
                (column, rollup.problem().unwrap_or_else(|| self.view.cells(&self.rows[at].object).swap_remove(column)))
            });
            let row = &mut self.rows[at];
            row.oom = rollup.oom;
            if let Some(column) = column {
                row.cells[column] = rollup.cell();
            }
            if let Some((column, status)) = status {
                row.cells[column] = status;
            }
        }
    }

    /// What the Endpoints column says of a Service of the list: how many
    /// of its endpoints are ready, read from its EndpointSlices, which are
    /// watched with the list. Empty until they are all read, so that no
    /// Service is flagged for a slice that is still on its way.
    fn endpoints_cell(&self, service: &DynamicObject) -> CellValue {
        let parent = &self.slots[0];
        let listed = parent.relations.iter().zip(&parent.children).zip(&parent.indexes).find(|((r, _), _)| r.listed);
        let Some(((relation, Some(child)), Some(index))) = listed else { return CellValue::Empty };
        if self.slots[*child].status() != WatchStatus::Live {
            return CellValue::Empty;
        }
        let keys = index.children(relation, service);
        let slices = keys.iter().filter_map(|key| self.slots[*child].objects.get(key)).map(|slice| &**slice);
        plancia_core::traffic::service_endpoints(service, slices)
    }

    /// The object of a slot with this key.
    fn object(&self, slot: usize, key: &ObjKey) -> Option<&Arc<DynamicObject>> {
        match slot {
            0 => self.index.get(key).map(|&at| &self.rows[at].object),
            _ => self.slots.get(slot)?.objects.get(key),
        }
    }

    /// Whether namespaces were chosen for the list: not all of them show.
    fn narrowed(&self) -> bool {
        !self.namespaces.is_empty()
    }

    /// The children of an object through the relations that are indexed,
    /// as `(child slot, key)`, in relation order. With `rolled`, only
    /// those that are rolled up into it: through the eager relations, and
    /// in the namespaces chosen for the list, so that a roll-up says the
    /// same whether its line is open or not. Without, everything that
    /// shows under it, which for a node is its pods of every namespace.
    fn related(&self, slot: usize, object: &DynamicObject, rolled: bool) -> Vec<(usize, ObjKey)> {
        let parent = &self.slots[slot];
        let mut found = Vec::new();
        for ((relation, child), index) in parent.relations.iter().zip(&parent.children).zip(&parent.indexes) {
            if let (Some(child), Some(index)) = (child, index)
                && (relation.eager || !rolled)
            {
                let chosen = |key: &ObjKey| {
                    !rolled
                        || !self.narrowed()
                        || relation.everywhere.is_none()
                        || key.namespace.as_ref().is_none_or(|namespace| self.namespaces.contains(namespace))
                };
                let children = index.children(relation, object).into_iter().filter(chosen);
                found.extend(children.map(|key| (*child, key)));
            }
        }
        found
    }

    /// Whether a line is one of the objects on the way down to it: the
    /// same kind and key as the row its tree started from, or as another
    /// line it is under. `path` is the line it would be put under.
    fn again(&self, path: &LineId, slot: usize, key: &ObjKey) -> Option<Again> {
        let kind = &self.slots.get(slot)?.kind;
        let same = |(above, held): &(u16, ObjKey)| {
            held == key && self.slots.get(*above as usize).is_some_and(|above| &above.kind == kind)
        };
        match path.0.iter().position(same)? {
            0 => Some(Again::Start),
            _ => Some(Again::Above),
        }
    }

    /// How the pods under an object stand: the pod itself, or the pods its
    /// eager relations lead to.
    fn rollup(&self, slot: usize, object: &DynamicObject) -> Rollup {
        let mut rollup = Rollup::default();
        self.roll(slot, object, 0, &mut rollup);
        rollup
    }

    fn roll(&self, slot: usize, object: &DynamicObject, depth: usize, into: &mut Rollup) {
        if self.slots[slot].is_pod() {
            return into.add_pod(object);
        }
        if depth >= MAX_DEPTH {
            return;
        }
        for (child, key) in self.related(slot, object, true) {
            if let Some(object) = self.object(child, &key) {
                self.roll(child, object, depth + 1, into);
            }
        }
    }

    /// The containers whose logs belong to a line: the container itself,
    /// those of the pod, or those of every pod under the object.
    pub fn log_sources(&self, line: &LineRef<'_>) -> Vec<super::logs::Source> {
        let mut pods = Vec::new();
        self.pods_under(line.slot, line.object, 0, &mut pods);
        pods.sort_by_key(|pod| ObjKey::of(pod));
        pods.dedup_by_key(|pod| ObjKey::of(pod));
        pods.iter()
            .flat_map(|pod| {
                let key = ObjKey::of(pod);
                relation::containers(pod).into_iter().map(move |container| (key.clone(), container.name))
            })
            .filter(|(_, name)| line.container.is_none_or(|only| only == name))
            .map(|(pod, container)| super::logs::Source { pod, container })
            .collect()
    }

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
        for (child, key) in self.related(slot, object, true) {
            if let Some(object) = self.object(child, &key) {
                self.pods_under(child, object, depth + 1, into);
            }
        }
    }

    /// The pods under a row of the list, through the relations that are
    /// watched with it: the pods of a node, of a workload.
    pub fn pods_of_row(&self, key: &ObjKey) -> Vec<&DynamicObject> {
        let mut pods = Vec::new();
        if let Some(object) = self.object(0, key) {
            self.pods_under(0, object, 0, &mut pods);
        }
        pods.into_iter().map(|pod| &**pod).collect()
    }

    /// Whether an object can be opened. While the namespaces are narrowed
    /// a node always can: what it holds in the others is only known once
    /// it is asked for.
    fn opens(&self, slot: usize, object: &DynamicObject) -> bool {
        let parent = &self.slots[slot];
        parent.opens_blind()
            || (self.narrowed() && parent.everywhere(&self.slots).is_some())
            || !self.related(slot, object, true).is_empty()
    }

    /// The note at the head of what a line holds in every namespace,
    /// while the namespaces are narrowed: that the choice does not apply
    /// here, or why only the chosen ones show.
    fn everywhere_note(&self, id: &LineId, slot: usize) -> Option<Child> {
        let (field, child) = self.slots[slot].everywhere(&self.slots).filter(|_| self.narrowed())?;
        let held = &self.slots[child];
        let wanted = format!("{field}={}", id.key().name);
        let at = held.extra.iter().position(|query| query.fields.as_deref() == Some(wanted.as_str()));
        let note = match at.and_then(|at| held.extra_statuses.get(at)) {
            Some(WatchStatus::Live) => EVERYWHERE_NOTE.to_string(),
            Some(WatchStatus::Failed(error)) => {
                format!("Only the chosen namespaces show. {}", plancia_ui::widget::sentence(error.clone()))
            }
            Some(WatchStatus::Loading) | None => "Reading every namespace\u{2026}".to_string(),
        };
        Some(self.note_line(id, EVERYWHERE, note))
    }

    /// The note at the head of what a line holds beyond its own
    /// namespace, while the namespaces are narrowed: the routes of a
    /// Gateway and what they lead to, what reads a Flux source, what a
    /// Kustomization applied. They show wherever they live, and the note
    /// says so in the words of the note under a node.
    fn reach_note(&self, id: &LineId, slot: usize, object: &DynamicObject) -> Option<Child> {
        if !self.narrowed() || id.slot() == PART {
            return None;
        }
        let parent = &self.slots[slot];
        let beyond: Vec<usize> = parent
            .relations
            .iter()
            .zip(&parent.children)
            .filter(|(relation, _)| !relation.reach.is_own() && relation.asks(object))
            .filter_map(|(_, child)| *child)
            .filter(|child| self.slots[*child].kind.namespaced)
            .collect();
        if beyond.is_empty() {
            return None;
        }
        let statuses: Vec<WatchStatus> = beyond.iter().map(|child| self.slots[*child].status()).collect();
        let note = match combined(&statuses) {
            WatchStatus::Live => EVERYWHERE_NOTE.to_string(),
            WatchStatus::Failed(error) => {
                format!("Only what could be read shows. {}", plancia_ui::widget::sentence(error))
            }
            WatchStatus::Loading => "Reading every namespace\u{2026}".to_string(),
        };
        Some(self.note_line(id, EVERYWHERE, note))
    }

    /// A line that only says something.
    fn note_line(&self, parent: &LineId, name: &str, note: String) -> Child {
        Child {
            id: parent.child(NOTE, ObjKey::new(None, name)),
            toggle: None,
            cells: vec![CellValue::Empty; self.view.columns.len()],
            trailing: None,
            gone: false,
            oom: 0,
            note: Some(note),
            init: false,
            again: None,
            part: None,
        }
    }

    /// The lines under an open object, in the order they show: containers,
    /// then the children of each relation, sorted like the list.
    fn children_of(&self, id: &LineId, slot: usize, object: &DynamicObject) -> Vec<Child> {
        let mut lines = Vec::new();
        if self.slots[slot].is_pod() {
            lines.extend(relation::containers(object).iter().map(|container| self.container_line(id, container)));
        }
        let mut found = self.related(slot, object, false);
        let kind = &self.slots[slot].kind;
        if id.slot() == PART {
            // Under a part: the children of the object that belong to it.
            let part = &id.key().name;
            found.retain(|(child, key)| {
                self.object(*child, key).is_some_and(|held| relation::in_part(kind, object, part, held))
            });
        } else {
            // An object with parts shows them, and its children under them.
            let parts = relation::parts(kind, object);
            if !parts.is_empty() {
                let mut lines: Vec<Child> = self.reach_note(id, slot, object).into_iter().collect();
                lines.extend(parts.iter().map(|part| self.part_line(id, part, kind, object, &found)));
                return lines;
            }
        }
        // A relation's children stay together; inside it they are sorted.
        let mut start = 0;
        while start < found.len() {
            let child = found[start].0;
            let end = start + found[start..].iter().take_while(|(slot, _)| *slot == child).count();
            let mut group: Vec<Child> = found[start..end]
                .iter()
                .filter_map(|(child, key)| Some(self.object_line(id, *child, key.clone(), self.object(*child, key)?)))
                .collect();
            group.sort_by(|a, b| self.compare_cells(&a.cells, &b.cells).then_with(|| a.id.cmp(&b.id)));
            lines.extend(group);
            start = end;
        }
        let everywhere = self.everywhere_note(id, slot).or_else(|| self.reach_note(id, slot, object));
        if lines.is_empty() {
            // Nothing to show: say whether that is all, or not known yet.
            // A relation that names nothing here was not asked for.
            let asked =
                self.slots[slot].relations.iter().zip(&self.slots[slot].children).filter(|(r, _)| r.asks(object));
            let statuses: Vec<WatchStatus> =
                asked.filter_map(|(_, child)| child.map(|child| self.slots[child].status())).collect();
            let note = match combined(&statuses) {
                WatchStatus::Loading => "Loading\u{2026}".to_string(),
                WatchStatus::Failed(error) => plancia_ui::widget::sentence(error),
                WatchStatus::Live => "Nothing related".to_string(),
            };
            // While every namespace is still being read, its note says so.
            let reading = everywhere.as_ref().is_some_and(|note| note.note.as_deref() != Some(EVERYWHERE_NOTE));
            if !reading {
                lines.push(self.note_line(id, "", note));
            }
        }
        if let Some(note) = everywhere {
            lines.insert(0, note);
        }
        lines
    }

    /// Put a status where the columns of the list can show it: under the
    /// roll-up column when that is free, else after the name.
    fn place_status(&self, cells: &mut [CellValue], status: Option<(Level, String)>) -> Option<(Level, String)> {
        if cells.iter().skip(1).any(|cell| matches!(cell, CellValue::Status { .. })) {
            return None;
        }
        let (level, label) = status?;
        let named = self.view.columns.iter().position(|column| column.title == "Status");
        match named.or(self.view.rollup_column()) {
            Some(column) if cells[column] == CellValue::Empty => {
                cells[column] = CellValue::Status { label, level };
                None
            }
            _ => Some((level, label)),
        }
    }

    fn object_line(&self, parent: &LineId, slot: usize, key: ObjKey, object: &DynamicObject) -> Child {
        let view = &self.slots[slot].view;
        let mut cells = view.cells_under(&self.view, object);
        let rollup = self.rollup(slot, object);
        // What the object says of itself: how its pods stand, or its status.
        let own = match rollup.cell() {
            CellValue::Status { label, level } if !self.slots[slot].is_pod() => Some((level, label)),
            _ => view.cells(object).into_iter().find_map(|cell| match cell {
                CellValue::Status { label, level } => Some((level, label)),
                _ => None,
            }),
        };
        // A workload under a row says what is wrong with its pods, as in
        // its own list.
        if let (Some(column), Some(problem)) = (view.problems_in, rollup.problem())
            && let Some(at) = self.view.columns.iter().position(|c| c.title == view.columns[column].title)
        {
            cells[at] = problem;
        }
        if let (Some(column), Some(_), Some((level, label))) = (self.view.rollup_column(), view.rollup_column(), &own) {
            cells[column] = CellValue::Status { label: label.clone(), level: *level };
        }
        let trailing = self.place_status(&mut cells, own);
        // An object that is already on the way down to this line does not
        // open again: the tree would have no end.
        let again = self.again(parent, slot, &key);
        let id = parent.child(slot as u16, key);
        let opens = again.is_none() && id.depth() < MAX_DEPTH && self.opens(slot, object);
        let toggle = opens.then(|| self.expanded.contains(&id));
        Child { id, toggle, cells, trailing, gone: false, oom: rollup.oom, note: None, init: false, again, part: None }
    }

    /// The line of a part of `object`: what the part says under the
    /// columns of the list, and whether any of `found`, the children of
    /// the object, belong to it.
    fn part_line(
        &self,
        parent: &LineId,
        part: &relation::Part,
        kind: &ResourceKind,
        object: &DynamicObject,
        found: &[(usize, ObjKey)],
    ) -> Child {
        let said = |title: &str| part.cells.iter().find(|(of, _)| *of == title).map(|(_, cell)| cell.clone());
        let mut cells: Vec<CellValue> = self
            .view
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| match index {
                0 => said("Name").unwrap_or_else(|| CellValue::Text(part.name.clone())),
                _ => said(column.title.as_str()).unwrap_or(CellValue::Empty),
            })
            .collect();
        let trailing = self.place_status(&mut cells, part.status.clone());
        let id = parent.child(PART, ObjKey::new(parent.key().namespace.as_deref(), &part.name));
        let holds = found.iter().any(|(child, key)| {
            self.object(*child, key).is_some_and(|held| relation::in_part(kind, object, &part.name, held))
        });
        let toggle = holds.then(|| self.expanded.contains(&id));
        Child {
            id,
            toggle,
            cells,
            trailing,
            gone: false,
            oom: 0,
            note: None,
            init: false,
            again: None,
            part: Some(part.word),
        }
    }

    fn container_line(&self, parent: &LineId, container: &relation::Container) -> Child {
        let mut cells: Vec<CellValue> = self
            .view
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| match column.title.as_str() {
                _ if index == 0 => CellValue::Text(container.name.clone()),
                "Ready" => CellValue::Text(if container.ready { "1/1" } else { "0/1" }.to_string()),
                "Status" => CellValue::Status { label: container.status.clone(), level: container.level },
                "Restarts" => CellValue::Number(container.restarts),
                "Image" | "Images" => CellValue::Text(container.image.clone()),
                "Age" => container.since.map_or(CellValue::Empty, CellValue::Time),
                _ => CellValue::Empty,
            })
            .collect();
        let trailing = self.place_status(&mut cells, Some((container.level, container.status.clone())));
        Child {
            id: parent.child(CONTAINER, ObjKey::new(parent.key().namespace.as_deref(), &container.name)),
            toggle: None,
            cells,
            trailing,
            gone: false,
            oom: usize::from(container.oom_killed),
            note: None,
            init: container.init,
            again: None,
            part: None,
        }
    }

    /// The order of two lines by the sorted column of the list.
    fn compare_cells(&self, a: &[CellValue], b: &[CellValue]) -> std::cmp::Ordering {
        match self.sort {
            Some(sort) => {
                let by_cell = a[sort.column].sort_cmp(&b[sort.column]);
                if sort.descending { by_cell.reverse() } else { by_cell }
            }
            None => std::cmp::Ordering::Equal,
        }
    }

    /// The lines of the table: the rows of the list in order, and under
    /// each open one its children. While `frozen` (the pointer is on the
    /// table) nothing may move: the children of a row that was open stay
    /// as they are, updated in place; one that went away stays, dimmed,
    /// and a new one waits. Returns the lines, how many children wait, and
    /// whether any is shown that is gone.
    pub(super) fn build_lines(&mut self, frozen: bool) -> (Vec<Line>, usize, bool) {
        let mut before: HashMap<LineId, Vec<Child>> = HashMap::new();
        if frozen {
            for line in std::mem::take(&mut self.lines) {
                if let Line::Child(child) = line
                    && let Some(parent) = child.id.parent()
                {
                    before.entry(parent).or_default().push(*child);
                }
            }
        }
        let mut lines = Vec::with_capacity(self.order.len());
        let (mut held, mut stale) = (0, false);
        for &at in &self.order {
            lines.push(Line::Top(at));
            if self.expanded.is_empty() {
                continue;
            }
            let row = &self.rows[at as usize];
            let id = LineId::top(row.key.clone());
            if self.expanded.contains(&id) {
                self.push_children(&mut lines, &id, 0, &row.object, &mut before, &mut held, &mut stale);
            }
        }
        (lines, held, stale)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_children(
        &self,
        lines: &mut Vec<Line>,
        id: &LineId,
        slot: usize,
        object: &DynamicObject,
        before: &mut HashMap<LineId, Vec<Child>>,
        held: &mut usize,
        stale: &mut bool,
    ) {
        let mut fresh = self.children_of(id, slot, object);
        let children = match before.remove(id) {
            // A note makes way for what arrived; real lines keep their place.
            Some(old) if old.iter().any(|child| child.note.is_none()) => {
                let mut kept = Vec::with_capacity(old.len());
                for mut child in old {
                    match fresh.iter().position(|new| new.id == child.id) {
                        Some(at) => kept.push(fresh.swap_remove(at)),
                        None => {
                            child.gone = true;
                            child.toggle = None;
                            *stale = true;
                            kept.push(child);
                        }
                    }
                }
                *held += fresh.iter().filter(|child| child.note.is_none()).count();
                kept
            }
            _ => fresh,
        };
        for child in children {
            let open = child.toggle == Some(true) && !child.gone;
            let (child_id, child_slot) = (child.id.clone(), child.id.slot() as usize);
            lines.push(Line::Child(Box::new(child)));
            if open && child_id.slot() == PART {
                // A part opens into children of the object it is part of.
                self.push_children(lines, &child_id, slot, object, before, held, stale);
            } else if open && let Some(object) = self.object(child_slot, child_id.key()) {
                self.push_children(lines, &child_id, child_slot, object, before, held, stale);
            }
        }
    }

    /// The id of the line at a display position.
    pub fn line_id(&self, position: usize) -> Option<LineId> {
        match self.lines.get(position)? {
            Line::Top(at) => Some(LineId::top(self.rows[*at as usize].key.clone())),
            Line::Child(child) => Some(child.id.clone()),
        }
    }

    /// The cells of the line at a display position, under the columns of
    /// the list's view.
    pub fn line_cells(&self, position: usize) -> &[CellValue] {
        match self.lines.get(position) {
            Some(Line::Top(at)) => &self.rows[*at as usize].cells,
            Some(Line::Child(child)) => &child.cells,
            None => &[],
        }
    }

    /// How the line at a display position shows in the first column.
    pub fn line_look(&self, position: usize) -> Option<LineLook<'_>> {
        Some(match self.lines.get(position)? {
            Line::Top(at) => {
                let row = &self.rows[*at as usize];
                let opens = self.opens(0, &row.object) && !self.gone.contains(&row.key);
                LineLook {
                    depth: 0,
                    toggle: opens.then(|| self.expanded.contains(&LineId::top(row.key.clone()))),
                    kind: Some(&self.kind),
                    container: None,
                    part: None,
                    oom: row.oom,
                    single: self.slots[0].is_pod(),
                    note: None,
                    trailing: None,
                    again: None,
                    namespace: None,
                }
            }
            Line::Child(child) => {
                let slot = child.id.slot();
                LineLook {
                    depth: child.id.depth(),
                    toggle: child.toggle,
                    kind: self.slots.get(slot as usize).map(|slot| &slot.kind),
                    container: (slot == CONTAINER).then_some(child.init),
                    part: child.part,
                    oom: child.oom,
                    single: slot == CONTAINER || self.slots.get(slot as usize).is_some_and(Slot::is_pod),
                    note: child.note.as_deref(),
                    trailing: child.trailing.as_ref(),
                    again: child.again,
                    namespace: child.id.key().namespace.as_deref().filter(|_| {
                        let object = slot != CONTAINER && slot != NOTE && slot != PART;
                        let shown = |column: &plancia_core::view::ColumnDef| {
                            matches!(column.source, plancia_core::view::Source::Namespace)
                        };
                        object && !self.view.columns.iter().any(shown)
                    }),
                }
            }
        })
    }

    /// What a line stands for, if it stands for an object that exists.
    pub fn resolve<'a>(&'a self, id: &'a LineId) -> Option<LineRef<'a>> {
        let (slot, key) = id.object_step()?;
        let slot = *slot as usize;
        let object = self.object(slot, key)?;
        let container = (id.slot() == CONTAINER).then(|| id.key().name.as_str());
        Some(LineRef {
            kind: &self.slots.get(slot)?.kind,
            key,
            name: &id.key().name,
            object,
            top: id.is_top(),
            container,
            slot,
        })
    }

    /// The object of `kind` with this key, if the list holds it: a row or
    /// something under one.
    #[cfg(test)]
    pub fn find(&self, kind: &ResourceKind, key: &ObjKey) -> Option<&Arc<DynamicObject>> {
        let slot = self.slots.iter().position(|slot| &slot.kind == kind)?;
        self.object(slot, key).or_else(|| self.slots.iter().skip(1).find(|s| &s.kind == kind)?.objects.get(key))
    }

    /// The view of a kind that appears in this list.
    pub fn view_of(&self, kind: &ResourceKind) -> Option<&ListView> {
        self.slots.iter().find(|slot| &slot.kind == kind).map(|slot| &slot.view)
    }

    /// Open or close a line. The caller brings the watches and the lines
    /// up to date.
    pub(super) fn toggle(&mut self, id: LineId) {
        if self.expanded.remove(&id) {
            return;
        }
        // A line that is an object it is under never opens, whoever asks.
        let repeats = id.parent().is_some_and(|parent| self.again(&parent, id.slot() as usize, id.key()).is_some());
        if !repeats {
            self.expanded.insert(id);
        }
    }

    /// Whether the line at a position has children and is open, or closed.
    pub fn toggle_at(&self, position: usize) -> Option<bool> {
        self.line_look(position)?.toggle
    }

    /// The watches that feed the kinds under the rows, for diagnostics
    /// and tests: `(kind, namespace)` of each.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn related_watches(&self) -> Vec<(&str, Option<&str>)> {
        self.slots
            .iter()
            .skip(1)
            .flat_map(|slot| slot.scope.iter().flat_map(|scope| &scope.queries).chain(&slot.extra))
            .map(|query| (query.kind.kind.as_str(), query.namespace.as_deref().or(query.fields.as_deref())))
            .collect()
    }
}
