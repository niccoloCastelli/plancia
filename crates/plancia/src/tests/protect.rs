//! Protected and read-only clusters: the marks, the name that has to be
//! typed before something destructive, and a read-only cluster that
//! offers no change and refuses what is tried all the same.

use super::*;
use crate::browser::{Ask, AskEvent, Command};
use crate::clusters::ClusterMsg;
use crate::shell::Msg;
use plancia_core::Operation;
use plancia_ui::confirm::{PROTECTED_ASK, PROTECTED_TITLE, PROTECTED_WRONG};

const FAKE: &str = fake_apiserver::CONTEXT;

fn cluster(app: &mut App, message: ClusterMsg) {
    let _ = app.update(Message::Shell(Msg::Cluster(message)));
}

/// Send a message and do what the app's runtime would with its task.
fn send(runtime: &Runtime, app: &mut App, message: Message) {
    let task = app.update(message);
    run_task(runtime, app, task);
}

fn browse(runtime: &Runtime, app: &mut App, id: TabId, action: Action) {
    send(runtime, app, Message::Browse(id, action));
}

fn key(app: &mut App, named: iced::keyboard::key::Named) {
    let key = iced::keyboard::Key::Named(named);
    let _ = app.update(Message::Shell(Msg::Key(key, Default::default(), false)));
}

fn said(app: &App, id: TabId) -> Vec<String> {
    app.tab(id).unwrap().browser.toasts.shown().iter().map(|toast| toast.text.clone()).collect()
}

/// The writes the fake server was asked for.
fn writes(server: &FakeApiServer) -> Vec<String> {
    server.requests().into_iter().filter(|request| !request.starts_with("GET ")).collect()
}

#[test]
fn a_cluster_is_marked_from_its_menu_and_its_settings_and_the_file_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");
    let (mut app, _) = App::with_settings(None, Settings::default(), Some(path.clone()), None);
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&[fixture("first.yaml")])));
    let source = app.catalog.get("alpha").unwrap().source.clone();
    assert_eq!(app.protection_of("alpha"), Default::default());

    // The tile's menu has both, each with its tick.
    let _ = app.update(Message::RailMenu(Some("alpha".into())));
    shows(&app, &["Protected", "Read-only"]);
    cluster(&mut app, ClusterMsg::Protect("alpha".into(), true));
    assert!(app.settings.is_protected(&source, "alpha") && !app.settings.is_read_only(&source, "alpha"));
    assert_eq!(app.protection_of("alpha").name.as_deref(), Some("alpha"));
    shows_notice(&app, "alpha is protected");
    // The other clusters are as they were.
    assert_eq!(app.protection_of("beta"), Default::default());

    // The name to type is the one the app shows for the cluster.
    cluster(&mut app, ClusterMsg::Edit("alpha".into(), true));
    shows(&app, &["Protection", crate::clusters::PROTECTED_LABEL, crate::clusters::READ_ONLY_LABEL]);
    cluster(&mut app, ClusterMsg::Name("Production".into()));
    cluster(&mut app, ClusterMsg::ReadOnly(true));
    cluster(&mut app, ClusterMsg::Save);
    assert!(app.settings.is_protected(&source, "alpha") && app.settings.is_read_only(&source, "alpha"));
    let protect = app.protection_of("alpha");
    assert_eq!((protect.name.as_deref(), protect.read_only), (Some("Production"), true));

    // Open, the title bar says both on every page of the cluster.
    hides(&app, &[crate::protect::READ_ONLY_ROW]);
    let id = open(&mut app, "alpha");
    shows(&app, &[chrome::PROTECTED, chrome::READ_ONLY]);
    assert!(app.tab(id).unwrap().gate.is_read_only(), "the gate is shut with the setting");
    let _ = app.update(Message::ShowCatalog);
    hides(&app, &[chrome::PROTECTED, chrome::READ_ONLY]);

    // Kept in the file (the tasks of these tests are dropped: written by
    // hand), and read back at the next start.
    app.settings.save(&path).unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    assert!(loaded.settings.is_protected(&source, "alpha") && loaded.settings.is_read_only(&source, "alpha"));

    // Off again from the menu: each asks first, and while the cluster
    // is protected the answer wants its name. The gate opens with the yes.
    cluster(&mut app, ClusterMsg::Lock("alpha".into(), false));
    shows(&app, &["Allow changes to Production?", PROTECTED_ASK]);
    cluster(&mut app, ClusterMsg::Unguard);
    assert!(app.settings.is_read_only(&source, "alpha"), "not without the name");
    cluster(&mut app, ClusterMsg::Typed("Production".into()));
    cluster(&mut app, ClusterMsg::Unguard);
    assert!(!app.settings.is_read_only(&source, "alpha") && app.settings.is_protected(&source, "alpha"));
    assert!(!app.tab(id).unwrap().gate.is_read_only());
    cluster(&mut app, ClusterMsg::Protect("alpha".into(), false));
    cluster(&mut app, ClusterMsg::Typed("Production".into()));
    cluster(&mut app, ClusterMsg::Unguard);
    assert!(app.settings.guards.is_empty());
    shows_notice(&app, "Production is no longer protected");
}

/// Turning protection off is itself guarded: from the tile's menu and
/// from the settings dialog it asks for the cluster's name. Turning it
/// on is one press. Read-only off asks a plain question, unless the
/// cluster is protected too.
#[test]
fn taking_protection_away_asks_for_the_name_and_read_only_asks_plainly() {
    use crate::clusters::ClusterDialog;
    let mut app = app_with(&["first.yaml"]);
    let source = app.catalog.get("alpha").unwrap().source.clone();
    let protected = |app: &App| app.settings.is_protected(&source, "alpha");
    let read_only = |app: &App| app.settings.is_read_only(&source, "alpha");
    let asking = |app: &App| matches!(app.shell.cluster_dialog, Some(ClusterDialog::Unguard { .. }));

    // On: one press, no question.
    cluster(&mut app, ClusterMsg::Protect("alpha".into(), true));
    assert!(protected(&app) && app.shell.cluster_dialog.is_none());

    // Off from the menu: a question that wants the name. Not the button,
    // not Enter, not a name that is nearly it.
    cluster(&mut app, ClusterMsg::Protect("alpha".into(), false));
    assert!(asking(&app) && protected(&app));
    shows(&app, &["Stop protecting alpha?", PROTECTED_TITLE, PROTECTED_ASK, "Stop protecting", "Cancel"]);
    assert!(has(&app, plancia_ui::confirm::TYPED_ID));
    cluster(&mut app, ClusterMsg::Unguard);
    key(&mut app, iced::keyboard::key::Named::ArrowRight);
    key(&mut app, iced::keyboard::key::Named::Enter);
    assert!(!app.dialog_ring(0) && !app.dialog_ring(1), "the name field has the keyboard");
    for near in ["alph", "Alpha", "alpha "] {
        cluster(&mut app, ClusterMsg::Typed(near.into()));
        cluster(&mut app, ClusterMsg::Unguard);
        assert!(asking(&app) && protected(&app), "{near:?} is not the name");
    }
    // Cancel leaves it protected; Escape too.
    cluster(&mut app, ClusterMsg::Close);
    assert!(app.shell.cluster_dialog.is_none() && protected(&app));
    cluster(&mut app, ClusterMsg::Protect("alpha".into(), false));
    key(&mut app, iced::keyboard::key::Named::Escape);
    assert!(app.shell.cluster_dialog.is_none() && protected(&app));
    // The name: it stops being protected.
    cluster(&mut app, ClusterMsg::Protect("alpha".into(), false));
    cluster(&mut app, ClusterMsg::Typed("alpha".into()));
    cluster(&mut app, ClusterMsg::Unguard);
    assert!(!protected(&app) && app.shell.cluster_dialog.is_none());
    shows_notice(&app, "alpha is no longer protected");

    // Read-only on a cluster that is not protected: on at once, off after
    // a plain question, where Enter alone cancels and the action is one
    // step to the right.
    cluster(&mut app, ClusterMsg::Lock("alpha".into(), true));
    assert!(read_only(&app) && app.shell.cluster_dialog.is_none());
    cluster(&mut app, ClusterMsg::Lock("alpha".into(), false));
    assert!(asking(&app) && read_only(&app));
    shows(&app, &["Allow changes to alpha?", "Allow changes"]);
    hides(&app, &[PROTECTED_ASK]);
    assert!(!has(&app, plancia_ui::confirm::TYPED_ID));
    key(&mut app, iced::keyboard::key::Named::Enter);
    assert!(app.shell.cluster_dialog.is_none() && read_only(&app), "Enter on Cancel changes nothing");
    cluster(&mut app, ClusterMsg::Lock("alpha".into(), false));
    key(&mut app, iced::keyboard::key::Named::ArrowRight);
    key(&mut app, iced::keyboard::key::Named::Enter);
    assert!(!read_only(&app));

    // The settings dialog: unticking asks on Save, with the name; a no
    // goes back to the dialog as it was left, a yes saves all of it.
    cluster(&mut app, ClusterMsg::Protect("alpha".into(), true));
    cluster(&mut app, ClusterMsg::Lock("alpha".into(), true));
    cluster(&mut app, ClusterMsg::Edit("alpha".into(), true));
    cluster(&mut app, ClusterMsg::Short("AL".into()));
    cluster(&mut app, ClusterMsg::Protected(false));
    cluster(&mut app, ClusterMsg::ReadOnly(false));
    cluster(&mut app, ClusterMsg::Save);
    assert!(asking(&app) && protected(&app) && read_only(&app), "nothing is saved yet");
    assert_eq!(app.cluster_short("alpha"), None);
    shows(&app, &["Stop protecting alpha and allow changes?", PROTECTED_ASK]);
    cluster(&mut app, ClusterMsg::Unguard);
    assert!(asking(&app));
    cluster(&mut app, ClusterMsg::Close);
    assert!(matches!(
        &app.shell.cluster_dialog,
        Some(ClusterDialog::Edit { short, protected: false, read_only: false, .. }) if short == "AL"
    ));
    cluster(&mut app, ClusterMsg::Save);
    cluster(&mut app, ClusterMsg::Typed("alpha".into()));
    cluster(&mut app, ClusterMsg::Unguard);
    assert!(app.shell.cluster_dialog.is_none() && !protected(&app) && !read_only(&app));
    assert_eq!(app.cluster_short("alpha").as_deref(), Some("AL"));
    // A Save that takes nothing away asks nothing.
    cluster(&mut app, ClusterMsg::Edit("alpha".into(), true));
    cluster(&mut app, ClusterMsg::Protected(true));
    cluster(&mut app, ClusterMsg::Save);
    assert!(app.shell.cluster_dialog.is_none() && protected(&app));
}

#[test]
fn a_protected_cluster_wants_its_name_typed_before_anything_destructive() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    cluster(&mut app, ClusterMsg::Protect(FAKE.into(), true));
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    let held = |name: &str| server.object("deployments", Some("shop"), name);
    let asks = |app: &App| app.tab(id).unwrap().browser.ask.clone();
    let confirm = |app: &mut App| send(&runtime, app, Message::Browse(id, Action::Ask(AskEvent::Confirm)));

    // Delete asks as everywhere, and for the name of the cluster too.
    browse(&runtime, &mut app, id, Action::Context(1));
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Delete)));
    assert!(matches!(asks(&app), Some(Ask::Confirm { operation: Operation::Delete, .. })));
    assert_eq!(app.tab(id).unwrap().name_wanted(), Some(FAKE));
    shows(&app, &["Delete Deployment web?", PROTECTED_TITLE, PROTECTED_ASK, FAKE]);
    assert!(has(&app, plancia_ui::confirm::TYPED_ID));

    // The keyboard starts in the name field, not on Cancel: no button
    // wears the ring, and Enter in the field with a name that is not
    // right yet does nothing. It does not cancel.
    key(&mut app, iced::keyboard::key::Named::ArrowRight);
    assert!(!app.dialog_ring(plancia_ui::confirm::CANCEL) && !app.dialog_ring(plancia_ui::confirm::ACTION));
    browse(&runtime, &mut app, id, Action::Ask(AskEvent::Cancel));
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Delete)));
    drive(&mut app, |ui| {
        ui.click(selector::id(plancia_ui::confirm::TYPED_ID))?;
        ui.typewrite("fak");
        ui.tap_key(iced::keyboard::key::Named::Enter);
        Ok(())
    });
    assert_eq!(app.tab(id).unwrap().typed, "fak");
    assert!(asks(&app).is_some() && held("web").is_some(), "Enter in the field is not Cancel");
    let _ = app.update(Message::TypeName(id, String::new()));

    // Nothing typed: neither the message of the button, nor the keys
    // that walk to it, nor Enter confirm.
    confirm(&mut app);
    key(&mut app, iced::keyboard::key::Named::ArrowRight);
    key(&mut app, iced::keyboard::key::Named::Enter);
    assert!(asks(&app).is_some() && held("web").is_some(), "the question stays, the object too");

    // Nearly the name is not the name; the dialog says so once it
    // cannot become it any more.
    for near in ["fak", "Fake", "fake ", " fake", "fakee"] {
        let _ = app.update(Message::TypeName(id, near.into()));
        confirm(&mut app);
        assert!(asks(&app).is_some() && held("web").is_some(), "{near:?} is not the name");
    }
    shows(&app, &[PROTECTED_WRONG]);
    let _ = app.update(Message::TypeName(id, "fak".into()));
    hides(&app, &[PROTECTED_WRONG]);
    assert!(writes(&server).is_empty(), "{:?}", writes(&server));

    // Cancelled, what was typed is forgotten: the next question starts empty.
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    browse(&runtime, &mut app, id, Action::Ask(AskEvent::Cancel));
    assert!(app.tab(id).unwrap().typed.is_empty());
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Delete)));
    confirm(&mut app);
    assert!(asks(&app).is_some() && held("web").is_some());

    // The name, exactly: the delete goes ahead.
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    confirm(&mut app);
    assert!(asks(&app).is_none() && held("web").is_none());
    assert_eq!(writes(&server).len(), 1);
    assert!(app.tab(id).unwrap().typed.is_empty());

    // Scaling to zero stops everything, so it asks once more, a plain
    // question; scaling to another number does not.
    pump(&runtime, &mut app, id, "the deletion", |app| list(app, id).total() == 1);
    server.apply(
        "deployments",
        json!({"metadata": {"name": "idle", "namespace": "shop", "uid": "d-idle"}, "spec": {"replicas": 3}}),
    );
    pump(&runtime, &mut app, id, "the replicas", |app| cell(app, id, 0, "Ready").contains('3'));
    browse(&runtime, &mut app, id, Action::Context(0));
    browse(&runtime, &mut app, id, Action::Run(Command::Scale));
    assert_eq!(app.tab(id).unwrap().name_wanted(), None, "a number is asked for first");
    browse(&runtime, &mut app, id, Action::Ask(AskEvent::Input("4".into())));
    confirm(&mut app);
    assert_eq!(held("idle").unwrap()["spec"]["replicas"], 4);
    browse(&runtime, &mut app, id, Action::Run(Command::Scale));
    browse(&runtime, &mut app, id, Action::Ask(AskEvent::Input("0".into())));
    confirm(&mut app);
    assert!(matches!(asks(&app), Some(Ask::Confirm { operation: Operation::Scale(0), .. })));
    shows(&app, &["Scale to zero Deployment idle?", "Every pod is stopped until it is scaled up again."]);
    hides(&app, &[PROTECTED_ASK]);
    assert_eq!(app.tab(id).unwrap().name_wanted(), None);
    assert_eq!(held("idle").unwrap()["spec"]["replicas"], 4, "asked first");
    confirm(&mut app);
    assert_eq!(held("idle").unwrap()["spec"]["replicas"], 0);

    // A restart asks as on any cluster, without the name.
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Restart)));
    shows(&app, &["Restart Deployment idle?"]);
    hides(&app, &[PROTECTED_ASK]);
    assert_eq!(app.tab(id).unwrap().name_wanted(), None);
    browse(&runtime, &mut app, id, Action::Ask(AskEvent::Cancel));

    // What stops nothing and removes nothing goes on without a question.
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Pause(true))));
    assert!(asks(&app).is_none());
    assert_eq!(held("idle").unwrap()["spec"]["paused"], true);

    // A node: cordoning asks here (it does not on other clusters), a
    // plain question; draining wants the name as deleting does.
    // Uncordoning does not ask.
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    let node = || server.object("nodes", None, "node-00").unwrap();
    browse(&runtime, &mut app, id, Action::Context(0));
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Cordon(true))));
    shows(&app, &["Cordon Node node-00?", "No new pod is scheduled on the node. The pods on it stay."]);
    hides(&app, &[PROTECTED_ASK]);
    assert!(node()["spec"]["unschedulable"].is_null(), "asked first");
    confirm(&mut app);
    assert_eq!(node()["spec"]["unschedulable"], true);
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Drain)));
    shows(&app, &["Drain Node node-00?", PROTECTED_ASK]);
    confirm(&mut app);
    assert!(server.object("pods", Some("shop"), "web-new-a").is_some(), "nothing is evicted without the name");
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    confirm(&mut app);
    assert!(server.object("pods", Some("shop"), "web-new-a").is_none());
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Cordon(false))));
    assert!(asks(&app).is_none());
    assert_eq!(node()["spec"]["unschedulable"], false);

    // The name is the one the app shows: renamed, the new one is wanted.
    let source = server.kubeconfig();
    assert!(app.settings.set_cluster_names(&source, FAKE, "Prod EU", ""));
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Drain)));
    assert_eq!(app.tab(id).unwrap().name_wanted(), Some("Prod EU"));
    shows(&app, &["Prod EU"]);
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    confirm(&mut app);
    assert!(asks(&app).is_some(), "the context name is no longer the name");
    browse(&runtime, &mut app, id, Action::Ask(AskEvent::Cancel));

    // Applying edited YAML wants the name; the server's dry run does not.
    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    select_row(&runtime, &mut app, id, 0);
    let edit = |app: &mut App, event| send(&runtime, app, Message::Browse(id, Action::Edit(event)));
    let stored = |server: &FakeApiServer| {
        writes(server).iter().filter(|request| request.starts_with("PUT ") && !request.contains("dryRun")).count()
    };
    let _ = app.update(Message::Browse(id, Action::Edit(crate::browser::EditEvent::Begin)));
    let settings = (list(&app, id).kind.clone(), ObjKey::new(Some("shop"), "settings"));
    perform(&runtime, &mut app, id, Effect::FetchForEdit(settings.0, settings.1));
    edit(&mut app, crate::browser::EditEvent::Validate);
    assert!(asks(&app).is_none(), "a dry run is not asked about");
    edit(&mut app, crate::browser::EditEvent::Apply);
    assert!(matches!(asks(&app), Some(Ask::Apply { .. })));
    assert_eq!(app.tab(id).unwrap().name_wanted(), Some("Prod EU"));
    shows(&app, &["Apply the edited YAML of ConfigMap settings?", PROTECTED_ASK]);
    confirm(&mut app);
    assert!(asks(&app).is_some());
    assert_eq!(stored(&server), 0, "{:?}", writes(&server));
    let _ = app.update(Message::TypeName(id, "Prod EU".into()));
    confirm(&mut app);
    assert!(asks(&app).is_none());
    assert_eq!(stored(&server), 1, "{:?}", writes(&server));
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    browse(&runtime, &mut app, id, Action::Context(0));

    // Without the protection the same questions are confirmed as before.
    cluster(&mut app, ClusterMsg::Protect(FAKE.into(), false));
    cluster(&mut app, ClusterMsg::Typed("Prod EU".into()));
    cluster(&mut app, ClusterMsg::Unguard);
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Drain)));
    hides(&app, &[PROTECTED_ASK]);
    assert_eq!(app.tab(id).unwrap().name_wanted(), None);
    confirm(&mut app);
    assert!(asks(&app).is_none());
}

#[test]
fn a_read_only_cluster_offers_no_change_and_refuses_what_is_tried() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    browse(&runtime, &mut app, id, Action::Context(1));
    pump(&runtime, &mut app, id, "the pods under the row", |app| menu_labels(app, id).contains(&"Logs".to_string()));
    // A question that is open when the cluster is made read-only closes.
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Delete)));
    assert!(app.tab(id).unwrap().browser.ask.is_some());
    cluster(&mut app, ClusterMsg::Lock(FAKE.into(), true));
    assert!(app.tab(id).unwrap().browser.ask.is_none());
    shows(&app, &[chrome::READ_ONLY]);

    // The menu keeps its rows where they were; those that change the
    // cluster are disabled and the last row says why.
    browse(&runtime, &mut app, id, Action::Context(1));
    let items = app.tab(id).unwrap().browser.context_items();
    let enabled: Vec<&str> = items.iter().filter(|item| item.is_enabled()).filter_map(|item| item.label()).collect();
    // Pinning changes nothing in the cluster.
    assert_eq!(enabled, ["Copy name", "Copy as kubectl command", "Pin", "Logs"]);
    assert_eq!(
        menu_labels(&app, id)[5..],
        ["Scale\u{2026}", "Restart", "Pause rollout", "-", "Delete", "-", crate::protect::READ_ONLY_ROW]
    );

    // A key, or the command palette, asks for it all the same: nothing
    // is asked or sent, and a note says why.
    let delete = iced::keyboard::Key::Named(iced::keyboard::key::Named::Delete);
    browse(&runtime, &mut app, id, Action::TableKey(delete, Default::default()));
    assert!(app.tab(id).unwrap().browser.ask.is_none());
    assert_eq!(
        said(&app, id).last().unwrap(),
        "Delete was not done: this cluster is read-only in Plancia, so nothing was changed"
    );
    for command in
        [Command::Scale, Command::Shell, Command::Do(Operation::Restart), Command::Do(Operation::Pause(true))]
    {
        browse(&runtime, &mut app, id, Action::Run(command));
        assert!(app.tab(id).unwrap().browser.ask.is_none(), "{command:?}");
    }

    // The YAML cannot be edited; the side panel's pencil is disabled.
    select_row(&runtime, &mut app, id, 1);
    let _ = app.update(Message::ShowDetailTab(id, DetailTab::Yaml));
    browse(&runtime, &mut app, id, Action::Edit(crate::browser::EditEvent::Begin));
    assert!(app.tab(id).unwrap().browser.detail.as_ref().unwrap().edit.is_none());

    // A button that was missed: the write is asked of the session
    // directly, as the app does, and the session refuses it unsent.
    let web = crate::browser::Target { kind: list(&app, id).kind.clone(), key: ObjKey::new(Some("shop"), "web") };
    perform(&runtime, &mut app, id, Effect::Operate(vec![web.clone()], Operation::Delete));
    let refused = said(&app, id).last().unwrap().clone();
    assert!(refused.contains("read-only in Plancia"), "{refused}");
    let yaml =
        "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n  namespace: shop\nspec:\n  replicas: 9\n";
    let session = app.tab(id).unwrap().session.clone().unwrap();
    let applied = runtime.block_on(session.apply_yaml(&web.kind, &web.key, yaml, false));
    assert!(matches!(applied, Err(SessionError::ReadOnly { .. })), "{applied:?}");
    assert_eq!(server.object("deployments", Some("shop"), "web").unwrap()["spec"]["replicas"], 2);
    assert!(writes(&server).is_empty(), "{:?}", writes(&server));

    // No automation runs, from the list or from its own page.
    let pod = plancia_automation::Target { kind: "Pod".into(), name: "web-new-a".into(), ..Default::default() };
    let _ = app.update(Message::Automations(id, crate::automations::Event::RunOn("Anything".into(), vec![pod])));
    let automations = &app.tab(id).unwrap().automations;
    assert!(automations.ask.is_none() && automations.runs.is_empty());
    assert!(automations.toasts.shown().last().unwrap().text.contains("read-only in Plancia"));
    assert!(automations.gate.is_read_only(), "its runs ask the same gate");

    // Reading goes on: the list is live and a port-forward is not a write.
    assert_eq!(list(&app, id).status, WatchStatus::Live);

    // Turned off, after its question, the same session writes again.
    cluster(&mut app, ClusterMsg::Lock(FAKE.into(), false));
    assert!(app.tab(id).unwrap().gate.is_read_only(), "not before the yes");
    cluster(&mut app, ClusterMsg::Unguard);
    perform(&runtime, &mut app, id, Effect::Operate(vec![web], Operation::Scale(3)));
    assert_eq!(server.object("deployments", Some("shop"), "web").unwrap()["spec"]["replicas"], 3);
}

#[test]
fn argo_cd_and_helm_ask_for_the_name_where_they_remove_and_stop_when_read_only() {
    use crate::argo::{Ask as ArgoAsk, Event};
    let runtime = Runtime::new().unwrap();
    let behaviour = shop_cluster()
        .writable()
        .with_object("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", None))
        .with_object("secrets", release_secret("shop", "web", 1, "superseded", 2))
        .with_object("secrets", release_secret("shop", "web", 2, "deployed", 3));
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    cluster(&mut app, ClusterMsg::Protect(FAKE.into(), true));
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| {
        app.tabs[0].argo.as_ref().is_some_and(|argo| argo.status == WatchStatus::Live)
    });
    let argo = |app: &mut App, event| {
        let task = app.update(Message::Argo(id, event));
        run_task(&runtime, app, task);
    };
    let operation = || server.object("applications", Some("argocd"), "shop").unwrap()["operation"].clone();
    argo(&mut app, Event::Group(crate::argo::Grouping::None));
    argo(&mut app, Event::Select(0));

    // A plain sync is as on any cluster. With pruning it deletes, and
    // wants the name; as a dry run it changes nothing, and does not.
    argo(&mut app, Event::Sync);
    assert_eq!(app.tab(id).unwrap().name_wanted(), None);
    hides(&app, &[PROTECTED_ASK]);
    argo(&mut app, Event::SyncPrune(true));
    assert_eq!(app.tab(id).unwrap().name_wanted(), Some(FAKE));
    shows(&app, &[PROTECTED_TITLE, PROTECTED_ASK]);
    argo(&mut app, Event::Confirm);
    assert!(matches!(app.tabs[0].argo.as_ref().unwrap().ask, Some(ArgoAsk::Sync { prune: true, .. })));
    assert!(operation().is_null(), "nothing was asked of Argo CD");
    argo(&mut app, Event::SyncDryRun(true));
    assert_eq!(app.tab(id).unwrap().name_wanted(), None);
    argo(&mut app, Event::SyncDryRun(false));
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    argo(&mut app, Event::Confirm);
    assert!(app.tabs[0].argo.as_ref().unwrap().ask.is_none());
    assert_eq!(operation()["sync"]["prune"], true);

    // Helm: a rollback and an uninstall want the name.
    let _ = app.update(Message::SelectSection(id, Section::Helm));
    pump(&runtime, &mut app, id, "the releases", |app| {
        app.tabs[0].helm.as_ref().is_some_and(|helm| helm.status == WatchStatus::Live)
    });
    app.tabs[0].helm.as_mut().unwrap().helm = Some("/nonexistent/helm".into());
    let helm = |app: &mut App, event| {
        let _ = app.update(Message::Helm(id, event));
    };
    helm(&mut app, crate::helm::Event::Select(0));
    for event in [crate::helm::Event::Uninstall, crate::helm::Event::Rollback(1)] {
        helm(&mut app, event);
        assert_eq!(app.tab(id).unwrap().name_wanted(), Some(FAKE));
        shows(&app, &[PROTECTED_ASK]);
        helm(&mut app, crate::helm::Event::Confirm);
        let model = app.tabs[0].helm.as_ref().unwrap();
        assert!(model.ask.is_some() && !model.running, "helm is not run without the name");
        helm(&mut app, crate::helm::Event::Cancel);
    }
    helm(&mut app, crate::helm::Event::Uninstall);
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    helm(&mut app, crate::helm::Event::Confirm);
    assert!(app.tabs[0].helm.as_ref().unwrap().running);
    helm(&mut app, crate::helm::Event::Ran("Uninstall".into(), Err("not run in this test".into())));
    // The page of the failed command is put away.
    helm(&mut app, crate::helm::Event::CloseRun);

    // Read-only: neither section asks or sends anything, and both say why.
    cluster(&mut app, ClusterMsg::Lock(FAKE.into(), true));
    shows(&app, &[crate::protect::READ_ONLY]);
    for event in [crate::helm::Event::Uninstall, crate::helm::Event::Rollback(1), crate::helm::Event::Upgrade] {
        helm(&mut app, event);
        let model = app.tabs[0].helm.as_ref().unwrap();
        assert!(model.ask.is_none() && !model.running);
    }
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(&runtime, &mut app, id, "the applications", |app| {
        app.tabs[0].argo.as_ref().is_some_and(|argo| argo.status == WatchStatus::Live)
    });
    argo(&mut app, Event::Group(crate::argo::Grouping::None));
    argo(&mut app, Event::Select(0));
    shows(&app, &[crate::protect::READ_ONLY]);
    let before = writes(&server).len();
    for event in [Event::Sync, Event::Refresh { hard: false }, Event::Terminate, Event::SyncAll, Event::RefreshAll] {
        argo(&mut app, event);
        assert!(app.tabs[0].argo.as_ref().unwrap().ask.is_none());
    }
    assert_eq!(writes(&server).len(), before);
}

/// The bounds of a text on screen.
fn bounds_of(app: &App, text: &str) -> iced::Rectangle {
    let mut ui = simulator(app);
    let found = ui.find(text).unwrap_or_else(|_| panic!("the view should show {text:?}"));
    found.bounds()
}

/// The dialog is centred: it must keep one size whatever is typed, or it
/// would move as the line under the field came and went.
#[test]
fn the_dialog_keeps_its_place_while_the_name_is_typed() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    cluster(&mut app, ClusterMsg::Protect(FAKE.into(), true));
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    browse(&runtime, &mut app, id, Action::Context(1));
    browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Delete)));
    let places = |app: &App| (bounds_of(app, "Delete Deployment web?"), bounds_of(app, "Cancel"));
    let empty = places(&app);
    for typed in ["fa", "nope", FAKE, "fakes"] {
        let _ = app.update(Message::TypeName(id, typed.into()));
        assert_eq!(places(&app), empty, "typing {typed:?} moved the dialog");
    }
    shows(&app, &[PROTECTED_WRONG]);
}

/// Draws the protected and the read-only cluster in both themes into
/// `target/snapshots/` for a human to look at, as the other screens are.
#[test]
fn protected_and_read_only_clusters_render_in_both_themes() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster().writable()));
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let mut app = App::with_catalog(Catalog::from_paths(&[server.kubeconfig(), fixture("first.yaml")]));
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        // A protected cluster that is not open, beside the one that is.
        cluster(&mut app, ClusterMsg::Protect("alpha".into(), true));
        let id = open(&mut app, FAKE);
        let session = runtime.block_on(ClusterSession::connect(&app.catalog.clone(), FAKE, ConnectOptions::default()));
        let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone().unwrap())));
        let listed = runtime.block_on(session.clone().unwrap().namespaces());
        let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
        let api = runtime.block_on(session.unwrap().discover());
        let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
        open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
        let shot = |app: &App, name: &str| picture(app, &format!("protect-{theme}-{name}"));

        cluster(&mut app, ClusterMsg::Protect(FAKE.into(), true));
        select_row(&runtime, &mut app, id, 1);
        shot(&app, "protected");
        let _ = app.update(Message::RailMenu(Some(FAKE.into())));
        shot(&app, "tile-menu");
        let _ = app.update(Message::RailMenu(None));
        browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Delete)));
        shot(&app, "dialog-empty");
        let _ = app.update(Message::TypeName(id, "fakes".into()));
        shot(&app, "dialog-wrong-name");
        let _ = app.update(Message::TypeName(id, FAKE.into()));
        shot(&app, "dialog-right-name");
        browse(&runtime, &mut app, id, Action::Ask(AskEvent::Cancel));

        // Both: the lock on the red tile, both badges.
        cluster(&mut app, ClusterMsg::Lock(FAKE.into(), true));
        shot(&app, "protected-and-read-only");
        // Taking the protection away asks for the name.
        cluster(&mut app, ClusterMsg::Protect(FAKE.into(), false));
        shot(&app, "stop-protecting");
        cluster(&mut app, ClusterMsg::Typed(FAKE.into()));
        cluster(&mut app, ClusterMsg::Unguard);
        // Read-only alone: the lock on a neutral tile, the Shell button
        // of the side panel and the commands of the row menu disabled.
        shot(&app, "read-only");
        browse(&runtime, &mut app, id, Action::Context(1));
        shot(&app, "read-only-row-menu");
        let _ = app.update(Message::ShowDetailTab(id, DetailTab::Yaml));
        browse(&runtime, &mut app, id, Action::CloseContext);
        shot(&app, "read-only-yaml");
        // Allowing changes again is a plain question.
        cluster(&mut app, ClusterMsg::Lock(FAKE.into(), false));
        shot(&app, "allow-changes");
        cluster(&mut app, ClusterMsg::Unguard);
        // The plain tier on a protected cluster: a restart.
        cluster(&mut app, ClusterMsg::Protect(FAKE.into(), true));
        let _ = app.update(Message::ShowDetailTab(id, DetailTab::Summary));
        browse(&runtime, &mut app, id, Action::Run(Command::Do(Operation::Restart)));
        shot(&app, "restart-plain-question");
        browse(&runtime, &mut app, id, Action::Ask(AskEvent::Cancel));
    }
}
