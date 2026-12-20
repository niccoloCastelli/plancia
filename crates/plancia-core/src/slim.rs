//! Slim objects: what the store keeps of the kinds that come in thousands.
//!
//! A whole Pod as a JSON tree costs about 30 kB of memory, most of it
//! fields no list, tree or roll-up ever reads: probes, resources, volume
//! mounts, tolerations, conditions, annotations. The store therefore keeps
//! only the fields named here for these kinds, and the detail panel reads
//! the whole object from the cluster when one is selected, as it does for
//! lists that are watched as metadata only.
//!
//! What is kept is data, like the list views: add a path here when a
//! column or a relation starts reading it.

use kube::api::DynamicObject;
use serde_json::Value;

use crate::discovery::ResourceKind;

/// What to keep of a JSON value.
enum Keep {
    /// The value as it is.
    All,
    /// Of an object, these fields; of a list, these fields of every entry.
    Fields(&'static [(&'static str, Keep)]),
    /// Like `Fields`, for a list of references: entries left with nothing
    /// in them are dropped.
    Refs(&'static [(&'static str, Keep)]),
}

use Keep::{All, Fields, Refs};

const NAME: Keep = Fields(&[("name", All)]);

const CONTAINER: Keep = Fields(&[
    ("name", All),
    ("image", All),
    // What the cluster page adds up: requests and limits.
    ("resources", Fields(&[("requests", All), ("limits", All)])),
    ("envFrom", Refs(&[("configMapRef", NAME), ("secretRef", NAME)])),
    ("env", Refs(&[("valueFrom", Fields(&[("configMapKeyRef", NAME), ("secretKeyRef", NAME)]))])),
]);

const TERMINATED: Keep =
    Fields(&[("reason", All), ("exitCode", All), ("signal", All), ("startedAt", All), ("finishedAt", All)]);

const CONTAINER_STATUS: Keep = Fields(&[
    ("name", All),
    ("ready", All),
    ("started", All),
    ("restartCount", All),
    (
        "state",
        Fields(&[
            ("waiting", Fields(&[("reason", All)])),
            ("running", Fields(&[("startedAt", All)])),
            ("terminated", TERMINATED),
        ]),
    ),
    ("lastState", Fields(&[("terminated", TERMINATED)])),
]);

const POD: Keep = Fields(&[
    (
        "spec",
        Fields(&[
            ("nodeName", All),
            ("serviceAccountName", All),
            ("containers", CONTAINER),
            ("initContainers", CONTAINER),
            (
                "volumes",
                Refs(&[
                    ("configMap", NAME),
                    ("secret", Fields(&[("secretName", All)])),
                    ("persistentVolumeClaim", Fields(&[("claimName", All)])),
                    ("projected", Fields(&[("sources", Refs(&[("configMap", NAME), ("secret", NAME)]))])),
                ]),
            ),
        ]),
    ),
    (
        "status",
        Fields(&[
            ("phase", All),
            ("reason", All),
            ("podIP", All),
            ("containerStatuses", CONTAINER_STATUS),
            ("initContainerStatuses", CONTAINER_STATUS),
        ]),
    ),
]);

/// A ReplicaSet without its pod template: a Deployment keeps ten of them.
const REPLICA_SET: Keep = Fields(&[("spec", Fields(&[("replicas", All), ("selector", All)])), ("status", All)]);

fn keep_of(kind: &ResourceKind) -> Option<&'static Keep> {
    match (kind.group.as_str(), kind.kind.as_str()) {
        ("", "Pod") => Some(&POD),
        ("apps", "ReplicaSet") => Some(&REPLICA_SET),
        _ => None,
    }
}

/// Whether the store keeps objects of `kind` slim. Their YAML and their
/// annotations must then be read from the cluster.
pub fn applies(kind: &ResourceKind) -> bool {
    keep_of(kind).is_some()
}

/// Drop from `object` what is not kept of its kind. Does nothing for the
/// kinds that are kept whole.
pub fn prune(kind: &ResourceKind, object: &mut DynamicObject) {
    let Some(keep) = keep_of(kind) else { return };
    let meta = &mut object.metadata;
    meta.annotations = None;
    meta.managed_fields = None;
    meta.generate_name = None;
    meta.finalizers = None;
    meta.generation = None;
    meta.self_link = None;
    apply(keep, &mut object.data);
}

fn apply(keep: &Keep, value: &mut Value) {
    let (fields, refs) = match keep {
        All => return,
        Fields(fields) => (*fields, false),
        Refs(fields) => (*fields, true),
    };
    match value {
        Value::Object(map) => {
            map.retain(|key, _| fields.iter().any(|(name, _)| name == key));
            for (name, inner) in fields.iter() {
                if let Some(value) = map.get_mut(*name) {
                    apply(inner, value);
                }
            }
            // Made again at its new size: a map keeps the room of what
            // was taken out of it otherwise.
            *map = std::mem::take(map).into_iter().collect();
        }
        Value::Array(list) => {
            for entry in list.iter_mut() {
                // An entry is an object: the same fields of each.
                apply(&Fields(fields), entry);
            }
            if refs {
                list.retain(|entry| !hollow(entry));
            }
            list.shrink_to_fit();
        }
        _ => {}
    }
}

/// Whether nothing but empty objects and lists is left of a value.
fn hollow(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.values().all(hollow),
        Value::Array(list) => list.iter().all(hollow),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_pod_keeps_what_lists_and_relations_read() {
        let kind = ResourceKind::new("", "v1", "Pod", "pods", true);
        let mut pod: DynamicObject = serde_json::from_value(json!({
            "metadata": {
                "name": "web-1", "namespace": "shop", "uid": "u", "resourceVersion": "7",
                "labels": {"app": "web"}, "annotations": {"big": "x".repeat(4000)},
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "web", "uid": "rs"}],
            },
            "spec": {
                "nodeName": "node-1", "serviceAccountName": "web", "tolerations": [{"key": "a"}],
                "containers": [{
                    "name": "web", "image": "web:1", "resources": {"limits": {"memory": "1Gi"}},
                    "env": [
                        {"name": "PLAIN", "value": "x"},
                        {"name": "FIELD", "valueFrom": {"fieldRef": {"fieldPath": "metadata.name"}}},
                        {"name": "KEY", "valueFrom": {"secretKeyRef": {"name": "db", "key": "password"}}},
                    ],
                    "envFrom": [{"configMapRef": {"name": "settings"}}],
                    "volumeMounts": [{"name": "data", "mountPath": "/data"}],
                }],
                "volumes": [
                    {"name": "tmp", "emptyDir": {}},
                    {"name": "data", "persistentVolumeClaim": {"claimName": "data-web-1"}},
                    {"name": "cfg", "configMap": {"name": "settings", "items": [{"key": "a", "path": "a"}]}},
                ],
            },
            "status": {
                "phase": "Running", "podIP": "10.0.0.1", "hostIP": "10.1.1.1",
                "conditions": [{"type": "Ready", "status": "True"}],
                "containerStatuses": [{
                    "name": "web", "ready": true, "restartCount": 3, "image": "web:1", "imageID": "sha256:abc",
                    "state": {"running": {"startedAt": "2026-12-01T00:00:00Z"}},
                    "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137, "containerID": "c"}},
                }],
            },
        }))
        .unwrap();
        prune(&kind, &mut pod);
        assert_eq!(pod.metadata.annotations, None);
        assert_eq!(pod.metadata.labels.as_ref().unwrap()["app"], "web");
        assert_eq!(pod.metadata.owner_references.as_ref().unwrap()[0].uid, "rs");
        assert_eq!(
            pod.data,
            json!({
                "spec": {
                    "nodeName": "node-1", "serviceAccountName": "web",
                    "containers": [{
                        "name": "web", "image": "web:1", "resources": {"limits": {"memory": "1Gi"}},
                        "env": [{"valueFrom": {"secretKeyRef": {"name": "db"}}}],
                        "envFrom": [{"configMapRef": {"name": "settings"}}],
                    }],
                    "volumes": [
                        {"persistentVolumeClaim": {"claimName": "data-web-1"}},
                        {"configMap": {"name": "settings"}},
                    ],
                },
                "status": {
                    "phase": "Running", "podIP": "10.0.0.1",
                    "containerStatuses": [{
                        "name": "web", "ready": true, "restartCount": 3,
                        "state": {"running": {"startedAt": "2026-12-01T00:00:00Z"}},
                        "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}},
                    }],
                },
            })
        );
        // A state without fields keeps saying which state it is.
        let mut bare: DynamicObject = serde_json::from_value(json!({
            "metadata": {"name": "p"},
            "status": {"containerStatuses": [{"name": "a", "state": {"running": {}}}]},
        }))
        .unwrap();
        prune(&kind, &mut bare);
        assert!(bare.data["status"]["containerStatuses"][0]["state"].get("running").is_some());
    }

    #[test]
    fn other_kinds_are_kept_whole() {
        let kind = ResourceKind::new("", "v1", "ConfigMap", "configmaps", true);
        assert!(!applies(&kind));
        let mut map: DynamicObject =
            serde_json::from_value(json!({"metadata": {"name": "c", "annotations": {"a": "b"}}, "data": {"k": "v"}}))
                .unwrap();
        let before = map.clone();
        prune(&kind, &mut map);
        assert_eq!(serde_json::to_value(&map).unwrap(), serde_json::to_value(&before).unwrap());
        assert!(applies(&ResourceKind::new("apps", "v1", "ReplicaSet", "replicasets", true)));
    }
}
