//! Automations: saved, parameterised command recipes that run against a
//! selected resource, or against the cluster.
//!
//! An automation is a YAML file. It says which kinds it applies to, how it
//! runs (a local command, a command in a container, a temporary pod, a
//! debug container added to a pod), what to run, and which parameters to
//! ask for. Running one is in three steps, so that what is about to
//! happen can be shown first: the [`inputs`](Automation::inputs) with
//! their defaults taken from the resource, the [`Plan`] made from the
//! answers, and the [run](run) of the plan.
//!
//! This crate has no GUI dependency. The folders automations are kept in
//! are in [`library`], the record of the runs in [`history`].

pub mod batch;
pub mod history;
pub mod library;
pub mod local;
pub mod run;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How an automation runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// A command on this computer, with the cluster and the namespace of
    /// the resource as the kubeconfig's current ones.
    Local,
    /// A command in a container of the selected Pod.
    Exec,
    /// A temporary Pod started from an image and removed afterwards.
    Pod,
    /// An ephemeral container added to the selected Pod.
    Debug,
}

impl Mode {
    /// The mode as an automation writes it.
    pub fn word(self) -> &'static str {
        match self {
            Mode::Local => "local",
            Mode::Exec => "exec",
            Mode::Pod => "pod",
            Mode::Debug => "debug",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Local => "Local",
            Mode::Exec => "Exec",
            Mode::Pod => "Temporary pod",
            Mode::Debug => "Debug container",
        }
    }
}

/// What to run: the program and its arguments, or one line for a shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Command {
    Words(#[serde(deserialize_with = "words")] Vec<String>),
    Line(String),
}

/// A word of a command as YAML reads it: `10` and `true` are a number and
/// a boolean there, and words here.
#[derive(Deserialize)]
#[serde(untagged)]
enum Word {
    Text(String),
    Whole(i64),
    Number(f64),
    Truth(bool),
}

fn words<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let words = Vec::<Word>::deserialize(deserializer)?;
    Ok(words
        .into_iter()
        .map(|word| match word {
            Word::Text(text) => text,
            Word::Whole(number) => number.to_string(),
            Word::Number(number) => number.to_string(),
            Word::Truth(truth) => truth.to_string(),
        })
        .collect())
}

/// A value as YAML reads it, kept as text: `5432` and `true` are a number
/// and a boolean there, and text here.
fn text<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(match Word::deserialize(deserializer)? {
        Word::Text(text) => text,
        Word::Whole(number) => number.to_string(),
        Word::Number(number) => number.to_string(),
        Word::Truth(truth) => truth.to_string(),
    })
}

fn some_text<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    text(deserializer).map(Some)
}

fn texts<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error> {
    #[derive(Deserialize)]
    struct Value(#[serde(deserialize_with = "text")] String);
    let values = BTreeMap::<String, Value>::deserialize(deserializer)?;
    Ok(values.into_iter().map(|(key, Value(value))| (key, value)).collect())
}

/// The name of a Secret or of a ConfigMap.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NameRef {
    pub name: String,
}

/// One key of a Secret or of a ConfigMap.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyRef {
    pub name: String,
    pub key: String,
}

/// Where the value of an environment variable is read from: one of the
/// two.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_key_ref: Option<KeyRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_map_key_ref: Option<KeyRef>,
}

/// An environment variable of a temporary pod: a value written here, or
/// one key of a Secret or of a ConfigMap. Written as Kubernetes writes it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvVar {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "some_text")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_from: Option<EnvSource>,
}

/// Every key of a Secret or of a ConfigMap as environment variables: one
/// of the two.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvFrom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<NameRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_map_ref: Option<NameRef>,
    /// Put before the name of each variable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
}

/// What the container may use, and what it is promised: CPU and memory
/// as Kubernetes writes them (`100m`, `128Mi`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Resources {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "texts")]
    pub requests: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "texts")]
    pub limits: BTreeMap<String, String>,
}

/// A volume of a temporary pod and where its container finds it: the
/// two things Kubernetes writes apart, in one. It is one of a claim, a
/// ConfigMap, a Secret, an empty folder and a folder of the node.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Volume {
    /// Its name in the pod; `volume-1`, `volume-2`... when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where the container finds it.
    pub mount_path: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub read_only: bool,
    /// Only this path inside the volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_path: Option<String>,
    /// The name of a PersistentVolumeClaim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent_volume_claim: Option<String>,
    /// The name of a ConfigMap: its keys are files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_map: Option<String>,
    /// The name of a Secret: its keys are files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// An empty folder that goes with the pod.
    #[serde(default, skip_serializing_if = "is_default")]
    pub empty_dir: bool,
    /// A folder of the node the pod runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_path: Option<String>,
}

impl Volume {
    /// Its name in the pod, at this position of the list.
    pub fn name_at(&self, at: usize) -> String {
        self.name.clone().unwrap_or_else(|| format!("volume-{}", at + 1))
    }
}

/// Whether a text is a quantity as Kubernetes writes one: `2`, `0.5`,
/// `100m`, `128Mi`, `1G`, `1e3`.
fn is_quantity(text: &str) -> bool {
    let digits = text.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(text.len());
    let (number, suffix) = text.split_at(digits);
    let exponent = suffix.strip_prefix(['e', 'E']).is_some_and(|power| power.parse::<i32>().is_ok());
    number.parse::<f64>().is_ok()
        && (exponent || ["", "m", "k", "M", "G", "T", "P", "E", "Ki", "Mi", "Gi", "Ti", "Pi", "Ei"].contains(&suffix))
}

/// Whether a text is a name Kubernetes takes for a volume: lower case
/// letters, digits and `-`, 63 at most, a letter or a digit at both ends.
fn is_label(text: &str) -> bool {
    let inner = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    !text.is_empty() && text.len() <= 63 && text.chars().all(inner) && !text.starts_with('-') && !text.ends_with('-')
}

/// What a temporary pod gets besides its image and its command. All of
/// it may be left out. A debug container, which joins a pod that exists,
/// takes the environment only.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PodOptions {
    /// The service account the pod runs as; the namespace's default one
    /// when left out.
    #[serde(default, alias = "serviceAccountName", skip_serializing_if = "Option::is_none")]
    pub service_account: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<EnvVar>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_from: Vec<EnvFrom>,
    /// The node it runs on, by name: the scheduler is not asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_name: Option<String>,
    /// The labels of the nodes it may run on.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "texts")]
    pub node_selector: BTreeMap<String, String>,
    /// The CPU and memory the container asks for and may use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<Resources>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<Volume>,
}

impl PodOptions {
    /// What a debug container cannot take: it joins a pod that exists,
    /// which has its service account, its node and its volumes already,
    /// and Kubernetes gives it no resources of its own.
    fn check_debug(&self) -> Result<(), String> {
        let set = [
            ("serviceAccount", self.service_account.is_some()),
            ("nodeName", self.node_name.is_some()),
            ("nodeSelector", !self.node_selector.is_empty()),
            ("resources", self.resources.is_some()),
            ("volumes", !self.volumes.is_empty()),
        ];
        match set.iter().find(|(_, set)| *set) {
            Some((field, _)) => Err(format!(
                "pod.{field} is for a temporary pod: a debug container joins a pod that exists, and takes only env \
                 and envFrom"
            )),
            None => Ok(()),
        }
    }

    /// What is wrong with the resources and the volumes, if something is.
    fn check_room(&self) -> Result<(), String> {
        let empty = |text: &str| text.trim().is_empty();
        // A text with `{{ }}` is known only when it runs.
        let open = |text: &str| text.contains("{{");
        if let Some(resources) = &self.resources {
            for (list, amounts) in [("requests", &resources.requests), ("limits", &resources.limits)] {
                for (name, amount) in amounts {
                    if empty(name) {
                        return Err(format!("pod.resources.{list} has an amount without a name"));
                    }
                    if !open(amount) && !is_quantity(amount) {
                        return Err(format!(
                            "pod.resources.{list}.{name} is {amount:?}, which is not a quantity: write it as \
                             Kubernetes does, like 500m or 128Mi"
                        ));
                    }
                }
            }
        }
        let (mut names, mut paths) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
        for (at, volume) in self.volumes.iter().enumerate() {
            let name = volume.name_at(at);
            if !open(&name) && !is_label(&name) {
                return Err(format!(
                    "{name:?} is not a name for a volume: use lower case letters, digits and -, 63 at most"
                ));
            }
            if !names.insert(name.clone()) {
                return Err(format!("two volumes are named {name}"));
            }
            if !open(&volume.mount_path) && !volume.mount_path.starts_with('/') {
                return Err(format!("mountPath of volume {name} must be a path from the root, like /data"));
            }
            if !paths.insert(volume.mount_path.trim_end_matches('/')) {
                return Err(format!("two volumes are mounted at {}", volume.mount_path));
            }
            let sources = [
                ("persistentVolumeClaim", volume.persistent_volume_claim.as_ref()),
                ("configMap", volume.config_map.as_ref()),
                ("secret", volume.secret.as_ref()),
                ("hostPath", volume.host_path.as_ref()),
            ];
            let named = sources.iter().filter(|(_, source)| source.is_some()).count();
            if named + usize::from(volume.empty_dir) != 1 {
                return Err(format!(
                    "volume {name} needs one of persistentVolumeClaim, configMap, secret, emptyDir and hostPath"
                ));
            }
            if let Some((field, _)) = sources.iter().find(|(_, source)| source.is_some_and(|source| empty(source))) {
                return Err(format!("{field} of volume {name} is empty"));
            }
            if volume.host_path.as_ref().is_some_and(|path| !open(path) && !path.starts_with('/')) {
                return Err(format!("hostPath of volume {name} must be a path from the root, like /var/log"));
            }
        }
        Ok(())
    }

    /// What is wrong with them, if something is.
    fn check(&self) -> Result<(), String> {
        self.check_room()?;
        let empty = |text: &str| text.trim().is_empty();
        if self.service_account.as_deref().is_some_and(empty) {
            return Err("pod.serviceAccount is empty: name a service account or leave it out".to_string());
        }
        if self.node_name.as_deref().is_some_and(empty) {
            return Err("pod.nodeName is empty: name a node or leave it out".to_string());
        }
        if self.node_selector.keys().any(|key| empty(key)) {
            return Err("pod.nodeSelector has a label without a name".to_string());
        }
        let mut names = std::collections::BTreeSet::new();
        for var in &self.env {
            let name = &var.name;
            if name.is_empty() || name.chars().any(|c| c == '=' || c.is_whitespace() || c.is_control()) {
                return Err(format!(
                    "{name:?} is not a name for an environment variable: it cannot be empty or hold spaces or ="
                ));
            }
            if !names.insert(name) {
                return Err(format!("two environment variables are named {name}"));
            }
            let Some(from) = &var.value_from else { continue };
            if var.value.is_some() {
                return Err(format!("environment variable {name} has a value and a valueFrom: give one of them"));
            }
            let (field, key) = match (&from.secret_key_ref, &from.config_map_key_ref) {
                (Some(key), None) => ("secretKeyRef", key),
                (None, Some(key)) => ("configMapKeyRef", key),
                _ => {
                    return Err(format!(
                        "valueFrom of environment variable {name} needs one of secretKeyRef and configMapKeyRef"
                    ));
                }
            };
            if empty(&key.name) || empty(&key.key) {
                return Err(format!("{field} of environment variable {name} needs a name and a key"));
            }
        }
        for (at, from) in self.env_from.iter().enumerate() {
            let (field, named) = match (&from.secret_ref, &from.config_map_ref) {
                (Some(named), None) => ("secretRef", named),
                (None, Some(named)) => ("configMapRef", named),
                _ => return Err(format!("entry {} of pod.envFrom needs one of secretRef and configMapRef", at + 1)),
            };
            if empty(&named.name) {
                return Err(format!("{field} of entry {} of pod.envFrom needs a name", at + 1));
            }
        }
        Ok(())
    }

    /// Every text that may hold `{{ ... }}`.
    fn texts(&self) -> Vec<&String> {
        let mut texts: Vec<&String> = self.service_account.iter().chain(&self.node_name).collect();
        texts.extend(self.node_selector.values());
        for var in &self.env {
            texts.extend(&var.value);
            if let Some(from) = &var.value_from {
                for key in from.secret_key_ref.iter().chain(&from.config_map_key_ref) {
                    texts.extend([&key.name, &key.key]);
                }
            }
        }
        for from in &self.env_from {
            texts.extend(from.secret_ref.iter().chain(&from.config_map_ref).map(|named| &named.name));
            texts.extend(&from.prefix);
        }
        if let Some(resources) = &self.resources {
            texts.extend(resources.requests.values().chain(resources.limits.values()));
        }
        for volume in &self.volumes {
            texts.push(&volume.mount_path);
            let sources = volume.persistent_volume_claim.iter().chain(&volume.config_map).chain(&volume.secret);
            texts.extend(sources.chain(&volume.host_path).chain(&volume.sub_path).chain(&volume.name));
        }
        texts
    }

    /// The options with their `{{ ... }}` filled in.
    fn render(&self, scope: &Scope) -> Result<Self, String> {
        let some = |text: &Option<String>| text.as_ref().map(|text| scope.render(text)).transpose();
        let key = |key: &Option<KeyRef>| -> Result<Option<KeyRef>, String> {
            let Some(key) = key else { return Ok(None) };
            Ok(Some(KeyRef { name: scope.render(&key.name)?, key: scope.render(&key.key)? }))
        };
        let named = |named: &Option<NameRef>| -> Result<Option<NameRef>, String> {
            let Some(named) = named else { return Ok(None) };
            Ok(Some(NameRef { name: scope.render(&named.name)? }))
        };
        let mut env = Vec::new();
        for var in &self.env {
            let value_from = match &var.value_from {
                Some(from) => Some(EnvSource {
                    secret_key_ref: key(&from.secret_key_ref)?,
                    config_map_key_ref: key(&from.config_map_key_ref)?,
                }),
                None => None,
            };
            env.push(EnvVar { name: var.name.clone(), value: some(&var.value)?, value_from });
        }
        let mut env_from = Vec::new();
        for from in &self.env_from {
            env_from.push(EnvFrom {
                secret_ref: named(&from.secret_ref)?,
                config_map_ref: named(&from.config_map_ref)?,
                prefix: some(&from.prefix)?,
            });
        }
        let mut node_selector = BTreeMap::new();
        for (label, value) in &self.node_selector {
            node_selector.insert(label.clone(), scope.render(value)?);
        }
        let amounts = |amounts: &BTreeMap<String, String>| -> Result<BTreeMap<String, String>, String> {
            amounts.iter().map(|(name, amount)| Ok((name.clone(), scope.render(amount)?))).collect()
        };
        let resources = match &self.resources {
            Some(resources) => {
                Some(Resources { requests: amounts(&resources.requests)?, limits: amounts(&resources.limits)? })
            }
            None => None,
        };
        let mut volumes = Vec::new();
        for volume in &self.volumes {
            volumes.push(Volume {
                name: some(&volume.name)?,
                mount_path: scope.render(&volume.mount_path)?,
                read_only: volume.read_only,
                sub_path: some(&volume.sub_path)?,
                persistent_volume_claim: some(&volume.persistent_volume_claim)?,
                config_map: some(&volume.config_map)?,
                secret: some(&volume.secret)?,
                empty_dir: volume.empty_dir,
                host_path: some(&volume.host_path)?,
            });
        }
        let rendered = Self {
            service_account: some(&self.service_account)?,
            env,
            env_from,
            node_name: some(&self.node_name)?,
            node_selector,
            resources,
            volumes,
        };
        // What was open while the file was read is known now.
        rendered.check_room()?;
        Ok(rendered)
    }
}

/// What kind of value a parameter takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamType {
    #[default]
    String,
    /// Text of several lines, such as a query or a script.
    Text,
    Number,
    Boolean,
    /// One of `choices`.
    Choice,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A value asked for before the automation runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Param {
    pub name: String,
    #[serde(default, rename = "type", skip_serializing_if = "is_default")]
    pub kind: ParamType,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The value offered; may use the resource, as the command does.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

/// A saved command recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Automation {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The kinds it runs on. Empty: it needs no resource and runs from
    /// the list of automations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applies_to: Vec<String>,
    /// Only for resources with these labels.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub match_labels: BTreeMap<String, String>,
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Param>,
    pub command: Command,
    /// With a terminal: what is typed goes to the command.
    #[serde(default, skip_serializing_if = "is_default")]
    pub interactive: bool,
    /// Ask first, showing the command as it will run.
    #[serde(default, skip_serializing_if = "is_default")]
    pub destructive: bool,
    /// The image of the temporary pod or of the debug container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The container to run in (exec) or to debug; the pod's first one
    /// when left out, or asked for when the pod has several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Where a temporary pod runs when there is no resource to take the
    /// namespace from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// What the temporary pod gets besides its image and command: a
    /// service account, environment variables, a node.
    #[serde(default, rename = "pod", skip_serializing_if = "Option::is_none")]
    pub pod_options: Option<PodOptions>,
}

/// The resource an automation runs on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Target {
    pub kind: String,
    pub name: String,
    pub namespace: Option<String>,
    pub labels: BTreeMap<String, String>,
    /// The containers of a Pod, in order.
    pub containers: Vec<String>,
}

impl Target {
    /// "Pod shop/web-1".
    pub fn title(&self) -> String {
        match &self.namespace {
            Some(namespace) => format!("{} {namespace}/{}", self.kind, self.name),
            None => format!("{} {}", self.kind, self.name),
        }
    }
}

/// A value to ask for, with what is offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub param: Param,
    pub value: String,
}

/// The name of the input that chooses the container when the automation
/// names none and the pod has several.
pub const CONTAINER_INPUT: &str = "container";

/// An automation with everything filled in: what will run, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub automation: String,
    pub context: String,
    pub mode: Mode,
    pub command: Vec<String>,
    pub interactive: bool,
    /// The namespace of the resource, or where the temporary pod goes.
    pub namespace: Option<String>,
    /// The pod to run in or to debug.
    pub pod: Option<String>,
    pub container: Option<String>,
    pub image: Option<String>,
    /// The resource it runs on, in words.
    pub target: Option<String>,
    pub params: BTreeMap<String, String>,
    /// Where the run is recorded.
    #[serde(default)]
    pub record: Option<PathBuf>,
    /// What the temporary pod gets besides its image and command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pod_options: Option<PodOptions>,
    /// The runs started together on several resources share this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    /// The resource it runs on, whole: what running it again needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<Target>,
}

impl Plan {
    /// The command as it will run, for showing before it does and in the
    /// history: words with spaces or quotes are quoted.
    pub fn command_line(&self) -> String {
        self.command.iter().map(|word| quote(word)).collect::<Vec<_>>().join(" ")
    }

    /// Where it runs, in words.
    pub fn place(&self) -> String {
        let namespace = self.namespace.as_deref().unwrap_or("default");
        match self.mode {
            Mode::Local => "On this computer".to_string(),
            Mode::Exec => format!(
                "In container {} of pod {namespace}/{}",
                self.container.as_deref().unwrap_or_default(),
                self.pod.as_deref().unwrap_or_default()
            ),
            Mode::Pod => {
                let mut place =
                    format!("In a temporary pod of {} in {namespace}", self.image.as_deref().unwrap_or_default());
                let options = self.pod_options.as_ref();
                if let Some(node) = options.and_then(|options| options.node_name.as_ref()) {
                    place.push_str(&format!(", on node {node}"));
                }
                if let Some(account) = options.and_then(|options| options.service_account.as_ref()) {
                    place.push_str(&format!(", as service account {account}"));
                }
                place
            }
            Mode::Debug => format!(
                "In a debug container of {} added to pod {namespace}/{}",
                self.image.as_deref().unwrap_or_default(),
                self.pod.as_deref().unwrap_or_default()
            ),
        }
    }
}

fn quote(word: &str) -> String {
    let plain = !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c));
    if plain { word.to_string() } else { format!("'{}'", word.replace('\'', "'\\''")) }
}

/// What a template can name.
struct Scope<'a> {
    target: Option<&'a Target>,
    context: &'a str,
    container: Option<&'a str>,
    /// `None` while the defaults of the parameters are worked out, which
    /// cannot use each other.
    params: Option<&'a BTreeMap<String, String>>,
}

impl Scope<'_> {
    fn value(&self, name: &str) -> Result<String, String> {
        let no_resource = || format!("{{{{ {name} }}}} needs a resource, and this runs on none");
        if let Some(param) = name.strip_prefix("params.") {
            let params = self.params.ok_or("a default cannot use another parameter")?;
            return params.get(param).cloned().ok_or_else(|| format!("there is no parameter named {param}"));
        }
        if let Some(label) = name.strip_prefix("resource.labels.") {
            let target = self.target.ok_or_else(no_resource)?;
            return Ok(target.labels.get(label).cloned().unwrap_or_default());
        }
        match name {
            "cluster.context" => Ok(self.context.to_string()),
            "resource.name" => Ok(self.target.ok_or_else(no_resource)?.name.clone()),
            "resource.kind" => Ok(self.target.ok_or_else(no_resource)?.kind.clone()),
            "resource.namespace" => Ok(self.target.ok_or_else(no_resource)?.namespace.clone().unwrap_or_default()),
            "resource.container" => {
                let target = self.target.ok_or_else(no_resource)?;
                Ok(self
                    .container
                    .map(str::to_string)
                    .or_else(|| target.containers.first().cloned())
                    .unwrap_or_default())
            }
            _ => Err(format!("{{{{ {name} }}}} is not something an automation can use")),
        }
    }

    /// Fill in the `{{ ... }}` of a text.
    fn render(&self, text: &str) -> Result<String, String> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            let end = after.find("}}").ok_or_else(|| format!("{text:?} opens {{{{ and does not close it"))?;
            out.push_str(&self.value(after[..end].trim())?);
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        Ok(out)
    }
}

impl Automation {
    /// Read an automation from its YAML and check it.
    pub fn parse(text: &str) -> Result<Self, String> {
        let automation: Automation = serde_saphyr::from_str(text).map_err(|err| err.to_string())?;
        automation.check()?;
        Ok(automation)
    }

    /// The automation as YAML.
    pub fn to_yaml(&self) -> String {
        serde_saphyr::to_string(self).unwrap_or_default()
    }

    /// What is wrong with it, if something is.
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("an automation needs a name".to_string());
        }
        let empty = match &self.command {
            Command::Words(words) => words.is_empty(),
            Command::Line(line) => line.trim().is_empty(),
        };
        if empty {
            return Err("an automation needs a command".to_string());
        }
        let on_pods = !self.applies_to.is_empty() && self.applies_to.iter().all(|kind| kind == "Pod");
        match self.mode {
            Mode::Exec | Mode::Debug if !on_pods => {
                return Err(format!("mode {} runs in a pod: appliesTo must be [Pod]", self.mode.word()));
            }
            Mode::Pod | Mode::Debug if self.image.as_deref().is_none_or(|image| image.trim().is_empty()) => {
                return Err("this mode starts a container: it needs an image".to_string());
            }
            _ => {}
        }
        if let Some(options) = &self.pod_options {
            match self.mode {
                Mode::Pod => {}
                Mode::Debug => options.check_debug()?,
                Mode::Local | Mode::Exec => {
                    return Err(format!(
                        "pod: is what a temporary pod or a debug container gets, and this runs in mode {}: use \
                         mode pod or debug, or leave it out",
                        self.mode.word()
                    ));
                }
            }
            options.check()?;
        }
        let mut names = std::collections::BTreeSet::new();
        for param in &self.params {
            let named = !param.name.is_empty() && param.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !named {
                return Err(format!("{:?} is not a parameter name: use letters, digits and _", param.name));
            }
            if !names.insert(&param.name) {
                return Err(format!("two parameters are named {}", param.name));
            }
            if param.kind == ParamType::Choice && param.choices.is_empty() {
                return Err(format!("parameter {} is a choice and lists no choices", param.name));
            }
        }
        // Every name the texts use must exist: tried with a made-up
        // resource, so that a mistake shows when the file is saved.
        let target = Target { kind: "Pod".into(), name: "name".into(), ..Target::default() };
        let target = (!self.applies_to.is_empty()).then_some(&target);
        let defaults = Scope { target, context: "context", container: None, params: None };
        let mut values = BTreeMap::new();
        for param in &self.params {
            values.insert(param.name.clone(), defaults.render(&param.default)?);
        }
        let scope = Scope { params: Some(&values), ..defaults };
        for text in self.texts() {
            scope.render(text)?;
        }
        Ok(())
    }

    /// Every text that may hold `{{ ... }}`, the defaults aside.
    fn texts(&self) -> impl Iterator<Item = &String> {
        let command: &[String] = match &self.command {
            Command::Words(words) => words,
            Command::Line(line) => std::slice::from_ref(line),
        };
        let options = self.pod_options.as_ref().map(PodOptions::texts).unwrap_or_default();
        command.iter().chain(&self.image).chain(&self.container).chain(&self.namespace).chain(options)
    }

    /// Whether it is offered for all of these resources: for none when
    /// there are none.
    pub fn applies_to_all(&self, targets: &[Target]) -> bool {
        !targets.is_empty() && targets.iter().all(|target| self.applies(&target.kind, &target.labels))
    }

    /// One plan for each of several resources. `values` are the answers
    /// to the inputs of the first; an answer named in `offered` was left
    /// as it was offered, so each resource gets its own default for it
    /// (its own name in a default of `{{ resource.name }}`, its own first
    /// container). A resource that cannot be planned for says why, and
    /// does not stop the others.
    pub fn plan_each(
        &self,
        targets: &[Target],
        context: &str,
        values: &BTreeMap<String, String>,
        offered: &std::collections::BTreeSet<String>,
    ) -> Vec<Result<Plan, String>> {
        targets
            .iter()
            .map(|target| {
                let mut values = values.clone();
                let own = self.inputs(Some(target), context)?;
                for name in offered {
                    match own.iter().find(|input| &input.param.name == name) {
                        Some(input) => values.insert(name.clone(), input.value.clone()),
                        None => values.remove(name),
                    };
                }
                self.plan(Some(target), context, &values)
            })
            .collect()
    }

    /// Whether it is offered for a resource of this kind with these labels.
    pub fn applies(&self, kind: &str, labels: &BTreeMap<String, String>) -> bool {
        self.applies_to.iter().any(|applies| applies == kind)
            && self.match_labels.iter().all(|(key, value)| labels.get(key) == Some(value))
    }

    /// Whether it runs without a resource.
    pub fn is_free(&self) -> bool {
        self.applies_to.is_empty()
    }

    /// What to ask before it runs on `target`, with the defaults filled
    /// in from the resource.
    pub fn inputs(&self, target: Option<&Target>, context: &str) -> Result<Vec<Input>, String> {
        let scope = Scope { target, context, container: None, params: None };
        let mut inputs = Vec::new();
        for param in &self.params {
            let mut value = scope.render(&param.default)?;
            if param.kind == ParamType::Choice && !param.choices.contains(&value) {
                value = param.choices.first().cloned().unwrap_or_default();
            }
            if param.kind == ParamType::Boolean && value != "true" {
                value = "false".to_string();
            }
            inputs.push(Input { param: param.clone(), value });
        }
        // Which container, when the automation leaves it open and the
        // pod has more than one.
        let several = target.is_some_and(|target| target.containers.len() > 1);
        if matches!(self.mode, Mode::Exec | Mode::Debug) && self.container.is_none() && several {
            let choices = target.map(|target| target.containers.clone()).unwrap_or_default();
            inputs.push(Input {
                value: choices[0].clone(),
                param: Param {
                    name: CONTAINER_INPUT.to_string(),
                    kind: ParamType::Choice,
                    description: "The container of the pod".to_string(),
                    default: String::new(),
                    choices,
                },
            });
        }
        Ok(inputs)
    }

    /// Whether running it starts with a question: it has something to
    /// ask, or it is destructive.
    pub fn asks(&self, inputs: &[Input]) -> bool {
        self.destructive || !inputs.is_empty()
    }

    /// Fill everything in. `values` are the answers to the
    /// [`inputs`](Self::inputs), by name.
    pub fn plan(
        &self,
        target: Option<&Target>,
        context: &str,
        values: &BTreeMap<String, String>,
    ) -> Result<Plan, String> {
        if target.is_none() && !self.is_free() {
            return Err(format!("{} runs on a resource: {}", self.name, self.applies_to.join(", ")));
        }
        let mut params = BTreeMap::new();
        for param in &self.params {
            let value = values.get(&param.name).cloned().unwrap_or_default();
            match param.kind {
                ParamType::Number if value.trim().parse::<f64>().is_err() => {
                    return Err(format!("{} must be a number", param.name));
                }
                ParamType::Boolean if value != "true" && value != "false" => {
                    return Err(format!("{} must be true or false", param.name));
                }
                ParamType::Choice if !param.choices.contains(&value) => {
                    return Err(format!("{} must be one of {}", param.name, param.choices.join(", ")));
                }
                _ => {}
            }
            params.insert(param.name.clone(), value);
        }
        let chosen = values.get(CONTAINER_INPUT).filter(|_| self.container.is_none()).map(String::as_str);
        let scope = Scope { target, context, container: chosen, params: Some(&params) };
        let command = match &self.command {
            Command::Words(words) => words.iter().map(|word| scope.render(word)).collect::<Result<Vec<_>, _>>()?,
            Command::Line(line) => vec!["sh".to_string(), "-c".to_string(), scope.render(line)?],
        };
        let render = |text: &Option<String>| text.as_ref().map(|text| scope.render(text)).transpose();
        let in_pod = matches!(self.mode, Mode::Exec | Mode::Debug);
        let container = match render(&self.container)? {
            Some(container) => Some(container),
            None if in_pod => Some(scope.value("resource.container")?),
            None => None,
        };
        if in_pod && container.as_deref().is_none_or(str::is_empty) {
            return Err("the pod has no container to run in".to_string());
        }
        let namespace = match (target, self.mode) {
            (Some(target), _) if target.namespace.is_some() => target.namespace.clone(),
            (_, Mode::Pod) => Some(render(&self.namespace)?.unwrap_or_else(|| "default".to_string())),
            _ => render(&self.namespace)?,
        };
        let pod_options = self.pod_options.as_ref().map(|options| options.render(&scope)).transpose()?;
        let image = render(&self.image)?.filter(|_| matches!(self.mode, Mode::Pod | Mode::Debug));
        Ok(Plan {
            automation: self.name.clone(),
            context: context.to_string(),
            mode: self.mode,
            command,
            interactive: self.interactive,
            namespace,
            pod: in_pod.then(|| target.map(|target| target.name.clone())).flatten(),
            container: container.filter(|_| in_pod),
            image,
            target: target.map(Target::title),
            params,
            record: None,
            pod_options,
            batch: None,
            resource: target.cloned(),
        })
    }
}

/// A new automation to start from in the editor.
pub const TEMPLATE: &str = "\
name: New automation
description: What it does
appliesTo: [Pod]
mode: exec
params:
  - name: lines
    type: number
    default: \"20\"
command: [\"sh\", \"-c\", \"env | sort | head -n {{ params.lines }}\"]
";

#[cfg(test)]
mod tests {
    use super::*;

    fn pod() -> Target {
        Target {
            kind: "Pod".into(),
            name: "db-0".into(),
            namespace: Some("shop".into()),
            labels: [("app.kubernetes.io/name".to_string(), "postgresql".to_string())].into(),
            containers: vec!["postgres".into(), "metrics".into()],
        }
    }

    const POSTGRES: &str = r#"
name: Postgres shell
appliesTo: [Pod]
matchLabels: { app.kubernetes.io/name: postgresql }
mode: exec
params:
  - name: database
    default: postgres
command: ["psql", "-U", "postgres", "{{ params.database }}"]
interactive: true
"#;

    #[test]
    fn the_example_of_the_spec_is_read_and_planned() {
        let automation = Automation::parse(POSTGRES).unwrap();
        assert_eq!((automation.mode, automation.interactive, automation.destructive), (Mode::Exec, true, false));
        let target = pod();
        assert!(automation.applies("Pod", &target.labels));
        assert!(!automation.applies("Pod", &BTreeMap::new()), "the labels must match");
        assert!(!automation.applies("Deployment", &target.labels));

        // The database is asked for, and so is the container: the pod has two.
        let inputs = automation.inputs(Some(&target), "lab").unwrap();
        let asked: Vec<_> = inputs.iter().map(|input| (input.param.name.as_str(), input.value.as_str())).collect();
        assert_eq!(asked, [("database", "postgres"), ("container", "postgres")]);
        assert!(automation.asks(&inputs));

        let values = [("database".to_string(), "orders db".to_string()), ("container".into(), "metrics".into())];
        let plan = automation.plan(Some(&target), "lab", &values.into()).unwrap();
        assert_eq!(plan.command, ["psql", "-U", "postgres", "orders db"]);
        assert_eq!(plan.command_line(), "psql -U postgres 'orders db'");
        assert_eq!((plan.pod.as_deref(), plan.container.as_deref()), (Some("db-0"), Some("metrics")));
        assert_eq!(plan.place(), "In container metrics of pod shop/db-0");
        assert_eq!(plan.target.as_deref(), Some("Pod shop/db-0"));

        // Written and read again it is the same automation.
        assert_eq!(Automation::parse(&automation.to_yaml()).unwrap(), automation);
    }

    #[test]
    fn a_text_of_several_lines_is_one_word_of_the_command() {
        let automation = Automation::parse(
            "name: Query\nmode: pod\nimage: postgres:17\nparams: [{name: query, type: text}]\n\
             command: [psql, \"--command={{ params.query }}\"]\n",
        )
        .unwrap();
        assert_eq!(automation.params[0].kind, ParamType::Text);
        let query = "select 'it''s; \"x\"' as a, -- a comment\n       $1 as b\nfrom t;";
        let values = BTreeMap::from([("query".to_string(), query.to_string())]);
        let plan = automation.plan(None, "lab", &values).unwrap();
        assert_eq!(plan.command, ["psql".to_string(), format!("--command={query}")], "as typed, line ends too");
        // Written and read again it is the same automation.
        assert_eq!(Automation::parse(&automation.to_yaml()).unwrap(), automation);
    }

    #[test]
    fn defaults_come_from_the_resource_and_values_are_typed() {
        let automation = Automation::parse(
            r#"
name: Tail
appliesTo: [Pod, Deployment]
mode: local
params:
  - { name: app, default: "{{ resource.labels.app.kubernetes.io/name }}" }
  - { name: lines, type: number, default: "50" }
  - { name: follow, type: boolean }
  - { name: level, type: choice, choices: [info, debug] }
command: "kubectl logs {{ resource.kind }}/{{ resource.name }} -n {{ resource.namespace }} --tail {{ params.lines }} # {{ params.app }} {{ cluster.context }}"
destructive: true
"#,
        )
        .unwrap();
        let target = pod();
        let inputs = automation.inputs(Some(&target), "lab").unwrap();
        let offered: Vec<_> = inputs.iter().map(|input| input.value.as_str()).collect();
        assert_eq!(offered, ["postgresql", "50", "false", "info"], "no container: it runs here");

        let mut values: BTreeMap<String, String> =
            inputs.iter().map(|input| (input.param.name.clone(), input.value.clone())).collect();
        let plan = automation.plan(Some(&target), "lab", &values).unwrap();
        assert_eq!(plan.command[..2], ["sh", "-c"]);
        assert_eq!(plan.command[2], "kubectl logs Pod/db-0 -n shop --tail 50 # postgresql lab");
        assert_eq!(plan.place(), "On this computer");
        assert_eq!((plan.pod, plan.container, plan.image), (None, None, None));

        values.insert("lines".into(), "many".into());
        assert_eq!(automation.plan(Some(&target), "lab", &values).unwrap_err(), "lines must be a number");
        values.insert("lines".into(), "5".into());
        values.insert("level".into(), "trace".into());
        assert_eq!(automation.plan(Some(&target), "lab", &values).unwrap_err(), "level must be one of info, debug");
        assert!(automation.plan(None, "lab", &values).unwrap_err().contains("runs on a resource"));
    }

    #[test]
    fn a_temporary_pod_needs_no_resource_and_a_debug_container_needs_a_pod() {
        let free = Automation::parse(
            "name: DNS\nmode: pod\nimage: busybox:1.36\nnamespace: tools\ncommand: [nslookup, kubernetes.default]\n",
        )
        .unwrap();
        assert!(free.is_free());
        assert!(!free.asks(&free.inputs(None, "lab").unwrap()), "nothing to ask: it runs at once");
        let plan = free.plan(None, "lab", &BTreeMap::new()).unwrap();
        assert_eq!((plan.namespace.as_deref(), plan.image.as_deref()), (Some("tools"), Some("busybox:1.36")));
        assert_eq!(plan.place(), "In a temporary pod of busybox:1.36 in tools");

        let debug = Automation::parse(
            "name: Tools\nappliesTo: [Pod]\nmode: debug\nimage: busybox\ncontainer: postgres\ncommand: [sh]\ninteractive: true\n",
        )
        .unwrap();
        let plan = debug.plan(Some(&pod()), "lab", &BTreeMap::new()).unwrap();
        assert_eq!(plan.place(), "In a debug container of busybox added to pod shop/db-0");
        assert_eq!(plan.container.as_deref(), Some("postgres"), "the container whose processes it sees");
    }

    const MIGRATION: &str = r#"
name: Migration
mode: pod
image: ghcr.io/example/migrate:{{ params.version }}
namespace: shop
params:
  - { name: version, default: "1.4" }
command: [migrate, up]
pod:
  serviceAccount: migrator
  nodeName: worker-2
  nodeSelector: { kubernetes.io/arch: amd64, example.org/batch: true }
  env:
    - { name: PGHOST, value: db.shop.svc }
    - { name: PGPORT, value: 5432 }
    - { name: SCHEMA_VERSION, value: "{{ params.version }}" }
    - name: PGPASSWORD
      valueFrom: { secretKeyRef: { name: db-credentials, key: password } }
    - name: LOG_LEVEL
      valueFrom: { configMapKeyRef: { name: "app-{{ cluster.context }}", key: level } }
  envFrom:
    - secretRef: { name: migrate-secrets }
    - configMapRef: { name: migrate-config }
      prefix: APP_
"#;

    #[test]
    fn a_temporary_pod_takes_a_service_account_an_environment_and_a_node() {
        let automation = Automation::parse(MIGRATION).unwrap();
        let options = automation.pod_options.as_ref().unwrap();
        assert_eq!(options.env[1].value.as_deref(), Some("5432"), "a number is text all the same");
        assert_eq!(options.node_selector["example.org/batch"], "true");
        assert_eq!(Automation::parse(&automation.to_yaml()).unwrap(), automation, "written and read, the same");

        let values = [("version".to_string(), "2.0".to_string())].into();
        let plan = automation.plan(None, "lab", &values).unwrap();
        assert_eq!(
            plan.place(),
            "In a temporary pod of ghcr.io/example/migrate:2.0 in shop, on node worker-2, as service account migrator"
        );
        // What the texts name is filled in.
        let options = plan.pod_options.as_ref().unwrap();
        assert_eq!(options.env[2].value.as_deref(), Some("2.0"));
        let level = options.env[4].value_from.as_ref().unwrap().config_map_key_ref.as_ref().unwrap();
        assert_eq!((level.name.as_str(), level.key.as_str()), ("app-lab", "level"));
        // The plan goes to the run as JSON, and comes back whole.
        let carried: Plan = serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
        assert_eq!(carried, plan);

        // Left out, nothing changes: no options, and a plan written
        // before they existed is still read.
        let plain = Automation::parse("name: DNS\nmode: pod\nimage: busybox\ncommand: [true]\n").unwrap();
        let plan = plain.plan(None, "lab", &BTreeMap::new()).unwrap();
        assert_eq!((plain.pod_options.as_ref(), plan.pod_options.as_ref()), (None, None));
        assert_eq!(plan.place(), "In a temporary pod of busybox in default");
        let json = serde_json::to_string(&plan).unwrap();
        assert!(!json.contains("pod_options") && !json.contains("batch") && !json.contains("resource"), "{json}");
        // serviceAccountName, as Kubernetes calls it, is read too.
        let named = Automation::parse(
            "name: A\nmode: pod\nimage: busybox\ncommand: [true]\npod: { serviceAccountName: reader }\n",
        )
        .unwrap();
        assert_eq!(named.pod_options.unwrap().service_account.as_deref(), Some("reader"));
    }

    #[test]
    fn mistakes_in_the_pod_options_are_said_when_the_file_is_read() {
        let wrong = |options: &str| {
            Automation::parse(&format!("name: A\nmode: pod\nimage: busybox\ncommand: [true]\npod:\n{options}"))
                .unwrap_err()
        };
        assert!(wrong("  serviceAccount: ''\n").contains("pod.serviceAccount is empty"));
        assert!(wrong("  nodeName: ' '\n").contains("pod.nodeName is empty"));
        assert!(wrong("  nodeSelector: { '': x }\n").contains("label without a name"));
        assert!(wrong("  env: [{ name: 'A B', value: x }]\n").contains("not a name for an environment variable"));
        assert!(wrong("  env: [{ name: A=B }]\n").contains("not a name for an environment variable"));
        assert!(wrong("  env: [{ name: A }, { name: A }]\n").contains("two environment variables are named A"));
        let both = "  env: [{ name: A, value: x, valueFrom: { secretKeyRef: { name: s, key: k } } }]\n";
        assert!(wrong(both).contains("has a value and a valueFrom"));
        assert!(
            wrong("  env: [{ name: A, valueFrom: {} }]\n").contains("needs one of secretKeyRef and configMapKeyRef")
        );
        let two = "  env: [{ name: A, valueFrom: { secretKeyRef: { name: s, key: k }, configMapKeyRef: { name: c, key: k } } }]\n";
        assert!(wrong(two).contains("needs one of secretKeyRef and configMapKeyRef"));
        assert!(
            wrong("  env: [{ name: A, valueFrom: { secretKeyRef: { name: s, key: '' } } }]\n")
                .contains("secretKeyRef of environment variable A needs a name and a key")
        );
        assert!(wrong("  envFrom: [{ prefix: X_ }]\n").contains("entry 1 of pod.envFrom needs one of"));
        assert!(
            wrong("  envFrom: [{ secretRef: { name: s } }, { configMapRef: { name: '' } }]\n")
                .contains("configMapRef of entry 2 of pod.envFrom needs a name")
        );
        // A field that does not exist, and a text that names nothing.
        assert!(wrong("  tolerations: []\n").contains("tolerations"));
        assert!(wrong("  env: [{ name: A, value: '{{ params.x }}' }]\n").contains("no parameter named x"));
        assert!(wrong("  nodeName: '{{ resource.name }}'\n").contains("needs a resource"));
        // Only a temporary pod takes them.
        let exec = "name: A\nappliesTo: [Pod]\nmode: exec\ncommand: [true]\npod: { nodeName: n1 }\n";
        assert!(Automation::parse(exec).unwrap_err().contains("this runs in mode exec"));
        // A debug container takes the environment, and nothing of the pod's.
        let debug = |options: &str| {
            Automation::parse(&format!(
                "name: A\nappliesTo: [Pod]\nmode: debug\nimage: busybox\ncommand: [sh]\npod: {options}\n"
            ))
        };
        let tools = debug("{ env: [{ name: A, value: x }], envFrom: [{ configMapRef: { name: c } }] }").unwrap();
        assert_eq!(tools.pod_options.unwrap().env[0].value.as_deref(), Some("x"));
        for field in ["serviceAccount: a", "nodeName: n", "nodeSelector: { a: b }", "resources: { limits: { cpu: 1 } }"]
        {
            let error = debug(&format!("{{ {field} }}")).unwrap_err();
            assert!(error.contains("a debug container joins a pod that exists"), "{error}");
        }
        assert!(debug("{ volumes: [{ mountPath: /a, emptyDir: true }] }").unwrap_err().contains("pod.volumes is for"));
        assert!(debug("{ env: [{ name: A }, { name: A }] }").unwrap_err().contains("two environment variables"));
        // A variable without a value is an empty one, as in Kubernetes.
        assert!(
            Automation::parse("name: A\nmode: pod\nimage: b\ncommand: [true]\npod: { env: [{ name: A }] }\n").is_ok()
        );
    }

    #[test]
    fn a_temporary_pod_takes_resources_and_volumes() {
        let automation = Automation::parse(
            r#"
name: Backup
appliesTo: [StatefulSet]
mode: pod
image: restic/restic:0.17.3
command: [restic, backup, /data]
pod:
  resources:
    requests: { cpu: 250m, memory: 256Mi }
    limits: { cpu: 1, memory: "{{ params.memory }}" }
  volumes:
    - mountPath: /data
      readOnly: true
      persistentVolumeClaim: "data-{{ resource.name }}-0"
    - { name: settings, mountPath: /etc/restic, configMap: restic }
    - { mountPath: /etc/keys, secret: restic-keys, subPath: repo }
    - { mountPath: /scratch, emptyDir: true }
    - { mountPath: /host/log, hostPath: /var/log }
params:
  - { name: memory, default: 1Gi }
"#,
        )
        .unwrap();
        assert_eq!(Automation::parse(&automation.to_yaml()).unwrap(), automation, "written and read, the same");
        let options = automation.pod_options.as_ref().unwrap();
        assert_eq!(options.resources.as_ref().unwrap().limits["cpu"], "1", "a number is text all the same");
        let names: Vec<String> = options.volumes.iter().enumerate().map(|(at, volume)| volume.name_at(at)).collect();
        assert_eq!(names, ["volume-1", "settings", "volume-3", "volume-4", "volume-5"]);

        let set = Target {
            kind: "StatefulSet".into(),
            name: "db".into(),
            namespace: Some("shop".into()),
            ..Target::default()
        };
        let values: BTreeMap<String, String> = [("memory".to_string(), "2Gi".to_string())].into();
        let plan = automation.plan(Some(&set), "lab", &values).unwrap();
        let options = plan.pod_options.as_ref().unwrap();
        assert_eq!(options.volumes[0].persistent_volume_claim.as_deref(), Some("data-db-0"));
        assert_eq!(options.resources.as_ref().unwrap().limits["memory"], "2Gi");
        assert_eq!(plan.resource.as_ref(), Some(&set), "the resource goes with the plan, for running it again");
        // A value that is only known when it runs is checked then.
        let values = [("memory".to_string(), "plenty".to_string())].into();
        let error = automation.plan(Some(&set), "lab", &values).unwrap_err();
        assert!(error.contains("pod.resources.limits.memory is \"plenty\", which is not a quantity"), "{error}");

        let wrong = |options: &str| {
            Automation::parse(&format!("name: A\nmode: pod\nimage: busybox\ncommand: [true]\npod:\n{options}"))
                .unwrap_err()
        };
        assert!(wrong("  resources: { requests: { cpu: lots } }\n").contains("which is not a quantity"));
        assert!(wrong("  resources: { limits: { '': 1 } }\n").contains("an amount without a name"));
        assert!(wrong("  resources: { reserve: {} }\n").contains("reserve"));
        assert!(wrong("  volumes: [{ mountPath: data, emptyDir: true }]\n").contains("must be a path from the root"));
        assert!(wrong("  volumes: [{ mountPath: /data }]\n").contains("volume volume-1 needs one of"));
        assert!(wrong("  volumes: [{ mountPath: /data, emptyDir: true, secret: s }]\n").contains("needs one of"));
        assert!(
            wrong("  volumes: [{ mountPath: /data, configMap: '' }]\n")
                .contains("configMap of volume volume-1 is empty")
        );
        assert!(
            wrong("  volumes: [{ mountPath: /data, hostPath: var/log }]\n").contains("hostPath of volume volume-1")
        );
        assert!(
            wrong("  volumes: [{ name: My_Data, mountPath: /data, emptyDir: true }]\n")
                .contains("not a name for a volume")
        );
        let twice = "  volumes: [{ mountPath: /data, emptyDir: true }, { mountPath: /data/, secret: s }]\n";
        assert!(wrong(twice).contains("two volumes are mounted at /data/"));
        let named =
            "  volumes: [{ name: a, mountPath: /a, emptyDir: true }, { name: a, mountPath: /b, emptyDir: true }]\n";
        assert!(wrong(named).contains("two volumes are named a"));
        assert!(wrong("  volumes: [{ emptyDir: true }]\n").contains("mountPath"));
        for (text, quantity) in
            [("2", true), ("0.5", true), ("100m", true), ("128Mi", true), ("1e3", true), ("1G", true)]
        {
            assert_eq!(is_quantity(text), quantity, "{text}");
        }
        for text in ["", "Mi", "1 Gi", "1gb", "-1", "1.2.3"] {
            assert!(!is_quantity(text), "{text}");
        }
    }

    #[test]
    fn several_resources_are_planned_each_with_its_own_defaults() {
        let automation = Automation::parse(
            r#"
name: Dump
appliesTo: [Pod]
matchLabels: { tier: db }
mode: exec
params:
  - { name: file, default: "/tmp/{{ resource.name }}.sql" }
  - { name: lines, type: number, default: "10" }
command: ["dump", "{{ params.file }}", "{{ params.lines }}"]
"#,
        )
        .unwrap();
        let pod = |name: &str, containers: &[&str]| Target {
            kind: "Pod".into(),
            name: name.into(),
            namespace: Some("shop".into()),
            labels: [("tier".to_string(), "db".to_string())].into(),
            containers: containers.iter().map(|c| c.to_string()).collect(),
        };
        let targets = [pod("db-0", &["postgres", "metrics"]), pod("db-1", &["postgres"]), pod("db-2", &[])];
        assert!(automation.applies_to_all(&targets));
        assert!(!automation.applies_to_all(&[]), "nothing selected: nothing to offer");
        let stranger = Target { kind: "Pod".into(), name: "web".into(), ..Target::default() };
        assert!(!automation.applies_to_all(&[targets[0].clone(), stranger]), "one that does not match is enough");

        // The answers are those of the first; the file was left as
        // offered, the lines were typed.
        let values: BTreeMap<String, String> = [("file", "/tmp/db-0.sql"), ("lines", "25"), ("container", "postgres")]
            .map(|(k, v)| (k.into(), v.into()))
            .into();
        let offered = ["file".to_string(), "container".to_string()].into();
        let plans = automation.plan_each(&targets, "lab", &values, &offered);
        let commands: Vec<_> = plans.iter().map(|plan| plan.as_ref().map(Plan::command_line)).collect();
        assert_eq!(commands[0], Ok("dump /tmp/db-0.sql 25".to_string()));
        assert_eq!(commands[1], Ok("dump /tmp/db-1.sql 25".to_string()), "its own default, the typed value");
        assert_eq!(plans[2], Err("the pod has no container to run in".to_string()), "one failure, said");
        assert_eq!(plans[0].as_ref().unwrap().container.as_deref(), Some("postgres"));
        assert_eq!(plans[1].as_ref().unwrap().target.as_deref(), Some("Pod shop/db-1"));

        // A typed value is the same for all.
        let plans = automation.plan_each(&targets[..2], "lab", &values, &Default::default());
        assert!(plans.iter().all(|plan| plan.as_ref().unwrap().command[1] == "/tmp/db-0.sql"));
    }

    /// The examples of the documentation are automations as written.
    #[test]
    fn the_examples_of_the_documentation_are_valid() {
        let page = include_str!("../../../docs/automations.md");
        let examples: Vec<&str> =
            page.split("```yaml\n").skip(1).map(|rest| rest.split("```").next().unwrap()).collect();
        assert_eq!(examples.len(), 9);
        for example in &examples {
            let automation = Automation::parse(example).unwrap_or_else(|error| panic!("{error}\n{example}"));
            // Each can be planned on what it applies to.
            let target = Target {
                kind: automation.applies_to.first().cloned().unwrap_or_default(),
                name: "node-1".into(),
                namespace: Some("shop".into()),
                labels: automation.match_labels.clone(),
                containers: vec!["main".into()],
            };
            let target = (!automation.is_free()).then_some(&target);
            let values = automation.inputs(target, "lab").unwrap();
            let values = values.into_iter().map(|input| (input.param.name, input.value)).collect();
            automation.plan(target, "lab", &values).unwrap_or_else(|error| panic!("{error}\n{example}"));
        }
        // The node of the resource is where its pod goes.
        let disk = Automation::parse(examples[1]).unwrap();
        let node = Target { kind: "Node".into(), name: "worker-2".into(), ..Target::default() };
        let plan = disk.plan(Some(&node), "lab", &BTreeMap::new()).unwrap();
        assert_eq!(plan.place(), "In a temporary pod of busybox:1.36 in kube-system, on node worker-2");
    }

    #[test]
    fn mistakes_are_said_when_the_file_is_read() {
        let wrong = |text: &str| Automation::parse(text).unwrap_err();
        assert!(wrong("name: A\nmode: exec\ncommand: [ls]\n").contains("appliesTo must be [Pod]"));
        assert!(wrong("name: A\nmode: pod\ncommand: [ls]\n").contains("needs an image"));
        assert!(wrong("name: A\nmode: local\ncommand: []\n").contains("needs a command"));
        assert!(wrong("name: A\nmode: local\ncommand: 'echo {{ params.x }}'\n").contains("no parameter named x"));
        assert!(wrong("name: A\nmode: local\ncommand: 'echo {{ resource.name }}'\n").contains("needs a resource"));
        assert!(wrong("name: A\nmode: local\ncommand: 'echo {{ nope }}'\n").contains("not something"));
        assert!(wrong("name: A\nmode: local\ncommand: 'echo {{ nope'\n").contains("does not close"));
        assert!(wrong("name: A\nmode: local\ncommand: ls\nparams: [{name: a b}]\n").contains("not a parameter name"));
        assert!(
            wrong("name: A\nmode: local\ncommand: ls\nparams: [{name: a}, {name: a}]\n").contains("two parameters")
        );
        assert!(wrong("name: A\nmode: local\ncommand: ls\nparams: [{name: a, type: choice}]\n").contains("no choices"));
        assert!(wrong("name: A\nmode: local\ncommand: ls\nsurprise: 1\n").contains("surprise"));
        assert!(Automation::parse(TEMPLATE).is_ok(), "the template is a valid automation");
        // Words that YAML reads as numbers or booleans are words all the same.
        let sleep = Automation::parse("name: A\nmode: local\ncommand: [sleep, 10, true, 0.5]\n").unwrap();
        assert_eq!(sleep.command, Command::Words(vec!["sleep".into(), "10".into(), "true".into(), "0.5".into()]));
    }
}
