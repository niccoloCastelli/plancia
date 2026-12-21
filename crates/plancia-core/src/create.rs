//! Creating resources from YAML: the starter templates, the user's own
//! templates, the documents of a text, and sending each to the cluster.
//!
//! A text may hold several documents (`---`), a `List`, or JSON. Each
//! document is sent on its own with a server-side apply under Plancia's
//! field manager, so one that exists is brought to what the text says and
//! one that does not is created; a document with `generateName` and no
//! name is created. The kind is looked up in what the cluster serves, so
//! custom kinds go the same way as built-in ones, also a kind whose
//! definition is an earlier document of the same text.
//!
//! As every change, an apply asks the session's [`Gate`](crate::Gate)
//! first; the server's dry run stores nothing and is not asked about.

use std::path::{Path, PathBuf};

use kube::api::{Api, DynamicObject, Patch, PatchParams, PostParams};
use kube::discovery::ApiResource;
use serde_json::Value;

use crate::discovery::{ApiCatalog, ResourceKind};
use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, bounded, classify};

/// The name Plancia writes under, in `managedFields`.
const FIELD_MANAGER: &str = "plancia";

/// Where a template has the namespace the cluster page is on.
pub const NAMESPACE: &str = "{{namespace}}";

/// The namespace templates and documents without one go to when the view
/// is not on exactly one namespace.
pub const DEFAULT_NAMESPACE: &str = "default";

/// A text to start a resource from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// What the list of templates calls it.
    pub name: String,
    /// The kind it makes, for its icon; empty when it is not one kind.
    pub kind: String,
    /// The YAML, with [`NAMESPACE`] where the namespace goes.
    pub text: String,
    /// The file of a template the user saved; `None` for a built-in one.
    pub path: Option<PathBuf>,
}

impl Template {
    /// The text with the namespace filled in.
    pub fn render(&self, namespace: &str) -> String {
        self.text.replace(NAMESPACE, namespace)
    }

    pub fn is_built_in(&self) -> bool {
        self.path.is_none()
    }
}

/// The starter templates, in the order the list shows them.
pub fn built_in() -> Vec<Template> {
    BUILT_IN
        .iter()
        .map(|(name, text)| Template {
            name: (*name).to_string(),
            kind: (*name).to_string(),
            text: (*text).to_string(),
            path: None,
        })
        .collect()
}

const BUILT_IN: &[(&str, &str)] = &[
    (
        "Deployment",
        "apiVersion: apps/v1
kind: Deployment
metadata:
  name: my-app
  namespace: {{namespace}}
  labels:
    app: my-app
spec:
  replicas: 1
  selector:
    matchLabels:
      app: my-app
  template:
    metadata:
      labels:
        app: my-app
    spec:
      containers:
        - name: my-app
          image: nginx:1.27
          ports:
            - name: http
              containerPort: 80
          resources:
            requests:
              cpu: 50m
              memory: 64Mi
            limits:
              memory: 128Mi
",
    ),
    (
        "StatefulSet",
        "apiVersion: apps/v1
kind: StatefulSet
metadata:
  name: my-app
  namespace: {{namespace}}
spec:
  serviceName: my-app
  replicas: 1
  selector:
    matchLabels:
      app: my-app
  template:
    metadata:
      labels:
        app: my-app
    spec:
      containers:
        - name: my-app
          image: nginx:1.27
          ports:
            - name: http
              containerPort: 80
          volumeMounts:
            - name: data
              mountPath: /data
  volumeClaimTemplates:
    - metadata:
        name: data
      spec:
        accessModes:
          - ReadWriteOnce
        resources:
          requests:
            storage: 1Gi
",
    ),
    (
        "DaemonSet",
        "apiVersion: apps/v1
kind: DaemonSet
metadata:
  name: my-agent
  namespace: {{namespace}}
spec:
  selector:
    matchLabels:
      app: my-agent
  template:
    metadata:
      labels:
        app: my-agent
    spec:
      containers:
        - name: my-agent
          image: busybox:1.36
          command: [\"sh\", \"-c\", \"sleep infinity\"]
          resources:
            requests:
              cpu: 10m
              memory: 16Mi
",
    ),
    (
        "Job",
        "apiVersion: batch/v1
kind: Job
metadata:
  name: my-job
  namespace: {{namespace}}
spec:
  backoffLimit: 2
  ttlSecondsAfterFinished: 3600
  template:
    spec:
      restartPolicy: Never
      containers:
        - name: my-job
          image: busybox:1.36
          command: [\"sh\", \"-c\", \"echo done\"]
",
    ),
    (
        "CronJob",
        "apiVersion: batch/v1
kind: CronJob
metadata:
  name: my-cron-job
  namespace: {{namespace}}
spec:
  schedule: \"0 3 * * *\"
  concurrencyPolicy: Forbid
  jobTemplate:
    spec:
      backoffLimit: 2
      template:
        spec:
          restartPolicy: Never
          containers:
            - name: my-cron-job
              image: busybox:1.36
              command: [\"sh\", \"-c\", \"date\"]
",
    ),
    (
        "Service",
        "apiVersion: v1
kind: Service
metadata:
  name: my-app
  namespace: {{namespace}}
spec:
  type: ClusterIP
  selector:
    app: my-app
  ports:
    - name: http
      port: 80
      targetPort: http
",
    ),
    (
        "Ingress",
        "apiVersion: networking.k8s.io/v1
kind: Ingress
metadata:
  name: my-app
  namespace: {{namespace}}
spec:
  ingressClassName: nginx
  rules:
    - host: my-app.example.com
      http:
        paths:
          - path: /
            pathType: Prefix
            backend:
              service:
                name: my-app
                port:
                  name: http
",
    ),
    (
        "ConfigMap",
        "apiVersion: v1
kind: ConfigMap
metadata:
  name: my-config
  namespace: {{namespace}}
data:
  key: value
  app.properties: |
    mode=fast
",
    ),
    (
        "Secret",
        "apiVersion: v1
kind: Secret
metadata:
  name: my-secret
  namespace: {{namespace}}
type: Opaque
# Written as plain text here; the cluster keeps it in base64.
stringData:
  username: admin
  password: change-me
",
    ),
    (
        "PersistentVolumeClaim",
        "apiVersion: v1
kind: PersistentVolumeClaim
metadata:
  name: my-data
  namespace: {{namespace}}
spec:
  accessModes:
    - ReadWriteOnce
  resources:
    requests:
      storage: 1Gi
",
    ),
    (
        "Namespace",
        "apiVersion: v1
kind: Namespace
metadata:
  name: my-namespace
",
    ),
    (
        "ServiceAccount",
        "apiVersion: v1
kind: ServiceAccount
metadata:
  name: my-account
  namespace: {{namespace}}
",
    ),
    (
        "HorizontalPodAutoscaler",
        "apiVersion: autoscaling/v2
kind: HorizontalPodAutoscaler
metadata:
  name: my-app
  namespace: {{namespace}}
spec:
  scaleTargetRef:
    apiVersion: apps/v1
    kind: Deployment
    name: my-app
  minReplicas: 1
  maxReplicas: 5
  metrics:
    - type: Resource
      resource:
        name: cpu
        target:
          type: Utilization
          averageUtilization: 70
",
    ),
];

/// The folder of the user's templates for this process: beside the settings.
pub fn default_root() -> Option<PathBuf> {
    Some(crate::settings::default_path()?.parent()?.join("templates"))
}

/// A name as a file name: letters, digits, `_` and `.` stay.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches(['-', '.']).to_string();
    if slug.is_empty() { "template".to_string() } else { slug }
}

/// The first line of a saved template says its name as the user typed it.
const NAME_LINE: &str = "# template: ";

/// The templates the user saved under `root`, by name. A file that cannot
/// be read is left out.
pub fn saved(root: &Path) -> Vec<Template> {
    let Ok(files) = std::fs::read_dir(root) else { return Vec::new() };
    let mut templates: Vec<Template> = files
        .flatten()
        .map(|file| file.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "yaml" || ext == "yml"))
        .filter_map(|path| {
            let whole = std::fs::read_to_string(&path).ok()?;
            let (name, text) = match whole.strip_prefix(NAME_LINE).and_then(|rest| rest.split_once('\n')) {
                Some((name, text)) => (name.trim().to_string(), text.to_string()),
                None => (path.file_stem()?.to_string_lossy().into_owned(), whole),
            };
            // The placeholder is not YAML until it is filled in.
            let kind = documents(&text.replace(NAMESPACE, DEFAULT_NAMESPACE))
                .first()
                .and_then(|document| document.manifest.as_ref().ok())
                .map(|manifest| manifest.kind.clone())
                .unwrap_or_default();
            Some(Template { name, kind, text, path: Some(path) })
        })
        .collect();
    templates.sort_by_key(|template| template.name.to_lowercase());
    templates
}

/// Keep `text` as a template named `name` under `root`. Fails when the
/// name is empty or taken: a template is never overwritten in passing.
pub fn save(root: &Path, name: &str, text: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a template needs a name".to_string());
    }
    let taken = |other: &str| other.eq_ignore_ascii_case(name);
    if BUILT_IN.iter().any(|(built_in, _)| taken(built_in)) {
        return Err(format!("{name} is the name of a built-in template"));
    }
    let path = root.join(format!("{}.yaml", slug(name)));
    if path.exists() || saved(root).iter().any(|template| taken(&template.name)) {
        return Err(format!("there is already a template named {name}"));
    }
    std::fs::create_dir_all(root).map_err(|err| format!("cannot make {}: {err}", root.display()))?;
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    std::fs::write(&path, format!("{NAME_LINE}{name}\n{text}"))
        .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
    Ok(path)
}

/// Remove a saved template's file.
pub fn remove(path: &Path) -> Result<(), String> {
    std::fs::remove_file(path).map_err(|err| format!("cannot remove {}: {err}", path.display()))
}

/// One object of a text, as it will be sent.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub api_version: String,
    pub kind: String,
    /// The name, or what stands for it when the server makes one up
    /// (`generateName`).
    pub name: String,
    /// The namespace the text gives it, if it gives one.
    pub namespace: Option<String>,
    /// The server gives it a name: it can only be created.
    generated: bool,
    object: Value,
}

impl Manifest {
    /// "Deployment shop/web", for a line of results.
    pub fn title(&self) -> String {
        match &self.namespace {
            Some(namespace) => format!("{} {namespace}/{}", self.kind, self.name),
            None => format!("{} {}", self.kind, self.name),
        }
    }

    /// The API group, empty for the core group.
    pub fn group(&self) -> &str {
        self.api_version.rsplit_once('/').map_or("", |(group, _)| group)
    }

    fn version(&self) -> &str {
        self.api_version.rsplit_once('/').map_or(self.api_version.as_str(), |(_, version)| version)
    }
}

/// One document of a text: where it starts and what it holds, or why it
/// cannot be sent.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// The line of the text it starts at, from 1.
    pub line: usize,
    pub manifest: Result<Manifest, String>,
}

/// The documents of `text`, in order: the YAML documents between `---`
/// lines, the items of a `List`, the objects of a JSON array. Documents
/// that hold nothing (only comments) are left out.
pub fn documents(text: &str) -> Vec<Document> {
    let mut found = Vec::new();
    // JSON is read as JSON: its tabs are not YAML's.
    if text.trim_start().starts_with(['{', '['])
        && let Ok(value) = serde_json::from_str::<Value>(text)
    {
        let lead = text.len() - text.trim_start().len();
        let line = text[..lead].matches('\n').count() + 1;
        unfold(value, line, &mut found);
        return found;
    }
    let mut start = 0;
    let mut chunk = String::new();
    let flush = |chunk: &mut String, start: usize, found: &mut Vec<Document>| {
        let holds = chunk.lines().any(|line| {
            let line = line.trim();
            !line.is_empty() && !line.starts_with('#')
        });
        if holds {
            // The line of the first thing in it, not of a comment above.
            let skipped =
                chunk.lines().take_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#')).count();
            match serde_saphyr::from_str::<Value>(chunk) {
                Ok(value) => unfold(value, start + skipped + 1, found),
                Err(err) => {
                    // Where the parser stopped, when it says.
                    let at = err.location().map_or(skipped, |place| (place.line() as usize).saturating_sub(1));
                    let said = err.to_string();
                    let said = said.lines().next().unwrap_or_default();
                    found.push(Document {
                        line: start + at + 1,
                        manifest: Err(format!(
                            "the YAML is not valid: {}",
                            said.strip_prefix("error: ").unwrap_or(said)
                        )),
                    });
                }
            }
        }
        chunk.clear();
    };
    for (index, line) in text.lines().enumerate() {
        let marker = line == "---" || line.starts_with("--- ") || line.starts_with("---\t");
        if marker {
            flush(&mut chunk, start, &mut found);
            start = index + 1;
            // `--- # comment` and `--- {a: 1}`: what follows the marker
            // belongs to the document.
            let rest = line[3..].trim_start();
            if !rest.is_empty() && !rest.starts_with('#') {
                chunk.push_str(rest);
                chunk.push('\n');
                start = index;
            }
        } else if line == "..." {
            flush(&mut chunk, start, &mut found);
            start = index + 1;
        } else {
            chunk.push_str(line);
            chunk.push('\n');
        }
    }
    flush(&mut chunk, start, &mut found);
    found
}

/// One parsed value as documents: itself, the items of a `List`, or the
/// entries of an array.
fn unfold(value: Value, line: usize, found: &mut Vec<Document>) {
    match value {
        Value::Array(items) => items.into_iter().for_each(|item| unfold(item, line, found)),
        Value::Object(mut map)
            if map.get("kind").and_then(Value::as_str).is_some_and(|kind| kind.ends_with("List"))
                && map.get("items").is_some_and(Value::is_array) =>
        {
            if let Some(Value::Array(items)) = map.remove("items") {
                items.into_iter().for_each(|item| unfold(item, line, found));
            }
        }
        Value::Null => {}
        value => found.push(Document { line, manifest: manifest(value) }),
    }
}

/// What the server fills in: a text copied from a cluster carries it, and
/// sent back it would be refused or mean something else.
const SERVER_FIELDS: [&str; 6] =
    ["managedFields", "resourceVersion", "uid", "creationTimestamp", "selfLink", "generation"];

fn manifest(mut object: Value) -> Result<Manifest, String> {
    let text = |object: &Value, pointer: &str| {
        object.pointer(pointer).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_string)
    };
    if !object.is_object() {
        return Err("this is not an object: it needs apiVersion, kind and metadata".to_string());
    }
    let api_version = text(&object, "/apiVersion").ok_or("it has no apiVersion")?;
    let kind = text(&object, "/kind").ok_or("it has no kind")?;
    let named = text(&object, "/metadata/name");
    let generate = text(&object, "/metadata/generateName");
    let name = match (&named, &generate) {
        (Some(name), _) => name.clone(),
        (None, Some(prefix)) => format!("{prefix}\u{2026}"),
        (None, None) => return Err(format!("this {kind} has no metadata.name")),
    };
    if let Some(Value::Object(metadata)) = object.get_mut("metadata") {
        for field in SERVER_FIELDS {
            metadata.remove(field);
        }
    }
    let namespace = text(&object, "/metadata/namespace");
    Ok(Manifest { api_version, kind, name, namespace, generated: named.is_none(), object })
}

/// What sending a document did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Created,
    /// It existed and is now as the text says.
    Updated,
    /// It existed and already was as the text says.
    Unchanged,
    /// A dry run: the server would take it. Whether it exists already.
    Accepted {
        exists: bool,
    },
}

impl Change {
    /// The word for a line of results.
    pub fn word(&self) -> &'static str {
        match self {
            Change::Created => "created",
            Change::Updated => "updated",
            Change::Unchanged => "unchanged",
            Change::Accepted { exists: false } => "would be created",
            Change::Accepted { exists: true } => "would be updated",
        }
    }
}

/// A document the server took: what it is, where it went and what that did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub kind: ResourceKind,
    pub key: ObjKey,
    pub change: Change,
}

/// The kind of a manifest among what the cluster serves, at the version
/// the manifest asks for.
pub fn resolve(catalog: &ApiCatalog, manifest: &Manifest) -> Option<ResourceKind> {
    let mut kind = catalog.find(manifest.group(), &manifest.kind)?.clone();
    kind.version = manifest.version().to_string();
    Some(kind)
}

impl ClusterSession {
    /// Send one document to the cluster: apply it, or with `dry_run` have
    /// the server check it and store nothing. A namespaced object without
    /// a namespace goes to `namespace`. `catalog` is what the cluster is
    /// known to serve; a kind that is not in it is looked for once more,
    /// since a definition applied a moment ago adds one.
    pub async fn apply_manifest(
        &self,
        catalog: &ApiCatalog,
        manifest: &Manifest,
        namespace: &str,
        dry_run: bool,
    ) -> Result<Applied, SessionError> {
        let action = format!("{} {}", if dry_run { "validate" } else { "apply" }, manifest.title());
        if !dry_run {
            self.gate.allow(&action)?;
        }
        let kind = match resolve(catalog, manifest) {
            Some(kind) => kind,
            None => resolve(&self.discover().await?, manifest).ok_or_else(|| SessionError::Other {
                action: action.clone(),
                message: format!("this cluster serves no kind {} in {}", manifest.kind, manifest.api_version),
            })?,
        };
        let mut object = manifest.object.clone();
        let namespace = match (&manifest.namespace, kind.namespaced) {
            (_, false) => None,
            (Some(given), true) => Some(given.clone()),
            (None, true) => Some(namespace.to_string()),
        };
        match &namespace {
            Some(namespace) => object["metadata"]["namespace"] = Value::String(namespace.clone()),
            None => {
                if let Some(Value::Object(metadata)) = object.get_mut("metadata") {
                    metadata.remove("namespace");
                }
            }
        }
        let resource: ApiResource = kind.api_resource();
        let api: Api<DynamicObject> = match &namespace {
            Some(namespace) => Api::namespaced_with(self.client.clone(), namespace, &resource),
            None => Api::all_with(self.client.clone(), &resource),
        };
        let limit = self.options.request_timeout;
        let fail = |err: kube::Error| classify(err, &self.server, &action);
        let done = |object: &DynamicObject, change: Change| Applied {
            kind: kind.clone(),
            key: ObjKey { namespace: namespace.clone(), name: object.metadata.name.clone().unwrap_or_default() },
            change,
        };
        if manifest.generated {
            let body: DynamicObject = serde_json::from_value(object)
                .map_err(|err| SessionError::Other { action: action.clone(), message: err.to_string() })?;
            let params = PostParams { dry_run, field_manager: Some(FIELD_MANAGER.to_string()) };
            let created = bounded(&self.server, limit, api.create(&params, &body)).await?.map_err(fail)?;
            let change = if dry_run { Change::Accepted { exists: false } } else { Change::Created };
            return Ok(done(&created, change));
        }
        // What is there now says whether this creates or changes.
        let before = match bounded(&self.server, limit, api.get_metadata_opt(&manifest.name)).await? {
            Ok(before) => before.and_then(|object| object.metadata.resource_version),
            // Not allowed to read it: the apply itself will say what it may.
            Err(kube::Error::Api(status)) if status.code == 403 => None,
            Err(err) => return Err(fail(err)),
        };
        let mut params = PatchParams::apply(FIELD_MANAGER);
        params.dry_run = dry_run;
        let applied = bounded(&self.server, limit, api.patch(&manifest.name, &params, &Patch::Apply(&object)))
            .await?
            .map_err(fail)?;
        let change = match (dry_run, &before) {
            (true, before) => Change::Accepted { exists: before.is_some() },
            (false, None) => Change::Created,
            (false, before) if *before == applied.metadata.resource_version => Change::Unchanged,
            (false, _) => Change::Updated,
        };
        Ok(done(&applied, change))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_built_in_template_is_one_valid_document_in_the_namespace() {
        let templates = built_in();
        let kinds: Vec<&str> = templates.iter().map(|template| template.name.as_str()).collect();
        for wanted in [
            "Deployment",
            "StatefulSet",
            "DaemonSet",
            "Job",
            "CronJob",
            "Service",
            "Ingress",
            "ConfigMap",
            "Secret",
            "PersistentVolumeClaim",
            "Namespace",
            "ServiceAccount",
            "HorizontalPodAutoscaler",
        ] {
            assert!(kinds.contains(&wanted), "{wanted}");
        }
        for template in &templates {
            let text = template.render("shop");
            assert!(!text.contains("{{"), "{text}");
            let found = documents(&text);
            assert_eq!(found.len(), 1, "{}", template.name);
            let manifest = found[0].manifest.as_ref().unwrap_or_else(|err| panic!("{}: {err}", template.name));
            assert_eq!(manifest.kind, template.name);
            assert_eq!(found[0].line, 1);
            // Everything but a Namespace is put in the namespace.
            let expected = (template.name != "Namespace").then(|| "shop".to_string());
            assert_eq!(manifest.namespace, expected, "{}", template.name);
            assert!(template.is_built_in());
        }
    }

    #[test]
    fn a_text_is_split_into_its_documents_with_their_lines() {
        let text = "# two things\n---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: a\ndata:\n  text: |\n    ---not a marker\n---\n# only a comment\n---\n\napiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n  namespace: shop\n--- # trailing\nkind: Service\nmetadata: {name: web}\n---\nnot: [valid\n";
        let found = documents(text);
        assert_eq!(found.len(), 4, "{found:#?}");
        let first = found[0].manifest.as_ref().unwrap();
        assert_eq!((found[0].line, first.title().as_str(), first.group()), (3, "ConfigMap a", ""));
        assert_eq!(first.object["data"]["text"], "---not a marker\n");
        let second = found[1].manifest.as_ref().unwrap();
        assert_eq!((found[1].line, second.title().as_str()), (14, "Deployment shop/web"));
        assert_eq!((second.group(), second.version()), ("apps", "v1"));
        // What cannot be sent says why, and does not hide the others.
        assert_eq!(found[2].manifest.as_ref().unwrap_err(), "it has no apiVersion");
        assert_eq!(found[2].line, 20);
        assert!(found[3].manifest.as_ref().unwrap_err().starts_with("the YAML is not valid"), "{:?}", found[3]);
        assert!((23..=24).contains(&found[3].line), "{:?}", found[3]);
        // Nothing but comments is no document.
        assert!(documents("# nothing\n---\n\n").is_empty());
        assert!(documents("").is_empty());
    }

    #[test]
    fn lists_json_and_generated_names_are_documents_too() {
        let list = "apiVersion: v1\nkind: List\nitems:\n  - apiVersion: v1\n    kind: ConfigMap\n    metadata: {name: a}\n  - apiVersion: v1\n    kind: Secret\n    metadata: {name: b}\n";
        let titles = |text: &str| -> Vec<String> {
            documents(text).iter().map(|document| document.manifest.as_ref().unwrap().title()).collect()
        };
        assert_eq!(titles(list), ["ConfigMap a", "Secret b"]);
        // JSON, with the tabs YAML would refuse; an array is several.
        let object = "{\n\t\"apiVersion\": \"v1\",\n\t\"kind\": \"ConfigMap\",\n\t\"metadata\": {\"name\": \"j\"}\n}\n";
        assert_eq!(titles(object), ["ConfigMap j"]);
        assert_eq!(titles(&format!("[{object}, {object}]")), ["ConfigMap j", "ConfigMap j"]);
        // The server makes up the name: it shows as its prefix.
        let job = "apiVersion: batch/v1\nkind: Job\nmetadata:\n  generateName: run-\n";
        let found = documents(job);
        let manifest = found[0].manifest.as_ref().unwrap();
        assert!(manifest.generated && manifest.title() == "Job run-\u{2026}");
        assert_eq!(
            documents("kind: Job\napiVersion: batch/v1\n")[0].manifest.as_ref().unwrap_err(),
            "this Job has no metadata.name"
        );
        assert!(documents("- a\n- b\n").iter().all(|document| document.manifest.is_err()));
    }

    #[test]
    fn what_the_server_fills_in_is_left_out() {
        let copied = json!({"apiVersion": "v1", "kind": "ConfigMap", "metadata": {
            "name": "a", "namespace": "shop", "uid": "u-1", "resourceVersion": "42", "generation": 3,
            "creationTimestamp": "2026-12-01T08:00:00Z", "managedFields": [{"manager": "kubectl"}],
            "labels": {"app": "a"}}, "data": {"k": "v"}});
        let found = documents(&copied.to_string());
        let manifest = found[0].manifest.as_ref().unwrap();
        assert_eq!(manifest.object["metadata"], json!({"name": "a", "namespace": "shop", "labels": {"app": "a"}}));
        assert_eq!(manifest.object["data"]["k"], "v");
    }

    #[test]
    fn a_manifest_finds_its_kind_at_its_own_version() {
        let catalog = ApiCatalog::from_kinds(vec![
            ResourceKind::new("apps", "v1", "Deployment", "deployments", true),
            ResourceKind::new("example.test", "v1", "Widget", "widgets", true),
            ResourceKind::new("", "v1", "Namespace", "namespaces", false),
        ]);
        let of = |text: &str| documents(text)[0].manifest.clone().unwrap();
        let widget = of("apiVersion: example.test/v1beta2\nkind: Widget\nmetadata: {name: w}\n");
        let kind = resolve(&catalog, &widget).unwrap();
        assert_eq!((kind.plural.as_str(), kind.version.as_str(), kind.custom), ("widgets", "v1beta2", true));
        assert_eq!(
            resolve(&catalog, &of("apiVersion: v1\nkind: Namespace\nmetadata: {name: team}\n")).unwrap().plural,
            "namespaces"
        );
        // The same kind name in another group is another kind.
        assert!(resolve(&catalog, &of("apiVersion: other.test/v1\nkind: Widget\nmetadata: {name: w}\n")).is_none());
    }

    #[test]
    fn templates_are_saved_listed_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("templates");
        assert!(saved(&root).is_empty(), "no folder yet");
        let text = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: flags\n  namespace: {{namespace}}\n";
        let path = save(&root, "Feature flags", text).unwrap();
        assert_eq!(path.file_name().unwrap(), "feature-flags.yaml");
        save(&root, "a worker", "apiVersion: apps/v1\nkind: Deployment\nmetadata: {name: w}\n").unwrap();
        let listed = saved(&root);
        let names: Vec<&str> = listed.iter().map(|template| template.name.as_str()).collect();
        assert_eq!(names, ["a worker", "Feature flags"]);
        let flags = &listed[1];
        assert_eq!((flags.kind.as_str(), flags.text.as_str(), flags.is_built_in()), ("ConfigMap", text, false));
        assert!(flags.render("shop").contains("namespace: shop"));
        // A name is not taken twice, nor from a built-in one, nor empty.
        assert!(save(&root, "feature flags", text).unwrap_err().contains("already a template"));
        assert!(save(&root, "deployment", text).unwrap_err().contains("built-in"));
        assert!(save(&root, "  ", text).unwrap_err().contains("needs a name"));
        // A file put there by hand is a template named after the file.
        std::fs::write(root.join("by-hand.yml"), "kind: Service\napiVersion: v1\nmetadata: {name: s}\n").unwrap();
        assert!(saved(&root).iter().any(|template| template.name == "by-hand" && template.kind == "Service"));
        remove(&path).unwrap();
        assert!(!saved(&root).iter().any(|template| template.name == "Feature flags"));
    }
}
