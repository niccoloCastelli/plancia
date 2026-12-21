//! Headless tests of the Resources tab of a release: the objects of its
//! manifest, followed live in a fake cluster.

// The same helper file as `tests.rs` includes; each test module has its own copy.
#[allow(clippy::duplicate_mod)]
#[path = "../../../plancia-core/tests/support/fake_apiserver.rs"]
mod fake_apiserver;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fake_apiserver::{Behaviour, FakeApiServer};
use iced::Size;
use iced::futures::StreamExt;
use iced_test::Simulator;
use plancia_core::{Catalog, ClusterSession, ConnectOptions, ObjKey, WatchStatus};
use plancia_ui::font;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use super::live::Live;
use super::{Event, Helm, Tab};
use crate::app::{App, Message, TabId};
use crate::section::Section;

fn simulator(app: &App) -> Simulator<'_, Message> {
    let settings = iced::Settings {
        fonts: font::files().map(Cow::Borrowed).collect(),
        default_font: font::UI,
        ..iced::Settings::default()
    };
    Simulator::with_size(settings, Size::new(1200.0, 800.0), app.view())
}

fn shows(app: &App, texts: &[&str]) {
    let mut ui = simulator(app);
    for text in texts {
        assert!(ui.find(*text).is_ok(), "the view should show {text:?}");
    }
}

/// Draw the screen into `target/snapshots/` for looking at.
fn picture(app: &App, name: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if stale.file_name().to_string_lossy().starts_with(&format!("{name}-")) {
            let _ = std::fs::remove_file(stale.path());
        }
    }
    let mut ui = simulator(app);
    let snapshot = ui.snapshot(&app.iced_theme()).expect("a picture of the screen");
    assert!(snapshot.matches_image(dir.join(name)).expect("the picture is written"));
}

/// A tab connected to the fake cluster, knowing what it serves.
fn connected(runtime: &Runtime, server: &FakeApiServer) -> (App, TabId) {
    let mut app = App::with_catalog(Catalog::from_paths(&[server.kubeconfig()]));
    let _ = app.update(Message::Open(fake_apiserver::CONTEXT.to_string()));
    let id = app.tabs.iter().find(|tab| tab.context == fake_apiserver::CONTEXT).expect("a tab").id;
    let catalog = app.catalog.clone();
    let session = runtime
        .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
        .unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let listed = runtime.block_on(session.namespaces());
    let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
    let api = runtime.block_on(session.discover());
    let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
    (app, id)
}

/// Deliver batches from the tab's store until `done` holds.
fn pump(runtime: &Runtime, app: &mut App, id: TabId, what: &str, done: impl Fn(&App) -> bool) {
    let store = app.tab(id).unwrap().browser.store.clone().expect("a store");
    let started = Instant::now();
    while !done(app) {
        assert!(started.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        let next = async { tokio::time::timeout(Duration::from_millis(500), store.updates().boxed().next()).await };
        if let Ok(Some(batch)) = runtime.block_on(next) {
            let _ = app.update(Message::Resources(id, app.connection(id), Arc::new(batch)));
        }
    }
}

fn helm(app: &App) -> &Helm {
    app.tabs[0].helm.as_ref().expect("the Helm section watches")
}

fn live(app: &App) -> &Live {
    helm(app).detail.as_ref().and_then(|detail| detail.live.as_ref()).expect("the Resources tab follows its objects")
}

/// The lines of the Resources tab, each after two spaces per level, as
/// `name kind ready status restarts`, with what is not known left out.
fn lines(app: &App) -> Vec<String> {
    live(app)
        .lines()
        .iter()
        .map(|line| {
            let mut said = format!("{}{} {}", "  ".repeat(line.depth as usize), line.name, line.kind);
            let status = line.status.as_ref().map(|(_, word)| word.clone());
            let restarts = line.restarts.map(|restarts| format!("{restarts} restarts"));
            let oom = (line.oom > 0).then(|| format!("{} OOM", line.oom));
            for part in [line.ready.clone(), status, restarts, oom].into_iter().flatten() {
                said.push_str(" | ");
                said.push_str(&part);
            }
            said
        })
        .collect()
}

fn position(app: &App, name: &str) -> usize {
    live(app).lines().iter().position(|line| line.name == name).unwrap_or_else(|| panic!("no line {name}"))
}

fn pod(name: &str, ready: bool) -> Value {
    let status = if ready {
        json!({"name": "main", "ready": true, "restartCount": 1, "state": {"running": {"startedAt": "2026-12-01T08:00:00Z"}}})
    } else {
        json!({"name": "main", "ready": false, "restartCount": 7, "state": {"waiting": {"reason": "CrashLoopBackOff"}},
            "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}})
    };
    json!({"metadata": {"name": name, "namespace": "shop", "uid": format!("pod-{name}"), "labels": {"app": "web"},
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "web-1", "uid": "rs-web-1"}]},
        "spec": {"containers": [{"name": "main", "image": "web:1"}]},
        "status": {"phase": "Running", "containerStatuses": [status]}})
}

fn deployment(ready: i64) -> Value {
    json!({"metadata": {"name": "web", "namespace": "shop", "uid": "d-web"}, "spec": {"replicas": 2},
        "status": {"readyReplicas": ready, "updatedReplicas": 2, "availableReplicas": ready}})
}

fn replica_set(ready: i64) -> Value {
    json!({"metadata": {"name": "web-1", "namespace": "shop", "uid": "rs-web-1",
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": "web", "uid": "d-web"}]},
        "spec": {"replicas": 2}, "status": {"replicas": 2, "readyReplicas": ready}})
}

/// A release whose manifest holds a workload, things beside it, an object
/// without a namespace, one the cluster does not have and one of a kind
/// it does not serve.
fn release() -> Value {
    let object = |api: &str, kind: &str, name: &str| {
        format!("---\napiVersion: {api}\nkind: {kind}\nmetadata:\n  name: {name}\n")
    };
    let manifest = [
        object("v1", "Namespace", "shop"),
        object("v1", "ConfigMap", "settings"),
        object("v1", "Secret", "web-tls"),
        object("v1", "Service", "web"),
        object("apps/v1", "Deployment", "web"),
        object("monitoring.coreos.com/v1", "ServiceMonitor", "web"),
    ]
    .concat();
    let release = json!({
        "name": "web", "namespace": "shop", "version": 1,
        "info": {"status": "deployed", "description": "Install complete", "last_deployed": "2026-12-01T10:00:00Z"},
        "chart": {"metadata": {"name": "nginx", "version": "15.1.0", "appVersion": "1.27.0"}, "values": {}},
        "config": {}, "manifest": manifest,
    });
    json!({
        "metadata": {"name": "sh.helm.release.v1.web.v1", "namespace": "shop",
            "labels": {"owner": "helm", "name": "web", "status": "deployed", "version": "1"}},
        "type": "helm.sh/release.v1",
        "data": {"release": plancia_helm::encode(&release)},
    })
}

fn cluster() -> Behaviour {
    Behaviour::with_namespaces(&[("shop", "Active"), ("other", "Active")])
        .with_object("secrets", release())
        .with_object("deployments", deployment(1))
        .with_object("replicasets", replica_set(1))
        .with_object("pods", pod("web-1-a", true))
        .with_object("pods", pod("web-1-b", false))
        .with_object(
            "services",
            json!({"metadata": {"name": "web", "namespace": "shop"},
                "spec": {"type": "ClusterIP", "selector": {"app": "web"}, "ports": [{"port": 80}]}}),
        )
        .with_object("configmaps", json!({"metadata": {"name": "settings", "namespace": "shop"}, "data": {"a": "1"}}))
        // A pod of another namespace is nobody's business here.
        .with_object(
            "pods",
            json!({"metadata": {"name": "stray", "namespace": "other", "labels": {"app": "web"}},
                "spec": {"containers": [{"name": "main"}]}, "status": {"phase": "Pending"}}),
        )
}

#[test]
fn the_resources_of_a_release_show_how_they_stand_and_follow_the_cluster() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let send = |app: &mut App, event| {
        let _ = app.update(Message::Helm(id, event));
    };
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| helm(app).status == WatchStatus::Live);
    send(&mut app, Event::Select(0));
    assert!(helm(&app).detail.as_ref().unwrap().live.is_none(), "nothing is followed before the tab shows");
    send(&mut app, Event::Show(Tab::Resources));
    pump(&runtime, &mut app, id, "the objects", |app| live(app).lines().iter().all(|line| line.status.is_some()));
    pump(&runtime, &mut app, id, "the pods", |app| lines(app).iter().any(|line| line.contains("CrashLoopBackOff")));

    // Every object of the manifest, in its order, with how it stands.
    assert_eq!(
        lines(&app),
        [
            "shop Namespace | Active",
            "settings ConfigMap | Present",
            "web-tls Secret | Missing",
            "web Service | 1/2 | ClusterIP | 8 restarts | 1 OOM",
            "web Deployment | 1/2 | Degraded \u{b7} 1 CrashLoopBackOff | 8 restarts | 1 OOM",
            "web ServiceMonitor | Kind not served",
        ]
    );
    assert!(live(&app).line(position(&app, "web-tls")).unwrap().missing);
    picture(&app, "helm-resources");
    shows(&app, &["settings", "Present", "Missing", "Kind not served", "1 OOM", "READY"]);

    // Only the release's namespace is asked for, Secrets and ConfigMaps
    // without their contents, and the Namespace by its name.
    let mut watched = live(&app).watches();
    watched.sort();
    assert_eq!(
        watched,
        [
            ("ConfigMap", Some("shop"), None),
            ("Deployment", Some("shop"), None),
            ("Namespace", None, Some("shop")),
            ("Pod", Some("shop"), None),
            ("ReplicaSet", Some("shop"), None),
            ("Secret", Some("shop"), None),
            ("Service", Some("shop"), None),
        ]
    );
    let requests = server.requests();
    let asked = |part: &str| requests.iter().any(|request| request.contains(part));
    assert!(asked("/api/v1/namespaces/shop/pods?") && asked("/apis/apps/v1/namespaces/shop/deployments?"));
    assert!(asked("/api/v1/namespaces?") && asked("fieldSelector=metadata.name%3Dshop"), "{requests:?}");
    // (The left menu counts the workloads of the cluster on its own.)
    for whole in ["/api/v1/configmaps?", "/api/v1/services?"] {
        assert!(!asked(whole), "{whole} asks for the whole cluster");
    }

    // A workload opens into its ReplicaSets, pods and containers.
    let at = position(&app, "web-tls");
    send(&mut app, Event::Toggle(at));
    assert_eq!(lines(&app).len(), 6, "nothing is under an object that is missing");
    let deployment_at = live(&app).lines().iter().position(|line| line.kind == "Deployment").unwrap();
    send(&mut app, Event::Toggle(deployment_at));
    let at = position(&app, "web-1");
    send(&mut app, Event::Toggle(at));
    let at = position(&app, "web-1-b");
    send(&mut app, Event::Toggle(at));
    assert_eq!(
        lines(&app)[deployment_at..deployment_at + 5],
        [
            "web Deployment | 1/2 | Degraded \u{b7} 1 CrashLoopBackOff | 8 restarts | 1 OOM",
            "  web-1 ReplicaSet | 1/2 | Degraded \u{b7} 1 CrashLoopBackOff | 8 restarts | 1 OOM",
            "    web-1-a Pod | 1/1 | Running | 1 restarts",
            "    web-1-b Pod | 0/1 | CrashLoopBackOff | 7 restarts | 1 OOM",
            "      main Container | 0/1 | CrashLoopBackOff | 7 restarts | 1 OOM",
        ]
    );
    picture(&app, "helm-resources-open");
    shows(&app, &["web-1-a", "web-1-b", "OOM", "main"]);
    // A wider panel has room for the restarts, and wider still for the kind.
    let titles = |tier| crate::helm_view::resource_columns(tier).into_iter().map(|c| c.title).collect::<Vec<_>>();
    assert_eq!(titles(0), ["Name", "Status", "Ready"]);
    assert_eq!(titles(2), ["Name", "Status", "Ready", "Restarts", "Kind"]);

    // The cluster changes: the pod recovers, an object goes, one arrives.
    server.apply("pods", pod("web-1-b", true));
    server.apply("replicasets", replica_set(2));
    server.apply("deployments", deployment(2));
    server.delete("configmaps", Some("shop"), "settings");
    server.apply("secrets", json!({"metadata": {"name": "web-tls", "namespace": "shop"}, "type": "kubernetes.io/tls"}));
    pump(&runtime, &mut app, id, "the changes", |app| {
        let lines = lines(app);
        lines.contains(&"web Deployment | 2/2 | Healthy | 2 restarts".to_string())
            && lines.contains(&"settings ConfigMap | Missing".to_string())
            && lines.contains(&"web-tls Secret | Present".to_string())
    });
    assert!(lines(&app).contains(&"web Service | 2/2 | ClusterIP | 2 restarts".to_string()));
    assert!(
        lines(&app).contains(&"      main Container | 1/1 | Running | 1 restarts".to_string()),
        "what was open stays open"
    );

    // Leaving the tab lets the watches go; coming back takes them again.
    let followed = |app: &App| {
        let store = app.tab(id).unwrap().browser.store.clone().unwrap();
        store.watches().iter().filter(|watch| watch.query.kind.kind == "Pod" && watch.subscribers > 0).count()
    };
    assert_eq!(followed(&app), 1);
    send(&mut app, Event::Show(Tab::Summary));
    assert!(helm(&app).detail.as_ref().unwrap().live.is_none());
    assert_eq!(followed(&app), 0, "nobody follows the pods once the tab is closed");
    send(&mut app, Event::Show(Tab::Resources));
    assert_eq!(followed(&app), 1);

    // A press on a row leads to the list of its kind, on that object.
    let target = live(&app).line(position(&app, "web-tls")).unwrap().target.clone();
    assert_eq!(target, (String::new(), "Secret".to_string(), ObjKey::new(Some("shop"), "web-tls")));
    let mut ui = simulator(&app);
    ui.click("web-tls").expect("the row of the Secret");
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.iter().any(|message| matches!(message, Message::Reveal(_, group, kind, key)
            if group.is_empty() && kind == "Secret" && key.name == "web-tls")),
        "{messages:?}"
    );
    for message in messages {
        let _ = app.update(message);
    }
    assert!(app.tab(id).unwrap().helm.is_none(), "the list of Secrets took the page");
    assert_eq!(app.tab(id).unwrap().browser.filter, "web-tls");
}

/// A kind the user may not read says so, and a release of an older
/// revision is followed by its own manifest.
#[test]
fn a_kind_that_cannot_be_read_says_so() {
    let runtime = Runtime::new().unwrap();
    let behaviour = Behaviour { forbid: vec!["services".into()], ..cluster() };
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| helm(app).status == WatchStatus::Live);
    let _ = app.update(Message::Helm(id, Event::Select(0)));
    let _ = app.update(Message::Helm(id, Event::Show(Tab::Resources)));
    pump(&runtime, &mut app, id, "the objects", |app| live(app).lines().iter().all(|line| line.status.is_some()));
    assert!(lines(&app).contains(&"web Service | Cannot be read".to_string()), "{:?}", lines(&app));
    assert!(lines(&app).contains(&"settings ConfigMap | Present".to_string()));
}

/// Another release, of one revision, with nothing in its manifest.
fn release_of(namespace: &str, name: &str, status: &str, chart: &str, version: &str, deployed: &str) -> Value {
    let release = json!({
        "name": name, "namespace": namespace, "version": 1,
        "info": {"status": status, "description": "", "last_deployed": deployed},
        "chart": {"metadata": {"name": chart, "version": version, "appVersion": "1.0.0"}, "values": {}},
        "config": {}, "manifest": "",
    });
    json!({
        "metadata": {"name": format!("sh.helm.release.v1.{name}.v1"), "namespace": namespace,
            "labels": {"owner": "helm", "name": name, "status": status, "version": "1"}},
        "type": "helm.sh/release.v1",
        "data": {"release": plancia_helm::encode(&release)},
    })
}

#[test]
fn a_header_sorts_the_releases_and_the_resources_of_one() {
    use plancia_ui::table::Sort;
    let runtime = Runtime::new().unwrap();
    let behaviour = cluster()
        .with_object("secrets", release_of("other", "Cache", "failed", "redis", "9.2.0", "2026-12-05T10:00:00Z"))
        .with_object("secrets", release_of("shop", "api", "deployed", "api", "10.0.1", "2026-12-10T10:00:00Z"))
        .with_object(
            "secrets",
            release_of("other", "queue", "pending-upgrade", "nats", "2.12.0", "2026-11-01T10:00:00Z"),
        );
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    let send = |app: &mut App, event| {
        let _ = app.update(Message::Helm(id, event));
    };
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| helm(app).status == WatchStatus::Live && helm(app).len() == 4);
    let names =
        |app: &App| -> Vec<String> { (0..helm(app).len()).map(|at| helm(app).row(at).unwrap().name.clone()).collect() };
    // By namespace and name while no column sorts.
    assert_eq!(names(&app), ["Cache", "queue", "api", "web"]);
    // By name, whatever its case, with a press on the header.
    let ui = simulator(&app);
    let pressed: Vec<Message> = {
        let mut ui = ui;
        ui.click("NAME").expect("the header of the name");
        ui.into_messages().collect()
    };
    for message in pressed {
        let _ = app.update(message);
    }
    assert_eq!(helm(&app).sort, Some(Sort { column: 0, descending: false }));
    assert_eq!(names(&app), ["api", "Cache", "queue", "web"]);
    // The panel stays on its release wherever its row goes.
    send(&mut app, Event::Select(3));
    send(&mut app, Event::Sort(0));
    assert_eq!(names(&app), ["web", "queue", "Cache", "api"]);
    assert!(helm(&app).is_selected(0) && !helm(&app).is_selected(3));
    // By the version of the chart: 9.2 before 10.0 before 15.1.
    send(&mut app, Event::Sort(3));
    assert_eq!(names(&app), ["queue", "Cache", "api", "web"]);
    // By status: the failed one first, then the one on its way.
    send(&mut app, Event::Sort(5));
    assert_eq!(names(&app), ["Cache", "queue", "api", "web"]);
    // By when it was updated: the latest first.
    send(&mut app, Event::Sort(7));
    assert_eq!(names(&app), ["api", "Cache", "web", "queue"]);
    // The filter keeps the order; a third press gives it up.
    send(&mut app, Event::Filter("deployed".into()));
    assert_eq!(names(&app), ["api", "web"]);
    send(&mut app, Event::Filter(String::new()));
    send(&mut app, Event::Sort(7));
    send(&mut app, Event::Sort(7));
    assert_eq!(
        (helm(&app).sort, names(&app)),
        (None, vec!["Cache".into(), "queue".into(), "api".into(), "web".to_string()])
    );

    // The Resources tab: the objects of the manifest by a column, and
    // under an open one what is under it.
    send(&mut app, Event::Show(Tab::Resources));
    pump(&runtime, &mut app, id, "the objects", |app| live(app).lines().iter().all(|line| line.status.is_some()));
    pump(&runtime, &mut app, id, "the pods", |app| lines(app).iter().any(|line| line.contains("CrashLoopBackOff")));
    let deployment_at = live(&app).lines().iter().position(|line| line.kind == "Deployment").unwrap();
    send(&mut app, Event::Toggle(deployment_at));
    let at = position(&app, "web-1");
    send(&mut app, Event::Toggle(at));
    let short = |app: &App| -> Vec<String> {
        live(app)
            .lines()
            .iter()
            .map(|line| format!("{}{} {}", "  ".repeat(line.depth as usize), line.name, line.kind))
            .collect()
    };
    let unsorted = short(&app);
    assert_eq!(unsorted[..2], ["shop Namespace", "settings ConfigMap"], "in the order of the manifest");
    send(&mut app, Event::SortResources(0));
    assert_eq!(
        short(&app),
        [
            "settings ConfigMap",
            "shop Namespace",
            // Three of one name: as the manifest has them.
            "web Service",
            "web Deployment",
            "  web-1 ReplicaSet",
            "    web-1-a Pod",
            "    web-1-b Pod",
            "web ServiceMonitor",
            "web-tls Secret",
        ]
    );
    // By status: what is degraded, then what is missing or not known,
    // and the pod that crashes before the one that runs.
    send(&mut app, Event::SortResources(1));
    let by_status = short(&app);
    assert_eq!(by_status[..4], ["web Deployment", "  web-1 ReplicaSet", "    web-1-b Pod", "    web-1-a Pod"]);
    // A line still opens where it is, and the order holds when the
    // cluster changes.
    let at = position(&app, "web-1-b");
    send(&mut app, Event::Toggle(at));
    assert_eq!(short(&app)[2..5], ["    web-1-b Pod", "      main Container", "    web-1-a Pod"]);
    // The sort is the tab's, whichever release it shows, and a third
    // press gives it up.
    assert_eq!(helm(&app).resources_sort, Some(Sort { column: 1, descending: false }));
    send(&mut app, Event::Toggle(at));
    send(&mut app, Event::SortResources(1));
    send(&mut app, Event::SortResources(1));
    assert_eq!((live(&app).sort, short(&app)), (None, unsorted));
}
