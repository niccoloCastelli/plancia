//! The values of a Secret in the side panel: hidden until asked for,
//! copied decoded, and edited as text.

use super::*;
use crate::browser::secret::{Draft, Event, State, key_id};
use crate::browser::{Ask, AskEvent};
use crate::clusters::ClusterMsg;
use crate::secret_view::{ADD_KEY, CONFLICT, EDIT_VALUES, HIDE_ALL, LOAD_LATEST, SHOW_ALL};
use crate::shell::Msg;
use iced::widget::text_editor::{Action as Text, Edit as Change};
use plancia_ui::confirm::PROTECTED_ASK;

const FAKE: &str = fake_apiserver::CONTEXT;

/// A Secret with a token, a note that ends in a newline ("line\n") and
/// two bytes that are no text.
fn cluster() -> Behaviour {
    small_cluster().writable().with_object(
        "secrets",
        json!({"metadata": {"name": "api", "namespace": "shop"}, "type": "Opaque",
            "data": {"token": "dC0x", "note": "bGluZQo=", "cert": "/+8="}}),
    )
}

/// Send a message and do what the app's runtime would with its task.
fn send(runtime: &Runtime, app: &mut App, message: Message) {
    let task = app.update(message);
    run_task(runtime, app, task);
}

fn secret(runtime: &Runtime, app: &mut App, id: TabId, event: Event) {
    send(runtime, app, Message::Browse(id, Action::Secret(event)));
}

fn panel(app: &App, id: TabId) -> &crate::browser::Detail {
    app.tab(id).unwrap().browser.detail.as_ref().expect("the side panel")
}

fn edit(app: &App, id: TabId) -> &crate::browser::secret::SecretEdit {
    panel(app, id).secret.as_ref().expect("an edit")
}

fn row(app: &App, id: TabId, key: &str) -> u64 {
    edit(app, id).rows.iter().find(|row| row.key == key).unwrap_or_else(|| panic!("no key {key}")).id
}

fn type_text(runtime: &Runtime, app: &mut App, id: TabId, row: u64, text: &str) {
    secret(runtime, app, id, Event::Value(row, Text::SelectAll));
    secret(runtime, app, id, Event::Value(row, Text::Edit(Change::Paste(Arc::new(text.to_string())))));
}

/// Open the Secret `api` in the side panel.
fn opened(runtime: &Runtime, server: &FakeApiServer) -> (App, TabId) {
    let (mut app, id) = connected(runtime, server);
    open_kind(runtime, &mut app, id, Section::Config, "secrets");
    let _ = app.update(Message::SetFilter(id, "api".into()));
    select_row(runtime, &mut app, id, 0);
    assert_eq!(panel(&app, id).key.name, "api");
    (app, id)
}

fn held(server: &FakeApiServer) -> serde_json::Value {
    server.object("secrets", Some("shop"), "api").unwrap()["data"].clone()
}

fn writes(server: &FakeApiServer) -> Vec<String> {
    server.requests().into_iter().filter(|request| !request.starts_with("GET ")).collect()
}

#[test]
fn values_are_hidden_until_asked_for_one_by_one_or_all() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = opened(&runtime, &server);
    let shown = |app: &App| -> Vec<bool> { (0..3).map(|at| panel(app, id).shows(at)).collect() };
    let keys: Vec<&str> = panel(&app, id).data.iter().map(|entry| entry.key.as_str()).collect();
    assert_eq!(keys, ["token", "note", "cert"]);

    // The keys show; the values do not. What is not text says its size.
    shows(&app, &["Data", "token", "note", "cert", "Binary, 2 bytes", SHOW_ALL, EDIT_VALUES]);
    hides(&app, &[HIDE_ALL]);
    assert_eq!(shown(&app), [false, false, false]);
    // One value, by its eye.
    secret(&runtime, &mut app, id, Event::Show(0, true));
    assert_eq!(shown(&app), [true, false, false]);
    shows(&app, &[SHOW_ALL]);
    // All of them, then one hidden again: the others stay.
    let _ = app.update(Message::Browse(id, Action::Reveal(true)));
    assert_eq!(shown(&app), [true, true, true]);
    shows(&app, &[HIDE_ALL]);
    secret(&runtime, &mut app, id, Event::Show(1, false));
    assert_eq!(shown(&app), [true, false, true]);
    let _ = app.update(Message::Browse(id, Action::Reveal(false)));
    assert_eq!(shown(&app), [false, false, false]);
    // What shows is hidden again when the window goes to the tray.
    let _ = app.update(Message::Browse(id, Action::Reveal(true)));
    app.tabs[0].browser.hide_secret_values();
    assert_eq!(shown(&app), [false, false, false]);

    // A copy takes the decoded value whole, hidden or not: the last
    // newline is part of it. Bytes that are no text are not copied.
    let section = app.tab(id).unwrap().section;
    let copy = |app: &mut App, at: usize| app.tabs[0].browser.act(section, Action::CopyData(at), Vec::new(), 0);
    assert_eq!(copy(&mut app, 0), Effect::Copy("t-1".into()));
    // What the copy says names the key, never the value.
    let said: Vec<String> = app.tabs[0].browser.toasts.shown().iter().map(|toast| toast.text.clone()).collect();
    assert_eq!(said.last().map(String::as_str), Some("Copied token"));
    assert!(!said.iter().any(|said| said.contains("t-1")));
    assert_eq!(copy(&mut app, 1), Effect::Copy("line\n".into()));
    assert_eq!(copy(&mut app, 2), Effect::None);
    // What was shown hides again when the panel closes, and when
    // another object is selected.
    secret(&runtime, &mut app, id, Event::Show(0, true));
    let _ = app.update(Message::CloseDetail(id));
    assert!(app.tab(id).unwrap().browser.detail.is_none());
    select_row(&runtime, &mut app, id, 0);
    assert_eq!(shown(&app), [false, false, false]);
    let _ = app.update(Message::Browse(id, Action::Reveal(true)));
    let _ = app.update(Message::SetFilter(id, String::new()));
    let other = (0..list(&app, id).len()).find(|at| list(&app, id).row(*at).unwrap().key.name != "api").unwrap();
    select_row(&runtime, &mut app, id, other);
    assert_ne!(panel(&app, id).key.name, "api");
    assert!(!panel(&app, id).revealed && panel(&app, id).shown.is_empty());
    let _ = app.update(Message::SetFilter(id, "api".into()));
    select_row(&runtime, &mut app, id, 0);
    assert_eq!((panel(&app, id).key.name.as_str(), shown(&app)), ("api", vec![false, false, false]));
    // The YAML tab never has the values.
    let yaml = panel(&app, id).yaml.source();
    assert!(!yaml.contains("dC0x") && yaml.contains(plancia_core::yaml::HIDDEN), "{yaml}");
}

#[test]
fn values_are_edited_as_text_and_saved_in_base64() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = opened(&runtime, &server);
    secret(&runtime, &mut app, id, Event::Show(0, true));

    // The edit starts from the Secret read whole.
    drive(&mut app, |ui| ui.click(EDIT_VALUES).map(drop));
    assert_eq!(edit(&app, id).state, State::Loading);
    let _ = app.update(Message::Browse(id, Action::Secret(Event::Cancel)));
    secret(&runtime, &mut app, id, Event::Begin);
    assert_eq!(edit(&app, id).state, State::Editing);
    shows(&app, &[ADD_KEY, "Cancel", "Save", "Binary, 2 bytes: not text, kept as it is."]);
    hides(&app, &[EDIT_VALUES, SHOW_ALL]);
    let rows = &edit(&app, id).rows;
    assert_eq!(rows.iter().map(|row| row.shown).collect::<Vec<_>>(), [true, false, false], "what showed still shows");
    assert!(matches!(rows[2].value, Draft::Binary(_)));

    // Saved as it is: nothing is sent.
    secret(&runtime, &mut app, id, Event::Save);
    assert!(panel(&app, id).secret.is_none() && writes(&server).is_empty());
    shows_notice(&app, "Nothing changed in api");

    // A value of several lines, a renamed key (its bytes untouched), a
    // removed key and a new one.
    secret(&runtime, &mut app, id, Event::Begin);
    let (token, note, cert) = (row(&app, id, "token"), row(&app, id, "note"), row(&app, id, "cert"));
    type_text(&runtime, &mut app, id, token, "first\nsecond");
    secret(&runtime, &mut app, id, Event::Key(cert, "ca.crt".into()));
    // The bin marks the key: it stays, struck out, with a way back,
    // until the edit is saved.
    secret(&runtime, &mut app, id, Event::Remove(token));
    secret(&runtime, &mut app, id, Event::Remove(note));
    assert_eq!(edit(&app, id).rows.len(), 3);
    shows(&app, &[crate::secret_view::REMOVED, crate::secret_view::UNDO]);
    secret(&runtime, &mut app, id, Event::Restore(token));
    let marked: Vec<bool> = edit(&app, id).rows.iter().map(|row| row.removed).collect();
    assert_eq!(marked, [false, true, false]);
    secret(&runtime, &mut app, id, Event::Add);
    let added = edit(&app, id).rows.last().unwrap().id;
    assert!(has(&app, key_id(added)), "the new key has a field");
    // A row that was just added says nothing yet. With a value and no
    // key it says so as it is typed, Save is off, and nothing is sent.
    hides(&app, &["A key needs a name."]);
    type_text(&runtime, &mut app, id, added, "admin");
    shows(&app, &["A key needs a name."]);
    assert!(!edit(&app, id).can_save());
    drive(&mut app, |ui| ui.click("Save").map(drop));
    secret(&runtime, &mut app, id, Event::Save);
    assert!(writes(&server).is_empty());
    secret(&runtime, &mut app, id, Event::Key(added, "user".into()));
    hides(&app, &["A key needs a name."]);
    assert!(edit(&app, id).can_save());
    secret(&runtime, &mut app, id, Event::Save);
    assert_eq!(held(&server), json!({"token": "Zmlyc3QKc2Vjb25k", "ca.crt": "/+8=", "user": "YWRtaW4="}));
    assert_eq!(writes(&server).len(), 1, "one patch: {:?}", writes(&server));
    assert!(panel(&app, id).secret.is_none());
    shows_notice(&app, "Saved the values of api");
    // The panel has the new keys.
    let keys: Vec<&str> = panel(&app, id).data.iter().map(|entry| entry.key.as_str()).collect();
    assert_eq!(keys, ["token", "ca.crt", "user"]);
    assert_eq!(panel(&app, id).data[0].value.text(), "first\nsecond");
}

#[test]
fn a_secret_that_changed_meanwhile_is_not_overwritten() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = opened(&runtime, &server);
    secret(&runtime, &mut app, id, Event::Begin);
    let token = row(&app, id, "token");
    type_text(&runtime, &mut app, id, token, "mine");
    // Someone else changes it in the cluster.
    server.apply(
        "secrets",
        json!({"metadata": {"name": "api", "namespace": "shop"}, "type": "Opaque",
            "data": {"token": "dGhlaXJz", "note": "bGluZQo=", "cert": "/+8="}}),
    );
    secret(&runtime, &mut app, id, Event::Save);
    assert_eq!(edit(&app, id).state, State::Conflict);
    assert_eq!(held(&server)["token"], "dGhlaXJz", "theirs is still there");
    shows(&app, &[LOAD_LATEST]);
    let (lines, _) = plancia_ui::toast::lines(CONFLICT, 10_000.0);
    assert_eq!(lines.len(), 1);
    // Nothing is saved while it stands; the latest is loaded and edited.
    secret(&runtime, &mut app, id, Event::Save);
    assert_eq!(held(&server)["token"], "dGhlaXJz");
    secret(&runtime, &mut app, id, Event::Reload);
    assert_eq!(edit(&app, id).state, State::Editing);
    let token = row(&app, id, "token");
    let Draft::Text { content, .. } = &edit(&app, id).rows.iter().find(|row| row.id == token).unwrap().value else {
        panic!("text")
    };
    assert_eq!(content.text(), "theirs");
    type_text(&runtime, &mut app, id, token, "mine");
    secret(&runtime, &mut app, id, Event::Save);
    assert_eq!(held(&server), json!({"token": "bWluZQ==", "note": "bGluZQo=", "cert": "/+8="}));
}

#[test]
fn a_protected_cluster_asks_for_its_name_and_a_read_only_one_is_not_edited() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = opened(&runtime, &server);
    let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Protect(FAKE.into(), true))));
    secret(&runtime, &mut app, id, Event::Begin);
    let token = row(&app, id, "token");
    type_text(&runtime, &mut app, id, token, "new");
    let note = row(&app, id, "note");
    secret(&runtime, &mut app, id, Event::Remove(note));
    secret(&runtime, &mut app, id, Event::Save);
    assert!(matches!(app.tab(id).unwrap().browser.ask, Some(Ask::SaveSecret { .. })));
    assert_eq!(app.tab(id).unwrap().name_wanted(), Some(FAKE));
    shows(&app, &["Save the values of Secret api?", "1 value is set and 1 key is removed.", PROTECTED_ASK]);
    // Not without the name.
    send(&runtime, &mut app, Message::Browse(id, Action::Ask(AskEvent::Confirm)));
    assert!(app.tab(id).unwrap().browser.ask.is_some() && writes(&server).is_empty());
    // Cancelled, the edit is as it was and can be saved again.
    send(&runtime, &mut app, Message::Browse(id, Action::Ask(AskEvent::Cancel)));
    assert_eq!(edit(&app, id).state, State::Editing);
    secret(&runtime, &mut app, id, Event::Save);
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    send(&runtime, &mut app, Message::Browse(id, Action::Ask(AskEvent::Confirm)));
    assert_eq!(held(&server), json!({"token": "bmV3", "cert": "/+8="}));
    assert!(panel(&app, id).secret.is_none());

    // Read-only: the values can be read and copied, not edited.
    let before = writes(&server).len();
    let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Lock(FAKE.into(), true))));
    shows(&app, &[EDIT_VALUES, SHOW_ALL]);
    drive(&mut app, |ui| ui.click(EDIT_VALUES).map(drop));
    assert!(panel(&app, id).secret.is_none(), "the button is off");
    secret(&runtime, &mut app, id, Event::Begin);
    assert!(panel(&app, id).secret.is_none());
    let said = app.tab(id).unwrap().browser.toasts.shown().last().unwrap().text.clone();
    assert!(said.contains("read-only in Plancia"), "{said}");
    assert_eq!(writes(&server).len(), before);
}

#[test]
fn the_values_of_a_secret_render_in_both_themes() {
    let runtime = Runtime::new().unwrap();
    // Made-up values: the pictures are kept.
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = opened(&runtime, &server);
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        secret(&runtime, &mut app, id, Event::Show(0, true));
        secret(&runtime, &mut app, id, Event::Show(1, true));
        picture(&app, &format!("secret-{theme}-values"));
        secret(&runtime, &mut app, id, Event::Begin);
        let note = row(&app, id, "note");
        secret(&runtime, &mut app, id, Event::Remove(note));
        // A new key that is the name of another: said under its field,
        // and Save is off. Then a row that was just added, still blank.
        secret(&runtime, &mut app, id, Event::Add);
        let twin = edit(&app, id).rows.last().unwrap().id;
        secret(&runtime, &mut app, id, Event::Key(twin, "token".into()));
        type_text(&runtime, &mut app, id, twin, "made-up");
        secret(&runtime, &mut app, id, Event::Add);
        picture(&app, &format!("secret-{theme}-edit"));
        send(&runtime, &mut app, Message::CloseDetail(id));
        picture(&app, &format!("secret-{theme}-discard-question"));
    }
}

/// Unsaved changes are asked about before the panel leaves the Secret:
/// by another row, by its close button, by another view. Without
/// changes nothing is asked.
#[test]
fn unsaved_changes_are_asked_about_before_the_panel_leaves_the_secret() {
    use crate::secret_view::{DISCARD, DISCARD_SENTENCE, ENDS_WITH_BREAK};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(cluster()));
    let (mut app, id) = opened(&runtime, &server);
    let asking = |app: &App| matches!(app.tab(id).unwrap().browser.ask, Some(Ask::DiscardSecret { .. }));
    let editing =
        |app: &App| app.tab(id).unwrap().browser.detail.as_ref().is_some_and(|detail| detail.secret.is_some());
    const QUESTION: &str = "Discard the changes to Secret api?";

    // A value that ends with a line break says so where it shows: in
    // reading once it is shown, in editing under its field.
    hides(&app, &[ENDS_WITH_BREAK]);
    secret(&runtime, &mut app, id, Event::Show(1, true));
    shows(&app, &[ENDS_WITH_BREAK]);
    secret(&runtime, &mut app, id, Event::Show(1, false));

    // Nothing changed: the panel closes and the edit with it.
    secret(&runtime, &mut app, id, Event::Begin);
    shows(&app, &[ENDS_WITH_BREAK]);
    send(&runtime, &mut app, Message::CloseDetail(id));
    assert!(!asking(&app) && app.tab(id).unwrap().browser.detail.is_none());

    // Changed: closing asks, with focus on Cancel; Cancel keeps both.
    select_row(&runtime, &mut app, id, 0);
    secret(&runtime, &mut app, id, Event::Begin);
    let token = row(&app, id, "token");
    type_text(&runtime, &mut app, id, token, "mine");
    send(&runtime, &mut app, Message::CloseDetail(id));
    assert!(asking(&app) && editing(&app));
    shows(&app, &[QUESTION, DISCARD_SENTENCE, "Cancel", DISCARD]);
    let enter = iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter);
    let _ = app.update(Message::Shell(Msg::Key(enter, Default::default(), false)));
    assert!(!asking(&app) && editing(&app), "Enter is Cancel");
    assert_eq!(panel(&app, id).key.name, "api");

    // Another view asks too; Discard drops the changes and goes there.
    let pods = app.tab(id).unwrap().browser.catalog().unwrap().lookup("pods").unwrap().clone();
    send(&runtime, &mut app, Message::OpenKind(id, Section::Workloads, pods));
    assert!(asking(&app) && list(&app, id).kind.kind == "Secret", "not gone yet");
    send(&runtime, &mut app, Message::Browse(id, Action::Ask(AskEvent::Confirm)));
    assert!(!asking(&app) && !editing(&app));
    assert_eq!(list(&app, id).kind.kind, "Pod");
    assert_eq!(held(&server)["token"], "dC0x", "nothing was saved");
    assert!(writes(&server).is_empty());

    // Another row asks, and Discard shows that row.
    open_kind(&runtime, &mut app, id, Section::Config, "secrets");
    let _ = app.update(Message::SetFilter(id, String::new()));
    let api = (0..list(&app, id).len()).find(|at| list(&app, id).row(*at).unwrap().key.name == "api").unwrap();
    let other = (0..list(&app, id).len()).find(|at| *at != api).unwrap();
    select_row(&runtime, &mut app, id, api);
    secret(&runtime, &mut app, id, Event::Begin);
    let note = row(&app, id, "note");
    secret(&runtime, &mut app, id, Event::Remove(note));
    send(&runtime, &mut app, Message::SelectRow(id, other));
    assert!(asking(&app) && panel(&app, id).key.name == "api");
    send(&runtime, &mut app, Message::Browse(id, Action::Ask(AskEvent::Confirm)));
    read_detail(&runtime, &mut app, id);
    assert_ne!(panel(&app, id).key.name, "api");
    assert!(!editing(&app) && writes(&server).is_empty());
}
