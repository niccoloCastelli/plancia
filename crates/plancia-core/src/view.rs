//! List views as data: which columns a kind shows and how each cell is
//! read from a [`DynamicObject`]. The table widget renders any of them, so
//! a new kind needs a description here, not new view code.
//!
//! Kinds without a description get name, namespace and age, which only
//! need metadata, so their watch is metadata-only. Custom resources use the
//! printer columns their CustomResourceDefinition declares.

use std::cmp::Ordering;

use kube::api::DynamicObject;
use serde_json::Value;

use crate::discovery::ResourceKind;
use crate::object::{created, parse_time};
use crate::path::Path;

/// How a status reads, in the vocabulary every screen shares. The
/// application maps it onto the widget library's status colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    Ok,
    Progress,
    Warning,
    Error,
    Inactive,
    Unknown,
}

impl Level {
    /// How much a level asks for attention, for picking the worst of
    /// several: Error, then Warning, Unknown, Progress, Ok, Inactive.
    pub const fn severity(self) -> u8 {
        match self {
            Level::Error => 5,
            Level::Warning => 4,
            Level::Unknown => 3,
            Level::Progress => 2,
            Level::Ok => 1,
            Level::Inactive => 0,
        }
    }
}

/// The value of one table cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellValue {
    Empty,
    Text(String),
    Number(i64),
    /// A moment in Unix seconds, shown as the time since then.
    Time(i64),
    Status {
        label: String,
        level: Level,
    },
}

impl CellValue {
    /// The text to match a filter against; empty for times.
    pub fn text(&self) -> String {
        match self {
            CellValue::Empty | CellValue::Time(_) => String::new(),
            CellValue::Text(text) => text.clone(),
            CellValue::Number(number) => number.to_string(),
            CellValue::Status { label, .. } => label.clone(),
        }
    }

    /// Ascending order: numbers by value, times by age (youngest first),
    /// a status by how much it asks for attention (the worst first) and
    /// then by its word, text without regard to case; empty cells last.
    /// Values of different kinds, which one column rarely mixes, keep
    /// one order too: numbers, times, statuses, then text.
    pub fn sort_cmp(&self, other: &CellValue) -> Ordering {
        use CellValue::*;
        let words = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b));
        let rank = |value: &CellValue| match value {
            Number(_) => 0,
            Time(_) => 1,
            Status { .. } => 2,
            Text(_) => 3,
            Empty => 4,
        };
        match (self, other) {
            (Number(a), Number(b)) => a.cmp(b),
            (Time(a), Time(b)) => b.cmp(a),
            (Status { label: a, level: at }, Status { label: b, level: bt }) => {
                bt.severity().cmp(&at.severity()).then_with(|| words(a, b))
            }
            (Text(a), Text(b)) => words(a, b),
            (a, b) => rank(a).cmp(&rank(b)),
        }
    }
}

/// A width hint for a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    /// Counts and short words.
    Small,
    Medium,
    Large,
    /// Takes the remaining width; names.
    Fill,
}

/// How a raw JSON value becomes a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Text,
    /// An RFC 3339 timestamp, shown as an age.
    Time,
    /// The number of entries of a map or list.
    Count,
}

/// Where a cell's value comes from.
#[derive(Debug, Clone)]
pub enum Source {
    Name,
    Namespace,
    Age,
    /// A path into `metadata`, e.g. a label.
    Meta(Path, Format),
    /// A path into the rest of the object (`spec`, `status`, ...).
    Field(Path, Format),
    /// Anything that needs logic, e.g. a Pod's status.
    Computed(fn(&DynamicObject) -> CellValue),
    /// How the pods under the object stand. It is not read from the
    /// object: whoever holds its children fills the cell
    /// ([`crate::relation::Rollup`]).
    Rollup,
    /// How many endpoints a Service has, and how many are ready. Like the
    /// roll-up it is not read from the object: whoever holds the
    /// EndpointSlices of the Service fills the cell
    /// ([`crate::traffic::service_endpoints`]).
    Endpoints,
}

/// The title of the column that says whether a Service has endpoints.
pub const ENDPOINTS_TITLE: &str = "Endpoints";

/// The title of the column that rolls up the pods under a row.
pub const ROLLUP_TITLE: &str = "Pods";

#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub title: String,
    pub size: Size,
    pub source: Source,
    /// The column holds numbers or ages: a table sets it flush right.
    pub numeric: bool,
}

/// The built-in columns that hold a plain number.
const NUMERIC_TITLES: [&str; 14] = [
    "Count",
    "Last seen",
    "Restarts",
    "Up to date",
    "Available",
    "Desired",
    "Current",
    "Min",
    "Max",
    "Replicas",
    "Min available",
    "Max unavailable",
    "Allowed disruptions",
    "Endpoints",
];

impl ColumnDef {
    pub(crate) fn new(title: &str, size: Size, source: Source) -> Self {
        let numeric = matches!(source, Source::Age | Source::Field(_, Format::Count | Format::Time))
            || NUMERIC_TITLES.contains(&title);
        Self { title: title.to_string(), size, source, numeric }
    }

    pub(crate) fn field(title: &str, size: Size, path: &[&str]) -> Self {
        Self::new(title, size, Source::Field(Path::keys(path), Format::Text))
    }

    pub(crate) fn computed(title: &str, size: Size, f: fn(&DynamicObject) -> CellValue) -> Self {
        Self::new(title, size, Source::Computed(f))
    }

    /// How many entries a map or a list has.
    pub(crate) fn count(title: &str, path: &[&str]) -> Self {
        Self::new(title, Size::Small, Source::Field(Path::keys(path), Format::Count))
    }

    /// A moment, read by `f`, shown as the time since then.
    pub(crate) fn moment(title: &str, f: fn(&DynamicObject) -> CellValue) -> Self {
        Self::computed(title, Size::Small, f).numeric()
    }

    /// The column holds numbers: it is set flush right.
    pub(crate) fn numeric(mut self) -> Self {
        self.numeric = true;
        self
    }
}

/// A column a CustomResourceDefinition declares for its kind
/// (`additionalPrinterColumns`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrinterColumn {
    pub name: String,
    pub json_path: String,
    /// `string`, `integer`, `number`, `boolean` or `date`.
    pub kind: String,
    /// Columns with a priority above 0 are for wide output only.
    pub priority: i64,
}

/// The printer columns of version `version` in a CustomResourceDefinition.
pub fn printer_columns(crd: &DynamicObject, version: &str) -> Vec<PrinterColumn> {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    crd.data
        .pointer("/spec/versions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|v| v.get("name").and_then(Value::as_str) == Some(version))
        .flat_map(|v| v.get("additionalPrinterColumns").and_then(Value::as_array).into_iter().flatten())
        .map(|c| PrinterColumn {
            name: text(c, "name"),
            json_path: text(c, "jsonPath"),
            kind: text(c, "type"),
            priority: c.get("priority").and_then(Value::as_i64).unwrap_or(0),
        })
        .collect()
}

/// The list view of one kind.
#[derive(Debug, Clone)]
pub struct ListView {
    pub columns: Vec<ColumnDef>,
    /// Every column reads metadata only, so the list can use a
    /// metadata-only watch.
    pub metadata_only: bool,
    /// The status column that also says what is wrong with the pods under
    /// a row, for the kinds whose status is about their pods anyway (a
    /// Deployment): they need no column of their own for the roll-up.
    pub problems_in: Option<usize>,
    /// The column a list of this kind is sorted by until the user sorts
    /// it: events, by when they were last seen.
    pub default_sort: Option<usize>,
}

impl ListView {
    /// The view of `kind`. `printer` are the columns its
    /// CustomResourceDefinition declares; empty for built-in kinds.
    pub fn for_kind(kind: &ResourceKind, printer: &[PrinterColumn]) -> Self {
        let mut columns = vec![ColumnDef::new("Name", Size::Fill, Source::Name)];
        if kind.namespaced {
            columns.push(ColumnDef::new("Namespace", Size::Large, Source::Namespace));
        }
        let mut has_age = false;
        match builtin(kind) {
            Some(specific) => columns.extend(specific),
            None => {
                for column in printer.iter().filter(|c| c.priority == 0) {
                    let Some(path) = Path::parse(&column.json_path) else { continue };
                    let format = if column.kind == "date" { Format::Time } else { Format::Text };
                    let size = if column.kind == "string" { Size::Medium } else { Size::Small };
                    let keys: Vec<&str> = path
                        .0
                        .iter()
                        .map(|s| if let crate::path::Step::Key(k) = s { k.as_str() } else { "" })
                        .collect();
                    let source = match keys.as_slice() {
                        ["metadata", "creationTimestamp"] => {
                            has_age = true;
                            Source::Age
                        }
                        ["metadata", "name"] | ["metadata", "namespace"] => continue,
                        ["metadata", ..] => Source::Meta(Path(path.0[1..].to_vec()), format),
                        _ => Source::Field(path, format),
                    };
                    let mut def = ColumnDef::new(&column.name, size, source);
                    def.numeric = matches!(column.kind.as_str(), "integer" | "number" | "date");
                    columns.push(def);
                }
            }
        }
        // A workload's status is about its pods: a problem of theirs shows
        // there. Other kinds that roll pods up get a column for it.
        let workload = matches!(
            (kind.group.as_str(), kind.kind.as_str()),
            ("apps", "Deployment" | "StatefulSet" | "DaemonSet") | ("batch", "Job")
        );
        let problems_in = columns.iter().position(|c| c.title == "Status").filter(|_| workload);
        if crate::relation::rolls_up(kind) && problems_in.is_none() {
            columns.push(ColumnDef::new(ROLLUP_TITLE, Size::Medium, Source::Rollup));
        }
        // An event is as old as its last occurrence, which it has a column for.
        let is_event = kind.kind == "Event" && matches!(kind.group.as_str(), "" | "events.k8s.io");
        if !has_age && !is_event {
            columns.push(ColumnDef::new("Age", Size::Small, Source::Age));
        }
        // Finding the children of a row may read its spec too.
        let metadata_only = !crate::relation::reads_spec(kind)
            && columns.iter().all(|c| {
                matches!(c.source, Source::Name | Source::Namespace | Source::Age | Source::Meta(..) | Source::Rollup)
            });
        let default_sort = columns.iter().position(|c| c.title == "Last seen");
        Self { columns, metadata_only, problems_in, default_sort }
    }

    /// The index of the column that rolls up the pods under a row.
    pub fn rollup_column(&self) -> Option<usize> {
        self.columns.iter().position(|column| matches!(column.source, Source::Rollup))
    }

    /// The index of the column that says whether a Service has endpoints.
    pub fn endpoints_column(&self) -> Option<usize> {
        self.columns.iter().position(|column| matches!(column.source, Source::Endpoints))
    }

    /// The cells of `object`, an object of this view's kind, as a row
    /// under the columns of `parent`: each column of the parent shows the
    /// column of the same title here, and stays empty without one. This is
    /// what lets a child of another kind sit in its parent's table.
    pub fn cells_under(&self, parent: &ListView, object: &DynamicObject) -> Vec<CellValue> {
        let own = self.cells(object);
        parent
            .columns
            .iter()
            .map(|column| {
                let at = self.columns.iter().position(|c| c.title == column.title);
                at.map_or(CellValue::Empty, |at| own[at].clone())
            })
            .collect()
    }

    /// The cells of one row, in column order.
    pub fn cells(&self, object: &DynamicObject) -> Vec<CellValue> {
        let mut metadata = None;
        self.columns
            .iter()
            .map(|column| match &column.source {
                Source::Name => CellValue::Text(object.metadata.name.clone().unwrap_or_default()),
                Source::Namespace => object.metadata.namespace.clone().map_or(CellValue::Empty, CellValue::Text),
                Source::Age => created(object).map_or(CellValue::Empty, CellValue::Time),
                Source::Meta(path, format) => {
                    let metadata =
                        metadata.get_or_insert_with(|| serde_json::to_value(&object.metadata).unwrap_or(Value::Null));
                    cell(path.get(metadata), *format)
                }
                Source::Field(path, format) => cell(path.get(&object.data), *format),
                Source::Computed(f) => f(object),
                Source::Rollup | Source::Endpoints => CellValue::Empty,
            })
            .collect()
    }
}

fn cell(value: Option<&Value>, format: Format) -> CellValue {
    let Some(value) = value else { return CellValue::Empty };
    match (format, value) {
        (_, Value::Null) => CellValue::Empty,
        (Format::Count, Value::Object(map)) => CellValue::Number(map.len() as i64),
        (Format::Count, Value::Array(list)) => CellValue::Number(list.len() as i64),
        (Format::Count, _) => CellValue::Empty,
        (Format::Time, Value::String(text)) => parse_time(text).map_or(CellValue::Empty, CellValue::Time),
        (_, Value::String(text)) if text.is_empty() => CellValue::Empty,
        (_, Value::String(text)) => CellValue::Text(text.clone()),
        (_, Value::Number(number)) => match number.as_i64() {
            Some(integer) => CellValue::Number(integer),
            None => CellValue::Text(number.to_string()),
        },
        (_, Value::Bool(flag)) => CellValue::Text(flag.to_string()),
        (_, Value::Array(list)) => {
            let parts: Vec<String> = list
                .iter()
                .map(|item| match item {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
                .collect();
            if parts.is_empty() { CellValue::Empty } else { CellValue::Text(parts.join(", ")) }
        }
        (_, other @ Value::Object(_)) => CellValue::Text(other.to_string()),
    }
}

fn int(object: &DynamicObject, pointer: &str) -> i64 {
    object.data.pointer(pointer).and_then(Value::as_i64).unwrap_or(0)
}

fn string<'a>(object: &'a DynamicObject, pointer: &str) -> &'a str {
    object.data.pointer(pointer).and_then(Value::as_str).unwrap_or_default()
}

fn list<'a>(object: &'a DynamicObject, pointer: &str) -> impl Iterator<Item = &'a Value> {
    object.data.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

fn status(label: impl Into<String>, level: Level) -> CellValue {
    CellValue::Status { label: label.into(), level }
}

fn text_or_empty(text: String) -> CellValue {
    if text.is_empty() { CellValue::Empty } else { CellValue::Text(text) }
}

/// The columns between Name/Namespace and Age for the kinds Plancia knows.
fn builtin(kind: &ResourceKind) -> Option<Vec<ColumnDef>> {
    use Size::*;
    let field = ColumnDef::field;
    let computed = ColumnDef::computed;
    let count =
        |title: &str, path: &[&str]| ColumnDef::new(title, Small, Source::Field(Path::keys(path), Format::Count));
    let time = |title: &str, path: &[&str]| ColumnDef::new(title, Small, Source::Field(Path::keys(path), Format::Time));
    let columns = match (kind.group.as_str(), kind.kind.as_str()) {
        ("", "Pod") => vec![
            computed("Ready", Small, pod_ready),
            computed("Status", Medium, pod_status),
            computed("Restarts", Small, pod_restarts),
            field("Node", Large, &["spec", "nodeName"]),
            field("IP", Medium, &["status", "podIP"]),
        ],
        ("", "Node") => vec![
            computed("Status", Medium, node_status),
            computed("Roles", Medium, node_roles),
            field("Version", Medium, &["status", "nodeInfo", "kubeletVersion"]),
            computed("Internal IP", Medium, node_internal_ip),
        ],
        ("", "Namespace") => vec![computed("Status", Medium, namespace_status)],
        ("", "Service") => vec![
            field("Type", Medium, &["spec", "type"]),
            // A state, not a count: it is set like one. Early in the
            // row, so that a Service without endpoints shows in a
            // narrow window too.
            ColumnDef { numeric: false, ..ColumnDef::new(ENDPOINTS_TITLE, Medium, Source::Endpoints) },
            field("Cluster IP", Medium, &["spec", "clusterIP"]),
            computed("Ports", Large, service_ports),
        ],
        ("", "ConfigMap") => vec![count("Data", &["data"])],
        ("", "Secret") => vec![field("Type", Large, &["type"]), count("Data", &["data"])],
        ("", "ServiceAccount") => vec![count("Secrets", &["secrets"])],
        ("", "PersistentVolumeClaim") => vec![
            computed("Status", Medium, phase_status),
            field("Volume", Large, &["spec", "volumeName"]),
            field("Capacity", Small, &["status", "capacity", "storage"]),
            field("Storage class", Medium, &["spec", "storageClassName"]),
        ],
        ("", "PersistentVolume") => vec![
            field("Capacity", Small, &["spec", "capacity", "storage"]),
            computed("Status", Medium, phase_status),
            computed("Claim", Large, pv_claim),
            field("Storage class", Medium, &["spec", "storageClassName"]),
        ],
        ("", "Event") | ("events.k8s.io", "Event") => vec![
            computed("Type", Small, event_type),
            field("Reason", Medium, &["reason"]),
            computed("Object", Large, event_object),
            computed("Message", Fill, event_message),
            computed("Count", Small, |event| CellValue::Number(event_count(event))),
            computed("Last seen", Small, |event| event_last_seen(event).map_or(CellValue::Empty, CellValue::Time)),
        ],
        ("apps", "Deployment") => vec![
            computed("Ready", Small, |o| ratio(int(o, "/status/readyReplicas"), int(o, "/spec/replicas"))),
            field("Up to date", Small, &["status", "updatedReplicas"]),
            field("Available", Small, &["status", "availableReplicas"]),
            computed("Status", Medium, |o| workload_status(int(o, "/status/readyReplicas"), int(o, "/spec/replicas"))),
        ],
        ("apps", "StatefulSet") => vec![
            computed("Ready", Small, |o| ratio(int(o, "/status/readyReplicas"), int(o, "/spec/replicas"))),
            computed("Status", Medium, |o| workload_status(int(o, "/status/readyReplicas"), int(o, "/spec/replicas"))),
        ],
        ("apps", "ReplicaSet") => vec![
            field("Desired", Small, &["spec", "replicas"]),
            field("Current", Small, &["status", "replicas"]),
            field("Ready", Small, &["status", "readyReplicas"]),
        ],
        ("apps", "DaemonSet") => vec![
            field("Desired", Small, &["status", "desiredNumberScheduled"]),
            field("Current", Small, &["status", "currentNumberScheduled"]),
            field("Ready", Small, &["status", "numberReady"]),
            computed("Status", Medium, |o| {
                workload_status(int(o, "/status/numberReady"), int(o, "/status/desiredNumberScheduled"))
            }),
        ],
        ("batch", "Job") => vec![
            computed("Completions", Small, |o| {
                ratio(
                    int(o, "/status/succeeded"),
                    o.data.pointer("/spec/completions").and_then(Value::as_i64).unwrap_or(1),
                )
            }),
            computed("Status", Medium, job_status),
        ],
        ("batch", "CronJob") => vec![
            field("Schedule", Medium, &["spec", "schedule"]),
            field("Suspend", Small, &["spec", "suspend"]),
            count("Active", &["status", "active"]),
            time("Last schedule", &["status", "lastScheduleTime"]),
        ],
        ("networking.k8s.io", "Ingress") => {
            vec![field("Class", Medium, &["spec", "ingressClassName"]), computed("Hosts", Large, ingress_hosts)]
        }
        ("networking.k8s.io", "IngressClass") => vec![field("Controller", Large, &["spec", "controller"])],
        ("discovery.k8s.io", "EndpointSlice") => {
            vec![field("Address type", Medium, &["addressType"]), count("Endpoints", &["endpoints"])]
        }
        ("storage.k8s.io", "StorageClass") => {
            vec![field("Provisioner", Large, &["provisioner"]), field("Reclaim policy", Medium, &["reclaimPolicy"])]
        }
        ("policy", "PodDisruptionBudget") => vec![
            field("Min available", Small, &["spec", "minAvailable"]),
            field("Max unavailable", Small, &["spec", "maxUnavailable"]),
            field("Allowed disruptions", Small, &["status", "disruptionsAllowed"]),
        ],
        ("rbac.authorization.k8s.io", "RoleBinding" | "ClusterRoleBinding") => vec![
            computed("Role", Large, |o| {
                text_or_empty(
                    [string(o, "/roleRef/kind"), string(o, "/roleRef/name")]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join("/"),
                )
            }),
            count("Subjects", &["subjects"]),
        ],
        ("coordination.k8s.io", "Lease") => vec![field("Holder", Large, &["spec", "holderIdentity"])],
        // The kinds of the integrations describe their own lists.
        _ => {
            return crate::flux::columns(kind)
                .or_else(|| crate::certs::columns(kind))
                .or_else(|| crate::gateway::columns(kind))
                .or_else(|| crate::autoscale::columns(kind));
        }
    };
    Some(columns)
}

fn ratio(ready: i64, total: i64) -> CellValue {
    CellValue::Text(format!("{ready}/{total}"))
}

fn workload_status(ready: i64, desired: i64) -> CellValue {
    if desired == 0 {
        status("Scaled to zero", Level::Inactive)
    } else if ready >= desired {
        status("Ready", Level::Ok)
    } else {
        status("Progressing", Level::Progress)
    }
}

fn pod_ready(pod: &DynamicObject) -> CellValue {
    let total = list(pod, "/spec/containers").count();
    let ready = list(pod, "/status/containerStatuses").filter(|c| c["ready"] == true).count();
    ratio(ready as i64, total as i64)
}

fn pod_restarts(pod: &DynamicObject) -> CellValue {
    let sum = |pointer| list(pod, pointer).filter_map(|c| c["restartCount"].as_i64()).sum::<i64>();
    CellValue::Number(sum("/status/containerStatuses") + sum("/status/initContainerStatuses"))
}

/// A Pod's status as `kubectl get pods` words it: the phase, refined by
/// what its containers are waiting on or died of.
pub fn pod_status(pod: &DynamicObject) -> CellValue {
    let phase = string(pod, "/status/phase");
    let mut reason = match string(pod, "/status/reason") {
        "" => phase.to_string(),
        other => other.to_string(),
    };
    let terminated_as = |state: &Value| -> Option<String> {
        let terminated = state.get("terminated")?;
        match terminated["reason"].as_str().filter(|r| !r.is_empty()) {
            Some(reason) => Some(reason.to_string()),
            None => match terminated["signal"].as_i64().filter(|s| *s != 0) {
                Some(signal) => Some(format!("Signal:{signal}")),
                None => Some(format!("ExitCode:{}", terminated["exitCode"].as_i64().unwrap_or(0))),
            },
        }
    };

    let init_total = list(pod, "/spec/initContainers").count();
    let mut initializing = false;
    for (index, container) in list(pod, "/status/initContainerStatuses").enumerate() {
        let state = &container["state"];
        let finished = state["terminated"]["exitCode"].as_i64() == Some(0);
        // A sidecar (restartable init container) that has started is done initialising.
        let started_sidecar = container["started"] == true && state.get("running").is_some();
        if finished || started_sidecar {
            continue;
        }
        reason = if let Some(died) = terminated_as(state) {
            format!("Init:{died}")
        } else {
            match state["waiting"]["reason"].as_str().filter(|r| !r.is_empty() && *r != "PodInitializing") {
                Some(waiting) => format!("Init:{waiting}"),
                None => format!("Init:{index}/{init_total}"),
            }
        };
        initializing = true;
        break;
    }

    let containers: Vec<&Value> = list(pod, "/status/containerStatuses").collect();
    let all_ready = !containers.is_empty() && containers.iter().all(|c| c["ready"] == true);
    if !initializing {
        let mut has_running = false;
        for container in containers.iter().rev() {
            let state = &container["state"];
            if let Some(waiting) = state["waiting"]["reason"].as_str().filter(|r| !r.is_empty()) {
                reason = waiting.to_string();
            } else if let Some(died) = terminated_as(state) {
                reason = died;
            } else if container["ready"] == true && state.get("running").is_some() {
                has_running = true;
            }
        }
        if reason == "Completed" && has_running {
            reason = if all_ready { "Running".to_string() } else { "NotReady".to_string() };
        }
    }
    if pod.metadata.deletion_timestamp.is_some() {
        reason = if string(pod, "/status/reason") == "NodeLost" { "Unknown" } else { "Terminating" }.to_string();
    }

    let level = match reason.as_str() {
        "Running" if all_ready => Level::Ok,
        "Running" | "NotReady" => Level::Warning,
        "Completed" | "Succeeded" => Level::Inactive,
        "Pending" | "ContainerCreating" | "PodInitializing" | "Terminating" => Level::Progress,
        "Unknown" | "" => Level::Unknown,
        other if other.starts_with("Init:") && other[5..].starts_with(|c: char| c.is_ascii_digit()) => Level::Progress,
        _ => Level::Error,
    };
    status(if reason.is_empty() { "Unknown".to_string() } else { reason }, level)
}

fn node_status(node: &DynamicObject) -> CellValue {
    let ready = list(node, "/status/conditions").find(|c| c["type"] == "Ready").and_then(|c| c["status"].as_str());
    let cordoned = node.data.pointer("/spec/unschedulable") == Some(&Value::Bool(true));
    let (label, level) = match ready {
        Some("True") => ("Ready", Level::Ok),
        Some("False") => ("NotReady", Level::Error),
        _ => ("Unknown", Level::Unknown),
    };
    if cordoned {
        status(format!("{label}, SchedulingDisabled"), if level == Level::Ok { Level::Warning } else { level })
    } else {
        status(label, level)
    }
}

fn node_roles(node: &DynamicObject) -> CellValue {
    let roles: Vec<&str> = node
        .metadata
        .labels
        .iter()
        .flatten()
        .filter_map(|(key, _)| key.strip_prefix("node-role.kubernetes.io/"))
        .filter(|role| !role.is_empty())
        .collect();
    text_or_empty(roles.join(", "))
}

fn node_internal_ip(node: &DynamicObject) -> CellValue {
    let address =
        list(node, "/status/addresses").find(|a| a["type"] == "InternalIP").and_then(|a| a["address"].as_str());
    text_or_empty(address.unwrap_or_default().to_string())
}

fn namespace_status(namespace: &DynamicObject) -> CellValue {
    match string(namespace, "/status/phase") {
        "Active" => status("Active", Level::Ok),
        "Terminating" => status("Terminating", Level::Progress),
        "" => status("Unknown", Level::Unknown),
        other => status(other, Level::Unknown),
    }
}

fn phase_status(object: &DynamicObject) -> CellValue {
    match string(object, "/status/phase") {
        phase @ ("Bound" | "Available") => status(phase, Level::Ok),
        phase @ "Pending" => status(phase, Level::Progress),
        phase @ "Released" => status(phase, Level::Inactive),
        phase @ ("Lost" | "Failed") => status(phase, Level::Error),
        "" => CellValue::Empty,
        other => status(other, Level::Unknown),
    }
}

fn pv_claim(volume: &DynamicObject) -> CellValue {
    match (string(volume, "/spec/claimRef/namespace"), string(volume, "/spec/claimRef/name")) {
        (_, "") => CellValue::Empty,
        ("", name) => CellValue::Text(name.to_string()),
        (namespace, name) => CellValue::Text(format!("{namespace}/{name}")),
    }
}

fn service_ports(service: &DynamicObject) -> CellValue {
    let ports: Vec<String> = list(service, "/spec/ports")
        .map(|p| {
            let protocol = p["protocol"].as_str().unwrap_or("TCP");
            match (p["port"].as_i64(), p["nodePort"].as_i64()) {
                (Some(port), Some(node)) => format!("{port}:{node}/{protocol}"),
                (Some(port), None) => format!("{port}/{protocol}"),
                _ => protocol.to_string(),
            }
        })
        .collect();
    text_or_empty(ports.join(", "))
}

fn ingress_hosts(ingress: &DynamicObject) -> CellValue {
    let hosts: Vec<&str> = list(ingress, "/spec/rules").filter_map(|r| r["host"].as_str()).collect();
    text_or_empty(hosts.join(", "))
}

fn job_status(job: &DynamicObject) -> CellValue {
    let has = |kind: &str| list(job, "/status/conditions").any(|c| c["type"] == kind && c["status"] == "True");
    if has("Failed") {
        status("Failed", Level::Error)
    } else if has("Complete") {
        status("Complete", Level::Inactive)
    } else if has("Suspended") {
        status("Suspended", Level::Inactive)
    } else {
        status("Running", Level::Progress)
    }
}

/// The type of an event as a status: a warning stands out.
fn event_type(event: &DynamicObject) -> CellValue {
    match string(event, "/type") {
        "" => CellValue::Empty,
        "Warning" => status("Warning", Level::Warning),
        other => status(other, Level::Inactive),
    }
}

/// How many times an event happened.
pub fn event_count(event: &DynamicObject) -> i64 {
    let count = |pointer| event.data.pointer(pointer).and_then(Value::as_i64);
    count("/series/count").or(count("/count")).or(count("/deprecatedCount")).unwrap_or(1)
}

/// When an event last happened, in Unix seconds: its newest timestamp.
pub fn event_last_seen(event: &DynamicObject) -> Option<i64> {
    ["/series/lastObservedTime", "/lastTimestamp", "/deprecatedLastTimestamp", "/eventTime"]
        .iter()
        .find_map(|pointer| event.data.pointer(pointer).and_then(Value::as_str).and_then(parse_time))
        .or_else(|| created(event))
}

fn event_object(event: &DynamicObject) -> CellValue {
    let reference = if event.data.get("regarding").is_some() { "/regarding" } else { "/involvedObject" };
    let (kind, name) = (string(event, &format!("{reference}/kind")), string(event, &format!("{reference}/name")));
    text_or_empty([kind, name].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/"))
}

fn event_message(event: &DynamicObject) -> CellValue {
    let message = match string(event, "/message") {
        "" => string(event, "/note"),
        message => message,
    };
    text_or_empty(message.lines().next().unwrap_or_default().to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(value: Value) -> DynamicObject {
        serde_json::from_value(value).unwrap()
    }

    fn pod(status: Value) -> DynamicObject {
        object(json!({
            "metadata": {"name": "p", "namespace": "n"},
            "spec": {"containers": [{"name": "a"}, {"name": "b"}], "initContainers": [{"name": "i"}]},
            "status": status,
        }))
    }

    fn label_and_level(cell: CellValue) -> (String, Level) {
        match cell {
            CellValue::Status { label, level } => (label, level),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn pod_status_follows_kubectl() {
        let running = json!({"state": {"running": {}}, "ready": true, "restartCount": 2});
        let cases = [
            (json!({"phase": "Running", "containerStatuses": [running, running]}), "Running", Level::Ok),
            (
                json!({"phase": "Running", "containerStatuses": [running,
                    {"state": {"running": {}}, "ready": false}]}),
                "Running",
                Level::Warning,
            ),
            (
                json!({"phase": "Running", "containerStatuses": [running,
                    {"state": {"waiting": {"reason": "CrashLoopBackOff"}}, "ready": false, "restartCount": 7}]}),
                "CrashLoopBackOff",
                Level::Error,
            ),
            (
                json!({"phase": "Running", "containerStatuses": [
                    {"state": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}, "ready": false}]}),
                "OOMKilled",
                Level::Error,
            ),
            (
                json!({"phase": "Failed", "containerStatuses": [
                    {"state": {"terminated": {"exitCode": 3}}, "ready": false}]}),
                "ExitCode:3",
                Level::Error,
            ),
            (json!({"phase": "Pending"}), "Pending", Level::Progress),
            (
                json!({"phase": "Pending", "containerStatuses": [
                    {"state": {"waiting": {"reason": "ContainerCreating"}}, "ready": false}]}),
                "ContainerCreating",
                Level::Progress,
            ),
            (
                json!({"phase": "Pending", "initContainerStatuses": [
                    {"state": {"running": {}}, "ready": false}]}),
                "Init:0/1",
                Level::Progress,
            ),
            (
                json!({"phase": "Pending", "initContainerStatuses": [
                    {"state": {"waiting": {"reason": "ImagePullBackOff"}}, "ready": false}]}),
                "Init:ImagePullBackOff",
                Level::Error,
            ),
            (
                json!({"phase": "Succeeded", "containerStatuses": [
                    {"state": {"terminated": {"reason": "Completed", "exitCode": 0}}, "ready": false}]}),
                "Completed",
                Level::Inactive,
            ),
            (json!({"phase": "Failed", "reason": "Evicted"}), "Evicted", Level::Error),
            (json!({}), "Unknown", Level::Unknown),
        ];
        for (status, label, level) in cases {
            assert_eq!(label_and_level(pod_status(&pod(status.clone()))), (label.to_string(), level), "{status}");
        }

        let mut deleting = pod(json!({"phase": "Running"}));
        deleting.metadata.deletion_timestamp =
            Some(k8s_openapi::apimachinery::pkg::apis::meta::v1::Time("2026-12-01T00:00:00Z".parse().unwrap()));
        assert_eq!(label_and_level(pod_status(&deleting)), ("Terminating".to_string(), Level::Progress));
    }

    #[test]
    fn pod_row_has_ready_restarts_and_node() {
        let kind = ResourceKind::new("", "v1", "Pod", "pods", true);
        let view = ListView::for_kind(&kind, &[]);
        assert!(!view.metadata_only);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Namespace", "Ready", "Status", "Restarts", "Node", "IP", "Age"]);
        let numeric: Vec<&str> = view.columns.iter().filter(|c| c.numeric).map(|c| c.title.as_str()).collect();
        assert_eq!(numeric, ["Restarts", "Age"]);

        let mut pod = pod(json!({
            "phase": "Running", "podIP": "10.0.0.7",
            "containerStatuses": [
                {"state": {"running": {}}, "ready": true, "restartCount": 2},
                {"state": {"running": {}}, "ready": false, "restartCount": 1},
            ],
            "initContainerStatuses": [{"state": {"terminated": {"exitCode": 0}}, "restartCount": 4}],
        }));
        pod.data["spec"]["nodeName"] = json!("node-1");
        let cells = view.cells(&pod);
        assert_eq!(cells[0], CellValue::Text("p".into()));
        assert_eq!(cells[1], CellValue::Text("n".into()));
        assert_eq!(cells[2], CellValue::Text("1/2".into()));
        assert_eq!(cells[4], CellValue::Number(7));
        assert_eq!(cells[5], CellValue::Text("node-1".into()));
        assert_eq!(cells[6], CellValue::Text("10.0.0.7".into()));
        assert_eq!(cells[7], CellValue::Empty, "no creation timestamp");
    }

    #[test]
    fn unknown_kinds_need_metadata_only() {
        let kind = ResourceKind::new("example.test", "v1", "Gadget", "gadgets", false);
        let view = ListView::for_kind(&kind, &[]);
        assert!(view.metadata_only);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Age"]);
    }

    #[test]
    fn custom_resources_use_their_printer_columns() {
        let crd = object(json!({
            "metadata": {"name": "widgets.example.test"},
            "spec": {"versions": [
                {"name": "v1alpha1", "additionalPrinterColumns": [{"name": "Old", "jsonPath": ".spec.old", "type": "string"}]},
                {"name": "v1", "additionalPrinterColumns": [
                    {"name": "Size", "jsonPath": ".spec.size", "type": "integer"},
                    {"name": "Ready", "jsonPath": ".status.conditions[?(@.type==\"Ready\")].status", "type": "string"},
                    {"name": "Team", "jsonPath": ".metadata.labels.team", "type": "string"},
                    {"name": "Synced", "jsonPath": ".status.syncedAt", "type": "date"},
                    {"name": "Wide", "jsonPath": ".spec.wide", "type": "string", "priority": 1},
                    {"name": "Bad", "jsonPath": ".spec.items[*].name", "type": "string"},
                    {"name": "Age", "jsonPath": ".metadata.creationTimestamp", "type": "date"},
                ]},
            ]},
        }));
        let columns = printer_columns(&crd, "v1");
        assert_eq!(columns.len(), 7);
        let kind = ResourceKind::new("example.test", "v1", "Widget", "widgets", true);
        let view = ListView::for_kind(&kind, &columns);
        assert!(!view.metadata_only);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Namespace", "Size", "Ready", "Team", "Synced", "Age"]);
        let numeric: Vec<&str> = view.columns.iter().filter(|c| c.numeric).map(|c| c.title.as_str()).collect();
        assert_eq!(numeric, ["Size", "Synced", "Age"], "integer and date printer columns");

        let widget = object(json!({
            "metadata": {"name": "w", "namespace": "n", "labels": {"team": "blue"},
                         "creationTimestamp": "2026-12-01T10:00:00Z"},
            "spec": {"size": 3},
            "status": {"syncedAt": "2026-12-02T10:00:00Z", "conditions": [{"type": "Ready", "status": "True"}]},
        }));
        let cells = view.cells(&widget);
        assert_eq!(cells[2], CellValue::Number(3));
        assert_eq!(cells[3], CellValue::Text("True".into()));
        assert_eq!(cells[4], CellValue::Text("blue".into()));
        assert_eq!(cells[5], CellValue::Time(parse_time("2026-12-02T10:00:00Z").unwrap()));
        assert_eq!(cells[6], CellValue::Time(parse_time("2026-12-01T10:00:00Z").unwrap()));

        // Printer columns that read metadata alone keep the watch light.
        let meta_only = ListView::for_kind(&kind, &columns[2..3]);
        assert!(meta_only.metadata_only);
    }

    #[test]
    fn workloads_nodes_and_services_have_their_columns() {
        let deployment = object(json!({
            "metadata": {"name": "web"}, "spec": {"replicas": 3},
            "status": {"readyReplicas": 2, "updatedReplicas": 3, "availableReplicas": 2},
        }));
        let view = ListView::for_kind(&ResourceKind::new("apps", "v1", "Deployment", "deployments", true), &[]);
        let cells = view.cells(&deployment);
        assert_eq!(cells[2], CellValue::Text("2/3".into()));
        assert_eq!(cells[3], CellValue::Number(3));
        assert_eq!(label_and_level(cells[5].clone()), ("Progressing".to_string(), Level::Progress));

        let node = object(json!({
            "metadata": {"name": "n1", "labels": {"node-role.kubernetes.io/control-plane": "", "x": "y"}},
            "spec": {"unschedulable": true},
            "status": {
                "conditions": [{"type": "Ready", "status": "True"}],
                "addresses": [{"type": "Hostname", "address": "n1"}, {"type": "InternalIP", "address": "10.1.1.1"}],
                "nodeInfo": {"kubeletVersion": "v1.36.5"},
            },
        }));
        let view = ListView::for_kind(&ResourceKind::new("", "v1", "Node", "nodes", false), &[]);
        let cells = view.cells(&node);
        assert_eq!(label_and_level(cells[1].clone()), ("Ready, SchedulingDisabled".to_string(), Level::Warning));
        assert_eq!(cells[2], CellValue::Text("control-plane".into()));
        assert_eq!(cells[3], CellValue::Text("v1.36.5".into()));
        assert_eq!(cells[4], CellValue::Text("10.1.1.1".into()));

        let service = object(json!({
            "metadata": {"name": "svc"},
            "spec": {"type": "NodePort", "clusterIP": "10.43.0.1",
                     "ports": [{"port": 80, "protocol": "TCP", "nodePort": 30080}, {"port": 53, "protocol": "UDP"}]},
        }));
        let view = ListView::for_kind(&ResourceKind::new("", "v1", "Service", "services", true), &[]);
        assert_eq!(view.cells(&service)[5], CellValue::Text("80:30080/TCP, 53/UDP".into()));
        assert_eq!(view.endpoints_column(), Some(3));
    }

    #[test]
    fn cells_sort_by_meaning() {
        let mut cells = [
            CellValue::Empty,
            CellValue::Number(10),
            CellValue::Number(9),
            CellValue::Text("beta".into()),
            CellValue::Text("Alpha".into()),
        ];
        cells.sort_by(CellValue::sort_cmp);
        assert_eq!(cells[..2], [CellValue::Number(9), CellValue::Number(10)]);
        assert_eq!(cells[4], CellValue::Empty);
        assert_eq!(CellValue::Text("Alpha".into()).sort_cmp(&CellValue::Text("beta".into())), Ordering::Less);
        // Ascending age: the youngest object (largest timestamp) first.
        assert_eq!(CellValue::Time(200).sort_cmp(&CellValue::Time(100)), Ordering::Less);
    }
}
