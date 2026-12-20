//! Flux: its sources, Kustomizations, HelmReleases, and the kinds of
//! image automation and notification, read from their custom resources.
//!
//! Everything is read by path from dynamic objects, so `v1`, `v1beta2`
//! and `v2` of a kind are the same to this file: a field a version does
//! not have is simply not shown.
//!
//! The hierarchy is the relation graph's: a source opens into the
//! Kustomizations and HelmReleases that read it, a Kustomization into
//! the objects of its inventory (`status.inventory`), a HelmRelease into
//! the objects that carry its labels, and those into their own trees.

use kube::api::DynamicObject;
use serde_json::{Value, json};

use crate::discovery::ResourceKind;
use crate::facts::{self, Facts, Group, Link, condition, items, message, text, text_cell};
use crate::object::ObjKey;
use crate::relation::{Names, Reach, Relation, Selector, Via, name, namespaced_name};
use crate::view::{CellValue, ColumnDef, Level, Size};

pub const SOURCE: &str = "source.toolkit.fluxcd.io";
pub const KUSTOMIZE: &str = "kustomize.toolkit.fluxcd.io";
pub const HELM: &str = "helm.toolkit.fluxcd.io";
pub const IMAGE: &str = "image.toolkit.fluxcd.io";
pub const NOTIFICATION: &str = "notification.toolkit.fluxcd.io";

/// The annotation whose change makes a controller reconcile at once.
pub const REQUESTED_AT: &str = "reconcile.fluxcd.io/requestedAt";

/// The kinds a source can be.
const SOURCES: [&str; 5] = ["GitRepository", "OCIRepository", "HelmRepository", "HelmChart", "Bucket"];

/// The versions Flux has served its sources at, the newest first.
pub const SOURCE_VERSIONS: [&str; 3] = ["v1", "v1beta2", "v1beta1"];

/// The resource name of a source kind in addresses: `gitrepositories`.
pub fn source_plural(kind: &str) -> String {
    match kind.to_lowercase() {
        kind if kind.ends_with('y') => format!("{}ies", &kind[..kind.len() - 1]),
        kind => format!("{kind}s"),
    }
}

fn is_flux(kind: &ResourceKind) -> bool {
    [SOURCE, KUSTOMIZE, HELM, IMAGE, NOTIFICATION].contains(&kind.group.as_str())
}

/// Whether a reconciliation of objects of `kind` can be asked for.
pub fn reconciles(kind: &ResourceKind) -> bool {
    match kind.group.as_str() {
        SOURCE => SOURCES.contains(&kind.kind.as_str()),
        KUSTOMIZE => kind.kind == "Kustomization",
        HELM => kind.kind == "HelmRelease",
        IMAGE => matches!(kind.kind.as_str(), "ImageRepository" | "ImageUpdateAutomation"),
        NOTIFICATION => kind.kind == "Receiver",
        _ => false,
    }
}

/// Whether objects of `kind` read a source that can be reconciled first.
pub fn has_source(kind: &ResourceKind) -> bool {
    kind.is(KUSTOMIZE, "Kustomization") || kind.is(HELM, "HelmRelease")
}

/// Whether objects of `kind` can be suspended (`spec.suspend`).
pub fn suspends(kind: &ResourceKind) -> bool {
    reconciles(kind) || kind.is(NOTIFICATION, "Alert")
}

/// The patch that asks for a reconciliation: the annotation set to `now`.
pub fn reconcile_patch(now: &str) -> Value {
    json!({"metadata": {"annotations": {REQUESTED_AT: now}}})
}

/// A reference to a source: `{kind, name, namespace}`, in the namespace
/// of the object that holds it unless it names another.
fn reference(object: &DynamicObject, pointer: &str) -> Option<(String, ObjKey)> {
    let found = object.data.pointer(pointer)?;
    let kind = found["kind"].as_str().filter(|kind| !kind.is_empty())?;
    let name = found["name"].as_str().filter(|name| !name.is_empty())?;
    let namespace = found["namespace"].as_str().filter(|ns| !ns.is_empty()).or(object.metadata.namespace.as_deref());
    Some((kind.to_string(), ObjKey::new(namespace, name)))
}

/// What a Kustomization or a HelmRelease reads, as `(kind, key)` of
/// objects in the source group, the nearest first: a HelmRelease its
/// chart, then where the chart comes from.
pub fn sources(kind: &ResourceKind, object: &DynamicObject) -> Vec<(String, ObjKey)> {
    let mut found = Vec::new();
    if kind.is(KUSTOMIZE, "Kustomization") {
        found.extend(reference(object, "/spec/sourceRef"));
    } else if kind.is(HELM, "HelmRelease") {
        if let Some((namespace, name)) = text(object, "/status/helmChart").split_once('/') {
            found.push(("HelmChart".to_string(), ObjKey::new(Some(namespace), name)));
        }
        found.extend(reference(object, "/spec/chartRef"));
        found.extend(reference(object, "/spec/chart/spec/sourceRef"));
    }
    found.retain(|(kind, _)| SOURCES.contains(&kind.as_str()));
    found.dedup();
    found
}

fn source_keys(found: Vec<(String, ObjKey)>) -> Vec<String> {
    found.into_iter().map(|(kind, key)| format!("{kind}/{key}")).collect()
}

/// The key a source is referred to by: `Kind/namespace/name`.
fn own_key(object: &DynamicObject, kind: &str) -> Vec<String> {
    namespaced_name(object).into_iter().map(|key| format!("{kind}/{key}")).collect()
}

fn kustomization_sources(object: &DynamicObject) -> Vec<String> {
    source_keys(reference(object, "/spec/sourceRef").into_iter().collect())
}

fn release_sources(object: &DynamicObject) -> Vec<String> {
    let mut found: Vec<(String, ObjKey)> = Vec::new();
    if let Some((namespace, name)) = text(object, "/status/helmChart").split_once('/') {
        found.push(("HelmChart".to_string(), ObjKey::new(Some(namespace), name)));
    }
    found.extend(reference(object, "/spec/chartRef"));
    found.extend(reference(object, "/spec/chart/spec/sourceRef"));
    source_keys(found)
}

/// One entry of a Kustomization's inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub group: String,
    pub kind: String,
    pub key: ObjKey,
}

/// What a Kustomization applied, from `status.inventory.entries`. An
/// entry's id is `<namespace>_<name>_<group>_<kind>`, with an empty
/// namespace for what has none and an empty group for the core one.
pub fn inventory(object: &DynamicObject) -> Vec<Entry> {
    items(&object.data, "/status/inventory/entries")
        .filter_map(|entry| {
            let mut parts = entry["id"].as_str()?.rsplitn(3, '_');
            let (kind, group, rest) = (parts.next()?, parts.next()?, parts.next()?);
            let (namespace, name) = rest.split_once('_')?;
            let namespace = Some(namespace).filter(|ns| !ns.is_empty());
            Some(Entry { group: group.to_string(), kind: kind.to_string(), key: ObjKey::new(namespace, name) })
        })
        .collect()
}

/// The entries of one kind in an inventory, as `namespace/name`, or as
/// the name alone for a kind without namespaces.
fn inventory_keys(object: &DynamicObject, group: &str, kind: &str) -> Vec<String> {
    inventory(object)
        .into_iter()
        .filter(|entry| entry.group == group && entry.kind == kind)
        .map(|entry| entry.key.to_string())
        .collect()
}

/// The objects a HelmRelease made carry its name and namespace as labels.
fn release_selector(release: &DynamicObject) -> Option<Selector> {
    let (name, namespace) = (release.metadata.name.clone()?, release.metadata.namespace.clone()?);
    Some(Selector::of_labels(vec![(format!("{HELM}/name"), name), (format!("{HELM}/namespace"), namespace)]))
}

/// Where a HelmRelease installs: its target namespace, or its own.
fn release_namespaces(release: &DynamicObject) -> Vec<String> {
    match text(release, "/spec/targetNamespace") {
        "" => release.metadata.namespace.clone().into_iter().collect(),
        target => vec![target.to_string()],
    }
}

/// A relation from a Kustomization to the objects of one kind in its
/// inventory, which names them with their namespaces.
macro_rules! applied {
    ($group:literal, $kind:literal) => {
        Relation::new($group, $kind, Via::Keys { parent: |o| inventory_keys(o, $group, $kind), child: namespaced_name })
            .naming(Names::NamespacedName)
            .reaching(Reach::Named)
    };
}

/// A relation from a HelmRelease to the objects of one kind it installed.
macro_rules! installed {
    ($group:literal, $kind:literal) => {
        Relation::new($group, $kind, Via::Selector(release_selector)).meta().reaching(Reach::In(release_namespaces))
    };
}

/// The children objects of a Flux kind have.
pub(crate) fn relations(kind: &ResourceKind) -> Option<Vec<Relation>> {
    if !is_flux(kind) {
        return None;
    }
    // What reads a source: found by the reference it holds, in any namespace.
    let readers = |parent: fn(&DynamicObject) -> Vec<String>| {
        vec![
            Relation::new(KUSTOMIZE, "Kustomization", Via::Keys { parent, child: kustomization_sources })
                .meta()
                .reaching(Reach::All),
            Relation::new(HELM, "HelmRelease", Via::Keys { parent, child: release_sources })
                .meta()
                .reaching(Reach::All),
        ]
    };
    Some(match (kind.group.as_str(), kind.kind.as_str()) {
        (SOURCE, "GitRepository") => readers(|o| own_key(o, "GitRepository")),
        (SOURCE, "OCIRepository") => readers(|o| own_key(o, "OCIRepository")),
        (SOURCE, "Bucket") => readers(|o| own_key(o, "Bucket")),
        (SOURCE, "HelmRepository") => readers(|o| own_key(o, "HelmRepository")),
        (SOURCE, "HelmChart") => readers(|o| own_key(o, "HelmChart")).split_off(1),
        (KUSTOMIZE, "Kustomization") => vec![
            Relation::new("", "Namespace", Via::Keys { parent: |o| inventory_keys(o, "", "Namespace"), child: name })
                .naming(Names::Name),
            applied!("kustomize.toolkit.fluxcd.io", "Kustomization"),
            applied!("helm.toolkit.fluxcd.io", "HelmRelease"),
            applied!("source.toolkit.fluxcd.io", "GitRepository"),
            applied!("source.toolkit.fluxcd.io", "OCIRepository"),
            applied!("source.toolkit.fluxcd.io", "HelmRepository"),
            applied!("apps", "Deployment"),
            applied!("apps", "StatefulSet"),
            applied!("apps", "DaemonSet"),
            applied!("batch", "CronJob"),
            applied!("batch", "Job"),
            applied!("", "Service"),
            applied!("networking.k8s.io", "Ingress"),
            applied!("gateway.networking.k8s.io", "Gateway"),
            applied!("gateway.networking.k8s.io", "HTTPRoute"),
            applied!("cert-manager.io", "Certificate"),
            applied!("autoscaling", "HorizontalPodAutoscaler"),
            applied!("keda.sh", "ScaledObject"),
            applied!("", "ConfigMap"),
            applied!("", "Secret"),
            applied!("", "ServiceAccount"),
            applied!("", "PersistentVolumeClaim"),
        ],
        (HELM, "HelmRelease") => vec![
            installed!("apps", "Deployment"),
            installed!("apps", "StatefulSet"),
            installed!("apps", "DaemonSet"),
            installed!("batch", "CronJob"),
            installed!("batch", "Job"),
            installed!("", "Service"),
            installed!("networking.k8s.io", "Ingress"),
            installed!("gateway.networking.k8s.io", "HTTPRoute"),
            installed!("cert-manager.io", "Certificate"),
            installed!("autoscaling", "HorizontalPodAutoscaler"),
            installed!("", "ConfigMap"),
            installed!("", "Secret"),
            installed!("", "ServiceAccount"),
            installed!("", "PersistentVolumeClaim"),
        ],
        (IMAGE, "ImageRepository") => vec![
            Relation::new(IMAGE, "ImagePolicy", Via::Keys { parent: namespaced_name, child: policy_repository })
                .meta()
                .reaching(Reach::All),
        ],
        (NOTIFICATION, "Alert") => vec![
            Relation::new(NOTIFICATION, "Provider", Via::Keys { parent: alert_provider, child: name })
                .naming(Names::Name),
        ],
        _ => Vec::new(),
    })
}

fn policy_repository(policy: &DynamicObject) -> Vec<String> {
    let namespace = match text(policy, "/spec/imageRepositoryRef/namespace") {
        "" => policy.metadata.namespace.as_deref().unwrap_or_default(),
        named => named,
    };
    match text(policy, "/spec/imageRepositoryRef/name") {
        "" => Vec::new(),
        name => vec![format!("{namespace}/{name}")],
    }
}

fn alert_provider(alert: &DynamicObject) -> Vec<String> {
    crate::relation::text(alert, "/spec/providerRef/name")
}

/// How a Flux object stands: Suspended, Stalled, Reconciling, Ready or
/// Not ready, from `spec.suspend` and its conditions.
pub fn status(object: &DynamicObject) -> CellValue {
    let ready = condition(object, "Ready");
    if object.data.pointer("/spec/suspend") == Some(&Value::Bool(true)) {
        facts::status("Suspended", Level::Inactive)
    } else if facts::holds(object, "Stalled") {
        facts::status("Stalled", Level::Error)
    } else if facts::holds(object, "Reconciling") {
        facts::status("Reconciling", Level::Progress)
    } else {
        match facts::state(ready) {
            Some("True") => facts::status("Ready", Level::Ok),
            Some("False") => facts::status("Not ready", Level::Error),
            Some(_) => facts::status("Unknown", Level::Unknown),
            // A Helm repository of an OCI registry is only an address:
            // nothing reconciles it, and it has no conditions.
            None if text(object, "/spec/type") == "oci" => CellValue::Empty,
            None => facts::status("Pending", Level::Progress),
        }
    }
}

/// What the controller last said: the message of Ready, or of what
/// stands in its way.
fn said(object: &DynamicObject) -> String {
    ["Stalled", "Reconciling", "Ready"]
        .iter()
        .filter(|kind| **kind == "Ready" || facts::holds(object, kind))
        .map(|kind| message(condition(object, kind)))
        .find(|message| !message.is_empty())
        .unwrap_or_default()
}

/// A revision as it is short enough for a column: `main@sha1:5a4b3c2d`.
/// A digest keeps its first eight characters; a version stays whole.
pub fn short_revision(revision: &str) -> String {
    match revision.rsplit_once(':') {
        Some((before, digest)) if digest.len() > 8 && digest.chars().all(|c| c.is_ascii_hexdigit()) => {
            format!("{before}:{}", &digest[..8])
        }
        _ => revision.to_string(),
    }
}

/// The revision an object is at: what a source last fetched, what a
/// Kustomization last applied, the chart version a HelmRelease installed.
fn revision(object: &DynamicObject) -> &str {
    let at = |pointer| Some(text(object, pointer)).filter(|found| !found.is_empty());
    at("/status/artifact/revision")
        .or(at("/status/lastAppliedRevision"))
        .or(at("/status/history/0/chartVersion"))
        .or(at("/status/lastAttemptedRevision"))
        .unwrap_or_default()
}

/// When the object last changed its state: the last transition of Ready.
fn updated(object: &DynamicObject) -> CellValue {
    let fetched = facts::time(object, "/status/artifact/lastUpdateTime");
    fetched.or(facts::since(condition(object, "Ready"))).map_or(CellValue::Empty, CellValue::Time)
}

fn source_cell(object: &DynamicObject) -> CellValue {
    let found = reference(object, "/spec/sourceRef")
        .or_else(|| reference(object, "/spec/chartRef"))
        .or_else(|| reference(object, "/spec/chart/spec/sourceRef"));
    text_cell(found.map(|(kind, key)| format!("{kind}/{}", key.name)).unwrap_or_default())
}

fn chart_cell(release: &DynamicObject) -> CellValue {
    match text(release, "/spec/chart/spec/chart") {
        "" => text_cell(text(release, "/spec/chartRef/name")),
        chart => text_cell(chart),
    }
}

/// The columns of a Flux kind, between its name and its age.
pub(crate) fn columns(kind: &ResourceKind) -> Option<Vec<ColumnDef>> {
    use Size::*;
    if !is_flux(kind) {
        return None;
    }
    let (field, computed) = (ColumnDef::field, ColumnDef::computed);
    let state = || computed("Status", Medium, status);
    let revision = || computed("Revision", Medium, |o| text_cell(short_revision(revision(o))));
    let message = || computed("Message", Large, |o| text_cell(said(o)));
    let updated = || ColumnDef::moment("Updated", updated);
    Some(match (kind.group.as_str(), kind.kind.as_str()) {
        (SOURCE, "HelmChart") => vec![
            state(),
            field("Chart", Medium, &["spec", "chart"]),
            computed("Source", Medium, source_cell),
            revision(),
            message(),
            updated(),
        ],
        (SOURCE, "Bucket") => {
            vec![state(), field("URL", Large, &["spec", "endpoint"]), revision(), message(), updated()]
        }
        (SOURCE, _) => vec![state(), field("URL", Large, &["spec", "url"]), revision(), message(), updated()],
        (KUSTOMIZE, "Kustomization") => vec![
            state(),
            computed("Source", Medium, source_cell),
            field("Path", Medium, &["spec", "path"]),
            revision(),
            message(),
            updated(),
        ],
        (HELM, "HelmRelease") => vec![
            state(),
            computed("Chart", Medium, chart_cell),
            computed("Source", Medium, source_cell),
            revision(),
            message(),
            updated(),
        ],
        (IMAGE, "ImageRepository") => vec![
            state(),
            field("Image", Large, &["spec", "image"]),
            field("Tags", Small, &["status", "lastScanResult", "tagCount"]).numeric(),
            message(),
            updated(),
        ],
        (IMAGE, "ImagePolicy") => vec![
            state(),
            computed("Latest", Large, |o| match text(o, "/status/latestImage") {
                "" => text_cell(
                    [text(o, "/status/latestRef/name"), text(o, "/status/latestRef/tag")]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(":"),
                ),
                image => text_cell(image),
            }),
            message(),
        ],
        (IMAGE, "ImageUpdateAutomation") => vec![
            state(),
            computed("Source", Medium, source_cell),
            field("Pushed", Medium, &["status", "lastPushCommit"]),
            message(),
            updated(),
        ],
        (NOTIFICATION, "Provider") => vec![
            field("Type", Medium, &["spec", "type"]),
            field("Channel", Medium, &["spec", "channel"]),
            computed("Status", Medium, |o| match facts::condition(o, "Ready") {
                Some(_) => status(o),
                None => CellValue::Empty,
            }),
        ],
        (NOTIFICATION, "Alert") => vec![
            field("Provider", Medium, &["spec", "providerRef", "name"]),
            field("Severity", Small, &["spec", "eventSeverity"]),
            computed("Status", Medium, |o| {
                let suspended = o.data.pointer("/spec/suspend") == Some(&Value::Bool(true));
                if suspended || facts::condition(o, "Ready").is_some() { status(o) } else { CellValue::Empty }
            }),
        ],
        (NOTIFICATION, "Receiver") => vec![
            state(),
            field("Type", Medium, &["spec", "type"]),
            field("Webhook", Large, &["status", "webhookPath"]),
            message(),
        ],
        _ => vec![state(), message()],
    })
}

/// What the side panel says about a Flux object.
pub(crate) fn facts(kind: &ResourceKind, object: &DynamicObject, now: i64, into: &mut Vec<Group>) {
    if !is_flux(kind) {
        return;
    }
    let mut flux = Facts::new("Flux");
    flux.cell("State", status(object));
    flux.text("Message", said(object));
    flux.text("Revision", revision(object));
    let attempted = text(object, "/status/lastAttemptedRevision");
    if attempted != revision(object) {
        flux.text("Last attempted", attempted);
    }
    flux.time(
        "Updated",
        match updated(object) {
            CellValue::Time(at) => Some(at),
            _ => None,
        },
        now,
    );
    for (source, key) in sources(kind, object) {
        flux.link("Source", Link { group: SOURCE.to_string(), kind: source, key });
    }
    flux.text("Path", text(object, "/spec/path"));
    flux.text(
        "Chart",
        match chart_cell(object) {
            CellValue::Text(chart) => chart,
            _ => String::new(),
        },
    );
    if let Some(release) = object.data.pointer("/status/history/0") {
        let said = |key: &str| release[key].as_str().unwrap_or_default();
        flux.text("Helm release", [said("namespace"), said("name")].join("/").trim_matches('/'));
        let version = release["version"].as_i64().map(|version| format!("revision {version}")).unwrap_or_default();
        flux.text("Installed", [said("chartVersion"), said("status"), version.as_str()].join(" ").trim());
    }
    flux.text(
        "URL",
        match text(object, "/spec/url") {
            "" => text(object, "/spec/endpoint"),
            url => url,
        },
    );
    let reference: Vec<String> = ["branch", "tag", "semver", "commit", "digest"]
        .iter()
        .filter_map(|key| {
            let found = text(object, &format!("/spec/ref/{key}"));
            (!found.is_empty()).then(|| format!("{key} {found}"))
        })
        .collect();
    flux.text("Reference", reference.join(", "));
    flux.text("Image", text(object, "/spec/image"));
    flux.text("Latest image", text(object, "/status/latestImage"));
    flux.text("Interval", text(object, "/spec/interval"));
    flux.text("Target namespace", text(object, "/spec/targetNamespace"));
    let depends: Vec<&str> = items(&object.data, "/spec/dependsOn").filter_map(|d| d["name"].as_str()).collect();
    flux.text("Depends on", depends.join(", "));
    flux.text("Last handled request", text(object, "/status/lastHandledReconcileAt"));
    flux.done(into);

    if kind.is(KUSTOMIZE, "Kustomization") {
        let mut applied = Facts::new("Inventory");
        for entry in inventory(object) {
            applied.link(&entry.kind.clone(), Link { group: entry.group, kind: entry.kind, key: entry.key });
        }
        applied.done(into);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::facts::tests::{object, said as lines};
    use crate::relation::{ChildIndex, relations as all_relations};

    fn kind(group: &str, kind: &str) -> ResourceKind {
        let mut kind = ResourceKind::new(group, "v1", kind, &format!("{}s", kind.to_lowercase()), true);
        kind.custom = true;
        kind
    }

    fn label(cell: CellValue) -> (String, Level) {
        match cell {
            CellValue::Status { label, level } => (label, level),
            other => panic!("{other:?}"),
        }
    }

    fn kustomization() -> DynamicObject {
        object(json!({
            "metadata": {"name": "apps", "namespace": "flux-system"},
            "spec": {"interval": "10m", "path": "./apps", "prune": true,
                "sourceRef": {"kind": "GitRepository", "name": "fleet"}, "dependsOn": [{"name": "infra"}]},
            "status": {
                "lastAppliedRevision": "main@sha1:5a4b3c2d1e0f5a4b3c2d1e0f5a4b3c2d1e0f5a4b",
                "lastAttemptedRevision": "main@sha1:5a4b3c2d1e0f5a4b3c2d1e0f5a4b3c2d1e0f5a4b",
                "conditions": [{"type": "Ready", "status": "True", "reason": "ReconciliationSucceeded",
                    "message": "Applied revision: main@sha1:5a4b3c2d", "lastTransitionTime": "2026-12-20T08:00:00Z"}],
                "inventory": {"entries": [
                    {"id": "shop_web_apps_Deployment", "v": "v1"},
                    {"id": "shop_web__Service", "v": "v1"},
                    {"id": "_shop__Namespace", "v": "v1"},
                    {"id": "other_api_apps_Deployment", "v": "v1"},
                    {"id": "shop_site_gateway.networking.k8s.io_HTTPRoute", "v": "v1"},
                    {"id": "broken", "v": "v1"},
                ]},
            },
        }))
    }

    #[test]
    fn the_status_reads_suspend_and_the_conditions() {
        let with = |spec: Value, conditions: Value| {
            object(json!({"metadata": {"name": "x"}, "spec": spec, "status": {"conditions": conditions}}))
        };
        let ready = json!({"type": "Ready", "status": "True"});
        let failed = json!({"type": "Ready", "status": "False", "reason": "BuildFailed", "message": "kustomize build failed\nline 2"});
        let cases = [
            (with(json!({}), json!([ready])), "Ready", Level::Ok),
            (with(json!({}), json!([failed])), "Not ready", Level::Error),
            (with(json!({"suspend": true}), json!([failed])), "Suspended", Level::Inactive),
            (
                with(json!({}), json!([{"type": "Reconciling", "status": "True", "message": "fetching"}, ready])),
                "Reconciling",
                Level::Progress,
            ),
            (
                with(json!({}), json!([{"type": "Stalled", "status": "True", "message": "bad chart"}, failed])),
                "Stalled",
                Level::Error,
            ),
            (with(json!({}), json!([{"type": "Ready", "status": "Unknown"}])), "Unknown", Level::Unknown),
            (with(json!({}), json!([])), "Pending", Level::Progress),
        ];
        for (flux, word, level) in cases {
            assert_eq!(label(status(&flux)), (word.to_string(), level));
        }
        // What stands in the way speaks before Ready does.
        let stalled = with(json!({}), json!([{"type": "Stalled", "status": "True", "message": "bad chart"}, failed]));
        assert_eq!(said(&stalled), "bad chart");
        assert_eq!(said(&with(json!({}), json!([failed]))), "kustomize build failed");
        // An OCI Helm repository has nothing to report.
        assert_eq!(status(&object(json!({"metadata": {"name": "r"}, "spec": {"type": "oci"}}))), CellValue::Empty);
    }

    #[test]
    fn revisions_are_cut_at_the_digest() {
        assert_eq!(short_revision("main@sha1:5a4b3c2d1e0f5a4b3c2d1e0f"), "main@sha1:5a4b3c2d");
        assert_eq!(short_revision("sha256:0123456789abcdef"), "sha256:01234567");
        assert_eq!(short_revision("6.5.4"), "6.5.4");
        assert_eq!(short_revision("latest@sha256:abc"), "latest@sha256:abc");
    }

    #[test]
    fn an_inventory_names_what_was_applied() {
        let found = inventory(&kustomization());
        let seen: Vec<String> = found.iter().map(|e| format!("{}/{} {}", e.group, e.kind, e.key)).collect();
        assert_eq!(
            seen,
            [
                "apps/Deployment shop/web",
                "/Service shop/web",
                "/Namespace shop",
                "apps/Deployment other/api",
                "gateway.networking.k8s.io/HTTPRoute shop/site",
            ]
        );
        // The relation to Deployments names them with their namespaces, so
        // only those namespaces are looked in.
        let of = all_relations(&kind(KUSTOMIZE, "Kustomization"));
        let deployments = of.iter().find(|r| (r.group, r.kind) == ("apps", "Deployment")).unwrap();
        let named: Vec<String> =
            deployments.named(&kustomization(), true).unwrap().iter().map(ObjKey::to_string).collect();
        assert_eq!(named, ["shop/web", "other/api"]);
        assert_eq!(
            deployments.reach.namespaces(deployments, &kustomization()),
            Some(vec!["other".to_string(), "shop".to_string()])
        );
        // A kind the inventory does not hold is not asked for at all.
        let jobs = of.iter().find(|r| (r.group, r.kind) == ("batch", "Job")).unwrap();
        assert!(deployments.asks(&kustomization()) && !jobs.asks(&kustomization()));
        // A namespace is named by its name alone.
        let namespaces = of.iter().find(|r| r.kind == "Namespace").unwrap();
        assert_eq!(namespaces.named(&kustomization(), false).unwrap(), [ObjKey::new(None, "shop")]);

        // Found in the namespace the inventory says, not in the Kustomization's.
        let held = [
            Arc::new(object(json!({"metadata": {"name": "web", "namespace": "shop"}}))),
            Arc::new(object(json!({"metadata": {"name": "web", "namespace": "elsewhere"}}))),
            Arc::new(object(json!({"metadata": {"name": "api", "namespace": "other"}}))),
        ];
        let index = ChildIndex::build(deployments, true, true, held.iter());
        let children: Vec<String> =
            index.children(deployments, &kustomization()).iter().map(ObjKey::to_string).collect();
        assert_eq!(children, ["other/api", "shop/web"]);
        assert!(deployments.holds(&kustomization(), true, &held[0], true));
        assert!(!deployments.holds(&kustomization(), true, &held[1], true));
    }

    #[test]
    fn sources_find_what_reads_them_in_any_namespace() {
        let of = all_relations(&kind(SOURCE, "GitRepository"));
        assert_eq!(of.iter().map(|r| r.kind).collect::<Vec<_>>(), ["Kustomization", "HelmRelease"]);
        let repository = object(json!({"metadata": {"name": "fleet", "namespace": "flux-system"}}));
        let other = object(json!({"metadata": {"name": "apps", "namespace": "team"},
            "spec": {"sourceRef": {"kind": "GitRepository", "name": "fleet", "namespace": "flux-system"}}}));
        let bucket = object(json!({"metadata": {"name": "files", "namespace": "flux-system"},
            "spec": {"sourceRef": {"kind": "Bucket", "name": "fleet"}}}));
        let held = [Arc::new(kustomization()), Arc::new(other), Arc::new(bucket)];
        let index = ChildIndex::build(&of[0], true, true, held.iter());
        let children: Vec<String> = index.children(&of[0], &repository).iter().map(ObjKey::to_string).collect();
        assert_eq!(children, ["flux-system/apps", "team/apps"]);

        // A HelmRelease reads its chart, and through it a repository.
        let release = object(json!({"metadata": {"name": "redis", "namespace": "shop"},
            "spec": {"targetNamespace": "cache",
                "chart": {"spec": {"chart": "redis", "sourceRef": {"kind": "HelmRepository", "name": "bitnami", "namespace": "flux-system"}}}},
            "status": {"helmChart": "flux-system/shop-redis"}}));
        assert_eq!(
            release_sources(&release),
            ["HelmChart/flux-system/shop-redis", "HelmRepository/flux-system/bitnami"]
        );
        let found = sources(&kind(HELM, "HelmRelease"), &release);
        assert_eq!(found[0], ("HelmChart".to_string(), ObjKey::new(Some("flux-system"), "shop-redis")));
        assert_eq!(sources(&kind(KUSTOMIZE, "Kustomization"), &kustomization())[0].1.to_string(), "flux-system/fleet");
        // Only the chart leads on from a chart.
        assert_eq!(all_relations(&kind(SOURCE, "HelmChart")).len(), 1);

        // What a release installed carries its labels, where it installs.
        let of = all_relations(&kind(HELM, "HelmRelease"));
        let labelled = |namespace: &str, name: &str, release: &str| {
            Arc::new(object(json!({"metadata": {"name": name, "namespace": namespace, "labels": {
                "helm.toolkit.fluxcd.io/name": release, "helm.toolkit.fluxcd.io/namespace": "shop"}}})))
        };
        let held = [
            labelled("cache", "redis-master", "redis"),
            labelled("cache", "other", "kafka"),
            labelled("shop", "stray", "redis"),
        ];
        let index = ChildIndex::build(&of[0], true, true, held.iter());
        let children: Vec<String> = index.children(&of[0], &release).iter().map(ObjKey::to_string).collect();
        assert_eq!(children, ["cache/redis-master"]);
        assert!(of[0].holds(&release, true, &held[0], true) && !of[0].holds(&release, true, &held[2], true));
    }

    #[test]
    fn lists_and_panels_say_revision_source_and_message() {
        let view = crate::view::ListView::for_kind(&kind(KUSTOMIZE, "Kustomization"), &[]);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Namespace", "Status", "Source", "Path", "Revision", "Message", "Updated", "Age"]);
        let cells = view.cells(&kustomization());
        assert_eq!(cells[3].text(), "GitRepository/fleet");
        assert_eq!(cells[5].text(), "main@sha1:5a4b3c2d");
        assert_eq!(cells[6].text(), "Applied revision: main@sha1:5a4b3c2d");
        assert!(matches!(cells[7], CellValue::Time(_)));

        let now = crate::object::parse_time("2026-12-20T10:00:00Z").unwrap();
        let mut groups = Vec::new();
        facts(&kind(KUSTOMIZE, "Kustomization"), &kustomization(), now, &mut groups);
        let said = lines(&groups);
        assert_eq!(
            said[..4],
            [
                "# Flux",
                "State: Ready [Ok]",
                "Message: Applied revision: main@sha1:5a4b3c2d",
                "Revision: main@sha1:5a4b3c2d1e0f5a4b3c2d1e0f5a4b3c2d1e0f5a4b"
            ]
        );
        assert!(said.contains(&"Updated: 2026-12-20 08:00 UTC, 120m ago".to_string()));
        assert!(said.contains(&"Source: fleet -> GitRepository/flux-system/fleet".to_string()));
        assert!(said.contains(&"Depends on: infra".to_string()));
        assert!(said.contains(&"# Inventory".to_string()));
        assert!(said.contains(&"HTTPRoute: site -> HTTPRoute/shop/site".to_string()));
        assert!(said.contains(&"Namespace: shop -> Namespace/shop".to_string()));

        assert!(reconciles(&kind(SOURCE, "Bucket")) && reconciles(&kind(HELM, "HelmRelease")));
        assert!(!reconciles(&kind(NOTIFICATION, "Alert")) && suspends(&kind(NOTIFICATION, "Alert")));
        assert!(has_source(&kind(KUSTOMIZE, "Kustomization")) && !has_source(&kind(SOURCE, "GitRepository")));
        assert_eq!(reconcile_patch("t")["metadata"]["annotations"][REQUESTED_AT], "t");
        assert!(columns(&kind("example.test", "Kustomization")).is_none());
        let plurals: Vec<String> = SOURCES.iter().map(|kind| source_plural(kind)).collect();
        assert_eq!(plurals, ["gitrepositories", "ocirepositories", "helmrepositories", "helmcharts", "buckets"]);
    }
}
