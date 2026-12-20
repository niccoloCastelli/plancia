//! The fleet page: every open cluster side by side, the ones with
//! problems first, following the clusters while it shows, and leading
//! into each of them.

use iced::keyboard::{Key, Modifiers};

use super::*;
use crate::fleet::{Event, Line, Metering, Standing, Target};
use crate::fleet_view::{figure_id, name_id};
use crate::shell::Msg;

/// A copy of a fake server's kubeconfig whose context and cluster have
/// other names,
/// so several servers can be open in one app.
fn kubeconfig_as(server: &FakeApiServer, dir: &std::path::Path, context: &str) -> PathBuf {
    let text = std::fs::read_to_string(server.kubeconfig()).unwrap();
    let from = fake_apiserver::CONTEXT;
    let text = text
        .replace(&format!("current-context: {from}\n"), &format!("current-context: {context}\n"))
        .replace(&format!("  - name: {from}\n"), &format!("  - name: {context}\n"))
        // Kubeconfig files are merged: each needs a cluster of its own.
        .replace("fake-cluster", &format!("{context}-cluster"));
    let path = dir.join(format!("{context}.yaml"));
    std::fs::write(&path, text).unwrap();
    path
}

/// Open `context` and do what the runtime would: connect, read the
/// namespaces and what the cluster serves.
fn join(runtime: &Runtime, app: &mut App, context: &str) -> TabId {
    let _ = app.update(Message::Open(context.to_string()));
    let id = app.tabs.iter().find(|tab| tab.context == context).expect("a tab for the context").id;
    let catalog = app.catalog.clone();
    let session = runtime.block_on(ClusterSession::connect(&catalog, context, ConnectOptions::default())).unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let listed = runtime.block_on(session.namespaces());
    let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
    let api = runtime.block_on(session.discover());
    let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
    id
}

fn line(app: &App, context: &str) -> Line {
    app.fleet_lines().into_iter().find(|line| line.context == context).expect("a line for the cluster")
}

fn health(app: &App, context: &str) -> plancia_core::status::Health {
    match line(app, context).standing {
        Standing::Read { health, .. } => *health,
        other => panic!("{context} is not read yet: {other:?}"),
    }
}

fn order(app: &App) -> Vec<String> {
    app.fleet_lines().into_iter().map(|line| line.context).collect()
}

/// Deliver batches from the stores of every connected cluster until
/// `done` holds.
fn pump_all(runtime: &Runtime, app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let started = Instant::now();
    while !done(app) {
        assert!(started.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        let stores: Vec<_> = app.tabs.iter().filter_map(|tab| Some((tab.id, tab.browser.store.clone()?))).collect();
        for (id, store) in stores {
            let next = async { tokio::time::timeout(Duration::from_millis(100), store.updates().boxed().next()).await };
            if let Ok(Some(batch)) = runtime.block_on(next) {
                let _ = app.update(Message::Resources(id, app.connection(id), Arc::new(batch)));
            }
        }
    }
}

/// Do what the page's timer does: ask metrics-server of every cluster the
/// page holds what its nodes use.
fn poll_all(runtime: &Runtime, app: &mut App) {
    let members: Vec<TabId> = app.fleet.as_ref().expect("the fleet shows").members.keys().copied().collect();
    for id in members {
        let session = app.tab(id).unwrap().session.clone().unwrap();
        let usage = runtime.block_on(session.node_metrics()).map_err(|err| err.to_string());
        let _ = app.update(Message::Fleet(Event::Polled(id, app.connection(id), usage)));
    }
}

/// A small cluster with nothing wrong and no metrics-server.
fn quiet_cluster() -> Behaviour {
    Behaviour::with_namespaces(&[("default", "Active")])
        .with_object(
            "nodes",
            json!({"metadata": {"name": "node-a"}, "status": {
                "allocatable": {"cpu": "2", "memory": "4Gi", "pods": "110"},
                "conditions": [{"type": "Ready", "status": "True"}]}}),
        )
        .with_object(
            "pods",
            json!({"metadata": {"name": "api-0", "namespace": "default", "uid": "pod-api-0"},
                "spec": {"nodeName": "node-a", "containers": [{"name": "main", "image": "api:1",
                    "resources": {"requests": {"cpu": "500m", "memory": "1Gi"}}}]},
                "status": {"phase": "Running", "containerStatuses": [
                    {"name": "main", "ready": true, "restartCount": 0, "state": {"running": {}}}]}}),
        )
}

fn ready(app: &App, contexts: &[&str]) -> bool {
    contexts.iter().all(|context| matches!(line(app, context).standing, Standing::Read { .. }))
}

/// The page with a cluster that cannot be reached, one with a failing and
/// OOM-killed pod, a healthy one and one still connecting.
#[test]
fn the_fleet_shows_every_open_cluster_with_the_troubled_first() {
    let runtime = Runtime::new().unwrap();
    let shop = runtime.block_on(FakeApiServer::start(measured_shop()));
    let quiet = runtime.block_on(FakeApiServer::start(quiet_cluster()));
    let dir = tempfile::tempdir().unwrap();
    let files = [
        kubeconfig_as(&shop, dir.path(), "shop"),
        kubeconfig_as(&quiet, dir.path(), "quiet"),
        kubeconfig_as(&quiet, dir.path(), "down"),
        kubeconfig_as(&quiet, dir.path(), "starting"),
    ];
    let mut app = App::with_catalog(Catalog::from_paths(&files));
    let shop_id = join(&runtime, &mut app, "shop");
    let quiet_id = join(&runtime, &mut app, "quiet");
    // One that fails to connect, and one that is still connecting.
    let _ = app.update(Message::Open("down".into()));
    let down_id = app.tabs.iter().find(|tab| tab.context == "down").unwrap().id;
    let refused = SessionError::UnknownContext("down".into());
    let said = refused.to_string();
    let _ = app.update(Message::Connected(down_id, app.pending_request(down_id), Err(refused)));
    let _ = app.update(Message::Open("starting".into()));

    // Nothing is held for the page until it shows.
    assert!(app.fleet.is_none());
    drive(&mut app, |ui| ui.click(selector::id(chrome::RAIL_FLEET_ID)).map(drop));
    assert_eq!(app.active, Active::Fleet);
    assert_eq!(app.window_title(), "Plancia \u{b7} Fleet");
    let members = &app.fleet.as_ref().expect("the page holds the clusters").members;
    assert_eq!(members.len(), 2, "only the connected clusters are watched");
    assert!(members.contains_key(&shop_id) && members.contains_key(&quiet_id));
    // Every open cluster is there, whatever its state.
    shows(&app, &["Fleet", "shop", "quiet", "down", "starting"]);
    shows(&app, &["Connecting to the cluster.", "Retry"]);
    assert_eq!(line(&app, "down").standing, Standing::Unreachable(said));
    assert_eq!(line(&app, "starting").standing, Standing::Connecting);

    pump_all(&runtime, &mut app, "the nodes and pods of both", |app| ready(app, &["shop", "quiet"]));
    poll_all(&runtime, &mut app);
    picture(&app, "fleet");

    // The one that cannot be reached first, then the one with problems,
    // then the healthy one, then the one that is not known yet.
    assert_eq!(order(&app), ["down", "shop", "quiet", "starting"]);
    shows(&app, &["4 clusters open, 2 with problems"]);

    // The figures are those of the cluster page.
    let figures = health(&app, "shop");
    assert_eq!((figures.nodes, figures.not_ready, figures.pods.failing, figures.pods.oom), (1, 0, 1, 1));
    assert_eq!((figures.capacity.allocatable.cpu, figures.capacity.requests.cpu), (4000, 1000));
    assert_eq!(figures.capacity.usage.map(|usage| usage.cpu), Some(1200));
    shows(&app, &["Nodes ready", "1 of 1", "all ready", "Failing pods", "of 3 pods", "OOM kills", "1 pod killed"]);
    // Usage past what the pods ask for is said in words, not by colour alone.
    shows(&app, &["Pending pods", "above requests"]);
    shows(&app, &["1.2 of 4 cores", "3 Gi of 8 Gi", "v1.34.1-fake"]);
    // A cluster without metrics-server says so and shows what is asked for.
    let Standing::Read { metering, health: calm, .. } = line(&app, "quiet").standing else { panic!("quiet is read") };
    assert_eq!(
        (metering, calm.troubles(), calm.capacity.requests.cpu, calm.capacity.usage),
        (Metering::Missing, 0, 500, None)
    );
    shows(&app, &["Usage is not available: no answer from metrics-server", "2 cores, usage unknown", "none"]);

    // The pods are those of the whole cluster, whatever namespaces are
    // chosen for its lists.
    choose(&mut app, shop_id, &["other"]);
    let whole = health(&app, "shop");
    assert_eq!((whole.pods.failing, whole.pods.oom, whole.pods.total), (1, 1, 3));
    assert_eq!(order(&app), ["down", "shop", "quiet", "starting"]);
    choose(&mut app, shop_id, &[]);

    // A pod that is pending is said, and is not a failure: the cluster
    // stays without problems, ahead of a wholly healthy one only.
    let waiting = json!({"metadata": {"name": "late-0", "namespace": "default", "uid": "pod-late-0"},
        "spec": {"containers": [{"name": "main", "image": "api:1"}]}, "status": {"phase": "Pending"}});
    quiet.apply("pods", waiting);
    pump_all(&runtime, &mut app, "the pending pod", |app| health(app, "quiet").pods.pending == 1);
    let calm = health(&app, "quiet");
    assert_eq!((calm.pods.failing, calm.troubles(), line(&app, "quiet").has_problems()), (0, 0, false));
    shows(&app, &["Pending pods", "waiting to start", "4 clusters open, 2 with problems"]);
    assert_eq!(order(&app), ["down", "shop", "quiet", "starting"]);
    picture(&app, "fleet-pending");
    quiet.delete("pods", Some("default"), "late-0");
    pump_all(&runtime, &mut app, "the pod that went", |app| health(app, "quiet").pods.pending == 0);

    // The page follows the clusters: a node of the healthy one goes down
    // and it moves ahead of the one whose pod fails.
    quiet.apply(
        "nodes",
        json!({"metadata": {"name": "node-a"}, "status": {
            "allocatable": {"cpu": "2", "memory": "4Gi", "pods": "110"},
            "conditions": [{"type": "Ready", "status": "False"}]}}),
    );
    pump_all(&runtime, &mut app, "the node that went down", |app| health(app, "quiet").not_ready == 1);
    assert_eq!(order(&app), ["down", "quiet", "shop", "starting"]);
    shows(&app, &["0 of 1", "1 not ready", "4 clusters open, 3 with problems"]);
    // And the pod heals: nothing is wrong there any more.
    let mut healed = server_pod("web-new-b");
    healed["status"] = json!({"phase": "Running", "containerStatuses": [
        {"name": "main", "ready": true, "restartCount": 7, "state": {"running": {}}}]});
    shop.apply("pods", healed);
    pump_all(&runtime, &mut app, "the healed pod", |app| health(app, "shop").troubles() == 0);
    shows(&app, &["4 clusters open, 2 with problems"]);

    // A cluster that is closed leaves the page; one that connects again
    // starts over.
    let _ = app.update(Message::CloseTab(down_id));
    assert_eq!((order(&app), app.active), (vec!["quiet".to_string(), "shop".into(), "starting".into()], Active::Fleet));
    let _ = app.update(Message::Reconnect(quiet_id));
    assert_eq!(line(&app, "quiet").standing, Standing::Connecting);
    assert!(!app.fleet.as_ref().unwrap().members.contains_key(&quiet_id));

    // Leaving the page lets everything go.
    let _ = app.update(Message::ShowCatalog);
    assert!(app.fleet.is_none());
}

/// A press on a cluster's name or on one of its figures leads into the
/// cluster: its page, its nodes, its pods filtered to those counted.
#[test]
fn the_figures_of_the_fleet_lead_into_the_cluster() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(measured_shop()));
    let (mut app, id) = connected(&runtime, &server);
    let context = fake_apiserver::CONTEXT;
    let show = |app: &mut App| {
        let _ = app.update(Message::Fleet(Event::Show));
        pump_all(&runtime, app, "the nodes and pods", |app| ready(app, &[context]));
    };

    // The pods that fail.
    show(&mut app);
    drive(&mut app, |ui| ui.click(selector::id(figure_id(context, Target::Failing))).map(drop));
    assert_eq!(app.active, Active::Cluster(id));
    assert!(app.fleet.is_none(), "the page lets its watches go when it is left");
    pump_live(&runtime, &mut app, id);
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    assert_eq!(app.tab(id).unwrap().browser.filter, crate::browser::FAILING_FILTER);
    assert_eq!((list(&app, id).kind.kind.as_str(), names_of_rows(&app, id)), ("Pod", vec!["web-new-b".to_string()]));

    // The pods that were OOM-killed: the filter of the list's own button.
    show(&mut app);
    drive(&mut app, |ui| ui.click(selector::id(figure_id(context, Target::OomKilled))).map(drop));
    pump_live(&runtime, &mut app, id);
    assert_eq!(app.tab(id).unwrap().browser.filter, crate::browser::OOM_FILTER);
    assert_eq!(names_of_rows(&app, id), ["web-new-b"]);

    // The pods that are pending: none here, and a failing pod is not one.
    show(&mut app);
    drive(&mut app, |ui| ui.click(selector::id(figure_id(context, Target::Pending))).map(drop));
    pump_live(&runtime, &mut app, id);
    assert_eq!(app.tab(id).unwrap().browser.filter, crate::browser::PENDING_FILTER);
    assert!(names_of_rows(&app, id).is_empty());
    let late = json!({"metadata": {"name": "late", "namespace": "other", "uid": "pod-late"},
        "spec": {"containers": [{"name": "main", "image": "web:1"}]}, "status": {"phase": "Pending"}});
    server.apply("pods", late);
    pump(&runtime, &mut app, id, "the pending pod", |app| names_of_rows(app, id) == ["late"]);
    // It does not pass the filter of the failing ones.
    let _ = app.update(Message::SetFilter(id, crate::browser::FAILING_FILTER.to_string()));
    assert_eq!(names_of_rows(&app, id), ["web-new-b"]);

    // The page counts the whole cluster, so a figure of pods leads to a
    // list of every namespace, whatever was chosen for the cluster.
    choose(&mut app, id, &["shop"]);
    show(&mut app);
    assert_eq!(health(&app, context).pods.pending, 1, "the pod of another namespace is counted");
    drive(&mut app, |ui| ui.click(selector::id(figure_id(context, Target::Pending))).map(drop));
    assert!(app.tab(id).unwrap().browser.namespaces.is_empty(), "every namespace shows");
    pump_live(&runtime, &mut app, id);
    assert_eq!(names_of_rows(&app, id), ["late"]);
    choose(&mut app, id, &["shop"]);

    // The nodes, all of them; the choice of namespaces is left alone.
    show(&mut app);
    drive(&mut app, |ui| ui.click(selector::id(figure_id(context, Target::Nodes))).map(drop));
    pump_live(&runtime, &mut app, id);
    assert_eq!((app.tab(id).unwrap().section, list(&app, id).kind.kind.as_str()), (Section::Nodes, "Node"));
    assert_eq!(
        (app.tab(id).unwrap().browser.filter.as_str(), names_of_rows(&app, id)),
        ("", vec!["node-00".to_string()])
    );
    assert_eq!(app.tab(id).unwrap().browser.namespaces.len(), 1);

    // The name: the cluster page.
    show(&mut app);
    drive(&mut app, |ui| ui.click(selector::id(name_id(context))).map(drop));
    assert_eq!((app.active, app.tab(id).unwrap().section), (Active::Cluster(id), Section::Cluster));
    assert!(app.tab(id).unwrap().overview.is_some());
}

/// A cluster whose nodes cannot be read is shown, first, with the reason.
#[test]
fn a_cluster_that_cannot_be_read_says_so_on_the_fleet() {
    let runtime = Runtime::new().unwrap();
    let mut behaviour = measured_shop();
    behaviour.forbid = vec!["nodes".to_string()];
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, _) = connected(&runtime, &server);
    let context = fake_apiserver::CONTEXT;
    let _ = app.update(Message::Fleet(Event::Show));
    shows(&app, &["Reading the nodes and the pods of the cluster."]);
    pump_all(&runtime, &mut app, "the pods and the refusal", |app| ready(app, &[context]));
    let Standing::Read { health, unread, .. } = line(&app, context).standing else { panic!("the cluster is read") };
    assert!(unread.as_deref().is_some_and(|error| error.contains("forbidden")), "{unread:?}");
    // What could be read is still counted.
    assert_eq!((health.nodes, health.pods.failing, health.pods.oom), (0, 1, 1));
    assert!(line(&app, context).has_problems());
    shows(&app, &["0 of 0", "none seen", "1 cluster open, 1 with problems"]);
}

/// The page is reached from the cluster bar, the View menu, the command
/// palette and Ctrl+Shift+F, and says so when no cluster is open.
#[test]
fn the_fleet_is_reached_from_the_bar_the_menu_the_palette_and_the_keyboard() {
    let mut app = app_with(&["first.yaml"]);
    let press = |app: &mut App| {
        let key = Key::Character("F".into());
        let _ = app.update(Message::Shell(Msg::Key(key, Modifiers::CTRL | Modifiers::SHIFT, false)));
    };
    press(&mut app);
    assert_eq!(app.active, Active::Fleet);
    shows(&app, &["Fleet", "No clusters open", "Show clusters"]);
    drive(&mut app, |ui| ui.click("Show clusters").map(drop));
    assert_eq!(app.active, Active::Catalog);

    // The View menu has it beside Clusters, with its keys.
    let fleet = app
        .menu_items(1)
        .into_iter()
        .find_map(|item| match item {
            plancia_ui::menu::MenuItem::Action(action) if action.label == "Fleet" => Some(action),
            _ => None,
        })
        .expect("View has Fleet");
    assert_eq!((fleet.shortcut.as_deref(), fleet.checked), (Some("Ctrl+Shift+F"), false));
    let _ = app.update(fleet.on_press.expect("the row shows the page"));
    assert_eq!(app.active, Active::Fleet);
    // The palette lists it once, among the views.
    let rows: Vec<_> = app.palette_entries().into_iter().filter(|entry| entry.label == "Fleet").collect();
    assert_eq!(rows.len(), 1);

    // A cluster that is opened from the page shows on it once the page is back.
    let _ = app.update(Message::Open("alpha".into()));
    assert!(matches!(app.active, Active::Cluster(_)));
    press(&mut app);
    assert_eq!(order(&app), ["alpha"]);
    shows(&app, &["1 cluster open, nothing wrong", "Connecting to the cluster."]);
    // Ctrl+F alone is still the filter's.
    assert_eq!(
        crate::keys::command_of(&Key::Character("f".into()), Modifiers::CTRL),
        Some(crate::keys::Command::FocusFilter)
    );
}
