//! The rendered diff of an Argo CD Application: the Diff tab of its side
//! panel asks Argo CD's API server, says what it wants when it refuses,
//! and shows the resources that differ with their lines. The answers of
//! that server are handed to the app here; the road to it is tested in
//! `plancia-argocd` (`server.rs`, and `tests/diff_live.rs` against a
//! real Argo CD).

use plancia_argocd::diff::{CONTEXT, compare, managed};
use plancia_argocd::server::{Known, Login, Problem, Secret, Server};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use super::*;
use crate::argo::{DiffAnswer, Event, Grouping, Tab};
use crate::clusters::{ClusterMsg, LoginEdit, LoginKind};
use crate::shell::Msg;

fn argo(app: &App) -> &crate::argo::Argo {
    app.tabs[0].argo.as_ref().expect("the Argo CD section watches")
}

/// What Argo CD holds of the shop: a Deployment that differs, a
/// ConfigMap that is as wanted.
fn answer() -> DiffAnswer {
    let state = |value: serde_json::Value| value.to_string();
    let held = json!({"items": [
        {"group": "apps", "kind": "Deployment", "namespace": "shop", "name": "web",
         "normalizedLiveState": state(json!({"kind": "Deployment", "spec": {"replicas": 2, "paused": false}})),
         "predictedLiveState": state(json!({"kind": "Deployment", "spec": {"replicas": 3, "paused": false}}))},
        {"kind": "ConfigMap", "namespace": "shop", "name": "settings",
         "normalizedLiveState": state(json!({"kind": "ConfigMap", "data": {"mode": "fast"}})),
         "predictedLiveState": state(json!({"kind": "ConfigMap", "data": {"mode": "fast"}}))},
        {"kind": "Service", "namespace": "shop", "name": "web", "normalizedLiveState": "null",
         "predictedLiveState": state(json!({"kind": "Service", "metadata": {"name": "web"},
             "spec": {"ports": [{"port": 80}], "selector": {"app": "web"}}}))},
        {"kind": "ConfigMap", "namespace": "shop", "name": "leftover", "targetState": "null",
         "liveState": state(json!({"kind": "ConfigMap", "metadata": {"name": "leftover", "uid": "u-9"},
             "data": {"note": "a line that is a good deal longer than the side panel is wide, so that it has to be scrolled to sideways"}}))},
    ]});
    let server = Server { namespace: "argocd".into(), service: "argocd-server".into(), port: 443 };
    Ok((compare(&managed(&held), CONTEXT), server, Known::default()))
}

/// Answer the read that is waited for, as the app's task would.
fn answered(app: &mut App, id: TabId, answer: DiffAnswer) {
    let compared = argo(app).compared().expect("a diff was asked for");
    assert!(compared.reading, "a read is on its way");
    let request = compared.request();
    let _ = app.update(Message::Argo(id, Event::Compared(request, answer)));
}

/// Draw the screen in both themes into `target/snapshots/` for looking
/// at, and leave the app in the dark one.
fn both_themes(app: &mut App, name: &str) {
    use crate::app::Appearance;
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    for (appearance, theme) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        let file = format!("argo-diff-{theme}-{name}");
        for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                let _ = std::fs::remove_file(stale.path());
            }
        }
        let mut ui = simulator(app);
        let snapshot = ui.snapshot(&app.iced_theme()).expect("a picture of the screen");
        assert!(snapshot.matches_image(dir.join(&file)).expect("the picture is written"));
    }
}

fn opened(runtime: &Runtime, server: &FakeApiServer) -> (App, TabId) {
    let (mut app, id) = connected(runtime, server);
    let _ = app.update(Message::SelectSection(id, Section::ArgoCd));
    pump(runtime, &mut app, id, "the applications", |app| argo(app).status == WatchStatus::Live);
    let _ = app.update(Message::Argo(id, Event::Group(Grouping::None)));
    let _ = app.update(Message::Argo(id, Event::Select(0)));
    (app, id)
}

fn shop() -> fake_apiserver::Behaviour {
    shop_cluster().writable().with_object("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", None))
}

#[test]
fn the_diff_tab_asks_for_a_login_and_then_shows_what_differs() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop()));
    let (mut app, id) = opened(&runtime, &server);
    assert!(argo(&app).compared().is_none(), "nothing is asked of Argo CD's server before the tab shows");
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Diff)));
    shows(&app, &["Diff", "Asking Argo CD for the diff."]);

    // Without a login Argo CD refuses: the tab says so and leads to
    // the settings of the cluster.
    answered(&mut app, id, Err(Problem::LoginWanted));
    shows(&app, &["Argo CD asks for a login.", "Cluster settings"]);
    both_themes(&mut app, "login");
    let context = fake_apiserver::CONTEXT.to_string();
    let cluster = |message: ClusterMsg| Message::Shell(Msg::Cluster(message));
    let _ = app.update(cluster(ClusterMsg::Edit(context.clone(), true)));
    shows(&app, &["Argo CD", "Login"]);
    let _ = app.update(cluster(ClusterMsg::Argo(LoginEdit::Kind(LoginKind::Bearer))));
    let _ = app.update(cluster(ClusterMsg::Argo(LoginEdit::Token(Secret::new(" abc.def ")))));
    shows(&app, &["Token", crate::clusters::ARGO_LOGIN_HELP]);
    both_themes(&mut app, "settings");
    let saved = app.update(cluster(ClusterMsg::Save));
    let kept = app.logins.argocd_of(&server.kubeconfig(), &context);
    assert_eq!(kept, Login::Bearer { token: Secret::new("abc.def") });
    assert_eq!(app.logins.prometheus_of(&server.kubeconfig(), &context), Login::None);
    // It counts among the logins the keyring keeps, and is told from an
    // older one for the same cluster as any login is.
    assert_eq!(app.logins.len(), 1);
    let older = plancia_core::Logins::default().with(&app.logins);
    assert_eq!(older.argocd_of(&server.kubeconfig(), &context), kept);
    // The diff that was refused is read again with the login: this
    // time by the app's own task, which looks for Argo CD's API server
    // among the Services of the cluster, where the fake one has none.
    let refused = argo(&app).compared().unwrap().request();
    run_task(&runtime, &mut app, saved);
    let compared = argo(&app).compared().unwrap();
    assert_eq!((compared.request(), compared.reading), (refused + 1, false));
    assert_eq!(compared.problem, Some(Problem::NoServer));
    let _ = app.update(Message::Argo(id, Event::Compare));
    answered(&mut app, id, answer());
    shows(
        &app,
        &["3 of 4 resources differ.", "web", "Deployment in shop", "Differs", "  replicas: 2", "  replicas: 3"],
    );
    hides(&app, &["settings", "Argo CD asks for a login."]);
    // What is only in the cluster is said in a sentence, its lines
    // folded away; what is only in the source shows what a sync brings.
    shows(
        &app,
        &["leftover", "Not in the source", "Only in the cluster. A sync with pruning deletes it.", "  selector:"],
    );
    hides(&app, &["  note: a line", "uid: u-9"]);
    let _ = app.update(Message::Argo(id, Event::FoldDiff(2)));
    shows(&app, &["kind: ConfigMap"]);
    hides(&app, &["Only in the cluster. A sync with pruning deletes it.", "uid: u-9"]);
    let _ = app.update(Message::Argo(id, Event::FoldDiff(2)));

    // F8 walks the differences, round and round, and Shift+F8 back.
    let stops = argo(&app).compared().unwrap().stops();
    assert_eq!(stops, [(0, Some(2)), (1, Some(0)), (2, None)]);
    let at = |app: &App| argo(app).compared().unwrap().at;
    let f8 = |app: &mut App, shift: bool| {
        let modifiers = if shift { Modifiers::SHIFT } else { Modifiers::empty() };
        let _ = app.update(Message::Shell(Msg::Key(Key::Named(Named::F8), modifiers, false)));
    };
    f8(&mut app, false);
    assert_eq!(at(&app), Some(0));
    shows(&app, &["Difference 1 of 3"]);
    f8(&mut app, false);
    f8(&mut app, false);
    assert_eq!(at(&app), Some(2));
    f8(&mut app, false);
    assert_eq!(at(&app), Some(0));
    f8(&mut app, true);
    assert_eq!(at(&app), Some(2));
    // Further down the list is further down the tab.
    let compared = argo(&app).compared().unwrap();
    let offsets: Vec<f32> = stops.iter().map(|stop| crate::argo_view::diff_offset(compared, *stop)).collect();
    assert!(offsets[0] < offsets[1] && offsets[1] < offsets[2], "{offsets:?}");
    // The copy button of a resource says that it copied.
    let _ = app.update(Message::Argo(id, Event::CopyDiff(0)));
    shows_notice(&app, "Copied the diff of web");

    both_themes(&mut app, "read");

    // The lines of a resource fold away and come back.
    let _ = app.update(Message::Argo(id, Event::FoldDiff(0)));
    shows(&app, &["web", "Differs"]);
    hides(&app, &["  replicas: 3"]);
    let _ = app.update(Message::Argo(id, Event::FoldDiff(0)));
    shows(&app, &["  replicas: 3"]);

    // Another tab and back: what was read is still there, not asked again.
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Summary)));
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Diff)));
    assert!(!argo(&app).compared().unwrap().reading);
    // The button reads again, and keeps the lines until the answer.
    let _ = app.update(Message::Argo(id, Event::Compare));
    assert!(argo(&app).compared().unwrap().reading);
    shows(&app, &["  replicas: 3"]);
    // An answer to an older read is not taken.
    let stale = argo(&app).compared().unwrap().request() - 1;
    let _ = app.update(Message::Argo(id, Event::Compared(stale, Err(Problem::Denied))));
    assert!(argo(&app).compared().unwrap().reading);
    answered(&mut app, id, Err(Problem::Other("Argo CD did not answer in time".into())));
    shows(&app, &["Argo CD did not answer in time.", "Read again"]);
    hides(&app, &["  replicas: 3"]);
}

#[test]
fn a_diff_on_screen_is_read_again_when_the_application_changes() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop()));
    let (mut app, id) = opened(&runtime, &server);
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Diff)));
    answered(&mut app, id, answer());
    let first = argo(&app).compared().unwrap().request();
    // Argo CD synced it: the Application says so, and the diff that
    // was read is no longer the one there is.
    server.apply("applications", argo_app("shop", "retail", "Synced", "Healthy", None));
    pump(&runtime, &mut app, id, "the diff to be asked for again", |app| {
        argo(app).compared().is_some_and(|compared| compared.reading)
    });
    assert_eq!(argo(&app).compared().unwrap().request(), first + 1);
    shows(&app, &["  replicas: 3"]);
    let nothing = Ok((
        Default::default(),
        Server { namespace: "argocd".into(), service: "s".into(), port: 80 },
        Known::default(),
    ));
    answered(&mut app, id, nothing);
    shows(&app, &["Argo CD compares no resources for this Application."]);
    // Nothing differs while the Application still says it is out of
    // sync: Argo CD's verdict is the older of the two.
    server.apply("applications", argo_app("shop", "retail", "OutOfSync", "Healthy", None));
    pump(&runtime, &mut app, id, "the diff to be asked for once more", |app| {
        argo(app).compared().is_some_and(|compared| compared.reading)
    });
    let same = json!({"items": [{"kind": "ConfigMap", "namespace": "shop", "name": "settings",
        "normalizedLiveState": "{\"a\":1}", "predictedLiveState": "{\"a\":1}"}]});
    let server_at = Server { namespace: "argocd".into(), service: "s".into(), port: 80 };
    answered(&mut app, id, Ok((compare(&managed(&same), CONTEXT), server_at, Known::default())));
    shows(&app, &["Nothing differs. Refresh to have Argo CD compare again."]);
    server.apply("applications", argo_app("shop", "retail", "Synced", "Healthy", None));
    pump(&runtime, &mut app, id, "the diff to be asked for a last time", |app| {
        argo(app).compared().is_some_and(|compared| compared.reading)
    });
    answered(
        &mut app,
        id,
        Ok((
            compare(&managed(&same), CONTEXT),
            Server { namespace: "argocd".into(), service: "s".into(), port: 80 },
            Known::default(),
        )),
    );
    shows(&app, &["No difference: the 1 resource is as Argo CD wants."]);

    // On another tab nothing is read; it is when the tab shows again.
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Resources)));
    server.apply("applications", argo_app("shop", "retail", "OutOfSync", "Degraded", None));
    pump(&runtime, &mut app, id, "the application to change", |app| {
        argo(app).selected().is_some_and(|shop| shop.sync == "OutOfSync")
    });
    assert!(!argo(&app).compared().unwrap().reading);
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Diff)));
    assert!(argo(&app).compared().unwrap().reading);
}

#[test]
fn the_diff_is_read_on_a_read_only_cluster_too() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop()));
    let (mut app, id) = opened(&runtime, &server);
    let source = server.kubeconfig();
    app.settings.set_guard(&source, fake_apiserver::CONTEXT, false, true);
    let _ = app.update(Message::Tick);
    assert!(argo(&app).protect.read_only);
    let _ = app.update(Message::Argo(id, Event::Show(Tab::Diff)));
    answered(&mut app, id, answer());
    shows(&app, &["3 of 4 resources differ.", "  replicas: 3"]);
    let _ = app.update(Message::Argo(id, Event::Compare));
    assert!(argo(&app).compared().unwrap().reading);
    // And where the server is not found, the tab says how it is looked for.
    answered(&mut app, id, Err(Problem::NoServer));
    shows(&app, &["Argo CD's API server was not found.", "Look again"]);
}
