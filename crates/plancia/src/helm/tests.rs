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

fn hides(app: &App, texts: &[&str]) {
    let mut ui = simulator(app);
    for text in texts {
        assert!(ui.find(*text).is_err(), "the view should not show {text:?}");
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
    let titles = |width: f32| {
        let shown = crate::helm_view::RESOURCE_COLUMNS + crate::helm_view::resource_tier(width);
        crate::helm_view::resource_columns().into_iter().take(shown).map(|c| c.title).collect::<Vec<_>>()
    };
    assert_eq!(titles(400.0), ["Name", "Status", "Ready"]);
    assert_eq!(titles(800.0), ["Name", "Status", "Ready", "Restarts", "Kind"]);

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

/// What `helm install --dry-run -o json` prints for the chart of the
/// tests, with the values the user gave.
fn rendered(theme: &str) -> Box<plancia_helm::Release> {
    Box::new(plancia_helm::release_of(&json!({
        "name": "web", "namespace": "shop", "version": 1,
        "info": {"status": "pending-install", "description": "Dry run complete"},
        "chart": {"metadata": {"name": "web", "version": "1.2.3", "appVersion": "4.5"},
            "values": {"greeting": "hello", "site": {"theme": "light"}}},
        "config": {"site": {"theme": theme}},
        "manifest": format!("---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: web-site\ndata:\n  theme: {theme}\n"),
        "hooks": [{"name": "web-migrate", "kind": "Job", "events": ["pre-install", "pre-upgrade"], "weight": -5,
            "delete_policies": ["before-hook-creation"], "manifest": "kind: Job\n"}],
    })))
}

#[test]
fn a_chart_is_found_previewed_and_installed_from_its_page() {
    use plancia_helm::cli::{Action, Found, Repo};

    use super::install::{Event as Page, Job, Shown, Step};
    use super::{Ask, Effect};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| helm(app).status == WatchStatus::Live && helm(app).len() == 1);
    let kubeconfig = server.kubeconfig();
    // The model is asked directly where the test reads what it would
    // have `helm` do; nothing here starts the command.
    let ask = |app: &mut App, event: Event| {
        let (now, namespaces) = (app.now, app.tabs[0].browser.namespaces.clone());
        app.tabs[0].helm.as_mut().unwrap().update(event, &namespaces, &kubeconfig, fake_apiserver::CONTEXT, now)
    };
    let page = |app: &mut App, event: Page| ask(app, Event::Plan(event));
    fn plan(app: &App) -> &super::install::Plan {
        helm(app).plan.as_ref().expect("the page is open")
    }

    // Without the helm command there is nothing to install with.
    app.tabs[0].helm.as_mut().unwrap().helm = None;
    shows(&app, &["Install a chart"]);
    assert_eq!(ask(&mut app, Event::Install), Effect::None);
    let _ = ask(&mut app, Event::Plan(Page::Back));
    app.tabs[0].helm.as_mut().unwrap().helm = Some("/nonexistent/helm".into());

    // The page opens on the Chart step and asks Helm what it has.
    assert_eq!(ask(&mut app, Event::Install), Effect::Jobs(vec![Job::Repos, Job::Search(String::new())]));
    shows(&app, &["Install a chart", "Reading the repositories...", "Searching...", "Give the chart to install."]);
    let _ = page(&mut app, Page::Repos(Ok(Vec::new())));
    let _ = page(&mut app, Page::Found(String::new(), Ok(Vec::new())));
    shows(&app, &["No repositories to search."]);

    // A repository is added, and its charts are found.
    let _ = page(&mut app, Page::RepoForm(true));
    assert_eq!(page(&mut app, Page::AddRepo), Effect::None, "a repository needs a name and an address");
    let _ = page(&mut app, Page::RepoName("acme".into()));
    let _ = page(&mut app, Page::RepoUrl(" https://charts.acme.io ".into()));
    assert_eq!(
        page(&mut app, Page::AddRepo),
        Effect::Jobs(vec![Job::AddRepo("acme".into(), "https://charts.acme.io".into(), None)])
    );
    assert_eq!(
        page(&mut app, Page::RepoDone(Ok("\"acme\" has been added to your repositories".into()))),
        Effect::Jobs(vec![Job::Repos, Job::Search(String::new())])
    );
    let _ = page(&mut app, Page::Repos(Ok(vec![Repo { name: "acme".into(), url: "https://charts.acme.io".into() }])));
    let found = |name: &str, version: &str| Found {
        name: name.into(),
        version: version.into(),
        app_version: "4.5".into(),
        description: format!("The chart of {name}"),
    };
    assert_eq!(page(&mut app, Page::Search("we".into())), Effect::Jobs(vec![Job::Search("we".into())]));
    // The answer to an older search is not shown.
    let _ = page(&mut app, Page::Found(String::new(), Ok(vec![found("acme/old", "0.1.0")])));
    assert!(plan(&app).found.as_ref().is_some_and(|found| found.as_ref().is_ok_and(Vec::is_empty)));
    let _ = page(&mut app, Page::Found("we".into(), Ok(vec![found("acme/web", "1.2.3"), found("acme/wex", "2.0.0")])));
    shows(
        &app,
        &[
            "acme",
            "https://charts.acme.io",
            "acme/web",
            "The chart of acme/wex",
            "\"acme\" has been added to your repositories",
        ],
    );

    // Removing a repository changes the computer's Helm, so it asks first.
    assert_eq!(page(&mut app, Page::RemoveRepo("acme".into())), Effect::None);
    assert_eq!(helm(&app).ask.as_ref().map(|ask| matches!(ask, Ask::Small(_))), Some(true));
    shows(&app, &["Remove the repository acme?", "Remove"]);
    assert!(!helm(&app).guarded());
    let _ = ask(&mut app, Event::Cancel);
    let _ = page(&mut app, Page::RemoveRepo("acme".into()));
    assert_eq!(ask(&mut app, Event::Confirm), Effect::Jobs(vec![Job::RemoveRepo("acme".into())]));
    let _ = page(&mut app, Page::RepoDone(Ok("\"acme\" has been removed from your repositories".into())));

    // A press on a chart gives it, its newest version and a name.
    assert_eq!(page(&mut app, Page::Pick(0)), Effect::Jobs(vec![Job::Versions("acme/web".into())]));
    let _ = page(&mut app, Page::Versions("acme/web".into(), Ok(vec!["1.2.3".into(), "1.2.0".into()])));
    assert_eq!(
        (plan(&app).chart.as_str(), plan(&app).version.as_str(), plan(&app).name.as_str()),
        ("acme/web", "1.2.3", "web")
    );
    assert_eq!(plan(&app).versions(), ["1.2.3", "1.2.0"]);
    // In the first of the chosen namespaces, or `default`.
    assert_eq!(plan(&app).namespace, "default");
    let _ = page(&mut app, Page::Namespace("shop".into()));
    let _ = page(&mut app, Page::Name("Web".into()));
    shows(&app, &["A release name has only lower-case letters, digits, - and ."]);
    assert_eq!(page(&mut app, Page::Run), Effect::None, "a page with a problem is not run");
    let _ = page(&mut app, Page::Name("web".into()));
    let place = format!("--namespace shop --kube-context fake --kubeconfig {}", kubeconfig.display());
    assert_eq!(
        plan(&app).command(&kubeconfig, "fake"),
        format!("helm install web acme/web --version 1.2.3 --values '<the values>' {place}")
    );
    picture(&app, "helm-install-chart");

    // The values, and the chart's own beside them.
    let _ = page(&mut app, Page::Step(Step::Values));
    assert_eq!(
        page(&mut app, Page::Theirs(true)),
        Effect::Jobs(vec![Job::Defaults("acme/web".into(), "1.2.3".into())])
    );
    shows(&app, &["Reading the chart's values."]);
    let _ =
        page(&mut app, Page::Defaults("acme/web".into(), "1.2.3".into(), Ok("# The words.\ngreeting: hello\n".into())));
    shows(&app, &["The values the chart comes with. Yours override them key by key."]);
    assert_eq!(page(&mut app, Page::Theirs(true)), Effect::None, "they are read once");
    let _ = page(&mut app, Page::Theirs(false));

    // Values that were written are not dropped without a word.
    let typed = iced::widget::text_editor::Edit::Paste(Arc::new("site:\n  theme: dark\n".to_string()));
    let _ =
        page(&mut app, Page::Values(plancia_ui::editor::Event::Action(iced::widget::text_editor::Action::Edit(typed))));
    assert!(plan(&app).is_dirty());
    assert_eq!(page(&mut app, Page::Back), Effect::None);
    shows(&app, &["Discard the values?", "Discard"]);
    let _ = ask(&mut app, Event::Cancel);
    assert!(helm(&app).plan.is_some() && helm(&app).ask.is_none());

    // Next leads on, and arriving at the Preview step asks Helm for it:
    // the values go to a file for Helm, and what it rendered shows.
    let _ = page(&mut app, Page::Step(Step::Chart));
    assert_eq!(page(&mut app, Page::Next), Effect::None);
    assert_eq!(plan(&app).step, Step::Values);
    let Effect::Jobs(jobs) = page(&mut app, Page::Next) else { panic!("a preview is asked of helm") };
    let [Job::Preview(serial, Action::Install { chart, values, .. }, target, None)] = jobs.as_slice() else {
        panic!("one preview: {jobs:?}")
    };
    assert_eq!((chart.as_str(), target.name.as_str(), target.namespace.as_str()), ("acme/web", "web", "shop"));
    assert!(values.is_file(), "the values are in a file");
    std::fs::remove_file(values).unwrap();
    assert!(plan(&app).previewing && plan(&app).step == Step::Preview);
    shows(&app, &["Helm is rendering the chart."]);
    let made = super::install::Preview::of(*rendered("dark"), None);
    let _ = page(&mut app, Page::Previewed(*serial, Ok(super::Handoff::new(made))));
    shows(
        &app,
        &[
            "web 1.2.3",
            "1 hook",
            "The values the chart would compute with, against the ones it comes with.",
            "  theme: light",
            "  theme: dark",
        ],
    );
    picture(&app, "helm-install-preview");
    let _ = page(&mut app, Page::Shown(Shown::Hooks));
    shows(
        &app,
        &["web-migrate", "Job", "Runs at pre-install, pre-upgrade, weight -5. Deleted on before-hook-creation"],
    );
    let _ = page(&mut app, Page::RunHooks(false));
    shows(
        &app,
        &[
            "Hooks are turned off in the Chart step: none of these would run.",
            "The chart, the release or the values changed since this preview.",
        ],
    );
    let _ = page(&mut app, Page::RunHooks(true));
    let _ = page(&mut app, Page::Previewed(serial + 2, Err("chart \"web\" not found".into())));
    shows(&app, &["The chart could not be rendered. Helm said: chart \"web\" not found"]);

    // Install runs the command; a failure stays on the page, in Helm's words.
    let Effect::Run(Action::Install { values, .. }, target, label) = page(&mut app, Page::Run) else {
        panic!("helm is run")
    };
    std::fs::remove_file(values).unwrap();
    assert_eq!((target.name.as_str(), label.as_str()), ("web", "Install"));
    assert!(helm(&app).running);
    assert_eq!(page(&mut app, Page::Run), Effect::None, "not twice at once");
    let _ = ask(&mut app, Event::Ran("Install".into(), Err("INSTALLATION FAILED: cannot reuse a name".into())));
    assert!(!helm(&app).running && helm(&app).toasts.is_empty());
    shows(&app, &["Install failed. Helm said: INSTALLATION FAILED: cannot reuse a name"]);
    // Done, the page closes on the releases, and the new one opens when it is listed.
    let Effect::Run(Action::Install { values, .. }, ..) = page(&mut app, Page::Run) else { panic!("helm is run") };
    std::fs::remove_file(values).unwrap();
    let _ = ask(&mut app, Event::Ran("Install".into(), Ok("NAME: web\nSTATUS: deployed".into())));
    assert!(helm(&app).plan.is_none());
    shows(&app, &["Releases", "NAME: web"]);

    // A protected cluster asks a plain question before it installs.
    app.tabs[0].helm.as_mut().unwrap().protect.name = Some("fake".into());
    let _ = ask(&mut app, Event::Install);
    for event in [Page::Chart("oci://ghcr.io/acme/web".into()), Page::Name("web2".into())] {
        let _ = page(&mut app, event);
    }
    assert_eq!(page(&mut app, Page::Run), Effect::None);
    let Some(Ask::Deploy(question)) = &helm(&app).ask else { panic!("a question") };
    assert_eq!(question.title, "Install web2?");
    assert!(!helm(&app).guarded() && !helm(&app).running, "the name of the cluster is not wanted");
    let Effect::Run(Action::Install { chart, values, .. }, ..) = ask(&mut app, Event::Confirm) else {
        panic!("helm is run after the question")
    };
    std::fs::remove_file(values).unwrap();
    assert_eq!(chart, "oci://ghcr.io/acme/web");
    let _ = ask(&mut app, Event::Ran("Install".into(), Ok(String::new())));

    // A read-only cluster has no install page.
    let model = app.tabs[0].helm.as_mut().unwrap();
    (model.protect.name, model.protect.read_only) = (None, true);
    assert_eq!(ask(&mut app, Event::Install), Effect::None);
    assert!(helm(&app).plan.is_none());
    app.tabs[0].helm.as_mut().unwrap().protect.read_only = false;

    // An upgrade is the same page on a release: its name and namespace
    // are fixed, the chart is the user's to give, and the preview is
    // set against the release as it is.
    // The install above opened the side panel on the release of its name.
    assert!(helm(&app).detail.as_ref().is_some_and(|detail| detail.name == "web" && detail.release.is_some()));
    assert_eq!(ask(&mut app, Event::Upgrade), Effect::Jobs(vec![Job::Repos, Job::Search("nginx".into())]));
    shows(
        &app,
        &[
            "Upgrade web",
            "nginx 15.1.0, revision 1",
            "Helm does not record where a chart came from: give the chart as helm upgrade takes it.",
        ],
    );
    let _ = page(&mut app, Page::Name("other".into()));
    assert_eq!((plan(&app).name.as_str(), plan(&app).namespace.as_str()), ("web", "shop"));
    let _ = page(&mut app, Page::Chart("acme/web".into()));
    let Effect::Jobs(jobs) = page(&mut app, Page::Preview) else { panic!("a preview") };
    let [Job::Preview(serial, Action::Upgrade { values, .. }, _, Some(current))] = jobs.as_slice() else {
        panic!("{jobs:?}")
    };
    let current = current.clone();
    std::fs::remove_file(values).unwrap();
    let made = super::install::Preview::of(*rendered("dark"), Some(&current));
    let _ = page(&mut app, Page::Previewed(*serial, Ok(super::Handoff::new(made))));
    shows(&app, &["The values the chart would compute with, against the ones the release computes with now."]);
    let _ = page(&mut app, Page::Shown(Shown::Manifest));
    shows(&app, &["What would change in the manifest of the release.", "  name: web-site"]);
    // On a protected cluster an upgrade asks the same plain question
    // as an install; Cancel leaves the page as it was.
    app.tabs[0].helm.as_mut().unwrap().protect.name = Some("fake".into());
    assert_eq!(page(&mut app, Page::Run), Effect::None);
    let Some(Ask::Deploy(question)) = &helm(&app).ask else { panic!("a question") };
    assert_eq!((question.title.as_str(), question.action.as_str()), ("Upgrade web?", "Upgrade web"));
    assert!(question.objects[0].starts_with("helm upgrade web acme/web"), "{:?}", question.objects);
    assert!(!helm(&app).guarded() && !helm(&app).running, "the name of the cluster is not wanted");
    shows(
        &app,
        &[
            "Upgrade web?",
            "Helm upgrades the release in this protected cluster to the chart and the values of the page.",
        ],
    );
    let _ = ask(&mut app, Event::Cancel);
    assert!(helm(&app).plan.is_some() && !helm(&app).running);
    let _ = page(&mut app, Page::Run);
    let Effect::Run(Action::Upgrade { values, .. }, _, label) = ask(&mut app, Event::Confirm) else {
        panic!("helm is run after the question")
    };
    std::fs::remove_file(values).unwrap();
    assert_eq!(label, "Upgrade");
    let _ = ask(&mut app, Event::Ran("Upgrade".into(), Err("not run in this test".into())));
    let _ = ask(&mut app, Event::CloseRun);
    // On any other cluster it runs at once.
    app.tabs[0].helm.as_mut().unwrap().protect.name = None;
    let Effect::Run(Action::Upgrade { values, .. }, _, label) = page(&mut app, Page::Run) else {
        panic!("helm is run")
    };
    std::fs::remove_file(values).unwrap();
    assert_eq!(label, "Upgrade");
    let _ = ask(&mut app, Event::Ran("Upgrade".into(), Ok("Release \"web\" has been upgraded.".into())));
    assert!(helm(&app).plan.is_none());
}

#[test]
fn a_command_is_followed_while_it_runs_and_says_what_holds_it() {
    use plancia_core::Level;
    use plancia_helm::cli::Action;

    use super::Effect;
    let runtime = Runtime::new().unwrap();
    // The ConfigMap of the release was told to go and a finalizer keeps it.
    let held = json!({"metadata": {"name": "settings", "namespace": "shop",
        "deletionTimestamp": "2026-12-22T10:00:00Z", "finalizers": ["example.com/hold"]}, "data": {"a": "1"}});
    let behaviour = Behaviour::with_namespaces(&[("shop", "Active")])
        .with_object("secrets", release())
        .with_object("deployments", deployment(1))
        .with_object("replicasets", replica_set(1))
        .with_object("pods", pod("web-1-a", true))
        .with_object("configmaps", held);
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| helm(app).status == WatchStatus::Live && helm(app).len() == 1);
    app.tabs[0].helm.as_mut().unwrap().helm = Some("/nonexistent/helm".into());
    let kubeconfig = server.kubeconfig();
    let ask = |app: &mut App, event: Event| {
        let (now, namespaces) = (app.now, app.tabs[0].browser.namespaces.clone());
        app.tabs[0].helm.as_mut().unwrap().update(event, &namespaces, &kubeconfig, fake_apiserver::CONTEXT, now)
    };
    fn run(app: &App) -> &super::run::Run {
        helm(app).run.as_ref().expect("a command is followed")
    }

    // An uninstall is followed from the moment it starts, on the objects of the release.
    let _ = ask(&mut app, Event::Select(0));
    let _ = ask(&mut app, Event::Uninstall);
    let Effect::Run(Action::Uninstall, target, _) = ask(&mut app, Event::Confirm) else { panic!("helm is run") };
    assert_eq!(target.name, "web");
    assert!(helm(&app).running && helm(&app).is_busy());
    shows(&app, &["Uninstalling web", "Objects of the release", "Helm has said nothing yet."]);
    pump(&runtime, &mut app, id, "the objects of the release", |app| {
        run(app).live.as_ref().is_some_and(|live| live.lines().iter().all(|line| line.status.is_some()))
    });

    // What Helm says is kept line by line, what it repeats once.
    for line in ["deleting release: name=web", "waiting for resource: name=web", "waiting for resource: name=web"] {
        let _ = ask(&mut app, Event::Said(line.into()));
    }
    assert_eq!(run(&app).said, ["deleting release: name=web", "waiting for resource: name=web"]);
    assert_eq!(run(&app).patience(), None);
    let _ = ask(&mut app, Event::Said("waiting for resources: count=2 timeout=5m0s".into()));
    assert_eq!(run(&app).patience().as_deref(), Some("5m"));
    shows(&app, &["Closing Plancia ends this command."]);

    // Quitting would end Helm halfway: it asks first, and Cancel stays.
    let _ = app.update(Message::Quit);
    assert!(app.quit_ask);
    shows(&app, &["Quit while Helm is running?", "Quit"]);
    // Cancel has the focus: Enter stays, and only a step to Quit quits.
    assert_eq!(app.shell.dialog_button, Some(plancia_ui::confirm::CANCEL));
    picture(&app, "helm-quit-question");
    let enter = iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter);
    let _ = app.update(Message::Shell(crate::shell::Msg::Key(enter, Default::default(), false)));
    assert!(!app.quit_ask && helm(&app).running);
    let _ = app.update(Message::Quit);
    assert_eq!(app.shell.dialog_button, Some(plancia_ui::confirm::CANCEL));
    let _ = app.update(Message::QuitAnswered(false));
    assert!(!app.quit_ask && helm(&app).running);
    // The window's own close asks the same, with no tray to go to.
    let _ = app.update(Message::CloseRequested);
    assert!(app.quit_ask);
    let _ = app.update(Message::Dismiss);
    assert!(!app.quit_ask);

    // The object a finalizer keeps is what holds the uninstall, in so many words.
    let stuck = run(&app).held();
    assert_eq!(stuck.len(), 1, "{stuck:?}");
    assert_eq!(
        (stuck[0].kind.as_str(), stuck[0].name.as_str(), stuck[0].level),
        ("ConfigMap", "settings", Level::Warning)
    );
    assert_eq!(stuck[0].word, "Deleting, held by finalizer example.com/hold");
    shows(
        &app,
        &[
            "One object holds this back",
            "ConfigMap settings cannot be deleted: it is held by finalizer example.com/hold. It stays until whatever \
             set that finalizer takes it away, or the finalizer is removed from the object by hand.",
        ],
    );
    // What Helm said is on the page as text that can be selected (which
    // the simulator does not read): line by line, the newest last.
    assert!(simulator(&app).find(iced_test::selector::id(plancia_ui::output::TEXT_ID)).is_ok());
    assert!(run(&app).output.text().starts_with("deleting release: name=web\nwaiting for resource: name=web\n"));
    // A right click in it opens Copy and Select all; the keys walk the
    // menu, and Copy puts the selected lines on the clipboard.
    {
        use iced::keyboard::key::Named;
        use iced::keyboard::{Key, Modifiers};
        use plancia_ui::output::{Command, Event as Output};
        let key = |app: &mut App, named| {
            let _ = app.update(Message::Shell(crate::shell::Msg::Key(Key::Named(named), Modifiers::empty(), false)));
        };
        let _ = ask(&mut app, Event::RunOutput(Output::Menu(iced::Point::new(40.0, 20.0))));
        shows(&app, &["Copy", "Select all"]);
        // Nothing is selected: the arrow goes past Copy to Select all.
        key(&mut app, Named::ArrowDown);
        key(&mut app, Named::Enter);
        assert!(run(&app).output.menu.is_none());
        let said = run(&app).said.join("\n");
        assert_eq!(run(&app).output.selection().as_deref(), Some(said.as_str()));
        let _ = ask(&mut app, Event::RunOutput(Output::Menu(iced::Point::new(40.0, 20.0))));
        assert_eq!(ask(&mut app, Event::RunOutput(Output::Run(Command::Copy))), Effect::Copy(said));
        shows(&app, &["Copied"]);
        // Escape closes the menu and leaves the page of the command.
        let _ = ask(&mut app, Event::RunOutput(Output::Menu(iced::Point::new(40.0, 20.0))));
        key(&mut app, Named::Escape);
        assert!(run(&app).output.menu.is_none() && !run(&app).hidden);
    }
    picture(&app, "helm-run-held");

    // Back at the releases it goes on, with a strip that leads back.
    let _ = ask(&mut app, Event::ShowRun(false));
    shows(&app, &["Releases", "Uninstalling web", "Show"]);
    let _ = ask(&mut app, Event::CloseRun);
    assert!(helm(&app).run.is_some(), "a command that runs is not put away");
    let _ = ask(&mut app, Event::ShowRun(true));

    // Helm is done, the objects are not all gone: the page stays and says so.
    let _ = ask(&mut app, Event::Ran("Uninstall".into(), Ok("release \"web\" uninstalled".into())));
    assert!(!helm(&app).running && helm(&app).is_busy());
    let left = run(&app).remaining();
    assert!(left >= 2 && !run(&app).all_gone(), "{left} left");
    shows(
        &app,
        &[
            &format!("Uninstalled web, {left} objects left"),
            &format!("{left} objects are still in the cluster"),
            "ConfigMap settings cannot be deleted: it is held by finalizer example.com/hold. It stays until whatever \
             set that finalizer takes it away, or the finalizer is removed from the object by hand.",
        ],
    );
    let _ = ask(&mut app, Event::CloseRun);
    assert!(helm(&app).run.is_none() && !helm(&app).is_busy());

    // A command that fails keeps its page, with what Helm said in full.
    let _ = ask(&mut app, Event::Rollback(1));
    let Effect::Run(Action::Rollback(1), ..) = ask(&mut app, Event::Confirm) else { panic!("helm is run") };
    shows(&app, &["Rolling back web"]);
    let _ = ask(&mut app, Event::ShowRun(false));
    let failed = "ROLLBACK FAILED: resource Deployment/shop/web not ready\ncontext deadline exceeded";
    let _ = ask(&mut app, Event::Ran("Roll back".into(), Err(failed.into())));
    shows(&app, &["Rollback of web failed", &format!("Roll back failed. Helm said: {failed}")]);
    let _ = ask(&mut app, Event::CloseRun);

    // One that succeeds leaves no page behind.
    let _ = ask(&mut app, Event::Rollback(1));
    let _ = ask(&mut app, Event::Confirm);
    let _ = ask(&mut app, Event::Ran("Roll back".into(), Ok("Rollback was a success! Happy Helming!".into())));
    assert!(helm(&app).run.is_none());
    shows(&app, &["Releases", "Rollback was a success! Happy Helming!"]);
}

/// A repository or a registry that wants a login: it is typed on the
/// install page, kept with Plancia's logins (never on the page, in the
/// command or in what is printed for debugging), and lent to Helm.
#[test]
fn the_logins_of_repositories_and_registries_are_kept_by_plancia() {
    use plancia_core::prometheus::Secret;
    use plancia_core::{HelmKind, HelmLogin};
    use plancia_helm::cli::Repo;

    use super::install::{Event as Page, Job};
    use super::{Ask, Effect};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| helm(app).status == WatchStatus::Live);
    app.tabs[0].helm.as_mut().unwrap().helm = Some("/nonexistent/helm".into());
    let kubeconfig = server.kubeconfig();
    // Asked directly, the model says what it would have `helm` do.
    let ask = |app: &mut App, event: Event| {
        let (now, namespaces) = (app.now, app.tabs[0].browser.namespaces.clone());
        app.tabs[0].helm.as_mut().unwrap().update(event, &namespaces, &kubeconfig, fake_apiserver::CONTEXT, now)
    };
    // Through the app, what the model asks for is done (the tasks that
    // would start `helm` are dropped).
    let page = |app: &mut App, event: Page| {
        let _ = app.update(Message::Helm(id, Event::Plan(event)));
    };
    let login = |name: &str, password: &str| HelmLogin {
        name: name.into(),
        username: "ada".into(),
        password: Secret::new(password),
    };

    let _ = app.update(Message::Helm(id, Event::Install));
    page(&mut app, Page::Repos(Ok(Vec::new())));
    shows(&app, &["Repositories", "Registry logins", "Add a registry login"]);

    // A repository with a login: the password is typed hidden.
    page(&mut app, Page::RepoForm(true));
    page(&mut app, Page::RepoName("acme".into()));
    page(&mut app, Page::RepoUrl("https://charts.acme.io".into()));
    // The fields have their labels, and the note names where the
    // logins are on this computer: the file here, the keyring where
    // there is one.
    shows(&app, &["Name", "Address", "User name (optional)", "Password or token (optional)"]);
    let in_file = "The login is kept in logins.toml beside Plancia's settings, in a file only you can read. The \
                   helm command in a terminal does not have it.";
    let in_keyring = "The login is kept in the system keyring. The helm command in a terminal does not have it.";
    assert!(matches!(app.logins_place, plancia_core::vault::Place::File(_)));
    shows(&app, &[in_file]);
    app.logins_place = plancia_core::vault::Place::Keyring;
    shows(&app, &[in_keyring]);
    hides(&app, &[in_file]);
    page(&mut app, Page::RepoUser(" ada ".into()));
    page(&mut app, Page::RepoPassword(Secret::new("pw-9f3")));
    hides(&app, &["pw-9f3"]);
    page(&mut app, Page::Reveal(true));
    shows(&app, &["pw-9f3"]);
    page(&mut app, Page::Reveal(false));
    let effect = ask(&mut app, Event::Plan(Page::AddRepo));
    let wanted = Job::AddRepo("acme".into(), "https://charts.acme.io".into(), Some(login("acme", "pw-9f3")));
    assert_eq!(effect, Effect::Jobs(vec![wanted]));
    assert!(!format!("{effect:?}").contains("pw-9f3"), "a job printed for debugging hides the password");

    // Helm refuses: nothing is kept, and the form stays to be mended.
    page(&mut app, Page::RepoDone(Err("401 Unauthorized".into())));
    assert_eq!(app.logins.helm(HelmKind::Repository), &Vec::new());
    assert!(helm(&app).plan.as_ref().unwrap().repo_form.is_some());

    // Helm takes it: the login is kept, lent from now on, and the
    // repository says whose login it has.
    let _ = ask(&mut app, Event::Plan(Page::AddRepo));
    page(&mut app, Page::RepoDone(Ok("\"acme\" has been added to your repositories".into())));
    assert_eq!(app.logins.helm(HelmKind::Repository), &vec![login("acme", "pw-9f3")]);
    assert_eq!(helm(&app).access.repositories, vec![login("acme", "pw-9f3")]);
    assert_eq!(helm(&app).plan.as_ref().unwrap().access, helm(&app).access);
    page(&mut app, Page::Repos(Ok(vec![Repo { name: "acme".into(), url: "https://charts.acme.io".into() }])));
    shows(&app, &["acme", "https://charts.acme.io", "Signed in as ada"]);
    hides(&app, &["pw-9f3"]);

    // A password that ran out is typed again on the repository's line:
    // the user name is there, the password never is.
    shows(&app, &["Change login"]);
    page(&mut app, Page::ChangeLogin(HelmKind::Repository, "acme".into()));
    shows(&app, &["User name", "Password or token", "ada", "Save login"]);
    hides(&app, &["pw-9f3", "Change login", "User name (optional)"]);
    page(&mut app, Page::KeepLogin);
    assert_eq!(app.logins.helm(HelmKind::Repository), &vec![login("acme", "")], "an empty password is one too");
    page(&mut app, Page::ChangeLogin(HelmKind::Repository, "acme".into()));
    page(&mut app, Page::RepoPassword(Secret::new("pw-new")));
    page(&mut app, Page::ChangeCancel);
    assert_eq!(app.logins.helm(HelmKind::Repository), &vec![login("acme", "")]);
    page(&mut app, Page::ChangeLogin(HelmKind::Repository, "acme".into()));
    page(&mut app, Page::RepoUser("ci".into()));
    page(&mut app, Page::RepoPassword(Secret::new("pw-new")));
    page(&mut app, Page::KeepLogin);
    let changed = HelmLogin { name: "acme".into(), username: "ci".into(), password: Secret::new("pw-new") };
    assert_eq!(app.logins.helm(HelmKind::Repository), &vec![changed.clone()]);
    assert_eq!(helm(&app).access.repositories, vec![changed]);
    shows(&app, &["Signed in as ci", "Change login"]);
    hides(&app, &["pw-new", "Save login"]);

    // A repository without a login can be given one the same way.
    page(
        &mut app,
        Page::Repos(Ok(vec![
            Repo { name: "acme".into(), url: "https://charts.acme.io".into() },
            Repo { name: "open".into(), url: "https://charts.open.example".into() },
        ])),
    );
    shows(&app, &["Add login", "Change login"]);
    page(&mut app, Page::ChangeLogin(HelmKind::Repository, "open".into()));
    page(&mut app, Page::KeepLogin);
    assert_eq!(app.logins.helm(HelmKind::Repository).len(), 1, "a login needs a user name");
    page(&mut app, Page::RepoUser("bob".into()));
    page(&mut app, Page::KeepLogin);
    assert_eq!(app.logins.helm(HelmKind::Repository).len(), 2);
    shows(&app, &["Signed in as bob"]);
    hides(&app, &["Add login"]);
    app.logins.forget_helm(HelmKind::Repository, "open");
    page(&mut app, Page::Repos(Ok(vec![Repo { name: "acme".into(), url: "https://charts.acme.io".into() }])));

    // Removed from Helm, its login goes with it.
    page(&mut app, Page::RemoveRepo("acme".into()));
    assert_eq!(ask(&mut app, Event::Confirm), Effect::Jobs(vec![Job::RemoveRepo("acme".into())]));
    page(&mut app, Page::RepoDone(Ok("\"acme\" has been removed from your repositories".into())));
    assert_eq!(app.logins.helm(HelmKind::Repository), &Vec::new());
    assert!(helm(&app).access.is_empty());

    // A registry: its host is what was typed, however it was typed.
    page(&mut app, Page::RegistryForm(true));
    page(&mut app, Page::RegistryHost("oci://GHCR.io/acme/web".into()));
    page(&mut app, Page::KeepRegistry);
    assert!(app.logins.is_empty(), "a login needs a user name");
    page(&mut app, Page::RegistryUser("ada".into()));
    page(&mut app, Page::RegistryPassword(Secret::new("tok-77x")));
    hides(&app, &["tok-77x"]);
    page(&mut app, Page::KeepRegistry);
    assert_eq!(app.logins.helm(HelmKind::Registry), &vec![login("ghcr.io", "tok-77x")]);
    assert_eq!(helm(&app).access.registries, vec![login("ghcr.io", "tok-77x")]);
    shows(&app, &["ghcr.io", "Signed in as ada", "Add a registry login"]);
    hides(&app, &["tok-77x"]);

    // Both kinds side by side, and a login being typed, for looking at.
    page(&mut app, Page::RepoForm(true));
    page(&mut app, Page::RepoName("acme".into()));
    page(&mut app, Page::RepoUrl("https://charts.acme.io".into()));
    page(&mut app, Page::RepoUser("ada".into()));
    page(&mut app, Page::RepoPassword(Secret::new("pw-9f3")));
    let _ = ask(&mut app, Event::Plan(Page::AddRepo));
    page(&mut app, Page::RepoDone(Ok("\"acme\" has been added to your repositories".into())));
    page(&mut app, Page::Repos(Ok(vec![Repo { name: "acme".into(), url: "https://charts.acme.io".into() }])));
    page(&mut app, Page::RepoForm(true));
    page(&mut app, Page::RepoName("internal".into()));
    page(&mut app, Page::RepoUrl("https://charts.internal.example".into()));
    page(&mut app, Page::RepoUser("ci-reader".into()));
    page(&mut app, Page::RepoPassword(Secret::new("pw-9f3")));
    // Each state in both themes.
    let both = |app: &mut App, name: &str| {
        for (appearance, theme) in [(crate::app::Appearance::Dark, "dark"), (crate::app::Appearance::Light, "light")] {
            while app.appearance != appearance {
                let _ = app.update(Message::CycleAppearance);
            }
            picture(app, &format!("{name}-{theme}"));
        }
    };
    both(&mut app, "helm-logins-repository");
    page(&mut app, Page::RepoForm(false));
    // The registry's other login, with its form open.
    page(&mut app, Page::ChangeLogin(HelmKind::Registry, "ghcr.io".into()));
    shows(&app, &["Registry", "User name", "Password or token", "Save login", in_keyring]);
    hides(&app, &["tok-77x"]);
    page(&mut app, Page::RegistryPassword(Secret::new("tok-88y")));
    both(&mut app, "helm-logins-registry");
    page(&mut app, Page::KeepRegistry);
    assert_eq!(app.logins.helm(HelmKind::Registry), &vec![login("ghcr.io", "tok-88y")]);

    // Forgetting it asks first: Plancia keeps it nowhere else.
    page(&mut app, Page::ForgetRegistry("ghcr.io".into()));
    assert!(matches!(helm(&app).ask, Some(Ask::Small(_))));
    shows(&app, &["Remove the login for ghcr.io?", "Remove"]);
    both(&mut app, "helm-logins-forget");
    let _ = app.update(Message::Helm(id, Event::Cancel));
    assert_eq!(app.logins.helm(HelmKind::Registry).len(), 1);
    page(&mut app, Page::ForgetRegistry("ghcr.io".into()));
    let _ = app.update(Message::Helm(id, Event::Confirm));
    assert!(app.logins.helm(HelmKind::Registry).is_empty() && helm(&app).access.registries.is_empty());
    hides(&app, &["ghcr.io"]);
}

/// How many objects the big release of the tests installs.
const OBJECTS: usize = 300;

/// A release as big as the big ones are: megabytes of chart files in
/// its Secret and a manifest of thousands of lines.
fn big_release() -> Value {
    let mut manifest = String::new();
    for at in 0..OBJECTS {
        manifest.push_str(&format!("---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: cm-{at}\ndata:\n"));
        for line in 0..14 {
            manifest
                .push_str(&format!("  key-{line}: \"value {line} of the config map number {at}, and some more\"\n"));
        }
    }
    // Not the same text over and over: that would pack to nothing.
    let files: Vec<Value> = (0..400u64)
        .map(|at| {
            let mut state: u64 = at * 2 + 1;
            let data: String = (0..6000)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005u64).wrapping_add(1442695040888963407);
                    char::from(b'a' + (state >> 59) as u8 % 26)
                })
                .collect();
            json!({"name": format!("templates/t{at}.yaml"), "data": data})
        })
        .collect();
    let release = json!({
        "name": "big", "namespace": "shop", "version": 1,
        "info": {"status": "deployed", "description": "Install complete", "last_deployed": "2026-12-01T10:00:00Z"},
        "chart": {"metadata": {"name": "stack", "version": "60.1.0", "appVersion": "2.0"}, "values": {"a": 1},
            "templates": files},
        "config": {}, "manifest": manifest,
    });
    json!({
        "metadata": {"name": "sh.helm.release.v1.big.v1", "namespace": "shop",
            "labels": {"owner": "helm", "name": "big", "status": "deployed", "version": "1"}},
        "type": "helm.sh/release.v1",
        "data": {"release": plancia_helm::encode(&release)},
    })
}

#[test]
fn a_big_release_is_read_away_from_the_window_with_a_loader() {
    use super::Reading;
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster().with_object("secrets", big_release())));
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| helm(app).status == WatchStatus::Live && helm(app).len() == 2);
    let send = |app: &mut App, event| {
        let _ = app.update(Message::Helm(id, event));
    };
    // What the section wants read is taken by the app after each
    // message and run on a thread; here the test is that thread.
    fn reads(app: &mut App) -> Vec<Reading> {
        app.tabs[0].helm.as_mut().unwrap().take_reads()
    }
    fn row<'a>(app: &'a App, name: &str) -> &'a super::Row {
        (0..helm(app).len()).filter_map(|at| helm(app).row(at)).find(|row| row.name == name).expect("the release")
    }

    let stored = big_release()["data"]["release"].as_str().unwrap().len();
    assert!(stored > 1_000_000, "the Secret holds {stored} bytes");
    // The small release is listed whole at once; the big one says it is
    // being read, and nothing of it was decoded on the way.
    assert_eq!((row(&app, "web").chart.as_str(), row(&app, "web").reading), ("nginx", false));
    assert!(row(&app, "big").reading && row(&app, "big").chart.is_empty());
    shows(&app, &["big", "Reading\u{2026}"]);
    // The app took the work with the message that listed it: asked once.
    assert!(reads(&mut app).is_empty());
    let _ = app.update(Message::Helm(id, Event::Filter(String::new())));
    assert!(reads(&mut app).is_empty(), "a revision is asked for once");

    // Opened before it is decoded, its panel has the loader in every tab but the history.
    let big = (0..helm(&app).len()).find(|&at| helm(&app).row(at).unwrap().name == "big").unwrap();
    send(&mut app, Event::Select(big));
    let detail = |app: &App| helm(app).detail.as_ref().map(|d| (d.reading, d.release.is_some())).unwrap();
    assert_eq!(detail(&app), (true, false));
    shows(&app, &["Reading the release. A big one takes a moment."]);
    picture(&app, "helm-reading");
    for tab in [Tab::Values, Tab::Manifest, Tab::Resources] {
        send(&mut app, Event::Show(tab));
        shows(&app, &["Reading the release. A big one takes a moment."]);
    }
    send(&mut app, Event::Show(Tab::Summary));

    // Decoded, the list knows its chart; the panel is still made ready,
    // since its manifest is big too.
    let secret: plancia_core::DynamicObject = serde_json::from_value(big_release()).unwrap();
    let key = ObjKey::of(&secret);
    let decoded = Reading::Decode(key.clone(), Arc::new(secret)).run();
    assert!(matches!(&decoded, Event::Decoded(_, Ok(release)) if release.chart == "stack"));
    send(&mut app, decoded);
    assert_eq!((row(&app, "big").chart.as_str(), row(&app, "big").reading), ("stack", false));
    assert_eq!(detail(&app), (true, false));
    let mut wanted = reads(&mut app);
    assert!(wanted.is_empty(), "the app took the work");
    // Ask again by hand, as the app did, to run it here.
    let release = match Reading::Decode(key.clone(), Arc::new(serde_json::from_value(big_release()).unwrap())).run() {
        Event::Decoded(_, Ok(release)) => release,
        other => panic!("{other:?}"),
    };
    wanted.push(Reading::Prepare(key.clone(), release));
    let started = Instant::now();
    let prepared = wanted.remove(0).run();
    let took = started.elapsed();
    send(&mut app, prepared);
    assert_eq!(detail(&app), (false, true));
    shows(&app, &["stack 60.1.0", "Install complete"]);
    // What was made ready is what shows: the objects and the manifest's text.
    let shown = helm(&app).detail.as_ref().unwrap();
    assert_eq!(shown.resources.len(), OBJECTS);
    assert_eq!(shown.manifest.len(), OBJECTS * 20);
    // Putting it on screen is quick, however long the preparing took.
    let started = Instant::now();
    send(&mut app, Event::Show(Tab::Manifest));
    send(&mut app, Event::Show(Tab::Summary));
    assert!(started.elapsed() < took.max(Duration::from_millis(50)), "{:?} against {took:?}", started.elapsed());

    // An answer for a revision that is gone is dropped.
    let gone = ObjKey::new(Some("shop"), "sh.helm.release.v1.gone.v1");
    send(&mut app, Event::Decoded(gone, Err("too late".into())));
    assert_eq!(helm(&app).len(), 2);
}
