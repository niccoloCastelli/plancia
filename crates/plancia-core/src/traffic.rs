//! Traffic paths: how traffic reaches pods.
//!
//! An entry point is an Ingress or a route of the Gateway API. Each of
//! its rules names a host, a path and the Services it sends to; behind a
//! Service stand the endpoints the cluster recorded for it, most of them
//! pods. [`paths`] works that chain out for every entry point, and says
//! where it is broken: a Service that does not exist, a port the Service
//! does not have, a Service without endpoints or with none ready, a
//! selector that matches no pods, a backend in another namespace that no
//! ReferenceGrant allows.
//!
//! Everything here is a pure function over objects the caller already
//! holds ([`World`]): nothing asks the cluster. What the caller does not
//! hold yet is `None`, and then nothing is said about it rather than
//! something wrong.

use std::collections::{BTreeSet, HashMap};

use kube::api::DynamicObject;
use serde_json::Value;

use crate::facts::items;
use crate::gateway::{self, GROUP as GATEWAY};
use crate::object::ObjKey;
use crate::view::{CellValue, Level, pod_status};

/// The API group of Ingresses.
pub const NETWORKING: &str = "networking.k8s.io";
/// The API group of EndpointSlices.
pub const DISCOVERY: &str = "discovery.k8s.io";

/// The label of an EndpointSlice that names its Service.
const SERVICE_NAME: &str = "kubernetes.io/service-name";

/// The objects paths are worked out from. A kind that is `None` has not
/// been read yet (or cannot be): what depends on it is left unsaid.
#[derive(Debug, Default, Clone)]
pub struct World<'a> {
    pub ingresses: Vec<&'a DynamicObject>,
    /// The routes of the Gateway API, each with its kind (`HTTPRoute`).
    pub routes: Vec<(&'a str, &'a DynamicObject)>,
    pub gateways: Option<Vec<&'a DynamicObject>>,
    /// The ListenerSets: listeners kept apart from the Gateway they are
    /// added to, which a route may attach to in its place.
    pub listener_sets: Option<Vec<&'a DynamicObject>>,
    pub services: Option<Vec<&'a DynamicObject>>,
    /// The EndpointSlices and, for a cluster that serves none, the
    /// Endpoints objects; `None` while neither is read.
    pub endpoints: Option<Endpoints<'a>>,
    pub pods: Option<Vec<&'a DynamicObject>>,
    pub grants: Option<Vec<&'a DynamicObject>>,
}

/// What the cluster recorded as the endpoints of its Services.
#[derive(Debug, Default, Clone)]
pub struct Endpoints<'a> {
    pub slices: Vec<&'a DynamicObject>,
    /// The older Endpoints objects, read where there are no slices.
    pub legacy: Vec<&'a DynamicObject>,
}

/// What is wrong with a backend. Each stops traffic from arriving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The Service a rule names does not exist.
    ServiceMissing,
    /// The Service has no port of this number or name.
    PortMissing(String),
    /// The Service selects pods and no pod has its labels.
    NoPods,
    /// The Service has no endpoints at all; `manual` when it has no
    /// selector, so that its endpoints are added by hand.
    NoEndpoints { manual: bool },
    /// It has endpoints, this many, and none is ready.
    NoneReady(usize),
    /// A route names a Service of another namespace, and no
    /// ReferenceGrant there allows it.
    NoGrant,
}

impl Problem {
    pub fn level(&self) -> Level {
        Level::Error
    }

    /// The problem in a few words, as a status.
    pub fn words(&self) -> String {
        match self {
            Problem::ServiceMissing => "Service not found".to_string(),
            Problem::PortMissing(port) => format!("Port {port} not on the Service"),
            Problem::NoPods => "Selector matches no pods".to_string(),
            Problem::NoEndpoints { manual: false } => "No endpoints".to_string(),
            Problem::NoEndpoints { manual: true } => "No manual endpoints".to_string(),
            Problem::NoneReady(total) => format!("No ready endpoints (0/{total})"),
            Problem::NoGrant => "No ReferenceGrant".to_string(),
        }
    }

    /// And in a sentence, for a tooltip.
    pub fn explanation(&self) -> String {
        match self {
            Problem::ServiceMissing => "The Service this rule sends to does not exist.".to_string(),
            Problem::PortMissing(port) => format!("The Service has no port {port}."),
            Problem::NoPods => "The Service selects pods by label and no pod has those labels.".to_string(),
            Problem::NoEndpoints { manual: false } => "The Service has no endpoints: nothing would answer.".to_string(),
            Problem::NoEndpoints { manual: true } => {
                "The Service has no selector, so its endpoints are added by hand, and none were.".to_string()
            }
            Problem::NoneReady(total) => {
                format!("The Service has {total} endpoints and none of them is ready.")
            }
            Problem::NoGrant => "The Service is in another namespace and no ReferenceGrant there allows this route \
                                 to send to it."
                .to_string(),
        }
    }
}

/// What a rule sends to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Service(ObjKey),
    /// Something that is not a Service: its API group, kind and key.
    Other {
        group: String,
        kind: String,
        key: ObjKey,
    },
    /// Nothing: the rule answers by itself (a redirect), in a word.
    Nothing(&'static str),
}

/// One address behind a Service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// The pod's name, or the address when it is not a pod.
    pub name: String,
    /// The pod behind it, when it is one.
    pub pod: Option<ObjKey>,
    pub address: String,
    pub ready: bool,
    /// How it stands: the pod's status where the pod is known, else
    /// whether the endpoint is ready.
    pub status: (Level, String),
}

/// One place a rule sends to: a line under its entry point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backend {
    /// The host of the rule; `*` for any.
    pub host: String,
    /// TLS is declared for that host.
    pub tls: bool,
    /// The path or what else the rule matches; `Default backend` for an
    /// Ingress's.
    pub path: String,
    pub target: Target,
    /// The port asked for, with the port of the pods it leads to:
    /// `80 → 8080`. Empty when the rule names none.
    pub port: String,
    /// The share of the rule's traffic, where the rule says one.
    pub weight: Option<i64>,
    /// The type of the Service: `ClusterIP`, `Headless`, `ExternalName`.
    pub service_type: String,
    pub endpoints: Vec<Endpoint>,
    pub problems: Vec<Problem>,
    /// How it stands; `None` while what it depends on is not read yet.
    pub state: Option<(Level, String)>,
}

impl Backend {
    pub fn ready(&self) -> usize {
        self.endpoints.iter().filter(|endpoint| endpoint.ready).count()
    }

    /// What is wrong with it, in the words of a badge.
    pub fn flag(&self) -> Option<String> {
        self.problems.first().map(Problem::words)
    }

    /// How it stands beside its flag: what it has behind it, whatever is
    /// wrong on the way there. `None` while that is not read yet.
    pub fn standing(&self) -> Option<(Level, String)> {
        let none = || Some((Level::Error, "0 endpoints".to_string()));
        match self.problems.first() {
            None => self.state.clone(),
            Some(Problem::ServiceMissing) => Some((Level::Error, "Not found".to_string())),
            Some(Problem::NoPods | Problem::NoEndpoints { .. }) => none(),
            Some(Problem::NoneReady(_) | Problem::PortMissing(_) | Problem::NoGrant) => {
                let empty = |problem: &Problem| matches!(problem, Problem::NoPods | Problem::NoEndpoints { .. });
                match (self.ready(), self.endpoints.len()) {
                    (_, 0) if self.problems.iter().any(empty) => none(),
                    (_, 0) => None,
                    (ready, all) if ready == all => Some((Level::Ok, format!("{ready}/{all} ready"))),
                    (0, all) => Some((Level::Error, format!("0/{all} ready"))),
                    (ready, all) => Some((Level::Progress, format!("{ready}/{all} ready"))),
                }
            }
        }
    }

    pub fn service(&self) -> Option<&ObjKey> {
        match &self.target {
            Target::Service(key) => Some(key),
            _ => None,
        }
    }
}

/// What a route asks to be attached to: a Gateway, or something else
/// that stands for one (a ListenerSet, a Service of a mesh).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parent {
    /// `Gateway`, or the kind the route names when that is all that is
    /// known of it.
    pub kind: String,
    pub gateway: ObjKey,
    /// The ListenerSet the route names, when it reaches its Gateway
    /// through one.
    pub through: Option<ObjKey>,
    /// The listener it names; `None` for all of them.
    pub listener: Option<String>,
    /// The listeners it attaches to, as `https · HTTPS 443`.
    pub listeners: Vec<String>,
    /// Whether the Gateway exists; `None` while Gateways are not read.
    pub found: Option<bool>,
}

/// An Ingress or a route, with everything it sends to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub group: &'static str,
    pub kind: String,
    pub key: ObjKey,
    pub hosts: Vec<String>,
    /// TLS is declared for at least one of its hosts.
    pub tls: bool,
    /// The class of an Ingress.
    pub class: String,
    /// The Gateways of a route.
    pub parents: Vec<Parent>,
    /// What is wrong with the entry point itself.
    pub own: Option<(Level, String)>,
    pub backends: Vec<Backend>,
}

impl Entry {
    /// What stands in front of the entry point, in words: its class, or
    /// its Gateways with their listeners.
    pub fn via(&self) -> String {
        if !self.class.is_empty() {
            return format!("Class {}", self.class);
        }
        let parents = self.parents.iter().map(|parent| {
            let gateway = match &parent.gateway.namespace {
                Some(namespace) if Some(namespace) != self.key.namespace.as_ref() => {
                    format!("{namespace}/{}", parent.gateway.name)
                }
                _ => parent.gateway.name.clone(),
            };
            let said = match (parent.listeners.is_empty(), &parent.listener) {
                (false, _) => format!("{} {gateway} \u{b7} {}", parent.kind, parent.listeners.join(", ")),
                (true, Some(listener)) => format!("{} {gateway} \u{b7} {listener}", parent.kind),
                (true, None) => format!("{} {gateway}", parent.kind),
            };
            match &parent.through {
                Some(set) => format!("{said} \u{b7} ListenerSet {}", set.name),
                None => said,
            }
        });
        parents.collect::<Vec<_>>().join("; ")
    }

    /// The backends that have something wrong.
    pub fn broken(&self) -> usize {
        self.backends.iter().filter(|backend| !backend.problems.is_empty()).count()
    }

    /// Whether anything is wrong with the entry point or behind it.
    pub fn has_problem(&self) -> bool {
        self.broken() > 0 || self.own.as_ref().is_some_and(|(level, _)| level.severity() >= Level::Warning.severity())
    }

    /// What is wrong behind the entry point, in the words of a badge on
    /// its closed line: how many of its backends, and the first problem.
    pub fn flag(&self) -> Option<String> {
        let sent = self.backends.iter().filter(|backend| !matches!(backend.target, Target::Nothing(_))).count();
        let words = self.backends.iter().find_map(Backend::flag)?;
        Some(match sent {
            1 => words,
            total => format!("{} of {total} \u{b7} {words}", self.broken()),
        })
    }

    /// How the entry point stands beside its flag: what is wrong with
    /// itself, else how many of its backends are fine.
    pub fn standing(&self) -> Option<(Level, String)> {
        if let Some(own) = self.own.as_ref().filter(|(level, _)| level.severity() >= Level::Warning.severity()) {
            return Some(own.clone());
        }
        let sent = self.backends.iter().filter(|backend| !matches!(backend.target, Target::Nothing(_))).count();
        match self.broken() {
            0 => self.status(),
            broken => Some((Level::Error, format!("{}/{sent} backends", sent - broken))),
        }
    }

    /// The entry point's status with its backends rolled up into it, so
    /// that a problem shows while its line is closed. `None` while
    /// something it depends on is not read yet.
    pub fn status(&self) -> Option<(Level, String)> {
        let sent: Vec<&Backend> =
            self.backends.iter().filter(|backend| !matches!(backend.target, Target::Nothing(_))).collect();
        let broken: Vec<&Backend> = sent.iter().copied().filter(|backend| !backend.problems.is_empty()).collect();
        if let Some(first) = broken.first() {
            let words = first.problems[0].words();
            return Some(match sent.len() {
                1 => (Level::Error, words),
                total => (Level::Error, format!("{} of {total} \u{b7} {words}", broken.len())),
            });
        }
        if let Some(own) = self.own.as_ref().filter(|_| self.has_problem()) {
            return Some(own.clone());
        }
        if sent.iter().any(|backend| backend.state.is_none()) {
            return None;
        }
        Some(match sent.len() {
            0 => (Level::Inactive, "No backends".to_string()),
            1 => (Level::Ok, "1 backend".to_string()),
            total => (Level::Ok, format!("{total} backends")),
        })
    }
}

/// An entry point that sends to a Service, for the Service's side panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    pub group: &'static str,
    pub kind: String,
    pub key: ObjKey,
    /// The host and path of the rule: `shop.example.com/api`.
    pub rule: String,
    pub tls: bool,
    pub port: String,
}

/// The port a rule asks of a Service.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PortRef {
    Number(i64),
    Name(String),
    None,
}

impl PortRef {
    fn words(&self) -> String {
        match self {
            PortRef::Number(number) => number.to_string(),
            PortRef::Name(name) => name.clone(),
            PortRef::None => String::new(),
        }
    }
}

type Place<'a> = (&'a str, &'a str);

fn place(object: &DynamicObject) -> Place<'_> {
    (object.metadata.namespace.as_deref().unwrap_or_default(), object.metadata.name.as_deref().unwrap_or_default())
}

/// The objects of a [`World`], arranged for looking up.
struct Index<'a> {
    world: &'a World<'a>,
    services: HashMap<Place<'a>, &'a DynamicObject>,
    slices: HashMap<Place<'a>, Vec<&'a DynamicObject>>,
    legacy: HashMap<Place<'a>, &'a DynamicObject>,
    pods: HashMap<&'a str, Vec<&'a DynamicObject>>,
    gateways: HashMap<Place<'a>, &'a DynamicObject>,
    listener_sets: HashMap<Place<'a>, &'a DynamicObject>,
}

impl<'a> Index<'a> {
    fn new(world: &'a World<'a>) -> Self {
        let by_place = |objects: &Option<Vec<&'a DynamicObject>>| -> HashMap<Place<'a>, &'a DynamicObject> {
            objects.iter().flatten().map(|object| (place(object), *object)).collect()
        };
        let mut slices: HashMap<Place<'a>, Vec<&'a DynamicObject>> = HashMap::new();
        let mut legacy = HashMap::new();
        if let Some(endpoints) = &world.endpoints {
            for slice in &endpoints.slices {
                let service = slice.metadata.labels.as_ref().and_then(|labels| labels.get(SERVICE_NAME));
                if let Some(service) = service {
                    slices.entry((place(slice).0, service.as_str())).or_default().push(slice);
                }
            }
            legacy = endpoints.legacy.iter().map(|object| (place(object), *object)).collect();
        }
        let mut pods: HashMap<&'a str, Vec<&'a DynamicObject>> = HashMap::new();
        for pod in world.pods.iter().flatten() {
            pods.entry(place(pod).0).or_default().push(pod);
        }
        Self {
            world,
            services: by_place(&world.services),
            slices,
            legacy,
            pods,
            gateways: by_place(&world.gateways),
            listener_sets: by_place(&world.listener_sets),
        }
    }

    /// One backend of a rule of an entry point in `namespace`.
    #[allow(clippy::too_many_arguments)]
    fn backend(
        &self,
        host: String,
        tls: bool,
        path: String,
        target: Target,
        port: PortRef,
        weight: Option<i64>,
        granted: bool,
    ) -> Backend {
        let mut backend = Backend {
            host,
            tls,
            path,
            target,
            port: port.words(),
            weight,
            service_type: String::new(),
            endpoints: Vec::new(),
            problems: Vec::new(),
            state: None,
        };
        let key = match &backend.target {
            Target::Service(key) => key.clone(),
            Target::Other { kind, .. } => {
                backend.state = Some((Level::Inactive, kind.clone()));
                return backend;
            }
            Target::Nothing(word) => {
                backend.state = Some((Level::Inactive, (*word).to_string()));
                return backend;
            }
        };
        if !granted {
            backend.problems.push(Problem::NoGrant);
        }
        // Nothing is said of a Service before the Services are read.
        if self.world.services.is_none() {
            return self.settled(backend);
        }
        let Some(service) = self.services.get(&(key.namespace.as_deref().unwrap_or_default(), key.name.as_str()))
        else {
            backend.problems.push(Problem::ServiceMissing);
            return self.settled(backend);
        };
        backend.service_type = service_type(service);
        let found = service_port(service, &port);
        match (&port, found) {
            (PortRef::None, _) => {}
            (_, Some(found)) => backend.port = port_words(&port, found),
            (PortRef::Name(name), None) => backend.problems.push(Problem::PortMissing(format!("\"{name}\""))),
            (PortRef::Number(number), None) => backend.problems.push(Problem::PortMissing(number.to_string())),
        }
        if backend.service_type == "ExternalName" {
            let host = service.data.pointer("/spec/externalName").and_then(Value::as_str).unwrap_or_default();
            backend.state = backend.problems.is_empty().then(|| (Level::Inactive, format!("External: {host}")));
            return self.settled(backend);
        }
        if self.world.endpoints.is_none() {
            return self.settled(backend);
        }
        backend.endpoints = self.endpoints_of(service, found);
        if backend.endpoints.is_empty() {
            let selector = crate::relation::service_selector(service);
            let namespace = key.namespace.as_deref().unwrap_or_default();
            let selected = |selector: &crate::relation::Selector| {
                let pods = self.pods.get(namespace).map(Vec::as_slice).unwrap_or_default();
                pods.iter().any(|pod| selector.matches(pod.metadata.labels.as_ref()))
            };
            backend.problems.push(match (&selector, &self.world.pods) {
                (Some(selector), Some(_)) if !selected(selector) => Problem::NoPods,
                _ => Problem::NoEndpoints { manual: selector.is_none() },
            });
        } else if backend.ready() == 0 {
            backend.problems.push(Problem::NoneReady(backend.endpoints.len()));
        }
        self.settled(backend)
    }

    /// The backend with its state worked out from what was found.
    fn settled(&self, mut backend: Backend) -> Backend {
        if let Some(problem) = backend.problems.first() {
            backend.state = Some((problem.level(), problem.words()));
        } else if backend.state.is_none()
            && self.world.services.is_some()
            && self.world.endpoints.is_some()
            && !backend.endpoints.is_empty()
        {
            let (ready, total) = (backend.ready(), backend.endpoints.len());
            let level = if ready == total { Level::Ok } else { Level::Progress };
            backend.state = Some((level, format!("{ready}/{total} ready")));
        }
        backend
    }

    /// The endpoints of a Service, those of `port` when the rule asks for
    /// one: a pod that is in two slices (one per address family) once.
    fn endpoints_of(&self, service: &DynamicObject, port: Option<&Value>) -> Vec<Endpoint> {
        let wanted = port.map(|port| port["name"].as_str().unwrap_or_default());
        let carries = |ports: Option<&Value>| match (wanted, ports.and_then(Value::as_array)) {
            (Some(wanted), Some(ports)) => ports.iter().any(|port| port["name"].as_str().unwrap_or_default() == wanted),
            _ => true,
        };
        let namespace = place(service).0;
        let mut found: Vec<Endpoint> = Vec::new();
        let mut add = |address: &str, target: &Value, ready: bool| {
            let pod = (target["kind"] == "Pod").then(|| target["name"].as_str()).flatten();
            let name = pod.unwrap_or(address).to_string();
            if let Some(held) = found.iter_mut().find(|held| held.name == name) {
                held.ready |= ready;
                return;
            }
            let pod = pod.map(|name| ObjKey::new(Some(target["namespace"].as_str().unwrap_or(namespace)), name));
            found.push(Endpoint {
                name,
                pod,
                address: address.to_string(),
                ready,
                status: (Level::Unknown, String::new()),
            });
        };
        match self.slices.get(&place(service)) {
            Some(slices) => {
                for slice in slices.iter().filter(|slice| carries(slice.data.get("ports"))) {
                    for endpoint in items(&slice.data, "/endpoints") {
                        // A condition that is not said counts as ready.
                        let ready = endpoint.pointer("/conditions/ready").and_then(Value::as_bool).unwrap_or(true);
                        let address = endpoint.pointer("/addresses/0").and_then(Value::as_str).unwrap_or_default();
                        add(address, &endpoint["targetRef"], ready);
                    }
                }
            }
            None => {
                let subsets =
                    self.legacy.get(&place(service)).into_iter().flat_map(|held| items(&held.data, "/subsets"));
                for subset in subsets.filter(|subset| carries(subset.get("ports"))) {
                    for (list, ready) in [("/addresses", true), ("/notReadyAddresses", false)] {
                        for address in items(subset, list) {
                            add(address["ip"].as_str().unwrap_or_default(), &address["targetRef"], ready);
                        }
                    }
                }
            }
        }
        for endpoint in &mut found {
            let pod = endpoint.pod.as_ref().and_then(|key| {
                let pods = self.pods.get(key.namespace.as_deref().unwrap_or_default())?;
                pods.iter().find(|pod| pod.metadata.name.as_deref() == Some(key.name.as_str()))
            });
            endpoint.status = match pod.map(|pod| pod_status(pod)) {
                // A pod that runs and whose endpoint is not ready: its
                // readiness probe fails, or it is being taken out.
                Some(CellValue::Status { level: Level::Ok, .. }) if !endpoint.ready => {
                    (Level::Warning, "Not ready".to_string())
                }
                Some(CellValue::Status { label, level }) => (level, label),
                _ if endpoint.ready => (Level::Ok, "Ready".to_string()),
                _ => (Level::Warning, "Not ready".to_string()),
            };
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found
    }

    fn ingress(&self, ingress: &DynamicObject) -> Entry {
        let namespace = ingress.metadata.namespace.as_deref();
        // The hosts TLS is declared for; an entry without hosts covers all.
        let secured: Vec<Vec<&str>> = items(&ingress.data, "/spec/tls")
            .map(|tls| items(tls, "/hosts").filter_map(Value::as_str).collect())
            .collect();
        let is_secured = |host: &str| {
            secured.iter().any(|hosts| hosts.is_empty() || hosts.iter().any(|pattern| host_matches(pattern, host)))
        };
        let target = |backend: &Value| -> (Target, PortRef) {
            if let Some(name) = backend.pointer("/service/name").and_then(Value::as_str) {
                let port = match backend.pointer("/service/port") {
                    Some(port) if port["number"].is_i64() => PortRef::Number(port["number"].as_i64().unwrap_or(0)),
                    Some(port) if port["name"].is_string() => {
                        PortRef::Name(port["name"].as_str().unwrap_or_default().to_string())
                    }
                    _ => PortRef::None,
                };
                return (Target::Service(ObjKey::new(namespace, name)), port);
            }
            match backend.get("resource") {
                Some(resource) => {
                    let said = |key: &str| resource[key].as_str().unwrap_or_default().to_string();
                    let key = ObjKey::new(namespace, &said("name"));
                    (Target::Other { group: said("apiGroup"), kind: said("kind"), key }, PortRef::None)
                }
                None => (Target::Nothing("No backend"), PortRef::None),
            }
        };
        let mut backends = Vec::new();
        let mut hosts: Vec<String> = Vec::new();
        for rule in items(&ingress.data, "/spec/rules") {
            let host = rule["host"].as_str().filter(|host| !host.is_empty()).unwrap_or("*");
            if !hosts.iter().any(|held| held == host) {
                hosts.push(host.to_string());
            }
            for path in items(rule, "/http/paths") {
                let said = path["path"].as_str().filter(|path| !path.is_empty()).unwrap_or("/");
                let said = match path["pathType"].as_str() {
                    Some("Exact") => format!("{said} (exact)"),
                    _ => said.to_string(),
                };
                let (target, port) = target(&path["backend"]);
                backends.push(self.backend(host.to_string(), is_secured(host), said, target, port, None, true));
            }
        }
        if let Some(default) = ingress.data.pointer("/spec/defaultBackend") {
            let (target, port) = target(default);
            let tls = secured.iter().any(Vec::is_empty);
            backends.push(self.backend("*".to_string(), tls, DEFAULT_BACKEND.to_string(), target, port, None, true));
        }
        let class = ingress.data.pointer("/spec/ingressClassName").and_then(Value::as_str).or_else(|| {
            let annotations = ingress.metadata.annotations.as_ref()?;
            annotations.get("kubernetes.io/ingress.class").map(String::as_str)
        });
        Entry {
            group: NETWORKING,
            kind: "Ingress".to_string(),
            key: ObjKey::of(ingress),
            tls: !secured.is_empty(),
            hosts,
            class: class.unwrap_or_default().to_string(),
            parents: Vec::new(),
            own: None,
            backends,
        }
    }

    fn route(&self, kind: &str, route: &DynamicObject) -> Entry {
        let namespace = route.metadata.namespace.as_deref().unwrap_or_default();
        let mut parents = Vec::new();
        let mut tls = false;
        let mut listener_hosts: Vec<String> = Vec::new();
        let mut own: Option<(Level, String)> = None;
        for parent in items(&route.data, "/spec/parentRefs") {
            let Some(name) = parent["name"].as_str() else { continue };
            let home = gateway::namespace_of(route, parent);
            let listener = parent["sectionName"].as_str().filter(|section| !section.is_empty()).map(str::to_string);
            let named = |kind: &str, found| Parent {
                kind: kind.to_string(),
                gateway: ObjKey::new(Some(home), name),
                through: None,
                listener: listener.clone(),
                listeners: Vec::new(),
                found,
            };
            // Where the listeners are, which of them the route attaches
            // to, and the Gateway they belong to.
            let (holder, attached, gateway, through): (_, Vec<&Value>, _, _) = if gateway::refers_to_gateway(parent) {
                let held = self.gateways.get(&(home, name)).copied();
                let attached = held.into_iter().flat_map(|gateway| {
                    items(&gateway.data, "/spec/listeners").filter(move |listener| {
                        listener["name"].as_str().is_some_and(|listener| gateway::attaches(route, gateway, listener))
                    })
                });
                (held, attached.collect(), ObjKey::new(Some(home), name), None)
            } else if is_listener_set(parent) {
                let set = ObjKey::new(Some(home), name);
                let Some(held) = self.listener_sets.get(&(home, name)).copied() else {
                    // Not read yet, or not there: it is named as it is.
                    let found = self.world.listener_sets.as_ref().map(|_| false);
                    if found == Some(false) && own.is_none() {
                        own = Some((Level::Warning, format!("ListenerSet {set} not found")));
                    }
                    parents.push(named("ListenerSet", found));
                    continue;
                };
                // The set says which Gateway its listeners are added to.
                let of = &held.data["spec"]["parentRef"];
                let gateway =
                    ObjKey::new(Some(gateway::namespace_of(held, of)), of["name"].as_str().unwrap_or_default());
                let attached = items(&held.data, "/spec/listeners").filter(|listener| {
                    parent["sectionName"].as_str().is_none_or(|section| listener["name"] == section)
                        && parent["port"].as_i64().is_none_or(|port| listener["port"].as_i64() == Some(port))
                });
                let place = (gateway.namespace.as_deref().unwrap_or_default(), gateway.name.as_str());
                (self.gateways.get(&place).copied(), attached.collect(), gateway.clone(), Some(set))
            } else {
                // Something else (a Service of a mesh): only its name is known.
                parents.push(named(parent["kind"].as_str().unwrap_or("Gateway"), None));
                continue;
            };
            let mut listeners = Vec::new();
            for listener in attached {
                let listener_name = listener["name"].as_str().unwrap_or_default();
                listeners.push(format!("{listener_name} \u{b7} {}", gateway::port_of(listener)));
                tls |= listener.get("tls").is_some() || matches!(listener["protocol"].as_str(), Some("HTTPS" | "TLS"));
                if let Some(host) = listener["hostname"].as_str().filter(|host| !host.is_empty())
                    && !listener_hosts.iter().any(|held| held == host)
                {
                    listener_hosts.push(host.to_string());
                }
            }
            let found = self.world.gateways.as_ref().map(|_| holder.is_some());
            if found == Some(false) && own.is_none() {
                own = Some((Level::Warning, format!("Gateway {gateway} not found")));
            }
            parents.push(Parent { kind: "Gateway".to_string(), gateway, through, listener, listeners, found });
        }
        // What the Gateways answered: a route they refused carries nothing.
        if let CellValue::Status { label, level } = gateway::route_status(route)
            && own.is_none()
            && level.severity() >= Level::Warning.severity()
        {
            own = Some((level, label));
        }
        let mut hosts: Vec<String> =
            items(&route.data, "/spec/hostnames").filter_map(Value::as_str).map(str::to_string).collect();
        if hosts.is_empty() {
            hosts = listener_hosts;
        }
        let host = if hosts.is_empty() { "*".to_string() } else { hosts.join(", ") };
        let mut backends = Vec::new();
        for rule in items(&route.data, "/spec/rules") {
            let path = route_match(kind, rule);
            let sent: Vec<&Value> = items(rule, "/backendRefs").collect();
            if sent.is_empty() {
                let word = if rule_redirects(rule) { "Redirect" } else { "No backend" };
                let nothing = Target::Nothing(word);
                backends.push(self.backend(host.clone(), tls, path.clone(), nothing, PortRef::None, None, true));
            }
            for reference in sent {
                let name = reference["name"].as_str().unwrap_or_default();
                let home = gateway::namespace_of(route, reference);
                let key = ObjKey::new(Some(home), name);
                let is_service = reference["kind"].as_str().is_none_or(|kind| kind == "Service")
                    && reference["group"].as_str().is_none_or(str::is_empty);
                let port = reference["port"].as_i64().map_or(PortRef::None, PortRef::Number);
                let weight = reference["weight"].as_i64();
                let (target, granted) = if is_service {
                    (Target::Service(key), home == namespace || self.granted(kind, namespace, home, name))
                } else {
                    let said = |key: &str| reference[key].as_str().unwrap_or_default().to_string();
                    (Target::Other { group: said("group"), kind: said("kind"), key }, true)
                };
                backends.push(self.backend(host.clone(), tls, path.clone(), target, port, weight, granted));
            }
        }
        Entry {
            group: GATEWAY,
            kind: kind.to_string(),
            key: ObjKey::of(route),
            hosts,
            tls,
            class: String::new(),
            parents,
            own,
            backends,
        }
    }

    /// Whether a ReferenceGrant in `home` lets a route of `kind` in
    /// `namespace` send to the Service `name` there. Taken as granted
    /// while the grants are not read.
    fn granted(&self, kind: &str, namespace: &str, home: &str, name: &str) -> bool {
        let Some(grants) = &self.world.grants else { return true };
        grants.iter().filter(|grant| grant.metadata.namespace.as_deref() == Some(home)).any(|grant| {
            let from = items(&grant.data, "/spec/from").any(|from| {
                from["group"] == GATEWAY && from["kind"] == kind && from["namespace"].as_str() == Some(namespace)
            });
            let to = items(&grant.data, "/spec/to").any(|to| {
                to["group"].as_str().is_none_or(str::is_empty)
                    && to["kind"] == "Service"
                    && to["name"].as_str().filter(|only| !only.is_empty()).is_none_or(|only| only == name)
            });
            from && to
        })
    }

    fn entries(&self, namespaces: &BTreeSet<String>) -> Vec<Entry> {
        let chosen = |object: &DynamicObject| {
            namespaces.is_empty() || object.metadata.namespace.as_ref().is_some_and(|ns| namespaces.contains(ns))
        };
        let ingresses = self.world.ingresses.iter().filter(|ingress| chosen(ingress)).map(|i| self.ingress(i));
        let routes =
            self.world.routes.iter().filter(|(_, route)| chosen(route)).map(|(kind, route)| self.route(kind, route));
        let mut entries: Vec<Entry> = ingresses.chain(routes).collect();
        entries.sort_by(|a, b| (&a.key, &a.kind).cmp(&(&b.key, &b.kind)));
        entries
    }
}

/// What the path of an Ingress's default backend reads.
pub const DEFAULT_BACKEND: &str = "Default backend";

/// Whether a host of a TLS section covers `host`: the same name, or a
/// wildcard for its first label.
fn host_matches(pattern: &str, host: &str) -> bool {
    match pattern.strip_prefix("*.") {
        Some(rest) => host.split_once('.').is_some_and(|(_, tail)| tail == rest) || pattern == host,
        None => pattern == host,
    }
}

/// What a rule of a route matches, in words: its paths, or the methods
/// of a GRPCRoute; `/` when it matches everything.
fn route_match(kind: &str, rule: &Value) -> String {
    let matches: Vec<String> = items(rule, "/matches")
        .map(|matched| {
            if kind == "GRPCRoute" {
                let said = |key: &str| matched.pointer(key).and_then(Value::as_str).unwrap_or("*");
                return format!("{}/{}", said("/method/service"), said("/method/method"));
            }
            let path = matched.pointer("/path/value").and_then(Value::as_str).unwrap_or("/");
            let mut words = match matched.pointer("/path/type").and_then(Value::as_str) {
                Some("Exact") => format!("{path} (exact)"),
                Some("RegularExpression") => format!("{path} (regex)"),
                _ => path.to_string(),
            };
            if let Some(method) = matched["method"].as_str() {
                words = format!("{method} {words}");
            }
            if items(matched, "/headers").next().is_some() || items(matched, "/queryParams").next().is_some() {
                words.push_str(" +conditions");
            }
            words
        })
        .collect();
    match (matches.is_empty(), kind) {
        (false, _) => matches.join(", "),
        (true, "HTTPRoute" | "GRPCRoute") => "/".to_string(),
        (true, _) => String::new(),
    }
}

/// The API group of the ListenerSet while it was experimental.
const EXPERIMENTAL: &str = "gateway.networking.x-k8s.io";

/// Whether a parent reference of a route is to a ListenerSet.
fn is_listener_set(parent: &Value) -> bool {
    matches!(parent["kind"].as_str(), Some("ListenerSet" | "XListenerSet"))
        && parent["group"].as_str().is_none_or(|group| group == GATEWAY || group == EXPERIMENTAL)
}

fn rule_redirects(rule: &Value) -> bool {
    items(rule, "/filters").any(|filter| filter["type"] == "RequestRedirect")
}

/// The type of a Service, with `Headless` for one without a cluster IP.
fn service_type(service: &DynamicObject) -> String {
    let said = service.data.pointer("/spec/type").and_then(Value::as_str).unwrap_or("ClusterIP");
    let headless = service.data.pointer("/spec/clusterIP").and_then(Value::as_str) == Some("None");
    if said == "ClusterIP" && headless { "Headless".to_string() } else { said.to_string() }
}

/// The port of `service` a rule asks for; the only one when it asks for
/// none and the Service has one.
fn service_port<'a>(service: &'a DynamicObject, port: &PortRef) -> Option<&'a Value> {
    let mut ports = items(&service.data, "/spec/ports");
    match port {
        PortRef::Number(number) => ports.find(|port| port["port"].as_i64() == Some(*number)),
        PortRef::Name(name) => ports.find(|port| port["name"].as_str() == Some(name.as_str())),
        PortRef::None => None,
    }
}

/// A port as a rule asks for it and what it leads to: `80 → 8080`,
/// `http (80) → 8080`.
fn port_words(asked: &PortRef, found: &Value) -> String {
    let number = found["port"].as_i64().map(|port| port.to_string()).unwrap_or_default();
    let asked = match asked {
        PortRef::Name(name) => format!("{name} ({number})"),
        _ => number.clone(),
    };
    let target = match &found["targetPort"] {
        Value::Number(target) => target.to_string(),
        Value::String(target) => target.clone(),
        _ => String::new(),
    };
    if target.is_empty() || target == number { asked } else { format!("{asked} \u{2192} {target}") }
}

/// Every entry point in `namespaces` (all of them when none is chosen)
/// with what it sends to, by namespace and name.
pub fn paths(world: &World<'_>, namespaces: &BTreeSet<String>) -> Vec<Entry> {
    Index::new(world).entries(namespaces)
}

/// The path of one entry point: an Ingress (`kind` is `Ingress`) or a
/// route of that kind.
pub fn path(world: &World<'_>, kind: &str, object: &DynamicObject) -> Entry {
    let index = Index::new(world);
    if kind == "Ingress" { index.ingress(object) } else { index.route(kind, object) }
}

/// The entry points of `world` that send to the Service `service`, one
/// line per rule that does.
pub fn reached_by(world: &World<'_>, service: &ObjKey) -> Vec<Reach> {
    // Only who points at it is asked: nothing behind the Services is read.
    let bare = World { ingresses: world.ingresses.clone(), routes: world.routes.clone(), ..World::default() };
    let mut found: Vec<Reach> = Vec::new();
    for entry in Index::new(&bare).entries(&BTreeSet::new()) {
        for backend in entry.backends.iter().filter(|backend| backend.service() == Some(service)) {
            let rule = match (backend.host.as_str(), backend.path.as_str()) {
                (host, "") => host.to_string(),
                (host, path) if path.starts_with('/') => format!("{host}{path}"),
                (host, path) => format!("{host} \u{b7} {path}"),
            };
            let reach = Reach {
                group: entry.group,
                kind: entry.kind.clone(),
                key: entry.key.clone(),
                rule,
                tls: backend.tls,
                port: backend.port.clone(),
            };
            if !found.contains(&reach) {
                found.push(reach);
            }
        }
    }
    found
}

/// The namespaces the entry points of `world` lead into: those of the
/// Services their rules name and of the Gateways of the routes. The
/// caller reads those too, whatever namespaces were chosen.
pub fn reaches(world: &World<'_>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for ingress in &world.ingresses {
        found.extend(ingress.metadata.namespace.clone());
    }
    for (_, route) in &world.routes {
        found.extend(route.metadata.namespace.clone());
        let parents = items(&route.data, "/spec/parentRefs")
            .filter(|parent| gateway::refers_to_gateway(parent) || is_listener_set(parent));
        let backends = items(&route.data, "/spec/rules").flat_map(|rule| items(rule, "/backendRefs"));
        for reference in parents.chain(backends) {
            found.insert(gateway::namespace_of(route, reference).to_string());
        }
    }
    // And the Gateways the ListenerSets held are added to.
    for set in world.listener_sets.iter().flatten() {
        found.insert(gateway::namespace_of(set, &set.data["spec"]["parentRef"]).to_string());
    }
    found.remove("");
    found
}

/// How many endpoints the slices of a Service hold, and how many of them
/// are ready: `(ready, all)`. A pod in two slices counts once.
fn counted<'a>(slices: impl Iterator<Item = &'a DynamicObject>) -> (usize, usize) {
    let mut seen: HashMap<String, bool> = HashMap::new();
    for slice in slices {
        for endpoint in items(&slice.data, "/endpoints") {
            let ready = endpoint.pointer("/conditions/ready").and_then(Value::as_bool).unwrap_or(true);
            let name = match endpoint.pointer("/targetRef/name").and_then(Value::as_str) {
                Some(name) => {
                    format!("{}/{name}", endpoint.pointer("/targetRef/kind").and_then(Value::as_str).unwrap_or(""))
                }
                None => endpoint.pointer("/addresses/0").and_then(Value::as_str).unwrap_or_default().to_string(),
            };
            *seen.entry(name).or_default() |= ready;
        }
    }
    (seen.values().filter(|ready| **ready).count(), seen.len())
}

/// The Endpoints column of the list of Services: how many endpoints of
/// `service` are ready of all it has in `slices`, its EndpointSlices; a
/// warning when it has none, or none ready. Empty for an ExternalName
/// Service, which has no endpoints by design.
pub fn service_endpoints<'a>(service: &DynamicObject, slices: impl Iterator<Item = &'a DynamicObject>) -> CellValue {
    if service_type(service) == "ExternalName" {
        return CellValue::Empty;
    }
    let status = |label: String, level| CellValue::Status { label, level };
    match counted(slices) {
        (_, 0) if crate::relation::service_selector(service).is_some() => {
            status(Problem::NoEndpoints { manual: false }.words(), Level::Warning)
        }
        (_, 0) => status(Problem::NoEndpoints { manual: true }.words(), Level::Warning),
        (0, all) => status(format!("0/{all} ready"), Level::Warning),
        (ready, all) if ready == all => status(format!("{ready}/{all}"), Level::Ok),
        (ready, all) => status(format!("{ready}/{all}"), Level::Progress),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::facts::tests::object;

    fn service(namespace: &str, name: &str, spec: Value) -> DynamicObject {
        object(json!({"metadata": {"name": name, "namespace": namespace}, "spec": spec}))
    }

    /// A Service that selects `app=<name>` with the ports `http` 80 → 8080
    /// and `metrics` 9090.
    fn web(namespace: &str, name: &str) -> DynamicObject {
        service(
            namespace,
            name,
            json!({"type": "ClusterIP", "clusterIP": "10.0.0.1", "selector": {"app": name}, "ports": [
                {"name": "http", "port": 80, "targetPort": 8080},
                {"name": "metrics", "port": 9090, "targetPort": 9090}]}),
        )
    }

    /// The slice of a Service: one endpoint per `(pod, ready)`.
    fn slice(namespace: &str, service: &str, port: &str, pods: &[(&str, bool)]) -> DynamicObject {
        let endpoints: Vec<Value> = pods
            .iter()
            .enumerate()
            .map(|(at, (pod, ready))| {
                json!({"addresses": [format!("10.1.0.{at}")], "conditions": {"ready": ready},
                    "targetRef": {"kind": "Pod", "name": pod, "namespace": namespace}})
            })
            .collect();
        object(json!({
            "metadata": {"name": format!("{service}-{port}"), "namespace": namespace,
                "labels": {SERVICE_NAME: service}},
            "addressType": "IPv4", "endpoints": endpoints, "ports": [{"name": port, "port": 8080}],
        }))
    }

    fn pod(namespace: &str, name: &str, app: &str, ready: bool) -> DynamicObject {
        object(json!({
            "metadata": {"name": name, "namespace": namespace, "labels": {"app": app}},
            "spec": {"containers": [{"name": "main"}]},
            "status": {"phase": "Running",
                "containerStatuses": [{"name": "main", "ready": ready, "state": {"running": {}}}]},
        }))
    }

    fn ingress(spec: Value) -> DynamicObject {
        object(json!({"metadata": {"name": "site", "namespace": "shop"}, "spec": spec}))
    }

    fn to(service: &str, port: Value) -> Value {
        json!({"service": {"name": service, "port": port}})
    }

    #[derive(Default)]
    struct Held {
        ingresses: Vec<DynamicObject>,
        routes: Vec<DynamicObject>,
        gateways: Vec<DynamicObject>,
        listener_sets: Vec<DynamicObject>,
        services: Vec<DynamicObject>,
        slices: Vec<DynamicObject>,
        legacy: Vec<DynamicObject>,
        pods: Vec<DynamicObject>,
        grants: Vec<DynamicObject>,
    }

    impl Held {
        fn world(&self) -> World<'_> {
            World {
                ingresses: self.ingresses.iter().collect(),
                routes: self.routes.iter().map(|route| ("HTTPRoute", route)).collect(),
                gateways: Some(self.gateways.iter().collect()),
                listener_sets: Some(self.listener_sets.iter().collect()),
                services: Some(self.services.iter().collect()),
                endpoints: Some(Endpoints {
                    slices: self.slices.iter().collect(),
                    legacy: self.legacy.iter().collect(),
                }),
                pods: Some(self.pods.iter().collect()),
                grants: Some(self.grants.iter().collect()),
            }
        }

        fn paths(&self) -> Vec<Entry> {
            paths(&self.world(), &BTreeSet::new())
        }
    }

    /// The backends of an entry as `host path -> service:port [state]`.
    fn said(entry: &Entry) -> Vec<String> {
        entry
            .backends
            .iter()
            .map(|backend| {
                let target = match &backend.target {
                    Target::Service(key) => key.to_string(),
                    Target::Other { kind, key, .. } => format!("{kind} {key}"),
                    Target::Nothing(word) => (*word).to_string(),
                };
                let state =
                    backend.state.as_ref().map_or("?".to_string(), |(level, word)| format!("{word} [{level:?}]"));
                let scheme = if backend.tls { "https://" } else { "" };
                format!("{scheme}{} {} -> {target}:{} {state}", backend.host, backend.path, backend.port)
            })
            .collect()
    }

    #[test]
    fn an_ingress_with_several_hosts_and_paths_and_a_default_backend() {
        let held = Held {
            ingresses: vec![ingress(json!({
                "ingressClassName": "nginx",
                "tls": [{"hosts": ["shop.example.com"], "secretName": "shop-tls"}],
                "defaultBackend": to("fallback", json!({"number": 80})),
                "rules": [
                    {"host": "shop.example.com", "http": {"paths": [
                        {"path": "/", "pathType": "Prefix", "backend": to("web", json!({"number": 80}))},
                        {"path": "/api", "pathType": "Exact", "backend": to("api", json!({"name": "http"}))}]}},
                    {"host": "admin.example.com", "http": {"paths": [
                        {"path": "/", "pathType": "Prefix", "backend": to("web", json!({"name": "metrics"}))}]}},
                ],
            }))],
            services: vec![web("shop", "web"), web("shop", "api"), web("shop", "fallback")],
            slices: vec![
                slice("shop", "web", "http", &[("web-a", true), ("web-b", true), ("web-c", false)]),
                slice("shop", "web", "metrics", &[("web-a", true)]),
                slice("shop", "api", "http", &[("api-a", true)]),
                slice("shop", "fallback", "http", &[("fallback-a", true)]),
            ],
            pods: vec![pod("shop", "web-a", "web", true), pod("shop", "web-c", "web", false)],
            ..Held::default()
        };
        let entries = held.paths();
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!((entry.kind.as_str(), entry.key.to_string().as_str()), ("Ingress", "shop/site"));
        assert_eq!(entry.hosts, ["shop.example.com", "admin.example.com"]);
        assert_eq!(entry.via(), "Class nginx");
        assert!(entry.tls);
        assert_eq!(
            said(entry),
            [
                "https://shop.example.com / -> shop/web:80 \u{2192} 8080 2/3 ready [Progress]",
                "https://shop.example.com /api (exact) -> shop/api:http (80) \u{2192} 8080 1/1 ready [Ok]",
                // Only the endpoints that carry the port asked for count.
                "admin.example.com / -> shop/web:metrics (9090) 1/1 ready [Ok]",
                "* Default backend -> shop/fallback:80 \u{2192} 8080 1/1 ready [Ok]",
            ]
        );
        assert_eq!(entry.status(), Some((Level::Ok, "4 backends".to_string())));
        assert!(!entry.has_problem());
        // A pod shows as the list of pods would show it; an endpoint whose
        // pod is not held says whether it is ready.
        let pods: Vec<(&str, bool, Level, &str)> = entry.backends[0]
            .endpoints
            .iter()
            .map(|e| (e.name.as_str(), e.ready, e.status.0, e.status.1.as_str()))
            .collect();
        assert_eq!(
            pods,
            [
                ("web-a", true, Level::Ok, "Running"),
                ("web-b", true, Level::Ok, "Ready"),
                ("web-c", false, pods[2].2, pods[2].3),
            ]
        );
        assert_ne!(pods[2].2, Level::Ok, "a pod that is not ready does not read as fine");
        assert_eq!(entry.backends[0].endpoints[0].pod, Some(ObjKey::new(Some("shop"), "web-a")));
        assert_eq!(entry.backends[0].service_type, "ClusterIP");
    }

    #[test]
    fn what_is_broken_behind_an_ingress_shows_on_it() {
        let rule = |path: &str, backend: Value| json!({"path": path, "pathType": "Prefix", "backend": backend});
        let mut headless = web("shop", "manual");
        headless.data["spec"]["selector"] = Value::Null;
        headless.data["spec"]["clusterIP"] = json!("None");
        let held = Held {
            ingresses: vec![ingress(json!({"rules": [{"host": "shop.example.com", "http": {"paths": [
                rule("/gone", to("gone", json!({"number": 80}))),
                rule("/empty", to("empty", json!({"number": 80}))),
                rule("/unselected", to("unselected", json!({"number": 80}))),
                rule("/starting", to("starting", json!({"number": 80}))),
                rule("/number", to("web", json!({"number": 8081}))),
                rule("/name", to("web", json!({"name": "grpc"}))),
                rule("/manual", to("manual", json!({"number": 80}))),
                rule("/fine", to("web", json!({"number": 80}))),
            ]}}]}))],
            services: vec![
                web("shop", "web"),
                web("shop", "empty"),
                web("shop", "unselected"),
                web("shop", "starting"),
                headless,
            ],
            slices: vec![
                slice("shop", "web", "http", &[("web-a", true)]),
                slice("shop", "empty", "http", &[]),
                slice("shop", "starting", "http", &[("starting-a", false), ("starting-b", false)]),
            ],
            // Pods that `empty` selects exist, with no endpoint for them.
            pods: vec![pod("shop", "empty-a", "empty", false), pod("shop", "starting-a", "starting", false)],
            ..Held::default()
        };
        let entry = &held.paths()[0];
        let problems: Vec<(&str, Vec<Problem>)> =
            entry.backends.iter().map(|backend| (backend.path.as_str(), backend.problems.clone())).collect();
        assert_eq!(
            problems,
            [
                ("/gone", vec![Problem::ServiceMissing]),
                ("/empty", vec![Problem::NoEndpoints { manual: false }]),
                ("/unselected", vec![Problem::NoPods]),
                ("/starting", vec![Problem::NoneReady(2)]),
                ("/number", vec![Problem::PortMissing("8081".to_string())]),
                ("/name", vec![Problem::PortMissing("\"grpc\"".to_string())]),
                ("/manual", vec![Problem::NoEndpoints { manual: true }]),
                ("/fine", vec![]),
            ]
        );
        assert_eq!(entry.backends[0].state, Some((Level::Error, "Service not found".to_string())));
        assert_eq!(entry.backends[3].state, Some((Level::Error, "No ready endpoints (0/2)".to_string())));
        assert_eq!(entry.backends[4].state, Some((Level::Error, "Port 8081 not on the Service".to_string())));
        assert_eq!(entry.backends[6].service_type, "Headless");
        // The closed line of the Ingress says how many, and the first.
        assert!(entry.has_problem());
        assert_eq!(entry.broken(), 7);
        assert_eq!(entry.status(), Some((Level::Error, "7 of 8 \u{b7} Service not found".to_string())));
        assert!(entry.backends.iter().flat_map(|b| &b.problems).all(|p| !p.explanation().is_empty()));
        // In a tree the problem is a badge on the line, and the status
        // beside it says what stands behind the line all the same.
        assert_eq!(entry.flag(), Some("7 of 8 \u{b7} Service not found".to_string()));
        assert_eq!(entry.standing(), Some((Level::Error, "1/8 backends".to_string())));
        let beside: Vec<_> = entry.backends.iter().map(|backend| (backend.flag(), backend.standing())).collect();
        let error = |word: &str| Some((Level::Error, word.to_string()));
        assert_eq!(beside[0], (Some("Service not found".to_string()), error("Not found")));
        assert_eq!(beside[1], (Some("No endpoints".to_string()), error("0 endpoints")));
        assert_eq!(beside[3], (Some("No ready endpoints (0/2)".to_string()), error("0/2 ready")));
        // A wrong port: the Service has its endpoints, and is not reached.
        assert_eq!(beside[4].1, Some((Level::Ok, "1/1 ready".to_string())));
        assert_eq!(beside[7], (None, Some((Level::Ok, "1/1 ready".to_string()))));
    }

    #[test]
    fn an_external_name_has_no_endpoints_to_miss_and_a_resource_is_not_a_service() {
        let held = Held {
            ingresses: vec![ingress(json!({"rules": [{"http": {"paths": [
                {"path": "/out", "backend": to("out", json!({"number": 443}))},
                {"path": "/files", "backend": {"resource": {"apiGroup": "storage.example", "kind": "Bucket", "name": "files"}}},
            ]}}]}))],
            services: vec![service(
                "shop",
                "out",
                json!({"type": "ExternalName", "externalName": "api.example.org", "ports": [{"port": 443}]}),
            )],
            ..Held::default()
        };
        let entry = &held.paths()[0];
        assert_eq!(
            said(entry),
            [
                "* /out -> shop/out:443 External: api.example.org [Inactive]",
                "* /files -> Bucket shop/files: Bucket [Inactive]"
            ]
        );
        assert!(!entry.has_problem());
        assert_eq!(entry.status(), Some((Level::Ok, "2 backends".to_string())));
        assert_eq!(entry.backends[0].service_type, "ExternalName");
    }

    fn gateway() -> DynamicObject {
        object(json!({
            "metadata": {"name": "edge", "namespace": "infra"},
            "spec": {"listeners": [
                {"name": "http", "port": 80, "protocol": "HTTP"},
                {"name": "https", "port": 443, "protocol": "HTTPS", "hostname": "*.example.com",
                    "tls": {"mode": "Terminate"}}]},
        }))
    }

    fn route(namespace: &str, name: &str, spec: Value) -> DynamicObject {
        object(json!({"metadata": {"name": name, "namespace": namespace}, "spec": spec}))
    }

    fn grant(namespace: &str, from: &str, to: Value) -> DynamicObject {
        object(json!({"metadata": {"name": "allow", "namespace": namespace}, "spec": {
            "from": [{"group": GATEWAY, "kind": "HTTPRoute", "namespace": from}],
            "to": [to]}}))
    }

    #[test]
    fn a_route_with_weights_and_a_backend_in_another_namespace() {
        let canary = route(
            "shop",
            "site",
            json!({
                "hostnames": ["shop.example.com"],
                "parentRefs": [{"name": "edge", "namespace": "infra", "sectionName": "https"}],
                "rules": [
                    {"matches": [{"path": {"type": "PathPrefix", "value": "/"}}],
                     "backendRefs": [{"name": "web", "port": 80, "weight": 90}, {"name": "canary", "port": 80, "weight": 10}]},
                    {"matches": [{"path": {"type": "Exact", "value": "/pay"}, "method": "POST"},
                                 {"path": {"type": "PathPrefix", "value": "/billing"}, "headers": [{"name": "x", "value": "y"}]}],
                     "backendRefs": [{"name": "pay", "namespace": "billing", "port": 80},
                                     {"name": "ledger", "namespace": "vault", "port": 80}]},
                    {"filters": [{"type": "RequestRedirect"}]},
                    {"backendRefs": [{"group": "gateway.envoyproxy.io", "kind": "Backend", "name": "lambda"}]},
                ],
            }),
        );
        let held = Held {
            routes: vec![canary],
            gateways: vec![gateway()],
            services: vec![web("shop", "web"), web("shop", "canary"), web("billing", "pay"), web("vault", "ledger")],
            slices: vec![
                slice("shop", "web", "http", &[("web-a", true)]),
                slice("shop", "canary", "http", &[("canary-a", true)]),
                slice("billing", "pay", "http", &[("pay-a", true)]),
                slice("vault", "ledger", "http", &[("ledger-a", true)]),
            ],
            // Billing lets the shop's routes in, for this Service only;
            // the vault lets routes of another namespace in.
            grants: vec![
                grant("billing", "shop", json!({"group": "", "kind": "Service", "name": "pay"})),
                grant("vault", "other", json!({"group": "", "kind": "Service"})),
            ],
            ..Held::default()
        };
        let entry = &held.paths()[0];
        assert_eq!((entry.kind.as_str(), entry.group), ("HTTPRoute", GATEWAY));
        assert_eq!(entry.via(), "Gateway infra/edge \u{b7} https \u{b7} HTTPS 443");
        assert!(entry.tls, "the listener it attaches to terminates TLS");
        assert_eq!(
            said(entry),
            [
                "https://shop.example.com / -> shop/web:80 \u{2192} 8080 1/1 ready [Ok]",
                "https://shop.example.com / -> shop/canary:80 \u{2192} 8080 1/1 ready [Ok]",
                "https://shop.example.com POST /pay (exact), /billing +conditions -> billing/pay:80 \u{2192} 8080 1/1 ready [Ok]",
                "https://shop.example.com POST /pay (exact), /billing +conditions -> vault/ledger:80 \u{2192} 8080 No ReferenceGrant [Error]",
                "https://shop.example.com / -> Redirect: Redirect [Inactive]",
                "https://shop.example.com / -> Backend shop/lambda: Backend [Inactive]",
            ]
        );
        let weights: Vec<Option<i64>> = entry.backends.iter().map(|backend| backend.weight).collect();
        assert_eq!(weights, [Some(90), Some(10), None, None, None, None]);
        assert_eq!(entry.backends[3].problems, [Problem::NoGrant]);
        assert_eq!(entry.status(), Some((Level::Error, "1 of 5 \u{b7} No ReferenceGrant".to_string())));
        // The namespaces to read beside the route's own.
        let reached: Vec<String> = reaches(&held.world()).into_iter().collect();
        assert_eq!(reached, ["billing", "infra", "shop", "vault"]);

        // While the grants are not read nothing is said against the route.
        let mut world = held.world();
        world.grants = None;
        assert!(paths(&world, &BTreeSet::new())[0].backends[3].problems.is_empty());
        // And while the Services are not, no state is made up.
        world.services = None;
        let waiting = &paths(&world, &BTreeSet::new())[0];
        assert_eq!(waiting.backends[0].state, None);
        // The route has no answer from its Gateway, which is known now.
        assert_eq!(waiting.status(), Some((Level::Warning, "Not attached".to_string())));
    }

    #[test]
    fn a_route_says_what_its_gateway_answered_and_takes_its_hosts_from_the_listener() {
        let plain = |parents: Value, status: Value| {
            let mut route = route(
                "infra",
                "plain",
                json!({"parentRefs": parents, "rules": [{"backendRefs": [{"name": "web", "port": 80}]}]}),
            );
            route.data["status"] = status;
            route
        };
        let held = |route: DynamicObject| Held {
            routes: vec![route],
            gateways: vec![gateway()],
            services: vec![web("infra", "web")],
            slices: vec![slice("infra", "web", "http", &[("web-a", true)])],
            ..Held::default()
        };
        let accepted = json!({"parents": [{"parentRef": {"name": "edge"},
            "conditions": [{"type": "Accepted", "status": "True"}]}]});
        let attached = held(plain(json!([{"name": "edge"}]), accepted.clone())).paths().remove(0);
        assert_eq!(attached.hosts, ["*.example.com"]);
        assert_eq!(attached.via(), "Gateway edge \u{b7} http \u{b7} HTTP 80, https \u{b7} HTTPS 443");
        assert_eq!(attached.own, None);
        assert_eq!(attached.status(), Some((Level::Ok, "1 backend".to_string())));
        // Before the Services are read, a route that is fine says nothing yet.
        let reading = held(plain(
            json!([{"name": "edge"}]),
            json!({"parents": [{"parentRef": {"name": "edge"},
            "conditions": [{"type": "Accepted", "status": "True"}]}]}),
        ));
        let mut world = reading.world();
        world.services = None;
        assert_eq!(paths(&world, &BTreeSet::new())[0].status(), None);

        let refused = json!({"parents": [{"parentRef": {"name": "edge"},
            "conditions": [{"type": "Accepted", "status": "False", "reason": "NotAllowedByListeners"}]}]});
        let refused = held(plain(json!([{"name": "edge"}]), refused)).paths().remove(0);
        assert_eq!(refused.status(), Some((Level::Error, "NotAllowedByListeners".to_string())));
        assert!(refused.has_problem());

        let lost = held(plain(json!([{"name": "nowhere"}]), json!({}))).paths().remove(0);
        assert_eq!(lost.own, Some((Level::Warning, "Gateway infra/nowhere not found".to_string())));
        assert_eq!(lost.parents[0].found, Some(false));
        assert!(lost.has_problem());
        assert_eq!(lost.backends[0].host, "*");

        // A parent that is neither a Gateway nor a ListenerSet is named as
        // what it is.
        let mesh = json!([{"group": "", "kind": "Service", "name": "web"}]);
        let through = held(plain(mesh, accepted.clone())).paths().remove(0);
        assert_eq!(through.via(), "Service web");
        assert_eq!(through.own, None);
    }

    #[test]
    fn a_route_reaches_its_gateway_through_a_listener_set() {
        // The listeners of a tenant, kept apart from the Gateway of the
        // namespace `infra` they are added to.
        let set = object(json!({
            "metadata": {"name": "tenant", "namespace": "tenants"},
            "spec": {"parentRef": {"group": GATEWAY, "kind": "Gateway", "name": "edge", "namespace": "infra"},
                "listeners": [
                    {"name": "console", "port": 443, "protocol": "HTTPS", "hostname": "console.tenant.example.com",
                        "tls": {"mode": "Terminate"}},
                    {"name": "plain", "port": 8080, "protocol": "HTTP", "hostname": "plain.tenant.example.com"}]},
        }));
        let attached = |section: Value| {
            let mut parent = json!({"group": GATEWAY, "kind": "ListenerSet", "name": "tenant", "namespace": "tenants"});
            if !section.is_null() {
                parent["sectionName"] = section;
            }
            route(
                "shop",
                "console",
                json!({"parentRefs": [parent], "rules": [{"backendRefs": [{"name": "web", "port": 80}]}]}),
            )
        };
        let held = |route: DynamicObject, sets: Vec<DynamicObject>| Held {
            routes: vec![route],
            gateways: vec![gateway()],
            listener_sets: sets,
            services: vec![web("shop", "web")],
            slices: vec![slice("shop", "web", "http", &[("web-a", true)])],
            ..Held::default()
        };
        // One listener of the set: its Gateway, port, host and TLS.
        let one = held(attached(json!("console")), vec![set.clone()]).paths().remove(0);
        assert_eq!(one.via(), "Gateway infra/edge \u{b7} console \u{b7} HTTPS 443 \u{b7} ListenerSet tenant");
        assert_eq!(one.hosts, ["console.tenant.example.com"]);
        assert!(one.tls && one.backends[0].tls);
        let parent = &one.parents[0];
        assert_eq!((parent.kind.as_str(), parent.found), ("Gateway", Some(true)));
        assert_eq!(parent.gateway, ObjKey::new(Some("infra"), "edge"));
        assert_eq!(parent.through, Some(ObjKey::new(Some("tenants"), "tenant")));
        // No section: every listener of the set.
        let all = held(attached(Value::Null), vec![set.clone()]).paths().remove(0);
        assert_eq!(
            all.via(),
            "Gateway infra/edge \u{b7} console \u{b7} HTTPS 443, plain \u{b7} HTTP 8080 \u{b7} ListenerSet tenant"
        );
        assert_eq!(all.hosts, ["console.tenant.example.com", "plain.tenant.example.com"]);
        // A listener without TLS is not said to have it.
        let plain = held(attached(json!("plain")), vec![set.clone()]).paths().remove(0);
        assert!(!plain.tls);

        // The set is gone: that is what is wrong with the route.
        let lost = held(attached(json!("console")), Vec::new()).paths().remove(0);
        assert_eq!(lost.own, Some((Level::Warning, "ListenerSet tenants/tenant not found".to_string())));
        assert_eq!(lost.via(), "ListenerSet tenants/tenant \u{b7} console");
        // Its Gateway is gone.
        let mut orphan = held(attached(json!("console")), vec![set.clone()]);
        orphan.gateways.clear();
        assert_eq!(orphan.paths()[0].own, Some((Level::Warning, "Gateway infra/edge not found".to_string())));
        // While the sets are not read, nothing is said against the route.
        let reading = held(attached(json!("console")), vec![set.clone()]);
        let mut world = reading.world();
        world.listener_sets = None;
        let waiting = &paths(&world, &BTreeSet::new())[0];
        assert_eq!(
            (waiting.via().as_str(), waiting.parents[0].found),
            ("ListenerSet tenants/tenant \u{b7} console", None)
        );
        // The namespaces to read: the set's, and through it its Gateway's.
        let reached: Vec<String> = reaches(&held(attached(json!("console")), vec![set]).world()).into_iter().collect();
        assert_eq!(reached, ["infra", "shop", "tenants"]);
    }

    #[test]
    fn endpoints_objects_stand_in_where_there_are_no_slices() {
        let legacy = object(json!({
            "metadata": {"name": "web", "namespace": "shop"},
            "subsets": [{
                "addresses": [{"ip": "10.1.0.1", "targetRef": {"kind": "Pod", "name": "web-a", "namespace": "shop"}}],
                "notReadyAddresses": [{"ip": "10.1.0.2", "targetRef": {"kind": "Pod", "name": "web-b"}}, {"ip": "192.0.2.9"}],
                "ports": [{"name": "http", "port": 8080}]}],
        }));
        let held = Held {
            ingresses: vec![ingress(json!({"defaultBackend": to("web", json!({"number": 80}))}))],
            services: vec![web("shop", "web")],
            legacy: vec![legacy],
            ..Held::default()
        };
        let backend = &held.paths()[0].backends[0];
        let seen: Vec<(&str, bool)> = backend.endpoints.iter().map(|e| (e.name.as_str(), e.ready)).collect();
        assert_eq!(seen, [("192.0.2.9", false), ("web-a", true), ("web-b", false)]);
        assert_eq!(backend.endpoints[0].pod, None);
        assert_eq!(backend.state, Some((Level::Progress, "1/3 ready".to_string())));
        // A pod in two slices, one per address family, is one endpoint.
        let both = Held {
            slices: vec![slice("shop", "web", "http", &[("web-a", true)]), {
                let mut second = slice("shop", "web", "http", &[("web-a", true)]);
                second.metadata.name = Some("web-v6".to_string());
                second
            }],
            legacy: Vec::new(),
            ..held
        };
        assert_eq!(both.paths()[0].backends[0].endpoints.len(), 1);
    }

    #[test]
    fn a_service_knows_who_sends_to_it_and_namespaces_narrow_the_entries() {
        let other = object(json!({"metadata": {"name": "admin", "namespace": "ops"}, "spec": {
            "rules": [{"host": "ops.example.com", "http": {"paths": [{"path": "/", "backend": to("web", json!({"number": 80}))}]}}]}}));
        let held = Held {
            ingresses: vec![
                ingress(
                    json!({"tls": [{"secretName": "any"}], "rules": [{"host": "shop.example.com", "http": {"paths": [
                    {"path": "/", "backend": to("web", json!({"number": 80}))},
                    {"path": "/api", "backend": to("api", json!({"number": 80}))}]}}]}),
                ),
                other,
            ],
            routes: vec![route(
                "edge",
                "cross",
                json!({"hostnames": ["x.example.com"], "rules": [{"backendRefs": [{"name": "web", "namespace": "shop", "port": 80}]}]}),
            )],
            ..Held::default()
        };
        let world = held.world();
        let found = reached_by(&world, &ObjKey::new(Some("shop"), "web"));
        let seen: Vec<String> =
            found.iter().map(|r| format!("{} {} {} tls={}", r.kind, r.key, r.rule, r.tls)).collect();
        assert_eq!(
            seen,
            ["HTTPRoute edge/cross x.example.com/ tls=false", "Ingress shop/site shop.example.com/ tls=true"]
        );
        assert!(reached_by(&world, &ObjKey::new(Some("shop"), "nobody")).is_empty());
        // The Service `web` of the namespace `ops` is another one.
        assert_eq!(reached_by(&world, &ObjKey::new(Some("ops"), "web")).len(), 1);

        let chosen: BTreeSet<String> = ["ops".to_string()].into();
        let names: Vec<String> = paths(&world, &chosen).iter().map(|entry| entry.key.to_string()).collect();
        assert_eq!(names, ["ops/admin"]);
        assert_eq!(paths(&world, &BTreeSet::new()).len(), 3);
        let one = path(&world, "Ingress", &held.ingresses[0]);
        assert_eq!(one.key, ObjKey::new(Some("shop"), "site"));
    }

    #[test]
    fn the_list_of_services_says_which_have_no_endpoints() {
        let cell = |service: &DynamicObject, slices: &[DynamicObject]| match service_endpoints(service, slices.iter()) {
            CellValue::Status { label, level } => format!("{label} [{level:?}]"),
            other => format!("{other:?}"),
        };
        let web = web("shop", "web");
        assert_eq!(cell(&web, &[slice("shop", "web", "http", &[("a", true), ("b", true)])]), "2/2 [Ok]");
        assert_eq!(cell(&web, &[slice("shop", "web", "http", &[("a", true), ("b", false)])]), "1/2 [Progress]");
        assert_eq!(cell(&web, &[slice("shop", "web", "http", &[("a", false)])]), "0/1 ready [Warning]");
        assert_eq!(cell(&web, &[slice("shop", "web", "http", &[])]), "No endpoints [Warning]");
        assert_eq!(cell(&web, &[]), "No endpoints [Warning]");
        // Without a selector its endpoints are someone's to add: with
        // some it is fine, with none it is said in those words.
        let manual = service("shop", "db", json!({"ports": [{"port": 5432}]}));
        let by_hand = object(json!({
            "metadata": {"name": "db-1", "namespace": "shop", "labels": {SERVICE_NAME: "db"}},
            "endpoints": [{"addresses": ["192.0.2.10"]}], "ports": [{"port": 5432}],
        }));
        assert_eq!(cell(&manual, &[by_hand]), "1/1 [Ok]");
        assert_eq!(cell(&manual, &[]), "No manual endpoints [Warning]");
        let external = service("shop", "out", json!({"type": "ExternalName", "externalName": "x.example.org"}));
        assert_eq!(cell(&external, &[]), "Empty");
    }

    #[test]
    fn tls_hosts_match_by_name_or_wildcard() {
        assert!(host_matches("shop.example.com", "shop.example.com"));
        assert!(host_matches("*.example.com", "shop.example.com"));
        assert!(!host_matches("*.example.com", "a.shop.example.com"));
        assert!(!host_matches("*.example.com", "example.com"));
        assert!(!host_matches("shop.example.com", "api.example.com"));
    }
}
