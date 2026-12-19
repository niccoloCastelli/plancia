//! Helpers over [`DynamicObject`]: identity, timestamps and the summary a
//! detail panel shows for any kind.

use k8s_openapi::jiff::Timestamp;
use kube::api::DynamicObject;
use serde_json::Value;

/// Identifies an object within one kind: its namespace and name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjKey {
    /// `None` for cluster-scoped objects.
    pub namespace: Option<String>,
    pub name: String,
}

impl ObjKey {
    pub fn new(namespace: Option<&str>, name: &str) -> Self {
        Self { namespace: namespace.map(str::to_string), name: name.to_string() }
    }

    pub fn of(object: &DynamicObject) -> Self {
        Self { namespace: object.metadata.namespace.clone(), name: object.metadata.name.clone().unwrap_or_default() }
    }
}

impl std::fmt::Display for ObjKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.namespace {
            Some(namespace) => write!(f, "{namespace}/{}", self.name),
            None => f.write_str(&self.name),
        }
    }
}

/// Seconds since the Unix epoch, now.
pub fn now() -> i64 {
    Timestamp::now().as_second()
}

/// An RFC 3339 timestamp, as the API writes them, in Unix seconds.
pub fn parse_time(text: &str) -> Option<i64> {
    text.parse::<Timestamp>().ok().map(|t| t.as_second())
}

/// When the object was created, in Unix seconds.
pub fn created(object: &DynamicObject) -> Option<i64> {
    object.metadata.creation_timestamp.as_ref().map(|t| t.0.as_second())
}

/// A duration the way `kubectl` prints ages: `45s`, `12m`, `3h4m`, `5d`, `2y`.
pub fn age(seconds: i64) -> String {
    let s = seconds.max(0);
    let (minutes, hours, days) = (s / 60, s / 3600, s / 86_400);
    if s < 120 {
        format!("{s}s")
    } else if minutes < 10 {
        match s % 60 {
            0 => format!("{minutes}m"),
            rest => format!("{minutes}m{rest}s"),
        }
    } else if hours < 3 {
        format!("{minutes}m")
    } else if hours < 8 {
        match minutes % 60 {
            0 => format!("{hours}h"),
            rest => format!("{hours}h{rest}m"),
        }
    } else if hours < 48 {
        format!("{hours}h")
    } else if days < 8 {
        match hours % 24 {
            0 => format!("{days}d"),
            rest => format!("{days}d{rest}h"),
        }
    } else if days < 730 {
        format!("{days}d")
    } else {
        format!("{}y", days / 365)
    }
}

/// One entry of `status.conditions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    pub kind: String,
    /// `True`, `False` or `Unknown`.
    pub status: String,
    pub reason: String,
    pub message: String,
    /// Last transition, in Unix seconds.
    pub since: Option<i64>,
}

/// An entry of `metadata.ownerReferences`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub kind: String,
    pub name: String,
}

/// What the detail panel shows for an object of any kind.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Summary {
    pub name: String,
    pub namespace: Option<String>,
    pub uid: String,
    pub resource_version: String,
    pub created: Option<i64>,
    /// Set while the object is being deleted.
    pub deleting_since: Option<i64>,
    pub finalizers: Vec<String>,
    pub owners: Vec<Owner>,
    pub labels: Vec<(String, String)>,
    pub annotations: Vec<(String, String)>,
    pub conditions: Vec<Condition>,
}

/// The annotation `kubectl apply` leaves on objects: a copy of the whole
/// manifest, which would drown the other annotations.
const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";

pub fn summary(object: &DynamicObject) -> Summary {
    let meta = &object.metadata;
    let pairs = |map: &Option<std::collections::BTreeMap<String, String>>| -> Vec<(String, String)> {
        map.iter().flatten().filter(|(k, _)| k.as_str() != LAST_APPLIED).map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let conditions = object
        .data
        .pointer("/status/conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("type").is_some_and(Value::is_string))
        .map(|c| Condition {
            kind: text(c, "type"),
            status: text(c, "status"),
            reason: text(c, "reason"),
            message: text(c, "message"),
            since: c.get("lastTransitionTime").and_then(Value::as_str).and_then(parse_time),
        })
        .collect();
    Summary {
        name: meta.name.clone().unwrap_or_default(),
        namespace: meta.namespace.clone(),
        uid: meta.uid.clone().unwrap_or_default(),
        resource_version: meta.resource_version.clone().unwrap_or_default(),
        created: created(object),
        deleting_since: meta.deletion_timestamp.as_ref().map(|t| t.0.as_second()),
        finalizers: meta.finalizers.clone().unwrap_or_default(),
        owners: meta
            .owner_references
            .iter()
            .flatten()
            .map(|o| Owner { kind: o.kind.clone(), name: o.name.clone() })
            .collect(),
        labels: pairs(&meta.labels),
        annotations: pairs(&meta.annotations),
        conditions,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn ages_read_like_kubectl() {
        let cases = [
            (0, "0s"),
            (45, "45s"),
            (119, "119s"),
            (120, "2m"),
            (150, "2m30s"),
            (12 * 60 + 5, "12m"),
            (3 * 3600 + 4 * 60, "3h4m"),
            (9 * 3600, "9h"),
            (2 * 86_400 + 3 * 3600, "2d3h"),
            (40 * 86_400, "40d"),
            (800 * 86_400, "2y"),
            (-5, "0s"),
        ];
        for (seconds, expected) in cases {
            assert_eq!(age(seconds), expected, "{seconds}");
        }
    }

    #[test]
    fn summary_collects_metadata_and_conditions() {
        let object: DynamicObject = serde_json::from_value(json!({
            "apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {
                "name": "web", "namespace": "shop", "uid": "u-1", "resourceVersion": "42",
                "creationTimestamp": "2026-12-01T10:00:00Z",
                "labels": {"app": "web"},
                "annotations": {"note": "x", LAST_APPLIED: "{...}"},
                "ownerReferences": [{"apiVersion": "v1", "kind": "Thing", "name": "parent", "uid": "u-0"}],
            },
            "status": {"conditions": [
                {"type": "Available", "status": "True", "reason": "MinimumReplicasAvailable",
                 "message": "ok", "lastTransitionTime": "2026-12-01T10:01:00Z"},
            ]},
        }))
        .unwrap();
        let summary = summary(&object);
        assert_eq!(ObjKey::of(&object).to_string(), "shop/web");
        assert_eq!(summary.created, parse_time("2026-12-01T10:00:00Z"));
        assert_eq!(summary.labels, [("app".to_string(), "web".to_string())]);
        assert_eq!(summary.annotations, [("note".to_string(), "x".to_string())]);
        assert_eq!(summary.owners, [Owner { kind: "Thing".into(), name: "parent".into() }]);
        assert_eq!(summary.conditions.len(), 1);
        assert_eq!(summary.conditions[0].kind, "Available");
        assert_eq!(summary.conditions[0].since, parse_time("2026-12-01T10:01:00Z"));
    }
}
