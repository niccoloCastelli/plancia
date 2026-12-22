//! The rendered diff of an Application: for each resource, what Argo CD
//! wants beside what the cluster has, as YAML, line by line.
//!
//! Both sides come from Argo CD's API server ([`crate::server`]), which
//! has already taken out of them what it does not compare (the fields it
//! was told to ignore, defaults, the values of a Secret, which it
//! replaces by marks). So a resource differs here exactly where Argo CD
//! says it is out of sync.

use plancia_core::diff::{DiffLine, diff};
use serde_json::Value;

/// Unchanged lines kept around each change.
pub const CONTEXT: usize = 3;

/// What Argo CD holds of one resource of an Application.
#[derive(Debug, Clone, PartialEq)]
pub struct Managed {
    /// The API group; empty for the core group.
    pub group: String,
    pub kind: String,
    pub namespace: Option<String>,
    pub name: String,
    /// The resource as the cluster has it, and as Argo CD wants it;
    /// nothing where it is not in the cluster, or not in the source.
    pub live: Option<Value>,
    pub wanted: Option<Value>,
    /// A hook: run by a sync, not kept in sync.
    pub hook: bool,
}

/// How a resource stands against what Argo CD wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// In the cluster and in the source, and not the same.
    Changed,
    /// In the source and not in the cluster: a sync creates it.
    Missing,
    /// In the cluster and no longer in the source: a sync with pruning
    /// deletes it.
    Extra,
}

impl Change {
    /// What a sync does about it, for the resources whose lines add
    /// nothing to that.
    pub fn sentence(self) -> &'static str {
        match self {
            Change::Changed => "In the cluster and in the source, and not the same.",
            Change::Missing => "Only in the source. A sync creates it.",
            Change::Extra => "Only in the cluster. A sync with pruning deletes it.",
        }
    }

    /// In a few words, beside the name of the resource.
    pub fn words(self) -> &'static str {
        match self {
            Change::Changed => "Differs",
            Change::Missing => "Not in the cluster",
            Change::Extra => "Not in the source",
        }
    }
}

/// A resource that is not as Argo CD wants it, with its lines: what the
/// cluster has and a sync takes away after a minus, what a sync brings
/// after a plus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceDiff {
    pub group: String,
    pub kind: String,
    pub namespace: Option<String>,
    pub name: String,
    pub change: Change,
    pub lines: Vec<DiffLine>,
    /// How many lines a sync brings and takes away.
    pub added: usize,
    pub removed: usize,
}

/// The diff of an Application.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppDiff {
    /// The resources that differ, in Argo CD's order.
    pub resources: Vec<ResourceDiff>,
    /// How many resources were compared, hooks left out.
    pub compared: usize,
}

/// Read the answer of Argo CD's `managed-resources` call.
pub fn managed(answer: &Value) -> Vec<Managed> {
    let text = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    // A state is JSON inside a string; `null` or nothing is no state.
    let state = |item: &Value, keys: [&str; 2]| {
        keys.iter()
            .find_map(|key| item.get(key).and_then(Value::as_str))
            .and_then(|state| serde_json::from_str::<Value>(state).ok())
            .filter(|state| !state.is_null())
            .map(|mut state| {
                // Who wrote which field is bookkeeping of the API server:
                // left out, as everywhere an object is shown.
                if let Some(Value::Object(metadata)) = state.get_mut("metadata") {
                    metadata.remove("managedFields");
                }
                state
            })
    };
    let items = answer.get("items").and_then(Value::as_array);
    items
        .into_iter()
        .flatten()
        .map(|item| Managed {
            group: text(item, "group"),
            kind: text(item, "kind"),
            namespace: Some(text(item, "namespace")).filter(|namespace| !namespace.is_empty()),
            name: text(item, "name"),
            live: state(item, ["normalizedLiveState", "liveState"]),
            wanted: state(item, ["predictedLiveState", "targetState"]),
            hook: item.get("hook").and_then(Value::as_bool).unwrap_or(false),
        })
        .collect()
}

/// The lines of a resource as text, for the clipboard: its kind and
/// name, then each line after a space, a minus or a plus.
pub fn as_text(resource: &ResourceDiff) -> String {
    let place = match &resource.namespace {
        Some(namespace) => format!("{namespace}/{}", resource.name),
        None => resource.name.clone(),
    };
    let mut text = format!("# {} {place}: {}\n", resource.kind, resource.change.words().to_lowercase());
    for line in &resource.lines {
        let (mark, content) = match line {
            DiffLine::Same(content) => (' ', content.as_str()),
            DiffLine::Removed(content) => ('-', content.as_str()),
            DiffLine::Added(content) => ('+', content.as_str()),
            DiffLine::Skipped(count) => {
                text.push_str(&format!("@@ {count} {} the same @@\n", if *count == 1 { "line" } else { "lines" }));
                continue;
            }
        };
        text.push(mark);
        text.push_str(content);
        text.push('\n');
    }
    text
}

/// What the API server writes into an object by itself and says
/// nothing of what it is: left out of a resource that has only one
/// side, where every line would count as a difference.
const SERVER_SET: [&str; 4] = ["uid", "resourceVersion", "creationTimestamp", "generation"];

fn one_sided(state: &Value) -> Value {
    let mut state = state.clone();
    if let Some(Value::Object(metadata)) = state.get_mut("metadata") {
        metadata.retain(|field, _| !SERVER_SET.contains(&field.as_str()));
    }
    state
}

fn yaml(state: Option<&Value>) -> String {
    match state {
        None => String::new(),
        Some(state) => serde_saphyr::to_string(state).unwrap_or_else(|err| format!("# could not be rendered: {err}\n")),
    }
}

/// Compare what the cluster has with what Argo CD wants, resource by
/// resource. Resources that are the same are only counted.
pub fn compare(managed: &[Managed], context: usize) -> AppDiff {
    let compared: Vec<&Managed> = managed.iter().filter(|resource| !resource.hook).collect();
    let resources = compared
        .iter()
        .filter_map(|resource| {
            let change = match (&resource.live, &resource.wanted) {
                (Some(_), Some(_)) => Change::Changed,
                (None, Some(_)) => Change::Missing,
                (Some(_), None) => Change::Extra,
                (None, None) => return None,
            };
            let (live, wanted) = match change {
                Change::Changed => (resource.live.clone(), resource.wanted.clone()),
                _ => (resource.live.as_ref().map(one_sided), resource.wanted.as_ref().map(one_sided)),
            };
            let lines = diff(&yaml(live.as_ref()), &yaml(wanted.as_ref()), context);
            if lines.is_empty() {
                return None;
            }
            let count = |wanted: fn(&DiffLine) -> bool| lines.iter().filter(|line| wanted(line)).count();
            Some(ResourceDiff {
                group: resource.group.clone(),
                kind: resource.kind.clone(),
                namespace: resource.namespace.clone(),
                name: resource.name.clone(),
                change,
                added: count(|line| matches!(line, DiffLine::Added(_))),
                removed: count(|line| matches!(line, DiffLine::Removed(_))),
                lines,
            })
        })
        .collect();
    AppDiff { resources, compared: compared.len() }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer() -> Value {
        let state = |value: Value| value.to_string();
        json!({"items": [
            {"group": "apps", "kind": "Deployment", "namespace": "shop", "name": "web", "modified": true,
             "liveState": "ignored when the normalized one is there",
             "normalizedLiveState": state(json!({"kind": "Deployment", "spec": {"replicas": 2, "paused": false}})),
             "predictedLiveState": state(json!({"kind": "Deployment", "spec": {"replicas": 3, "paused": false}}))},
            {"kind": "Service", "namespace": "shop", "name": "web",
             "normalizedLiveState": state(json!({"kind": "Service", "spec": {"ports": [{"port": 80}]}})),
             "predictedLiveState": state(json!({"kind": "Service", "spec": {"ports": [{"port": 80}]}}))},
            {"kind": "ConfigMap", "namespace": "shop", "name": "new", "normalizedLiveState": "null",
             "predictedLiveState": state(json!({"kind": "ConfigMap", "data": {"a": "1"}}))},
            {"kind": "ConfigMap", "namespace": "shop", "name": "old",
             "liveState": state(json!({"kind": "ConfigMap", "data": {"b": "2"},
                 "metadata": {"name": "old", "uid": "u-1", "resourceVersion": "7",
                     "managedFields": [{"manager": "kubectl"}]}})), "targetState": "null"},
            {"group": "batch", "kind": "Job", "namespace": "shop", "name": "migrate", "hook": true,
             "predictedLiveState": state(json!({"kind": "Job"}))},
            {"kind": "Namespace", "name": "shop"},
        ]})
    }

    #[test]
    fn the_answer_of_argo_cd_is_read() {
        let managed = managed(&answer());
        assert_eq!(managed.len(), 6);
        assert_eq!((managed[0].group.as_str(), managed[0].namespace.as_deref()), ("apps", Some("shop")));
        assert_eq!(managed[0].live.as_ref().unwrap()["spec"]["replicas"], 2);
        assert!(managed[2].live.is_none() && managed[2].wanted.is_some());
        assert!(managed[3].live.is_some() && managed[3].wanted.is_none());
        assert!(managed[4].hook);
        assert_eq!((managed[5].namespace.as_deref(), &managed[5].live), (None, &None));
        assert!(super::managed(&json!({})).is_empty());
    }

    #[test]
    fn only_what_differs_is_kept_with_its_lines() {
        let diff = compare(&managed(&answer()), 1);
        // The hook is not compared; the Service is the same.
        assert_eq!(diff.compared, 5);
        let names: Vec<(&str, &str, Change)> =
            diff.resources.iter().map(|r| (r.kind.as_str(), r.name.as_str(), r.change)).collect();
        assert_eq!(
            names,
            [
                ("Deployment", "web", Change::Changed),
                ("ConfigMap", "new", Change::Missing),
                ("ConfigMap", "old", Change::Extra)
            ]
        );
        let web = &diff.resources[0];
        assert_eq!(
            web.lines,
            [
                DiffLine::Skipped(1),
                DiffLine::Same("spec:".into()),
                DiffLine::Removed("  replicas: 2".into()),
                DiffLine::Added("  replicas: 3".into()),
                DiffLine::Same("  paused: false".into()),
            ]
        );
        assert_eq!((web.added, web.removed), (1, 1));
        // What is not in the cluster is all new, what is not in the
        // source all goes.
        assert_eq!((diff.resources[1].added, diff.resources[1].removed), (3, 0));
        assert_eq!((diff.resources[2].added, diff.resources[2].removed), (0, 5));
        let old = format!("{:?}", diff.resources[2].lines);
        assert!(!old.contains("managedFields") && !old.contains("uid") && !old.contains("resourceVersion"));
        assert_eq!(
            as_text(web),
            "# Deployment shop/web: differs\n@@ 1 line the same @@\n spec:\n-  replicas: 2\n+  replicas: 3\n   paused: false\n"
        );
        assert_eq!(Change::Extra.sentence(), "Only in the cluster. A sync with pruning deletes it.");
        assert_eq!(Change::Missing.words(), "Not in the cluster");
    }
}
