//! Discovery and the resource store against the fake API server: lists of
//! any kind, live changes in batches, and watches that start and stop on
//! demand.

#[path = "support/fake_apiserver.rs"]
mod fake_apiserver;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fake_apiserver::{Behaviour, FakeApiServer, sample_pod};
use futures::StreamExt;
use plancia_core::{
    ApiCatalog, Catalog, CellValue, ClusterSession, ConnectOptions, DynamicObject, ListView, ObjKey, Query,
    ResourceStore, SessionError, StoreOptions, Update, WatchStatus,
};
use serde_json::json;

const QUICK: StoreOptions =
    StoreOptions { grace: Duration::from_millis(150), batch_interval: Duration::from_millis(20) };

async fn connect(server: &FakeApiServer) -> ClusterSession {
    let catalog = Catalog::from_paths(&[server.kubeconfig()]);
    ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()).await.unwrap()
}

fn query(catalog: &ApiCatalog, name: &str, namespace: Option<&str>) -> Query {
    let kind = catalog.lookup(name).unwrap_or_else(|| panic!("no kind {name}")).clone();
    let metadata_only = ListView::for_kind(&kind, &[]).metadata_only;
    Query::new(kind, namespace.map(str::to_string), metadata_only)
}

/// A consumer of the store's batches that keeps the lists, like the app.
struct Mirror {
    updates: futures::stream::BoxStream<'static, Vec<Update>>,
    lists: HashMap<Query, HashMap<ObjKey, Arc<DynamicObject>>>,
    status: HashMap<Query, WatchStatus>,
    batches: usize,
}

impl Mirror {
    fn new(store: &ResourceStore) -> Self {
        Self { updates: store.updates().boxed(), lists: HashMap::new(), status: HashMap::new(), batches: 0 }
    }

    async fn next_batch(&mut self) {
        let batch = tokio::time::timeout(Duration::from_secs(5), self.updates.next())
            .await
            .expect("a batch within 5 s")
            .expect("the stream never ends");
        self.batches += 1;
        for update in batch {
            let list = self.lists.entry(update.query.clone()).or_default();
            for object in update.applied {
                list.insert(ObjKey::of(&object), object);
            }
            for key in update.deleted {
                list.remove(&key);
            }
            if let Some(status) = update.status {
                self.status.insert(update.query, status);
            }
        }
    }

    /// Take batches until `done` holds.
    async fn until(&mut self, what: &str, done: impl Fn(&Mirror) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(started.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
            self.next_batch().await;
        }
    }

    fn len(&self, query: &Query) -> usize {
        self.lists.get(query).map_or(0, HashMap::len)
    }

    fn is_live(&self, query: &Query) -> bool {
        self.status.get(query) == Some(&WatchStatus::Live)
    }
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn discovery_finds_built_in_and_custom_kinds() {
    let server = FakeApiServer::start(Behaviour::default()).await;
    let catalog = connect(&server).await.discover().await.unwrap();
    let ids: Vec<String> = catalog.kinds().iter().map(|k| k.id()).collect();
    assert_eq!(
        ids,
        [
            "configmaps",
            "events",
            "namespaces",
            "nodes",
            "pods",
            "secrets",
            "services",
            "customresourcedefinitions.apiextensions.k8s.io",
            "deployments.apps",
            "replicasets.apps",
            "applications.argoproj.io",
            "cronjobs.batch",
            "jobs.batch",
            "widgets.example.test",
        ]
    );
    let pods = catalog.lookup("pods").unwrap();
    assert!(pods.namespaced && !pods.custom);
    assert_eq!(pods.api_version(), "v1");
    assert!(!catalog.lookup("nodes").unwrap().namespaced);
    let custom: Vec<String> = catalog.custom().map(|k| k.id()).collect();
    assert_eq!(
        custom,
        ["applications.argoproj.io", "widgets.example.test"],
        "custom kinds are those with a CustomResourceDefinition"
    );
    // Two discovery documents and the CRD list, whatever the number of groups.
    let requests = server.requests();
    assert_eq!(requests.iter().filter(|r| !r.starts_with("GET /version")).count(), 3, "{requests:?}");
}

#[tokio::test]
async fn a_list_loads_then_follows_changes() {
    let server = FakeApiServer::start(Behaviour::default().with_pods(40)).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let store = session.store(QUICK);
    let mut mirror = Mirror::new(&store);

    let pods = query(&catalog, "pods", None);
    let handle = store.subscribe(pods.clone());
    assert_eq!(store.snapshot(&pods).unwrap().1, WatchStatus::Loading);
    mirror.until("the first list", |m| m.is_live(&pods)).await;
    assert_eq!(mirror.len(&pods), 40);
    assert_eq!(store.snapshot(&pods).unwrap().0.len(), 40);

    // The objects are whole, minus managedFields.
    let first = ObjKey::of(&serde_json::from_value(sample_pod(0)).unwrap());
    let object = store.get(&pods, &first).unwrap();
    assert_eq!(object.data["spec"]["containers"][1]["name"], "proxy");
    assert!(object.metadata.managed_fields.is_none());
    assert!(object.metadata.owner_references.is_some());

    // Added, modified and deleted objects arrive.
    let mut changed = sample_pod(0);
    changed["status"]["phase"] = json!("Failed");
    server.apply("pods", changed);
    server.apply("pods", json!({"metadata": {"name": "extra", "namespace": "shop"}, "status": {"phase": "Pending"}}));
    let gone = ObjKey::of(&serde_json::from_value(sample_pod(1)).unwrap());
    server.delete("pods", gone.namespace.as_deref(), &gone.name);
    let extra = ObjKey::new(Some("shop"), "extra");
    mirror
        .until("the changes", |m| {
            let list = &m.lists[&pods];
            list.contains_key(&extra) && !list.contains_key(&gone) && list[&first].data["status"]["phase"] == "Failed"
        })
        .await;
    assert_eq!(mirror.len(&pods), 40);
    assert_eq!(store.snapshot(&pods).unwrap().0.len(), 40);

    // A refresh lists again and keeps the rows meanwhile.
    let lists = |server: &FakeApiServer| {
        server.requests().iter().filter(|r| r.contains("/pods") && !r.contains("watch=")).count()
    };
    let before = lists(&server);
    store.refresh(&pods);
    assert_eq!(store.snapshot(&pods).unwrap().0.len(), 40, "nothing is dropped while the list is read again");
    let started = Instant::now();
    while lists(&server) == before {
        assert!(started.elapsed() < Duration::from_secs(5), "no second list");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    server.apply("pods", json!({"metadata": {"name": "after-refresh", "namespace": "shop"}}));
    let late = ObjKey::new(Some("shop"), "after-refresh");
    mirror.until("the watch after the refresh", |m| m.lists[&pods].contains_key(&late)).await;
    assert_eq!(mirror.len(&pods), 41);
    drop(handle);
}

#[tokio::test]
async fn a_burst_of_changes_arrives_in_few_batches() {
    let server = FakeApiServer::start(Behaviour::default().with_pods(300)).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let options = StoreOptions { grace: Duration::from_secs(5), batch_interval: Duration::from_millis(100) };
    let store = session.store(options);
    let mut mirror = Mirror::new(&store);
    let pods = query(&catalog, "pods", None);
    let _handle = store.subscribe(pods.clone());
    mirror.until("the first list", |m| m.is_live(&pods)).await;

    // A rollout: every pod changes three times in quick succession.
    let before = mirror.batches;
    let started = Instant::now();
    for round in 1..=3 {
        for index in 0..300 {
            let mut pod = sample_pod(index);
            pod["metadata"]["labels"]["round"] = json!(round.to_string());
            server.apply("pods", pod);
        }
    }
    let rolled = |m: &Mirror| {
        m.lists[&pods]
            .values()
            .all(|p| p.metadata.labels.as_ref().unwrap().get("round").map(String::as_str) == Some("3"))
    };
    mirror.until("the rollout", rolled).await;
    let (batches, elapsed) = (mirror.batches - before, started.elapsed());
    // 900 events; at most one batch per 100 ms, plus one for a straggler.
    let most = (elapsed.as_millis() / 100) as usize + 2;
    assert!(batches <= most, "{batches} batches in {elapsed:?}");
    assert_eq!(mirror.len(&pods), 300);
}

#[tokio::test]
async fn watches_start_on_demand_and_stop_after_the_grace_period() {
    let server = FakeApiServer::start(Behaviour::default().with_pods(5)).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let store = session.store(QUICK);
    let mut mirror = Mirror::new(&store);
    let (pods, nodes) = (query(&catalog, "pods", None), query(&catalog, "nodes", None));

    // Nothing is watched until somebody asks.
    assert!(store.watches().is_empty());
    assert_eq!(server.open_watches(), 0);
    assert!(!server.requests().iter().any(|r| r.contains("/pods")));

    // Two users of the same list share one watch.
    let first = store.subscribe(pods.clone());
    let second = store.subscribe(pods.clone());
    mirror.until("pods", |m| m.is_live(&pods)).await;
    eventually("the watch connection", || server.open_watches() == 1).await;
    assert_eq!(store.watches().len(), 1);
    assert_eq!(store.watches()[0].subscribers, 2);

    // One leaves: the watch stays. Both leave: it stays for the grace
    // period, so coming back finds the list still there...
    drop(first);
    drop(second);
    assert_eq!(store.watches()[0].subscribers, 0);
    tokio::time::sleep(QUICK.grace / 3).await;
    let back = store.subscribe(pods.clone());
    assert_eq!(store.snapshot(&pods).unwrap().0.len(), 5, "the list is served from the store");
    tokio::time::sleep(QUICK.grace * 2).await;
    assert_eq!(store.watches().len(), 1, "the earlier grace timer must not stop a watch that is in use again");
    assert_eq!(server.open_watches(), 1);
    let lists = server.requests().iter().filter(|r| r.contains("/pods") && !r.contains("watch=")).count();
    assert_eq!(lists, 1, "one list for both visits");

    // ...and it stops for good once the grace period passes unused, while
    // another kind's watch carries on.
    let _nodes = store.subscribe(nodes.clone());
    drop(back);
    eventually("the pod watch to stop", || store.watches().len() == 1 && server.open_watches() == 1).await;
    assert_eq!(store.watches()[0].query, nodes);
    assert!(store.snapshot(&pods).is_none());

    // Dropping the store stops everything.
    drop(mirror);
    drop(store);
    eventually("every watch to stop", || server.open_watches() == 0).await;
}

#[tokio::test]
async fn namespace_scope_and_metadata_only_lists() {
    let behaviour = Behaviour::default()
        .with_pods(25)
        .with_object("configmaps", json!({"metadata": {"name": "settings", "namespace": "shop"}, "data": {"a": "1"}}))
        .with_object(
            "nodes",
            json!({"metadata": {"name": "node-00"}, "status": {"nodeInfo": {"kubeletVersion": "v1"}}}),
        );
    let server = FakeApiServer::start(behaviour).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let store = session.store(QUICK);
    let mut mirror = Mirror::new(&store);

    // One namespace: only its pods, from the namespaced URL.
    let shop = query(&catalog, "pods", Some("shop"));
    let _shop = store.subscribe(shop.clone());
    mirror.until("shop pods", |m| m.is_live(&shop)).await;
    assert_eq!(mirror.len(&shop), 5);
    assert!(mirror.lists[&shop].keys().all(|k| k.namespace.as_deref() == Some("shop")));
    assert!(server.requests().iter().any(|r| r.starts_with("GET /api/v1/namespaces/shop/pods?")));
    server.apply("pods", json!({"metadata": {"name": "elsewhere", "namespace": "search"}}));
    server.apply("pods", json!({"metadata": {"name": "here", "namespace": "shop"}}));
    mirror.until("the new shop pod", |m| m.len(&shop) == 6).await;

    // A namespace filter on a cluster-scoped kind is ignored.
    let nodes = query(&catalog, "nodes", Some("shop"));
    assert_eq!(nodes.namespace, None);

    // A kind without specific columns is watched as metadata only; the
    // whole object comes from a separate read.
    let widgets = query(&catalog, "widgets", None);
    assert!(widgets.metadata_only);
    server.apply("widgets", json!({"metadata": {"name": "w1", "namespace": "shop"}, "spec": {"size": 3}}));
    let _handle = store.subscribe(widgets.clone());
    mirror.until("widgets", |m| m.is_live(&widgets) && m.len(&widgets) == 1).await;
    let key = ObjKey::new(Some("shop"), "w1");
    assert!(store.get(&widgets, &key).unwrap().data.is_null());
    let whole = session.fetch(&widgets.kind, &key).await.unwrap();
    assert_eq!(whole.data["spec"]["size"], 3);
    let missing = session.fetch(&widgets.kind, &ObjKey::new(Some("shop"), "nope")).await.unwrap_err();
    assert!(matches!(missing, SessionError::Api { code: 404, .. }), "{missing:?}");

    // Its CustomResourceDefinition says which columns to show.
    let columns = session.printer_columns(&widgets.kind).await.unwrap();
    assert_eq!(columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Size", "Ready"]);
    let view = ListView::for_kind(&widgets.kind, &columns);
    assert!(!view.metadata_only);
    assert_eq!(view.cells(&whole)[2], CellValue::Number(3));
    assert!(session.printer_columns(&catalog.lookup("pods").unwrap().clone()).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_forbidden_list_reports_why_and_keeps_trying() {
    let behaviour = Behaviour { forbid: vec!["secrets".into()], ..Behaviour::default() };
    let server = FakeApiServer::start(behaviour).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let store = session.store(QUICK);
    let mut mirror = Mirror::new(&store);
    let secrets = query(&catalog, "secrets", None);
    let _handle = store.subscribe(secrets.clone());
    mirror.until("the failure", |m| matches!(m.status.get(&secrets), Some(WatchStatus::Failed(_)))).await;
    let Some(WatchStatus::Failed(message)) = mirror.status.get(&secrets) else { unreachable!() };
    assert!(message.starts_with("not allowed to watch secrets (403 Forbidden): "), "{message}");
    assert_eq!(mirror.len(&secrets), 0);
    assert!(matches!(store.snapshot(&secrets).unwrap().1, WatchStatus::Failed(_)));
}

/// The size the exit test of M1 names: 5,000 pods load, and stay live.
#[tokio::test]
async fn five_thousand_pods_load_and_stay_live() {
    let server = FakeApiServer::start(Behaviour::default().with_pods(5000)).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let store = session.store(StoreOptions::default());
    let mut mirror = Mirror::new(&store);
    let pods = query(&catalog, "pods", None);
    let started = Instant::now();
    let _handle = store.subscribe(pods.clone());
    mirror.until("5,000 pods", |m| m.is_live(&pods)).await;
    let loaded = started.elapsed();
    assert_eq!(mirror.len(&pods), 5000);
    println!("5,000 pods listed in {loaded:?}, {} batches", mirror.batches);

    let view = ListView::for_kind(&pods.kind, &[]);
    let started = Instant::now();
    let rows: Vec<Vec<CellValue>> = mirror.lists[&pods].values().map(|pod| view.cells(pod)).collect();
    println!("5,000 rows of cells in {:?}", started.elapsed());
    let failing =
        rows.iter().filter(|r| matches!(&r[3], CellValue::Status { label, .. } if label == "CrashLoopBackOff"));
    assert_eq!(failing.count(), 100);

    server.delete("pods", Some("shop"), sample_pod(0)["metadata"]["name"].as_str().unwrap());
    mirror.until("the deletion", |m| m.len(&pods) == 4999).await;
}

/// Prometheus is found among the Services and asked through the API
/// server; an address the user gives is asked directly.
#[tokio::test]
async fn prometheus_is_found_and_gives_a_day_of_history() {
    use plancia_core::prometheus::{Login, Range, Source, Subject, latest_and_peak};
    let open = Login::None;
    let server = FakeApiServer::start(Behaviour::default().with_prometheus("monitoring", "kps-prometheus")).await;
    let session = connect(&server).await;
    let source = session.find_prometheus().await.unwrap().expect("a Prometheus");
    assert_eq!(source.label(), "monitoring/kps-prometheus:9090");

    let now = 1_800_000_000;
    let usage = session.usage_history(&source, &open, &Subject::Cluster, Range::Day, now).await.unwrap();
    assert_eq!(usage.span(), 24 * 3600, "a whole day");
    assert_eq!(usage.cpu.len(), 289, "a reading every five minutes");
    assert_eq!(usage.cpu.last().unwrap().0, now);
    assert_eq!((usage.range, usage.start, usage.end), (Range::Day, now - 24 * 3600, now));
    // Every range comes back whole, in about as many readings.
    for (range, readings) in [(Range::Hour, 241), (Range::SixHours, 361), (Range::Week, 337)] {
        let usage = session.usage_history(&source, &open, &Subject::Cluster, range, now).await.unwrap();
        assert_eq!((usage.span(), usage.cpu.len()), (range.seconds(), readings), "{range:?}");
    }
    // A week's CPU is a rate over the half hour between two readings.
    assert!(server.requests().iter().any(|request| request.contains("step=1800") && request.contains("%5B1800s%5D")));
    let (latest, peak) = latest_and_peak(&usage.memory).unwrap();
    assert!(latest == peak && latest > 1e9, "memory grew to {latest}");
    assert!(server.requests().iter().any(|request| {
        request.starts_with("GET /api/v1/namespaces/monitoring/services/kps-prometheus:9090/proxy/api/v1/query_range?")
    }));

    // Nothing matches: an empty history. A refusal: Prometheus's words.
    let nobody = Subject::Pod(ObjKey::new(Some("shop"), "nothing-here"));
    assert!(session.usage_history(&source, &open, &nobody, Range::Day, now).await.unwrap().is_empty());
    let refused = session.prometheus_range(&source, &open, "refused(", now - 60, now, 15).await.unwrap_err();
    assert_eq!(refused, "parse error");
    // Where it is not, that is said.
    let elsewhere = Source::parse("monitoring/other:9090").unwrap();
    let missing = session.prometheus_range(&elsewhere, &open, "up", now - 60, now, 15).await.unwrap_err();
    assert_eq!(missing, "Prometheus is not where it was looked for");

    // A cluster without one finds none.
    let bare = FakeApiServer::start(Behaviour::default()).await;
    assert_eq!(connect(&bare).await.find_prometheus().await.unwrap(), None);
}

/// A query for one object by name asks the server for that object only,
/// and for a kind that is kept slim it still comes whole.
#[tokio::test]
async fn one_object_is_followed_by_its_name() {
    let server = FakeApiServer::start(Behaviour::with_namespaces(&[("shop", "Active"), ("other", "Active")])).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let store = ResourceStore::new(session.client().clone(), tokio::runtime::Handle::current(), QUICK);
    let mut mirror = Mirror::new(&store);
    let query = Query::named(catalog.lookup("namespaces").unwrap().clone(), None, "shop");
    assert_ne!(query, Query::new(query.kind.clone(), None, false), "it is a watch of its own");
    let _handle = store.subscribe(query.clone());
    mirror.until("the namespace", |mirror| mirror.is_live(&query)).await;
    let names: Vec<&str> = mirror.lists[&query].keys().map(|key| key.name.as_str()).collect();
    assert_eq!(names, ["shop"]);
    let requests = server.requests();
    assert!(
        requests.iter().any(|r| r.contains("/api/v1/namespaces?") && r.contains("fieldSelector=metadata.name%3Dshop")),
        "{requests:?}"
    );
}

/// A Prometheus that answers on its own port and wants a login: the
/// range queries it gets, the `Authorization` header of each, and what
/// it answers (the history only to `wanted`).
async fn guarded_prometheus(wanted: &'static str) -> (String, Arc<std::sync::Mutex<Vec<Option<String>>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let logins = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { return };
            let logins = logins.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut chunk = [0u8; 1024];
                while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut chunk).await {
                        Ok(read) if read > 0 => head.extend_from_slice(&chunk[..read]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let login = head
                    .lines()
                    .find_map(|line| line.to_ascii_lowercase().starts_with("authorization:").then(|| line[14..].trim()))
                    .map(str::to_string);
                let (status, body) = match login.as_deref() == Some(wanted) {
                    true => {
                        let values = json!([[1_800_000_000, "0.5"], [1_800_000_015, "0.75"]]);
                        let result = json!([{"metric": {}, "values": values}]);
                        ("200 OK", json!({"status": "success", "data": {"result": result}}).to_string())
                    }
                    false => ("401 Unauthorized", "<html><h1>401 Authorization Required</h1></html>".to_string()),
                };
                logins.lock().unwrap().push(login);
                let answer = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
            });
        }
    });
    (address, seen)
}

/// A Prometheus at an address that wants a login gets it, and says so
/// when it is wrong or missing. One inside the cluster, asked through the
/// API server, is never sent it.
#[tokio::test]
async fn a_login_goes_to_a_prometheus_at_an_address_and_only_there() {
    use plancia_core::prometheus::{Login, Range, Secret, Source, Subject};
    let server = FakeApiServer::start(Behaviour::default().with_prometheus("monitoring", "prometheus")).await;
    let session = connect(&server).await;
    let now = 1_800_000_015;

    // Basic: the example of RFC 7617.
    let basic = Login::Basic { username: "Aladdin".into(), password: Secret::new("open sesame") };
    let (address, seen) = guarded_prometheus("Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==").await;
    let source = Source::parse(&address).unwrap();
    let series = session.prometheus_range(&source, &basic, "up", now - 15, now, 15).await.unwrap();
    assert_eq!(series, vec![(1_800_000_000, 0.5), (1_800_000_015, 0.75)]);
    let usage = session.usage_history(&source, &basic, &Subject::Cluster, Range::Hour, now).await.unwrap();
    assert_eq!(usage.memory.len(), 2);
    // A wrong password and no login at all are told apart.
    let wrong = Login::Basic { username: "Aladdin".into(), password: Secret::new("open barley") };
    let refused = session.prometheus_range(&source, &wrong, "up", now - 15, now, 15).await.unwrap_err();
    assert_eq!(refused, "Prometheus refused the login");
    let refused = session.usage_history(&source, &wrong, &Subject::Cluster, Range::Day, now).await.unwrap_err();
    assert_eq!(refused, "Prometheus refused the login");
    let asked = session.prometheus_range(&source, &Login::None, "up", now - 15, now, 15).await.unwrap_err();
    assert!(asked.starts_with("Prometheus asks for a login"), "{asked}");
    assert!(!refused.contains("barley") && !asked.contains("html"));
    assert_eq!(seen.lock().unwrap().last(), Some(&None), "no login, no header");

    // A token.
    let (address, _) = guarded_prometheus("Bearer tok-123").await;
    let source = Source::parse(&address).unwrap();
    let bearer = Login::Bearer { token: Secret::new("tok-123") };
    assert_eq!(session.prometheus_range(&source, &bearer, "up", now - 15, now, 15).await.unwrap().len(), 2);
    let refused = session.prometheus_range(&source, &basic, "up", now - 15, now, 15).await.unwrap_err();
    assert_eq!(refused, "Prometheus refused the login");

    // Through the API server the login stays here: the request is made
    // as the kubeconfig says, and answered.
    let inside = session.find_prometheus().await.unwrap().expect("a Prometheus");
    let usage = session.usage_history(&inside, &basic, &Subject::Cluster, Range::Hour, now).await.unwrap();
    assert_eq!(usage.cpu.len(), 241);
    assert!(!server.logins().iter().any(|login| login.contains("QWxhZGRpbjpvcGVuIHNlc2FtZQ")));
}
