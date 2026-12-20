//! History from Prometheus: what the cluster, a node, a workload or a pod
//! used over the last day.
//!
//! Prometheus is reached in one of two ways. At an address the user gave,
//! it is asked directly. Inside the cluster it is asked through the API
//! server, which passes the request on to the Service (the same road
//! `kubectl proxy` takes), so nothing listens on this computer and the
//! access the kubeconfig gives is the access used. Only range queries
//! are sent; nothing in Prometheus is changed.
//!
//! The queries read what the kubelet's cAdvisor reports for containers
//! (`container_cpu_usage_seconds_total`, `container_memory_working_set_bytes`),
//! which every usual Prometheus set-up for Kubernetes scrapes.

use k8s_openapi::api::core::v1::Service;
use kube::api::{Api, ListParams};
use serde_json::Value;

use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, bounded, classify};

/// Where Prometheus is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// At this address, asked directly.
    Url(String),
    /// A Service of the cluster, asked through the API server.
    Service { namespace: String, name: String, port: String },
}

impl Source {
    /// Read what the user wrote: an address (`http://...`, `https://...`)
    /// or a Service as `namespace/name:port`. `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_end_matches('/');
        if text.starts_with("http://") || text.starts_with("https://") {
            return Some(Source::Url(text.to_string()));
        }
        let (namespace, rest) = text.split_once('/')?;
        let (name, port) = rest.split_once(':')?;
        let plain =
            |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c));
        (plain(namespace) && plain(name) && plain(port)).then(|| Source::Service {
            namespace: namespace.to_string(),
            name: name.to_string(),
            port: port.to_string(),
        })
    }

    /// As the user would write it.
    pub fn label(&self) -> String {
        match self {
            Source::Url(url) => url.clone(),
            Source::Service { namespace, name, port } => format!("{namespace}/{name}:{port}"),
        }
    }
}

/// What a history is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Cluster,
    Node(String),
    Pod(ObjKey),
    /// The pods of a workload, found by the names its controller gives
    /// them. `kind` is Deployment, StatefulSet, DaemonSet, ReplicaSet or Job.
    Workload {
        kind: String,
        key: ObjKey,
    },
}

impl Subject {
    /// The subject for an object of this kind, if histories are kept of it.
    pub fn of(group: &str, kind: &str, key: &ObjKey) -> Option<Self> {
        match (group, kind) {
            ("", "Node") => Some(Subject::Node(key.name.clone())),
            ("", "Pod") => Some(Subject::Pod(key.clone())),
            ("apps", "Deployment" | "StatefulSet" | "DaemonSet" | "ReplicaSet") | ("batch", "Job") => {
                Some(Subject::Workload { kind: kind.to_string(), key: key.clone() })
            }
            _ => None,
        }
    }

    /// The label matchers that select the subject's containers. A node
    /// has two sets: set-ups differ in the label that names the node.
    fn matchers(&self) -> Vec<String> {
        // A name in a matcher: backslashes and quotes escaped.
        let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
        // A name in a regular expression inside a matcher.
        let pattern = |text: &str| quoted(&text.replace('.', "[.]"));
        let namespace = |key: &ObjKey| quoted(key.namespace.as_deref().unwrap_or_default());
        match self {
            Subject::Cluster => vec![r#"container!="""#.to_string()],
            Subject::Node(name) => vec![
                format!(r#"container!="",node="{}""#, quoted(name)),
                format!(r#"container!="",instance="{}""#, quoted(name)),
            ],
            Subject::Pod(key) => {
                vec![format!(r#"container!="",namespace="{}",pod="{}""#, namespace(key), quoted(&key.name))]
            }
            Subject::Workload { kind, key } => {
                // What the controller adds to the workload's name.
                let suffix = match kind.as_str() {
                    "Deployment" => "-[a-z0-9]+-[a-z0-9]+",
                    "StatefulSet" => "-[0-9]+",
                    _ => "-[a-z0-9]+",
                };
                vec![format!(r#"container!="",namespace="{}",pod=~"{}{suffix}""#, namespace(key), pattern(&key.name))]
            }
        }
    }

    /// The queries for the subject's CPU, in cores, and memory, in bytes.
    pub fn queries(&self) -> (String, String) {
        let either = |one: &dyn Fn(&str) -> String| {
            self.matchers().iter().map(|matchers| one(matchers)).collect::<Vec<_>>().join(" or ")
        };
        (
            either(&|matchers| format!("sum(rate(container_cpu_usage_seconds_total{{{matchers}}}[5m]))")),
            either(&|matchers| format!("sum(container_memory_working_set_bytes{{{matchers}}})")),
        )
    }
}

/// Readings over time: `(seconds since 1970, value)`, the oldest first.
pub type Series = Vec<(i64, f64)>;

/// What a subject used over a stretch of time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Usage {
    /// In cores.
    pub cpu: Series,
    /// In bytes.
    pub memory: Series,
}

impl Usage {
    /// How long the readings span, in seconds.
    pub fn span(&self) -> i64 {
        let span = |series: &Series| match (series.first(), series.last()) {
            (Some(first), Some(last)) => last.0 - first.0,
            _ => 0,
        };
        span(&self.cpu).max(span(&self.memory))
    }

    pub fn is_empty(&self) -> bool {
        self.cpu.is_empty() && self.memory.is_empty()
    }
}

/// The latest and the largest reading of a series.
pub fn latest_and_peak(series: &Series) -> Option<(f64, f64)> {
    let latest = series.last()?.1;
    Some((latest, series.iter().map(|point| point.1).fold(latest, f64::max)))
}

/// A text as a part of a query string.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// The path and query of a range query, under the root of Prometheus.
pub fn range_path(query: &str, start: i64, end: i64, step: i64) -> String {
    format!("/api/v1/query_range?query={}&start={start}&end={end}&step={step}", encode(query))
}

/// The readings in the answer to a range query: the first series, which
/// is the only one of a `sum(...)`. An answer without series is an empty
/// history; an error of Prometheus is returned as it says it.
pub fn parse_range(text: &str) -> Result<Series, String> {
    let answer: Value = serde_json::from_str(text).map_err(|_| {
        let start: String = text.chars().take(80).collect();
        format!("the answer is not what Prometheus sends: {start}")
    })?;
    if answer["status"] != "success" {
        return Err(answer["error"].as_str().unwrap_or("Prometheus refused the query").to_string());
    }
    let values = answer["data"]["result"][0]["values"].as_array();
    Ok(values
        .into_iter()
        .flatten()
        .filter_map(|point| {
            let at = point[0].as_f64()? as i64;
            let value: f64 = point[1].as_str()?.parse().ok()?;
            value.is_finite().then_some((at, value))
        })
        .collect())
}

/// Names of things that are part of a Prometheus set-up without being
/// Prometheus.
const NOT_PROMETHEUS: [&str; 8] = [
    "operator",
    "exporter",
    "alertmanager",
    "pushgateway",
    "kube-state-metrics",
    "adapter",
    "blackbox",
    "thanos-ruler",
];

/// How likely a Service is to be Prometheus, and the port to ask it on.
/// `None` when it is not.
fn candidate(service: &Service) -> Option<(u8, Source)> {
    let name = service.metadata.name.as_deref()?;
    let namespace = service.metadata.namespace.as_deref()?;
    if NOT_PROMETHEUS.iter().any(|other| name.contains(other)) {
        return None;
    }
    let labels = service.metadata.labels.clone().unwrap_or_default();
    let label = |key: &str| labels.get(key).map(String::as_str);
    let by_label = label("app.kubernetes.io/name") == Some("prometheus")
        || (label("app") == Some("prometheus") && label("component").is_none_or(|c| c == "server"))
        || label("app") == Some("kube-prometheus-stack-prometheus");
    let by_name = name == "prometheus" || name.starts_with("prometheus-") || name.ends_with("-prometheus");
    if !by_label && !by_name {
        return None;
    }
    let ports = service.spec.as_ref()?.ports.as_ref()?;
    let named = |wanted: &[&str]| ports.iter().find(|port| port.name.as_deref().is_some_and(|n| wanted.contains(&n)));
    let port = ports
        .iter()
        .find(|port| port.port == 9090)
        .or_else(|| named(&["http-web", "web", "http"]))
        .or_else(|| ports.iter().find(|port| port.port == 80))?;
    // A Service with an address of its own before the operator's
    // headless one; one found by its label before one found by its name.
    let headless = service.spec.as_ref()?.cluster_ip.as_deref() == Some("None");
    let score = u8::from(by_label) * 2 + u8::from(!headless);
    let source =
        Source::Service { namespace: namespace.to_string(), name: name.to_string(), port: port.port.to_string() };
    Some((score, source))
}

/// The Service among these that is most likely Prometheus.
pub fn pick(services: &[Service]) -> Option<Source> {
    let mut found: Vec<(u8, Source)> = services.iter().filter_map(candidate).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label().cmp(&b.1.label())));
    found.into_iter().next().map(|(_, source)| source)
}

/// How many readings a history asks for at most.
const POINTS: i64 = 288;

impl ClusterSession {
    /// Look for Prometheus among the Services of the cluster.
    pub async fn find_prometheus(&self) -> Result<Option<Source>, SessionError> {
        let services: Api<Service> = Api::all(self.client.clone());
        let listed = bounded(&self.server, self.options.request_timeout, services.list(&ListParams::default()))
            .await?
            .map_err(|err| classify(err, &self.server, "look for Prometheus among the Services"))?;
        Ok(pick(&listed.items))
    }

    /// Send a range query to Prometheus and read the answer.
    pub async fn prometheus_range(
        &self,
        source: &Source,
        query: &str,
        start: i64,
        end: i64,
        step: i64,
    ) -> Result<Series, String> {
        let path = range_path(query, start, end, step);
        let request = |path: String| http::Request::get(path).body(Vec::new()).map_err(|err| err.to_string());
        let failed = |err: kube::Error| match err {
            kube::Error::Api(status) if status.code == 404 => "Prometheus is not where it was looked for".to_string(),
            kube::Error::Api(status) if status.code == 403 => {
                "the cluster does not let you reach Prometheus through the API server".to_string()
            }
            // Prometheus refuses a query with a body of its own, which
            // arrives here as the message.
            kube::Error::Api(status) => match parse_range(&status.message) {
                Err(said) if !said.starts_with("the answer is not") => said,
                _ => status.message.clone(),
            },
            other => other.to_string(),
        };
        let asked = async {
            match source {
                Source::Service { namespace, name, port } => {
                    let root = format!("/api/v1/namespaces/{namespace}/services/{name}:{port}/proxy");
                    self.client.request_text(request(format!("{root}{path}"))?).await.map_err(failed)
                }
                Source::Url(url) => {
                    let address: http::Uri = url.parse().map_err(|_| format!("{url} is not an address"))?;
                    let client = kube::Client::try_from(kube::Config::new(address)).map_err(|err| err.to_string())?;
                    client.request_text(request(path)?).await.map_err(failed)
                }
            }
        };
        let text = tokio::time::timeout(self.options.request_timeout, asked)
            .await
            .map_err(|_| "Prometheus did not answer in time".to_string())??;
        parse_range(&text)
    }

    /// What `subject` used over the last `hours`, up to `now`. A
    /// Prometheus that has only just started has almost nothing at the
    /// step a day is read with: the last hour is then read instead.
    pub async fn usage_history(
        &self,
        source: &Source,
        subject: &Subject,
        hours: i64,
        now: i64,
    ) -> Result<Usage, String> {
        let (cpu, memory) = subject.queries();
        let read = async |hours: i64| -> Result<Usage, String> {
            let (start, step) = (now - hours * 3600, (hours * 3600 / POINTS).max(15));
            let (cpu, memory) = tokio::join!(
                self.prometheus_range(source, &cpu, start, now, step),
                self.prometheus_range(source, &memory, start, now, step)
            );
            Ok(Usage { cpu: cpu?, memory: memory? })
        };
        let usage = read(hours).await?;
        let sparse = (1..FEW).contains(&usage.cpu.len().max(usage.memory.len()));
        if sparse && hours > 1 { read(1).await } else { Ok(usage) }
    }
}

/// Fewer readings than this in a history, and a shorter one is read.
const FEW: usize = 4;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_source_is_an_address_or_a_service() {
        assert_eq!(Source::parse(" https://prom.example/ "), Some(Source::Url("https://prom.example".into())));
        let service = Source::parse("monitoring/prometheus-k8s:9090").unwrap();
        assert_eq!(service.label(), "monitoring/prometheus-k8s:9090");
        assert!(matches!(service, Source::Service { ref port, .. } if port == "9090"));
        assert_eq!(
            Source::parse("monitoring/prometheus:web").map(|s| s.label()).as_deref(),
            Some("monitoring/prometheus:web")
        );
        for wrong in ["", "prometheus", "monitoring/prometheus", "a/b:9090/../x", "ftp://x"] {
            assert_eq!(Source::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn queries_select_the_containers_of_the_subject() {
        let (cpu, memory) = Subject::Cluster.queries();
        assert_eq!(cpu, r#"sum(rate(container_cpu_usage_seconds_total{container!=""}[5m]))"#);
        assert_eq!(memory, r#"sum(container_memory_working_set_bytes{container!=""})"#);

        let key = ObjKey::new(Some("shop"), "web");
        let pod = Subject::of("", "Pod", &key).unwrap();
        assert!(pod.queries().0.contains(r#"namespace="shop",pod="web""#));
        let node = Subject::of("", "Node", &ObjKey::new(None, "node-1")).unwrap();
        let memory = "sum(container_memory_working_set_bytes";
        assert_eq!(
            node.queries().1,
            format!(r#"{memory}{{container!="",node="node-1"}}) or {memory}{{container!="",instance="node-1"}})"#)
        );
        // The pods of a workload, by the names its controller gives them.
        let deployment = Subject::of("apps", "Deployment", &key).unwrap();
        assert!(deployment.queries().0.contains(r#"pod=~"web-[a-z0-9]+-[a-z0-9]+""#));
        let set = Subject::of("apps", "StatefulSet", &ObjKey::new(Some("shop"), "db.v1")).unwrap();
        assert!(set.queries().0.contains(r#"pod=~"db[.]v1-[0-9]+""#));
        let daemon = Subject::of("apps", "DaemonSet", &key).unwrap();
        assert!(daemon.queries().0.contains(r#"pod=~"web-[a-z0-9]+""#));
        assert_eq!(Subject::of("", "ConfigMap", &key), None);
        assert_eq!(Subject::of("batch", "CronJob", &key), None);
    }

    #[test]
    fn a_range_query_is_encoded_and_its_answer_read() {
        let path = range_path(r#"sum(up{a="b"})"#, 100, 200, 15);
        assert_eq!(path, "/api/v1/query_range?query=sum%28up%7Ba%3D%22b%22%7D%29&start=100&end=200&step=15");

        let answer = json!({"status": "success", "data": {"resultType": "matrix", "result": [
            {"metric": {}, "values": [[100, "0.25"], [115.5, "0.5"], [130, "NaN"]]},
        ]}});
        let series = parse_range(&answer.to_string()).unwrap();
        assert_eq!(series, vec![(100, 0.25), (115, 0.5)]);
        assert_eq!(latest_and_peak(&series), Some((0.5, 0.5)));
        let usage = Usage { cpu: series, memory: vec![(100, 1.0), (400, 2.0)] };
        assert_eq!(usage.span(), 300);

        // Nothing matched: an empty history, not an error.
        let empty = json!({"status": "success", "data": {"resultType": "matrix", "result": []}});
        assert_eq!(parse_range(&empty.to_string()), Ok(Vec::new()));
        let refused = json!({"status": "error", "errorType": "bad_data", "error": "parse error"});
        assert_eq!(parse_range(&refused.to_string()), Err("parse error".to_string()));
        assert!(parse_range("<html>login</html>").unwrap_err().contains("not what Prometheus sends"));
    }

    fn service(namespace: &str, name: &str, labels: Value, ports: Value, headless: bool) -> Service {
        serde_json::from_value(json!({
            "metadata": {"namespace": namespace, "name": name, "labels": labels},
            "spec": {"ports": ports, "clusterIP": if headless { "None" } else { "10.0.0.1" }},
        }))
        .unwrap()
    }

    #[test]
    fn prometheus_is_found_among_the_services() {
        let web = json!([{"name": "http-web", "port": 9090}, {"name": "reloader-web", "port": 8080}]);
        let prometheus = json!({"app.kubernetes.io/name": "prometheus"});
        let services = vec![
            service("shop", "web", json!({"app": "web"}), json!([{"port": 80}]), false),
            service(
                "monitoring",
                "kps-operator",
                json!({"app": "kube-prometheus-stack-operator"}),
                json!([{"port": 443}]),
                false,
            ),
            service("monitoring", "prometheus-node-exporter", json!({}), json!([{"port": 9100}]), false),
            service("monitoring", "kps-alertmanager", json!({}), json!([{"port": 9093}]), false),
            service("monitoring", "prometheus-operated", prometheus.clone(), web.clone(), true),
            service("monitoring", "kps-prometheus", prometheus, web, false),
        ];
        // The one with an address of its own, not the operator's headless one.
        assert_eq!(pick(&services).map(|s| s.label()).as_deref(), Some("monitoring/kps-prometheus:9090"));
        // The community chart's server listens on 80.
        let server = service(
            "tools",
            "prometheus-server",
            json!({"app": "prometheus", "component": "server"}),
            json!([{"name": "http", "port": 80}]),
            false,
        );
        assert_eq!(pick(&[server]).map(|s| s.label()).as_deref(), Some("tools/prometheus-server:80"));
        assert_eq!(pick(&services[..4]), None);
    }
}
