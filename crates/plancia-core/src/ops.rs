//! What Plancia changes in a cluster: delete, scale, restart, pause,
//! suspend, trigger, cordon, drain, and applying edited YAML.
//!
//! Every change is one [`Operation`] on one object, run through
//! [`ClusterSession::operate`]; the application asks first where that is
//! called for ([`Operation::needs_confirmation`]). Nothing here is called
//! by a view on its own: reading never writes. Each of them asks the
//! session's [`Gate`](crate::Gate) first, which refuses for a cluster
//! the user made read-only.

use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, DeleteParams, DynamicObject, EvictParams, ListParams, Patch, PatchParams, PostParams};
use kube::discovery::ApiResource;
use serde_json::{Value, json};

use crate::discovery::ResourceKind;
use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, bounded, classify};

/// The name Plancia writes under, in `managedFields`.
const FIELD_MANAGER: &str = "plancia";

/// A change to one object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Delete,
    /// Set the number of replicas.
    Scale(i32),
    /// Roll every pod of a workload again, as `kubectl rollout restart`.
    Restart,
    /// Pause or resume the rollout of a Deployment.
    Pause(bool),
    /// Suspend or resume a CronJob or a Job.
    Suspend(bool),
    /// Run a CronJob now: a Job from its template.
    Trigger,
    /// Mark a node unschedulable, or schedulable again.
    Cordon(bool),
    /// Cordon a node and evict its pods, as `kubectl drain` with
    /// `--ignore-daemonsets --delete-emptydir-data`.
    Drain,
}

impl Operation {
    /// Whether objects of `kind` can be changed this way.
    pub fn applies_to(&self, kind: &ResourceKind) -> bool {
        let is = |group: &str, names: &[&str]| kind.group == group && names.contains(&kind.kind.as_str());
        match self {
            Operation::Delete => true,
            Operation::Scale(_) => is("apps", &["Deployment", "StatefulSet", "ReplicaSet"]),
            Operation::Restart => is("apps", &["Deployment", "StatefulSet", "DaemonSet"]),
            Operation::Pause(_) => is("apps", &["Deployment"]),
            Operation::Suspend(_) => is("batch", &["CronJob", "Job"]),
            Operation::Trigger => is("batch", &["CronJob"]),
            Operation::Cordon(_) | Operation::Drain => is("", &["Node"]),
        }
    }

    /// Whether the user is asked before it runs: it removes something or
    /// moves workloads.
    pub fn needs_confirmation(&self) -> bool {
        matches!(self, Operation::Delete | Operation::Drain | Operation::Restart)
    }

    /// The verb, for a menu row or a button: "Delete", "Restart".
    pub fn verb(&self) -> &'static str {
        match self {
            Operation::Delete => "Delete",
            Operation::Scale(_) => "Scale",
            Operation::Restart => "Restart",
            Operation::Pause(true) => "Pause rollout",
            Operation::Pause(false) => "Resume rollout",
            Operation::Suspend(true) => "Suspend",
            Operation::Suspend(false) => "Resume",
            Operation::Trigger => "Trigger now",
            Operation::Cordon(true) => "Cordon",
            Operation::Cordon(false) => "Uncordon",
            Operation::Drain => "Drain",
        }
    }

    /// What was done, for a toast: "Deleted", "Scaled to 3".
    pub fn done(&self) -> String {
        match self {
            Operation::Delete => "Deleted".to_string(),
            Operation::Scale(replicas) => format!("Scaled to {replicas}"),
            Operation::Restart => "Restarted".to_string(),
            Operation::Pause(true) => "Paused".to_string(),
            Operation::Pause(false) | Operation::Suspend(false) => "Resumed".to_string(),
            Operation::Suspend(true) => "Suspended".to_string(),
            Operation::Trigger => "Triggered".to_string(),
            Operation::Cordon(true) => "Cordoned".to_string(),
            Operation::Cordon(false) => "Uncordoned".to_string(),
            Operation::Drain => "Drained".to_string(),
        }
    }

    /// What it does, in one sentence, for the confirmation dialog.
    pub fn sentence(&self) -> &'static str {
        match self {
            Operation::Delete => "This cannot be undone. Whatever owns these objects may create them again.",
            Operation::Restart => "Every pod is replaced by a new one, a few at a time.",
            Operation::Drain => "The node is cordoned and its pods are evicted; pods of DaemonSets stay.",
            _ => "",
        }
    }
}

/// The number of replicas an object asks for, if it can be scaled.
pub fn replicas(object: &DynamicObject) -> Option<i32> {
    object.data.pointer("/spec/replicas").and_then(Value::as_i64).map(|n| n as i32)
}

/// Whether a Deployment's rollout is paused, a CronJob or Job suspended,
/// a node cordoned: the state the toggling operations turn around.
pub fn is_held(object: &DynamicObject) -> bool {
    ["/spec/paused", "/spec/suspend", "/spec/unschedulable"]
        .iter()
        .any(|pointer| object.data.pointer(pointer) == Some(&Value::Bool(true)))
}

impl ClusterSession {
    fn api(&self, kind: &ResourceKind, namespace: Option<&str>) -> Api<DynamicObject> {
        let resource = kind.api_resource();
        match namespace {
            Some(namespace) if kind.namespaced => Api::namespaced_with(self.client.clone(), namespace, &resource),
            _ => Api::all_with(self.client.clone(), &resource),
        }
    }

    /// Run `operation` on the object `key` of `kind`. The sentence that
    /// comes back says what happened where that is more than the verb
    /// (a drain says how many pods it evicted).
    pub async fn operate(
        &self,
        operation: &Operation,
        kind: &ResourceKind,
        key: &ObjKey,
    ) -> Result<String, SessionError> {
        let api = self.api(kind, key.namespace.as_deref());
        let action = format!("{} {} {key}", operation.verb().to_lowercase(), kind.kind);
        self.gate.allow(&action)?;
        let fail = |err: kube::Error| classify(err, &self.server, &action);
        let limit = self.options.request_timeout;
        let params = PatchParams { field_manager: Some(FIELD_MANAGER.to_string()), ..PatchParams::default() };
        let merge = |patch: Value| {
            let (api, params, name) = (api.clone(), params.clone(), key.name.clone());
            async move { api.patch(&name, &params, &Patch::Merge(patch)).await.map(drop) }
        };
        let done = Ok(operation.done());
        match operation {
            Operation::Delete => {
                bounded(&self.server, limit, api.delete(&key.name, &DeleteParams::default())).await?.map_err(fail)?;
                done
            }
            Operation::Scale(count) => {
                let patch = Patch::Merge(json!({"spec": {"replicas": count}}));
                bounded(&self.server, limit, api.patch_scale(&key.name, &params, &patch)).await?.map_err(fail)?;
                done
            }
            Operation::Restart => {
                let now = k8s_openapi::jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
                let patch = json!({"spec": {"template": {"metadata": {"annotations": {
                    "kubectl.kubernetes.io/restartedAt": now}}}}});
                bounded(&self.server, limit, merge(patch)).await?.map_err(fail)?;
                done
            }
            Operation::Pause(paused) => {
                bounded(&self.server, limit, merge(json!({"spec": {"paused": paused}}))).await?.map_err(fail)?;
                done
            }
            Operation::Suspend(suspend) => {
                bounded(&self.server, limit, merge(json!({"spec": {"suspend": suspend}}))).await?.map_err(fail)?;
                done
            }
            Operation::Cordon(cordon) => {
                bounded(&self.server, limit, merge(json!({"spec": {"unschedulable": cordon}}))).await?.map_err(fail)?;
                done
            }
            Operation::Trigger => {
                let cron = bounded(&self.server, limit, api.get(&key.name)).await?.map_err(fail)?;
                let job = job_from(&cron, k8s_openapi::jiff::Timestamp::now().as_second());
                let name = job.metadata.name.clone().unwrap_or_default();
                let resource = ApiResource {
                    group: "batch".into(),
                    version: "v1".into(),
                    api_version: "batch/v1".into(),
                    kind: "Job".into(),
                    plural: "jobs".into(),
                };
                let jobs: Api<DynamicObject> = match &key.namespace {
                    Some(namespace) => Api::namespaced_with(self.client.clone(), namespace, &resource),
                    None => Api::all_with(self.client.clone(), &resource),
                };
                let post = PostParams { dry_run: false, field_manager: Some(FIELD_MANAGER.to_string()) };
                bounded(&self.server, limit, jobs.create(&post, &job)).await?.map_err(fail)?;
                Ok(format!("Started job {name}"))
            }
            Operation::Drain => {
                bounded(&self.server, limit, merge(json!({"spec": {"unschedulable": true}}))).await?.map_err(fail)?;
                let pods: Api<Pod> = Api::all(self.client.clone());
                let on_node = ListParams::default().fields(&format!("spec.nodeName={}", key.name));
                let list = bounded(&self.server, limit, pods.list(&on_node)).await?.map_err(fail)?;
                let (mut evicted, mut failed) = (0, Vec::new());
                for pod in list.items.iter().filter(|pod| drains(pod)) {
                    let (Some(name), Some(namespace)) = (&pod.metadata.name, &pod.metadata.namespace) else { continue };
                    let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
                    match bounded(&self.server, limit, pods.evict(name, &EvictParams::default())).await? {
                        Ok(_) => evicted += 1,
                        // Gone meanwhile is as good as evicted.
                        Err(kube::Error::Api(status)) if status.code == 404 => evicted += 1,
                        Err(err) => failed.push(format!("{namespace}/{name}: {}", fail(err))),
                    }
                }
                match failed.len() {
                    0 => Ok(format!("Drained: {evicted} pods evicted")),
                    count => Err(SessionError::Other {
                        action,
                        message: format!(
                            "{evicted} pods were evicted and {count} were not, the first being {}",
                            failed[0]
                        ),
                    }),
                }
            }
        }
    }

    /// Change an object with a JSON merge patch. For what has no
    /// [`Operation`] of its own: the fields a controller acts on, such as
    /// the ones Argo CD reads on an Application. `action` says what is
    /// being done, for the error: "sync Application shop". Answers the
    /// object as the server keeps it after the patch.
    pub async fn patch(
        &self,
        kind: &ResourceKind,
        key: &ObjKey,
        patch: &Value,
        action: &str,
    ) -> Result<DynamicObject, SessionError> {
        self.gate.allow(action)?;
        let api = self.api(kind, key.namespace.as_deref());
        let params = PatchParams { field_manager: Some(FIELD_MANAGER.to_string()), ..PatchParams::default() };
        bounded(&self.server, self.options.request_timeout, api.patch(&key.name, &params, &Patch::Merge(patch)))
            .await?
            .map_err(|err| classify(err, &self.server, action))
    }

    /// Send an object edited as YAML back to the server, replacing the
    /// one it was read from. With `dry_run` the server checks and answers
    /// as if it had, and stores nothing. The text must still carry the
    /// `resourceVersion` it was read with: an object that changed
    /// meanwhile is refused (409), never overwritten.
    pub async fn apply_yaml(
        &self,
        kind: &ResourceKind,
        key: &ObjKey,
        yaml: &str,
        dry_run: bool,
    ) -> Result<DynamicObject, SessionError> {
        let action = format!("{} {} {key}", if dry_run { "validate" } else { "apply" }, kind.kind);
        // A dry run stores nothing, so a read-only cluster still answers it.
        if !dry_run {
            self.gate.allow(&action)?;
        }
        let invalid = |message: String| SessionError::Other { action: action.clone(), message };
        let object: DynamicObject =
            serde_saphyr::from_str(yaml).map_err(|err| invalid(format!("the YAML is not valid: {err}")))?;
        if object.metadata.name.as_deref() != Some(key.name.as_str()) || object.metadata.namespace != key.namespace {
            return Err(invalid("the name and the namespace of an object cannot be changed".to_string()));
        }
        if object.types.as_ref().is_some_and(|types| types.kind != kind.kind) {
            return Err(invalid("the kind of an object cannot be changed".to_string()));
        }
        let params = PostParams { dry_run, field_manager: Some(FIELD_MANAGER.to_string()) };
        let api = self.api(kind, key.namespace.as_deref());
        let mut applied = bounded(&self.server, self.options.request_timeout, api.replace(&key.name, &params, &object))
            .await?
            .map_err(|err| classify(err, &self.server, &action))?;
        applied.metadata.managed_fields = None;
        Ok(applied)
    }
}

/// Whether a drain evicts this pod: not one a DaemonSet would put right
/// back, not a mirror of a static pod, not one that has finished.
fn drains(pod: &Pod) -> bool {
    let daemon = pod.metadata.owner_references.iter().flatten().any(|owner| owner.kind == "DaemonSet");
    let mirror = pod.metadata.annotations.iter().flatten().any(|(key, _)| key == "kubernetes.io/config.mirror");
    let finished = pod
        .status
        .as_ref()
        .and_then(|status| status.phase.as_deref())
        .is_some_and(|phase| phase == "Succeeded" || phase == "Failed");
    !daemon && !mirror && !finished
}

/// The Job a CronJob would start, named like the ones `kubectl create job
/// --from` makes and owned by the CronJob.
fn job_from(cron: &DynamicObject, now: i64) -> DynamicObject {
    let name = cron.metadata.name.clone().unwrap_or_default();
    let template = cron.data.pointer("/spec/jobTemplate").cloned().unwrap_or(Value::Null);
    let mut labels = template.pointer("/metadata/labels").cloned().unwrap_or(json!({}));
    if !labels.is_object() {
        labels = json!({});
    }
    let mut annotations = template.pointer("/metadata/annotations").cloned().unwrap_or(json!({}));
    if !annotations.is_object() {
        annotations = json!({});
    }
    annotations["cronjob.kubernetes.io/instantiate"] = json!("manual");
    // Job names are limited to 63 characters.
    let stem: String = name.chars().take(40).collect();
    serde_json::from_value(json!({
        "apiVersion": "batch/v1",
        "kind": "Job",
        "metadata": {
            "name": format!("{stem}-manual-{now}"),
            "namespace": cron.metadata.namespace,
            "labels": labels,
            "annotations": annotations,
            "ownerReferences": [{
                "apiVersion": "batch/v1", "kind": "CronJob", "name": name,
                "uid": cron.metadata.uid, "controller": true, "blockOwnerDeletion": true,
            }],
        },
        "spec": template.get("spec").cloned().unwrap_or(json!({})),
    }))
    .expect("a Job is a valid object")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(group: &str, kind: &str) -> ResourceKind {
        ResourceKind::new(group, "v1", kind, &format!("{}s", kind.to_lowercase()), true)
    }

    #[test]
    fn operations_apply_to_the_kinds_that_have_them() {
        let deployment = kind("apps", "Deployment");
        let pod = kind("", "Pod");
        let node = kind("", "Node");
        assert!(Operation::Delete.applies_to(&pod) && Operation::Delete.applies_to(&kind("example.test", "Widget")));
        assert!(Operation::Scale(3).applies_to(&deployment) && !Operation::Scale(3).applies_to(&pod));
        assert!(Operation::Restart.applies_to(&kind("apps", "DaemonSet")));
        assert!(!Operation::Restart.applies_to(&kind("apps", "ReplicaSet")));
        assert!(Operation::Pause(true).applies_to(&deployment) && !Operation::Pause(true).applies_to(&node));
        assert!(Operation::Trigger.applies_to(&kind("batch", "CronJob")));
        assert!(Operation::Suspend(true).applies_to(&kind("batch", "Job")));
        assert!(Operation::Drain.applies_to(&node) && Operation::Cordon(false).applies_to(&node));
        assert!(!Operation::Drain.applies_to(&pod));
        // What removes or moves things asks first.
        assert!(Operation::Delete.needs_confirmation() && Operation::Drain.needs_confirmation());
        assert!(!Operation::Scale(1).needs_confirmation() && !Operation::Cordon(true).needs_confirmation());
        assert_eq!(Operation::Scale(3).done(), "Scaled to 3");
    }

    #[test]
    fn a_triggered_job_comes_from_the_template_and_is_owned() {
        let cron: DynamicObject = serde_json::from_value(json!({
            "metadata": {"name": "backup", "namespace": "shop", "uid": "cj-1"},
            "spec": {"schedule": "0 3 * * *", "jobTemplate": {
                "metadata": {"labels": {"app": "backup"}},
                "spec": {"template": {"spec": {"containers": [{"name": "run", "image": "backup:1"}]}}}}},
        }))
        .unwrap();
        let job = job_from(&cron, 1_800_000_000);
        assert_eq!(job.metadata.name.as_deref(), Some("backup-manual-1800000000"));
        assert_eq!(job.metadata.namespace.as_deref(), Some("shop"));
        assert_eq!(job.metadata.labels.as_ref().unwrap()["app"], "backup");
        assert_eq!(job.metadata.annotations.as_ref().unwrap()["cronjob.kubernetes.io/instantiate"], "manual");
        assert_eq!(job.metadata.owner_references.as_ref().unwrap()[0].uid, "cj-1");
        assert_eq!(job.data["spec"]["template"]["spec"]["containers"][0]["image"], "backup:1");
    }

    #[test]
    fn a_drain_leaves_daemon_mirror_and_finished_pods() {
        let pod = |value: Value| -> Pod { serde_json::from_value(value).unwrap() };
        assert!(drains(&pod(json!({"metadata": {"name": "web"}, "status": {"phase": "Running"}}))));
        assert!(!drains(&pod(json!({"metadata": {"name": "agent", "ownerReferences": [
            {"apiVersion": "apps/v1", "kind": "DaemonSet", "name": "agent", "uid": "u"}]}}))));
        assert!(!drains(&pod(json!({"metadata": {"name": "etcd",
            "annotations": {"kubernetes.io/config.mirror": "x"}}}))));
        assert!(!drains(&pod(json!({"metadata": {"name": "job"}, "status": {"phase": "Succeeded"}}))));
    }

    #[test]
    fn held_states_and_replicas_are_read_from_the_spec() {
        let object = |value: Value| -> DynamicObject { serde_json::from_value(value).unwrap() };
        assert_eq!(replicas(&object(json!({"metadata": {}, "spec": {"replicas": 4}}))), Some(4));
        assert_eq!(replicas(&object(json!({"metadata": {}}))), None);
        assert!(is_held(&object(json!({"metadata": {}, "spec": {"paused": true}}))));
        assert!(is_held(&object(json!({"metadata": {}, "spec": {"unschedulable": true}}))));
        assert!(!is_held(&object(json!({"metadata": {}, "spec": {"suspend": false}}))));
    }
}
