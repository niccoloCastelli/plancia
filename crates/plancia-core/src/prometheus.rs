//! History from Prometheus: what the cluster, a node, a workload or a pod
//! used over the last hour, six hours, day or week.
//!
//! Prometheus is reached in one of two ways. At an address the user gave,
//! it is asked directly, with a login when it wants one. Inside the
//! cluster it is asked through the API server, which passes the request
//! on to the Service (the same road `kubectl proxy` takes), so nothing
//! listens on this computer and the access the kubeconfig gives is the
//! access used. Only range queries are sent; nothing in Prometheus is
//! changed.
//!
//! A login goes only to an address. On the road through the API server
//! the `Authorization` header is the one the API server reads to know
//! who asks, and it does not pass it on: a login sent there would take
//! the place of the kubeconfig's and never reach Prometheus.
//!
//! The queries read what the kubelet's cAdvisor reports for containers
//! (`container_cpu_usage_seconds_total`, `container_memory_working_set_bytes`),
//! which every usual Prometheus set-up for Kubernetes scrapes.

use base64::Engine;
use k8s_openapi::api::core::v1::Service;
use kube::api::{Api, ListParams};
use serde::{Deserialize, Serialize};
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

/// A password or a token. It never shows in what is printed for
/// debugging, so it cannot end up in a log by accident.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The secret itself: for the header it is sent in, the file it is
    /// kept in and the field it is typed in, and nowhere else.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() { "Secret(empty)" } else { "Secret(hidden)" })
    }
}

/// How Prometheus wants to know who asks.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Login {
    /// It asks nothing.
    #[default]
    None,
    /// A user name and a password (HTTP basic authentication).
    Basic { username: String, password: Secret },
    /// A bearer token.
    Bearer { token: Secret },
}

impl Login {
    /// The login as it was typed: a password without a user name, or an
    /// empty token, is no login.
    pub fn typed(self) -> Self {
        match self {
            Login::Basic { username, password } if username.trim().is_empty() && password.is_empty() => Login::None,
            Login::Basic { username, password } => Login::Basic { username: username.trim().to_string(), password },
            Login::Bearer { token } if token.expose().trim().is_empty() => Login::None,
            Login::Bearer { token } => Login::Bearer { token: Secret::new(token.expose().trim()) },
            Login::None => Login::None,
        }
    }

    /// The value of the `Authorization` header the login is sent as;
    /// `None` when there is no login.
    pub fn header(&self) -> Option<String> {
        match self {
            Login::None => None,
            Login::Basic { username, password } => {
                let pair = format!("{username}:{}", password.expose());
                Some(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(pair)))
            }
            Login::Bearer { token } => Some(format!("Bearer {}", token.expose())),
        }
    }
}

/// How far back a history goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Range {
    Hour,
    SixHours,
    #[default]
    Day,
    Week,
}

impl Range {
    pub const ALL: [Range; 4] = [Range::Hour, Range::SixHours, Range::Day, Range::Week];

    /// On the control that chooses it.
    pub fn label(self) -> &'static str {
        match self {
            Range::Hour => "1 h",
            Range::SixHours => "6 h",
            Range::Day => "24 h",
            Range::Week => "7 d",
        }
    }

    /// In a sentence: "the last 24 hours".
    pub fn words(self) -> &'static str {
        match self {
            Range::Hour => "hour",
            Range::SixHours => "6 hours",
            Range::Day => "24 hours",
            Range::Week => "7 days",
        }
    }

    pub fn seconds(self) -> i64 {
        match self {
            Range::Hour => 3600,
            Range::SixHours => 6 * 3600,
            Range::Day => 24 * 3600,
            Range::Week => 7 * 24 * 3600,
        }
    }

    /// The seconds between two readings: a round number that gives every
    /// range about as many readings (240 to 360), so a chart is as fine
    /// whatever it spans.
    pub fn step(self) -> i64 {
        match self {
            Range::Hour => 15,
            Range::SixHours => 60,
            Range::Day => 300,
            Range::Week => 1800,
        }
    }

    /// The seconds a rate of CPU is taken over: five minutes, or the
    /// step where that is longer, so that nothing between two readings
    /// is left out.
    pub fn window(self) -> i64 {
        self.step().max(300)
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
    /// The rate of CPU is taken over `window` seconds.
    pub fn queries(&self, window: i64) -> (String, String) {
        let either = |one: &dyn Fn(&str) -> String| {
            self.matchers().iter().map(|matchers| one(matchers)).collect::<Vec<_>>().join(" or ")
        };
        (
            either(&|matchers| format!("sum(rate(container_cpu_usage_seconds_total{{{matchers}}}[{window}s]))")),
            either(&|matchers| format!("sum(container_memory_working_set_bytes{{{matchers}}})")),
        )
    }
}

/// Readings over time: `(seconds since 1970, value)`, the oldest first.
pub type Series = Vec<(i64, f64)>;

/// What a subject used over a stretch of time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Usage {
    /// The range that was asked for.
    pub range: Range,
    /// The stretch the readings were asked over, in seconds since 1970.
    /// It is shorter than the range when a Prometheus that has only
    /// just started was asked for its last hour instead.
    pub start: i64,
    pub end: i64,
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

/// The smallest and the largest reading of a series.
pub fn least_and_most(series: &Series) -> Option<(f64, f64)> {
    let first = series.first()?.1;
    Some(series.iter().fold((first, first), |(least, most), point| (least.min(point.1), most.max(point.1))))
}

/// CPU on an axis or beside a chart: in millicores below a core, as
/// requests are written, and in cores from there.
pub fn cores_label(cores: f64) -> String {
    match (cores * 1000.0).round() as i64 {
        millicores if millicores < 1000 => format!("{millicores}m"),
        1000 => "1 core".to_string(),
        millicores => format!("{} cores", crate::quantity::cpu_text(millicores)),
    }
}

/// Memory on an axis or beside a chart, in binary units: `512 Mi`, `1.5 Gi`.
pub fn bytes_label(bytes: f64) -> String {
    crate::quantity::memory_text(bytes as i64)
}

/// The times under a chart that goes from `start` to `end`: its start,
/// its middle and its end, on the clock of `zone`. Up to twelve hours the
/// time of day says it all; up to two days the day of the week comes
/// with it; over more, the days are named.
pub fn time_labels(start: i64, end: i64, zone: &jiff::tz::TimeZone) -> [String; 3] {
    let format = match end - start {
        span if span <= 12 * 3600 => "%H:%M",
        span if span <= 48 * 3600 => "%a %H:%M",
        _ => "%-d %b",
    };
    [start, start + (end - start) / 2, end].map(|at| match jiff::Timestamp::from_second(at) {
        Ok(time) => time.to_zoned(zone.clone()).strftime(format).to_string(),
        Err(_) => String::new(),
    })
}

/// [`time_labels`] on this computer's clock.
pub fn local_time_labels(start: i64, end: i64) -> [String; 3] {
    time_labels(start, end, &jiff::tz::TimeZone::system())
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

impl ClusterSession {
    /// Look for Prometheus among the Services of the cluster.
    pub async fn find_prometheus(&self) -> Result<Option<Source>, SessionError> {
        let services: Api<Service> = Api::all(self.client.clone());
        let listed = bounded(&self.server, self.options.request_timeout, services.list(&ListParams::default()))
            .await?
            .map_err(|err| classify(err, &self.server, "look for Prometheus among the Services"))?;
        Ok(pick(&listed.items))
    }

    /// Send a range query to Prometheus and read the answer. The login
    /// is sent only to an address, never through the API server.
    pub async fn prometheus_range(
        &self,
        source: &Source,
        login: &Login,
        query: &str,
        start: i64,
        end: i64,
        step: i64,
    ) -> Result<Series, String> {
        let path = range_path(query, start, end, step);
        let direct = matches!(source, Source::Url(_));
        let header = login.header().filter(|_| direct);
        let logged_in = header.is_some();
        let request = |path: String| range_request(path, header.as_deref());
        let failed = |err: kube::Error| match err {
            kube::Error::Api(status) => refusal(status.code, &status.message, direct, logged_in),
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

    /// What `subject` used over `range`, up to `now`. A Prometheus that
    /// has only just started has almost nothing at the step a longer
    /// range is read with: the last hour is then read instead.
    pub async fn usage_history(
        &self,
        source: &Source,
        login: &Login,
        subject: &Subject,
        range: Range,
        now: i64,
    ) -> Result<Usage, String> {
        let read = async |over: Range| -> Result<Usage, String> {
            let (cpu, memory) = subject.queries(over.window());
            let (start, step) = (now - over.seconds(), over.step());
            let (cpu, memory) = tokio::join!(
                self.prometheus_range(source, login, &cpu, start, now, step),
                self.prometheus_range(source, login, &memory, start, now, step)
            );
            Ok(Usage { range, start, end: now, cpu: cpu?, memory: memory? })
        };
        let usage = read(range).await?;
        let sparse = (1..FEW).contains(&usage.cpu.len().max(usage.memory.len()));
        if sparse && range != Range::Hour { read(Range::Hour).await } else { Ok(usage) }
    }
}

/// The request of a range query, with the login when there is one. The
/// header is marked sensitive, so it is left out of what is printed.
fn range_request(path: String, login: Option<&str>) -> Result<http::Request<Vec<u8>>, String> {
    let mut request = http::Request::get(path);
    if let Some(login) = login {
        let mut value = http::HeaderValue::from_str(login)
            .map_err(|_| "the login has letters a header cannot carry".to_string())?;
        value.set_sensitive(true);
        request = request.header(http::header::AUTHORIZATION, value);
    }
    request.body(Vec::new()).map_err(|err| err.to_string())
}

/// What is said when Prometheus refuses the login it was sent.
pub const LOGIN_REFUSED: &str = "Prometheus refused the login";
/// What is said when Prometheus wants a login and none was given.
pub const LOGIN_WANTED: &str = "Prometheus asks for a login";
/// What is said when a Prometheus asked through the API server wants a
/// login, which cannot be sent on that road.
pub const LOGIN_NOT_SENT: &str =
    "Prometheus asks for a login, which cannot be sent through the API server: give its address instead";

/// A failure that the settings of the cluster can put right: its login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginProblem {
    /// The login that was sent was refused.
    Refused,
    /// A login is wanted and none was given.
    Wanted,
    /// A login is wanted where none can be sent: through the API server.
    NotSent,
}

impl LoginProblem {
    /// The problem a failure of a history is, when it is one of the login.
    pub fn of(error: &str) -> Option<Self> {
        match error {
            LOGIN_REFUSED => Some(LoginProblem::Refused),
            LOGIN_WANTED => Some(LoginProblem::Wanted),
            LOGIN_NOT_SENT => Some(LoginProblem::NotSent),
            _ => None,
        }
    }

    /// What happened, as a sentence.
    pub fn title(self) -> &'static str {
        match self {
            LoginProblem::Refused => "Prometheus refused the login.",
            LoginProblem::Wanted | LoginProblem::NotSent => "Prometheus asks for a login.",
        }
    }

    /// What to do about it, as a sentence.
    pub fn advice(self) -> &'static str {
        match self {
            LoginProblem::Refused => "Check the login in this cluster's settings.",
            LoginProblem::Wanted => "Give one in this cluster's settings.",
            LoginProblem::NotSent => {
                "It cannot be sent through the API server: give the address of Prometheus in this cluster's settings."
            }
        }
    }
}

/// What is said when a range query is refused with the HTTP status
/// `code` and the body `message`: asked at an address (`direct`) or
/// through the API server, with a login or without.
fn refusal(code: u16, message: &str, direct: bool, logged_in: bool) -> String {
    match (code, direct) {
        (401 | 403, true) if logged_in => LOGIN_REFUSED.to_string(),
        (401 | 403, true) => LOGIN_WANTED.to_string(),
        (401, false) => LOGIN_NOT_SENT.to_string(),
        (403, false) => "the cluster does not let you reach Prometheus through the API server".to_string(),
        (404, _) => "Prometheus is not where it was looked for".to_string(),
        // Prometheus refuses a query with a body of its own, which
        // arrives here as the message.
        _ => match parse_range(message) {
            Err(said) if !said.starts_with("the answer is not") => said,
            _ => message.to_string(),
        },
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
        let (cpu, memory) = Subject::Cluster.queries(300);
        assert_eq!(cpu, r#"sum(rate(container_cpu_usage_seconds_total{container!=""}[300s]))"#);
        assert_eq!(memory, r#"sum(container_memory_working_set_bytes{container!=""})"#);

        let key = ObjKey::new(Some("shop"), "web");
        let pod = Subject::of("", "Pod", &key).unwrap();
        assert!(pod.queries(300).0.contains(r#"namespace="shop",pod="web""#));
        let node = Subject::of("", "Node", &ObjKey::new(None, "node-1")).unwrap();
        let memory = "sum(container_memory_working_set_bytes";
        assert_eq!(
            node.queries(300).1,
            format!(r#"{memory}{{container!="",node="node-1"}}) or {memory}{{container!="",instance="node-1"}})"#)
        );
        // The pods of a workload, by the names its controller gives them.
        let deployment = Subject::of("apps", "Deployment", &key).unwrap();
        assert!(deployment.queries(300).0.contains(r#"pod=~"web-[a-z0-9]+-[a-z0-9]+""#));
        let set = Subject::of("apps", "StatefulSet", &ObjKey::new(Some("shop"), "db.v1")).unwrap();
        assert!(set.queries(300).0.contains(r#"pod=~"db[.]v1-[0-9]+""#));
        let daemon = Subject::of("apps", "DaemonSet", &key).unwrap();
        assert!(daemon.queries(300).0.contains(r#"pod=~"web-[a-z0-9]+""#));
        assert_eq!(Subject::of("", "ConfigMap", &key), None);
        assert_eq!(Subject::of("batch", "CronJob", &key), None);
        // A week is read every half hour: the rate covers the half hour.
        assert!(Subject::Cluster.queries(Range::Week.window()).0.ends_with("[1800s]))"));
    }

    #[test]
    fn a_login_is_sent_as_an_authorization_header() {
        assert_eq!(Login::None.header(), None);
        let basic = Login::Basic { username: "Aladdin".into(), password: Secret::new("open sesame") };
        // The example of RFC 7617.
        assert_eq!(basic.header().as_deref(), Some("Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="));
        let bearer = Login::Bearer { token: Secret::new("abc.def") };
        assert_eq!(bearer.header().as_deref(), Some("Bearer abc.def"));

        // On the request the header is there, and marked as a secret.
        let request = range_request("/api/v1/query_range".into(), basic.header().as_deref()).unwrap();
        let sent = &request.headers()[http::header::AUTHORIZATION];
        assert!(sent.is_sensitive() && sent.to_str().unwrap().starts_with("Basic "));
        assert!(!format!("{request:?}").contains("QWxhZGRpbjpvcGVuIHNlc2FtZQ"));
        let open = range_request("/api/v1/query_range".into(), None).unwrap();
        assert!(open.headers().get(http::header::AUTHORIZATION).is_none());
        // A token with a line break cannot be a header: said, not sent.
        assert!(range_request("/x".into(), Some("Bearer a\nb")).is_err());

        // Nothing typed is no login; what was typed is trimmed where it can be.
        let typed = |login: Login| login.typed();
        assert_eq!(typed(Login::Basic { username: " ".into(), password: Secret::default() }), Login::None);
        assert_eq!(typed(Login::Bearer { token: Secret::new("  ") }), Login::None);
        assert_eq!(typed(Login::Bearer { token: Secret::new(" abc ") }), bearer_of("abc"));
        assert_eq!(
            typed(Login::Basic { username: " ada ".into(), password: Secret::new(" p ") }),
            Login::Basic { username: "ada".into(), password: Secret::new(" p ") },
            "a password keeps its spaces"
        );
    }

    fn bearer_of(token: &str) -> Login {
        Login::Bearer { token: Secret::new(token) }
    }

    #[test]
    fn a_secret_is_not_printed() {
        let login = Login::Basic { username: "ada".into(), password: Secret::new("hunter2") };
        let printed = format!("{login:?} {:?}", bearer_of("tok-123"));
        assert!(!printed.contains("hunter2") && !printed.contains("tok-123"), "{printed}");
        assert!(printed.contains("ada") && printed.contains("hidden"));
    }

    #[test]
    fn a_refusal_says_what_to_do_about_it() {
        assert_eq!(refusal(401, "Unauthorized", true, true), "Prometheus refused the login");
        // The three that the settings of the cluster put right are told from the rest.
        let problem = |code, direct, logged_in| LoginProblem::of(&refusal(code, "Unauthorized", direct, logged_in));
        assert_eq!(problem(401, true, true), Some(LoginProblem::Refused));
        assert_eq!(problem(403, true, false), Some(LoginProblem::Wanted));
        assert_eq!(problem(401, false, false), Some(LoginProblem::NotSent));
        assert_eq!(problem(403, false, false), None);
        assert_eq!(problem(404, true, true), None);
        assert_eq!(LoginProblem::Refused.title(), "Prometheus refused the login.");
        assert_eq!(LoginProblem::Refused.advice(), "Check the login in this cluster's settings.");
        assert_eq!(LoginProblem::Wanted.title(), LoginProblem::NotSent.title());
        assert_eq!(refusal(403, "<html>Forbidden</html>", true, true), "Prometheus refused the login");
        assert!(refusal(401, "Unauthorized", true, false).starts_with("Prometheus asks for a login"));
        // Through the API server a login cannot be sent.
        assert!(refusal(401, "Unauthorized", false, false).contains("give its address instead"));
        assert!(refusal(403, "forbidden", false, false).contains("does not let you reach Prometheus"));
        assert_eq!(refusal(404, "", true, false), "Prometheus is not where it was looked for");
        // Prometheus's own words about a query it refuses.
        let said = json!({"status": "error", "errorType": "bad_data", "error": "parse error"}).to_string();
        assert_eq!(refusal(400, &said, true, false), "parse error");
        assert_eq!(refusal(502, "bad gateway", false, false), "bad gateway");
    }

    #[test]
    fn every_range_is_read_in_about_as_many_readings() {
        let readings: Vec<i64> = Range::ALL.iter().map(|range| range.seconds() / range.step()).collect();
        assert_eq!(readings, [240, 360, 288, 336]);
        assert_eq!(Range::ALL.map(Range::step), [15, 60, 300, 1800]);
        assert_eq!(Range::ALL.map(Range::window), [300, 300, 300, 1800]);
        assert_eq!(Range::ALL.map(Range::label), ["1 h", "6 h", "24 h", "7 d"]);
        assert_eq!(Range::default(), Range::Day);
    }

    #[test]
    fn axis_labels_carry_their_units() {
        assert_eq!(cores_label(0.0), "0m");
        assert_eq!(cores_label(0.2504), "250m");
        assert_eq!(cores_label(1.0), "1 core");
        assert_eq!(cores_label(1.5), "1.5 cores");
        assert_eq!(cores_label(32.04), "32.0 cores");
        assert_eq!(bytes_label(512.0 * 1048576.0), "512 Mi");
        assert_eq!(bytes_label(1.5 * 1073741824.0), "1.5 Gi");
        assert_eq!(bytes_label(0.0), "0 B");
        assert_eq!(least_and_most(&vec![(0, 2.0), (1, 0.5), (2, 3.0)]), Some((0.5, 3.0)));
        assert_eq!(least_and_most(&Vec::new()), None);
    }

    #[test]
    fn the_times_under_a_chart_are_its_start_middle_and_end() {
        let utc = jiff::tz::TimeZone::UTC;
        // Sunday 20 December 2026, 10:30 UTC.
        let end = 1_797_762_600;
        assert_eq!(time_labels(end - 3600, end, &utc), ["09:30", "10:00", "10:30"]);
        assert_eq!(time_labels(end - 6 * 3600, end, &utc), ["04:30", "07:30", "10:30"]);
        assert_eq!(time_labels(end - 24 * 3600, end, &utc), ["Sat 10:30", "Sat 22:30", "Sun 10:30"]);
        assert_eq!(time_labels(end - 7 * 24 * 3600, end, &utc), ["13 Dec", "16 Dec", "20 Dec"]);
        // On the clock of the place.
        let rome = jiff::tz::TimeZone::fixed(jiff::tz::offset(1));
        assert_eq!(time_labels(end - 3600, end, &rome), ["10:30", "11:00", "11:30"]);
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
        let usage = Usage { cpu: series, memory: vec![(100, 1.0), (400, 2.0)], ..Usage::default() };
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
