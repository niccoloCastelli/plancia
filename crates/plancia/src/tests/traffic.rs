//! Traffic paths: the view that lists every Ingress and route with the
//! Services and pods behind it, the Endpoints column of the list of
//! Services, and what the side panels say about traffic.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use super::*;
use crate::shell::Msg;
use crate::traffic::{Event, Traffic};

const NETWORKING: &str = "networking.k8s.io";
const DISCOVERY: &str = "discovery.k8s.io";
const GATEWAY: &str = "gateway.networking.k8s.io";

/// The shop with a way in: an Ingress `site` that sends to the Service
/// `web` (one pod ready, one crashing) and to a Service `api` that does
/// not exist, and a route `checkout`, attached to a Gateway of another
/// namespace, that divides between `web` and `idle`, a Service whose
/// selector matches no pod.
pub(super) fn cluster() -> Behaviour {
    let endpoint = |pod: &str, ready: bool| {
        json!({"addresses": ["10.42.0.7"], "conditions": {"ready": ready},
            "targetRef": {"kind": "Pod", "name": pod, "namespace": "shop"}})
    };
    let parent = json!({"name": "edge", "namespace": "infra", "sectionName": "https"});
    let to = |service: &str| json!({"service": {"name": service, "port": {"number": 80}}});
    let mut cluster = shop_cluster();
    for group in [NETWORKING, DISCOVERY, GATEWAY] {
        cluster = cluster.with_group(group);
    }
    let namespaces = [("shop", "Active"), ("other", "Active"), ("infra", "Active")];
    Behaviour { namespaces: Behaviour::with_namespaces(&namespaces).namespaces, ..cluster }
        .with_object(
            "ingresses",
            json!({"metadata": {"name": "site", "namespace": "shop"}, "spec": {
                "ingressClassName": "nginx",
                "tls": [{"hosts": ["shop.example.com"], "secretName": "shop-tls"}],
                "rules": [{"host": "shop.example.com", "http": {"paths": [
                    {"path": "/", "pathType": "Prefix", "backend": to("web")},
                    {"path": "/api", "pathType": "Prefix", "backend": to("api")}]}}]}}),
        )
        .with_object(
            "services",
            json!({"metadata": {"name": "idle", "namespace": "shop"},
                "spec": {"type": "ClusterIP", "clusterIP": "10.43.0.10", "selector": {"app": "idle"},
                    "ports": [{"port": 80, "protocol": "TCP"}]}}),
        )
        .with_object(
            "endpointslices",
            json!({"metadata": {"name": "web-x7k2p", "namespace": "shop",
                    "labels": {"kubernetes.io/service-name": "web"}},
                "addressType": "IPv4", "ports": [{"port": 80, "protocol": "TCP"}],
                "endpoints": [endpoint("web-new-a", true), endpoint("web-new-b", false)]}),
        )
        .with_object(
            "gateways",
            json!({"metadata": {"name": "edge", "namespace": "infra"},
                "spec": {"gatewayClassName": "envoy", "listeners": [
                    {"name": "https", "port": 443, "protocol": "HTTPS", "hostname": "*.example.com",
                        "allowedRoutes": {"namespaces": {"from": "All"}}}]}}),
        )
        .with_object(
            "httproutes",
            json!({"metadata": {"name": "checkout", "namespace": "shop"},
                "spec": {"hostnames": ["checkout.example.com"], "parentRefs": [parent.clone()],
                    "rules": [{"matches": [{"path": {"type": "PathPrefix", "value": "/pay"}}], "backendRefs": [
                        {"name": "web", "port": 80, "weight": 80}, {"name": "idle", "port": 80, "weight": 20}]}]},
                "status": {"parents": [{"parentRef": parent, "conditions": [
                    {"type": "Accepted", "status": "True"}, {"type": "ResolvedRefs", "status": "True"}]}]}}),
        )
}

fn model(app: &App, id: TabId) -> &Traffic {
    app.tab(id).unwrap().traffic.as_ref().expect("the Traffic paths view")
}

/// The lines on screen: two spaces per level, the name, the status.
pub(super) fn said(app: &App, id: TabId) -> Vec<String> {
    let line = |line: &crate::traffic::Line| {
        // The badge of what is wrong, else the status.
        let status = line.flag.as_deref().or(line.status.as_ref().map(|(_, word)| word.as_str())).unwrap_or("...");
        format!("{}{} [{status}]", "  ".repeat(line.depth as usize), line.name)
    };
    model(app, id).lines().iter().map(line).collect()
}

fn send(app: &mut App, id: TabId, event: Event) {
    let _ = app.update(Message::Traffic(id, event));
}

/// Show the view and wait until the cluster has said everything.
pub(super) fn shown(runtime: &Runtime, app: &mut App, id: TabId) {
    let _ = app.update(Message::SelectSection(id, Section::TrafficPaths));
    settle(runtime, app, id);
}

fn settle(runtime: &Runtime, app: &mut App, id: TabId) {
    // The pods are the last thing a path waits for: until they are read
    // a Service without endpoints is not yet one whose selector is idle.
    pump(runtime, app, id, "the paths", |app| {
        said(app, id) == ["checkout [1 of 2 \u{b7} Selector matches no pods]", "site [1 of 2 \u{b7} Service not found]"]
    });
}

fn at(app: &App, id: TabId, name: &str) -> usize {
    let lines = said(app, id);
    lines.iter().position(|line| line.trim_start().starts_with(name)).unwrap_or_else(|| panic!("no {name}: {lines:?}"))
}

#[test]
fn every_entry_point_opens_into_its_services_and_their_pods() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = connected(&runtime, &server);
    // The view is an entry of the Network group, after its kinds.
    let _ = app.update(Message::ToggleGroup(Section::Network));
    shows(&app, &["Traffic paths", "Port forwards"]);
    shown(&runtime, &mut app, id);
    assert_eq!(app.tab(id).unwrap().section, Section::TrafficPaths);
    // Closed, each entry point says what is wrong behind it.
    assert_eq!((model(&app, id).total, model(&app, id).problems), (2, 2));
    shows(&app, &["Traffic paths", "2 paths", "Only problems", "checkout", "site"]);
    // What is wrong is a badge after the name, where the other trees
    // have their OOM count; the status beside it says how many are fine.
    // (In a window this narrow the badge is cut and whole in its tooltip.)
    let flags: Vec<Option<&str>> = model(&app, id).lines().iter().map(|line| line.flag.as_deref()).collect();
    assert_eq!(flags, [Some("1 of 2 \u{b7} Selector matches no pods"), Some("1 of 2 \u{b7} Service not found")]);
    shows(&app, &["1/2 backends"]);
    assert_eq!(model(&app, id).line(1).unwrap().detail, "Class nginx \u{b7} TLS");
    let route = model(&app, id).line(0).unwrap();
    assert_eq!(route.detail, "Gateway infra/edge \u{b7} https \u{b7} HTTPS 443 \u{b7} TLS");
    assert_eq!((route.host.as_str(), route.namespace.as_str()), ("https://checkout.example.com", "shop"));
    assert_eq!(route.status.as_ref().unwrap().0, plancia_core::Level::Error);
    // Everywhere: one watch per kind, and none of a kind the cluster lacks.
    assert_eq!(
        model(&app, id).watches(),
        [
            ("Ingress", None),
            ("HTTPRoute", None),
            ("Service", None),
            ("EndpointSlice", None),
            ("Pod", None),
            ("Gateway", None)
        ]
    );

    // The route opens into the Services it divides between.
    send(&mut app, id, Event::Toggle(0));
    // Open, the entry point drops its badge: the broken backend is on
    // screen and says it itself, with the reason, as its status.
    assert_eq!(
        said(&app, id)[..3],
        ["checkout [1/2 backends]", "  web [1/2 ready]", "  idle [0 endpoints, selector matches no pods]"]
    );
    assert_eq!(model(&app, id).line(0).unwrap().flag, None);
    // The entry points are of several kinds: each says its own after
    // its name (in a window this narrow, once its badge is gone).
    shows(&app, &["HTTPRoute"]);
    // Some endpoints ready is degraded, not on its way.
    assert_eq!(model(&app, id).line(1).unwrap().status.as_ref().unwrap().0, plancia_core::Level::Warning);
    let web = model(&app, id).line(1).unwrap().clone();
    assert_eq!(
        (web.host.as_str(), web.path.as_str(), web.port.as_str(), web.detail.as_str()),
        ("", "/pay", "80", "ClusterIP \u{b7} weight 80")
    );
    let idle = model(&app, id).line(2).unwrap();
    assert_eq!(idle.toggle, None, "nothing is behind it");
    assert_eq!(idle.flag, None);
    let wrong = "0 endpoints, selector matches no pods".to_string();
    assert_eq!(idle.status, Some((plancia_core::Level::Error, wrong)));
    // The host is said once, on the entry point.
    assert_eq!(idle.host, "");
    assert!(idle.explanation.contains("no pod has those labels"));
    // And a Service into the pods behind it, each as the list of pods
    // words it.
    send(&mut app, id, Event::Toggle(1));
    assert_eq!(
        said(&app, id),
        [
            "checkout [1/2 backends]",
            "  web [1/2 ready]",
            "    web-new-a [Running]",
            "    web-new-b [CrashLoopBackOff]",
            "  idle [0 endpoints, selector matches no pods]",
            "site [1 of 2 \u{b7} Service not found]",
        ]
    );
    shows(&app, &["web-new-b", "CrashLoopBackOff", "0 endpoints, selector matches no pods", "1/2 ready"]);
    // The Ingress: a Service that is fine and one that is not there.
    let site = at(&app, id, "site");
    send(&mut app, id, Event::Toggle(site));
    assert_eq!(said(&app, id)[6..], ["  web [1/2 ready]", "  api [Service not found]"]);
    assert_eq!(model(&app, id).line(5).unwrap().host, "https://shop.example.com");

    // A change in the cluster shows without asking: the Service appears.
    server.apply(
        "services",
        json!({"metadata": {"name": "api", "namespace": "shop"},
            "spec": {"selector": {"app": "web"}, "ports": [{"port": 80}]}}),
    );
    pump(&runtime, &mut app, id, "the Service", |app| said(app, id)[7] == "  api [0 endpoints]");
    assert_eq!(said(&app, id)[5], "site [1/2 backends]");
    // For looking at, in both themes.
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        picture(&app, &format!("shell-{theme}-traffic-paths"));
        // And with only what has a problem, one entry point closed.
        send(&mut app, id, Event::Toggle(0));
        send(&mut app, id, Event::OnlyProblems(true));
        picture(&app, &format!("shell-{theme}-traffic-problems"));
        send(&mut app, id, Event::OnlyProblems(false));
        send(&mut app, id, Event::Toggle(0));
    }
}

#[test]
fn the_view_filters_and_follows_the_namespaces_chosen() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    // A route that is fine, in another namespace.
    server.apply(
        "httproutes",
        json!({"metadata": {"name": "docs", "namespace": "other"},
            "spec": {"hostnames": ["docs.example.com"], "rules": [{"filters": [{"type": "RequestRedirect"}]}]},
            "status": {"parents": [{"parentRef": {"name": "edge"}, "conditions": [{"type": "Accepted", "status": "True"}]}]}}),
    );
    let (mut app, id) = connected(&runtime, &server);
    let _ = app.update(Message::SelectSection(id, Section::TrafficPaths));
    pump(&runtime, &mut app, id, "the paths", |app| {
        said(app, id).len() == 3 && said(app, id).iter().all(|line| !line.ends_with("[...]"))
    });
    assert_eq!(said(&app, id)[0], "docs [No backends]");
    send(&mut app, id, Event::Toggle(0));
    assert_eq!(said(&app, id)[1], "  Redirect [Redirect]");
    send(&mut app, id, Event::Toggle(0));

    // Only what has a problem.
    send(&mut app, id, Event::OnlyProblems(true));
    assert_eq!((model(&app, id).shown(), model(&app, id).total), (2, 3));
    // The header says how many paths the choice hides.
    assert_eq!(model(&app, id).hidden(), 1);
    shows(&app, &["2 of 3 paths \u{b7} 1 hidden", "checkout", "site"]);
    hides(&app, &["docs"]);
    // The filter looks at names, hosts, paths and Services.
    send(&mut app, id, Event::Filter("IDLE".to_string()));
    assert_eq!(said(&app, id).len(), 1);
    send(&mut app, id, Event::Filter("shop.example".to_string()));
    assert_eq!(said(&app, id)[0], "site [1 of 2 \u{b7} Service not found]");
    send(&mut app, id, Event::Filter("nothing-like-it".to_string()));
    shows(&app, &["Nothing matches"]);
    send(&mut app, id, Event::Filter(String::new()));
    send(&mut app, id, Event::OnlyProblems(false));

    // One namespace: its entry points, each kind watched there, and
    // what they lead to where that is, here the Gateway's namespace.
    choose(&mut app, id, &["shop"]);
    settle(&runtime, &mut app, id);
    let watches = model(&app, id).watches();
    assert!(watches.contains(&("Ingress", Some("shop"))) && watches.contains(&("HTTPRoute", Some("shop"))));
    assert!(watches.contains(&("Gateway", Some("infra"))) && watches.contains(&("Pod", Some("shop"))));
    assert!(!watches.iter().any(|(_, namespace)| namespace.is_none() || *namespace == Some("other")), "{watches:?}");
    // A namespace without any says so.
    choose(&mut app, id, &["infra"]);
    pump(&runtime, &mut app, id, "none", |app| model(app, id).len() == 0 && !model(app, id).loading());
    shows(&app, &["No entry points"]);

    // Leaving the view lets its watches go with it.
    let _ = app.update(Message::SelectSection(id, Section::Cluster));
    assert!(app.tab(id).unwrap().traffic.is_none());
}

#[test]
fn lines_are_walked_with_the_keyboard_and_open_their_object() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = connected(&runtime, &server);
    shown(&runtime, &mut app, id);
    let key = |app: &mut App, name: Named| {
        let _ = app.update(Message::Shell(Msg::Key(Key::Named(name), Modifiers::empty(), false)));
    };
    for _ in 0..5 {
        if app.shows_ring(crate::keys::TABLE) {
            break;
        }
        key(&mut app, Named::F6);
    }
    assert!(app.shows_ring(crate::keys::TABLE), "F6 reaches the tree");
    let selected = |app: &App| model(app, id).selected_position();
    assert_eq!(selected(&app), None);
    key(&mut app, Named::ArrowDown);
    assert_eq!(selected(&app), Some(0));
    // Right opens the line, Left closes it, Space does either.
    key(&mut app, Named::ArrowRight);
    assert_eq!(said(&app, id).len(), 4);
    key(&mut app, Named::ArrowLeft);
    assert_eq!(said(&app, id).len(), 2);
    key(&mut app, Named::Space);
    key(&mut app, Named::End);
    assert_eq!(selected(&app), Some(3));
    key(&mut app, Named::Home);
    key(&mut app, Named::ArrowDown);
    assert_eq!(model(&app, id).line(1).unwrap().name, "web");

    // Enter opens the Service: its list, on it, with its side panel.
    key(&mut app, Named::Enter);
    let tab = app.tab(id).unwrap();
    assert_eq!((tab.section, tab.browser.filter.as_str()), (Section::Network, "web"));
    assert_eq!(list(&app, id).kind.kind, "Service");
    pump(&runtime, &mut app, id, "the panel", |app| {
        let detail = app.tab(id).unwrap().browser.detail.as_ref();
        detail.and_then(|detail| detail.traffic.as_ref()).is_some_and(|traffic| traffic.reached_by.len() == 2)
    });
    // The panel of a Service says who sends to it, with host and path.
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!(detail.key, ObjKey::new(Some("shop"), "web"));
    let reached: Vec<String> = detail
        .traffic
        .as_ref()
        .unwrap()
        .reached_by
        .iter()
        .map(|reach| format!("{} {} {} tls={}", reach.kind, reach.key.name, reach.rule, reach.tls))
        .collect();
    assert_eq!(
        reached,
        ["HTTPRoute checkout checkout.example.com/pay tls=false", "Ingress site shop.example.com/ tls=true"]
    );
    shows(&app, &["Reached by", "Ingresses and routes", "site \u{b7} https://shop.example.com/"]);
    // A pod of the tree opens the same way.
    shown(&runtime, &mut app, id);
    send(&mut app, id, Event::Toggle(0));
    send(&mut app, id, Event::Toggle(1));
    let pod = at(&app, id, "web-new-b");
    send(&mut app, id, Event::Press(pod));
    assert_eq!((list(&app, id).kind.kind.as_str(), app.tab(id).unwrap().section), ("Pod", Section::Workloads));
}

#[test]
fn the_list_of_services_flags_those_without_endpoints() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster().with_object(
        "services",
        json!({"metadata": {"name": "out", "namespace": "shop"},
            "spec": {"type": "ExternalName", "externalName": "api.example.org"}}),
    )));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Network, "services");
    let titles: Vec<&str> = list(&app, id).view.columns.iter().map(|column| column.title.as_str()).collect();
    assert_eq!(titles, ["Name", "Namespace", "Type", "Endpoints", "Cluster IP", "Ports", "Pods", "Age"]);
    // The slices are watched with the list, and the column waits for them.
    assert!(list(&app, id).related_watches().contains(&("EndpointSlice", None)));
    pump(&runtime, &mut app, id, "the endpoints", |app| !cell(app, id, 0, "Endpoints").is_empty());
    let endpoints: Vec<(String, String)> =
        (0..3).map(|row| (cell(&app, id, row, "Name"), cell(&app, id, row, "Endpoints"))).collect();
    assert_eq!(
        endpoints,
        [
            ("idle".to_string(), "No endpoints".to_string()),
            // By design it has none: nothing is said.
            ("out".to_string(), String::new()),
            ("web".to_string(), "1/2".to_string()),
        ]
    );
    shows(&app, &["No endpoints", "1/2"]);
    // The endpoints come: the flag goes.
    server.apply(
        "endpointslices",
        json!({"metadata": {"name": "idle-1", "namespace": "shop", "labels": {"kubernetes.io/service-name": "idle"}},
            "addressType": "IPv4", "ports": [{"port": 80}], "endpoints": [{"addresses": ["10.42.0.9"]}]}),
    );
    pump(&runtime, &mut app, id, "the new slice", |app| cell(app, id, 0, "Endpoints") == "1/1");
    // A Service that is flagged says so in its side panel too.
    select_row(&runtime, &mut app, id, 2);
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!(detail.key.name, "web");
}

#[test]
fn the_panel_of_an_entry_point_shows_its_path() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let open = |app: &mut App, group: &str, kind: &str, name: &str| {
        let key = ObjKey::new(Some("shop"), name);
        let _ = app.update(Message::OpenObject(id, group.to_string(), kind.to_string(), key));
    };
    let path = |app: &App| -> Option<Vec<String>> {
        let detail = app.tab(id).unwrap().browser.detail.as_ref()?;
        let entry = detail.traffic.as_ref()?.path.as_ref()?;
        let state = |backend: &plancia_core::traffic::Backend| backend.state.clone().map(|(_, word)| word);
        entry
            .backends
            .iter()
            .map(|backend| Some(format!("{}{} {}", backend.host, backend.path, state(backend)?)))
            .collect()
    };
    open(&mut app, NETWORKING, "Ingress", "site");
    let wanted = ["shop.example.com/ 1/2 ready", "shop.example.com/api Service not found"].map(str::to_string);
    pump(&runtime, &mut app, id, "the path", |app| path(app).as_deref() == Some(&wanted));
    shows(&app, &["Traffic path", "Class nginx \u{b7} TLS", "https://shop.example.com/api", "api:80"]);
    shows(&app, &["Service not found", "The Service this rule sends to does not exist."]);

    // A route: its Gateway is read where it lives, in another namespace.
    open(&mut app, GATEWAY, "HTTPRoute", "checkout");
    let wanted =
        ["checkout.example.com/pay 1/2 ready", "checkout.example.com/pay Selector matches no pods"].map(str::to_string);
    let via = |app: &App| {
        let detail = app.tab(id).unwrap().browser.detail.as_ref()?;
        Some(detail.traffic.as_ref()?.path.as_ref()?.via())
    };
    pump(&runtime, &mut app, id, "the route's path", |app| {
        path(app).as_deref() == Some(&wanted) && via(app).is_some_and(|via| via.contains("HTTPS 443"))
    });
    shows(&app, &["Traffic path", "Gateway infra/edge \u{b7} https \u{b7} HTTPS 443 \u{b7} TLS", "idle:80"]);
}
