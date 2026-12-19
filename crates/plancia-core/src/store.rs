//! The resource store: live lists of any kind, watched on demand.
//!
//! - A watch starts when the first [`WatchHandle`] for a [`Query`] is
//!   taken and stops a grace period after the last one is dropped, so the
//!   app only watches what is on screen, and going back to a list within
//!   the grace period is instant.
//! - Objects are [`DynamicObject`]s whatever the kind; lists whose columns
//!   only need metadata use a metadata-only watch.
//! - Changes are merged in the store and handed out in batches, at most one
//!   per [`StoreOptions::batch_interval`], through [`ResourceStore::updates`].
//!   A rollout of hundreds of pods becomes a handful of batches, not
//!   hundreds of redraws.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use futures::stream::{BoxStream, Stream, StreamExt};
use kube::api::{Api, DynamicObject, TypeMeta};
use kube::core::PartialObjectMeta;
use kube::runtime::WatchStreamExt;
use kube::runtime::watcher::{self, Event, watcher};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::task::AbortHandle;

use crate::discovery::ResourceKind;
use crate::object::ObjKey;
use crate::session::describe;

/// Timing of the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreOptions {
    /// How long a watch nobody uses is kept before it is stopped.
    pub grace: Duration,
    /// The shortest time between two batches of updates.
    pub batch_interval: Duration,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self { grace: Duration::from_secs(30), batch_interval: Duration::from_millis(100) }
    }
}

/// What to watch: a kind, in one namespace or all of them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Query {
    pub kind: ResourceKind,
    /// `None` for every namespace; ignored for cluster-scoped kinds.
    pub namespace: Option<String>,
    /// Ask the server for metadata only. The objects then have no `spec`
    /// or `status`; fetch one in full with [`crate::ClusterSession::fetch`].
    pub metadata_only: bool,
}

impl Query {
    pub fn new(kind: ResourceKind, namespace: Option<String>, metadata_only: bool) -> Self {
        let namespace = namespace.filter(|_| kind.namespaced);
        Self { kind, namespace, metadata_only }
    }
}

/// The most namespaces watched one by one. A choice of more is served by
/// one watch of every namespace, filtered by the caller.
pub const MAX_NAMESPACE_WATCHES: usize = 5;

/// How a choice of namespaces is watched: which queries to subscribe to,
/// and which namespaces to keep from what they return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub queries: Vec<Query>,
    /// `Some` when the queries return more than was chosen: keep only the
    /// objects in these namespaces.
    pub only: Option<BTreeSet<String>>,
}

impl Scope {
    /// The watches for `kind` in the chosen `namespaces`; none chosen
    /// means all of them, and a cluster-scoped kind ignores the choice.
    ///
    /// Up to [`MAX_NAMESPACE_WATCHES`] namespaces get a watch each, so the
    /// server does the filtering and a user who may only read those
    /// namespaces is served. Beyond that, one watch of all namespaces is
    /// cheaper than many connections, and the filtering is done here.
    pub fn new(kind: &ResourceKind, namespaces: &BTreeSet<String>, metadata_only: bool) -> Self {
        if !kind.namespaced || namespaces.is_empty() {
            return Self { queries: vec![Query::new(kind.clone(), None, metadata_only)], only: None };
        }
        if namespaces.len() <= MAX_NAMESPACE_WATCHES {
            let queries =
                namespaces.iter().map(|ns| Query::new(kind.clone(), Some(ns.clone()), metadata_only)).collect();
            return Self { queries, only: None };
        }
        Self { queries: vec![Query::new(kind.clone(), None, metadata_only)], only: Some(namespaces.clone()) }
    }

    /// Whether an object in `namespace` belongs to the choice.
    pub fn keeps(&self, namespace: Option<&str>) -> bool {
        match (&self.only, namespace) {
            (Some(only), Some(namespace)) => only.contains(namespace),
            _ => true,
        }
    }
}

/// Where a watch stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchStatus {
    /// The first list has not finished.
    Loading,
    /// The list is complete and changes are streaming in.
    Live,
    /// The last attempt failed; the store keeps what it has and retries
    /// with a backoff. The text is a sentence for the user.
    Failed(String),
}

/// The changes to one watched list since the previous batch.
#[derive(Debug, Clone)]
pub struct Update {
    pub query: Query,
    /// Objects that were added or changed, in their latest state.
    pub applied: Vec<Arc<DynamicObject>>,
    pub deleted: Vec<ObjKey>,
    /// Set when the status changed.
    pub status: Option<WatchStatus>,
    /// A list from the server was completed in this batch: the first one,
    /// or the one a [`ResourceStore::refresh`] asked for.
    pub listed: bool,
}

/// A watch as the store sees it, for diagnostics and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchInfo {
    pub query: Query,
    pub subscribers: usize,
    pub objects: usize,
    pub status: WatchStatus,
}

/// Keeps a watch alive. Dropping the last handle of a query starts the
/// grace period after which the watch stops.
#[derive(Debug)]
pub struct WatchHandle {
    inner: Weak<Inner>,
    query: Query,
}

impl WatchHandle {
    pub fn query(&self) -> &Query {
        &self.query
    }
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            release(&inner, &self.query);
        }
    }
}

/// The store of one cluster session. Cloning shares it; dropping the last
/// clone (and the [`ResourceStore::updates`] stream) stops every watch.
#[derive(Clone)]
pub struct ResourceStore {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for ResourceStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResourceStore").field("watches", &self.watches().len()).finish_non_exhaustive()
    }
}

struct Inner {
    client: kube::Client,
    runtime: Handle,
    options: StoreOptions,
    state: Mutex<State>,
    changed: Notify,
}

#[derive(Default)]
struct State {
    watches: HashMap<Query, Watch>,
    pending: HashMap<Query, Pending>,
}

struct Watch {
    subscribers: usize,
    /// Bumped whenever the subscriber count changes, so a grace timer can
    /// tell whether it is still the latest one.
    generation: u64,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    status: WatchStatus,
    /// The keys seen since the watch (re)started its list; `None` once the
    /// list is complete.
    listing: Option<HashSet<ObjKey>>,
    task: AbortHandle,
}

#[derive(Default)]
struct Pending {
    /// `Some` for applied, `None` for deleted; the latest change of a key wins.
    changes: HashMap<ObjKey, Option<Arc<DynamicObject>>>,
    status: Option<WatchStatus>,
    listed: bool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        for watch in state.watches.values() {
            watch.task.abort();
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl ResourceStore {
    /// A store for `client`. `runtime` runs the watches; pass the handle of
    /// the tokio runtime the client was made on.
    pub fn new(client: kube::Client, runtime: Handle, options: StoreOptions) -> Self {
        Self {
            inner: Arc::new(Inner {
                client,
                runtime,
                options,
                state: Mutex::new(State::default()),
                changed: Notify::new(),
            }),
        }
    }

    /// Use the list `query` describes: starts its watch unless one is
    /// already running. The caller reads what the store has with
    /// [`ResourceStore::snapshot`] and then follows [`ResourceStore::updates`].
    pub fn subscribe(&self, query: Query) -> WatchHandle {
        let mut state = self.inner.lock();
        match state.watches.get_mut(&query) {
            Some(watch) => {
                watch.subscribers += 1;
                watch.generation += 1;
            }
            None => {
                let task = self.inner.runtime.spawn(run_watch(
                    Arc::downgrade(&self.inner),
                    self.inner.client.clone(),
                    query.clone(),
                ));
                state.watches.insert(
                    query.clone(),
                    Watch {
                        subscribers: 1,
                        generation: 0,
                        objects: HashMap::new(),
                        status: WatchStatus::Loading,
                        listing: None,
                        task: task.abort_handle(),
                    },
                );
            }
        }
        WatchHandle { inner: Arc::downgrade(&self.inner), query }
    }

    /// List `query` from the server again, keeping what the store holds
    /// meanwhile: the watch starts over, and once the new list is complete
    /// whatever it no longer has is reported as deleted. Does nothing when
    /// the query is not being watched.
    pub fn refresh(&self, query: &Query) {
        let mut state = self.inner.lock();
        let Some(watch) = state.watches.get_mut(query) else { return };
        watch.task.abort();
        watch.listing = None;
        watch.task = self
            .inner
            .runtime
            .spawn(run_watch(Arc::downgrade(&self.inner), self.inner.client.clone(), query.clone()))
            .abort_handle();
    }

    /// Everything the store holds for `query` right now, and the status of
    /// its watch. `None` when the query is not being watched.
    pub fn snapshot(&self, query: &Query) -> Option<(Vec<Arc<DynamicObject>>, WatchStatus)> {
        let state = self.inner.lock();
        let watch = state.watches.get(query)?;
        Some((watch.objects.values().cloned().collect(), watch.status.clone()))
    }

    /// How many objects of a watched list are in a namespace `keep`
    /// accepts, and the status of its watch, without copying the list.
    /// `None` when the query is not being watched.
    pub fn count(&self, query: &Query, keep: impl Fn(Option<&str>) -> bool) -> Option<(usize, WatchStatus)> {
        let state = self.inner.lock();
        let watch = state.watches.get(query)?;
        let count = watch.objects.keys().filter(|key| keep(key.namespace.as_deref())).count();
        Some((count, watch.status.clone()))
    }

    /// One object of a watched list.
    pub fn get(&self, query: &Query, key: &ObjKey) -> Option<Arc<DynamicObject>> {
        self.inner.lock().watches.get(query)?.objects.get(key).cloned()
    }

    /// The running watches, including those in their grace period.
    pub fn watches(&self) -> Vec<WatchInfo> {
        let state = self.inner.lock();
        state
            .watches
            .iter()
            .map(|(query, watch)| WatchInfo {
                query: query.clone(),
                subscribers: watch.subscribers,
                objects: watch.objects.len(),
                status: watch.status.clone(),
            })
            .collect()
    }

    /// The changes of every watched list, in batches: after the first
    /// change the store waits for [`StoreOptions::batch_interval`], then
    /// yields everything that happened meanwhile, merged per object. Meant
    /// for a single consumer; the stream never ends.
    pub fn updates(&self) -> impl Stream<Item = Vec<Update>> + Send + 'static + use<> {
        futures::stream::unfold(self.inner.clone(), |inner| async move {
            loop {
                // Changes left behind by an earlier stream that was dropped
                // mid-batch must not wait for the next change to be noticed.
                if inner.lock().pending.is_empty() {
                    inner.changed.notified().await;
                }
                tokio::time::sleep(inner.options.batch_interval).await;
                let batch = take_pending(&inner);
                if !batch.is_empty() {
                    return Some((batch, inner));
                }
            }
        })
    }
}

fn take_pending(inner: &Inner) -> Vec<Update> {
    let mut state = inner.lock();
    std::mem::take(&mut state.pending)
        .into_iter()
        .map(|(query, pending)| {
            let mut update = Update {
                query,
                applied: Vec::new(),
                deleted: Vec::new(),
                status: pending.status,
                listed: pending.listed,
            };
            for (key, change) in pending.changes {
                match change {
                    Some(object) => update.applied.push(object),
                    None => update.deleted.push(key),
                }
            }
            update
        })
        .collect()
}

fn release(inner: &Arc<Inner>, query: &Query) {
    let generation = {
        let mut state = inner.lock();
        let Some(watch) = state.watches.get_mut(query) else { return };
        watch.subscribers = watch.subscribers.saturating_sub(1);
        watch.generation += 1;
        if watch.subscribers > 0 {
            return;
        }
        watch.generation
    };
    let (weak, query, grace) = (Arc::downgrade(inner), query.clone(), inner.options.grace);
    inner.runtime.spawn(async move {
        tokio::time::sleep(grace).await;
        let Some(inner) = weak.upgrade() else { return };
        let mut state = inner.lock();
        // Somebody subscribed again (and maybe left again) meanwhile: that
        // later release has its own timer.
        if state.watches.get(&query).is_some_and(|w| w.subscribers == 0 && w.generation == generation) {
            if let Some(watch) = state.watches.remove(&query) {
                watch.task.abort();
            }
            state.pending.remove(&query);
        }
    });
}

/// The watch of one query: list, then follow changes, forever. kube's
/// watcher re-lists when the server says its position is too old, and the
/// backoff spaces out retries after errors.
async fn run_watch(inner: Weak<Inner>, client: kube::Client, query: Query) {
    let resource = query.kind.api_resource();
    let namespace = query.namespace.as_deref().filter(|_| query.kind.namespaced);
    // "Any" lets the API server answer the first list from its watch cache
    // in one response, which is what makes a list of thousands quick; the
    // watch that follows brings it up to date.
    let config = watcher::Config::default().any_semantic();
    let events: BoxStream<'static, watcher::Result<Event<DynamicObject>>> = if query.metadata_only {
        // An `Api` of `PartialObjectMeta` asks the server for metadata only.
        let api: Api<PartialObjectMeta<DynamicObject>> = match namespace {
            Some(namespace) => Api::namespaced_with(client, namespace, &resource),
            None => Api::all_with(client, &resource),
        };
        watcher(api, config)
            .map(|event| {
                event.map(|event| {
                    convert(event, |partial| DynamicObject {
                        types: partial.types,
                        metadata: partial.metadata,
                        data: serde_json::Value::Null,
                    })
                })
            })
            .boxed()
    } else {
        let api: Api<DynamicObject> = match namespace {
            Some(namespace) => Api::namespaced_with(client, namespace, &resource),
            None => Api::all_with(client, &resource),
        };
        watcher(api, config).boxed()
    };
    let mut events = std::pin::pin!(events.default_backoff());
    while let Some(event) = events.next().await {
        let Some(inner) = inner.upgrade() else { return };
        if !apply(&inner, &query, event) {
            return;
        }
    }
}

fn convert<A, B>(event: Event<A>, f: impl Fn(A) -> B) -> Event<B> {
    match event {
        Event::Apply(object) => Event::Apply(f(object)),
        Event::Delete(object) => Event::Delete(f(object)),
        Event::Init => Event::Init,
        Event::InitApply(object) => Event::InitApply(f(object)),
        Event::InitDone => Event::InitDone,
    }
}

/// Merge one watch event into the store. Returns `false` when the watch is
/// gone and its task should end.
fn apply(inner: &Inner, query: &Query, event: watcher::Result<Event<DynamicObject>>) -> bool {
    let mut state = inner.lock();
    let State { watches, pending, .. } = &mut *state;
    let Some(watch) = watches.get_mut(query) else { return false };
    let pending = pending.entry(query.clone()).or_default();
    let mut set_status = |watch: &mut Watch, status: WatchStatus| {
        if watch.status != status {
            watch.status = status.clone();
            pending.status = Some(status);
        }
    };
    let prepare = |mut object: DynamicObject| {
        // Server-side apply bookkeeping: often half of an object's size and
        // never shown.
        object.metadata.managed_fields = None;
        // Items of a list come without their type; say what they are.
        if object.types.is_none() {
            object.types = Some(TypeMeta { api_version: query.kind.api_version(), kind: query.kind.kind.clone() });
        }
        (ObjKey::of(&object), Arc::new(object))
    };
    match event {
        Ok(Event::Init) => watch.listing = Some(HashSet::new()),
        Ok(Event::InitApply(object)) => {
            let (key, object) = prepare(object);
            if let Some(listing) = &mut watch.listing {
                listing.insert(key.clone());
            }
            watch.objects.insert(key.clone(), object.clone());
            pending.changes.insert(key, Some(object));
        }
        Ok(Event::InitDone) => {
            // Whatever the store held that the new list does not have was
            // deleted while the watch was away.
            if let Some(listing) = watch.listing.take() {
                let gone: Vec<ObjKey> = watch.objects.keys().filter(|k| !listing.contains(k)).cloned().collect();
                for key in gone {
                    watch.objects.remove(&key);
                    pending.changes.insert(key, None);
                }
            }
            set_status(watch, WatchStatus::Live);
            pending.listed = true;
        }
        Ok(Event::Apply(object)) => {
            let (key, object) = prepare(object);
            watch.objects.insert(key.clone(), object.clone());
            pending.changes.insert(key, Some(object));
            if watch.listing.is_none() {
                set_status(watch, WatchStatus::Live);
            }
        }
        Ok(Event::Delete(object)) => {
            let key = ObjKey::of(&object);
            watch.objects.remove(&key);
            pending.changes.insert(key, None);
            if watch.listing.is_none() {
                set_status(watch, WatchStatus::Live);
            }
        }
        Err(error) => {
            let action = match &query.namespace {
                Some(namespace) => format!("watch {} in {namespace}", query.kind.plural),
                None => format!("watch {}", query.kind.plural),
            };
            set_status(watch, WatchStatus::Failed(watch_error(&error, &action)));
        }
    }
    drop(state);
    inner.changed.notify_one();
    true
}

fn watch_error(error: &watcher::Error, action: &str) -> String {
    use watcher::Error::*;
    match error {
        InitialListFailed(source) | WatchStartFailed(source) | WatchFailed(source) => describe(source, action),
        WatchError(status) => describe(&kube::Error::Api(status.clone()), action),
        other => format!("could not {action}: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_choice_of_namespaces_becomes_watches() {
        let pods = ResourceKind::new("", "v1", "Pod", "pods", true);
        let nodes = ResourceKind::new("", "v1", "Node", "nodes", false);

        // Nothing chosen: every namespace, one watch.
        let all = Scope::new(&pods, &set(&[]), false);
        assert_eq!(all.queries, [Query::new(pods.clone(), None, false)]);
        assert_eq!(all.only, None);

        // A few: one watch each, filtered by the server.
        let few = Scope::new(&pods, &set(&["shop", "payments"]), true);
        let scopes: Vec<Option<&str>> = few.queries.iter().map(|q| q.namespace.as_deref()).collect();
        assert_eq!(scopes, [Some("payments"), Some("shop")]);
        assert!(few.queries.iter().all(|q| q.metadata_only));
        assert_eq!(few.only, None);
        assert!(few.keeps(Some("anything")), "the server already filtered");

        // Many: one watch of everything, filtered here.
        let names: Vec<String> = (0..=MAX_NAMESPACE_WATCHES).map(|i| format!("team-{i}")).collect();
        let chosen: BTreeSet<String> = names.iter().cloned().collect();
        let many = Scope::new(&pods, &chosen, false);
        assert_eq!(many.queries, [Query::new(pods.clone(), None, false)]);
        assert!(many.keeps(Some("team-3")) && !many.keeps(Some("elsewhere")));

        // A cluster-scoped kind ignores the choice.
        let cluster = Scope::new(&nodes, &chosen, false);
        assert_eq!(cluster.queries, [Query::new(nodes, None, false)]);
        assert!(cluster.keeps(None) && cluster.only.is_none());
    }
}
