//! Saved port-forwards: they are read from the settings when a cluster
//! opens, start when it connects and again when it reconnects, show in
//! the Port forwards view of the Network group, and what is done with
//! them there is written back to the settings.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use plancia_core::forward::{Scheme, Target};
use plancia_core::{Forward, SavedForward};

use super::*;
use crate::forwards::{Ask, Event, OPENED, State};
use crate::shell::Msg;

fn web() -> SavedForward {
    SavedForward {
        local: Some(8080),
        label: "Shop front".to_string(),
        ..SavedForward::new(Target::service("shop", "web"), 80, "")
    }
}

/// An app whose settings hold `saved` for the fake cluster, with the
/// cluster's tab open and not yet connected.
fn opened(server: &FakeApiServer, saved: Vec<SavedForward>, path: Option<PathBuf>) -> (App, TabId) {
    let mut settings = Settings::default();
    settings.set_forwards(&server.kubeconfig(), fake_apiserver::CONTEXT, saved);
    settings.set_sidebar_open("network", true);
    let (mut app, _) = App::with_settings(None, settings, path, None);
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&[server.kubeconfig()])));
    let id = open(&mut app, fake_apiserver::CONTEXT);
    (app, id)
}

fn connect(runtime: &Runtime, app: &mut App, id: TabId) {
    let catalog = app.catalog.clone();
    let session = runtime
        .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
        .unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let listed = runtime.block_on(session.namespaces());
    let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
    let api = runtime.block_on(session.discover());
    let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
}

fn send(app: &mut App, id: TabId, event: Event) {
    let _ = app.update(Message::Forwards(id, event));
}

/// Answer the start of the forward at `position` as the cluster would
/// once the local port is taken.
fn up(app: &mut App, id: TabId, position: usize, local: u16) {
    let entry = &app.tab(id).unwrap().forwards.entries[position];
    assert_eq!(entry.state, State::Starting, "{}", entry.name());
    let forward = Forward::idle(entry.spec.target.clone(), entry.spec.port, local);
    let (entry, run) = (entry.id, entry.run());
    send(app, id, Event::Started(entry, run, Ok(forward)));
}

fn states(app: &App, id: TabId) -> Vec<State> {
    app.tab(id).unwrap().forwards.entries.iter().map(|entry| entry.state.clone()).collect()
}

fn key(app: &mut App, name: Named) {
    let _ = app.update(Message::Shell(Msg::Key(Key::Named(name), Modifiers::empty(), false)));
}

#[test]
fn saved_forwards_start_with_the_connection_and_again_after_a_reconnect() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let manual = SavedForward { autostart: false, ..SavedForward::new(Target::pod("shop", "web-new-a"), 8443, "") };
    let (mut app, id) = opened(&server, vec![web(), manual], None);
    // Before the cluster answers they are there, stopped.
    assert_eq!(states(&app, id), [State::Stopped, State::Stopped]);
    let _ = app.update(Message::SelectSection(id, Section::PortForwards));
    shows(&app, &["Port forwards", "Shop front", "Service shop/web", "localhost:8080", "Stopped", "Starts", "Manual"]);

    connect(&runtime, &mut app, id);
    assert_eq!(states(&app, id), [State::Starting, State::Stopped], "only the one with autostart on");
    shows(&app, &["Starting 1 port forward", "Starting"]);
    up(&mut app, id, 0, 8080);
    assert_eq!(states(&app, id)[0], State::Active { pod: "web".to_string() });
    shows(&app, &["Active", "1 of 2 running"]);
    // It started by itself: nothing more is said.
    hides(&app, &["Forwarding localhost:8080 to web:80 (pod web)"]);

    // The connection is made again: everything stops, and what ran or
    // starts by itself comes back.
    let _ = app.update(Message::Reconnect(id));
    assert_eq!(states(&app, id), [State::Stopped, State::Stopped]);
    hides(&app, &["1 of 2 running"]);
    connect(&runtime, &mut app, id);
    assert_eq!(states(&app, id), [State::Starting, State::Stopped]);
    // A fixed port that is taken: failed, with the reason, and no other
    // port in its place.
    let refused = "could not forward a port to svc/shop/web: the local port 8080 is already in use";
    let entry = &app.tab(id).unwrap().forwards.entries[0];
    let (entry, run) = (entry.id, entry.run());
    send(&mut app, id, Event::Started(entry, run, Err(refused.to_string())));
    assert_eq!(states(&app, id)[0], State::Failed("the local port 8080 is already in use".to_string()));
    shows(&app, &["Failed"]);
    shows_notice(&app, "Could not forward a port to svc/shop/web: the local port 8080 is already in use");
    assert_eq!(app.tab(id).unwrap().forwards.entries[0].local, None);

    // Closing the tab drops them all.
    let _ = app.update(Message::CloseTab(id));
    assert!(app.tabs.is_empty());
}

#[test]
fn the_view_is_in_the_network_group_and_its_buttons_act_on_the_selected_forward() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let (mut app, id) = opened(&server, vec![web()], Some(path.clone()));
    connect(&runtime, &mut app, id);
    up(&mut app, id, 0, 8080);

    // The entry is under Network, after its kinds, and opens the view.
    shows(&app, &["Services", "Port forwards"]);
    drive(&mut app, |ui| ui.click("Port forwards").map(drop));
    assert_eq!(app.tab(id).unwrap().section, Section::PortForwards);
    assert_eq!(app.window_title(), format!("{} \u{b7} Port forwards", fake_apiserver::CONTEXT));
    shows(&app, &["Shop front", "Active", "Stop", "Open in browser", "Copy address", "Edit", "Delete"]);

    // A row is selected with the pointer; the buttons act on it.
    drive(&mut app, |ui| ui.click("Shop front").map(drop));
    assert_eq!(app.tab(id).unwrap().forwards.selected, Some(0));
    OPENED.with_borrow_mut(Vec::clear);
    drive(&mut app, |ui| ui.click("Open in browser").map(drop));
    assert_eq!(OPENED.with_borrow(Clone::clone), ["http://localhost:8080"]);

    // Edit: HTTPS and no autostart; kept in the settings file's model.
    drive(&mut app, |ui| ui.click("Edit").map(drop));
    shows(&app, &["Edit port forward", "Service shop/web, port 80", "Start when the cluster connects"]);
    drive(&mut app, |ui| ui.click("https").map(drop));
    drive(&mut app, |ui| ui.click("Start when the cluster connects").map(drop));
    drive(&mut app, |ui| ui.click("Save").map(drop));
    assert!(app.tab(id).unwrap().forwards.ask.is_none());
    let kept = app.settings.forwards_of(&server.kubeconfig(), fake_apiserver::CONTEXT);
    assert_eq!((kept[0].scheme, kept[0].autostart, kept[0].local), (Scheme::Https, false, Some(8080)));
    shows(&app, &["Manual", "Saved the forward to web:80"]);
    drive(&mut app, |ui| ui.click("Open in browser").map(drop));
    assert_eq!(OPENED.with_borrow(|opened| opened.last().cloned()).as_deref(), Some("https://localhost:8080"));

    // A forward started from a side panel is listed too, not saved until
    // asked; saving it writes it to the settings.
    send(&mut app, id, Event::Forward(Target::pod("shop", "web-new-a"), 8443, "admin".to_string()));
    up(&mut app, id, 1, 40123);
    shows(&app, &["Not saved", "localhost:40123", "2 of 2 running"]);
    send(&mut app, id, Event::Select(1));
    shows(&app, &["Save"]);
    drive(&mut app, |ui| ui.click("Save").map(drop));
    let kept = app.settings.forwards_of(&server.kubeconfig(), fake_apiserver::CONTEXT);
    assert_eq!(kept.len(), 2);
    assert_eq!((kept[1].scheme, kept[1].local, kept[1].autostart), (Scheme::Https, None, true));
    // After a restart they are read back.
    app.settings.save(&path).unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    assert_eq!(loaded.settings.forwards_of(&server.kubeconfig(), fake_apiserver::CONTEXT), kept);

    // Stop, then delete after the question.
    drive(&mut app, |ui| ui.click("Stop").map(drop));
    assert_eq!(states(&app, id)[1], State::Stopped);
    shows(&app, &["Stopped forwarding localhost:40123", "Start"]);
    drive(&mut app, |ui| ui.click("Delete").map(drop));
    assert!(matches!(app.tab(id).unwrap().forwards.ask, Some(Ask::Delete { .. })));
    shows(&app, &["Delete this port forward?", "Pod web-new-a port 8443"]);
    drive(&mut app, |ui| ui.click("Delete port forward").map(drop));
    assert_eq!(app.tab(id).unwrap().forwards.entries.len(), 1);
    assert_eq!(app.settings.forwards_of(&server.kubeconfig(), fake_apiserver::CONTEXT).len(), 1);
}

#[test]
fn the_list_of_forwards_is_walked_with_the_keyboard() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let other = SavedForward { autostart: false, ..SavedForward::new(Target::pod("shop", "web-new-a"), 8443, "") };
    let (mut app, id) = opened(&server, vec![web(), other], None);
    connect(&runtime, &mut app, id);
    up(&mut app, id, 0, 8080);
    let _ = app.update(Message::SelectSection(id, Section::PortForwards));
    // The list is a region of the window's focus order.
    let _ = app.update(Message::Shell(Msg::Key(Key::Named(Named::F6), Modifiers::empty(), false)));
    for _ in 0..4 {
        if app.shows_ring(crate::keys::TABLE) {
            break;
        }
        let _ = app.update(Message::Shell(Msg::Key(Key::Named(Named::F6), Modifiers::empty(), false)));
    }
    assert!(app.shows_ring(crate::keys::TABLE), "F6 reaches the list");
    let selected = |app: &App| app.tab(id).unwrap().forwards.selected_position();
    assert_eq!(selected(&app), Some(0), "the first row, while none was chosen");
    key(&mut app, Named::ArrowDown);
    assert_eq!(selected(&app), Some(1));
    key(&mut app, Named::ArrowUp);
    assert_eq!(selected(&app), Some(0));
    // Enter opens a running forward in the browser.
    OPENED.with_borrow_mut(Vec::clear);
    key(&mut app, Named::Enter);
    assert_eq!(OPENED.with_borrow(Clone::clone), ["http://localhost:8080"]);
    // Space stops it, and starts it again.
    key(&mut app, Named::Space);
    assert_eq!(states(&app, id)[0], State::Stopped);
    key(&mut app, Named::Space);
    assert_eq!(states(&app, id)[0], State::Starting);
    // Down, End and Home move; Enter on a stopped one starts it.
    key(&mut app, Named::End);
    assert_eq!(selected(&app), Some(1));
    key(&mut app, Named::Enter);
    assert_eq!(states(&app, id)[1], State::Starting);
    key(&mut app, Named::Home);
    assert_eq!(selected(&app), Some(0));
    // Delete asks; the dialog starts on Cancel, Right and Enter confirm.
    key(&mut app, Named::Delete);
    assert!(matches!(app.tab(id).unwrap().forwards.ask, Some(Ask::Delete { .. })));
    key(&mut app, Named::Enter);
    assert_eq!(app.tab(id).unwrap().forwards.entries.len(), 2, "Enter on Cancel keeps it");
    key(&mut app, Named::Delete);
    key(&mut app, Named::ArrowRight);
    key(&mut app, Named::Enter);
    assert_eq!(app.tab(id).unwrap().forwards.entries.len(), 1);
    // Escape closes the edit dialog without a change.
    send(&mut app, id, Event::Edit(1));
    key(&mut app, Named::Escape);
    assert!(app.tab(id).unwrap().forwards.ask.is_none());
}

#[test]
fn a_service_offers_its_ports_and_the_scheme_follows_the_port() {
    let runtime = Runtime::new().unwrap();
    let behaviour = shop_cluster().with_object(
        "services",
        json!({"metadata": {"name": "admin", "namespace": "shop"},
            "spec": {"type": "ClusterIP", "clusterIP": "10.43.0.10", "selector": {"app": "web"},
                "ports": [{"port": 443, "name": "https", "protocol": "TCP"}, {"port": 53, "protocol": "UDP"}]}}),
    );
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Network, "services");
    pump_live(&runtime, &mut app, id);
    let admin = (0..2).find(|row| cell(&app, id, *row, "Name") == "admin").expect("the admin Service");
    select_row(&runtime, &mut app, id, admin);
    shows(&app, &["Ports", "443/TCP https", "53/UDP", "Forward"]);

    let _ = app.update(Message::Browse(id, Action::Forward(443)));
    let forwards = &app.tab(id).unwrap().forwards;
    assert_eq!(forwards.entries[0].spec, SavedForward::new(Target::service("shop", "admin"), 443, "https"));
    assert_eq!(forwards.entries[0].spec.scheme, Scheme::Https);
    // UDP cannot be carried: its button does nothing.
    let _ = app.update(Message::Browse(id, Action::Forward(53)));
    up(&mut app, id, 0, 40443);
    shows(&app, &["localhost:40443"]);
    shows_notice(&app, "Forwarding localhost:40443 to admin:443 (pod admin)");
    OPENED.with_borrow_mut(Vec::clear);
    send(&mut app, id, Event::Open(0));
    assert_eq!(OPENED.with_borrow(Clone::clone), ["https://localhost:40443"]);
}
