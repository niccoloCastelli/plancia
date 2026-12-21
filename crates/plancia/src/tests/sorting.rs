//! Sorting by a column in the tables that are not the resource list:
//! a press on a header sorts ascending, a second descending, a third not
//! at all, and a tree keeps what is under a line under it.

use iced::keyboard::Key;
use iced::keyboard::key::Named;
use plancia_ui::table::Sort;

use super::traffic::{cluster as traffic_cluster, said, shown};
use super::*;
use crate::traffic::Event as TrafficEvent;

#[test]
fn a_header_sorts_the_traffic_paths_and_each_path_stays_together() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(traffic_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    shown(&runtime, &mut app, id);
    let send = |app: &mut App, event| {
        let _ = app.update(Message::Traffic(id, event));
    };
    let model = |app: &App| app.tab(id).unwrap().traffic.as_ref().unwrap().sort;
    // Both entry points open, and the Service of the route into its pods.
    send(&mut app, TrafficEvent::Toggle(0));
    send(&mut app, TrafficEvent::Toggle(1));
    send(&mut app, TrafficEvent::Toggle(5));
    let unsorted = [
        "checkout [1/2 backends]",
        "  web [1/2 ready]",
        "    web-new-a [Running]",
        "    web-new-b [CrashLoopBackOff]",
        "  idle [0 endpoints, selector matches no pods]",
        "site [1/2 backends]",
        "  web [1/2 ready]",
        "  api [Service not found]",
    ];
    assert_eq!(said(&app, id), unsorted);
    // The keyboard is on the pod that crashes; it stays on it.
    send(&mut app, TrafficEvent::Step(1));
    send(&mut app, TrafficEvent::Step(3));
    let selected = |app: &App| {
        let traffic = app.tab(id).unwrap().traffic.as_ref().unwrap();
        traffic.selected_position().map(|at| traffic.line(at).unwrap().name.clone())
    };

    // By name: every level by its own names.
    drive(&mut app, |ui| ui.click("NAME").map(drop));
    assert_eq!(model(&app), Some(Sort { column: 0, descending: false }));
    assert_eq!(
        said(&app, id),
        [
            "checkout [1/2 backends]",
            "  idle [0 endpoints, selector matches no pods]",
            "  web [1/2 ready]",
            "    web-new-a [Running]",
            "    web-new-b [CrashLoopBackOff]",
            "site [1/2 backends]",
            "  api [Service not found]",
            "  web [1/2 ready]",
        ]
    );
    assert_eq!(selected(&app).as_deref(), Some("web-new-b"));
    drive(&mut app, |ui| ui.click("NAME").map(drop));
    assert_eq!(model(&app), Some(Sort { column: 0, descending: true }));
    assert_eq!(
        said(&app, id),
        [
            "site [1/2 backends]",
            "  web [1/2 ready]",
            "  api [Service not found]",
            "checkout [1/2 backends]",
            "  web [1/2 ready]",
            "    web-new-b [CrashLoopBackOff]",
            "    web-new-a [Running]",
            "  idle [0 endpoints, selector matches no pods]",
        ]
    );
    // The keys walk the lines in the order they show in.
    let _ = app.key_in_traffic(&Key::Named(Named::ArrowDown));
    assert_eq!(selected(&app).as_deref(), Some("web-new-a"));
    // A line opens and closes where it is now.
    send(&mut app, TrafficEvent::Toggle(4));
    assert_eq!(
        said(&app, id)[3..],
        ["checkout [1/2 backends]", "  web [1/2 ready]", "  idle [0 endpoints, selector matches no pods]"]
    );
    send(&mut app, TrafficEvent::Toggle(4));
    // A third press takes the sort away.
    drive(&mut app, |ui| ui.click("NAME").map(drop));
    assert_eq!(model(&app), None);
    assert_eq!(said(&app, id), unsorted);

    // By status: what is worst first, at every level.
    drive(&mut app, |ui| ui.click("STATUS").map(drop));
    assert_eq!(
        said(&app, id),
        [
            "checkout [1/2 backends]",
            "  idle [0 endpoints, selector matches no pods]",
            "  web [1/2 ready]",
            "    web-new-b [CrashLoopBackOff]",
            "    web-new-a [Running]",
            "site [1/2 backends]",
            "  api [Service not found]",
            "  web [1/2 ready]",
        ]
    );
    // The filter and a change in the cluster keep the order.
    send(&mut app, TrafficEvent::Filter("checkout".into()));
    assert_eq!(said(&app, id).len(), 5);
    assert_eq!(said(&app, id)[1], "  idle [0 endpoints, selector matches no pods]");
    send(&mut app, TrafficEvent::Filter(String::new()));
    // By path, a column only the backends have: the entry points keep
    // their order by name, and so do backends of one path.
    send(&mut app, TrafficEvent::Sort(1));
    send(&mut app, TrafficEvent::Sort(1));
    send(&mut app, TrafficEvent::Sort(3));
    assert_eq!(said(&app, id)[5..], ["site [1/2 backends]", "  web [1/2 ready]", "  api [Service not found]"]);
    send(&mut app, TrafficEvent::Sort(3));
    assert_eq!(
        said(&app, id)[..3],
        ["checkout [1/2 backends]", "  idle [0 endpoints, selector matches no pods]", "  web [1/2 ready]"]
    );
    assert_eq!(said(&app, id)[5..], ["site [1/2 backends]", "  api [Service not found]", "  web [1/2 ready]"]);
}

#[test]
fn argo_applications_sort_inside_their_group_and_their_resources_by_state() {
    use crate::argo::{Event, Grouping, Line, Tab};
    let runtime = Runtime::new().unwrap();
    let behaviour = shop_cluster()
        .with_object("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", Some("tenants")))
        .with_object("applications", argo_app("billing", "retail", "Synced", "Healthy", Some("tenants")))
        .with_object("applications", argo_app("catalog", "retail", "Synced", "Progressing", Some("tenants")))
        .with_object("applications", argo_app("monitoring", "platform", "Synced", "Healthy", None));
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    fn argo(app: &App) -> &crate::argo::Argo {
        app.tabs[0].argo.as_ref().expect("the Argo CD section watches")
    }
    let send = |app: &mut App, event: Event| {
        let _ = app.update(Message::Argo(id, event));
    };
    let lines = |app: &App| -> Vec<String> {
        (0..argo(app).len())
            .map(|at| match argo(app).line(at).unwrap() {
                Line::Group { name, count, .. } => format!("{name} ({count})"),
                Line::App(index) => format!("  {}", argo(app).app(*index).unwrap().name),
            })
            .collect()
    };
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| argo(app).status == WatchStatus::Live);
    let unsorted = ["platform (1)", "  monitoring", "retail (3)", "  billing", "  catalog", "  shop"];
    assert_eq!(lines(&app), unsorted);

    // By health: the groups stay by their name, and inside each the
    // Application that is worst off comes first.
    drive(&mut app, |ui| ui.click("HEALTH").map(drop));
    assert_eq!(argo(&app).sort, Some(Sort { column: 2, descending: false }));
    assert_eq!(lines(&app), ["platform (1)", "  monitoring", "retail (3)", "  shop", "  catalog", "  billing"]);
    drive(&mut app, |ui| ui.click("HEALTH").map(drop));
    assert_eq!(lines(&app), ["platform (1)", "  monitoring", "retail (3)", "  billing", "  catalog", "  shop"]);
    // By name, descending: the groups turn around too.
    send(&mut app, Event::Sort(0));
    send(&mut app, Event::Sort(0));
    assert_eq!(lines(&app), ["retail (3)", "  shop", "  catalog", "  billing", "platform (1)", "  monitoring"]);
    // A closed group stays closed, and the selection follows its
    // Application.
    send(&mut app, Event::Select(1));
    assert_eq!(argo(&app).selected().map(|app| app.name.as_str()), Some("shop"));
    send(&mut app, Event::Toggle(4));
    send(&mut app, Event::Sort(0));
    assert_eq!(argo(&app).sort, None);
    assert_eq!(lines(&app), ["platform (1)", "retail (3)", "  billing", "  catalog", "  shop"]);
    assert!(argo(&app).is_selected(4) && !argo(&app).is_selected(2));
    // Flat, and filtered: the same order.
    send(&mut app, Event::Group(Grouping::None));
    send(&mut app, Event::Sort(1));
    assert_eq!(lines(&app), ["  shop", "  billing", "  catalog", "  monitoring"], "out of sync first");
    send(&mut app, Event::Filter("retail".into()));
    assert_eq!(lines(&app), ["  shop", "  billing", "  catalog"]);

    // The resources of an Application: as Argo CD has them, or by a column.
    send(&mut app, Event::Show(Tab::Resources));
    shows(&app, &["NAME", "SYNC", "HEALTH", "web", "settings"]);
    let order = |app: &App| -> Vec<String> {
        let shop = argo(app).selected().unwrap();
        argo(app).resources_order(shop).into_iter().map(|at| shop.resources[at].name.clone()).collect()
    };
    assert_eq!(order(&app), ["web", "settings"]);
    send(&mut app, Event::SortResources(0));
    assert_eq!(order(&app), ["settings", "web"]);
    // The one that has no health comes after the one that has.
    send(&mut app, Event::SortResources(2));
    assert_eq!(order(&app), ["web", "settings"]);
    // A tick still names the resource it is on.
    send(&mut app, Event::SortResources(0));
    assert_eq!(order(&app), ["settings", "web"]);
    send(&mut app, Event::Pick(1));
    assert_eq!(argo(&app).picked().iter().map(|resource| resource.name.as_str()).collect::<Vec<_>>(), ["settings"]);
}

#[test]
fn the_clusters_page_sorts_by_a_column_inside_its_groups() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let top =
        |app: &App, name: &str| simulator(app).find(name).unwrap_or_else(|_| panic!("{name} is listed")).bounds().y;
    let order = |app: &App| {
        let mut names = ["alpha", "shared", "beta", "orphan"];
        names.sort_by(|a, b| top(app, a).total_cmp(&top(app, b)));
        names
    };
    // As the kubeconfig files have them.
    assert_eq!(order(&app), ["alpha", "shared", "beta", "orphan"]);
    drive(&mut app, |ui| ui.click("CONTEXT").map(drop));
    assert_eq!(app.catalog_sort, Some(Sort { column: 0, descending: false }));
    assert_eq!(order(&app), ["alpha", "beta", "orphan", "shared"]);
    drive(&mut app, |ui| ui.click("CONTEXT").map(drop));
    assert_eq!(order(&app), ["shared", "orphan", "beta", "alpha"]);
    // By server: the one whose cluster is not defined comes last.
    let _ = app.update(Message::SortCatalog(2));
    assert_eq!(order(&app), ["alpha", "beta", "shared", "orphan"]);
    // A favourite stays in its group, above the others.
    let _ = app.update(Message::ToggleFavourite("orphan".into()));
    let _ = app.update(Message::SortCatalog(0));
    assert_eq!(order(&app), ["orphan", "alpha", "beta", "shared"]);
    // A third press: the arranged order again.
    let _ = app.update(Message::SortCatalog(0));
    let _ = app.update(Message::SortCatalog(0));
    assert_eq!(app.catalog_sort, None);
    assert_eq!(order(&app), ["orphan", "alpha", "shared", "beta"]);
}
