//! Argo CD for Plancia.
//!
//! Argo CD keeps Applications, ApplicationSets and AppProjects as custom
//! resources, and its controller acts on what is written to them. So
//! Kubernetes access to the cluster where Argo CD runs is enough: this
//! crate reads an Application (what it deploys and where, whether it is
//! in sync and healthy, its resources, the operation in progress, its
//! history) and builds the patches that ask the controller to sync,
//! refresh, stop an operation or roll back, the same way Argo CD's own
//! API server does. No Argo CD token or endpoint is needed for that.
//!
//! One thing does need Argo CD's own API server: the rendered diff, what
//! Argo CD wants of each resource beside what the cluster has. [`server`]
//! reaches that server through the cluster and logs in to it, and
//! [`diff`] turns its answer into lines.
//!
//! It builds on `plancia-core` for the objects and has no GUI dependency.

pub mod diff;
pub mod server;

pub use plancia_core as core;
use plancia_core::object::parse_time;
use plancia_core::{DynamicObject, Level};
use serde_json::{Value, json};

/// The API group of Argo CD's custom resources.
pub const GROUP: &str = "argoproj.io";
/// The server Argo CD calls the cluster it runs in.
pub const IN_CLUSTER: &str = "https://kubernetes.default.svc";
/// The annotation that asks the controller to compare an Application
/// again; the controller removes it when it has.
pub const REFRESH: &str = "argocd.argoproj.io/refresh";
/// Who Plancia says started an operation.
const USERNAME: &str = "plancia";

/// A resource an Application manages, as its status lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    /// The API group; empty for the core group.
    pub group: String,
    pub kind: String,
    pub namespace: Option<String>,
    pub name: String,
    /// `Synced`, `OutOfSync` or nothing (not compared).
    pub sync: String,
    /// `Healthy`, `Progressing`, `Degraded`...; empty for kinds that have
    /// no health.
    pub health: String,
    /// What the health check says, when it says something.
    pub message: String,
}

/// The operation an Application is running or ran last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    /// `Running`, `Terminating`, `Succeeded`, `Failed`, `Error`.
    pub phase: String,
    pub message: String,
    pub started: Option<i64>,
    pub finished: Option<i64>,
    /// The revision it synced to.
    pub revision: String,
}

impl Operation {
    /// Whether it is still going.
    pub fn is_running(&self) -> bool {
        matches!(self.phase.as_str(), "Running" | "Terminating")
    }
}

/// A deployment in an Application's history.
#[derive(Debug, Clone, PartialEq)]
pub struct Deployment {
    pub id: i64,
    /// The revision for people: a commit cut short.
    pub revision: String,
    /// The revision as the history keeps it, for a rollback.
    pub full_revision: String,
    pub deployed: Option<i64>,
    /// What was deployed from, as the history keeps it: one source, or
    /// several.
    pub source: Option<Value>,
    pub sources: Option<Value>,
    pub revisions: Option<Value>,
}

/// An Application, as its custom resource describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Application {
    pub name: String,
    pub namespace: String,
    pub project: String,
    /// The ApplicationSet that generated it, when one did.
    pub set: Option<String>,
    /// `Synced`, `OutOfSync`, `Unknown`.
    pub sync: String,
    /// `Healthy`, `Progressing`, `Degraded`, `Suspended`, `Missing`, `Unknown`.
    pub health: String,
    /// Where it deploys from: the repository, and the path or chart.
    pub repository: String,
    pub path: String,
    /// The revision it follows (a branch, a tag, a chart version), and
    /// the one it was last compared with.
    pub target_revision: String,
    pub revision: String,
    /// Where it deploys to: the cluster's URL or name, and the namespace.
    pub destination: String,
    /// The cluster's URL and the name Argo CD knows it by, as the
    /// Application gives them: one of the two, the other is empty.
    pub destination_server: String,
    pub destination_name: String,
    pub destination_namespace: String,
    /// Argo CD syncs it by itself when it is out of sync.
    pub automated: bool,
    pub operation: Option<Operation>,
    pub resources: Vec<Resource>,
    /// The deployments so far, the latest first.
    pub history: Vec<Deployment>,
    /// What Argo CD complains about: `(type, message)`.
    pub conditions: Vec<(String, String)>,
    pub reconciled: Option<i64>,
    /// The refresh that was asked for and the controller has not done
    /// yet: `normal` or `hard`.
    pub refresh: Option<String>,
    /// An operation was asked for and the controller has not taken it up.
    pub requested: bool,
}

impl Application {
    /// Whether it deploys to the cluster Argo CD runs in, so that its
    /// resources are in the cluster on screen.
    pub fn is_in_cluster(&self) -> bool {
        self.destination == IN_CLUSTER || self.destination == "in-cluster"
    }
}

/// How a sync status reads in the status vocabulary of every screen.
pub fn sync_level(status: &str) -> Level {
    match status {
        "Synced" => Level::Ok,
        "OutOfSync" => Level::Warning,
        "" => Level::Inactive,
        _ => Level::Unknown,
    }
}

/// How a health status reads.
pub fn health_level(status: &str) -> Level {
    match status {
        "Healthy" => Level::Ok,
        "Progressing" => Level::Progress,
        "Degraded" | "Missing" => Level::Error,
        "Suspended" | "" => Level::Inactive,
        _ => Level::Unknown,
    }
}

/// How the phase of an operation reads.
pub fn phase_level(phase: &str) -> Level {
    match phase {
        "Succeeded" => Level::Ok,
        "Running" | "Terminating" => Level::Progress,
        "Failed" | "Error" => Level::Error,
        _ => Level::Unknown,
    }
}

fn text(value: &Value, pointer: &str) -> String {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn list<'a>(value: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    value.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

/// A revision for people: a commit is cut to seven characters, several
/// revisions are joined.
fn short(revision: &str) -> String {
    let is_commit = revision.len() == 40 && revision.chars().all(|c| c.is_ascii_hexdigit());
    if is_commit { revision[..7].to_string() } else { revision.to_string() }
}

/// The revision at `single`, or the ones at `several`, of a JSON value.
fn revisions(value: &Value, single: &str, several: &str) -> String {
    match text(value, single) {
        one if !one.is_empty() => short(&one),
        _ => list(value, several).filter_map(Value::as_str).map(short).collect::<Vec<_>>().join(", "),
    }
}

/// Read an Application from its custom resource.
pub fn application(object: &DynamicObject) -> Application {
    let data = &object.data;
    // One source, or the first of several: enough to say what it is.
    let source = match data.pointer("/spec/source") {
        Some(source) => source.clone(),
        None => data.pointer("/spec/sources/0").cloned().unwrap_or(Value::Null),
    };
    let more = list(data, "/spec/sources").count().saturating_sub(1);
    let path = match (text(&source, "/chart"), text(&source, "/path")) {
        (chart, _) if !chart.is_empty() => chart,
        (_, path) => path,
    };
    let operation = data.pointer("/status/operationState").map(|state| Operation {
        phase: text(state, "/phase"),
        message: text(state, "/message"),
        started: parse_time(&text(state, "/startedAt")),
        finished: parse_time(&text(state, "/finishedAt")),
        revision: revisions(state, "/syncResult/revision", "/syncResult/revisions"),
    });
    let resources = list(data, "/status/resources")
        .map(|resource| Resource {
            group: text(resource, "/group"),
            kind: text(resource, "/kind"),
            namespace: Some(text(resource, "/namespace")).filter(|namespace| !namespace.is_empty()),
            name: text(resource, "/name"),
            sync: text(resource, "/status"),
            health: text(resource, "/health/status"),
            message: text(resource, "/health/message"),
        })
        .collect();
    let mut history: Vec<Deployment> = list(data, "/status/history")
        .map(|entry| Deployment {
            id: entry.get("id").and_then(Value::as_i64).unwrap_or(0),
            revision: revisions(entry, "/revision", "/revisions"),
            full_revision: text(entry, "/revision"),
            deployed: parse_time(&text(entry, "/deployedAt")),
            source: entry.get("source").cloned(),
            sources: entry.get("sources").cloned(),
            revisions: entry.get("revisions").cloned(),
        })
        .collect();
    history.reverse();
    let set = object.metadata.owner_references.iter().flatten().find(|owner| owner.kind == "ApplicationSet");
    Application {
        name: object.metadata.name.clone().unwrap_or_default(),
        namespace: object.metadata.namespace.clone().unwrap_or_default(),
        project: text(data, "/spec/project"),
        set: set.map(|owner| owner.name.clone()),
        sync: text(data, "/status/sync/status"),
        health: text(data, "/status/health/status"),
        repository: text(&source, "/repoURL"),
        path: if more > 0 { format!("{path} (+{more} more)") } else { path },
        target_revision: text(&source, "/targetRevision"),
        revision: revisions(data, "/status/sync/revision", "/status/sync/revisions"),
        destination: match text(data, "/spec/destination/server") {
            server if !server.is_empty() => server,
            _ => text(data, "/spec/destination/name"),
        },
        destination_server: text(data, "/spec/destination/server"),
        destination_name: text(data, "/spec/destination/name"),
        destination_namespace: text(data, "/spec/destination/namespace"),
        automated: data.pointer("/spec/syncPolicy/automated").is_some_and(|automated| !automated.is_null()),
        operation,
        resources,
        history,
        conditions: list(data, "/status/conditions").map(|c| (text(c, "/type"), text(c, "/message"))).collect(),
        reconciled: parse_time(&text(data, "/status/reconciledAt")),
        refresh: object.metadata.annotations.as_ref().and_then(|annotations| annotations.get(REFRESH)).cloned(),
        requested: data.get("operation").is_some_and(|operation| !operation.is_null()),
    }
}

/// Whether two API server addresses are the same cluster: as written,
/// but for the case of scheme and host, a trailing slash and the port
/// `https` has anyway.
pub fn same_server(a: &str, b: &str) -> bool {
    fn plain(url: &str) -> String {
        let url = url.trim().trim_end_matches('/').to_lowercase();
        let url = url.strip_suffix(":443").filter(|_| url.starts_with("https://")).unwrap_or(&url);
        url.to_string()
    }
    !a.trim().is_empty() && plain(a) == plain(b)
}

/// What a sync does beyond applying the manifests.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncOptions {
    /// Delete resources that are no longer in the source.
    pub prune: bool,
    /// Go through the motions and change nothing.
    pub dry_run: bool,
    /// Sync only these resources; all of them when empty.
    pub resources: Vec<Resource>,
}

/// The patch that asks the controller to sync an Application: it writes
/// the `operation` Argo CD's own API server would.
pub fn sync_patch(options: &SyncOptions) -> Value {
    let mut sync = json!({"prune": options.prune, "dryRun": options.dry_run, "syncStrategy": {"hook": {}}});
    if !options.resources.is_empty() {
        let chosen: Vec<Value> = options
            .resources
            .iter()
            .map(|resource| {
                let mut entry = json!({"group": resource.group, "kind": resource.kind, "name": resource.name});
                if let Some(namespace) = &resource.namespace {
                    entry["namespace"] = json!(namespace);
                }
                entry
            })
            .collect();
        sync["resources"] = json!(chosen);
    }
    json!({"operation": {"initiatedBy": {"username": USERNAME}, "sync": sync}})
}

/// The patch that asks the controller to compare an Application with its
/// source again; `hard` also drops the cached manifests.
pub fn refresh_patch(hard: bool) -> Value {
    let kind = if hard { "hard" } else { "normal" };
    json!({"metadata": {"annotations": {REFRESH: kind}}})
}

/// The patch that asks the controller to stop the operation in progress.
pub fn terminate_patch() -> Value {
    json!({"status": {"operationState": {"phase": "Terminating"}}})
}

/// The patch that syncs an Application back to a deployment of its
/// history. Argo CD refuses a rollback while the Application syncs by
/// itself, since it would sync forward again at once; so does this.
pub fn rollback_patch(application: &Application, id: i64) -> Result<Value, String> {
    if application.automated {
        return Err("automated sync is on for this Application, and would undo a rollback at once".to_string());
    }
    let entry =
        application.history.iter().find(|entry| entry.id == id).ok_or("that deployment is no longer in the history")?;
    let mut sync = json!({"prune": false, "dryRun": false, "syncStrategy": {"apply": {}}});
    // The history keeps one source and revision, or several of each.
    match (&entry.sources, &entry.revisions) {
        (Some(sources), Some(revisions)) if sources.as_array().is_some_and(|list| !list.is_empty()) => {
            sync["sources"] = sources.clone();
            sync["revisions"] = revisions.clone();
        }
        _ => {
            sync["revision"] = json!(entry.full_revision);
            if let Some(source) = &entry.source {
                sync["source"] = source.clone();
            }
        }
    }
    Ok(json!({"operation": {"initiatedBy": {"username": USERNAME}, "sync": sync}}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(value: Value) -> DynamicObject {
        serde_json::from_value(value).unwrap()
    }

    fn shop() -> DynamicObject {
        object(json!({
            "metadata": {"name": "shop", "namespace": "argocd", "ownerReferences": [
                {"apiVersion": "argoproj.io/v1alpha1", "kind": "ApplicationSet", "name": "tenants", "uid": "u"}]},
            "spec": {
                "project": "retail",
                "source": {"repoURL": "https://git.example.test/shop.git", "path": "deploy", "targetRevision": "main"},
                "destination": {"server": IN_CLUSTER, "namespace": "shop"},
            },
            "status": {
                "sync": {"status": "OutOfSync", "revision": "0123456789abcdef0123456789abcdef01234567"},
                "health": {"status": "Degraded"},
                "reconciledAt": "2026-12-19T10:00:00Z",
                "operationState": {"phase": "Failed", "message": "one or more objects failed to apply",
                    "startedAt": "2026-12-19T09:59:00Z", "finishedAt": "2026-12-19T09:59:30Z",
                    "syncResult": {"revision": "0123456789abcdef0123456789abcdef01234567"}},
                "resources": [
                    {"group": "apps", "kind": "Deployment", "namespace": "shop", "name": "web", "status": "OutOfSync",
                     "health": {"status": "Degraded", "message": "Deployment exceeded its progress deadline"}},
                    {"kind": "Service", "namespace": "shop", "name": "web", "status": "Synced", "health": {"status": "Healthy"}},
                    {"kind": "ConfigMap", "namespace": "shop", "name": "settings", "status": "Synced"},
                ],
                "history": [
                    {"id": 3, "revision": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "deployedAt": "2026-12-01T10:00:00Z",
                     "source": {"repoURL": "https://git.example.test/shop.git", "path": "deploy", "targetRevision": "main"}},
                    {"id": 4, "revision": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "deployedAt": "2026-12-10T10:00:00Z"},
                ],
                "conditions": [{"type": "SyncError", "message": "failed to sync"}],
            },
        }))
    }

    #[test]
    fn an_application_is_read_from_its_resource() {
        let app = application(&shop());
        assert_eq!((app.name.as_str(), app.project.as_str(), app.set.as_deref()), ("shop", "retail", Some("tenants")));
        assert_eq!((app.sync.as_str(), app.health.as_str()), ("OutOfSync", "Degraded"));
        assert_eq!(
            (app.path.as_str(), app.target_revision.as_str(), app.revision.as_str()),
            ("deploy", "main", "0123456")
        );
        assert!(app.is_in_cluster() && !app.automated);
        let operation = app.operation.as_ref().unwrap();
        assert_eq!((operation.phase.as_str(), operation.is_running()), ("Failed", false));
        assert_eq!(operation.finished, parse_time("2026-12-19T09:59:30Z"));
        assert_eq!(app.resources.len(), 3);
        assert_eq!((app.resources[0].group.as_str(), app.resources[0].health.as_str()), ("apps", "Degraded"));
        assert_eq!((app.resources[2].group.as_str(), app.resources[2].health.as_str()), ("", ""));
        // The history comes the latest first.
        assert_eq!(app.history.iter().map(|entry| entry.id).collect::<Vec<_>>(), [4, 3]);
        assert_eq!(app.conditions, [("SyncError".to_string(), "failed to sync".to_string())]);
        assert_eq!(
            (sync_level("OutOfSync"), health_level("Degraded"), phase_level("Running")),
            (Level::Warning, Level::Error, Level::Progress)
        );

        // Several sources: the first says what it is, and the rest are counted.
        let multi = object(
            json!({"metadata": {"name": "argocd", "namespace": "argocd"}, "spec": {"project": "default",
            "sources": [{"repoURL": "https://charts.example.test", "chart": "argo-cd", "targetRevision": "10.10.3"},
                        {"repoURL": "https://git.example.test/values.git", "targetRevision": "main"}],
            "destination": {"name": "prod", "namespace": "argocd"}, "syncPolicy": {"automated": {"prune": true}}},
            "status": {"sync": {"status": "Synced", "revisions": ["10.10.3", "cccccccccccccccccccccccccccccccccccccccc"]}}}),
        );
        let app = application(&multi);
        assert_eq!((app.path.as_str(), app.revision.as_str()), ("argo-cd (+1 more)", "10.10.3, ccccccc"));
        assert!(app.automated && !app.is_in_cluster() && app.operation.is_none());
        assert_eq!((app.destination_name.as_str(), app.destination_server.as_str()), ("prod", ""));
    }

    #[test]
    fn what_was_asked_and_not_done_yet_is_read() {
        let mut asked = shop();
        assert!(!application(&asked).requested && application(&asked).refresh.is_none());
        asked.metadata.annotations = Some([(REFRESH.to_string(), "hard".to_string())].into());
        asked.data["operation"] = json!({"sync": {}});
        let app = application(&asked);
        assert_eq!((app.refresh.as_deref(), app.requested), (Some("hard"), true));
    }

    #[test]
    fn servers_are_compared_as_addresses() {
        assert!(same_server("https://Prod.example.test:6443/", "https://prod.example.test:6443"));
        assert!(same_server("https://prod.example.test:443", "https://prod.example.test"));
        assert!(!same_server("https://prod.example.test:6443", "https://prod.example.test"));
        assert!(!same_server("", ""));
    }

    #[test]
    fn patches_write_what_the_controller_acts_on() {
        assert_eq!(
            sync_patch(&SyncOptions::default()),
            json!({"operation": {"initiatedBy": {"username": "plancia"},
                "sync": {"prune": false, "dryRun": false, "syncStrategy": {"hook": {}}}}})
        );
        let app = application(&shop());
        let options = SyncOptions {
            prune: true,
            dry_run: true,
            resources: vec![app.resources[0].clone(), app.resources[2].clone()],
        };
        let patch = sync_patch(&options);
        assert_eq!(patch["operation"]["sync"]["prune"], true);
        assert_eq!(
            patch["operation"]["sync"]["resources"],
            json!([{"group": "apps", "kind": "Deployment", "name": "web", "namespace": "shop"},
                   {"group": "", "kind": "ConfigMap", "name": "settings", "namespace": "shop"}])
        );
        assert_eq!(refresh_patch(true)["metadata"]["annotations"]["argocd.argoproj.io/refresh"], "hard");
        assert_eq!(refresh_patch(false)["metadata"]["annotations"]["argocd.argoproj.io/refresh"], "normal");
        assert_eq!(terminate_patch()["status"]["operationState"]["phase"], "Terminating");

        // A rollback syncs to what the history kept.
        let back = rollback_patch(&app, 3).unwrap();
        assert_eq!(back["operation"]["sync"]["revision"], "a".repeat(40), "the whole revision, not the short one");
        assert_eq!(back["operation"]["sync"]["source"]["path"], "deploy");
        assert!(rollback_patch(&app, 99).unwrap_err().contains("no longer in the history"));
        let mut automated = app.clone();
        automated.automated = true;
        assert!(rollback_patch(&automated, 3).unwrap_err().contains("automated sync is on"));
    }
}
