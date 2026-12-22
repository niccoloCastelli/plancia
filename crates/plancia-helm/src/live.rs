//! How the objects of a release stand in the cluster.
//!
//! A manifest says what Helm installed; the cluster says what is there
//! now. [`state`] reads one live object in the words of its kind: a
//! workload by its ready replicas and by what is wrong with its pods
//! (healthy, progressing, degraded, failed), a claim by its phase, a
//! Service by its type and whether anything answers behind it, an Ingress
//! by its address. An object the cluster no longer has is [`missing`].
//!
//! Nothing here talks to a cluster: the caller holds the objects and the
//! roll-up of the pods under each ([`Rollup`]).

use plancia_core::{DynamicObject, Level, Rollup};
use serde_json::Value;

/// How one object stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// Ready of desired, for the kinds that count: `2/3`.
    pub ready: Option<String>,
    pub level: Level,
    pub word: String,
}

impl State {
    fn new(level: Level, word: impl Into<String>) -> Self {
        Self { ready: None, level, word: word.into() }
    }

    fn counted(mut self, ready: i64, of: i64) -> Self {
        self.ready = Some(format!("{ready}/{of}"));
        self
    }
}

/// An object of the manifest that the cluster does not have.
pub fn missing() -> State {
    State::new(Level::Warning, "Missing")
}

/// An object that was told to go and is still there: being deleted,
/// or held back by its finalizers, which something has to take away
/// before the cluster lets it go. `None` for an object that stays.
pub fn deleting(object: &DynamicObject) -> Option<State> {
    object.metadata.deletion_timestamp.as_ref()?;
    Some(match object.metadata.finalizers.as_deref().unwrap_or_default() {
        [] => State::new(Level::Progress, "Deleting"),
        [one] => State::new(Level::Warning, format!("Deleting, held by finalizer {one}")),
        several => State::new(Level::Warning, format!("Deleting, held by finalizers {}", several.join(", "))),
    })
}

/// Whether knowing that an object of this kind exists is all there is to
/// say about it. Its list is then watched as metadata only: the contents
/// of Secrets and ConfigMaps are never asked for.
pub fn presence_only(group: &str, kind: &str) -> bool {
    group.is_empty() && matches!(kind, "Secret" | "ConfigMap")
}

/// How often the containers of a pod were restarted.
pub fn pod_restarts(pod: &DynamicObject) -> i64 {
    plancia_core::relation::containers(pod).iter().map(|container| container.restarts).sum()
}

fn int(object: &DynamicObject, pointer: &str) -> Option<i64> {
    object.data.pointer(pointer).and_then(Value::as_i64)
}

fn text<'a>(object: &'a DynamicObject, pointer: &str) -> &'a str {
    object.data.pointer(pointer).and_then(Value::as_str).unwrap_or_default()
}

/// The status of the condition of this type: `True`, `False`, `Unknown`.
fn condition<'a>(object: &'a DynamicObject, kind: &str) -> Option<&'a Value> {
    object.data.pointer("/status/conditions")?.as_array()?.iter().find(|condition| condition["type"] == kind)
}

fn condition_is(object: &DynamicObject, kind: &str, status: &str) -> bool {
    condition(object, kind).is_some_and(|condition| condition["status"] == status)
}

/// A workload: healthy with every replica ready, progressing while some
/// are not, degraded when pods under it have a problem, failed when it
/// gave up or nothing of it runs for an error.
fn workload(ready: i64, desired: i64, rollup: &Rollup, failed: bool) -> State {
    let state = if failed {
        State::new(Level::Error, "Failed")
    } else if desired == 0 {
        State::new(Level::Inactive, "Scaled to zero")
    } else {
        match rollup.worst() {
            Some((level, word, count)) => {
                let down = ready == 0 && *level == Level::Error;
                let (level, head) = if down { (Level::Error, "Failed") } else { (Level::Warning, "Degraded") };
                State::new(level, format!("{head} \u{b7} {count} {word}"))
            }
            None if ready >= desired => State::new(Level::Ok, "Healthy"),
            None => State::new(Level::Progress, "Progressing"),
        }
    };
    state.counted(ready, desired)
}

fn job(object: &DynamicObject, rollup: &Rollup) -> State {
    let done = int(object, "/status/succeeded").unwrap_or(0);
    let wanted = int(object, "/spec/completions").unwrap_or(1);
    let state = if condition_is(object, "Failed", "True") {
        State::new(Level::Error, "Failed")
    } else if condition_is(object, "Complete", "True") {
        State::new(Level::Inactive, "Completed")
    } else if object.data.pointer("/spec/suspend") == Some(&Value::Bool(true)) {
        State::new(Level::Inactive, "Suspended")
    } else {
        match rollup.worst() {
            Some((level, word, count)) => {
                let (level, head) =
                    if *level == Level::Error { (Level::Error, "Failed") } else { (Level::Warning, "Degraded") };
                State::new(level, format!("{head} \u{b7} {count} {word}"))
            }
            None => State::new(Level::Progress, "Running"),
        }
    };
    state.counted(done, wanted)
}

fn cron_job(object: &DynamicObject, rollup: &Rollup) -> State {
    if object.data.pointer("/spec/suspend") == Some(&Value::Bool(true)) {
        return State::new(Level::Inactive, "Suspended");
    }
    match rollup.worst() {
        Some((_, word, count)) => State::new(Level::Warning, format!("Degraded \u{b7} {count} {word}")),
        None => State::new(Level::Ok, "Scheduled"),
    }
}

fn pod(object: &DynamicObject) -> State {
    let (level, word) = match plancia_core::view::pod_status(object) {
        plancia_core::CellValue::Status { label, level } => (level, label),
        other => (Level::Unknown, other.text()),
    };
    let containers = plancia_core::relation::containers(object);
    let main = containers.iter().filter(|container| !container.init);
    let (ready, all) = main.fold((0, 0), |(ready, all), container| (ready + i64::from(container.ready), all + 1));
    State::new(level, word).counted(ready, all)
}

/// The addresses a load balancer gave: of a Service or an Ingress.
fn addresses(object: &DynamicObject) -> Vec<&str> {
    let given = object.data.pointer("/status/loadBalancer/ingress").and_then(Value::as_array);
    given
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["ip"].as_str().or_else(|| entry["hostname"].as_str()))
        .collect()
}

fn service(object: &DynamicObject, rollup: &Rollup) -> State {
    let kind = match text(object, "/spec/type") {
        "" => "ClusterIP",
        kind => kind,
    };
    // The pods its selector finds stand for its endpoints.
    let selects = object.data.pointer("/spec/selector").and_then(Value::as_object).is_some_and(|map| !map.is_empty());
    let state = match (kind, addresses(object).first()) {
        ("LoadBalancer", None) => State::new(Level::Progress, "LoadBalancer \u{b7} pending"),
        _ if selects && rollup.ready == 0 => State::new(Level::Warning, format!("{kind} \u{b7} no ready endpoints")),
        ("LoadBalancer", Some(address)) => State::new(Level::Ok, format!("LoadBalancer \u{b7} {address}")),
        _ => State::new(Level::Ok, kind),
    };
    if selects { state.counted(rollup.ready as i64, rollup.pods as i64) } else { state }
}

fn phase(object: &DynamicObject) -> State {
    let phase = text(object, "/status/phase");
    let level = match phase {
        "Bound" | "Available" | "Active" => Level::Ok,
        "Pending" | "Terminating" => Level::Progress,
        "Released" => Level::Warning,
        "Lost" | "Failed" => Level::Error,
        _ => Level::Unknown,
    };
    State::new(level, if phase.is_empty() { "Unknown" } else { phase })
}

/// Any other kind: what its conditions say of it, or that it is there.
fn generic(object: &DynamicObject) -> State {
    for kind in ["Ready", "Available", "Established", "Healthy"] {
        let Some(found) = condition(object, kind) else { continue };
        return match found["status"].as_str() {
            Some("True") => State::new(Level::Ok, kind),
            Some("False") => match found["reason"].as_str().filter(|reason| !reason.is_empty()) {
                Some(reason) => State::new(Level::Warning, format!("Not {} \u{b7} {reason}", kind.to_lowercase())),
                None => State::new(Level::Warning, format!("Not {}", kind.to_lowercase())),
            },
            _ => State::new(Level::Unknown, "Unknown"),
        };
    }
    State::new(Level::Ok, "Present")
}

/// How a live object of this kind stands. `rollup` is how the pods under
/// it stand: those it owns, down its ReplicaSets or Jobs, or for a
/// Service those it selects.
pub fn state(group: &str, kind: &str, object: &DynamicObject, rollup: &Rollup) -> State {
    // An object on its way out says that first, whatever its kind.
    if let Some(leaving) = deleting(object) {
        return leaving;
    }
    let replicas = || int(object, "/spec/replicas").unwrap_or(1);
    let ready = || int(object, "/status/readyReplicas").unwrap_or(0);
    match (group, kind) {
        ("apps", "Deployment") => {
            // The rollout gave up: its progress deadline passed.
            let failed = condition_is(object, "Progressing", "False");
            workload(ready(), replicas(), rollup, failed)
        }
        ("apps", "StatefulSet" | "ReplicaSet") => workload(ready(), replicas(), rollup, false),
        ("apps", "DaemonSet") => workload(
            int(object, "/status/numberReady").unwrap_or(0),
            int(object, "/status/desiredNumberScheduled").unwrap_or(0),
            rollup,
            false,
        ),
        ("batch", "Job") => job(object, rollup),
        ("batch", "CronJob") => cron_job(object, rollup),
        ("", "Pod") => pod(object),
        ("", "Service") => service(object, rollup),
        ("", "PersistentVolumeClaim" | "PersistentVolume" | "Namespace") => phase(object),
        ("networking.k8s.io", "Ingress") => match addresses(object).as_slice() {
            [] => State::new(Level::Progress, "No address"),
            given => State::new(Level::Ok, given.join(", ")),
        },
        _ => generic(object),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(value: Value) -> DynamicObject {
        let mut value = value;
        value["metadata"] = json!({"name": "web", "namespace": "shop"});
        serde_json::from_value(value).unwrap()
    }

    fn pod_with(status: Value) -> DynamicObject {
        object(json!({"spec": {"containers": [{"name": "main", "image": "web:1"}]}, "status": status}))
    }

    #[test]
    fn an_object_that_is_being_deleted_says_what_holds_it() {
        let leaving = |finalizers: Value| -> DynamicObject {
            serde_json::from_value(json!({"metadata": {"name": "web", "namespace": "shop",
                "deletionTimestamp": "2026-12-22T10:00:00Z", "finalizers": finalizers}}))
            .unwrap()
        };
        let said = |object: &DynamicObject| state("", "ConfigMap", object, &Rollup::default());
        assert_eq!(deleting(&object(json!({}))), None);
        assert_eq!(said(&leaving(json!([]))), State::new(Level::Progress, "Deleting"));
        assert_eq!(
            said(&leaving(json!(["example.com/hold"]))),
            State::new(Level::Warning, "Deleting, held by finalizer example.com/hold")
        );
        let two = state("apps", "Deployment", &leaving(json!(["a/b", "c/d"])), &Rollup::default());
        assert_eq!(two.word, "Deleting, held by finalizers a/b, c/d");
    }

    fn running() -> DynamicObject {
        pod_with(json!({"phase": "Running", "containerStatuses": [
            {"name": "main", "ready": true, "restartCount": 2, "state": {"running": {}}}]}))
    }

    fn crashing() -> DynamicObject {
        pod_with(json!({"phase": "Running", "containerStatuses": [
            {"name": "main", "ready": false, "restartCount": 7, "state": {"waiting": {"reason": "CrashLoopBackOff"}},
             "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}}]}))
    }

    fn rollup(pods: &[&DynamicObject]) -> Rollup {
        let mut rollup = Rollup::default();
        for pod in pods {
            rollup.add_pod(pod);
        }
        rollup
    }

    fn read(group: &str, kind: &str, value: Value, pods: &[&DynamicObject]) -> (Option<String>, Level, String) {
        let state = state(group, kind, &object(value), &rollup(pods));
        (state.ready, state.level, state.word)
    }

    fn said(ready: Option<&str>, level: Level, word: &str) -> (Option<String>, Level, String) {
        (ready.map(str::to_string), level, word.to_string())
    }

    #[test]
    fn a_workload_is_healthy_progressing_degraded_or_failed() {
        let (up, down) = (running(), crashing());
        let deployment = |ready: i64| json!({"spec": {"replicas": 2}, "status": {"readyReplicas": ready}});
        assert_eq!(read("apps", "Deployment", deployment(2), &[&up, &up]), said(Some("2/2"), Level::Ok, "Healthy"));
        assert_eq!(
            read("apps", "Deployment", deployment(1), &[&up]),
            said(Some("1/2"), Level::Progress, "Progressing")
        );
        assert_eq!(
            read("apps", "Deployment", deployment(1), &[&up, &down]),
            said(Some("1/2"), Level::Warning, "Degraded \u{b7} 1 CrashLoopBackOff")
        );
        // Enough replicas answer, but a pod of the new rollout does not start.
        assert_eq!(read("apps", "Deployment", deployment(2), &[&up, &up, &down]).1, Level::Warning);
        assert_eq!(
            read("apps", "Deployment", deployment(0), &[&down, &down]),
            said(Some("0/2"), Level::Error, "Failed \u{b7} 2 CrashLoopBackOff")
        );
        let stuck = json!({"spec": {"replicas": 2}, "status": {"readyReplicas": 2, "conditions": [
            {"type": "Progressing", "status": "False", "reason": "ProgressDeadlineExceeded"}]}});
        assert_eq!(read("apps", "Deployment", stuck, &[&up, &up]), said(Some("2/2"), Level::Error, "Failed"));
        assert_eq!(
            read("apps", "Deployment", json!({"spec": {"replicas": 0}}), &[]),
            said(Some("0/0"), Level::Inactive, "Scaled to zero")
        );
        // Replicas default to one; the other workloads count their own way.
        assert_eq!(
            read("apps", "StatefulSet", json!({"status": {"readyReplicas": 1}}), &[&up]),
            said(Some("1/1"), Level::Ok, "Healthy")
        );
        let daemons = json!({"status": {"desiredNumberScheduled": 3, "numberReady": 2}});
        assert_eq!(read("apps", "DaemonSet", daemons, &[&up, &up]), said(Some("2/3"), Level::Progress, "Progressing"));
    }

    #[test]
    fn jobs_and_pods_say_how_far_they_are() {
        let down = crashing();
        let done = json!({"spec": {"completions": 2}, "status": {"succeeded": 2, "conditions": [
            {"type": "Complete", "status": "True"}]}});
        assert_eq!(read("batch", "Job", done, &[]), said(Some("2/2"), Level::Inactive, "Completed"));
        let failed = json!({"status": {"conditions": [{"type": "Failed", "status": "True"}]}});
        assert_eq!(read("batch", "Job", failed, &[]), said(Some("0/1"), Level::Error, "Failed"));
        assert_eq!(read("batch", "Job", json!({}), &[&running()]), said(Some("0/1"), Level::Progress, "Running"));
        assert_eq!(read("batch", "Job", json!({}), &[&down]).2, "Failed \u{b7} 1 CrashLoopBackOff");
        assert_eq!(read("batch", "CronJob", json!({"spec": {"suspend": true}}), &[]).2, "Suspended");
        assert_eq!(read("batch", "CronJob", json!({"spec": {}}), &[]), said(None, Level::Ok, "Scheduled"));
        assert_eq!(read("batch", "CronJob", json!({"spec": {}}), &[&down]).1, Level::Warning);

        let pod = state("", "Pod", &down, &Rollup::default());
        assert_eq!(
            (pod.ready.as_deref(), pod.level, pod.word.as_str()),
            (Some("0/1"), Level::Error, "CrashLoopBackOff")
        );
        assert_eq!((pod_restarts(&down), pod_restarts(&running())), (7, 2));
    }

    #[test]
    fn other_kinds_say_what_they_have_to_say() {
        let up = running();
        let cluster_ip = json!({"spec": {"type": "ClusterIP", "selector": {"app": "web"}}});
        assert_eq!(read("", "Service", cluster_ip.clone(), &[&up]), said(Some("1/1"), Level::Ok, "ClusterIP"));
        assert_eq!(
            read("", "Service", cluster_ip, &[]),
            said(Some("0/0"), Level::Warning, "ClusterIP \u{b7} no ready endpoints")
        );
        // Without a selector nothing is known of what answers.
        assert_eq!(read("", "Service", json!({"spec": {}}), &[]), said(None, Level::Ok, "ClusterIP"));
        let balanced = |status: Value| json!({"spec": {"type": "LoadBalancer"}, "status": status});
        assert_eq!(read("", "Service", balanced(json!({})), &[]).2, "LoadBalancer \u{b7} pending");
        let given = json!({"loadBalancer": {"ingress": [{"ip": "203.0.113.7"}]}});
        assert_eq!(read("", "Service", balanced(given.clone()), &[]).2, "LoadBalancer \u{b7} 203.0.113.7");

        assert_eq!(read("networking.k8s.io", "Ingress", json!({"status": given}), &[]).2, "203.0.113.7");
        assert_eq!(
            read("networking.k8s.io", "Ingress", json!({"status": {}}), &[]),
            said(None, Level::Progress, "No address")
        );
        let claim = |phase: &str| read("", "PersistentVolumeClaim", json!({"status": {"phase": phase}}), &[]);
        assert_eq!(claim("Bound"), said(None, Level::Ok, "Bound"));
        assert_eq!(claim("Pending").1, Level::Progress);
        assert_eq!(claim("Lost").1, Level::Error);

        // Anything else: its conditions, or that it is there.
        assert_eq!(read("", "ConfigMap", json!({"data": {}}), &[]), said(None, Level::Ok, "Present"));
        let certificate = |status: &str| {
            json!({"status": {"conditions": [
            {"type": "Ready", "status": status, "reason": "Issuing"}]}})
        };
        assert_eq!(read("cert-manager.io", "Certificate", certificate("True"), &[]).2, "Ready");
        assert_eq!(
            read("cert-manager.io", "Certificate", certificate("False"), &[]),
            said(None, Level::Warning, "Not ready \u{b7} Issuing")
        );
        assert_eq!(missing().word, "Missing");
        assert!(presence_only("", "Secret") && presence_only("", "ConfigMap") && !presence_only("", "Service"));
    }
}
