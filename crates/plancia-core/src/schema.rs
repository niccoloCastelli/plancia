//! The fields of a kind, as the cluster declares them.
//!
//! The API server publishes an OpenAPI v3 document per group and version
//! (`/openapi/v3/apis/apps/v1`), custom resources included. A [`Schema`]
//! is the part of one that describes a single kind, kept small: the
//! editor asks it which fields exist at a place of an object, what they
//! take and what they mean.

use std::collections::HashMap;

use serde_json::Value;

use crate::discovery::ResourceKind;
use crate::session::{ClusterSession, SessionError, bounded, classify};

/// What a field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Type {
    Object,
    Array,
    String,
    Integer,
    Number,
    Boolean,
    /// More than one type, or none declared.
    #[default]
    Any,
}

/// One place of a schema: an object with its fields, a list, or a value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Node {
    pub kind: Type,
    pub description: String,
    /// The fields of an object, in the order the server lists them.
    pub properties: Vec<(String, Node)>,
    pub required: Vec<String>,
    /// What each entry of a list is.
    pub items: Option<Box<Node>>,
    /// What each value of a map with free keys is (labels, data).
    pub additional: Option<Box<Node>>,
    /// Anything may stand here: the schema does not say, or says so.
    pub open: bool,
    /// The only values a field takes, when it names them.
    pub values: Vec<String>,
    /// The shared definition this place is, by name.
    pub reference: Option<String>,
}

impl Node {
    fn read(value: &Value) -> Self {
        let reference = value
            .get("$ref")
            .or_else(|| value.get("allOf").and_then(|all| all.get(0)).and_then(|first| first.get("$ref")))
            .and_then(Value::as_str)
            .and_then(|path| path.rsplit('/').next())
            .map(str::to_string);
        let strings = |field: &str| -> Vec<String> {
            value
                .get(field)
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default()
        };
        let flag = |field: &str| value.get(field).and_then(Value::as_bool).unwrap_or(false);
        let kind = match value.get("type").and_then(Value::as_str) {
            _ if flag("x-kubernetes-int-or-string") => Type::Any,
            Some("object") => Type::Object,
            Some("array") => Type::Array,
            Some("string") => Type::String,
            Some("integer") => Type::Integer,
            Some("number") => Type::Number,
            Some("boolean") => Type::Boolean,
            _ => Type::Any,
        };
        let properties: Vec<(String, Node)> = value
            .get("properties")
            .and_then(Value::as_object)
            .map(|fields| fields.iter().map(|(name, field)| (name.clone(), Node::read(field))).collect())
            .unwrap_or_default();
        // `additionalProperties: true` says only that anything goes.
        let additional =
            value.get("additionalProperties").filter(|more| more.is_object()).map(|more| Box::new(Node::read(more)));
        let open = flag("x-kubernetes-preserve-unknown-fields")
            || value.get("additionalProperties").and_then(Value::as_bool).unwrap_or(false)
            || (kind == Type::Object && properties.is_empty() && additional.is_none() && reference.is_none());
        Node {
            kind,
            description: value.get("description").and_then(Value::as_str).unwrap_or_default().to_string(),
            properties,
            required: strings("required"),
            items: value.get("items").map(|items| Box::new(Node::read(items))),
            additional,
            open,
            values: strings("enum"),
            reference,
        }
    }

    /// The definitions this place and everything under it point to.
    fn references<'a>(&'a self, into: &mut Vec<&'a str>) {
        into.extend(self.reference.as_deref());
        for (_, field) in &self.properties {
            field.references(into);
        }
        for inner in self.items.iter().chain(&self.additional) {
            inner.references(into);
        }
    }

    pub fn property(&self, name: &str) -> Option<&Node> {
        self.properties.iter().find(|(field, _)| field == name).map(|(_, node)| node)
    }
}

/// A step into an object: a field by name, or an entry of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Key(String),
    Item,
}

/// The fields of one kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schema {
    /// The kind and its API version, for people: `Deployment, apps/v1`.
    pub title: String,
    root: Node,
    definitions: HashMap<String, Node>,
}

impl Schema {
    /// The part of an OpenAPI v3 document that describes `kind`, or
    /// `None` when the document does not have it.
    pub fn of_kind(document: &Value, kind: &ResourceKind) -> Option<Self> {
        let schemas = document.pointer("/components/schemas")?.as_object()?;
        let is_kind = |schema: &Value| {
            schema.get("x-kubernetes-group-version-kind").and_then(Value::as_array).is_some_and(|kinds| {
                let field = |entry: &Value, name: &str| entry.get(name).and_then(Value::as_str).map(str::to_string);
                kinds.iter().any(|entry| {
                    field(entry, "kind").as_deref() == Some(kind.kind.as_str())
                        && field(entry, "version").as_deref() == Some(kind.version.as_str())
                        && field(entry, "group").unwrap_or_default() == kind.group
                })
            })
        };
        // Lists and options carry the kind's name too; the kind itself is
        // the one with `metadata` among its fields.
        let root = schemas
            .values()
            .find(|schema| is_kind(schema) && schema.pointer("/properties/metadata").is_some())
            .map(Node::read)?;
        // Only what the kind reaches is kept: a document describes a
        // whole group.
        let mut definitions: HashMap<String, Node> = HashMap::new();
        let mut wanted = Vec::new();
        root.references(&mut wanted);
        let mut wanted: Vec<String> = wanted.into_iter().map(str::to_string).collect();
        while let Some(name) = wanted.pop() {
            if definitions.contains_key(&name) {
                continue;
            }
            let Some(node) = schemas.get(&name).map(Node::read) else { continue };
            let mut more = Vec::new();
            node.references(&mut more);
            wanted.extend(more.into_iter().map(str::to_string));
            definitions.insert(name, node);
        }
        Some(Self { title: format!("{}, {}", kind.kind, kind.api_version()), root, definitions })
    }

    /// The place itself, behind the definition it may only name.
    pub fn resolve<'a>(&'a self, node: &'a Node) -> &'a Node {
        let mut node = node;
        // A chain of names ends; a loop of them is not followed forever.
        for _ in 0..8 {
            match node.reference.as_ref().and_then(|name| self.definitions.get(name)) {
                Some(named) => node = named,
                None => break,
            }
        }
        node
    }

    /// The place a path leads to, as written in the object (it may only
    /// name a definition: see [`Schema::resolve`]). `None` where the
    /// schema does not say what stands there.
    pub fn at(&self, path: &[Step]) -> Option<&Node> {
        let mut node = &self.root;
        for step in path {
            let here = self.resolve(node);
            node = match step {
                Step::Key(name) => here.property(name).or(here.additional.as_deref())?,
                Step::Item => here.items.as_deref()?,
            };
        }
        Some(node)
    }

    /// What a place is, in a word or two: `string`, `[]Container`,
    /// `Probe`, `map of string`.
    pub fn type_name(&self, node: &Node) -> String {
        if let Some(name) = &node.reference {
            return name.rsplit('.').next().unwrap_or(name).to_string();
        }
        match node.kind {
            Type::Array => {
                format!("[]{}", node.items.as_ref().map_or("any".to_string(), |items| self.type_name(items)))
            }
            Type::Object => match &node.additional {
                Some(values) => format!("map of {}", self.type_name(values)),
                None => "object".to_string(),
            },
            Type::String => "string".to_string(),
            Type::Integer => "integer".to_string(),
            Type::Number => "number".to_string(),
            Type::Boolean => "boolean".to_string(),
            Type::Any => "any".to_string(),
        }
    }
}

/// The first paragraph of a description, without the links the API
/// reference ends them with, at a length that fits under a list.
pub fn summary(description: &str) -> String {
    let first = description.split("\n\n").next().unwrap_or_default();
    let first = first.split(" More info: ").next().unwrap_or_default();
    let text = first.split_whitespace().collect::<Vec<_>>().join(" ");
    const LIMIT: usize = 200;
    if text.chars().count() <= LIMIT {
        return text;
    }
    // Whole sentences while they fit, else whole words.
    let cut: String = text.chars().take(LIMIT).collect();
    match cut.rfind(". ") {
        Some(end) if end > LIMIT / 3 => cut[..=end].to_string(),
        _ => format!("{}\u{2026}", cut[..cut.rfind(' ').unwrap_or(cut.len())].trim_end_matches([',', ';', ':'])),
    }
}

impl ClusterSession {
    /// The fields of `kind` as this cluster declares them, or `None` when
    /// it does not say (an API server without OpenAPI v3, or a kind its
    /// document leaves out). One read of the document of the kind's
    /// group and version; nothing is kept but the kind's part.
    pub async fn schema(&self, kind: &ResourceKind) -> Result<Option<Schema>, SessionError> {
        let action = format!("read the fields of {}", kind.kind);
        let path = if kind.group.is_empty() {
            format!("/openapi/v3/api/{}", kind.version)
        } else {
            format!("/openapi/v3/apis/{}/{}", kind.group, kind.version)
        };
        let request = http::Request::get(path)
            .header(http::header::ACCEPT, "application/json")
            .body(Vec::new())
            .map_err(|err| SessionError::Other { action: action.clone(), message: err.to_string() })?;
        let text = match bounded(&self.server, self.options.request_timeout, self.client.request_text(request)).await? {
            Ok(text) => text,
            Err(kube::Error::Api(status)) if status.code == 404 => return Ok(None),
            Err(err) => return Err(classify(err, &self.server, &action)),
        };
        let document: Value = serde_json::from_str(&text)
            .map_err(|err| SessionError::Other { action, message: format!("the answer is not JSON: {err}") })?;
        Ok(Schema::of_kind(&document, kind))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    /// A small OpenAPI document in the shape the API server writes: a
    /// Deployment cut down to what the tests look at.
    pub(crate) fn document() -> Value {
        let named = |name: &str| json!({"allOf": [{"$ref": format!("#/components/schemas/{name}")}], "default": {}});
        json!({"components": {"schemas": {
            "io.k8s.api.apps.v1.DeploymentList": {
                "type": "object",
                "properties": {"items": {"type": "array"}},
                "x-kubernetes-group-version-kind": [{"group": "apps", "kind": "DeploymentList", "version": "v1"}],
            },
            "io.k8s.api.apps.v1.Deployment": {
                "description": "Deployment enables declarative updates for Pods and ReplicaSets.",
                "type": "object",
                "properties": {
                    "apiVersion": {"type": "string"},
                    "kind": {"type": "string"},
                    "metadata": named("io.k8s.apimachinery.pkg.apis.meta.v1.ObjectMeta"),
                    "spec": named("io.k8s.api.apps.v1.DeploymentSpec"),
                },
                "x-kubernetes-group-version-kind": [{"group": "apps", "kind": "Deployment", "version": "v1"}],
            },
            "io.k8s.apimachinery.pkg.apis.meta.v1.ObjectMeta": {
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "Name must be unique within a namespace."},
                    "namespace": {"type": "string"},
                    "labels": {"type": "object", "additionalProperties": {"type": "string", "default": ""}},
                },
            },
            "io.k8s.api.apps.v1.DeploymentSpec": {
                "type": "object",
                "required": ["selector", "template"],
                "properties": {
                    "paused": {"type": "boolean", "description": "Indicates that the deployment is paused."},
                    "replicas": {
                        "type": "integer", "format": "int32",
                        "description": "Number of desired pods. This is a pointer to distinguish between explicit zero and not specified. Defaults to 1.",
                    },
                    "template": named("io.k8s.api.core.v1.PodTemplateSpec"),
                },
            },
            "io.k8s.api.core.v1.PodTemplateSpec": {
                "type": "object",
                "properties": {"spec": named("io.k8s.api.core.v1.PodSpec")},
            },
            "io.k8s.api.core.v1.PodSpec": {
                "type": "object",
                "required": ["containers"],
                "properties": {
                    "containers": {
                        "type": "array",
                        "description": "List of containers belonging to the pod.",
                        "items": named("io.k8s.api.core.v1.Container"),
                    },
                    "nodeSelector": {"type": "object", "additionalProperties": {"type": "string"}},
                    "overhead": {"type": "object", "additionalProperties": named("io.k8s.apimachinery.pkg.api.resource.Quantity")},
                },
            },
            "io.k8s.api.core.v1.Container": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "args": {"type": "array", "items": {"type": "string", "default": ""}},
                    "image": {"type": "string", "description": "Container image name. More info: https://kubernetes.io/docs/concepts/containers/images"},
                    "imagePullPolicy": {
                        "type": "string",
                        "description": "Image pull policy. One of Always, Never, IfNotPresent.\n\nPossible enum values:\n - `\"Always\"` means",
                        "enum": ["Always", "IfNotPresent", "Never"],
                    },
                    "lifecycle": named("io.k8s.api.core.v1.Lifecycle"),
                    "livenessProbe": named("io.k8s.api.core.v1.Probe"),
                    "name": {"type": "string"},
                    "tty": {"type": "boolean"},
                },
            },
            "io.k8s.api.core.v1.Lifecycle": {"type": "object", "properties": {"stopSignal": {"type": "string"}}},
            "io.k8s.api.core.v1.Probe": {
                "type": "object",
                "properties": {
                    "periodSeconds": {"type": "integer"},
                    "httpGet": {"type": "object", "properties": {"port": named("io.k8s.apimachinery.pkg.util.intstr.IntOrString")}},
                },
            },
            "io.k8s.apimachinery.pkg.util.intstr.IntOrString": {"format": "int-or-string", "oneOf": [{"type": "integer"}, {"type": "string"}]},
            "io.k8s.apimachinery.pkg.api.resource.Quantity": {"type": "string"},
            "io.k8s.api.core.v1.Unrelated": {"type": "object", "properties": {"x": {"type": "string"}}},
        }}})
    }

    pub(crate) fn deployment() -> Schema {
        Schema::of_kind(&document(), &ResourceKind::new("apps", "v1", "Deployment", "deployments", true)).unwrap()
    }

    fn key(name: &str) -> Step {
        Step::Key(name.to_string())
    }

    #[test]
    fn a_kind_is_found_with_what_it_reaches_and_nothing_else() {
        let schema = deployment();
        assert_eq!(schema.title, "Deployment, apps/v1");
        assert!(schema.definitions.contains_key("io.k8s.api.core.v1.Container"));
        assert!(schema.definitions.contains_key("io.k8s.apimachinery.pkg.api.resource.Quantity"));
        assert!(!schema.definitions.contains_key("io.k8s.api.core.v1.Unrelated"));
        assert!(!schema.definitions.contains_key("io.k8s.api.apps.v1.DeploymentList"));
        // Another version, group or kind is not this one.
        let document = document();
        assert!(
            Schema::of_kind(&document, &ResourceKind::new("apps", "v1beta1", "Deployment", "deployments", true))
                .is_none()
        );
        assert!(Schema::of_kind(&document, &ResourceKind::new("", "v1", "Deployment", "deployments", true)).is_none());
        assert!(Schema::of_kind(&document, &ResourceKind::new("apps", "v1", "DeploymentList", "x", true)).is_none());
        assert!(
            Schema::of_kind(&json!({}), &ResourceKind::new("apps", "v1", "Deployment", "deployments", true)).is_none()
        );
    }

    #[test]
    fn a_path_leads_through_names_lists_and_maps() {
        let schema = deployment();
        let at = |path: &[Step]| schema.at(path).map(|node| schema.resolve(node));
        let container = [key("spec"), key("template"), key("spec"), key("containers"), Step::Item];
        let fields: Vec<&str> = at(&container).unwrap().properties.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(fields, ["args", "image", "imagePullPolicy", "lifecycle", "livenessProbe", "name", "tty"]);
        assert_eq!(at(&container).unwrap().required, ["name"]);
        let mut policy = container.to_vec();
        policy.push(key("imagePullPolicy"));
        assert_eq!(at(&policy).unwrap().values, ["Always", "IfNotPresent", "Never"]);
        assert_eq!(at(&[key("spec"), key("replicas")]).unwrap().kind, Type::Integer);
        // The values of a map: any key leads to them.
        assert_eq!(at(&[key("metadata"), key("labels"), key("app")]).unwrap().kind, Type::String);
        assert!(at(&[key("metadata"), key("labels")]).unwrap().additional.is_some());
        // Where the schema says nothing, there is nothing.
        assert!(at(&[key("spec"), key("nope")]).is_none());
        assert!(at(&[key("spec"), key("replicas"), key("deeper")]).is_none());
        assert!(at(&[key("spec"), Step::Item]).is_none());
    }

    #[test]
    fn types_have_short_names() {
        let schema = deployment();
        let name = |path: &[Step]| schema.type_name(schema.at(path).unwrap());
        let mut container = vec![key("spec"), key("template"), key("spec"), key("containers")];
        assert_eq!(name(&container), "[]Container");
        container.push(Step::Item);
        let field = |field: &str| {
            let mut path = container.clone();
            path.push(key(field));
            name(&path)
        };
        assert_eq!(field("lifecycle"), "Lifecycle");
        assert_eq!(field("args"), "[]string");
        assert_eq!(field("tty"), "boolean");
        assert_eq!(name(&[key("spec"), key("replicas")]), "integer");
        assert_eq!(name(&[key("metadata"), key("labels")]), "map of string");
        assert_eq!(name(&[key("spec"), key("template"), key("spec"), key("overhead")]), "map of Quantity");
        assert_eq!(name(&[key("metadata")]), "ObjectMeta");
    }

    #[test]
    fn a_custom_resource_declares_its_fields_in_place() {
        let document = json!({"components": {"schemas": {"io.argoproj.v1alpha1.Application": {
            "type": "object",
            "properties": {
                "metadata": {"allOf": [{"$ref": "#/components/schemas/io.k8s.apimachinery.pkg.apis.meta.v1.ObjectMeta"}]},
                "spec": {"type": "object", "required": ["project"], "properties": {
                    "project": {"type": "string"},
                    "source": {"type": "object", "properties": {
                        "helm": {"type": "object", "properties": {"valuesObject": {"type": "object", "x-kubernetes-preserve-unknown-fields": true}}},
                        "targetRevision": {"x-kubernetes-int-or-string": true, "anyOf": [{"type": "integer"}, {"type": "string"}]},
                    }},
                }},
                "status": {"type": "object"},
            },
            "x-kubernetes-group-version-kind": [{"group": "argoproj.io", "kind": "Application", "version": "v1alpha1"}],
        }}}});
        let kind = ResourceKind::new("argoproj.io", "v1alpha1", "Application", "applications", true);
        let schema = Schema::of_kind(&document, &kind).unwrap();
        assert_eq!(schema.title, "Application, argoproj.io/v1alpha1");
        let source = schema.at(&[key("spec"), key("source")]).unwrap();
        assert_eq!(source.properties.len(), 2);
        assert!(!source.open);
        assert_eq!(schema.at(&[key("spec"), key("source"), key("targetRevision")]).unwrap().kind, Type::Any);
        assert!(schema.at(&[key("spec"), key("source"), key("helm"), key("valuesObject")]).unwrap().open);
        assert!(schema.at(&[key("status")]).unwrap().open, "an object with no declared fields takes anything");
        // A definition the document names but does not hold: the place is
        // there, with nothing known under it.
        assert!(schema.at(&[key("metadata")]).is_some());
        assert!(schema.at(&[key("metadata"), key("name")]).is_none());
    }

    #[test]
    fn descriptions_are_cut_to_what_fits() {
        assert_eq!(
            summary("Container image name. More info: https://kubernetes.io/docs/concepts/containers/images"),
            "Container image name."
        );
        assert_eq!(
            summary("Image pull policy. One of Always, Never.\n\nPossible enum values:\n - x"),
            "Image pull policy. One of Always, Never."
        );
        let long = "One sentence that says something about the field and goes on for a while. ".repeat(6);
        let cut = summary(&long);
        assert!(cut.chars().count() <= 200 && cut.ends_with('.'), "{cut}");
        assert_eq!(cut.matches("One sentence").count(), 2);
        let words = "word ".repeat(100);
        assert!(summary(&words).ends_with("word\u{2026}"));
        assert_eq!(summary(""), "");
    }
}
