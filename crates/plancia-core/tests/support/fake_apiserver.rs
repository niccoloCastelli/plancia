//! A small stand-in for a Kubernetes API server, for tests and for trying
//! the app without a cluster: plain HTTP on a local port. It serves
//! `/version`, aggregated discovery, and get, list and watch for a handful
//! of kinds (one of them a custom resource), from objects held in memory
//! that a test can change while watches are open. Everything else is
//! answered with 405, so a test that writes fails loudly, unless the
//! behaviour is [`Behaviour::writable`]: then it also takes delete, merge
//! patch (and the `scale` subresource), replace (with `dryRun` and a check
//! of the resource version), create, and the eviction of a pod.
//!
//! Shared by the tests of `plancia-core` and `plancia` and by the
//! `fake_cluster` example through `#[path]`.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;

pub const VERSION: &str = "v1.34.1-fake";
pub const CONTEXT: &str = "fake";

/// `(group, version, kind, plural, namespaced)` of every kind served.
pub const KINDS: &[(&str, &str, &str, &str, bool)] = &[
    ("", "v1", "Pod", "pods", true),
    ("", "v1", "Namespace", "namespaces", false),
    ("", "v1", "ConfigMap", "configmaps", true),
    ("", "v1", "Secret", "secrets", true),
    ("", "v1", "Node", "nodes", false),
    ("", "v1", "Service", "services", true),
    ("", "v1", "Event", "events", true),
    ("apps", "v1", "Deployment", "deployments", true),
    ("apps", "v1", "ReplicaSet", "replicasets", true),
    ("batch", "v1", "Job", "jobs", true),
    ("batch", "v1", "CronJob", "cronjobs", true),
    ("argoproj.io", "v1alpha1", "Application", "applications", true),
    ("example.test", "v1", "Widget", "widgets", true),
    ("apiextensions.k8s.io", "v1", "CustomResourceDefinition", "customresourcedefinitions", false),
];

/// Kinds a cluster has only with something installed in it: Flux,
/// cert-manager, the Gateway API, KEDA, and the autoscaler of Kubernetes
/// itself. The server serves a group of these when a test asks for it
/// ([`Behaviour::with_group`]).
pub const INSTALLABLE: &[(&str, &str, &str, &str, bool)] = &[
    ("autoscaling", "v2", "HorizontalPodAutoscaler", "horizontalpodautoscalers", true),
    ("keda.sh", "v1alpha1", "ScaledObject", "scaledobjects", true),
    ("keda.sh", "v1alpha1", "TriggerAuthentication", "triggerauthentications", true),
    ("cert-manager.io", "v1", "Certificate", "certificates", true),
    ("cert-manager.io", "v1", "CertificateRequest", "certificaterequests", true),
    ("cert-manager.io", "v1", "Issuer", "issuers", true),
    ("cert-manager.io", "v1", "ClusterIssuer", "clusterissuers", false),
    ("acme.cert-manager.io", "v1", "Order", "orders", true),
    ("acme.cert-manager.io", "v1", "Challenge", "challenges", true),
    ("gateway.networking.k8s.io", "v1", "GatewayClass", "gatewayclasses", false),
    ("gateway.networking.k8s.io", "v1", "Gateway", "gateways", true),
    ("gateway.networking.k8s.io", "v1", "HTTPRoute", "httproutes", true),
    ("source.toolkit.fluxcd.io", "v1", "GitRepository", "gitrepositories", true),
    ("kustomize.toolkit.fluxcd.io", "v1", "Kustomization", "kustomizations", true),
    ("helm.toolkit.fluxcd.io", "v2", "HelmRelease", "helmreleases", true),
    // Access control ([`Behaviour::with_rbac`]): the core group counts as
    // installed for the service accounts alone.
    ("", "v1", "ServiceAccount", "serviceaccounts", true),
    ("rbac.authorization.k8s.io", "v1", "Role", "roles", true),
    ("rbac.authorization.k8s.io", "v1", "ClusterRole", "clusterroles", false),
    ("rbac.authorization.k8s.io", "v1", "RoleBinding", "rolebindings", true),
    ("rbac.authorization.k8s.io", "v1", "ClusterRoleBinding", "clusterrolebindings", false),
    // What every real cluster has and most tests do not need: the kinds
    // traffic paths are read from.
    ("networking.k8s.io", "v1", "Ingress", "ingresses", true),
    ("discovery.k8s.io", "v1", "EndpointSlice", "endpointslices", true),
];

/// Every kind the server knows, served or not.
fn known() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str, &'static str, bool)> {
    KINDS.iter().chain(INSTALLABLE)
}

/// What the server should answer.
#[derive(Debug, Clone, Default)]
pub struct Behaviour {
    /// `(name, phase)` of each namespace, in the order served.
    pub namespaces: Vec<(String, String)>,
    /// Answer `/version` with 401.
    pub reject_credentials: bool,
    /// Answer the namespace list with 403.
    pub forbid_namespaces: bool,
    /// Plural names of kinds whose list and watch are answered with 403.
    pub forbid: Vec<String>,
    /// Objects present from the start, as `(plural, object)`.
    pub objects: Vec<(String, Value)>,
    /// Take writes as well as reads.
    pub writable: bool,
    /// What metrics-server reports, as `(nodes|pods, NodeMetrics or
    /// PodMetrics)`. `None` is a cluster without metrics-server.
    pub metrics: Option<Vec<(String, Value)>>,
    /// Readiness checks of the API server that fail, by name.
    pub failing_checks: Vec<String>,
    /// The Service that is Prometheus, as `namespace/name:port`: range
    /// queries sent to it through the API server are answered.
    pub prometheus: Option<String>,
    /// The OpenAPI v3 documents served, as `(api/v1 or apis/group/version,
    /// document)`. A group and version without one answers 404, as an
    /// API server without OpenAPI v3 does for all of them.
    pub openapi: Vec<(String, Value)>,
    /// The groups of [`INSTALLABLE`] the cluster has: what is installed.
    pub groups: Vec<String>,
    /// What the authorizer allows, as `(user or group, verb, resource,
    /// namespace)`: the resource as kubectl writes it (`pods/exec`,
    /// `deployments.apps`, or a path), the namespace empty for any. An
    /// access review of anything else is answered "not allowed".
    pub permits: Vec<(String, String, String, String)>,
    /// Who the credentials are, for the reviews about oneself: a user
    /// name and groups. `None` is a cluster that has no SelfSubjectReview.
    pub identity: Option<(String, Vec<String>)>,
    /// Answer a review about someone else with 403: the credentials may
    /// not ask on another's behalf.
    pub forbid_reviews: bool,
}

impl Behaviour {
    pub fn with_namespaces(names: &[(&str, &str)]) -> Self {
        Self { namespaces: names.iter().map(|(n, p)| (n.to_string(), p.to_string())).collect(), ..Self::default() }
    }

    /// Add `count` pods spread over a few namespaces and nodes, most of
    /// them running, some in the states a real cluster shows.
    pub fn with_pods(mut self, count: usize) -> Self {
        self.objects.extend((0..count).map(|i| ("pods".to_string(), sample_pod(i))));
        self
    }

    /// Add a reading of metrics-server: `plural` is `nodes` or `pods`.
    pub fn with_metrics(mut self, plural: &str, object: Value) -> Self {
        self.metrics.get_or_insert_default().push((plural.to_string(), object));
        self
    }

    /// Run Prometheus behind a Service `name` in `namespace`, on 9090.
    pub fn with_prometheus(mut self, namespace: &str, name: &str) -> Self {
        self.prometheus = Some(format!("{namespace}/{name}:9090"));
        self.with_object(
            "services",
            json!({
                "metadata": {"name": name, "namespace": namespace, "labels": {"app.kubernetes.io/name": "prometheus"}},
                "spec": {"clusterIP": "10.0.0.9", "ports": [{"name": "http-web", "port": 9090}]},
            }),
        )
    }

    /// Serve an OpenAPI v3 document for a group and version, named as in
    /// its address: `api/v1`, `apis/apps/v1`.
    pub fn with_openapi(mut self, group_version: &str, document: Value) -> Self {
        self.openapi.push((group_version.to_string(), document));
        self
    }

    /// Install something: serve the kinds of [`INSTALLABLE`] in `group`.
    pub fn with_group(mut self, group: &str) -> Self {
        self.groups.push(group.to_string());
        self
    }

    /// Serve the kinds of access control: service accounts, roles and
    /// bindings.
    pub fn with_rbac(self) -> Self {
        self.with_group("").with_group("rbac.authorization.k8s.io")
    }

    /// Have the authorizer allow `who` (a user or a group) this verb on
    /// this resource, in `namespace` or, when that is empty, anywhere.
    pub fn permit(mut self, who: &str, verb: &str, resource: &str, namespace: &str) -> Self {
        self.permits.push((who.to_string(), verb.to_string(), resource.to_string(), namespace.to_string()));
        self
    }

    /// Say who the credentials are to the cluster.
    pub fn with_identity(mut self, user: &str, groups: &[&str]) -> Self {
        self.identity = Some((user.to_string(), groups.iter().map(|group| group.to_string()).collect()));
        self
    }

    /// Let the server take writes.
    pub fn writable(mut self) -> Self {
        self.writable = true;
        self
    }

    pub fn with_object(mut self, plural: &str, object: Value) -> Self {
        self.objects.push((plural.to_string(), object));
        self
    }
}

/// What the fake Prometheus answers to a range query: a reading at every
/// step. CPU goes up and down between 0.5 and 1 core, memory grows from
/// 1 GiB by 1 MiB a reading; a query that names `nothing-here` matches
/// no series.
fn prometheus_range(query: &str, start: i64, end: i64, step: i64) -> (u16, String) {
    let cpu = query.contains("cpu");
    let values: Vec<Value> = (0..=(end - start) / step)
        .map(|at| {
            let value = match cpu {
                true => 0.5 + (at % 11) as f64 / 20.0,
                false => (1024 + at) as f64 * 1048576.0,
            };
            json!([start + at * step, value.to_string()])
        })
        .collect();
    let result = match query.contains("nothing-here") {
        true => json!([]),
        false => json!([{"metric": {}, "values": values}]),
    };
    (200, json!({"status": "success", "data": {"resultType": "matrix", "result": result}}).to_string())
}

/// A pod shaped like a real one: about 3 kB of JSON with labels, owner,
/// two containers, volumes, conditions and managed fields.
pub fn sample_pod(index: usize) -> Value {
    let namespace = ["shop", "payments", "search", "batch", "platform"][index % 5];
    let app = ["web", "api", "worker", "cache"][index % 4];
    let node = format!("node-{:02}", index % 20);
    let name = format!("{app}-{:08x}-{index:05}", (index as u32).wrapping_mul(2_654_435_761));
    let (phase, ready, state, restarts) = match index % 50 {
        7 => ("Pending", false, json!({"waiting": {"reason": "ContainerCreating"}}), 0),
        19 => (
            "Running",
            false,
            json!({"waiting": {"reason": "CrashLoopBackOff", "message": "back-off 5m0s restarting failed container"}}),
            12 + index % 30,
        ),
        33 => ("Succeeded", false, json!({"terminated": {"reason": "Completed", "exitCode": 0}}), 0),
        _ => ("Running", true, json!({"running": {"startedAt": "2026-12-01T08:00:05Z"}}), index % 3),
    };
    let container = |name: &str, image: &str, ready: bool, state: &Value, restarts: usize| {
        json!({
            "name": name, "image": image, "imageID": format!("{image}@sha256:{:064x}", index),
            "containerID": format!("containerd://{:064x}", index * 31 + name.len()),
            "ready": ready, "started": ready, "restartCount": restarts, "state": state,
        })
    };
    let running = json!({"running": {"startedAt": "2026-12-01T08:00:04Z"}});
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": name,
            "namespace": namespace,
            "generateName": format!("{app}-"),
            "creationTimestamp": format!("2026-12-{:02}T{:02}:{:02}:00Z", 1 + index % 18, index % 24, index % 60),
            "labels": {
                "app.kubernetes.io/name": app,
                "app.kubernetes.io/instance": format!("{app}-{namespace}"),
                "pod-template-hash": format!("{:08x}", index % 97),
            },
            "annotations": {"prometheus.io/scrape": "true", "prometheus.io/port": "9090"},
            "ownerReferences": [{
                "apiVersion": "apps/v1", "kind": "ReplicaSet", "name": format!("{app}-{:08x}", index % 97),
                "uid": format!("00000000-0000-4000-9000-{:012x}", index % 97), "controller": true,
            }],
            "managedFields": [{
                "manager": "kube-controller-manager", "operation": "Update", "apiVersion": "v1",
                "time": "2026-12-01T08:00:00Z", "fieldsType": "FieldsV1",
                "fieldsV1": {"f:metadata": {"f:labels": {".": {}, "f:app.kubernetes.io/name": {}}},
                             "f:spec": {"f:containers": {}, "f:volumes": {}}, "f:status": {"f:conditions": {}}},
            }],
        },
        "spec": {
            "nodeName": node,
            "serviceAccountName": app,
            "restartPolicy": "Always",
            "containers": [
                {"name": app, "image": format!("registry.example.test/{namespace}/{app}:1.{}.0", index % 9),
                 "ports": [{"containerPort": 8080, "name": "http", "protocol": "TCP"}],
                 "env": [{"name": "LOG_LEVEL", "value": "info"}, {"name": "POD_NAME", "valueFrom": {"fieldRef": {"fieldPath": "metadata.name"}}}],
                 "resources": {"requests": {"cpu": "100m", "memory": "128Mi"}, "limits": {"cpu": "500m", "memory": "512Mi"}},
                 "volumeMounts": [{"name": "config", "mountPath": "/etc/app"}, {"name": "tmp", "mountPath": "/tmp"}]},
                {"name": "proxy", "image": "registry.example.test/platform/proxy:2.4.1",
                 "resources": {"requests": {"cpu": "10m", "memory": "32Mi"}}},
            ],
            "volumes": [{"name": "config", "configMap": {"name": format!("{app}-config")}}, {"name": "tmp", "emptyDir": {}}],
        },
        "status": {
            "phase": phase,
            "podIP": format!("10.42.{}.{}", index / 250 % 250, 2 + index % 250),
            "hostIP": format!("10.0.0.{}", 10 + index % 20),
            "startTime": "2026-12-01T08:00:00Z",
            "conditions": [
                {"type": "PodScheduled", "status": "True", "lastTransitionTime": "2026-12-01T08:00:00Z"},
                {"type": "Initialized", "status": "True", "lastTransitionTime": "2026-12-01T08:00:02Z"},
                {"type": "ContainersReady", "status": if ready { "True" } else { "False" }, "lastTransitionTime": "2026-12-01T08:00:06Z"},
                {"type": "Ready", "status": if ready { "True" } else { "False" }, "lastTransitionTime": "2026-12-01T08:00:06Z"},
            ],
            "containerStatuses": [
                container(app, "registry.example.test/app", ready, &state, restarts),
                container("proxy", "registry.example.test/platform/proxy", true, &running, 0),
            ],
        },
    })
}

/// The CustomResourceDefinition of the `Widget` kind the server serves.
pub fn widget_crd() -> Value {
    json!({
        "apiVersion": "apiextensions.k8s.io/v1",
        "kind": "CustomResourceDefinition",
        "metadata": {"name": "widgets.example.test"},
        "spec": {
            "group": "example.test",
            "names": {"kind": "Widget", "plural": "widgets"},
            "scope": "Namespaced",
            "versions": [{"name": "v1", "served": true, "storage": true, "additionalPrinterColumns": [
                {"name": "Size", "type": "integer", "jsonPath": ".spec.size"},
                {"name": "Ready", "type": "string", "jsonPath": ".status.conditions[?(@.type==\"Ready\")].status"},
            ]}],
        },
    })
}

struct Cluster {
    behaviour: Behaviour,
    state: Mutex<State>,
    events: broadcast::Sender<Arc<Change>>,
    open_watches: AtomicUsize,
    /// The log of each container, as `pod/container` (or
    /// `pod/container/previous`), and the lines written since.
    logs: Mutex<Vec<(String, Vec<String>)>>,
    written: broadcast::Sender<(String, String)>,
    /// The query of every request for a log, as it was sent.
    log_queries: Mutex<Vec<String>>,
}

#[derive(Default)]
struct State {
    /// The objects of each kind, by plural, in insertion order.
    objects: Vec<(String, Vec<Value>)>,
    resource_version: u64,
    /// Every change so far, so a watch can start from a resource version.
    log: Vec<Arc<Change>>,
    requests: Vec<String>,
    /// The `Authorization` header of every request that had one.
    logins: Vec<String>,
    /// The body of every access review that was asked.
    reviews: Vec<Value>,
}

struct Change {
    resource_version: u64,
    plural: String,
    namespace: Option<String>,
    /// One line of a watch response.
    line: String,
}

pub struct FakeApiServer {
    pub url: String,
    dir: tempfile::TempDir,
    task: tokio::task::JoinHandle<()>,
    cluster: Arc<Cluster>,
}

impl FakeApiServer {
    /// Start serving on a free local port. Must be called inside a tokio
    /// runtime, which has to stay alive for as long as the server is used.
    pub async fn start(behaviour: Behaviour) -> Self {
        Self::start_on(behaviour, 0).await
    }

    /// Like [`FakeApiServer::start`], on a chosen port (0 for any).
    pub async fn start_on(behaviour: Behaviour, port: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.expect("bind a local port");
        let url = format!("http://{}", listener.local_addr().expect("local address"));
        let cluster = Arc::new(Cluster {
            state: Mutex::new(State::default()),
            events: broadcast::channel(16_384).0,
            open_watches: AtomicUsize::new(0),
            logs: Mutex::new(Vec::new()),
            written: broadcast::channel(1024).0,
            log_queries: Mutex::new(Vec::new()),
            behaviour: behaviour.clone(),
        });
        for (name, phase) in &behaviour.namespaces {
            cluster.change("namespaces", json!({"metadata": {"name": name}, "status": {"phase": phase}}), false);
        }
        cluster.change("customresourcedefinitions", widget_crd(), false);
        // Argo CD's Application is a custom kind too.
        let application = json!({"metadata": {"name": "applications.argoproj.io"},
            "spec": {"group": "argoproj.io", "names": {"kind": "Application", "plural": "applications"},
                "scope": "Namespaced", "versions": [{"name": "v1alpha1", "served": true, "storage": true}]}});
        cluster.change("customresourcedefinitions", application, false);
        for (plural, object) in behaviour.objects {
            cluster.change(&plural, object, false);
        }
        let serving = cluster.clone();
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, serving.clone()));
            }
        });
        let dir = tempfile::tempdir().expect("temporary directory");
        let kubeconfig = format!(
            "apiVersion: v1\nkind: Config\ncurrent-context: {CONTEXT}\n\
             clusters:\n  - name: fake-cluster\n    cluster:\n      server: {url}\n\
             contexts:\n  - name: {CONTEXT}\n    context:\n      cluster: fake-cluster\n      user: tester\n      namespace: team-a\n\
             users:\n  - name: tester\n    user:\n      token: placeholder-token-tester\n"
        );
        std::fs::write(dir.path().join("config"), kubeconfig).expect("write the kubeconfig");
        Self { url, dir, task, cluster }
    }

    /// A kubeconfig file with one context, [`CONTEXT`], pointing at this server.
    pub fn kubeconfig(&self) -> PathBuf {
        self.dir.path().join("config")
    }

    /// Add an object of the kind with this plural name, or replace the one
    /// with the same namespace and name. Open watches see the change.
    pub fn apply(&self, plural: &str, object: Value) {
        self.cluster.change(plural, object, false);
    }

    /// Delete an object. Open watches see the deletion.
    pub fn delete(&self, plural: &str, namespace: Option<&str>, name: &str) {
        let mut metadata = json!({"name": name});
        if let Some(namespace) = namespace {
            metadata["namespace"] = json!(namespace);
        }
        self.cluster.change(plural, json!({"metadata": metadata}), true);
    }

    /// The object of the kind with this plural name, as the server holds it.
    pub fn object(&self, plural: &str, namespace: Option<&str>, name: &str) -> Option<Value> {
        self.cluster.get(plural, namespace, name)
    }

    /// Write a line to the log of a container, as `pod/container`; add
    /// `/previous` for the log of its previous run. Open follows see it.
    pub fn log(&self, container: &str, line: &str) {
        self.log_at(container, "2026-12-01T10:00:00.000000000Z", line);
    }

    /// [`FakeApiServer::log`] for a line written at `time`, an RFC 3339
    /// timestamp in UTC.
    pub fn log_at(&self, container: &str, time: &str, line: &str) {
        let line = format!("{time} {line}");
        let mut logs = self.cluster.logs.lock().unwrap();
        match logs.iter_mut().find(|(name, _)| name == container) {
            Some((_, lines)) => lines.push(line.clone()),
            None => logs.push((container.to_string(), vec![line.clone()])),
        }
        let _ = self.cluster.written.send((container.to_string(), line));
    }

    /// The query of every request for a log so far, as it was sent:
    /// `container=main&sinceSeconds=900&timestamps=true`.
    #[allow(dead_code)]
    pub fn log_queries(&self) -> Vec<String> {
        self.cluster.log_queries.lock().unwrap().clone()
    }

    /// How many watch connections are open right now.
    pub fn open_watches(&self) -> usize {
        self.cluster.open_watches.load(Ordering::SeqCst)
    }

    /// Every request so far, as `METHOD target`.
    pub fn requests(&self) -> Vec<String> {
        self.cluster.state.lock().unwrap().requests.clone()
    }

    /// The `Authorization` header of every request that came with one.
    pub fn logins(&self) -> Vec<String> {
        self.cluster.state.lock().unwrap().logins.clone()
    }

    /// Every access review asked so far, as it was sent.
    pub fn reviews(&self) -> Vec<Value> {
        self.cluster.state.lock().unwrap().reviews.clone()
    }
}

/// Answer an access review: a question to the authorizer, which stores
/// nothing. `None` when the path is not one of the four reviews.
fn review(behaviour: &Behaviour, path: &str, body: &[u8]) -> Option<(u16, String)> {
    let kind = match path {
        "/apis/authorization.k8s.io/v1/subjectaccessreviews" => "SubjectAccessReview",
        "/apis/authorization.k8s.io/v1/selfsubjectaccessreviews" => "SelfSubjectAccessReview",
        "/apis/authorization.k8s.io/v1/selfsubjectrulesreviews" => "SelfSubjectRulesReview",
        "/apis/authentication.k8s.io/v1/selfsubjectreviews" => "SelfSubjectReview",
        _ => return None,
    };
    if behaviour.forbid_reviews && kind == "SubjectAccessReview" {
        let message = "subjectaccessreviews.authorization.k8s.io is forbidden: User \\\"tester\\\" cannot create \
                       resource \\\"subjectaccessreviews\\\" in API group \\\"authorization.k8s.io\\\" at the cluster scope";
        return Some((403, failure(403, "Forbidden", message)));
    }
    let mut sent: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let spec = sent["spec"].clone();
    let words = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    };
    // Who is asked about: the subject of the review, or the credentials.
    let (user, groups) = match kind {
        "SubjectAccessReview" => (spec["user"].as_str().unwrap_or_default().to_string(), words(&spec["groups"])),
        _ => match &behaviour.identity {
            Some((user, groups)) => (user.clone(), groups.clone()),
            None if kind == "SelfSubjectReview" => {
                return Some((404, failure(404, "NotFound", "the server could not find the requested resource")));
            }
            None => ("tester".to_string(), Vec::new()),
        },
    };
    let mine = |who: &str| (!user.is_empty() && who == user) || groups.iter().any(|group| group == who);
    let status = match kind {
        "SelfSubjectReview" => json!({"userInfo": {"username": user, "groups": groups}}),
        "SelfSubjectRulesReview" => {
            let namespace = spec["namespace"].as_str().unwrap_or_default();
            let rules: Vec<Value> = behaviour
                .permits
                .iter()
                .filter(|(who, _, resource, place)| {
                    mine(who) && !resource.starts_with('/') && (place.is_empty() || place == namespace)
                })
                .map(|(_, verb, resource, _)| {
                    let (head, sub) = resource.split_once('/').map_or((resource.as_str(), None), |(h, s)| (h, Some(s)));
                    let (plural, group) = head.split_once('.').unwrap_or((head, ""));
                    let whole = sub.map_or(plural.to_string(), |sub| format!("{plural}/{sub}"));
                    json!({"verbs": [verb], "apiGroups": [group], "resources": [whole]})
                })
                .collect();
            json!({"resourceRules": rules, "nonResourceRules": [], "incomplete": false})
        }
        _ => {
            let asked = &spec["resourceAttributes"];
            let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
            let (verb, wanted, namespace) = if asked.is_object() {
                let mut wanted = text(&asked["resource"]);
                if !text(&asked["group"]).is_empty() {
                    wanted = format!("{wanted}.{}", text(&asked["group"]));
                }
                if !text(&asked["subresource"]).is_empty() {
                    wanted = format!("{wanted}/{}", text(&asked["subresource"]));
                }
                (text(&asked["verb"]), wanted, text(&asked["namespace"]))
            } else {
                let path = &spec["nonResourceAttributes"];
                (text(&path["verb"]), text(&path["path"]), String::new())
            };
            let granted = behaviour.permits.iter().find(|(who, allowed, resource, place)| {
                mine(who) && *allowed == verb && *resource == wanted && (place.is_empty() || *place == namespace)
            });
            match granted {
                Some((who, ..)) => json!({"allowed": true, "reason": format!("RBAC: allowed by a rule for {who}")}),
                None => json!({"allowed": false}),
            }
        }
    };
    sent["kind"] = json!(kind);
    sent["status"] = status;
    Some((201, sent.to_string()))
}

impl Drop for FakeApiServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn key(object: &Value) -> (Option<&str>, &str) {
    (object["metadata"]["namespace"].as_str(), object["metadata"]["name"].as_str().unwrap_or_default())
}

/// A JSON merge patch (RFC 7386): objects merge, `null` removes.
fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    let map = target.as_object_mut().expect("an object");
    for (key, value) in patch {
        if value.is_null() {
            map.remove(key);
        } else {
            merge(map.entry(key.clone()).or_insert(Value::Null), value);
        }
    }
}

impl Cluster {
    fn get(&self, plural: &str, namespace: Option<&str>, name: &str) -> Option<Value> {
        let state = self.state.lock().unwrap();
        let objects = &state.objects.iter().find(|(p, _)| p == plural)?.1;
        objects.iter().find(|o| key(o) == (namespace, name)).cloned()
    }

    /// Answer a write. `None` when the request is not one the server takes.
    /// `apply` is a server-side apply: the patch creates what is not there.
    fn write(
        &self,
        method: &str,
        target: &Target<'_>,
        dry_run: bool,
        apply: bool,
        body: &[u8],
    ) -> Option<(u16, String)> {
        let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let gone = |name: &str| (404, failure(404, "NotFound", &format!("{} \\\"{name}\\\" not found", target.plural)));
        let success =
            (200, json!({"kind": "Status", "apiVersion": "v1", "metadata": {}, "status": "Success"}).to_string());
        let with_namespace = |mut object: Value| {
            if let Some(namespace) = target.namespace {
                object["metadata"]["namespace"] = json!(namespace);
            }
            object
        };
        Some(match (method, target.name, target.sub) {
            ("DELETE", Some(name), None) | ("POST", Some(name), Some("eviction")) => {
                if self.get(target.plural, target.namespace, name).is_none() {
                    return Some(gone(name));
                }
                self.change(target.plural, with_namespace(json!({"metadata": {"name": name}})), true);
                success
            }
            ("PATCH", Some(name), None) if apply && self.get(target.plural, target.namespace, name).is_none() => {
                let object = with_namespace(body);
                if !dry_run {
                    self.change(target.plural, object.clone(), false);
                }
                (201, self.get(target.plural, target.namespace, name).unwrap_or(object).to_string())
            }
            ("PATCH", Some(name), sub @ (None | Some("scale"))) => {
                let Some(mut object) = self.get(target.plural, target.namespace, name) else { return Some(gone(name)) };
                // A patch that names a resource version is refused when
                // the object has moved on from it.
                let sent = &body["metadata"]["resourceVersion"];
                if !apply && !sent.is_null() && *sent != object["metadata"]["resourceVersion"] {
                    let message = format!(
                        "Operation cannot be fulfilled on {} \\\"{name}\\\": the object has been modified; please apply your changes to the latest version and try again",
                        target.plural
                    );
                    return Some((409, failure(409, "Conflict", &message)));
                }
                let held = object.clone();
                merge(&mut object, &body);
                // Applying what is already there changes nothing.
                if !dry_run && !(apply && object == held) {
                    self.change(target.plural, object.clone(), false);
                }
                let stored = self.get(target.plural, target.namespace, name).unwrap_or(object);
                match sub {
                    Some(_) => {
                        let replicas = stored["spec"]["replicas"].clone();
                        let scale = json!({"kind": "Scale", "apiVersion": "autoscaling/v1",
                            "metadata": stored["metadata"], "spec": {"replicas": replicas}, "status": {"replicas": replicas}});
                        (200, scale.to_string())
                    }
                    None => (200, stored.to_string()),
                }
            }
            // The status is written like the object: the fake keeps it whole.
            ("PUT", Some(name), None | Some("status")) => {
                let Some(held) = self.get(target.plural, target.namespace, name) else { return Some(gone(name)) };
                let sent = &body["metadata"]["resourceVersion"];
                if !sent.is_null() && *sent != held["metadata"]["resourceVersion"] {
                    let message = format!(
                        "Operation cannot be fulfilled on {} \\\"{name}\\\": the object has been modified; please apply your changes to the latest version and try again",
                        target.plural
                    );
                    return Some((409, failure(409, "Conflict", &message)));
                }
                if dry_run {
                    return Some((200, body.to_string()));
                }
                self.change(target.plural, body, false);
                (200, self.get(target.plural, target.namespace, name).unwrap_or(Value::Null).to_string())
            }
            ("POST", None, None) => {
                let object = with_namespace(body);
                let name = object["metadata"]["name"].as_str().unwrap_or_default().to_string();
                if self.get(target.plural, target.namespace, &name).is_some() {
                    return Some((
                        409,
                        failure(409, "AlreadyExists", &format!("{} \\\"{name}\\\" already exists", target.plural)),
                    ));
                }
                if !dry_run {
                    self.change(target.plural, object.clone(), false);
                }
                (201, self.get(target.plural, target.namespace, &name).unwrap_or(object).to_string())
            }
            _ => return None,
        })
    }

    fn change(&self, plural: &str, mut object: Value, delete: bool) {
        let &(group, version, kind, _, _) =
            known().find(|k| k.3 == plural).unwrap_or_else(|| panic!("the fake server has no kind {plural}"));
        let mut state = self.state.lock().unwrap();
        state.resource_version += 1;
        let resource_version = state.resource_version;
        let index = match state.objects.iter().position(|(p, _)| p == plural) {
            Some(index) => index,
            None => {
                state.objects.push((plural.to_string(), Vec::new()));
                state.objects.len() - 1
            }
        };
        let objects = &mut state.objects[index].1;
        let existing = objects.iter().position(|o| key(o) == key(&object));
        let kind_of_event = match (delete, existing) {
            (true, Some(at)) => {
                object = objects.remove(at);
                object["metadata"]["resourceVersion"] = json!(resource_version.to_string());
                "DELETED"
            }
            (true, None) => return,
            (false, _) => {
                object["apiVersion"] =
                    json!(if group.is_empty() { version.to_string() } else { format!("{group}/{version}") });
                object["kind"] = json!(kind);
                let name = object["metadata"]["name"].as_str().unwrap_or_default().to_string();
                let metadata = object["metadata"].as_object_mut().expect("metadata");
                metadata.entry("uid").or_insert_with(|| json!(format!("uid-{plural}-{name}")));
                metadata.entry("creationTimestamp").or_insert_with(|| json!("2026-12-01T00:00:00Z"));
                metadata.insert("resourceVersion".to_string(), json!(resource_version.to_string()));
                match existing {
                    Some(at) => {
                        objects[at] = object.clone();
                        "MODIFIED"
                    }
                    None => {
                        objects.push(object.clone());
                        "ADDED"
                    }
                }
            }
        };
        let change = Arc::new(Change {
            resource_version,
            plural: plural.to_string(),
            namespace: object["metadata"]["namespace"].as_str().map(str::to_string),
            line: format!("{}\n", json!({"type": kind_of_event, "object": object})),
        });
        state.log.push(change.clone());
        let _ = self.events.send(change);
    }
}

/// What a request path names below `/api/v1` or `/apis/<group>/<version>`.
struct Target<'a> {
    plural: &'a str,
    namespace: Option<&'a str>,
    name: Option<&'a str>,
    /// A subresource of the object: `scale`, `eviction`.
    sub: Option<&'a str>,
}

fn target<'a>(path: &'a str) -> Option<Target<'a>> {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let rest = match parts.as_slice() {
        ["api", "v1", rest @ ..] => rest,
        ["apis", _, _, rest @ ..] => rest,
        _ => return None,
    };
    let (plural, namespace, name, sub) = match rest {
        [plural] => (*plural, None, None, None),
        ["namespaces", name] => ("namespaces", None, Some(*name), None),
        ["namespaces", namespace, plural] => (*plural, Some(*namespace), None, None),
        ["namespaces", namespace, plural, name] => (*plural, Some(*namespace), Some(*name), None),
        ["namespaces", namespace, plural, name, sub] => (*plural, Some(*namespace), Some(*name), Some(*sub)),
        [plural, name] => (*plural, None, Some(*name), None),
        [plural, name, sub] => (*plural, None, Some(*name), Some(*sub)),
        _ => return None,
    };
    known().any(|k| k.3 == plural).then_some(Target { plural, namespace, name, sub })
}

/// The aggregated discovery document for `/api` (core) or `/apis`.
fn discovery(core: bool, installed: &[String]) -> String {
    let served: Vec<_> =
        KINDS.iter().chain(INSTALLABLE.iter().filter(|k| installed.iter().any(|group| group == k.0))).collect();
    let mut groups: Vec<&str> = served.iter().map(|k| k.0).filter(|g| g.is_empty() == core).collect();
    groups.dedup();
    let items: Vec<Value> = groups
        .into_iter()
        .map(|group| {
            let version = served.iter().find(|k| k.0 == group).map(|k| k.1).unwrap_or("v1");
            let resources: Vec<Value> = served
                .iter()
                .filter(|k| k.0 == group)
                .map(|&&(group, version, kind, plural, namespaced)| {
                    json!({
                        "resource": plural,
                        "responseKind": {"group": group, "version": version, "kind": kind},
                        "scope": if namespaced { "Namespaced" } else { "Cluster" },
                        "singularResource": kind.to_lowercase(),
                        "verbs": ["get", "list", "watch"],
                    })
                })
                .collect();
            let mut item = json!({"versions": [{"version": version, "resources": resources, "freshness": "Current"}]});
            if !core {
                item["metadata"] = json!({"name": group});
            }
            item
        })
        .collect();
    json!({"kind": "APIGroupDiscoveryList", "apiVersion": "apidiscovery.k8s.io/v2", "metadata": {}, "items": items})
        .to_string()
}

async fn serve(mut socket: TcpStream, cluster: Arc<Cluster>) {
    let mut request = Vec::new();
    let mut buffer = [0u8; 2048];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match socket.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buffer[..n]),
        }
    }
    let head = String::from_utf8_lossy(&request).into_owned();
    let mut parts = head.lines().next().unwrap_or_default().split_whitespace();
    let (method, uri) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let (path, query) = uri.split_once('?').unwrap_or((uri, ""));
    let param =
        |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v);
    cluster.state.lock().unwrap().requests.push(format!("{method} {uri}"));
    let login = head.lines().find(|line| line.to_ascii_lowercase().starts_with("authorization:"));
    if let Some(login) = login {
        cluster.state.lock().unwrap().logins.push(login[14..].trim().to_string());
    }
    let behaviour = &cluster.behaviour;
    // The body of a write, as long as the header says.
    let length: usize = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(0);
    let start = request.windows(4).position(|w| w == b"\r\n\r\n").map_or(request.len(), |at| at + 4);
    while request.len() < start + length {
        match socket.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buffer[..n]),
        }
    }
    let body = &request[start.min(request.len())..];
    let written = match target(path) {
        Some(target) if behaviour.writable && method != "GET" => {
            let apply = head.to_ascii_lowercase().contains("application/apply-patch+yaml");
            cluster.write(method, &target, param("dryRun").is_some(), apply, body)
        }
        _ => None,
    };

    // A review is a question, not a write: it is answered whether or
    // not the server takes writes.
    let reviewed = if method == "POST" { review(behaviour, path, body) } else { None };
    if reviewed.is_some() {
        cluster.state.lock().unwrap().reviews.push(serde_json::from_slice(body).unwrap_or(Value::Null));
    }

    let (status, body) = match (method, path, target(path)) {
        _ if reviewed.is_some() => reviewed.unwrap_or_default(),
        _ if written.is_some() => written.unwrap_or_default(),
        ("GET", "/version", _) if behaviour.reject_credentials => (401, failure(401, "Unauthorized", "Unauthorized")),
        ("GET", "/version", _) => (
            200,
            format!(
                "{{\"major\":\"1\",\"minor\":\"34\",\"gitVersion\":\"{VERSION}\",\"gitCommit\":\"0\",\
                 \"gitTreeState\":\"clean\",\"buildDate\":\"2026-01-01T00:00:00Z\",\"goVersion\":\"go1.25\",\
                 \"compiler\":\"gc\",\"platform\":\"linux/amd64\"}}"
            ),
        ),
        ("GET", "/readyz", _) => {
            let mut text = String::from("[+]ping ok\n[+]etcd ok\n");
            for check in &behaviour.failing_checks {
                text.push_str(&format!("[-]{check} failed: reason withheld\n"));
            }
            text.push_str(if behaviour.failing_checks.is_empty() {
                "readyz check passed\n"
            } else {
                "readyz check failed\n"
            });
            (200, text)
        }
        // A range query to Prometheus, passed on to its Service.
        ("GET", _, _) if path.ends_with("/proxy/api/v1/query_range") => {
            let service = path
                .strip_prefix("/api/v1/namespaces/")
                .and_then(|rest| rest.strip_suffix("/proxy/api/v1/query_range"))
                .map(|rest| rest.replacen("/services/", "/", 1));
            let number = |name: &str| param(name).and_then(|value| value.parse::<i64>().ok()).unwrap_or(0);
            let query = param("query").unwrap_or_default();
            if service.is_none() || service != behaviour.prometheus {
                (404, failure(404, "NotFound", "services not found"))
            } else if query.contains("refused") {
                (400, json!({"status": "error", "errorType": "bad_data", "error": "parse error"}).to_string())
            } else {
                prometheus_range(query, number("start"), number("end"), number("step").max(1))
            }
        }
        ("GET", _, _) if path.starts_with("/apis/metrics.k8s.io/") => match &behaviour.metrics {
            None => (404, failure(404, "NotFound", "the server could not find the requested resource")),
            Some(metrics) => {
                let plural = path.rsplit('/').next().unwrap_or_default();
                let items: Vec<&Value> =
                    metrics.iter().filter(|(kind, _)| kind == plural).map(|(_, item)| item).collect();
                (
                    200,
                    json!({"kind": "List", "apiVersion": "metrics.k8s.io/v1beta1", "metadata": {}, "items": items})
                        .to_string(),
                )
            }
        },
        ("GET", _, _) if path.starts_with("/openapi/v3/") => {
            let wanted = path.trim_start_matches("/openapi/v3/");
            match behaviour.openapi.iter().find(|(group_version, _)| group_version == wanted) {
                Some((_, document)) => (200, document.to_string()),
                None => (404, failure(404, "NotFound", "the server could not find the requested resource")),
            }
        }
        ("GET", "/api", _) => (200, discovery(true, &behaviour.groups)),
        ("GET", "/apis", _) => (200, discovery(false, &behaviour.groups)),
        ("GET", _, Some(target))
            if target.name.is_none()
                && (behaviour.forbid.iter().any(|p| p == target.plural)
                    || (behaviour.forbid_namespaces && target.plural == "namespaces")) =>
        {
            let message =
                format!("{0} is forbidden: User \\\"tester\\\" cannot list resource \\\"{0}\\\"", target.plural);
            (403, failure(403, "Forbidden", &message))
        }
        ("GET", _, Some(target)) if target.name.is_none() && matches!(param("watch"), Some("true" | "1")) => {
            let from = param("resourceVersion").and_then(|v| v.parse().ok()).unwrap_or(0);
            watch(socket, cluster.clone(), target, from).await;
            return;
        }
        ("GET", _, Some(target)) if target.sub == Some("log") => {
            let mut name = format!("{}/{}", target.name.unwrap_or_default(), param("container").unwrap_or_default());
            if param("previous") == Some("true") {
                name.push_str("/previous");
            }
            let tail: usize = param("tailLines").and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
            // Lines from a moment on; two timestamps in UTC compare as text.
            let since = param("sinceTime").map(|v| v.replace("%3A", ":").trim_end_matches('Z').to_string());
            cluster.log_queries.lock().unwrap().push(query.to_string());
            let mut written = cluster.written.subscribe();
            let lines: Vec<String> = {
                let logs = cluster.logs.lock().unwrap();
                let lines = logs.iter().find(|(held, _)| *held == name).map(|(_, lines)| lines.clone());
                let mut lines = lines.unwrap_or_default();
                if let Some(since) = &since {
                    lines.retain(|line| line.as_str() >= since.as_str());
                }
                lines[lines.len().saturating_sub(tail)..].to_vec()
            };
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\nconnection: close\r\n\r\n";
            let mut out = head.to_string();
            for line in &lines {
                out.push_str(line);
                out.push('\n');
            }
            if socket.write_all(out.as_bytes()).await.is_err() || param("follow") != Some("true") {
                let _ = socket.shutdown().await;
                return;
            }
            let mut closed = [0u8; 64];
            loop {
                tokio::select! {
                    line = written.recv() => match line {
                        Ok((container, line)) if container == name => {
                            if socket.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                                return;
                            }
                        }
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return,
                    },
                    read = socket.read(&mut closed) => if matches!(read, Ok(0) | Err(_)) {
                        return;
                    },
                }
            }
        }
        ("GET", _, Some(target)) if target.sub.is_none() || target.sub == Some("status") => {
            let state = cluster.state.lock().unwrap();
            let empty = Vec::new();
            let objects = state.objects.iter().find(|(p, _)| p == target.plural).map(|(_, o)| o).unwrap_or(&empty);
            // A field selector of equalities: `spec.nodeName=node-1,involvedObject.name=web`.
            let selector = param("fieldSelector").unwrap_or_default().replace("%3D", "=").replace("%2C", ",");
            let fields: Vec<(String, String)> = selector
                .split(',')
                .filter_map(|pair| pair.split_once('='))
                .map(|(path, value)| (format!("/{}", path.replace('.', "/")), value.to_string()))
                .collect();
            // And a label selector of equalities: `owner=helm,name=web`.
            let labels: Vec<(String, String)> = param("labelSelector")
                .unwrap_or_default()
                .replace("%3D", "=")
                .replace("%2C", ",")
                .split(',')
                .filter_map(|pair| pair.split_once('='))
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            let selected = |o: &Value| {
                fields.iter().all(|(path, value)| o.pointer(path).and_then(Value::as_str) == Some(value.as_str()))
                    && labels.iter().all(|(key, value)| o["metadata"]["labels"][key.as_str()] == value.as_str())
            };
            let in_scope = |o: &&Value| (target.namespace.is_none() || key(o).0 == target.namespace) && selected(o);
            match target.name {
                None => {
                    let items: Vec<&Value> = objects.iter().filter(in_scope).collect();
                    let kind = known().find(|k| k.3 == target.plural).map(|k| k.2).unwrap_or_default();
                    let list = json!({
                        "kind": format!("{kind}List"), "apiVersion": "v1",
                        "metadata": {"resourceVersion": state.resource_version.to_string()},
                        "items": items,
                    });
                    (200, list.to_string())
                }
                Some(name) => match objects.iter().filter(in_scope).find(|o| key(o).1 == name) {
                    Some(object) => (200, object.to_string()),
                    None => (404, failure(404, "NotFound", &format!("{} \\\"{name}\\\" not found", target.plural))),
                },
            }
        }
        // Anything that is not a read is a test bug: Plancia only reads.
        _ => (405, failure(405, "MethodNotAllowed", "the fake server only serves reads of the kinds it knows")),
    };
    let response = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.shutdown().await;
}

/// A watch response: changes after resource version `from`, then every
/// change as it happens, until the client goes away.
async fn watch(mut socket: TcpStream, cluster: Arc<Cluster>, target: Target<'_>, from: u64) {
    let wanted = |change: &Change| {
        change.plural == target.plural
            && (target.namespace.is_none() || change.namespace.as_deref() == target.namespace)
    };
    let mut events = cluster.events.subscribe();
    let backlog: Vec<Arc<Change>> = {
        let state = cluster.state.lock().unwrap();
        state.log.iter().filter(|c| c.resource_version > from && wanted(c)).cloned().collect()
    };
    let mut sent = backlog.last().map_or(from, |c| c.resource_version);
    let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n";
    if socket.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    cluster.open_watches.fetch_add(1, Ordering::SeqCst);
    for change in backlog {
        if socket.write_all(change.line.as_bytes()).await.is_err() {
            break;
        }
    }
    let mut closed = [0u8; 64];
    loop {
        tokio::select! {
            change = events.recv() => match change {
                Ok(change) if change.resource_version > sent && wanted(&change) => {
                    sent = change.resource_version;
                    if socket.write_all(change.line.as_bytes()).await.is_err() {
                        break;
                    }
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            },
            read = socket.read(&mut closed) => if matches!(read, Ok(0) | Err(_)) {
                break;
            },
        }
    }
    cluster.open_watches.fetch_sub(1, Ordering::SeqCst);
}

fn failure(code: u16, reason: &str, message: &str) -> String {
    format!(
        "{{\"kind\":\"Status\",\"apiVersion\":\"v1\",\"metadata\":{{}},\"status\":\"Failure\",\
         \"message\":\"{message}\",\"reason\":\"{reason}\",\"code\":{code}}}"
    )
}
