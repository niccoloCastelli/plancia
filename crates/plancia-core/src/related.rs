//! What is related to one object, for its side panel.
//!
//! Three things, all read from the relation graph ([`crate::relation`]):
//! the owners of the object, upward; what it leads to, as a tree would
//! show under it; and what leads to it, for the few kinds where that is
//! what people look for (the Services in front of a pod, the Ingresses in
//! front of a Service, the autoscaler of a workload).
//!
//! What an object names (a pod its ConfigMaps, Secrets and node) is known
//! from the object alone. Everything else is found among objects of other
//! kinds, which the caller holds for as long as the panel shows:
//! [`needs`] says which kinds, and [`related`] looks through them. Only
//! names are ever read: no Secret is opened for this.

use std::sync::Arc;

use kube::api::DynamicObject;
use serde_json::Value;

use crate::discovery::{ApiCatalog, ResourceKind};
use crate::object::ObjKey;
use crate::relation::{Names, Reach, Relation, relations};

/// One related object. It was named or found; it may not exist (a pod
/// can name a ConfigMap that was never made).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Target {
    pub kind: ResourceKind,
    pub key: ObjKey,
}

/// What a group of related objects is to the object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Title {
    /// Its owners, the nearest first: a pod's ReplicaSet, then its Deployment.
    Owners,
    /// Objects of one kind.
    Kind(ResourceKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub title: Title,
    pub targets: Vec<Target>,
}

/// The objects of the kinds [`needs`] named, in the object's namespace
/// (all of them for a kind without namespaces).
pub type Pool = [(ResourceKind, Vec<Arc<DynamicObject>>)];

/// How far the owners are followed upward.
const MAX_OWNERS: usize = 4;

/// The kinds that lead to `kind`: `(group, kind, through its pods)`. With
/// the flag the object is a workload and what selects pods is matched
/// against the labels its pod template gives them.
fn leading_to(kind: &ResourceKind) -> &'static [(&'static str, &'static str, bool)] {
    const GATEWAY: &str = "gateway.networking.k8s.io";
    match (kind.group.as_str(), kind.kind.as_str()) {
        ("", "Pod") => &[("", "Service", false)],
        ("", "Service") => &[
            ("networking.k8s.io", "Ingress", false),
            (GATEWAY, "HTTPRoute", false),
            (GATEWAY, "GRPCRoute", false),
            (GATEWAY, "TCPRoute", false),
            (GATEWAY, "TLSRoute", false),
            (GATEWAY, "UDPRoute", false),
        ],
        // The Certificate that writes a Secret.
        ("", "Secret") => &[(crate::certs::GROUP, "Certificate", false)],
        ("apps", "Deployment" | "StatefulSet") => &[
            ("", "Service", true),
            ("autoscaling", "HorizontalPodAutoscaler", false),
            ("policy", "PodDisruptionBudget", true),
        ],
        ("apps", "DaemonSet") => &[("", "Service", true), ("policy", "PodDisruptionBudget", true)],
        _ => &[],
    }
}

/// The kinds whose owners are followed further up: a pod's ReplicaSet is
/// owned by a Deployment, its Job by a CronJob.
fn owners_above(kind: &ResourceKind) -> &'static [(&'static str, &'static str)] {
    if kind.is("", "Pod") { &[("apps", "ReplicaSet"), ("batch", "Job")] } else { &[] }
}

/// Whether the children of a relation of `kind` are looked for among the
/// objects of their kind. Not when the parent names them, and not across
/// every namespace: what a node or a namespace holds is its tree, and for
/// a node the honeycomb.
fn looked_for(kind: &ResourceKind, relation: &Relation, child: &ResourceKind) -> bool {
    relation.names == Names::No
        && match relation.reach {
            Reach::Own => kind.namespaced || !child.namespaced,
            // The few kinds that attach themselves from any namespace:
            // the routes of a Gateway, what reads a Flux source.
            Reach::All => true,
            // What a release installed elsewhere is its tree.
            Reach::In(_) | Reach::Named => false,
        }
}

/// Whether the objects of `needed`, one of the kinds [`needs`] named for
/// `kind`, are looked for in every namespace rather than in the object's.
pub fn spans(kind: &ResourceKind, needed: &ResourceKind) -> bool {
    relations(kind)
        .iter()
        .any(|relation| needed.is(relation.group, relation.kind) && matches!(relation.reach, Reach::All))
}

/// The kinds [`related`] looks through for an object of `kind`, each
/// once: the caller holds their objects in the object's namespace.
pub fn needs(kind: &ResourceKind, catalog: &ApiCatalog) -> Vec<ResourceKind> {
    let mut kinds: Vec<ResourceKind> = Vec::new();
    let mut add = |found: Option<&ResourceKind>| {
        if let Some(found) = found.filter(|found| !kinds.contains(found)) {
            kinds.push(found.clone());
        }
    };
    for (group, name) in owners_above(kind) {
        add(catalog.find(group, name));
    }
    for relation in relations(kind) {
        add(catalog.find(relation.group, relation.kind).filter(|child| looked_for(kind, &relation, child)));
    }
    for (group, name, _) in leading_to(kind) {
        add(catalog.find(group, name));
    }
    kinds
}

fn pool_of<'a>(pool: &'a Pool, kind: &ResourceKind) -> &'a [Arc<DynamicObject>] {
    pool.iter().find(|(held, _)| held == kind).map(|(_, objects)| objects.as_slice()).unwrap_or_default()
}

/// The owners an object names, as targets: of the kinds the cluster
/// serves, in the object's namespace when their kind lives in one.
fn owners_of(object: &DynamicObject, catalog: &ApiCatalog) -> Vec<Target> {
    let mut owners: Vec<_> = object.metadata.owner_references.iter().flatten().collect();
    // The controller is the owner that matters most.
    owners.sort_by_key(|owner| owner.controller != Some(true));
    owners
        .into_iter()
        .filter_map(|owner| {
            let group = owner.api_version.rsplit_once('/').map_or("", |(group, _)| group);
            let kind = catalog.find(group, &owner.kind)?;
            let namespace = object.metadata.namespace.as_deref().filter(|_| kind.namespaced);
            Some(Target { kind: kind.clone(), key: ObjKey::new(namespace, &owner.name) })
        })
        .collect()
}

/// A stand-in for the pods of a workload: its namespace and the labels
/// its template gives them.
fn template_pod(workload: &DynamicObject) -> DynamicObject {
    let labels = workload.data.pointer("/spec/template/metadata/labels").and_then(Value::as_object);
    let mut pod = DynamicObject::new("", &kube::api::ApiResource::erase::<k8s_openapi::api::core::v1::Pod>(&()));
    pod.metadata.namespace.clone_from(&workload.metadata.namespace);
    pod.metadata.labels =
        labels.map(|labels| labels.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect());
    pod
}

/// The groups of what is related to `object` of `kind`, in the order a
/// panel shows them: owners, what it leads to, what leads to it. A group
/// with nothing in it is left out.
pub fn related(kind: &ResourceKind, object: &DynamicObject, catalog: &ApiCatalog, pool: &Pool) -> Vec<Group> {
    let own = Target { kind: kind.clone(), key: ObjKey::of(object) };
    let mut groups: Vec<Group> = Vec::new();
    let mut add = |title: Title, found: Vec<Target>| {
        let at = groups.iter().position(|group| group.title == title).unwrap_or_else(|| {
            groups.push(Group { title, targets: Vec::new() });
            groups.len() - 1
        });
        for target in found {
            if target != own && !groups[at].targets.contains(&target) {
                groups[at].targets.push(target);
            }
        }
    };

    // Upward: the owners, and theirs where their objects are held.
    let mut chain: Vec<Target> = Vec::new();
    let mut level = owners_of(object, catalog);
    while !level.is_empty() && chain.len() < MAX_OWNERS {
        let mut above = Vec::new();
        for owner in level {
            if owner == own || chain.contains(&owner) {
                continue;
            }
            let held = pool_of(pool, &owner.kind).iter().find(|held| ObjKey::of(held) == owner.key);
            above.extend(held.into_iter().flat_map(|held| owners_of(held, catalog)));
            chain.push(owner);
        }
        level = above;
    }
    add(Title::Owners, chain);

    // Downward: what a tree would show under it.
    for relation in relations(kind) {
        let Some(child) = catalog.find(relation.group, relation.kind) else { continue };
        let mut found: Vec<Target> = match relation.named(object, child.namespaced) {
            Some(keys) => keys.into_iter().map(|key| Target { kind: child.clone(), key }).collect(),
            None if looked_for(kind, &relation, child) => pool_of(pool, child)
                .iter()
                .filter(|held| relation.holds(object, kind.namespaced, held, child.namespaced))
                .map(|held| Target { kind: child.clone(), key: ObjKey::of(held) })
                .collect(),
            None => Vec::new(),
        };
        found.sort();
        add(Title::Kind(child.clone()), found);
    }

    // And what leads to it.
    for (group, name, through_pods) in leading_to(kind) {
        let Some(parent) = catalog.find(group, name) else { continue };
        let stand_in = through_pods.then(|| template_pod(object));
        let (child, child_is): (&DynamicObject, (&str, &str)) = match &stand_in {
            Some(pod) => (pod, ("", "Pod")),
            None => (object, (kind.group.as_str(), kind.kind.as_str())),
        };
        // A workload without labels on its pods is selected by nothing.
        if stand_in.as_ref().is_some_and(|pod| pod.metadata.labels.as_ref().is_none_or(|labels| labels.is_empty())) {
            continue;
        }
        let towards: Vec<Relation> =
            relations(parent).into_iter().filter(|relation| (relation.group, relation.kind) == child_is).collect();
        let mut found: Vec<Target> = pool_of(pool, parent)
            .iter()
            .filter(|held| towards.iter().any(|relation| relation.holds(held, parent.namespaced, child, true)))
            .map(|held| Target { kind: parent.clone(), key: ObjKey::of(held) })
            .collect();
        found.sort();
        add(Title::Kind(parent.clone()), found);
    }

    groups.retain(|group| !group.targets.is_empty());
    groups
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn catalog() -> ApiCatalog {
        let kind = |group: &str, kind: &str, plural: &str, namespaced: bool| {
            ResourceKind::new(group, "v1", kind, plural, namespaced)
        };
        ApiCatalog::from_kinds(vec![
            kind("", "Pod", "pods", true),
            kind("", "Node", "nodes", false),
            kind("", "Service", "services", true),
            kind("", "ConfigMap", "configmaps", true),
            kind("", "Secret", "secrets", true),
            kind("", "ServiceAccount", "serviceaccounts", true),
            kind("", "PersistentVolumeClaim", "persistentvolumeclaims", true),
            kind("apps", "Deployment", "deployments", true),
            kind("apps", "ReplicaSet", "replicasets", true),
            kind("batch", "Job", "jobs", true),
            kind("networking.k8s.io", "Ingress", "ingresses", true),
            kind("autoscaling", "HorizontalPodAutoscaler", "horizontalpodautoscalers", true),
            kind("policy", "PodDisruptionBudget", "poddisruptionbudgets", true),
        ])
    }

    fn object(value: Value) -> Arc<DynamicObject> {
        Arc::new(serde_json::from_value(value).unwrap())
    }

    fn owned(name: &str, uid: &str, owner: Option<(&str, &str, &str)>) -> Value {
        let owners: Vec<Value> = owner
            .into_iter()
            .map(|(kind, name, uid)| {
                let version = if kind == "Job" { "batch/v1" } else { "apps/v1" };
                json!({"apiVersion": version, "kind": kind, "name": name, "uid": uid, "controller": true})
            })
            .collect();
        json!({"name": name, "namespace": "shop", "uid": uid, "labels": {"app": "web"}, "ownerReferences": owners})
    }

    fn pool(
        catalog: &ApiCatalog,
        held: &[(&str, Vec<Arc<DynamicObject>>)],
    ) -> Vec<(ResourceKind, Vec<Arc<DynamicObject>>)> {
        held.iter().map(|(plural, objects)| (catalog.lookup(plural).unwrap().clone(), objects.clone())).collect()
    }

    /// The groups as `title: kind/name, ...` lines.
    fn said(groups: &[Group]) -> Vec<String> {
        groups
            .iter()
            .map(|group| {
                let title = match &group.title {
                    Title::Owners => "Owners",
                    Title::Kind(kind) => kind.kind.as_str(),
                };
                let names: Vec<String> = group.targets.iter().map(|t| format!("{}/{}", t.kind.kind, t.key)).collect();
                format!("{title}: {}", names.join(", "))
            })
            .collect()
    }

    fn web_pod() -> Arc<DynamicObject> {
        object(json!({
            "metadata": owned("web-a", "pod-a", Some(("ReplicaSet", "web-1", "rs-1"))),
            "spec": {
                "nodeName": "node-1", "serviceAccountName": "web",
                "containers": [{"name": "main", "envFrom": [{"secretRef": {"name": "env"}}]}],
                "volumes": [{"configMap": {"name": "settings"}}, {"persistentVolumeClaim": {"claimName": "data"}}],
            },
        }))
    }

    fn service(name: &str, namespace: &str, app: &str) -> Arc<DynamicObject> {
        object(json!({"metadata": {"name": name, "namespace": namespace}, "spec": {"selector": {"app": app}}}))
    }

    #[test]
    fn a_pod_names_what_it_uses_and_its_owners_are_followed_upward() {
        let catalog = catalog();
        let pod_kind = catalog.find("", "Pod").unwrap();
        let wanted: Vec<String> = needs(pod_kind, &catalog).iter().map(|kind| kind.kind.clone()).collect();
        // Nothing the pod names is looked through, a Secret least of all.
        assert_eq!(wanted, ["ReplicaSet", "Job", "Service"]);

        let set = object(json!({"metadata": owned("web-1", "rs-1", Some(("Deployment", "web", "d-1")))}));
        let held = pool(
            &catalog,
            &[
                ("replicasets", vec![set]),
                ("services", vec![service("web", "shop", "web"), service("api", "shop", "api")]),
            ],
        );
        assert_eq!(
            said(&related(pod_kind, &web_pod(), &catalog, &held)),
            [
                "Owners: ReplicaSet/shop/web-1, Deployment/shop/web",
                "ConfigMap: ConfigMap/shop/settings",
                "Secret: Secret/shop/env",
                "PersistentVolumeClaim: PersistentVolumeClaim/shop/data",
                "ServiceAccount: ServiceAccount/shop/web",
                "Node: Node/node-1",
                "Service: Service/shop/web",
            ]
        );
        // Before anything is held the pod still says what it names, and
        // its owner as far as it knows it.
        let alone = related(pod_kind, &web_pod(), &catalog, &[]);
        assert_eq!(said(&alone)[0], "Owners: ReplicaSet/shop/web-1");
        assert_eq!(alone.len(), 6);
    }

    #[test]
    fn a_service_finds_its_pods_and_what_stands_in_front_of_it() {
        let catalog = catalog();
        let kind = catalog.find("", "Service").unwrap();
        let wanted: Vec<String> = needs(kind, &catalog).iter().map(|kind| kind.kind.clone()).collect();
        // The cluster of the test serves no EndpointSlices or routes.
        assert_eq!(wanted, ["Pod", "Ingress"]);
        let other = object(json!({"metadata": {"name": "api-a", "namespace": "shop", "labels": {"app": "api"}}}));
        let ingress = |name: &str, backend: &str| {
            object(json!({"metadata": {"name": name, "namespace": "shop"},
                "spec": {"rules": [{"http": {"paths": [{"backend": {"service": {"name": backend}}}]}}]}}))
        };
        let held = pool(
            &catalog,
            &[("pods", vec![web_pod(), other]), ("ingresses", vec![ingress("site", "web"), ingress("admin", "api")])],
        );
        assert_eq!(
            said(&related(kind, &service("web", "shop", "web"), &catalog, &held)),
            ["Pod: Pod/shop/web-a", "Ingress: Ingress/shop/site"]
        );
        // The same name in another namespace is another Service.
        assert!(related(kind, &service("web", "other", "web"), &catalog, &held).is_empty());
    }

    #[test]
    fn a_workload_finds_what_selects_its_pods_and_what_scales_it() {
        let catalog = catalog();
        let kind = catalog.find("apps", "Deployment").unwrap();
        let wanted: Vec<String> = needs(kind, &catalog).iter().map(|kind| kind.kind.clone()).collect();
        assert_eq!(wanted, ["ReplicaSet", "Service", "HorizontalPodAutoscaler", "PodDisruptionBudget"]);
        let deployment = object(json!({
            "metadata": {"name": "web", "namespace": "shop", "uid": "d-1"},
            "spec": {"template": {"metadata": {"labels": {"app": "web", "tier": "front"}}}},
        }));
        let set = |name: &str, replicas: i64| {
            let mut set = json!({"metadata": owned(name, name, Some(("Deployment", "web", "d-1")))});
            set["spec"] = json!({"replicas": replicas});
            object(set)
        };
        let scaler = |name: &str, target: &str| {
            object(json!({"metadata": {"name": name, "namespace": "shop"},
                "spec": {"scaleTargetRef": {"kind": "Deployment", "name": target}}}))
        };
        let budget = object(json!({"metadata": {"name": "web", "namespace": "shop"},
            "spec": {"selector": {"matchLabels": {"tier": "front"}}}}));
        let held = pool(
            &catalog,
            &[
                // The set without pods is history, as in the tree.
                ("replicasets", vec![set("web-1", 0), set("web-2", 3)]),
                ("services", vec![service("web", "shop", "web"), service("api", "shop", "api")]),
                ("horizontalpodautoscalers", vec![scaler("web", "web"), scaler("api", "api")]),
                ("poddisruptionbudgets", vec![budget]),
            ],
        );
        assert_eq!(
            said(&related(kind, &deployment, &catalog, &held)),
            [
                "ReplicaSet: ReplicaSet/shop/web-2",
                "Service: Service/shop/web",
                "HorizontalPodAutoscaler: HorizontalPodAutoscaler/shop/web",
                "PodDisruptionBudget: PodDisruptionBudget/shop/web",
            ]
        );
        // A template without labels is selected by nothing, not by everything.
        let bare = object(json!({"metadata": {"name": "bare", "namespace": "shop", "uid": "d-2"}, "spec": {}}));
        assert!(related(kind, &bare, &catalog, &held).is_empty());
    }

    #[test]
    fn a_node_is_not_searched_for_across_the_cluster_and_nothing_is_nothing() {
        let catalog = catalog();
        let node = catalog.find("", "Node").unwrap();
        assert!(needs(node, &catalog).is_empty(), "the pods of a node are its tree and its honeycomb");
        let config = catalog.find("", "ConfigMap").unwrap();
        // A ConfigMap is related to the pods that read it.
        assert_eq!(needs(config, &catalog), [catalog.find("", "Pod").unwrap().clone()]);
        let map = object(json!({"metadata": {"name": "settings", "namespace": "shop"}}));
        let held = pool(&catalog, &[("pods", vec![web_pod()])]);
        assert_eq!(said(&related(config, &map, &catalog, &held)), ["Pod: Pod/shop/web-a"]);
        let unused = object(json!({"metadata": {"name": "unused", "namespace": "shop"}}));
        assert!(related(config, &unused, &catalog, &held).is_empty());
    }
}
