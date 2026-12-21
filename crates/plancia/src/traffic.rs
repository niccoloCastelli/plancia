//! Traffic paths: every Ingress and Gateway API route of the chosen
//! namespaces as a tree, entry point, then the Services its rules send
//! to, then the pods behind each Service, with what is broken on the way
//! flagged on its line and rolled up into the entry point.
//!
//! `plancia-core` works the paths out ([`plancia_core::traffic`]); this
//! holds what it needs for that. [`Sources`] are the watches: the entry
//! points in the chosen namespaces, and what stands behind them wherever
//! they lead, so a route that sends to a Service of another namespace
//! finds it. They are the store's watches, shared with whatever list
//! shows the same kind, and let go when the view closes. [`Traffic`] is
//! the page: which lines are open, the filter, the lines on screen.
//! [`Panel`] is the same for the side panel of one object.
//!
//! Nothing here changes the cluster.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use plancia_core::gateway::{GROUP as GATEWAY, ROUTES};
use plancia_core::traffic::{self, Backend, DISCOVERY, Endpoints, Entry, NETWORKING, Reach, Target, World};
use plancia_core::{
    ApiCatalog, CellValue, DynamicObject, Level, ObjKey, Query, ResourceKind, ResourceStore, Scope, Update,
    WatchHandle, WatchStatus, sort,
};
use plancia_ui::table::Sort;

/// What a watched kind is to a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Ingress,
    /// A route, of this kind.
    Route(&'static str),
    Gateway,
    /// Listeners kept apart from their Gateway, which routes attach to.
    ListenerSet,
    Service,
    Slice,
    /// The Endpoints objects of a cluster that serves no EndpointSlices.
    Legacy,
    Pod,
    Grant,
}

#[derive(Debug)]
struct Held {
    role: Role,
    query: Query,
    objects: HashMap<ObjKey, Arc<DynamicObject>>,
    status: WatchStatus,
    _handle: WatchHandle,
}

/// What to watch for some paths.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The namespaces whose entry points are wanted; all when empty.
    pub namespaces: BTreeSet<String>,
    /// Routes of every namespace, whatever was chosen: who sends to a
    /// Service may live anywhere.
    pub routes_everywhere: bool,
    /// What stands behind the entry points too: Services, endpoints,
    /// pods, the Gateways and the ReferenceGrants.
    pub behind: bool,
}

/// The objects paths are worked out from, kept up to date from the
/// batches of the store. Dropping it lets the watches go.
#[derive(Debug)]
pub struct Sources {
    store: ResourceStore,
    catalog: ApiCatalog,
    plan: Plan,
    held: Vec<Held>,
}

impl Sources {
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog, plan: Plan) -> Self {
        let mut sources = Self { store: store.clone(), catalog: catalog.clone(), plan, held: Vec::new() };
        sources.sync();
        // The store may hold the entry points already: where they lead
        // is then known at once.
        sources.sync();
        sources
    }

    /// Watch other namespaces from now on.
    pub fn plan(&mut self, plan: Plan) -> bool {
        if plan == self.plan {
            return false;
        }
        self.plan = plan;
        self.sync();
        self.sync();
        true
    }

    /// The queries the plan asks for, with what is held now.
    fn wanted(&self) -> Vec<(Role, Query)> {
        let mut wanted: Vec<(Role, Query)> = Vec::new();
        let mut want = |role: Role, group: &str, kind: &str, namespaces: Option<&BTreeSet<String>>| {
            let Some(kind) = self.catalog.find(group, kind) else { return false };
            let all = BTreeSet::new();
            let scope = Scope::new(kind, namespaces.unwrap_or(&all), false);
            wanted.extend(scope.queries.into_iter().map(|query| (role, query)));
            true
        };
        let chosen = &self.plan.namespaces;
        want(Role::Ingress, NETWORKING, "Ingress", Some(chosen));
        for route in ROUTES {
            want(Role::Route(route), GATEWAY, route, (!self.plan.routes_everywhere).then_some(chosen));
        }
        if self.plan.behind {
            // Where the entry points lead, beside where they live.
            let mut reached = chosen.clone();
            if !chosen.is_empty() {
                let routes =
                    ROUTES.into_iter().flat_map(|kind| self.of(Role::Route(kind)).map(move |route| (kind, route)));
                // A ListenerSet leads on to its Gateway, wherever that is.
                let entries = World {
                    ingresses: self.of(Role::Ingress).collect(),
                    routes: routes.collect(),
                    listener_sets: Some(self.of(Role::ListenerSet).collect()),
                    ..World::default()
                };
                reached.extend(traffic::reaches(&entries));
            }
            let reached = Some(&reached);
            want(Role::Service, "", "Service", reached);
            if !want(Role::Slice, DISCOVERY, "EndpointSlice", reached) {
                want(Role::Legacy, "", "Endpoints", reached);
            }
            want(Role::Pod, "", "Pod", reached);
            want(Role::Gateway, GATEWAY, "Gateway", reached);
            if !want(Role::ListenerSet, GATEWAY, "ListenerSet", reached) {
                want(Role::ListenerSet, "gateway.networking.x-k8s.io", "XListenerSet", reached);
            }
            want(Role::Grant, GATEWAY, "ReferenceGrant", reached);
        }
        wanted
    }

    /// Bring the watches in line with the plan and with where the entry
    /// points held now lead. Whether any watch came or went.
    fn sync(&mut self) -> bool {
        let wanted = self.wanted();
        let same = wanted.len() == self.held.len()
            && wanted.iter().all(|(role, query)| self.held.iter().any(|h| h.role == *role && h.query == *query));
        if same {
            return false;
        }
        // The new watches are taken before the old ones are let go, so
        // one that both use keeps running.
        let mut before = std::mem::take(&mut self.held);
        for (role, query) in wanted {
            let kept = before.iter().position(|held| held.role == role && held.query == query);
            self.held.push(match kept {
                Some(at) => before.swap_remove(at),
                None => {
                    let handle = self.store.subscribe(query.clone());
                    let (objects, status) = self.store.snapshot(&query).unwrap_or((Vec::new(), WatchStatus::Loading));
                    let objects = objects.into_iter().map(|object| (ObjKey::of(&object), object)).collect();
                    Held { role, query, objects, status, _handle: handle }
                }
            });
        }
        true
    }

    /// Merge a batch from the store. Whether anything here changed.
    pub fn apply(&mut self, updates: &[Update]) -> bool {
        let mut changed = false;
        let mut entries = false;
        for update in updates {
            for held in self.held.iter_mut().filter(|held| held.query == update.query) {
                for object in &update.applied {
                    held.objects.insert(ObjKey::of(object), object.clone());
                }
                for key in &update.deleted {
                    held.objects.remove(key);
                }
                if let Some(status) = &update.status {
                    held.status = status.clone();
                }
                changed = true;
                entries |= matches!(held.role, Role::Ingress | Role::Route(_) | Role::ListenerSet);
            }
        }
        // An entry point that came may lead somewhere new.
        if entries && self.plan.behind {
            self.sync();
        }
        changed
    }

    fn of(&self, role: Role) -> impl Iterator<Item = &DynamicObject> {
        self.held.iter().filter(move |held| held.role == role).flat_map(|held| held.objects.values()).map(|o| &**o)
    }

    /// The objects of a role, once every watch for it has its first list.
    fn known(&self, role: Role) -> Option<Vec<&DynamicObject>> {
        let mut watches = self.held.iter().filter(|held| held.role == role).peekable();
        watches.peek()?;
        watches.all(|held| held.status == WatchStatus::Live).then(|| self.of(role).collect())
    }

    /// What is held, as the paths are worked out from it.
    pub fn world(&self) -> World<'_> {
        let routes = ROUTES.into_iter().flat_map(|kind| self.of(Role::Route(kind)).map(move |route| (kind, route)));
        let endpoints = match (self.known(Role::Slice), self.known(Role::Legacy)) {
            (None, None) => None,
            (slices, legacy) => {
                Some(Endpoints { slices: slices.unwrap_or_default(), legacy: legacy.unwrap_or_default() })
            }
        };
        World {
            ingresses: self.of(Role::Ingress).collect(),
            routes: routes.collect(),
            gateways: self.known(Role::Gateway),
            listener_sets: self.known(Role::ListenerSet),
            services: self.known(Role::Service),
            endpoints,
            pods: self.known(Role::Pod),
            grants: self.known(Role::Grant),
        }
    }

    /// The entry points are still being read: more may show.
    pub fn loading(&self) -> bool {
        self.held
            .iter()
            .any(|held| matches!(held.role, Role::Ingress | Role::Route(_)) && held.status == WatchStatus::Loading)
    }

    /// The kinds that could not be read, and why, in the server's words.
    pub fn failures(&self) -> Vec<(&ResourceKind, &str)> {
        let mut found: Vec<(&ResourceKind, &str)> = Vec::new();
        for held in &self.held {
            if let WatchStatus::Failed(error) = &held.status
                && !found.iter().any(|(kind, _)| *kind == &held.query.kind)
            {
                found.push((&held.query.kind, error.as_str()));
            }
        }
        found
    }

    /// The watches behind the view, as `(kind, namespace)`, for tests.
    #[cfg(test)]
    pub fn watches(&self) -> Vec<(&str, Option<&str>)> {
        self.held.iter().map(|held| (held.query.kind.kind.as_str(), held.query.namespace.as_deref())).collect()
    }
}

/// Identifies a line of the tree: the entry point, the backend of it by
/// its position among its backends, the endpoint by its name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineId {
    kind: String,
    key: ObjKey,
    backend: Option<usize>,
    endpoint: Option<String>,
}

/// What a line stands for, for its icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// An entry point or another object, of this kind.
    Kind(String),
    Pod,
    /// An address that is not a pod, or a rule that sends nowhere.
    Plain,
}

/// One line of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub id: LineId,
    pub depth: u8,
    /// `Some(open)` when the line has something under it.
    pub toggle: Option<bool>,
    pub what: What,
    pub name: String,
    pub namespace: String,
    /// The host of the rule, with `https://` where TLS is declared.
    pub host: String,
    pub path: String,
    pub port: String,
    /// What else there is to say: the Gateway or class of an entry
    /// point, the type and weight of a Service, the address of a pod.
    pub detail: String,
    /// `None` while the cluster has not said enough.
    pub status: Option<(Level, String)>,
    /// On a closed entry point with something wrong behind it: how many
    /// of its backends and the first problem, for its badge. The line
    /// of the backend itself says it in its status.
    pub flag: Option<String>,
    /// What is wrong, in a sentence.
    pub explanation: String,
    /// The object a press on the line opens: group, kind and key.
    pub target: Option<(String, String, ObjKey)>,
}

impl Line {
    /// What the line is worth in a column of the view, for sorting by
    /// it: the columns are Name, Status, Host, Path, Port, Namespace
    /// and Detail.
    fn sort_key(&self, column: usize) -> CellValue {
        match column {
            0 => sort::text(&self.name),
            1 => sort::status(self.status.as_ref().map(|(level, word)| (*level, word.as_str()))),
            2 => sort::text(self.host.trim_start_matches("https://")),
            3 => sort::text(&self.path),
            4 => sort::natural(&self.port),
            5 => sort::text(&self.namespace),
            6 => sort::text(&self.detail),
            _ => CellValue::Empty,
        }
    }
}

/// The lines of some entry points, with those in `expanded` open.
fn lines_of(entries: &[Entry], expanded: &BTreeSet<LineId>) -> Vec<Line> {
    let mut lines = Vec::new();
    for entry in entries {
        let id = LineId { kind: entry.kind.clone(), key: entry.key.clone(), backend: None, endpoint: None };
        let open = expanded.contains(&id);
        // The hosts as the rules of the entry point have them, and with
        // `https://` where TLS is declared for one.
        let plain = match entry.hosts.as_slice() {
            [] => "*".to_string(),
            hosts => hosts.join(", "),
        };
        let secure = |host: &String| {
            let tls =
                entry.backends.iter().any(|backend| backend.tls && (backend.host == *host || backend.host == plain));
            if tls { format!("https://{host}") } else { host.clone() }
        };
        let hosts = match entry.hosts.as_slice() {
            [] => "*".to_string(),
            hosts => hosts.iter().map(secure).collect::<Vec<_>>().join(", "),
        };
        let detail = [entry.via(), if entry.tls { "TLS".to_string() } else { String::new() }];
        lines.push(Line {
            depth: 0,
            toggle: (!entry.backends.is_empty()).then_some(open),
            what: What::Kind(entry.kind.clone()),
            name: entry.key.name.clone(),
            namespace: entry.key.namespace.clone().unwrap_or_default(),
            host: hosts,
            path: String::new(),
            port: String::new(),
            detail: detail.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" \u{b7} "),
            status: entry.standing(),
            // The roll-up shows while the broken backend does not: an
            // open entry point has it on the line below.
            flag: entry.flag().filter(|_| !open),
            explanation: String::new(),
            target: Some((entry.group.to_string(), entry.kind.clone(), entry.key.clone())),
            id: id.clone(),
        });
        if !open {
            continue;
        }
        for (at, backend) in entry.backends.iter().enumerate() {
            let id = LineId { backend: Some(at), ..id.clone() };
            let open = expanded.contains(&id);
            lines.push(backend_line(backend, &plain, id.clone(), open));
            if !open {
                continue;
            }
            for endpoint in &backend.endpoints {
                lines.push(Line {
                    id: LineId { endpoint: Some(endpoint.name.clone()), ..id.clone() },
                    depth: 2,
                    toggle: None,
                    what: if endpoint.pod.is_some() { What::Pod } else { What::Plain },
                    name: endpoint.name.clone(),
                    namespace: endpoint.pod.as_ref().and_then(|pod| pod.namespace.clone()).unwrap_or_default(),
                    host: String::new(),
                    path: String::new(),
                    port: String::new(),
                    detail: if endpoint.pod.is_some() { endpoint.address.clone() } else { String::new() },
                    status: Some(endpoint.status.clone()),
                    flag: None,
                    explanation: String::new(),
                    target: endpoint.pod.clone().map(|pod| (String::new(), "Pod".to_string(), pod)),
                });
            }
        }
    }
    lines
}

/// The line of a backend under an entry point whose hosts read `shared`:
/// the host shows only where it is not that of the whole entry point (an
/// Ingress with several hosts), so that it is said once.
fn backend_line(backend: &Backend, shared: &str, id: LineId, open: bool) -> Line {
    let (what, name, namespace, target) = match &backend.target {
        Target::Service(key) => (
            What::Kind("Service".to_string()),
            key.name.clone(),
            key.namespace.clone().unwrap_or_default(),
            Some((String::new(), "Service".to_string(), key.clone())),
        ),
        Target::Other { group, kind, key } => (
            What::Kind(kind.clone()),
            key.name.clone(),
            key.namespace.clone().unwrap_or_default(),
            Some((group.clone(), kind.clone(), key.clone())),
        ),
        Target::Nothing(word) => (What::Plain, (*word).to_string(), String::new(), None),
    };
    let weight = backend.weight.map(|weight| format!("weight {weight}")).unwrap_or_default();
    let detail = [backend.service_type.clone(), weight];
    Line {
        id,
        depth: 1,
        toggle: (!backend.endpoints.is_empty()).then_some(open),
        what,
        name,
        namespace,
        host: match (backend.host == shared, backend.tls) {
            (true, _) => String::new(),
            (false, true) => format!("https://{}", backend.host),
            (false, false) => backend.host.clone(),
        },
        path: backend.path.clone(),
        port: backend.port.clone(),
        detail: detail.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" \u{b7} "),
        status: backend.standing(),
        flag: None,
        explanation: backend.problems.iter().map(|p| p.explanation()).collect::<Vec<_>>().join(" "),
        target,
    }
}

/// Whether an entry point has `needle` (in lower case) in its name, its
/// namespace, its hosts or anything it sends to.
fn matches(entry: &Entry, needle: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(needle);
    has(&entry.key.name)
        || entry.key.namespace.as_deref().is_some_and(has)
        || has(&entry.kind)
        || entry.hosts.iter().any(|host| has(host))
        || has(&entry.via())
        || entry.backends.iter().any(|backend| {
            has(&backend.path)
                || has(&backend.host)
                || backend.state.as_ref().is_some_and(|(_, word)| has(word))
                || match &backend.target {
                    Target::Service(key) | Target::Other { key, .. } => has(&key.name),
                    Target::Nothing(word) => has(word),
                }
        })
}

/// Something happened in the Traffic paths view.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Open or close the line at a position.
    Toggle(usize),
    /// The line at a position was pressed.
    Press(usize),
    Scrolled(f32),
    Filter(String),
    OnlyProblems(bool),
    /// The header of a column was pressed: sort by it.
    Sort(usize),
    /// Move the selection by so many lines.
    Step(i32),
    /// Open (or close) the selected line with the keyboard.
    Fold(bool),
    /// Open the object of the selected line.
    Enter,
}

/// The Traffic paths view of one cluster, while it is on screen.
#[derive(Debug)]
pub struct Traffic {
    sources: Sources,
    namespaces: BTreeSet<String>,
    entries: Vec<Entry>,
    expanded: BTreeSet<LineId>,
    lines: Vec<Line>,
    /// How many entry points there are before the filters, and how many
    /// of them have a problem.
    pub total: usize,
    pub problems: usize,
    pub filter: String,
    pub only_problems: bool,
    pub offset: f32,
    /// The column the tree is sorted by: the entry points by it, and
    /// under each what it sends to, and under that the pods.
    pub sort: Option<Sort>,
    selected: Option<LineId>,
}

impl Traffic {
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog, namespaces: &BTreeSet<String>) -> Self {
        let plan = Plan { namespaces: namespaces.clone(), routes_everywhere: false, behind: true };
        let mut traffic = Self {
            sources: Sources::open(store, catalog, plan),
            namespaces: namespaces.clone(),
            entries: Vec::new(),
            expanded: BTreeSet::new(),
            lines: Vec::new(),
            total: 0,
            problems: 0,
            filter: String::new(),
            only_problems: false,
            offset: 0.0,
            sort: None,
            selected: None,
        };
        traffic.settle();
        traffic
    }

    /// Keep to the namespaces chosen for the cluster.
    pub fn show_namespaces(&mut self, namespaces: &BTreeSet<String>) {
        if *namespaces == self.namespaces {
            return;
        }
        self.namespaces.clone_from(namespaces);
        self.sources.plan(Plan { namespaces: namespaces.clone(), routes_everywhere: false, behind: true });
        self.settle();
    }

    /// Merge a batch from the store.
    pub fn apply(&mut self, updates: &[Update]) {
        if self.sources.apply(updates) {
            self.settle();
        }
    }

    /// Work the paths and the lines out again.
    fn settle(&mut self) {
        let all = traffic::paths(&self.sources.world(), &self.namespaces);
        self.total = all.len();
        self.problems = all.iter().filter(|entry| entry.has_problem()).count();
        let needle = self.filter.trim().to_lowercase();
        self.entries = all
            .into_iter()
            .filter(|entry| !self.only_problems || entry.has_problem())
            .filter(|entry| needle.is_empty() || matches(entry, &needle))
            .collect();
        self.lay_out();
        if self.selected.as_ref().is_some_and(|selected| !self.lines.iter().any(|line| line.id == *selected)) {
            self.selected = None;
        }
    }

    /// Make the lines again from the entry points and what is open, in
    /// the order of the sorted column.
    fn lay_out(&mut self) {
        self.lines = lines_of(&self.entries, &self.expanded);
        crate::sorting::tree(
            &mut self.lines,
            self.sort,
            |line| usize::from(line.depth),
            Line::sort_key,
            |line| line.name.clone(),
        );
    }

    /// What happened, and the object to open for it, if any.
    pub fn update(&mut self, event: Event) -> Option<(String, String, ObjKey)> {
        let fold = |traffic: &mut Self, id: LineId, open: Option<bool>| {
            let is_open = traffic.expanded.contains(&id);
            match open.unwrap_or(!is_open) {
                true => traffic.expanded.insert(id),
                false => traffic.expanded.remove(&id),
            };
            traffic.lay_out();
        };
        match event {
            Event::Toggle(position) => {
                if let Some(line) = self.lines.get(position).filter(|line| line.toggle.is_some()) {
                    fold(self, line.id.clone(), None);
                }
            }
            Event::Press(position) => {
                let line = self.lines.get(position)?;
                self.selected = Some(line.id.clone());
                return line.target.clone();
            }
            Event::Scrolled(offset) => self.offset = offset,
            Event::Filter(filter) => {
                self.filter = filter;
                self.settle();
            }
            Event::OnlyProblems(only) => {
                self.only_problems = only;
                self.settle();
            }
            Event::Sort(column) => {
                crate::sorting::pressed(&mut self.sort, column);
                self.lay_out();
            }
            Event::Step(by) => {
                if self.lines.is_empty() {
                    return None;
                }
                let last = self.lines.len() as i64 - 1;
                let next = match self.selected_position() {
                    Some(at) => (at as i64 + i64::from(by)).clamp(0, last),
                    None if by < 0 => last,
                    None => 0,
                };
                self.selected = Some(self.lines[next as usize].id.clone());
            }
            Event::Fold(open) => {
                let line = self.selected_position().and_then(|at| self.lines.get(at))?;
                if line.toggle.is_some() {
                    fold(self, line.id.clone(), Some(open));
                }
            }
            Event::Enter => return self.selected_position().and_then(|at| self.lines[at].target.clone()),
        }
        None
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

    /// How many entry points show after the filters.
    pub fn shown(&self) -> usize {
        self.entries.len()
    }

    /// How many entry points Only problems hides, while it is on.
    pub fn hidden(&self) -> usize {
        if self.only_problems { self.total - self.problems } else { 0 }
    }

    pub fn selected_position(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.lines.iter().position(|line| line.id == *selected)
    }

    pub fn loading(&self) -> bool {
        self.sources.loading()
    }

    pub fn failures(&self) -> Vec<(&ResourceKind, &str)> {
        self.sources.failures()
    }

    #[cfg(test)]
    pub fn watches(&self) -> Vec<(&str, Option<&str>)> {
        self.sources.watches()
    }
}

/// What the side panel of an object says about traffic: for a Service
/// who sends to it, for an Ingress or a route its path.
#[derive(Debug)]
pub struct Panel {
    sources: Sources,
    kind: ResourceKind,
    object: Option<DynamicObject>,
    /// For a Service: the rules that send to it.
    pub reached_by: Vec<Reach>,
    /// For an entry point: what it sends to.
    pub path: Option<Entry>,
}

impl Panel {
    /// Whether the side panel of `kind` has anything to say about traffic.
    pub fn applies(kind: &ResourceKind) -> bool {
        kind.is("", "Service") || Self::is_entry(kind)
    }

    fn is_entry(kind: &ResourceKind) -> bool {
        kind.is(NETWORKING, "Ingress") || (kind.group == GATEWAY && ROUTES.contains(&kind.kind.as_str()))
    }

    /// Start following what the object of `kind` in `namespace` needs:
    /// for a Service the Ingresses of its namespace and the routes of
    /// all, for an entry point what stands behind it.
    pub fn open(store: &ResourceStore, catalog: &ApiCatalog, kind: &ResourceKind, namespace: Option<&str>) -> Self {
        let plan = Plan {
            namespaces: namespace.map(str::to_string).into_iter().collect(),
            routes_everywhere: kind.is("", "Service"),
            behind: Self::is_entry(kind),
        };
        Self {
            sources: Sources::open(store, catalog, plan),
            kind: kind.clone(),
            object: None,
            reached_by: Vec::new(),
            path: None,
        }
    }

    /// The object itself, in the version the panel shows.
    pub fn show(&mut self, object: &DynamicObject) {
        self.object = Some(object.clone());
        self.settle();
    }

    /// Merge a batch from the store.
    pub fn apply(&mut self, updates: &[Update]) {
        if self.sources.apply(updates) {
            self.settle();
        }
    }

    fn settle(&mut self) {
        let Some(object) = &self.object else { return };
        let world = self.sources.world();
        if Self::is_entry(&self.kind) {
            self.path = Some(traffic::path(&world, &self.kind.kind, object));
        } else {
            self.reached_by = traffic::reached_by(&world, &ObjKey::of(object));
        }
    }

    pub fn is_service(&self) -> bool {
        !Self::is_entry(&self.kind)
    }

    pub fn loading(&self) -> bool {
        self.object.is_none() || self.sources.loading()
    }

    pub fn failures(&self) -> Vec<(&ResourceKind, &str)> {
        self.sources.failures()
    }
}
