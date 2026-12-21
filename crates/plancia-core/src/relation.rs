//! The relation graph: which resources belong to a given one.
//!
//! A [`Relation`] says that objects of one kind have children of another
//! and how the two find each other: by a key both carry (an owner's UID,
//! a name that is referred to, a node name) or by a label selector. Every
//! hierarchical view asks [`relations`], so a relation added here shows
//! up everywhere at once; no view knows what a ReplicaSet is.
//!
//! An *eager* relation is followed as soon as the parent's list is on
//! screen: its children are watched with the list and rolled up into the
//! parent's row ([`Rollup`]), so a failing pod shows before anything is
//! expanded. The others are followed when a row is expanded.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use kube::api::DynamicObject;
use serde_json::Value;

use crate::discovery::ResourceKind;
use crate::object::{ObjKey, parse_time};
use crate::view::{CellValue, Level, pod_status};

/// How a parent and its children find each other.
#[derive(Debug, Clone, Copy)]
pub enum Via {
    /// They share a key: `parent` gives the keys of a parent, `child`
    /// those of a possible child.
    Keys { parent: fn(&DynamicObject) -> Vec<String>, child: fn(&DynamicObject) -> Vec<String> },
    /// The parent selects its children by their labels.
    Selector(fn(&DynamicObject) -> Option<Selector>),
}

/// Children of one kind that objects of another kind have. A parent and a
/// child that both live in a namespace must share it.
#[derive(Debug, Clone, Copy)]
pub struct Relation {
    /// The API group and the kind of the children.
    pub group: &'static str,
    pub kind: &'static str,
    pub via: Via,
    /// Watched with the parent's list and rolled up into its rows.
    pub eager: bool,
    /// Watched with the parent's list without being rolled up: the
    /// EndpointSlices of a Service, which a column of its list is read
    /// from.
    pub listed: bool,
    /// Which of the objects that match are shown; all of them without it.
    pub filter: Option<fn(&DynamicObject) -> bool>,
    /// Finding the children reads more of the parent than its metadata,
    /// so a list of parents cannot be watched as metadata only.
    pub reads_spec: bool,
    /// The children are found in every namespace, whatever namespaces were
    /// chosen for the cluster: the pods of a node. The text is the field
    /// of a child that holds the parent's name, by which the server
    /// selects them (`spec.nodeName`).
    pub everywhere: Option<&'static str>,
    /// The parent names its children, so they are known from the parent
    /// alone, without looking at any object of their kind.
    pub names: Names,
    /// Where the children live, when not in the parent's namespace.
    pub reach: Reach,
}

/// Where the children of a relation live. Unless it is [`Reach::Own`],
/// the keys of the relation say the namespace themselves (`namespace/name`).
#[derive(Debug, Clone, Copy)]
pub enum Reach {
    /// In the parent's namespace, when both live in one.
    Own,
    /// In the namespaces of the children the parent names: the objects a
    /// Flux Kustomization applied.
    Named,
    /// In the namespaces the parent says: where a HelmRelease installs.
    In(fn(&DynamicObject) -> Vec<String>),
    /// In any namespace: the routes attached to a Gateway.
    All,
}

impl Reach {
    pub fn is_own(&self) -> bool {
        matches!(self, Reach::Own)
    }

    /// The namespaces to look in for the children of `parent` through
    /// `relation`; `None` for all of them.
    pub fn namespaces(&self, relation: &Relation, parent: &DynamicObject) -> Option<Vec<String>> {
        match self {
            Reach::Own => Some(parent.metadata.namespace.clone().into_iter().collect()),
            Reach::Named => {
                let mut found: Vec<String> =
                    relation.named(parent, true).into_iter().flatten().filter_map(|key| key.namespace).collect();
                found.sort();
                found.dedup();
                Some(found)
            }
            Reach::In(places) => Some(places(parent)),
            Reach::All => None,
        }
    }
}

/// How the keys of a parent name its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// They do not: the children are found by looking at them.
    No,
    /// By name, in the parent's namespace when the child lives in one.
    Name,
    /// As `namespace/name`.
    NamespacedName,
}

impl Relation {
    pub(crate) const fn new(group: &'static str, kind: &'static str, via: Via) -> Self {
        Self {
            group,
            kind,
            via,
            eager: false,
            listed: false,
            filter: None,
            reads_spec: true,
            everywhere: None,
            names: Names::No,
            reach: Reach::Own,
        }
    }

    const fn everywhere(mut self, field: &'static str) -> Self {
        self.everywhere = Some(field);
        self
    }

    pub(crate) const fn naming(mut self, names: Names) -> Self {
        self.names = names;
        self
    }

    pub(crate) const fn reaching(mut self, reach: Reach) -> Self {
        self.reach = reach;
        self
    }

    /// Whether the children of `parent` are looked for at all: a relation
    /// that names its children across namespaces and names none has
    /// nothing to look for.
    pub fn asks(&self, parent: &DynamicObject) -> bool {
        !matches!(self.reach, Reach::Named) || self.named(parent, true).is_some_and(|keys| !keys.is_empty())
    }

    /// The children the parent names, when it does: known without any
    /// object of their kind, so they may not exist. `child_namespaced`
    /// says whether the kind of the children lives in namespaces.
    pub fn named(&self, parent: &DynamicObject, child_namespaced: bool) -> Option<Vec<ObjKey>> {
        let Via::Keys { parent: keys, .. } = self.via else { return None };
        let namespace = parent.metadata.namespace.as_deref().filter(|_| child_namespaced);
        match self.names {
            Names::No => None,
            Names::Name => Some(keys(parent).iter().map(|name| ObjKey::new(namespace, name)).collect()),
            Names::NamespacedName => Some(
                keys(parent)
                    .iter()
                    .filter_map(|key| key.split_once('/'))
                    .map(|(namespace, name)| ObjKey::new(Some(namespace), name))
                    .collect(),
            ),
        }
    }

    /// Whether `child` is a child of `parent` through this relation. For
    /// one pair; a tree asks a [`ChildIndex`] instead.
    pub fn holds(
        &self,
        parent: &DynamicObject,
        parent_namespaced: bool,
        child: &DynamicObject,
        child_namespaced: bool,
    ) -> bool {
        let same = parent.metadata.namespace == child.metadata.namespace;
        let within = match self.reach {
            Reach::Own => !(parent_namespaced && child_namespaced) || same,
            Reach::In(places) => {
                !child_namespaced || child.metadata.namespace.as_ref().is_some_and(|ns| places(parent).contains(ns))
            }
            Reach::Named | Reach::All => true,
        };
        if !within {
            return false;
        }
        if self.filter.is_some_and(|keep| !keep(child)) {
            return false;
        }
        match self.via {
            Via::Keys { parent: of_parent, child: of_child } => {
                let wanted = of_parent(parent);
                of_child(child).iter().any(|key| wanted.contains(key))
            }
            Via::Selector(selector) => {
                selector(parent).is_some_and(|selector| selector.matches(child.metadata.labels.as_ref()))
            }
        }
    }

    /// The parent's metadata is enough to find the children.
    pub(crate) const fn meta(mut self) -> Self {
        self.reads_spec = false;
        self
    }

    pub(crate) const fn eager(mut self) -> Self {
        self.eager = true;
        self
    }

    const fn listed(mut self) -> Self {
        self.listed = true;
        self
    }

    const fn only(mut self, filter: fn(&DynamicObject) -> bool) -> Self {
        self.filter = Some(filter);
        self
    }
}

const GATEWAY: &str = "gateway.networking.k8s.io";
const RBAC: &str = "rbac.authorization.k8s.io";

/// The kinds a custom resource may own: what operators create.
const OWNED_BY_CUSTOM: [(&str, &str); 10] = [
    ("apps", "Deployment"),
    ("apps", "StatefulSet"),
    ("apps", "DaemonSet"),
    ("batch", "CronJob"),
    ("batch", "Job"),
    ("", "Pod"),
    ("", "Service"),
    ("", "ConfigMap"),
    ("", "Secret"),
    ("", "PersistentVolumeClaim"),
];

/// The children objects of `kind` have, in the order a tree shows them.
pub fn relations(kind: &ResourceKind) -> Vec<Relation> {
    let owned = |group, kind| Relation::new(group, kind, Via::Keys { parent: uid, child: owners }).meta();
    let named = |group, kind, parent: fn(&DynamicObject) -> Vec<String>| {
        Relation::new(group, kind, Via::Keys { parent, child: name }).naming(Names::Name)
    };
    let pods_using =
        |child: fn(&DynamicObject) -> Vec<String>| Relation::new("", "Pod", Via::Keys { parent: name, child }).meta();
    let in_namespace = |group, kind| Relation::new(group, kind, Via::Keys { parent: name, child: namespace }).meta();
    match (kind.group.as_str(), kind.kind.as_str()) {
        ("apps", "Deployment") => vec![owned("apps", "ReplicaSet").eager().only(has_replicas)],
        ("apps", "ReplicaSet" | "StatefulSet" | "DaemonSet") | ("batch", "Job") => vec![owned("", "Pod").eager()],
        ("batch", "CronJob") => vec![owned("batch", "Job").eager()],
        ("", "Service") => vec![
            Relation::new("", "Pod", Via::Selector(service_selector)).eager(),
            Relation::new("discovery.k8s.io", "EndpointSlice", Via::Keys { parent: name, child: service_name_label })
                .meta()
                .listed(),
        ],
        ("networking.k8s.io", "Ingress") => vec![named("", "Service", ingress_services).eager()],
        (GATEWAY, "HTTPRoute" | "GRPCRoute" | "TCPRoute" | "TLSRoute" | "UDPRoute") => {
            vec![named("", "Service", route_services).eager()]
        }
        ("", "Pod") => vec![
            named("", "ConfigMap", pod_config_maps),
            named("", "Secret", pod_secrets),
            named("", "PersistentVolumeClaim", pod_claims),
            named("", "ServiceAccount", pod_service_account),
            named("", "Node", node_name),
        ],
        ("", "ConfigMap") => vec![pods_using(pod_config_maps)],
        ("", "Secret") => vec![pods_using(pod_secrets)],
        ("", "ServiceAccount") => vec![pods_using(pod_service_account)],
        ("", "PersistentVolumeClaim") => vec![
            named("", "PersistentVolume", claim_volume),
            named("storage.k8s.io", "StorageClass", storage_class),
            pods_using(pod_claims),
        ],
        ("", "PersistentVolume") => vec![
            Relation::new("", "PersistentVolumeClaim", Via::Keys { parent: volume_claim, child: namespaced_name })
                .naming(Names::NamespacedName),
            named("storage.k8s.io", "StorageClass", storage_class),
        ],
        ("storage.k8s.io", "StorageClass") => vec![
            Relation::new("", "PersistentVolume", Via::Keys { parent: name, child: storage_class }).meta(),
            Relation::new("", "PersistentVolumeClaim", Via::Keys { parent: name, child: storage_class }).meta(),
        ],
        ("autoscaling", "HorizontalPodAutoscaler") => vec![
            named("apps", "Deployment", |o| scale_target(o, "Deployment")),
            named("apps", "StatefulSet", |o| scale_target(o, "StatefulSet")),
            named("apps", "ReplicaSet", |o| scale_target(o, "ReplicaSet")),
        ],
        ("policy", "PodDisruptionBudget") => vec![Relation::new("", "Pod", Via::Selector(label_selector))],
        // A node holds pods of every namespace: the choice of namespaces
        // limits its roll-up, not what shows under it.
        ("", "Node") => vec![
            Relation::new("", "Pod", Via::Keys { parent: name, child: node_name })
                .eager()
                .meta()
                .everywhere("spec.nodeName"),
        ],
        ("", "Namespace") => vec![
            in_namespace("apps", "Deployment"),
            in_namespace("apps", "StatefulSet"),
            in_namespace("apps", "DaemonSet"),
            in_namespace("batch", "CronJob"),
            in_namespace("batch", "Job").only(has_no_owner),
            in_namespace("", "Pod").only(has_no_owner),
        ],
        (RBAC, "RoleBinding") => vec![
            named(RBAC, "Role", |o| role_ref(o, "Role")),
            named(RBAC, "ClusterRole", |o| role_ref(o, "ClusterRole")),
            Relation::new("", "ServiceAccount", Via::Keys { parent: subjects, child: namespaced_name })
                .naming(Names::NamespacedName),
        ],
        (RBAC, "ClusterRoleBinding") => vec![
            named(RBAC, "ClusterRole", |o| role_ref(o, "ClusterRole")),
            Relation::new("", "ServiceAccount", Via::Keys { parent: subjects, child: namespaced_name })
                .naming(Names::NamespacedName),
        ],
        _ => {
            let known = crate::flux::relations(kind)
                .or_else(|| crate::certs::relations(kind))
                .or_else(|| crate::gateway::relations(kind))
                .or_else(|| crate::autoscale::relations(kind));
            match known {
                Some(relations) => relations,
                // A custom resource: whatever it owns of the kinds operators create.
                None if kind.custom => OWNED_BY_CUSTOM.iter().map(|(group, kind)| owned(group, kind)).collect(),
                None => Vec::new(),
            }
        }
    }
}

/// A part of an object that is not an object itself and has children of
/// its own: a listener of a Gateway, with the routes attached to it. A
/// tree shows the parts under the object and, under each, the children of
/// the object that belong to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    /// What it is, in a word: `Listener`.
    pub word: &'static str,
    /// What it shows under a column of this title.
    pub cells: Vec<(&'static str, CellValue)>,
    pub status: Option<(Level, String)>,
}

/// The parts of `object` of `kind`; none for the kinds without parts.
pub fn parts(kind: &ResourceKind, object: &DynamicObject) -> Vec<Part> {
    if kind.is(GATEWAY, "Gateway") { crate::gateway::listeners(object) } else { Vec::new() }
}

/// Whether `child`, a child of `parent` of `kind`, belongs to its part `part`.
pub fn in_part(kind: &ResourceKind, parent: &DynamicObject, part: &str, child: &DynamicObject) -> bool {
    kind.is(GATEWAY, "Gateway") && crate::gateway::attaches(child, parent, part)
}

/// Whether finding the children of an object of `kind` reads its spec.
pub fn reads_spec(kind: &ResourceKind) -> bool {
    relations(kind).iter().any(|relation| relation.reads_spec)
}

/// Whether the rows of a list of `kind` carry a roll-up of their pods.
pub fn rolls_up(kind: &ResourceKind) -> bool {
    relations(kind).iter().any(|relation| relation.eager)
}

pub(crate) fn text(object: &DynamicObject, pointer: &str) -> Vec<String> {
    object
        .data
        .pointer(pointer)
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .into_iter()
        .collect()
}

pub(crate) fn list<'a>(value: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    value.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

pub(crate) fn strings<'a>(values: impl Iterator<Item = Option<&'a Value>>) -> Vec<String> {
    let mut found: Vec<String> = values.flatten().filter_map(Value::as_str).map(str::to_string).collect();
    found.sort();
    found.dedup();
    found
}

pub(crate) fn uid(object: &DynamicObject) -> Vec<String> {
    object.metadata.uid.clone().into_iter().collect()
}

pub(crate) fn owners(object: &DynamicObject) -> Vec<String> {
    object.metadata.owner_references.iter().flatten().map(|owner| owner.uid.clone()).collect()
}

pub(crate) fn name(object: &DynamicObject) -> Vec<String> {
    object.metadata.name.clone().into_iter().collect()
}

pub(crate) fn namespace(object: &DynamicObject) -> Vec<String> {
    object.metadata.namespace.clone().into_iter().collect()
}

/// `namespace/name`, for references that cross namespaces.
pub(crate) fn namespaced_name(object: &DynamicObject) -> Vec<String> {
    match (&object.metadata.namespace, &object.metadata.name) {
        (Some(namespace), Some(name)) => vec![format!("{namespace}/{name}")],
        _ => Vec::new(),
    }
}

fn has_no_owner(object: &DynamicObject) -> bool {
    object.metadata.owner_references.as_ref().is_none_or(Vec::is_empty)
}

/// A ReplicaSet that has or wants pods: the old ones of a Deployment are
/// its history, not its tree.
fn has_replicas(set: &DynamicObject) -> bool {
    let count = |pointer| set.data.pointer(pointer).and_then(Value::as_i64).unwrap_or(0);
    count("/spec/replicas") > 0 || count("/status/replicas") > 0
}

fn node_name(pod: &DynamicObject) -> Vec<String> {
    text(pod, "/spec/nodeName")
}

fn containers_of(pod: &DynamicObject) -> impl Iterator<Item = &Value> {
    list(&pod.data, "/spec/containers").chain(list(&pod.data, "/spec/initContainers"))
}

/// The ConfigMaps or Secrets (`what` is `configMap` or `secret`) a pod
/// reads: as volumes, projected volumes, and environment.
fn pod_sources(pod: &DynamicObject, what: &str) -> Vec<String> {
    let volume_name = if what == "secret" { "secretName" } else { "name" };
    let volumes = || list(&pod.data, "/spec/volumes");
    let direct = volumes().map(|v| v.get(what).and_then(|s| s.get(volume_name)));
    let projected =
        volumes().flat_map(|v| list(v, "/projected/sources")).map(|s| s.get(what).and_then(|s| s.get("name")));
    let from = format!("{what}Ref");
    let key = format!("{what}KeyRef");
    let env_from =
        containers_of(pod).flat_map(|c| list(c, "/envFrom")).map(|e| e.get(&from).and_then(|r| r.get("name")));
    let env = containers_of(pod)
        .flat_map(|c| list(c, "/env"))
        .map(|e| e.get("valueFrom").and_then(|v| v.get(&key)).and_then(|r| r.get("name")));
    strings(direct.chain(projected).chain(env_from).chain(env))
}

fn pod_config_maps(pod: &DynamicObject) -> Vec<String> {
    pod_sources(pod, "configMap")
}

fn pod_secrets(pod: &DynamicObject) -> Vec<String> {
    pod_sources(pod, "secret")
}

fn pod_claims(pod: &DynamicObject) -> Vec<String> {
    strings(list(&pod.data, "/spec/volumes").map(|v| v.pointer("/persistentVolumeClaim/claimName")))
}

fn pod_service_account(pod: &DynamicObject) -> Vec<String> {
    text(pod, "/spec/serviceAccountName")
}

fn claim_volume(claim: &DynamicObject) -> Vec<String> {
    text(claim, "/spec/volumeName")
}

fn storage_class(object: &DynamicObject) -> Vec<String> {
    text(object, "/spec/storageClassName")
}

fn volume_claim(volume: &DynamicObject) -> Vec<String> {
    match (text(volume, "/spec/claimRef/namespace").pop(), text(volume, "/spec/claimRef/name").pop()) {
        (Some(namespace), Some(name)) => vec![format!("{namespace}/{name}")],
        _ => Vec::new(),
    }
}

fn service_name_label(slice: &DynamicObject) -> Vec<String> {
    slice
        .metadata
        .labels
        .iter()
        .flatten()
        .filter(|(k, _)| *k == "kubernetes.io/service-name")
        .map(|(_, v)| v.clone())
        .collect()
}

fn ingress_services(ingress: &DynamicObject) -> Vec<String> {
    let default = ingress.data.pointer("/spec/defaultBackend/service/name");
    let paths = list(&ingress.data, "/spec/rules")
        .flat_map(|rule| list(rule, "/http/paths"))
        .map(|path| path.pointer("/backend/service/name"));
    strings(std::iter::once(default).chain(paths))
}

fn route_services(route: &DynamicObject) -> Vec<String> {
    let backends = list(&route.data, "/spec/rules").flat_map(|rule| list(rule, "/backendRefs"));
    strings(
        backends
            .filter(|backend| backend.get("kind").and_then(Value::as_str).is_none_or(|kind| kind == "Service"))
            .map(|backend| backend.get("name")),
    )
}

fn scale_target(autoscaler: &DynamicObject, kind: &str) -> Vec<String> {
    if autoscaler.data.pointer("/spec/scaleTargetRef/kind").and_then(Value::as_str) != Some(kind) {
        return Vec::new();
    }
    text(autoscaler, "/spec/scaleTargetRef/name")
}

fn role_ref(binding: &DynamicObject, kind: &str) -> Vec<String> {
    if binding.data.pointer("/roleRef/kind").and_then(Value::as_str) != Some(kind) {
        return Vec::new();
    }
    text(binding, "/roleRef/name")
}

/// The service accounts a binding names, as `namespace/name`.
fn subjects(binding: &DynamicObject) -> Vec<String> {
    list(&binding.data, "/subjects")
        .filter(|subject| subject["kind"] == "ServiceAccount")
        .filter_map(|subject| {
            let namespace = subject["namespace"].as_str().or(binding.metadata.namespace.as_deref())?;
            Some(format!("{namespace}/{}", subject["name"].as_str()?))
        })
        .collect()
}

/// A label selector: every label and every expression must hold.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selector {
    labels: Vec<(String, String)>,
    /// `(key, operator, values)`, as in `matchExpressions`.
    expressions: Vec<(String, String, Vec<String>)>,
}

impl Selector {
    /// A selector of exactly these labels.
    pub(crate) fn of_labels(labels: Vec<(String, String)>) -> Self {
        Self { labels, expressions: Vec::new() }
    }

    fn labels_of(value: Option<&Value>) -> Vec<(String, String)> {
        let map = value.and_then(Value::as_object);
        map.into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()
    }

    /// Whether an object with these labels is selected.
    pub fn matches(&self, labels: Option<&BTreeMap<String, String>>) -> bool {
        let get = |key: &str| labels.and_then(|labels| labels.get(key));
        self.labels.iter().all(|(key, value)| get(key) == Some(value))
            && self.expressions.iter().all(|(key, operator, values)| match operator.as_str() {
                "In" => get(key).is_some_and(|value| values.contains(value)),
                "NotIn" => get(key).is_none_or(|value| !values.contains(value)),
                "Exists" => get(key).is_some(),
                "DoesNotExist" => get(key).is_none(),
                _ => false,
            })
    }
}

/// The selector of a Service: a map of labels. A Service without one
/// selects nothing (its endpoints are managed by hand).
pub(crate) fn service_selector(service: &DynamicObject) -> Option<Selector> {
    let labels = Selector::labels_of(service.data.pointer("/spec/selector"));
    (!labels.is_empty()).then_some(Selector { labels, expressions: Vec::new() })
}

/// A `spec.selector` with `matchLabels` and `matchExpressions`. An empty
/// one selects everything in the namespace; none selects nothing.
fn label_selector(object: &DynamicObject) -> Option<Selector> {
    let selector = object.data.pointer("/spec/selector")?;
    let expressions = list(selector, "/matchExpressions")
        .map(|e| {
            let text = |key: &str| e.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
            let values = list(e, "/values").filter_map(Value::as_str).map(str::to_string).collect();
            (text("key"), text("operator"), values)
        })
        .collect();
    Some(Selector { labels: Selector::labels_of(selector.get("matchLabels")), expressions })
}

/// The possible children of one relation, arranged so that the children
/// of a parent are found without looking at every object.
#[derive(Debug, Default)]
pub struct ChildIndex {
    /// Parent and child both live in a namespace, and must share it.
    scoped: bool,
    by_key: HashMap<String, Vec<ObjKey>>,
    /// For a selector: the candidates of each namespace.
    by_namespace: HashMap<Option<String>, Vec<Arc<DynamicObject>>>,
}

impl ChildIndex {
    /// Index `children`, the objects of the child kind of `relation`.
    pub fn build<'a>(
        relation: &Relation,
        parent_namespaced: bool,
        child_namespaced: bool,
        children: impl Iterator<Item = &'a Arc<DynamicObject>>,
    ) -> Self {
        let scoped = parent_namespaced && child_namespaced && relation.reach.is_own();
        let mut index = Self { scoped, ..Self::default() };
        for child in children.filter(|child| relation.filter.is_none_or(|keep| keep(child))) {
            match relation.via {
                Via::Keys { child: keys, .. } => {
                    for key in keys(child) {
                        let key = index.scope(child.metadata.namespace.as_deref(), key);
                        index.by_key.entry(key).or_default().push(ObjKey::of(child));
                    }
                }
                Via::Selector(_) => {
                    index.by_namespace.entry(child.metadata.namespace.clone()).or_default().push(child.clone())
                }
            }
        }
        index
    }

    fn scope(&self, namespace: Option<&str>, key: String) -> String {
        match namespace {
            Some(namespace) if self.scoped => format!("{namespace}\n{key}"),
            _ => key,
        }
    }

    /// The children of `parent`, by namespace and name.
    pub fn children(&self, relation: &Relation, parent: &DynamicObject) -> Vec<ObjKey> {
        let mut found: Vec<ObjKey> = match relation.via {
            Via::Keys { parent: keys, .. } => keys(parent)
                .into_iter()
                .filter_map(|key| self.by_key.get(&self.scope(parent.metadata.namespace.as_deref(), key)))
                .flatten()
                .cloned()
                .collect(),
            Via::Selector(selector) => match selector(parent) {
                Some(selector) => {
                    let places = relation.reach.namespaces(relation, parent);
                    self.by_namespace
                        .iter()
                        .filter(|(namespace, _)| match (&places, namespace) {
                            (Some(places), Some(namespace)) => places.contains(namespace),
                            _ => true,
                        })
                        .flat_map(|(_, held)| held)
                        .filter(|child| selector.matches(child.metadata.labels.as_ref()))
                        .map(|child| ObjKey::of(child))
                        .collect()
                }
                None => Vec::new(),
            },
        };
        found.sort();
        found.dedup();
        found
    }
}

/// Whether a container of the pod was killed for using too much memory:
/// its last termination, or the one it is in, has the reason `OOMKilled`.
pub fn oom_killed(pod: &DynamicObject) -> bool {
    let statuses = list(&pod.data, "/status/containerStatuses").chain(list(&pod.data, "/status/initContainerStatuses"));
    statuses.into_iter().any(container_oom_killed)
}

fn container_oom_killed(status: &Value) -> bool {
    ["/state/terminated/reason", "/lastState/terminated/reason"]
        .iter()
        .any(|pointer| status.pointer(pointer).and_then(Value::as_str) == Some("OOMKilled"))
}

/// How the pods under a row stand, so that a problem shows on the parent
/// while the tree is closed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rollup {
    /// Pods that have not completed.
    pub pods: usize,
    /// Of those, the ones that run with every container ready.
    pub ready: usize,
    /// Pods that ran to completion.
    pub done: usize,
    /// Pods with a container that was OOM-killed.
    pub oom: usize,
    /// What is wrong, as `(level, word, how many pods)`.
    problems: Vec<(Level, String, usize)>,
}

impl Rollup {
    pub fn add_pod(&mut self, pod: &DynamicObject) {
        if oom_killed(pod) {
            self.oom += 1;
        }
        let CellValue::Status { label, level } = pod_status(pod) else { return };
        match level {
            Level::Inactive => {
                self.done += 1;
                return;
            }
            Level::Ok => self.ready += 1,
            Level::Progress => {}
            Level::Error | Level::Warning | Level::Unknown => {
                match self.problems.iter_mut().find(|(_, word, _)| *word == label) {
                    Some(problem) => problem.2 += 1,
                    None => self.problems.push((level, label, 1)),
                }
            }
        }
        self.pods += 1;
    }

    /// The worst problem: the most severe, and of those the most common.
    pub fn worst(&self) -> Option<&(Level, String, usize)> {
        self.problems
            .iter()
            .max_by(|a, b| (a.0.severity(), a.2).cmp(&(b.0.severity(), b.2)).then_with(|| b.1.cmp(&a.1)))
    }

    /// What is wrong, as a status that stands in for the parent's own:
    /// `1 CrashLoopBackOff`. `None` while no pod has a problem.
    pub fn problem(&self) -> Option<CellValue> {
        self.worst().map(|(level, word, count)| CellValue::Status { label: format!("{count} {word}"), level: *level })
    }

    /// The roll-up as one cell: ready pods of all, and the worst problem,
    /// e.g. `3/4 · 1 CrashLoopBackOff`. Empty when there are no pods.
    pub fn cell(&self) -> CellValue {
        let ratio = format!("{}/{}", self.ready, self.pods);
        match self.worst() {
            _ if self.pods == 0 && self.done == 0 => CellValue::Empty,
            _ if self.pods == 0 => {
                CellValue::Status { label: format!("{} completed", self.done), level: Level::Inactive }
            }
            Some((level, word, count)) => {
                CellValue::Status { label: format!("{ratio} \u{b7} {count} {word}"), level: *level }
            }
            None if self.ready == self.pods => CellValue::Status { label: ratio, level: Level::Ok },
            None => CellValue::Status { label: ratio, level: Level::Progress },
        }
    }
}

/// A container of a pod, as a row under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub name: String,
    /// An init container (a sidecar is one too).
    pub init: bool,
    pub image: String,
    pub ready: bool,
    pub restarts: i64,
    /// The state in the words of the API: `Running`, the reason it waits
    /// or the reason it ended.
    pub status: String,
    pub level: Level,
    /// When it entered that state, in Unix seconds.
    pub since: Option<i64>,
    pub oom_killed: bool,
}

/// The containers of a pod, init containers first, as its spec has them.
pub fn containers(pod: &DynamicObject) -> Vec<Container> {
    let of = |spec: &str, statuses: &str, init: bool| -> Vec<Container> {
        list(&pod.data, spec)
            .map(|container| {
                let name = container["name"].as_str().unwrap_or_default();
                let status = list(&pod.data, statuses).find(|status| status["name"] == name);
                let state = status.map(|status| &status["state"]);
                let time =
                    |pointer: &str| state.and_then(|s| s.pointer(pointer)).and_then(Value::as_str).and_then(parse_time);
                let ready = status.is_some_and(|status| status["ready"] == true);
                let terminated = state.and_then(|state| state.get("terminated"));
                let waiting = state.and_then(|state| state.pointer("/waiting/reason")).and_then(Value::as_str);
                let (word, level, since) = if let Some(reason) = waiting.filter(|reason| !reason.is_empty()) {
                    let level = match reason {
                        "ContainerCreating" | "PodInitializing" => Level::Progress,
                        _ => Level::Error,
                    };
                    (reason.to_string(), level, None)
                } else if let Some(terminated) = terminated {
                    let code = terminated["exitCode"].as_i64().unwrap_or(0);
                    let word = match terminated["reason"].as_str().filter(|reason| !reason.is_empty()) {
                        Some(reason) => reason.to_string(),
                        None => format!("ExitCode:{code}"),
                    };
                    (word, if code == 0 { Level::Inactive } else { Level::Error }, time("/terminated/finishedAt"))
                } else if state.is_some_and(|state| state.get("running").is_some()) {
                    // An init container that runs is a sidecar when it has
                    // started, and otherwise still at work.
                    let level = match (ready, init) {
                        (true, _) => Level::Ok,
                        (false, true) => Level::Progress,
                        (false, false) => Level::Warning,
                    };
                    ("Running".to_string(), level, time("/running/startedAt"))
                } else {
                    ("Waiting".to_string(), Level::Progress, None)
                };
                Container {
                    name: name.to_string(),
                    init,
                    image: container["image"].as_str().unwrap_or_default().to_string(),
                    ready,
                    restarts: status.and_then(|status| status["restartCount"].as_i64()).unwrap_or(0),
                    status: word,
                    level,
                    since,
                    oom_killed: status.is_some_and(container_oom_killed),
                }
            })
            .collect()
    };
    let mut all = of("/spec/initContainers", "/status/initContainerStatuses", true);
    all.extend(of("/spec/containers", "/status/containerStatuses", false));
    all
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(value: Value) -> Arc<DynamicObject> {
        Arc::new(serde_json::from_value(value).unwrap())
    }

    fn kind(group: &str, kind: &str, namespaced: bool) -> ResourceKind {
        ResourceKind::new(group, "v1", kind, &format!("{}s", kind.to_lowercase()), namespaced)
    }

    fn pod(namespace: &str, name: &str, owner: &str, labels: Value, status: Value) -> Arc<DynamicObject> {
        object(json!({
            "metadata": {"name": name, "namespace": namespace, "labels": labels,
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "x", "uid": owner}]},
            "spec": {"nodeName": "node-1", "containers": [{"name": "main"}]},
            "status": status,
        }))
    }

    fn running() -> Value {
        json!({"phase": "Running", "containerStatuses": [{"name": "main", "ready": true, "state": {"running": {}}}]})
    }

    fn crashing() -> Value {
        json!({"phase": "Running", "containerStatuses": [{"name": "main", "ready": false, "restartCount": 9,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}},
            "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}}]})
    }

    fn names(keys: &[ObjKey]) -> Vec<&str> {
        keys.iter().map(|key| key.name.as_str()).collect()
    }

    #[test]
    fn owners_find_their_children_by_uid() {
        let relation = relations(&kind("apps", "ReplicaSet", true)).remove(0);
        assert!(relation.eager && (relation.group, relation.kind) == ("", "Pod"));
        let pods = [
            pod("shop", "web-b", "rs-1", json!({}), running()),
            pod("shop", "web-a", "rs-1", json!({}), running()),
            pod("shop", "api-a", "rs-2", json!({}), running()),
        ];
        let index = ChildIndex::build(&relation, true, true, pods.iter());
        let set = object(json!({"metadata": {"name": "web", "namespace": "shop", "uid": "rs-1"}}));
        assert_eq!(names(&index.children(&relation, &set)), ["web-a", "web-b"]);
        let other = object(json!({"metadata": {"name": "none", "namespace": "shop", "uid": "rs-9"}}));
        assert!(index.children(&relation, &other).is_empty());

        // A Deployment shows the ReplicaSets that have pods, not its history.
        let relation = relations(&kind("apps", "Deployment", true)).remove(0);
        let owned = |name: &str, replicas: i64| {
            object(json!({"metadata": {"name": name, "namespace": "shop",
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": "web", "uid": "d-1"}]},
                "spec": {"replicas": replicas}, "status": {"replicas": replicas}}))
        };
        let sets = [owned("web-old", 0), owned("web-new", 3)];
        let index = ChildIndex::build(&relation, true, true, sets.iter());
        let deployment = object(json!({"metadata": {"name": "web", "namespace": "shop", "uid": "d-1"}}));
        assert_eq!(names(&index.children(&relation, &deployment)), ["web-new"]);
    }

    #[test]
    fn services_select_pods_in_their_namespace_and_nodes_hold_pods() {
        let relation = relations(&kind("", "Service", true)).remove(0);
        let pods = [
            pod("shop", "web-a", "rs-1", json!({"app": "web", "tier": "front"}), running()),
            pod("shop", "api-a", "rs-2", json!({"app": "api"}), running()),
            pod("other", "web-z", "rs-3", json!({"app": "web"}), running()),
        ];
        let index = ChildIndex::build(&relation, true, true, pods.iter());
        let service = |selector: Value| {
            object(json!({"metadata": {"name": "web", "namespace": "shop"}, "spec": {"selector": selector}}))
        };
        assert_eq!(names(&index.children(&relation, &service(json!({"app": "web"})))), ["web-a"]);
        assert!(index.children(&relation, &service(json!({"app": "web", "tier": "back"}))).is_empty());
        assert!(index.children(&relation, &service(json!({}))).is_empty(), "no selector selects nothing");

        // A node is not in a namespace: its pods come from all of them.
        let relation = relations(&kind("", "Node", false)).remove(0);
        let index = ChildIndex::build(&relation, false, true, pods.iter());
        let node = object(json!({"metadata": {"name": "node-1"}}));
        assert_eq!(index.children(&relation, &node).len(), 3);

        // matchExpressions, as a PodDisruptionBudget has them.
        let budget = object(json!({"metadata": {"name": "b", "namespace": "shop"}, "spec": {"selector": {
            "matchLabels": {"app": "web"},
            "matchExpressions": [{"key": "tier", "operator": "In", "values": ["front", "edge"]}]}}}));
        let selector = label_selector(&budget).unwrap();
        assert!(selector.matches(pods[0].metadata.labels.as_ref()));
        assert!(!selector.matches(pods[1].metadata.labels.as_ref()));
    }

    #[test]
    fn a_pod_names_what_it_reads_and_is_found_by_it() {
        let pod = object(json!({
            "metadata": {"name": "web", "namespace": "shop"},
            "spec": {
                "serviceAccountName": "web", "nodeName": "node-1",
                "containers": [{"name": "main",
                    "envFrom": [{"secretRef": {"name": "env"}}],
                    "env": [{"valueFrom": {"configMapKeyRef": {"name": "flags"}}}]}],
                "volumes": [
                    {"configMap": {"name": "settings"}},
                    {"secret": {"secretName": "tls"}},
                    {"persistentVolumeClaim": {"claimName": "data"}},
                    {"projected": {"sources": [{"configMap": {"name": "ca"}}, {"secret": {"name": "token"}}]}},
                ],
            },
        }));
        assert_eq!(pod_config_maps(&pod), ["ca", "flags", "settings"]);
        assert_eq!(pod_secrets(&pod), ["env", "tls", "token"]);
        assert_eq!(pod_claims(&pod), ["data"]);
        let of_pod = relations(&kind("", "Pod", true));
        let kinds: Vec<&str> = of_pod.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, ["ConfigMap", "Secret", "PersistentVolumeClaim", "ServiceAccount", "Node"]);
        assert!(of_pod.iter().all(|r| !r.eager));

        // The other way round: the pods that use a ConfigMap.
        let relation = relations(&kind("", "ConfigMap", true)).remove(0);
        let index = ChildIndex::build(&relation, true, true, std::iter::once(&pod));
        let map = object(json!({"metadata": {"name": "settings", "namespace": "shop"}}));
        assert_eq!(names(&index.children(&relation, &map)), ["web"]);
        let elsewhere = object(json!({"metadata": {"name": "settings", "namespace": "other"}}));
        assert!(index.children(&relation, &elsewhere).is_empty(), "a name in another namespace is another object");
    }

    #[test]
    fn references_between_other_kinds() {
        let ingress = object(json!({"metadata": {"name": "i", "namespace": "shop"}, "spec": {
            "defaultBackend": {"service": {"name": "fallback"}},
            "rules": [{"http": {"paths": [{"backend": {"service": {"name": "web"}}},
                                          {"backend": {"service": {"name": "api"}}}]}}]}}));
        assert_eq!(ingress_services(&ingress), ["api", "fallback", "web"]);
        let route = object(json!({"metadata": {"name": "r", "namespace": "shop"}, "spec": {"rules": [
            {"backendRefs": [{"name": "web", "port": 80}, {"kind": "Other", "name": "x"}]}]}}));
        assert_eq!(route_services(&route), ["web"]);
        let autoscaler = object(json!({"metadata": {"name": "h", "namespace": "shop"},
            "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "web"}}}));
        assert_eq!(scale_target(&autoscaler, "Deployment"), ["web"]);
        assert!(scale_target(&autoscaler, "StatefulSet").is_empty());
        let binding = object(json!({"metadata": {"name": "b", "namespace": "shop"},
            "roleRef": {"kind": "ClusterRole", "name": "view"},
            "subjects": [{"kind": "ServiceAccount", "name": "web"},
                         {"kind": "ServiceAccount", "name": "ci", "namespace": "tools"}, {"kind": "User", "name": "u"}]}));
        assert_eq!(role_ref(&binding, "ClusterRole"), ["view"]);
        assert!(role_ref(&binding, "Role").is_empty());
        assert_eq!(subjects(&binding), ["shop/web", "tools/ci"]);
        // A custom resource may own what operators create; other kinds have no tree.
        let mut custom = kind("example.test", "Widget", true);
        custom.custom = true;
        assert_eq!(relations(&custom).len(), OWNED_BY_CUSTOM.len());
        assert!(relations(&kind("", "LimitRange", true)).is_empty());
        assert!(rolls_up(&kind("apps", "Deployment", true)) && !rolls_up(&kind("", "Pod", true)));
    }

    #[test]
    fn pods_roll_up_into_one_cell() {
        let mut rollup = Rollup::default();
        assert_eq!(rollup.cell(), CellValue::Empty);
        for _ in 0..3 {
            rollup.add_pod(&pod("shop", "a", "rs", json!({}), running()));
        }
        assert_eq!(rollup.cell(), CellValue::Status { label: "3/3".into(), level: Level::Ok });
        rollup.add_pod(&pod("shop", "b", "rs", json!({}), crashing()));
        assert_eq!(
            rollup.cell(),
            CellValue::Status { label: "3/4 \u{b7} 1 CrashLoopBackOff".into(), level: Level::Error }
        );
        assert_eq!(rollup.oom, 1);
        // A pod that is starting is not a problem, and one that completed is not counted.
        let mut starting = Rollup::default();
        starting.add_pod(&pod("shop", "c", "rs", json!({}), json!({"phase": "Pending"})));
        assert_eq!(starting.cell(), CellValue::Status { label: "0/1".into(), level: Level::Progress });
        let mut done = Rollup::default();
        done.add_pod(&pod("shop", "d", "job", json!({}), json!({"phase": "Succeeded"})));
        assert_eq!(done.cell(), CellValue::Status { label: "1 completed".into(), level: Level::Inactive });
    }

    #[test]
    fn containers_are_rows_of_their_pod() {
        let pod = object(json!({
            "metadata": {"name": "web", "namespace": "shop"},
            "spec": {"initContainers": [{"name": "migrate", "image": "m:1"}],
                     "containers": [{"name": "main", "image": "web:1"}, {"name": "proxy", "image": "p:2"}]},
            "status": {
                "initContainerStatuses": [{"name": "migrate", "state": {"terminated": {"reason": "Completed", "exitCode": 0}}}],
                "containerStatuses": [
                    {"name": "main", "ready": false, "restartCount": 4,
                     "state": {"waiting": {"reason": "CrashLoopBackOff"}},
                     "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}},
                    {"name": "proxy", "ready": true, "state": {"running": {"startedAt": "2026-12-01T00:00:00Z"}}},
                ],
            },
        }));
        let all = containers(&pod);
        let seen: Vec<(&str, &str, Level)> =
            all.iter().map(|c| (c.name.as_str(), c.status.as_str(), c.level)).collect();
        assert_eq!(
            seen,
            [
                ("migrate", "Completed", Level::Inactive),
                ("main", "CrashLoopBackOff", Level::Error),
                ("proxy", "Running", Level::Ok),
            ]
        );
        assert!(all[0].init && !all[1].init);
        assert!(all[1].oom_killed && !all[2].oom_killed && all[1].restarts == 4);
        assert_eq!(all[2].since, parse_time("2026-12-01T00:00:00Z"));
        assert!(oom_killed(&pod));
    }
}
