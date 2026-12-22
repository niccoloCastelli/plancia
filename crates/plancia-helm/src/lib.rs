//! Helm for Plancia.
//!
//! Helm keeps each revision of a release as a Secret of type
//! `helm.sh/release.v1`: the release as JSON, gzipped, in base64. This
//! crate decodes those Secrets, so reading needs no `helm` binary: the
//! releases of a cluster, their history, the values a user supplied and
//! the ones the chart computes with, the rendered manifest and what it
//! holds, the notes, and the difference between two revisions.
//!
//! Changing a release (rollback, uninstall, upgrade) is left to the `helm`
//! CLI ([`cli`]), which knows hooks, waits and chart repositories; it is
//! offered when the binary is installed.
//!
//! What a release installed is compared with the cluster in [`live`]: how
//! each object of the manifest stands right now.
//!
//! It builds on `plancia-core` for the objects and has no GUI dependency.

pub mod cli;
pub mod live;

use std::io::Read;

use base64::Engine;
pub use plancia_core as core;
use plancia_core::object::parse_time;
use plancia_core::{DynamicObject, Level};
use serde_json::Value;

/// The type of the Secrets Helm keeps its releases in.
pub const SECRET_TYPE: &str = "helm.sh/release.v1";
/// The label selector that finds them.
pub const SELECTOR: &str = "owner=helm";

/// One revision of a release, as its Secret's labels tell it: enough to
/// list the history without decoding anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub name: String,
    pub namespace: String,
    pub revision: i64,
    /// `deployed`, `superseded`, `failed`, `pending-upgrade`...
    pub status: String,
}

/// A revision of a release, decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub name: String,
    pub namespace: String,
    pub revision: i64,
    pub status: String,
    pub chart: String,
    pub chart_version: String,
    pub app_version: String,
    /// When this revision was deployed, in Unix seconds.
    pub updated: Option<i64>,
    /// What Helm said it did: "Upgrade complete".
    pub description: String,
    pub notes: String,
    /// The values the user supplied.
    pub values: Value,
    /// The values the chart comes with.
    pub defaults: Value,
    /// Every object of the release, rendered, as YAML documents.
    pub manifest: String,
    /// What the chart runs around an install, an upgrade, a rollback or
    /// an uninstall, or when it is tested.
    pub hooks: Vec<Hook>,
}

/// A hook of a release: an object the chart has Helm create at a moment
/// of the release's life, outside the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook {
    pub name: String,
    pub kind: String,
    /// The moments it runs at: `pre-install`, `post-upgrade`, `test`...
    pub events: Vec<String>,
    /// Hooks of one moment run from the lowest weight to the highest.
    pub weight: i64,
    /// When Helm deletes the object again: `before-hook-creation`,
    /// `hook-succeeded`, `hook-failed`.
    pub delete_policies: Vec<String>,
    /// How its last run ended: `Succeeded`, `Failed`, `Running`, or
    /// nothing when it never ran.
    pub last_phase: String,
    pub manifest: String,
}

impl Hook {
    /// When it runs, in words: "pre-install, pre-upgrade".
    pub fn when(&self) -> String {
        self.events.join(", ")
    }
}

/// Whether a Secret holds a revision of a release.
pub fn is_release(secret: &DynamicObject) -> bool {
    secret.data.get("type").and_then(Value::as_str) == Some(SECRET_TYPE)
}

/// How a release status reads in the status vocabulary of every screen.
pub fn status_level(status: &str) -> Level {
    match status {
        "deployed" => Level::Ok,
        "failed" => Level::Error,
        "superseded" | "uninstalled" => Level::Inactive,
        status if status.starts_with("pending") || status == "uninstalling" => Level::Progress,
        _ => Level::Unknown,
    }
}

/// The revision a Secret holds, from its labels.
pub fn revision(secret: &DynamicObject) -> Option<Revision> {
    if !is_release(secret) {
        return None;
    }
    let labels = secret.metadata.labels.as_ref()?;
    Some(Revision {
        name: labels.get("name")?.clone(),
        namespace: secret.metadata.namespace.clone()?,
        revision: labels.get("version")?.parse().ok()?,
        status: labels.get("status").cloned().unwrap_or_default(),
    })
}

/// Decode the release a Secret holds. The error is a sentence.
pub fn decode(secret: &DynamicObject) -> Result<Release, String> {
    let stored = secret.data.pointer("/data/release").and_then(Value::as_str).ok_or("the Secret holds no release")?;
    let base64 = base64::engine::general_purpose::STANDARD;
    // The API server's base64 around Helm's own base64 around gzip.
    let outer = base64.decode(stored.trim()).map_err(|err| format!("the release is not valid base64: {err}"))?;
    let inner = base64.decode(outer.trim_ascii()).map_err(|err| format!("the release is not valid base64: {err}"))?;
    let json = if inner.starts_with(&[0x1f, 0x8b]) {
        let mut text = Vec::new();
        flate2::read::GzDecoder::new(inner.as_slice())
            .read_to_end(&mut text)
            .map_err(|err| format!("the release cannot be unpacked: {err}"))?;
        text
    } else {
        inner
    };
    let release: Value =
        serde_json::from_slice(&json).map_err(|err| format!("the release is not valid JSON: {err}"))?;
    Ok(release_of(&release))
}

/// A release from Helm's JSON of it: what a Secret holds, and what
/// `helm install --dry-run -o json` prints.
pub fn release_of(release: &Value) -> Release {
    let text = |pointer: &str| release.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_string();
    let words = |hook: &Value, field: &str| -> Vec<String> {
        let listed = hook.get(field).and_then(Value::as_array);
        listed.into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
    };
    let hooks = release.get("hooks").and_then(Value::as_array).into_iter().flatten().map(|hook| {
        let field = |name: &str| hook.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
        Hook {
            name: field("name"),
            kind: field("kind"),
            events: words(hook, "events"),
            weight: hook.get("weight").and_then(Value::as_i64).unwrap_or(0),
            delete_policies: words(hook, "delete_policies"),
            last_phase: hook.pointer("/last_run/phase").and_then(Value::as_str).unwrap_or_default().to_string(),
            manifest: field("manifest"),
        }
    });
    Release {
        name: text("/name"),
        namespace: text("/namespace"),
        revision: release.get("version").and_then(Value::as_i64).unwrap_or(0),
        status: text("/info/status"),
        chart: text("/chart/metadata/name"),
        chart_version: text("/chart/metadata/version"),
        app_version: text("/chart/metadata/appVersion"),
        updated: parse_time(&text("/info/last_deployed")),
        description: text("/info/description"),
        notes: text("/info/notes"),
        values: release
            .get("config")
            .cloned()
            .filter(|config| !config.is_null())
            .unwrap_or(Value::Object(Default::default())),
        defaults: release.pointer("/chart/values").cloned().unwrap_or(Value::Object(Default::default())),
        manifest: text("/manifest"),
        hooks: hooks.collect(),
    }
}

/// The values a chart computes with: its own, overridden by the user's.
/// Maps merge key by key; anything else is replaced; `null` removes.
pub fn merged(defaults: &Value, user: &Value) -> Value {
    match (defaults, user) {
        (Value::Object(base), Value::Object(over)) => {
            let mut result = base.clone();
            for (key, value) in over {
                if value.is_null() {
                    result.remove(key);
                } else {
                    let merged_value = merged(result.get(key).unwrap_or(&Value::Null), value);
                    result.insert(key.clone(), merged_value);
                }
            }
            Value::Object(result)
        }
        (_, over) => over.clone(),
    }
}

/// Values as YAML; nothing at all reads `{}`.
pub fn to_yaml(values: &Value) -> String {
    match values {
        Value::Object(map) if map.is_empty() => "{}\n".to_string(),
        other => serde_saphyr::to_string(other).unwrap_or_else(|err| format!("# could not be rendered: {err}\n")),
    }
}

/// An object of a release's manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestObject {
    /// The API group (empty for the core group) and the kind.
    pub group: String,
    pub kind: String,
    /// As the manifest says; an object without one goes to the release's.
    pub namespace: Option<String>,
    pub name: String,
}

/// The objects a manifest holds, in its order. Documents that are not an
/// object with a kind and a name (comments, empty ones) are skipped.
pub fn manifest_objects(manifest: &str) -> Vec<ManifestObject> {
    let mut objects = Vec::new();
    let mut document = String::new();
    let mut flush = |document: &mut String| {
        if let Ok(value) = serde_saphyr::from_str::<Value>(document) {
            let text = |pointer: &str| value.pointer(pointer).and_then(Value::as_str).map(str::to_string);
            if let (Some(kind), Some(name)) = (text("/kind"), text("/metadata/name")) {
                let api_version = text("/apiVersion").unwrap_or_default();
                let group = api_version.rsplit_once('/').map_or("", |(group, _)| group).to_string();
                objects.push(ManifestObject { group, kind, namespace: text("/metadata/namespace"), name });
            }
        }
        document.clear();
    };
    for line in manifest.lines() {
        if line == "---" || line.starts_with("--- ") {
            flush(&mut document);
        } else {
            document.push_str(line);
            document.push('\n');
        }
    }
    flush(&mut document);
    objects
}

/// A line of the difference between two texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
    /// Lines that are the same on both sides and were left out: how many.
    Skipped(usize),
}

/// The difference between two texts, line by line, keeping `context`
/// unchanged lines around each change. Empty when the texts are the same.
pub fn diff(old: &str, new: &str, context: usize) -> Vec<DiffLine> {
    let changes = similar::TextDiff::from_lines(old, new);
    let mut lines = Vec::new();
    let mut last_end = 0;
    for group in changes.grouped_ops(context) {
        let start = group.first().map_or(0, |op| op.old_range().start);
        if start > last_end {
            lines.push(DiffLine::Skipped(start - last_end));
        }
        for op in &group {
            for change in changes.iter_changes(op) {
                let text = change.value().trim_end_matches('\n').to_string();
                lines.push(match change.tag() {
                    similar::ChangeTag::Equal => DiffLine::Same(text),
                    similar::ChangeTag::Delete => DiffLine::Removed(text),
                    similar::ChangeTag::Insert => DiffLine::Added(text),
                });
            }
        }
        last_end = group.last().map_or(last_end, |op| op.old_range().end);
    }
    let total = old.lines().count();
    if !lines.is_empty() && total > last_end {
        lines.push(DiffLine::Skipped(total - last_end));
    }
    lines
}

/// Pack a release the way Helm stores it, for tests and for the fake
/// cluster: the value of `data.release` of its Secret.
pub fn encode(release: &Value) -> String {
    use std::io::Write;
    let base64 = base64::engine::general_purpose::STANDARD;
    let mut packer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packer.write_all(release.to_string().as_bytes()).expect("writing to memory");
    let packed = packer.finish().expect("writing to memory");
    base64.encode(base64.encode(packed))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn secret(name: &str, revision: i64, status: &str, release: &Value) -> DynamicObject {
        serde_json::from_value(json!({
            "apiVersion": "v1", "kind": "Secret", "type": SECRET_TYPE,
            "metadata": {"name": format!("sh.helm.release.v1.{name}.v{revision}"), "namespace": "shop",
                "labels": {"owner": "helm", "name": name, "status": status, "version": revision.to_string()}},
            "data": {"release": encode(release)},
        }))
        .unwrap()
    }

    fn release() -> Value {
        json!({
            "name": "web", "namespace": "shop", "version": 3,
            "info": {"status": "deployed", "description": "Upgrade complete", "notes": "Visit http://web",
                "first_deployed": "2026-11-01T10:00:00.5+01:00", "last_deployed": "2026-12-01T10:00:00.123456789+01:00"},
            "chart": {"metadata": {"name": "nginx", "version": "15.1.0", "appVersion": "1.27.0"},
                "values": {"replicaCount": 1, "image": {"tag": "1.27", "pullPolicy": "IfNotPresent"}, "ingress": {"enabled": false}}},
            "config": {"replicaCount": 3, "image": {"tag": "1.28"}, "ingress": null},
            "manifest": "---\n# Source: nginx/templates/svc.yaml\napiVersion: v1\nkind: Service\nmetadata:\n  name: web\n---\napiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n  namespace: other\nspec:\n  replicas: 3\n---\n# only a comment\n",
        })
    }

    #[test]
    fn a_release_is_decoded_from_its_secret() {
        let secret = secret("web", 3, "deployed", &release());
        assert!(is_release(&secret));
        let listed = revision(&secret).unwrap();
        assert_eq!(
            (listed.name.as_str(), listed.namespace.as_str(), listed.revision, listed.status.as_str()),
            ("web", "shop", 3, "deployed")
        );
        let decoded = decode(&secret).unwrap();
        assert_eq!(
            (decoded.chart.as_str(), decoded.chart_version.as_str(), decoded.app_version.as_str()),
            ("nginx", "15.1.0", "1.27.0")
        );
        assert_eq!(
            (decoded.revision, decoded.status.as_str(), decoded.notes.as_str()),
            (3, "deployed", "Visit http://web")
        );
        assert_eq!(decoded.updated, parse_time("2026-12-01T09:00:00Z"));
        assert_eq!(decoded.values["replicaCount"], 3);
        // A Secret of another type is not a release, and a broken one says why.
        let mut other = secret.clone();
        other.data["type"] = json!("Opaque");
        assert!(!is_release(&other) && revision(&other).is_none());
        let mut broken = secret;
        broken.data["data"]["release"] = json!("bm90IGEgcmVsZWFzZQ==");
        assert!(decode(&broken).unwrap_err().contains("not valid"));
        assert_eq!(status_level("deployed"), Level::Ok);
        assert_eq!(status_level("pending-upgrade"), Level::Progress);
        assert_eq!(status_level("failed"), Level::Error);
        assert_eq!(status_level("superseded"), Level::Inactive);
    }

    #[test]
    fn values_merge_and_the_manifest_lists_its_objects() {
        let decoded = decode(&secret("web", 3, "deployed", &release())).unwrap();
        let computed = merged(&decoded.defaults, &decoded.values);
        assert_eq!(computed, json!({"replicaCount": 3, "image": {"tag": "1.28", "pullPolicy": "IfNotPresent"}}));
        assert!(to_yaml(&decoded.values).contains("replicaCount: 3"));
        assert_eq!(to_yaml(&json!({})), "{}\n");
        let objects = manifest_objects(&decoded.manifest);
        assert_eq!(
            objects,
            [
                ManifestObject { group: String::new(), kind: "Service".into(), namespace: None, name: "web".into() },
                ManifestObject {
                    group: "apps".into(),
                    kind: "Deployment".into(),
                    namespace: Some("other".into()),
                    name: "web".into()
                },
            ]
        );
    }

    #[test]
    fn two_texts_are_compared_line_by_line() {
        let old = "a: 1\nb: 2\nc: 3\nd: 4\ne: 5\nf: 6\n";
        let new = "a: 1\nb: 2\nc: 3\nd: 40\ne: 5\nf: 6\ng: 7\n";
        assert_eq!(
            diff(old, new, 1),
            [
                DiffLine::Skipped(2),
                DiffLine::Same("c: 3".into()),
                DiffLine::Removed("d: 4".into()),
                DiffLine::Added("d: 40".into()),
                DiffLine::Same("e: 5".into()),
                DiffLine::Same("f: 6".into()),
                DiffLine::Added("g: 7".into()),
            ]
        );
        assert!(diff(old, old, 3).is_empty());
    }
}
