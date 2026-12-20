//! Autoscalers: the HorizontalPodAutoscaler of Kubernetes itself, and
//! KEDA's ScaledObjects, ScaledJobs and trigger authentications.
//!
//! An autoscaler names the workload it scales; a ScaledObject names the
//! HorizontalPodAutoscaler KEDA made for it, which leads on to the
//! workload, so the tree reads ScaledObject, autoscaler, workload, pods.
//! Fields are read by path, so `autoscaling/v1` and `v2` and the
//! versions of KEDA are the same to this file.

use kube::api::DynamicObject;
use serde_json::{Value, json};

use crate::discovery::ResourceKind;
use crate::facts::{self, Facts, Group, Link, condition, items, message, reason, state, text, text_cell};
use crate::relation::{Names, Relation, Via, name, owners, uid};
use crate::view::{CellValue, ColumnDef, Level, Size};

pub const KEDA: &str = "keda.sh";

/// The annotation that stops KEDA from scaling an object.
pub const PAUSED: &str = "autoscaling.keda.sh/paused";
/// The annotation that holds an object at a number of replicas.
pub const PAUSED_REPLICAS: &str = "autoscaling.keda.sh/paused-replicas";

fn is_hpa(kind: &ResourceKind) -> bool {
    kind.is("autoscaling", "HorizontalPodAutoscaler")
}

/// One thing an autoscaler measures: what it is, what it reads now and
/// what it aims for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metric {
    pub name: String,
    /// `None` while the autoscaler has no reading.
    pub current: Option<String>,
    pub target: String,
}

impl Metric {
    /// `cpu 43%/80%`, with `?` for a reading that is missing.
    pub fn words(&self) -> String {
        format!("{} {}/{}", self.name, self.current.as_deref().unwrap_or("?"), self.target)
    }
}

/// A reading or a target: a utilisation in percent, or a quantity.
fn amount(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let quantity = |key: &str| match value.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    };
    value["averageUtilization"]
        .as_i64()
        .map(|percent| format!("{percent}%"))
        .or_else(|| quantity("averageValue"))
        .or_else(|| quantity("value"))
}

/// The metrics of a HorizontalPodAutoscaler, each with its reading. The
/// readings stand in `status.currentMetrics` in the order of the spec.
pub fn metrics(autoscaler: &DynamicObject) -> Vec<Metric> {
    let mut found: Vec<Metric> = items(&autoscaler.data, "/spec/metrics")
        .enumerate()
        .filter_map(|(at, metric)| {
            let key = match metric["type"].as_str()? {
                "Resource" => "resource",
                "ContainerResource" => "containerResource",
                "Pods" => "pods",
                "Object" => "object",
                "External" => "external",
                _ => return None,
            };
            let of = &metric[key];
            let name = of["name"].as_str().or(of["metric"]["name"].as_str()).unwrap_or_default();
            let name = match of["container"].as_str() {
                Some(container) => format!("{container}/{name}"),
                None => name.to_string(),
            };
            let read = autoscaler.data.pointer(&format!("/status/currentMetrics/{at}"));
            let current =
                read.filter(|read| read["type"] == metric["type"]).and_then(|read| amount(read[key].get("current")));
            Some(Metric { name, current, target: amount(of.get("target")).unwrap_or_default() })
        })
        .collect();
    // autoscaling/v1 knows one metric: the CPU of the pods.
    if let Some(target) = facts::number(autoscaler, "/spec/targetCPUUtilizationPercentage") {
        let current = facts::number(autoscaler, "/status/currentCPUUtilizationPercentage");
        found.push(Metric {
            name: "cpu".to_string(),
            current: current.map(|percent| format!("{percent}%")),
            target: format!("{target}%"),
        });
    }
    found
}

/// How a HorizontalPodAutoscaler stands: unable to scale, without
/// readings, held at its largest size, or at work.
pub fn hpa_status(autoscaler: &DynamicObject) -> CellValue {
    let able = condition(autoscaler, "AbleToScale");
    let active = condition(autoscaler, "ScalingActive");
    let limited = condition(autoscaler, "ScalingLimited");
    let word = |found, otherwise: &str| {
        if reason(found).is_empty() { otherwise.to_string() } else { reason(found).to_string() }
    };
    if state(able) == Some("False") {
        return facts::status(word(able, "Unable to scale"), Level::Error);
    }
    match (state(active), reason(active)) {
        (Some("False"), "ScalingDisabled") => return facts::status("Disabled", Level::Inactive),
        (Some("False"), _) => return facts::status(word(active, "Not active"), Level::Warning),
        _ => {}
    }
    match (state(limited), reason(limited)) {
        (Some("True"), "TooManyReplicas") => facts::status("At maximum", Level::Warning),
        (Some("True"), "TooFewReplicas") => facts::status("At minimum", Level::Ok),
        (Some("True"), _) => facts::status(word(limited, "Limited"), Level::Warning),
        _ if able.is_none() && active.is_none() => CellValue::Empty,
        _ => facts::status("Active", Level::Ok),
    }
}

/// Whether KEDA is told to leave an object alone.
pub fn paused(object: &DynamicObject) -> bool {
    let annotations = object.metadata.annotations.as_ref();
    annotations
        .is_some_and(|all| all.get(PAUSED).is_some_and(|flag| flag == "true") || all.contains_key(PAUSED_REPLICAS))
}

/// The patch that pauses a ScaledObject or a ScaledJob where it stands,
/// or lets KEDA scale it again (which also lifts a hold at a fixed size).
pub fn pause_patch(pause: bool) -> Value {
    match pause {
        true => json!({"metadata": {"annotations": {PAUSED: "true"}}}),
        false => json!({"metadata": {"annotations": {PAUSED: null, PAUSED_REPLICAS: null}}}),
    }
}

/// Whether objects of `kind` can be paused through KEDA's annotation.
pub fn pauses(kind: &ResourceKind) -> bool {
    kind.group == KEDA && matches!(kind.kind.as_str(), "ScaledObject" | "ScaledJob")
}

/// How a ScaledObject or a ScaledJob stands: Paused, why it is not
/// ready, on its fallback, Active while a trigger fires, else Idle.
pub fn keda_status(object: &DynamicObject) -> CellValue {
    let ready = condition(object, "Ready");
    if paused(object) || facts::holds(object, "Paused") {
        facts::status("Paused", Level::Inactive)
    } else if state(ready) == Some("False") {
        facts::status(if reason(ready).is_empty() { "Not ready" } else { reason(ready) }, Level::Error)
    } else if facts::holds(object, "Fallback") {
        facts::status("Fallback", Level::Warning)
    } else if facts::holds(object, "Active") {
        facts::status("Active", Level::Ok)
    } else if state(ready) == Some("True") {
        facts::status("Idle", Level::Inactive)
    } else {
        facts::status("Pending", Level::Progress)
    }
}

/// The kind and name of what is scaled; a ScaledObject scales a
/// Deployment unless it says otherwise.
fn target(object: &DynamicObject) -> (String, &str) {
    let kind = match text(object, "/spec/scaleTargetRef/kind") {
        "" => "Deployment",
        kind => kind,
    };
    (kind.to_string(), text(object, "/spec/scaleTargetRef/name"))
}

fn target_cell(object: &DynamicObject) -> CellValue {
    match target(object) {
        (_, "") => CellValue::Empty,
        (kind, name) => CellValue::Text(format!("{kind}/{name}")),
    }
}

fn target_link(object: &DynamicObject) -> Link {
    let (kind, name) = target(object);
    let group = match text(object, "/spec/scaleTargetRef/apiVersion").rsplit_once('/') {
        Some((group, _)) => group,
        None => "apps",
    };
    Link::new(group, &kind, object.metadata.namespace.as_deref(), name)
}

/// The HorizontalPodAutoscaler KEDA made for a ScaledObject: the one its
/// status names, or the name KEDA gives it.
fn generated_hpa(scaled: &DynamicObject) -> Vec<String> {
    match text(scaled, "/status/hpaName") {
        "" => scaled.metadata.name.iter().map(|name| format!("keda-hpa-{name}")).collect(),
        named => vec![named.to_string()],
    }
}

/// The authentications of `kind` the triggers of an object name.
fn authentications(object: &DynamicObject, kind: &str) -> Vec<String> {
    let mut found: Vec<String> = items(&object.data, "/spec/triggers")
        .map(|trigger| &trigger["authenticationRef"])
        .filter(|auth| auth["kind"].as_str().unwrap_or("TriggerAuthentication") == kind)
        .filter_map(|auth| auth["name"].as_str().map(str::to_string))
        .collect();
    found.sort();
    found.dedup();
    found
}

fn auth_secrets(auth: &DynamicObject) -> Vec<String> {
    let mut found: Vec<String> = items(&auth.data, "/spec/secretTargetRef")
        .filter_map(|target| target["name"].as_str().map(str::to_string))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The children objects of a KEDA kind have. What a
/// HorizontalPodAutoscaler leads to is in the relation table.
pub(crate) fn relations(kind: &ResourceKind) -> Option<Vec<Relation>> {
    if kind.group != KEDA {
        return None;
    }
    let named = |group, kind, parent: fn(&DynamicObject) -> Vec<String>| {
        Relation::new(group, kind, Via::Keys { parent, child: name }).naming(Names::Name)
    };
    let auths = || {
        [
            named(KEDA, "TriggerAuthentication", |o| authentications(o, "TriggerAuthentication")),
            named(KEDA, "ClusterTriggerAuthentication", |o| authentications(o, "ClusterTriggerAuthentication")),
        ]
    };
    Some(match kind.kind.as_str() {
        "ScaledObject" => {
            let mut relations = vec![named("autoscaling", "HorizontalPodAutoscaler", generated_hpa)];
            relations.extend(auths());
            relations
        }
        "ScaledJob" => {
            let mut relations = vec![Relation::new("batch", "Job", Via::Keys { parent: uid, child: owners }).meta()];
            relations.extend(auths());
            relations
        }
        "TriggerAuthentication" => vec![named("", "Secret", auth_secrets)],
        _ => Vec::new(),
    })
}

fn triggers(object: &DynamicObject) -> String {
    let mut types: Vec<&str> =
        items(&object.data, "/spec/triggers").filter_map(|trigger| trigger["type"].as_str()).collect();
    types.dedup();
    types.join(", ")
}

/// The columns of an autoscaler kind, between its name and its age.
pub(crate) fn columns(kind: &ResourceKind) -> Option<Vec<ColumnDef>> {
    use Size::*;
    let (field, computed) = (ColumnDef::field, ColumnDef::computed);
    if is_hpa(kind) {
        return Some(vec![
            computed("Target", Large, target_cell),
            computed("Metrics", Large, |o| {
                text_cell(metrics(o).iter().map(Metric::words).collect::<Vec<_>>().join(", "))
            }),
            field("Min", Small, &["spec", "minReplicas"]),
            field("Max", Small, &["spec", "maxReplicas"]),
            field("Replicas", Small, &["status", "currentReplicas"]),
            field("Desired", Small, &["status", "desiredReplicas"]),
            computed("Status", Medium, hpa_status),
        ]);
    }
    if kind.group != KEDA {
        return None;
    }
    Some(match kind.kind.as_str() {
        "ScaledObject" => vec![
            computed("Target", Large, target_cell),
            computed("Triggers", Medium, |o| text_cell(triggers(o))),
            field("Min", Small, &["spec", "minReplicaCount"]),
            field("Max", Small, &["spec", "maxReplicaCount"]),
            computed("Status", Medium, keda_status),
        ],
        "ScaledJob" => vec![
            computed("Triggers", Medium, |o| text_cell(triggers(o))),
            field("Min", Small, &["spec", "minReplicaCount"]),
            field("Max", Small, &["spec", "maxReplicaCount"]),
            computed("Status", Medium, keda_status),
        ],
        "TriggerAuthentication" | "ClusterTriggerAuthentication" => vec![
            ColumnDef::count("Secrets", &["spec", "secretTargetRef"]).numeric(),
            field("Identity", Medium, &["spec", "podIdentity", "provider"]),
        ],
        _ => return None,
    })
}

/// A condition of an autoscaler with what the controller said of it.
fn said(facts: &mut Facts, label: &str, found: Option<&Value>, level: Level, word: &str) {
    let message = message(found);
    let detail = [reason(found), message.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
    let value = if detail.is_empty() { word.to_string() } else { format!("{word}: {}", detail.join(", ")) };
    facts.status(label, level, value);
}

/// What the side panel says about an autoscaler.
pub(crate) fn facts(kind: &ResourceKind, object: &DynamicObject, now: i64, into: &mut Vec<Group>) {
    let count = |pointer| facts::number(object, pointer).map(|count| count.to_string());
    let range = |min: Option<String>, max: Option<String>| match (min, max) {
        (Some(min), Some(max)) => format!("{min} to {max}"),
        (None, Some(max)) => format!("up to {max}"),
        (Some(min), None) => format!("from {min}"),
        (None, None) => String::new(),
    };
    if is_hpa(kind) {
        let mut scaler = Facts::new("Autoscaler");
        scaler.cell("State", hpa_status(object));
        scaler.link("Target", target_link(object));
        let replicas = match (count("/status/currentReplicas"), count("/status/desiredReplicas")) {
            (Some(current), Some(desired)) if current != desired => format!("{current} now, {desired} wanted"),
            (Some(current), _) => current,
            (None, _) => String::new(),
        };
        scaler.text("Replicas", replicas);
        scaler.text("Range", range(count("/spec/minReplicas").or(Some("1".to_string())), count("/spec/maxReplicas")));
        scaler.time("Last scaled", facts::time(object, "/status/lastScaleTime"), now);
        let (able, active, limited) =
            (condition(object, "AbleToScale"), condition(object, "ScalingActive"), condition(object, "ScalingLimited"));
        match state(able) {
            Some("True") => said(&mut scaler, "Able to scale", able, Level::Ok, "Yes"),
            Some(_) => said(&mut scaler, "Able to scale", able, Level::Error, "No"),
            None => {}
        }
        match state(active) {
            Some("True") => said(&mut scaler, "Scaling active", active, Level::Ok, "Yes"),
            Some(_) if reason(active) == "ScalingDisabled" => {
                said(&mut scaler, "Scaling active", active, Level::Inactive, "No")
            }
            Some(_) => said(&mut scaler, "Scaling active", active, Level::Warning, "No"),
            None => {}
        }
        match (state(limited), reason(limited)) {
            (Some("True"), "TooFewReplicas") => said(&mut scaler, "Scaling limited", limited, Level::Ok, "Yes"),
            (Some("True"), _) => said(&mut scaler, "Scaling limited", limited, Level::Warning, "Yes"),
            (Some(_), _) => said(&mut scaler, "Scaling limited", limited, Level::Ok, "No"),
            (None, _) => {}
        }
        scaler.done(into);
        let mut measured = Facts::new("Metrics");
        for metric in metrics(object) {
            let reading = metric.current.as_deref().unwrap_or("unknown");
            measured.text(&metric.name, format!("{reading} of {}", metric.target));
        }
        measured.done(into);
        return;
    }
    if kind.group != KEDA {
        return;
    }
    let namespace = object.metadata.namespace.as_deref();
    match kind.kind.as_str() {
        "ScaledObject" | "ScaledJob" => {
            let mut scaler = Facts::new("Scaler");
            scaler.cell("State", keda_status(object));
            if kind.kind == "ScaledObject" {
                scaler.link("Target", target_link(object));
                let hpa = generated_hpa(object).pop().unwrap_or_default();
                scaler.link("Autoscaler", Link::new("autoscaling", "HorizontalPodAutoscaler", namespace, &hpa));
            }
            scaler.text("Range", range(count("/spec/minReplicaCount"), count("/spec/maxReplicaCount")));
            scaler.text("Idle replicas", count("/spec/idleReplicaCount").unwrap_or_default());
            let seconds = |pointer| count(pointer).map(|seconds| format!("{seconds}s")).unwrap_or_default();
            scaler.text("Polling every", seconds("/spec/pollingInterval"));
            scaler.text("Cooldown", seconds("/spec/cooldownPeriod"));
            let held = object.metadata.annotations.as_ref().and_then(|all| all.get(PAUSED_REPLICAS));
            scaler.text("Held at", held.map(|replicas| format!("{replicas} replicas")).unwrap_or_default());
            scaler.time("Last active", facts::time(object, "/status/lastActiveTime"), now);
            if let (Some(failures), Some(replicas)) =
                (count("/spec/fallback/failureThreshold"), count("/spec/fallback/replicas"))
            {
                scaler.text("Fallback", format!("{replicas} replicas after {failures} failed readings"));
            }
            for (label, kind, good, bad) in [
                ("Ready", "Ready", Level::Ok, Level::Error),
                ("Active", "Active", Level::Ok, Level::Inactive),
                ("On fallback", "Fallback", Level::Warning, Level::Ok),
                ("Paused", "Paused", Level::Inactive, Level::Ok),
            ] {
                let found = condition(object, kind);
                match state(found) {
                    Some("True") => said(&mut scaler, label, found, good, "Yes"),
                    Some("False") => said(&mut scaler, label, found, bad, "No"),
                    _ => {}
                }
            }
            scaler.done(into);
            for (at, trigger) in items(&object.data, "/spec/triggers").enumerate() {
                let kind_of = trigger["type"].as_str().unwrap_or_default();
                let title = match trigger["name"].as_str().filter(|name| !name.is_empty()) {
                    Some(name) => format!("Trigger {name} ({kind_of})"),
                    None => format!("Trigger {kind_of}"),
                };
                let mut facts = Facts::new(title);
                for (key, value) in trigger["metadata"].as_object().into_iter().flatten() {
                    facts.text(key, value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string()));
                }
                let auth = &trigger["authenticationRef"];
                if let Some(name) = auth["name"].as_str() {
                    let kind = auth["kind"].as_str().unwrap_or("TriggerAuthentication");
                    let place = namespace.filter(|_| kind == "TriggerAuthentication");
                    facts.link("Authentication", Link::new(KEDA, kind, place, name));
                }
                // KEDA reports the health of a trigger under the name of
                // the metric it serves, which stand in trigger order.
                let metric = object.data.pointer(&format!("/status/externalMetricNames/{at}")).and_then(Value::as_str);
                if let Some(health) = metric.and_then(|metric| object.data.pointer("/status/health")?.get(metric)) {
                    let failures = health["numberOfFailures"].as_i64().unwrap_or(0);
                    match health["status"].as_str() {
                        Some("Happy") => facts.status("Health", Level::Ok, "Happy"),
                        Some(other) => facts.status("Health", Level::Error, format!("{other}, {failures} failures")),
                        None => &mut facts,
                    };
                }
                facts.done(into);
            }
        }
        "TriggerAuthentication" | "ClusterTriggerAuthentication" => {
            let mut auth = Facts::new("Authentication");
            auth.text("Identity", text(object, "/spec/podIdentity/provider"));
            for target in items(&object.data, "/spec/secretTargetRef") {
                let said = |key: &str| target[key].as_str().unwrap_or_default();
                let place = namespace.filter(|_| kind.kind == "TriggerAuthentication");
                match place {
                    Some(_) => auth.link_as(
                        "Secret",
                        format!("{} ({} from {})", said("name"), said("parameter"), said("key")),
                        Link::new("", "Secret", place, said("name")),
                    ),
                    None => {
                        auth.text("Secret", format!("{} ({} from {})", said("name"), said("parameter"), said("key")))
                    }
                };
            }
            auth.done(into);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::tests::{object, said as lines};
    use crate::object::{ObjKey, parse_time};
    use crate::relation::relations as all_relations;

    fn hpa_kind() -> ResourceKind {
        ResourceKind::new("autoscaling", "v2", "HorizontalPodAutoscaler", "horizontalpodautoscalers", true)
    }

    fn keda(kind: &str) -> ResourceKind {
        let mut kind = ResourceKind::new(KEDA, "v1alpha1", kind, &format!("{}s", kind.to_lowercase()), true);
        kind.custom = true;
        kind
    }

    fn label(cell: CellValue) -> (String, Level) {
        match cell {
            CellValue::Status { label, level } => (label, level),
            other => panic!("{other:?}"),
        }
    }

    fn autoscaler(conditions: Value) -> DynamicObject {
        object(json!({
            "metadata": {"name": "web", "namespace": "shop"},
            "spec": {"scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "web"},
                "minReplicas": 2, "maxReplicas": 10,
                "metrics": [
                    {"type": "Resource", "resource": {"name": "cpu", "target": {"type": "Utilization", "averageUtilization": 80}}},
                    {"type": "Pods", "pods": {"metric": {"name": "requests"}, "target": {"type": "AverageValue", "averageValue": "100"}}},
                    {"type": "External", "external": {"metric": {"name": "queue"}, "target": {"type": "Value", "value": "30"}}},
                ]},
            "status": {"currentReplicas": 3, "desiredReplicas": 5, "lastScaleTime": "2026-12-20T09:00:00Z",
                "currentMetrics": [
                    {"type": "Resource", "resource": {"name": "cpu", "current": {"averageUtilization": 43, "averageValue": "430m"}}},
                    {"type": "Pods", "pods": {"metric": {"name": "requests"}, "current": {"averageValue": "250"}}},
                ],
                "conditions": conditions},
        }))
    }

    #[test]
    fn metrics_read_as_current_against_target() {
        let fine = json!([{"type": "AbleToScale", "status": "True"}, {"type": "ScalingActive", "status": "True"},
            {"type": "ScalingLimited", "status": "False"}]);
        let found = metrics(&autoscaler(fine));
        let words: Vec<String> = found.iter().map(Metric::words).collect();
        assert_eq!(words, ["cpu 43%/80%", "requests 250/100", "queue ?/30"]);
        // The first version of the API has the CPU alone.
        let old = object(json!({"metadata": {"name": "old"},
            "spec": {"targetCPUUtilizationPercentage": 70}, "status": {"currentCPUUtilizationPercentage": 12}}));
        assert_eq!(metrics(&old)[0].words(), "cpu 12%/70%");
        assert_eq!(hpa_status(&old), CellValue::Empty, "and reports no conditions");
    }

    #[test]
    fn an_autoscaler_says_when_it_cannot_scale_or_is_held() {
        let able = json!({"type": "AbleToScale", "status": "True"});
        let active = json!({"type": "ScalingActive", "status": "True"});
        let cases = [
            (json!([able, active, {"type": "ScalingLimited", "status": "False"}]), "Active", Level::Ok),
            (
                json!([able, active, {"type": "ScalingLimited", "status": "True", "reason": "TooManyReplicas"}]),
                "At maximum",
                Level::Warning,
            ),
            (
                json!([able, active, {"type": "ScalingLimited", "status": "True", "reason": "TooFewReplicas"}]),
                "At minimum",
                Level::Ok,
            ),
            (
                json!([{"type": "AbleToScale", "status": "False", "reason": "FailedGetScale"}, active]),
                "FailedGetScale",
                Level::Error,
            ),
            (
                json!([able, {"type": "ScalingActive", "status": "False", "reason": "FailedGetResourceMetric"}]),
                "FailedGetResourceMetric",
                Level::Warning,
            ),
            (
                json!([able, {"type": "ScalingActive", "status": "False", "reason": "ScalingDisabled"}]),
                "Disabled",
                Level::Inactive,
            ),
        ];
        for (conditions, word, level) in cases {
            assert_eq!(label(hpa_status(&autoscaler(conditions))), (word.to_string(), level));
        }
    }

    #[test]
    fn the_list_and_the_panel_of_an_autoscaler() {
        let limited = json!([{"type": "AbleToScale", "status": "True", "reason": "ReadyForNewScale"},
            {"type": "ScalingActive", "status": "True"},
            {"type": "ScalingLimited", "status": "True", "reason": "TooManyReplicas", "message": "the desired replica count is more than the maximum replica count"}]);
        let view = crate::view::ListView::for_kind(&hpa_kind(), &[]);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Name", "Namespace", "Target", "Metrics", "Min", "Max", "Replicas", "Desired", "Status", "Age"]
        );
        let cells = view.cells(&autoscaler(limited.clone()));
        assert_eq!(cells[2].text(), "Deployment/web");
        assert_eq!(cells[3].text(), "cpu 43%/80%, requests 250/100, queue ?/30");
        assert_eq!((cells[6].clone(), cells[7].clone()), (CellValue::Number(3), CellValue::Number(5)));

        let now = parse_time("2026-12-20T10:00:00Z").unwrap();
        let mut groups = Vec::new();
        facts(&hpa_kind(), &autoscaler(limited), now, &mut groups);
        assert_eq!(
            lines(&groups),
            [
                "# Autoscaler",
                "State: At maximum [Warning]",
                "Target: web -> Deployment/shop/web",
                "Replicas: 3 now, 5 wanted",
                "Range: 2 to 10",
                "Last scaled: 2026-12-20 09:00 UTC, 60m ago",
                "Able to scale: Yes: ReadyForNewScale [Ok]",
                "Scaling active: Yes [Ok]",
                "Scaling limited: Yes: TooManyReplicas, the desired replica count is more than the maximum replica count [Warning]",
                "# Metrics",
                "cpu: 43% of 80%",
                "requests: 250 of 100",
                "queue: unknown of 30",
            ]
        );
    }

    fn scaled(annotations: Value, conditions: Value) -> DynamicObject {
        object(json!({
            "metadata": {"name": "worker", "namespace": "shop", "annotations": annotations},
            "spec": {"scaleTargetRef": {"name": "worker"}, "minReplicaCount": 0, "maxReplicaCount": 20,
                "pollingInterval": 30, "cooldownPeriod": 300,
                "fallback": {"failureThreshold": 3, "replicas": 4},
                "triggers": [
                    {"type": "kafka", "metadata": {"topic": "orders", "lagThreshold": "50"},
                        "authenticationRef": {"name": "kafka-auth"}},
                    {"type": "cron", "name": "office-hours", "metadata": {"start": "0 8 * * *"}},
                    {"type": "prometheus", "metadata": {}, "authenticationRef": {"name": "shared", "kind": "ClusterTriggerAuthentication"}},
                ]},
            "status": {"hpaName": "keda-hpa-worker", "lastActiveTime": "2026-12-20T09:59:00Z",
                "externalMetricNames": ["s0-kafka-orders", "s1-cron"],
                "health": {"s0-kafka-orders": {"numberOfFailures": 5, "status": "Failing"}, "s1-cron": {"numberOfFailures": 0, "status": "Happy"}},
                "conditions": conditions},
        }))
    }

    #[test]
    fn a_scaled_object_reads_ready_active_fallback_and_paused() {
        let ready = json!({"type": "Ready", "status": "True"});
        let on = |kind: &str| json!({"type": kind, "status": "True"});
        let off = |kind: &str| json!({"type": kind, "status": "False"});
        let cases = [
            (json!({}), json!([ready, on("Active"), off("Fallback")]), "Active", Level::Ok),
            (json!({}), json!([ready, off("Active"), off("Fallback")]), "Idle", Level::Inactive),
            (json!({}), json!([ready, on("Active"), on("Fallback")]), "Fallback", Level::Warning),
            (
                json!({}),
                json!([{"type": "Ready", "status": "False", "reason": "ScaledObjectCheckFailed"}]),
                "ScaledObjectCheckFailed",
                Level::Error,
            ),
            (json!({PAUSED: "true"}), json!([ready, on("Active")]), "Paused", Level::Inactive),
            (json!({PAUSED_REPLICAS: "0"}), json!([ready]), "Paused", Level::Inactive),
            (json!({PAUSED: "false"}), json!([ready, on("Active")]), "Active", Level::Ok),
            (json!({}), json!([ready, on("Paused")]), "Paused", Level::Inactive),
            (json!({}), json!([]), "Pending", Level::Progress),
        ];
        for (annotations, conditions, word, level) in cases {
            assert_eq!(label(keda_status(&scaled(annotations, conditions))), (word.to_string(), level));
        }
        assert!(paused(&scaled(json!({PAUSED: "true"}), json!([]))) && !paused(&scaled(json!({}), json!([]))));
        assert_eq!(pause_patch(true)["metadata"]["annotations"][PAUSED], "true");
        let resume = pause_patch(false);
        assert!(resume["metadata"]["annotations"][PAUSED].is_null());
        assert!(resume["metadata"]["annotations"].as_object().unwrap().contains_key(PAUSED_REPLICAS));
        assert!(pauses(&keda("ScaledJob")) && !pauses(&keda("TriggerAuthentication")) && !pauses(&hpa_kind()));
    }

    #[test]
    fn a_scaled_object_leads_to_its_autoscaler_and_says_its_triggers() {
        let it = scaled(json!({}), json!([{"type": "Ready", "status": "True"}, {"type": "Active", "status": "True"}]));
        let of = all_relations(&keda("ScaledObject"));
        let kinds: Vec<&str> = of.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, ["HorizontalPodAutoscaler", "TriggerAuthentication", "ClusterTriggerAuthentication"]);
        assert_eq!(of[0].named(&it, true).unwrap(), [ObjKey::new(Some("shop"), "keda-hpa-worker")]);
        assert_eq!(of[1].named(&it, true).unwrap(), [ObjKey::new(Some("shop"), "kafka-auth")]);
        assert_eq!(of[2].named(&it, false).unwrap(), [ObjKey::new(None, "shared")]);
        // Before KEDA has said the name, it is the one KEDA gives.
        let mut fresh = it.clone();
        fresh.data["status"] = json!({});
        assert_eq!(generated_hpa(&fresh), ["keda-hpa-worker"]);
        // The autoscaler leads on to the workload.
        assert_eq!(all_relations(&hpa_kind())[0].kind, "Deployment");
        assert_eq!(all_relations(&keda("ScaledJob"))[0].kind, "Job");

        let view = crate::view::ListView::for_kind(&keda("ScaledObject"), &[]);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Namespace", "Target", "Triggers", "Min", "Max", "Status", "Age"]);
        let cells = view.cells(&it);
        assert_eq!(
            (cells[2].text(), cells[3].text()),
            ("Deployment/worker".to_string(), "kafka, cron, prometheus".to_string())
        );

        let now = parse_time("2026-12-20T10:00:00Z").unwrap();
        let mut groups = Vec::new();
        facts(&keda("ScaledObject"), &it, now, &mut groups);
        assert_eq!(
            lines(&groups),
            [
                "# Scaler",
                "State: Active [Ok]",
                "Target: worker -> Deployment/shop/worker",
                "Autoscaler: keda-hpa-worker -> HorizontalPodAutoscaler/shop/keda-hpa-worker",
                "Range: 0 to 20",
                "Polling every: 30s",
                "Cooldown: 300s",
                "Last active: 2026-12-20 09:59 UTC, 60s ago",
                "Fallback: 4 replicas after 3 failed readings",
                "Ready: Yes [Ok]",
                "Active: Yes [Ok]",
                "# Trigger kafka",
                "topic: orders",
                "lagThreshold: 50",
                "Authentication: kafka-auth -> TriggerAuthentication/shop/kafka-auth",
                "Health: Failing, 5 failures [Error]",
                "# Trigger office-hours (cron)",
                "start: 0 8 * * *",
                "Health: Happy [Ok]",
                "# Trigger prometheus",
                "Authentication: shared -> ClusterTriggerAuthentication/shared",
            ]
        );
    }
}
