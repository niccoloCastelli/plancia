//! The views of what a cluster may have installed: Flux, cert-manager,
//! the Gateway API and the autoscalers (HPA and KEDA). Each is a section
//! of the left menu with the lists, trees and side panels every kind has;
//! the fake API server serves their kinds when a test installs them.

use super::*;
use crate::browser::{Ask, AskEvent, Command};
use plancia_core::Operation;

const FLUX: [&str; 3] = ["source.toolkit.fluxcd.io", "kustomize.toolkit.fluxcd.io", "helm.toolkit.fluxcd.io"];
const CERTS: [&str; 2] = ["cert-manager.io", "acme.cert-manager.io"];
const GATEWAY: &str = "gateway.networking.k8s.io";

fn installed(mut cluster: Behaviour, groups: &[&str]) -> Behaviour {
    for group in groups {
        cluster = cluster.with_group(group);
    }
    cluster
}

/// The position of the line called `name`, whatever its depth.
fn at(app: &App, id: TabId, name: &str) -> usize {
    let lines = tree(app, id);
    lines.iter().position(|line| line.trim_start() == name).unwrap_or_else(|| panic!("no line {name} in {lines:?}"))
}

/// Open the line called `name` and wait for `child` to show under it.
fn open_line(runtime: &Runtime, app: &mut App, id: TabId, name: &str, child: &str) {
    let position = at(app, id, name);
    pump(runtime, app, id, &format!("{name} to open"), |app| list(app, id).toggle_at(position).is_some());
    toggle(app, id, position);
    pump(runtime, app, id, child, |app| tree(app, id).iter().any(|line| line.trim_start() == child));
}

/// The titles of the fact sections of the side panel, and its facts as
/// `label: value`.
fn panel_facts(app: &App, id: TabId) -> (Vec<String>, Vec<String>) {
    let detail = app.tab(id).unwrap().browser.detail.as_ref().expect("a side panel");
    let titles = detail.facts.iter().map(|group| group.title.clone()).collect();
    let facts = detail
        .facts
        .iter()
        .flat_map(|group| group.facts.iter().map(|fact| format!("{}: {}", fact.label, fact.value)))
        .collect();
    (titles, facts)
}

#[test]
fn an_integration_is_in_the_menu_only_where_it_is_installed() {
    let runtime = Runtime::new().unwrap();
    // A plain cluster: the autoscaler of Kubernetes is always there.
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (app, id) = connected(&runtime, &server);
    let sections = App::sections(app.tab(id).unwrap());
    assert!(!sections.iter().any(|section| section.is_integration()));
    assert!(sections.contains(&Section::Autoscaling));
    shows(&app, &["Argo CD", "Autoscaling", "Access Control"]);
    hides(&app, &["Flux", "cert-manager", "Gateway API"]);

    // With cert-manager and the Gateway API installed, those two show.
    let cluster = installed(shop_cluster(), &[CERTS[0], CERTS[1], GATEWAY, "autoscaling"]);
    let server = runtime.block_on(FakeApiServer::start(cluster));
    let (mut app, id) = connected(&runtime, &server);
    let sections = App::sections(app.tab(id).unwrap());
    assert!(sections.contains(&Section::CertManager) && sections.contains(&Section::GatewayApi));
    assert!(!sections.contains(&Section::Flux));
    shows(&app, &["cert-manager", "Gateway API", "Autoscaling"]);
    hides(&app, &["Flux"]);
    // A section lists the kinds the cluster serves, not all it knows.
    let catalog = app.tab(id).unwrap().browser.catalog().unwrap().clone();
    let labels = |section: Section| -> Vec<String> {
        section.kinds(&catalog).into_iter().flat_map(|group| group.kinds).map(|(label, _)| label).collect()
    };
    assert_eq!(labels(Section::GatewayApi), ["GatewayClasses", "Gateways", "HTTPRoutes"]);
    assert_eq!(labels(Section::Autoscaling), ["HPAs"], "no KEDA here");
    assert!(labels(Section::Config).iter().all(|label| label != "HPAs"), "the autoscalers have their own section");
    // Opening one shows its first kind, and the palette knows the kinds.
    let _ = app.update(Message::SelectSection(id, Section::CertManager));
    assert_eq!(app.tab(id).unwrap().browser.current_kind().map(|kind| kind.kind.as_str()), Some("Certificate"));
}

/// A certificate being issued through ACME, one that has expired, their
/// issuer and the Secret of the first.
fn certificates() -> Behaviour {
    let owned = |name: &str, uid: &str, owner: &str| {
        json!({"name": name, "namespace": "shop", "uid": uid,
            "ownerReferences": [{"apiVersion": "cert-manager.io/v1", "kind": "x", "name": "x", "uid": owner, "controller": true}]})
    };
    let issuer = json!({"name": "letsencrypt", "kind": "ClusterIssuer", "group": "cert-manager.io"});
    installed(Behaviour::with_namespaces(&[("shop", "Active"), ("other", "Active")]), &CERTS)
        .writable()
        .with_object(
            "clusterissuers",
            json!({"metadata": {"name": "letsencrypt"}, "spec": {"acme": {"server": "https://acme.test/directory"}},
                "status": {"conditions": [{"type": "Ready", "status": "True"}]}}),
        )
        .with_object(
            "certificates",
            json!({"metadata": {"name": "site", "namespace": "shop", "uid": "c-1", "generation": 2},
                "spec": {"secretName": "site-tls", "dnsNames": ["shop.example.com"], "issuerRef": issuer},
                "status": {"notAfter": "2099-01-01T00:00:00Z", "renewalTime": "2098-12-01T00:00:00Z",
                    "conditions": [{"type": "Ready", "status": "True", "reason": "Ready"}]}}),
        )
        .with_object(
            "certificates",
            json!({"metadata": {"name": "old", "namespace": "shop", "uid": "c-2"},
                "spec": {"secretName": "old-tls", "dnsNames": ["old.example.com"], "issuerRef": issuer},
                "status": {"notAfter": "2020-01-01T00:00:00Z",
                    "conditions": [{"type": "Ready", "status": "False", "reason": "Expired", "message": "Certificate expired"}]}}),
        )
        .with_object(
            "certificaterequests",
            json!({"metadata": owned("site-1", "cr-1", "c-1"), "spec": {"issuerRef": issuer},
                "status": {"conditions": [{"type": "Approved", "status": "True"},
                    {"type": "Ready", "status": "False", "reason": "Pending"}]}}),
        )
        .with_object(
            "orders",
            json!({"metadata": owned("site-1-77", "o-1", "cr-1"),
                "spec": {"dnsNames": ["shop.example.com"], "issuerRef": issuer}, "status": {"state": "pending"}}),
        )
        .with_object(
            "challenges",
            json!({"metadata": owned("site-1-77-9", "ch-1", "o-1"),
                "spec": {"dnsName": "shop.example.com", "type": "HTTP-01", "issuerRef": issuer},
                "status": {"state": "pending", "presented": true, "reason": "Waiting for HTTP-01 challenge propagation"}}),
        )
        .with_object("secrets", json!({"metadata": {"name": "site-tls", "namespace": "shop"}, "type": "kubernetes.io/tls"}))
}

#[test]
fn a_certificate_opens_into_its_request_order_and_challenge_and_is_renewed() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(certificates()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::CertManager, "certificates");
    assert_eq!(tree(&app, id), ["old", "site"]);
    // The one that expired stands out, with why it is not ready.
    assert_eq!(cell(&app, id, 0, "Status"), "Expired");
    assert!(cell(&app, id, 0, "Expires").starts_with("Expired "), "{}", cell(&app, id, 0, "Expires"));
    assert_eq!(cell(&app, id, 1, "Status"), "Ready");
    assert!(cell(&app, id, 1, "Expires").starts_with("in "));
    assert_eq!((cell(&app, id, 1, "Issuer"), cell(&app, id, 1, "Secret")), ("letsencrypt".into(), "site-tls".into()));

    // Certificate, request, order, challenge; and what the certificate
    // names, its Secret and its issuer.
    open_line(&runtime, &mut app, id, "site", "site-1");
    pump(&runtime, &mut app, id, "the secret and the issuer", |app| tree(app, id).len() == 5);
    assert_eq!(tree(&app, id), ["old", "site", "  site-1", "  site-tls", "  letsencrypt"]);
    assert!(list(&app, id).related_watches().contains(&("CertificateRequest", Some("shop"))));
    assert_eq!(cell(&app, id, 2, "Status"), "Pending");
    open_line(&runtime, &mut app, id, "site-1", "site-1-77");
    open_line(&runtime, &mut app, id, "site-1-77", "site-1-77-9");
    assert_eq!(tree(&app, id)[2..5], ["  site-1", "    site-1-77", "      site-1-77-9"]);
    assert_eq!(cell(&app, id, 4, "Status"), "Pending");
    assert_eq!(cell(&app, id, 4, "DNS names"), "shop.example.com");

    // The side panel says when it ends and leads to the Secret.
    select_row(&runtime, &mut app, id, 1);
    let (titles, facts) = panel_facts(&app, id);
    assert_eq!(titles, ["Certificate"]);
    assert!(facts.contains(&"Secret: site-tls".to_string()));
    assert!(facts.iter().any(|fact| fact.starts_with("Not after: 2099-01-01 00:00 UTC, in ")));
    assert!(!facts.iter().any(|fact| fact.starts_with("State: ")), "the header says how it stands");
    shows(&app, &["Certificate", "Expires", "Renewal", "DNS names", "shop.example.com", "site-tls", "letsencrypt"]);
    picture(&app, "ecosystem-certificates");
    // The challenge says what it waits for.
    select_row(&runtime, &mut app, id, 4);
    let (titles, facts) = panel_facts(&app, id);
    assert_eq!(titles, ["Challenge"]);
    assert!(facts.contains(&"Reason: Waiting for HTTP-01 challenge propagation".to_string()));
    let _ = app.update(Message::CloseDetail(id));

    // Renew asks first, then marks the certificate as cmctl does.
    select_row(&runtime, &mut app, id, 1);
    assert!(menu_labels(&app, id).contains(&"Renew".to_string()));
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Renew)));
    assert!(matches!(&app.tab(id).unwrap().browser.ask, Some(Ask::Confirm { .. })));
    shows(&app, &["Renew Certificate site?"]);
    let held = || server.object("certificates", Some("shop"), "site").unwrap();
    assert_eq!(held()["status"]["conditions"].as_array().unwrap().len(), 1, "nothing before the answer");
    act_on(&runtime, &mut app, id, Action::Ask(AskEvent::Confirm));
    let conditions = held()["status"]["conditions"].clone();
    assert_eq!(conditions[1]["type"], "Issuing");
    assert_eq!(
        (conditions[1]["status"].as_str(), conditions[1]["reason"].as_str()),
        (Some("True"), Some("ManuallyTriggered"))
    );
    assert_eq!(conditions[1]["observedGeneration"], 2);
    assert_eq!(conditions[0]["type"], "Ready", "what else the status says stays");
    shows_notice(&app, "Asked cert-manager to renew site");
    pump(&runtime, &mut app, id, "the certificate to say it is issuing", |app| cell(app, id, 1, "Status") == "Issuing");
    // What is not a certificate cannot be renewed.
    let request = at(&app, id, "site-1");
    select_row(&runtime, &mut app, id, request);
    assert!(!menu_labels(&app, id).contains(&"Renew".to_string()));

    // An issuer opens into the certificates that ask it.
    open_kind(&runtime, &mut app, id, Section::CertManager, "clusterissuers");
    assert_eq!(cell(&app, id, 0, "Type"), "ACME");
    open_line(&runtime, &mut app, id, "letsencrypt", "site");
    assert_eq!(tree(&app, id), ["letsencrypt", "  old", "  site"]);
}

/// A Gateway in `infra` with two listeners, and routes in `shop` attached
/// to it: one to every listener, one to `https` alone.
fn gateways() -> Behaviour {
    let fine = json!([{"type": "Accepted", "status": "True"}, {"type": "Programmed", "status": "True"}]);
    let route = |name: &str, parent: serde_json::Value, backend: &str| {
        // The controller answers each parent as the route named it.
        json!({"metadata": {"name": name, "namespace": "shop"},
            "spec": {"hostnames": [format!("{name}.example.com")], "parentRefs": [parent.clone()],
                "rules": [{"backendRefs": [{"name": backend, "port": 80}]}]},
            "status": {"parents": [{"parentRef": parent, "conditions": [
                {"type": "Accepted", "status": "True"}, {"type": "ResolvedRefs", "status": "True"}]}]}})
    };
    installed(shop_cluster(), &[GATEWAY])
        .with_object(
            "gatewayclasses",
            json!({"metadata": {"name": "envoy"}, "spec": {"controllerName": "gateway.envoyproxy.io/gatewayclass-controller"},
                "status": {"conditions": [{"type": "Accepted", "status": "True"}]}}),
        )
        .with_object(
            "gateways",
            json!({"metadata": {"name": "edge", "namespace": "infra"},
                "spec": {"gatewayClassName": "envoy", "listeners": [
                    {"name": "http", "port": 80, "protocol": "HTTP", "allowedRoutes": {"namespaces": {"from": "All"}}},
                    {"name": "https", "port": 443, "protocol": "HTTPS", "hostname": "*.example.com"}]},
                "status": {"addresses": [{"value": "203.0.113.7"}], "conditions": fine,
                    "listeners": [{"name": "http", "attachedRoutes": 1, "conditions": fine},
                        {"name": "https", "attachedRoutes": 2, "conditions": fine}]}}),
        )
        .with_object("httproutes", route("site", json!({"name": "edge", "namespace": "infra"}), "web"))
        .with_object(
            "httproutes",
            route("secure", json!({"name": "edge", "namespace": "infra", "sectionName": "https"}), "web"),
        )
}

#[test]
fn a_gateway_opens_into_listeners_routes_and_services() {
    let runtime = Runtime::new().unwrap();
    let cluster = gateways();
    let cluster =
        Behaviour { namespaces: vec![("shop".into(), "Active".into()), ("infra".into(), "Active".into())], ..cluster };
    let server = runtime.block_on(FakeApiServer::start(cluster));
    let (mut app, id) = connected(&runtime, &server);

    // From the class down: class, Gateway, listeners.
    open_kind(&runtime, &mut app, id, Section::GatewayApi, "gatewayclasses");
    assert_eq!((tree(&app, id), cell(&app, id, 0, "Status")), (vec!["envoy".to_string()], "Accepted".to_string()));
    open_line(&runtime, &mut app, id, "envoy", "edge");
    assert_eq!(cell(&app, id, 1, "Status"), "Programmed");
    toggle(&mut app, id, 1);
    assert_eq!(tree(&app, id), ["envoy", "  edge", "    http \u{b7} HTTP 80", "    https \u{b7} HTTPS 443"]);
    // A listener is a part of its Gateway: it says how it stands.
    assert_eq!(cell(&app, id, 3, "Status"), "Programmed");
    assert_eq!(list(&app, id).line_look(3).unwrap().part, Some("Listener"));

    // The list of Gateways, with only the Gateway's namespace chosen: the
    // routes attach from another one and still show under their listener.
    choose(&mut app, id, &["infra"]);
    open_kind(&runtime, &mut app, id, Section::GatewayApi, "gateways");
    assert_eq!(tree(&app, id), ["edge"]);
    assert_eq!(cell(&app, id, 0, "Addresses"), "203.0.113.7");
    assert_eq!(cell(&app, id, 0, "Routes"), "3");
    toggle(&mut app, id, 0);
    assert!(list(&app, id).related_watches().contains(&("HTTPRoute", None)), "routes come from any namespace");
    // With namespaces chosen, the first line under the Gateway says that
    // what shows here is not held to them, as under a node.
    let note = format!("  ({})", crate::browser::EVERYWHERE_NOTE);
    pump(&runtime, &mut app, id, "the note", |app| tree(app, id).get(1) == Some(&note));
    let (http, https) = ("http \u{b7} HTTP 80", "https \u{b7} HTTPS 443");
    assert_eq!(tree(&app, id), ["edge".to_string(), note.clone(), format!("  {http}"), format!("  {https}")]);
    let line = at(&app, id, https);
    assert_eq!(
        (cell(&app, id, line, "Hostnames"), cell(&app, id, line, "Routes")),
        ("*.example.com".into(), "2".into())
    );
    // A listener has no icon of a kind, only its place and its name.
    assert_eq!(list(&app, id).line_look(line).unwrap().part, Some("Listener"));
    // The menu counts the routes of the chosen namespaces: none here.
    let routes = app.tab(id).unwrap().browser.catalog().unwrap().lookup("httproutes").unwrap().clone();
    assert_eq!(app.tab(id).unwrap().browser.count(&routes), Some(0));
    open_line(&runtime, &mut app, id, http, "site");
    open_line(&runtime, &mut app, id, https, "secure");
    assert_eq!(
        tree(&app, id)[2..],
        [
            format!("  {http}"),
            "    site".to_string(),
            format!("  {https}"),
            "    secure".to_string(),
            "    site".to_string()
        ]
    );
    let secure = at(&app, id, "secure");
    assert_eq!(cell(&app, id, secure, "Status"), "Accepted");
    assert_eq!(cell(&app, id, secure, "Hostnames"), "secure.example.com");
    // A route opens into the Service it sends to, and that into its pods.
    open_line(&runtime, &mut app, id, "secure", "web");
    open_line(&runtime, &mut app, id, "web", "web-new-a");
    assert_eq!(tree(&app, id)[secure..secure + 2], ["    secure", "      web"]);
    assert!(tree(&app, id)[secure..].contains(&"        web-new-b".to_string()));

    // A listener stands for its Gateway; the panel has every listener.
    let listener = at(&app, id, http);
    select_row(&runtime, &mut app, id, listener);
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!((detail.kind.kind.as_str(), detail.key.name.as_str()), ("Gateway", "edge"));
    let (titles, facts) = panel_facts(&app, id);
    assert_eq!(titles, ["Gateway", "Listener http", "Listener https"]);
    assert!(facts.contains(&"Class: envoy".to_string()) && facts.contains(&"Attached routes: 2".to_string()));
    shows(&app, &["Listener https", "HTTPS 443", "Attached routes", "All namespaces"]);
    // The Related section finds the routes too, in every namespace.
    pump(&runtime, &mut app, id, "the related routes", |app| {
        let related = &app.tab(id).unwrap().browser.detail.as_ref().unwrap().related;
        related.groups.iter().any(|group| group.targets.len() == 2)
    });
    assert!(app.tab(id).unwrap().browser.detail.as_ref().unwrap().related.watches().contains(&(
        "HTTPRoute",
        None,
        false
    )));
    // A route's panel names its parent, the answer and its backends.
    let secure = at(&app, id, "secure");
    select_row(&runtime, &mut app, id, secure);
    let (titles, facts) = panel_facts(&app, id);
    assert_eq!(titles, ["Route", "Parent edge/https", "Backends"]);
    assert!(facts.contains(&"Gateway: edge".to_string()) && facts.contains(&"Service: web:80".to_string()));
    // A condition that holds says Yes: its label already names it.
    assert!(facts.contains(&"Accepted: Yes".to_string()) && facts.contains(&"ResolvedRefs: Yes".to_string()));
    picture(&app, "ecosystem-gateway");
    let _ = app.update(Message::SetAppearance(Appearance::Light));
    picture(&app, "ecosystem-light-gateway");
}

/// The shop with Flux: a Git repository, a Kustomization that applied
/// the shop's Deployment and Service, and a HelmRelease that installed a
/// Deployment into another namespace.
fn flux() -> Behaviour {
    let ready = json!([{"type": "Ready", "status": "True", "message": "Applied revision: main@sha1:5a4b3c2d"}]);
    installed(shop_cluster(), &FLUX)
        .writable()
        .with_object(
            "gitrepositories",
            json!({"metadata": {"name": "fleet", "namespace": "flux-system"},
                "spec": {"url": "https://git.example.com/fleet", "ref": {"branch": "main"}, "interval": "1m"},
                "status": {"artifact": {"revision": "main@sha1:5a4b3c2d1e0f5a4b3c2d1e0f", "lastUpdateTime": "2026-12-20T08:00:00Z"},
                    "conditions": [{"type": "Ready", "status": "True", "message": "stored artifact"}]}}),
        )
        .with_object(
            "kustomizations",
            json!({"metadata": {"name": "apps", "namespace": "flux-system"},
                "spec": {"path": "./apps", "interval": "10m", "sourceRef": {"kind": "GitRepository", "name": "fleet"}},
                "status": {"lastAppliedRevision": "main@sha1:5a4b3c2d1e0f5a4b3c2d1e0f", "conditions": ready,
                    "inventory": {"entries": [
                        {"id": "_shop__Namespace", "v": "v1"},
                        {"id": "shop_web_apps_Deployment", "v": "v1"},
                        {"id": "shop_web__Service", "v": "v1"},
                        {"id": "shop_dashboards_example.test_Widget", "v": "v1"}]}}}),
        )
        .with_object(
            "helmreleases",
            json!({"metadata": {"name": "cache", "namespace": "flux-system"},
                "spec": {"targetNamespace": "other", "chart": {"spec": {"chart": "redis",
                    "sourceRef": {"kind": "HelmRepository", "name": "bitnami"}}}},
                "status": {"history": [{"name": "cache", "namespace": "other", "chartVersion": "19.1.0", "status": "deployed", "version": 3}],
                    "conditions": [{"type": "Ready", "status": "False", "reason": "UpgradeFailed", "message": "timed out waiting"},
                        {"type": "Stalled", "status": "True", "message": "retries exhausted"}]}}),
        )
        .with_object(
            "deployments",
            json!({"metadata": {"name": "redis", "namespace": "other", "uid": "d-redis", "labels": {
                "helm.toolkit.fluxcd.io/name": "cache", "helm.toolkit.fluxcd.io/namespace": "flux-system"}},
                "spec": {"replicas": 0}}),
        )
}

#[test]
fn a_flux_source_opens_into_what_reads_it_and_what_that_applied() {
    let runtime = Runtime::new().unwrap();
    let cluster = flux();
    let namespaces = [("shop", "Active"), ("other", "Active"), ("flux-system", "Active")];
    let cluster = Behaviour { namespaces: Behaviour::with_namespaces(&namespaces).namespaces, ..cluster };
    let server = runtime.block_on(FakeApiServer::start(cluster));
    let (mut app, id) = connected(&runtime, &server);
    assert!(App::sections(app.tab(id).unwrap()).contains(&Section::Flux));

    open_kind(&runtime, &mut app, id, Section::Flux, "gitrepositories");
    assert_eq!(tree(&app, id), ["fleet"]);
    assert_eq!(
        (cell(&app, id, 0, "Status"), cell(&app, id, 0, "Revision")),
        ("Ready".into(), "main@sha1:5a4b3c2d".into())
    );
    // Source, Kustomization, what it applied; each with how it stands.
    open_line(&runtime, &mut app, id, "fleet", "apps");
    assert_eq!(cell(&app, id, 1, "Status"), "Ready");
    assert_eq!(cell(&app, id, 1, "Message"), "Applied revision: main@sha1:5a4b3c2d");
    open_line(&runtime, &mut app, id, "apps", "web");
    pump(&runtime, &mut app, id, "the inventory", |app| tree(app, id).len() == 5);
    // The namespace, the Deployment and the Service, in the namespace the
    // inventory says. The Widget is of a kind the tree does not follow.
    assert_eq!(tree(&app, id), ["fleet", "  apps", "    shop", "    web", "    web"]);
    let watches = list(&app, id).related_watches();
    assert!(watches.contains(&("Deployment", Some("shop"))) && watches.contains(&("Service", Some("shop"))));
    assert!(!watches.iter().any(|(kind, _)| *kind == "Job"), "a kind the inventory does not hold is not asked for");
    // The Deployment says what is wrong with its pods, as in its own list.
    pump(&runtime, &mut app, id, "the roll-up", |app| cell(app, id, 3, "Status") == "1 CrashLoopBackOff");
    toggle(&mut app, id, 3);
    assert_eq!(tree(&app, id)[4], "      web-new");

    // The panel of the Kustomization lists the whole inventory, the
    // Widget too, each a way to that object.
    select_row(&runtime, &mut app, id, 1);
    let (titles, facts) = panel_facts(&app, id);
    assert_eq!(titles, ["Flux", "Inventory"]);
    assert!(facts.contains(&"Source: fleet".to_string()) && facts.contains(&"Widget: dashboards".to_string()));
    shows(&app, &["Inventory", "dashboards", "Revision", "./apps"]);
    let _ = app.update(Message::CloseDetail(id));

    // Reconcile, with the source first, then suspend and resume.
    open_kind(&runtime, &mut app, id, Section::Flux, "kustomizations");
    select_row(&runtime, &mut app, id, 0);
    let menu = menu_labels(&app, id);
    assert!(
        ["Reconcile", "Reconcile with source", "Suspend"].iter().all(|label| menu.contains(&label.to_string())),
        "{menu:?}"
    );
    let asked = |plural: &str, name: &str| {
        let held = server.object(plural, Some("flux-system"), name).unwrap();
        held["metadata"]["annotations"]["reconcile.fluxcd.io/requestedAt"].as_str().map(str::to_string)
    };
    assert_eq!((asked("kustomizations", "apps"), asked("gitrepositories", "fleet")), (None, None));
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Reconcile(false))));
    let first = asked("kustomizations", "apps").expect("the annotation");
    assert_eq!(asked("gitrepositories", "fleet"), None, "the source was not asked");
    shows_notice(&app, "Asked Flux to reconcile apps");
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Reconcile(true))));
    assert!(asked("gitrepositories", "fleet").is_some());
    assert_ne!(asked("kustomizations", "apps"), Some(first), "a new time each time");
    shows_notice(&app, "Asked Flux to reconcile apps and its source");
    assert!(app.tab(id).unwrap().browser.ask.is_none(), "neither asks first");
    // Suspending stops deployments, so it asks; Cancel leaves it be.
    let suspended = || server.object("kustomizations", Some("flux-system"), "apps").unwrap()["spec"]["suspend"].clone();
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Suspend(true))));
    assert!(matches!(&app.tab(id).unwrap().browser.ask, Some(Ask::Confirm { .. })));
    shows(&app, &["Suspend Kustomization apps?", "flux-system", "Cancel"]);
    act_on(&runtime, &mut app, id, Action::Ask(AskEvent::Cancel));
    assert!(suspended().is_null() && app.tab(id).unwrap().browser.ask.is_none(), "nothing was suspended");
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Suspend(true))));
    act_on(&runtime, &mut app, id, Action::Ask(AskEvent::Confirm));
    assert_eq!(suspended(), true);
    pump(&runtime, &mut app, id, "the suspended Kustomization", |app| cell(app, id, 0, "Status") == "Suspended");
    assert!(menu_labels(&app, id).contains(&"Resume".to_string()));
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Suspend(false))));
    assert!(app.tab(id).unwrap().browser.ask.is_none(), "resuming does not ask");
    pump(&runtime, &mut app, id, "the resumed Kustomization", |app| cell(app, id, 0, "Status") == "Ready");

    // A HelmRelease that is stuck says so, and opens into what it
    // installed where it installs.
    open_kind(&runtime, &mut app, id, Section::Flux, "helmreleases");
    assert_eq!(
        (cell(&app, id, 0, "Status"), cell(&app, id, 0, "Message")),
        ("Stalled".into(), "retries exhausted".into())
    );
    assert_eq!((cell(&app, id, 0, "Chart"), cell(&app, id, 0, "Revision")), ("redis".into(), "19.1.0".into()));
    open_line(&runtime, &mut app, id, "cache", "redis");
    assert!(list(&app, id).related_watches().contains(&("Deployment", Some("other"))));
    picture(&app, "ecosystem-flux");
}

/// The shop with KEDA scaling its Deployment through an autoscaler.
fn scalers() -> Behaviour {
    installed(shop_cluster(), &["autoscaling", "keda.sh"])
        .writable()
        .with_object(
            "scaledobjects",
            json!({"metadata": {"name": "web", "namespace": "shop"},
                "spec": {"scaleTargetRef": {"name": "web"}, "minReplicaCount": 1, "maxReplicaCount": 8,
                    "triggers": [{"type": "kafka", "metadata": {"topic": "orders"}, "authenticationRef": {"name": "kafka"}}]},
                "status": {"hpaName": "keda-hpa-web", "conditions": [
                    {"type": "Ready", "status": "True"}, {"type": "Active", "status": "True"}]}}),
        )
        .with_object("triggerauthentications", json!({"metadata": {"name": "kafka", "namespace": "shop"},
            "spec": {"secretTargetRef": [{"parameter": "password", "name": "kafka-login", "key": "password"}]}}))
        .with_object(
            "horizontalpodautoscalers",
            json!({"metadata": {"name": "keda-hpa-web", "namespace": "shop"},
                "spec": {"scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "web"},
                    "minReplicas": 1, "maxReplicas": 8,
                    "metrics": [{"type": "External", "external": {"metric": {"name": "s0-kafka-orders"},
                        "target": {"type": "AverageValue", "averageValue": "50"}}}]},
                "status": {"currentReplicas": 2, "desiredReplicas": 8,
                    "currentMetrics": [{"type": "External", "external": {"metric": {"name": "s0-kafka-orders"},
                        "current": {"averageValue": "400"}}}],
                    "conditions": [{"type": "AbleToScale", "status": "True"}, {"type": "ScalingActive", "status": "True"},
                        {"type": "ScalingLimited", "status": "True", "reason": "TooManyReplicas"}]}}),
        )
}

#[test]
fn a_scaled_object_opens_into_its_autoscaler_and_workload_and_is_paused() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(scalers()));
    let (mut app, id) = connected(&runtime, &server);

    // The autoscaler: what it measures against what it aims for.
    open_kind(&runtime, &mut app, id, Section::Autoscaling, "horizontalpodautoscalers");
    assert_eq!(cell(&app, id, 0, "Metrics"), "s0-kafka-orders 400/50");
    assert_eq!((cell(&app, id, 0, "Replicas"), cell(&app, id, 0, "Desired")), ("2".into(), "8".into()));
    assert_eq!(cell(&app, id, 0, "Status"), "At maximum");
    select_row(&runtime, &mut app, id, 0);
    let (titles, facts) = panel_facts(&app, id);
    assert_eq!(titles, ["Autoscaler", "Metrics"]);
    assert!(facts.contains(&"Replicas: 2 now, 8 wanted".to_string()));
    assert!(facts.contains(&"s0-kafka-orders: 400 of 50".to_string()) && facts.contains(&"Target: web".to_string()));
    let _ = app.update(Message::CloseDetail(id));

    // ScaledObject, the autoscaler KEDA made, the workload, its pods.
    open_kind(&runtime, &mut app, id, Section::Autoscaling, "scaledobjects");
    assert_eq!((cell(&app, id, 0, "Target"), cell(&app, id, 0, "Triggers")), ("Deployment/web".into(), "kafka".into()));
    assert_eq!(cell(&app, id, 0, "Status"), "Active");
    open_line(&runtime, &mut app, id, "web", "keda-hpa-web");
    pump(&runtime, &mut app, id, "the trigger authentication", |app| tree(app, id).len() == 3);
    assert_eq!(tree(&app, id), ["web", "  keda-hpa-web", "  kafka"]);
    assert_eq!(cell(&app, id, 1, "Status"), "At maximum");
    toggle(&mut app, id, 1);
    pump(&runtime, &mut app, id, "the workload", |app| tree(app, id)[2] == "    web");
    pump(&runtime, &mut app, id, "the roll-up", |app| cell(app, id, 2, "Status") == "1 CrashLoopBackOff");
    toggle(&mut app, id, 2);
    assert_eq!(tree(&app, id)[3], "      web-new");

    // Pausing sets KEDA's annotation; resuming takes it away again.
    select_row(&runtime, &mut app, id, 0);
    let (titles, _) = panel_facts(&app, id);
    assert_eq!(titles, ["Scaler", "Trigger kafka"]);
    picture(&app, "ecosystem-autoscaling");
    assert!(menu_labels(&app, id).contains(&"Pause autoscaling".to_string()));
    let paused = || {
        let held = server.object("scaledobjects", Some("shop"), "web").unwrap();
        held["metadata"]["annotations"]["autoscaling.keda.sh/paused"].as_str().map(str::to_string)
    };
    // Pausing stops the scaling, so it asks first.
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::HoldScaling(true))));
    assert!(matches!(&app.tab(id).unwrap().browser.ask, Some(Ask::Confirm { .. })));
    shows(&app, &["Pause autoscaling ScaledObject web?"]);
    assert_eq!(paused(), None, "nothing before the answer");
    act_on(&runtime, &mut app, id, Action::Ask(AskEvent::Confirm));
    assert_eq!(paused().as_deref(), Some("true"));
    shows_notice(&app, "Paused the autoscaling of web");
    pump(&runtime, &mut app, id, "the paused scaler", |app| cell(app, id, 0, "Status") == "Paused");
    assert!(menu_labels(&app, id).contains(&"Resume autoscaling".to_string()));
    act_on(&runtime, &mut app, id, Action::Run(Command::Do(Operation::HoldScaling(false))));
    assert!(app.tab(id).unwrap().browser.ask.is_none(), "resuming does not ask");
    assert_eq!(paused(), None);
    pump(&runtime, &mut app, id, "the resumed scaler", |app| cell(app, id, 0, "Status") == "Active");
    // The autoscaler under it has no such command: KEDA owns it.
    select_row(&runtime, &mut app, id, 1);
    assert!(!menu_labels(&app, id).iter().any(|label| label.contains("autoscaling")));
}
