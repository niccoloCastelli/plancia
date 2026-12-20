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

/// What kind of value a parameter takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamType {
    #[default]
    String,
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
                format!("In a temporary pod of {} in {namespace}", self.image.as_deref().unwrap_or_default())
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
                return Err(format!(
                    "mode {} runs in a pod: appliesTo must be [Pod]",
                    if self.mode == Mode::Exec { "exec" } else { "debug" }
                ));
            }
            Mode::Pod | Mode::Debug if self.image.as_deref().is_none_or(|image| image.trim().is_empty()) => {
                return Err("this mode starts a container: it needs an image".to_string());
            }
            _ => {}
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
        command.iter().chain(&self.image).chain(&self.container).chain(&self.namespace)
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
        Ok(Plan {
            automation: self.name.clone(),
            context: context.to_string(),
            mode: self.mode,
            command,
            interactive: self.interactive,
            namespace,
            pod: in_pod.then(|| target.map(|target| target.name.clone())).flatten(),
            container: container.filter(|_| in_pod),
            image: render(&self.image)?.filter(|_| matches!(self.mode, Mode::Pod | Mode::Debug)),
            target: target.map(Target::title),
            params,
            record: None,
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
