//! Create resource: the dialog, its templates, a dropped file with
//! several documents, and the protected and read-only clusters.

use super::*;
use crate::clusters::ClusterMsg;
use crate::create::{Event, Note, Source, State};
use crate::create_view::{MENU_ROW, MY_TEMPLATES, OPEN_FILE, SAVE_AS_TEMPLATE, TITLE};
use crate::shell::Msg;
use iced::keyboard::{Key, Modifiers};
use plancia_ui::confirm::PROTECTED_ASK;

const FAKE: &str = fake_apiserver::CONTEXT;

/// Send a message and do what the app's runtime would with its task.
fn send(runtime: &Runtime, app: &mut App, message: Message) {
    let task = app.update(message);
    run_task(runtime, app, task);
}

fn create(runtime: &Runtime, app: &mut App, id: TabId, event: Event) {
    send(runtime, app, Message::Create(id, event));
}

fn dialog(app: &App, id: TabId) -> &crate::create::Create {
    app.tab(id).unwrap().create.as_ref().expect("the dialog")
}

/// The writes the fake server was asked for.
fn writes(server: &FakeApiServer) -> Vec<String> {
    server.requests().into_iter().filter(|request| !request.starts_with("GET ")).collect()
}

fn stored(server: &FakeApiServer) -> usize {
    writes(server).iter().filter(|request| !request.contains("dryRun")).count()
}

fn template(app: &App, id: TabId, name: &str) -> usize {
    dialog(app, id).templates.iter().position(|template| template.name == name).expect("the template")
}

fn press_key(app: &mut App, key: Key, modifiers: Modifiers) {
    let _ = app.update(Message::Shell(Msg::Key(key, modifiers, false)));
}

#[test]
fn a_resource_is_made_from_a_template_checked_applied_and_opened() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    choose(&mut app, id, &["shop"]);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");

    // The Cluster menu has the row, with its shortcut.
    let _ = app.update(Message::Menu(Some(2)));
    shows(&app, &[MENU_ROW, "Ctrl+N"]);
    let _ = app.update(Message::Menu(None));
    hides(&app, &[MY_TEMPLATES]);
    // So has the command palette.
    assert!(app.palette_entries().iter().any(|entry| entry.label == MENU_ROW));

    // Ctrl+N opens it on the first template, in the namespace of the view.
    press_key(&mut app, Key::Character("n".into()), Modifiers::CTRL);
    shows(&app, &[TITLE, "Templates", "Deployment", "CronJob", "HorizontalPodAutoscaler", MY_TEMPLATES]);
    shows(&app, &[OPEN_FILE, SAVE_AS_TEMPLATE, "Close", "Validate", "Apply"]);
    shows(&app, &["Into fake. Objects without a namespace go to shop."]);
    assert!(dialog(&app, id).editor.text().contains("kind: Deployment\nmetadata:\n  name: my-app\n  namespace: shop"));
    // A press on a template puts its text in the editor.
    drive(&mut app, |ui| ui.click("ConfigMap").map(drop));
    assert_eq!(dialog(&app, id).source, Some(Source::Template(template(&app, id, "ConfigMap"))));
    assert!(dialog(&app, id).editor.text().starts_with("apiVersion: v1\nkind: ConfigMap"));

    // Validate is the server's dry run: nothing is stored.
    create(&runtime, &mut app, id, Event::Validate);
    shows(&app, &["The server accepts 1 object: 1 would be created. Nothing was changed yet."]);
    shows(&app, &["ConfigMap shop/my-config", "Would be created"]);
    hides(&app, &["Open"]);
    assert!(server.object("configmaps", Some("shop"), "my-config").is_none());
    assert_eq!(stored(&server), 0, "{:?}", writes(&server));

    // Apply creates it, says so, and leads to it in its list.
    create(&runtime, &mut app, id, Event::Apply);
    assert_eq!(server.object("configmaps", Some("shop"), "my-config").unwrap()["data"]["key"], "value");
    shows(&app, &["Applied 1 object.", "ConfigMap shop/my-config", "Created", "Open"]);
    drive(&mut app, |ui| ui.click("Open").map(drop));
    let tab = app.tab(id).unwrap();
    assert!(tab.create.is_none(), "the dialog made way");
    assert_eq!((tab.section, tab.browser.filter.as_str()), (Section::Config, "my-config"));
    assert_eq!(list(&app, id).kind.kind, "ConfigMap");
    hides(&app, &[MY_TEMPLATES]);

    // Applied again as it is: nothing changes, and it says so.
    let _ = app.update(Message::OpenCreate);
    let config = template(&app, id, "ConfigMap");
    create(&runtime, &mut app, id, Event::Choose(config));
    // It exists now: Validate says so, and Apply asks before it
    // touches what is there.
    create(&runtime, &mut app, id, Event::Validate);
    shows(&app, &["The server accepts 1 object: 1 would be updated. Nothing was changed yet.", "Would be updated"]);
    let before = stored(&server);
    create(&runtime, &mut app, id, Event::Apply);
    shows(&app, &["Update 1 existing object?", "It is changed to what the text says.", "Cancel", "Apply"]);
    assert_eq!(app.tab(id).unwrap().name_wanted(), None, "a plain question");
    assert_eq!(stored(&server), before);
    create(&runtime, &mut app, id, Event::Confirm);
    shows(&app, &["Applied 1 object.", "Unchanged"]);
}

#[test]
fn a_dropped_file_with_several_documents_is_applied_one_by_one() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable()));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("all.yaml");
    let text = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: flags\n  namespace: shop\ndata:\n  beta: \"on\"\n---\napiVersion: example.test/v1\nkind: Widget\nmetadata:\n  name: gear\n  namespace: shop\nspec:\n  size: 5\n---\napiVersion: nowhere.test/v1\nkind: Thing\nmetadata:\n  name: lost\n";
    std::fs::write(&file, text).unwrap();
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");

    // What is not YAML or JSON is not taken, and says so.
    send(&runtime, &mut app, Message::FileDropped(dir.path().join("notes.txt")));
    assert!(app.tab(id).unwrap().create.is_none());
    shows_notice(&app, "Only .yaml, .yml and .json files can be dropped here");

    // The file opens the dialog with its text.
    send(&runtime, &mut app, Message::FileDropped(file.clone()));
    let open = dialog(&app, id);
    assert_eq!((open.editor.text(), open.source.clone(), open.state), (text, Some(Source::File(file)), State::Editing));
    assert_eq!(open.count(), 3);
    shows(
        &app,
        &[
            "The file holds 3 documents.",
            "Into fake. Objects without a namespace go to default. The text is from all.yaml.",
        ],
    );

    // Each document has its own line of results: two are made, a custom
    // kind among them, and the one the cluster has no kind for says so.
    create(&runtime, &mut app, id, Event::Validate);
    shows(&app, &["The server refuses 1 of 3; 2 would be created. Nothing was changed."]);
    assert_eq!(stored(&server), 0);
    create(&runtime, &mut app, id, Event::Apply);
    shows(&app, &["Applied 2 objects; 1 could not be.", "ConfigMap shop/flags", "Widget shop/gear", "Thing lost"]);
    // Each line has the status mark with its word.
    shows(&app, &["Created", crate::create_view::FAILED]);
    let lines = &dialog(&app, id).results;
    assert!(lines[0].outcome.is_ok() && lines[1].outcome.is_ok());
    assert!(lines[2].outcome.as_ref().unwrap_err().contains("serves no kind Thing in nowhere.test/v1"));
    assert_eq!(server.object("configmaps", Some("shop"), "flags").unwrap()["data"]["beta"], "on");
    assert_eq!(server.object("widgets", Some("shop"), "gear").unwrap()["spec"]["size"], 5);
    // The refusal is marked on the first line of its document.
    assert!(dialog(&app, id).editor.problems().iter().any(|problem| problem.line == 16));

    // A file that is missing leaves the text and says why.
    send(&runtime, &mut app, Message::FileDropped(dir.path().join("gone.yaml")));
    assert!(
        matches!(&dialog(&app, id).note, Some(Note::Failed(said)) if said.starts_with("The file gone.yaml cannot be read"))
    );
    assert_eq!(dialog(&app, id).editor.text(), text);

    // With no cluster on screen there is nowhere to create.
    let _ = app.update(Message::ShowCatalog);
    send(&runtime, &mut app, Message::FileDropped(dir.path().join("all.yaml")));
    shows_notice(&app, "Open a cluster to create resources in it");
}

#[test]
fn escape_keeps_a_text_that_was_typed_and_close_does_not() {
    use iced::keyboard::key::Named;
    use iced::widget::text_editor::{Action as Text, Edit as Change};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let open = |app: &App| app.tab(id).unwrap().create.is_some();

    // Untouched, Escape closes it.
    let _ = app.update(Message::OpenCreate);
    press_key(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    assert!(!open(&app));

    // With something typed, a press beside the dialog does nothing, and
    // Escape, Close and the x ask before the text is dropped. The
    // question starts on Cancel: Enter keeps the text.
    use crate::create_view::{DISCARD, DISCARD_SENTENCE, DISCARD_TITLE};
    let _ = app.update(Message::OpenCreate);
    let typed = plancia_ui::editor::Event::Action(Text::Edit(Change::Paste(Arc::new("# mine\n".into()))));
    create(&runtime, &mut app, id, Event::Editor(typed));
    create(&runtime, &mut app, id, Event::Backdrop);
    hides(&app, &[DISCARD_TITLE]);
    press_key(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    shows(&app, &[DISCARD_TITLE, DISCARD_SENTENCE, "Cancel", DISCARD]);
    press_key(&mut app, Key::Named(Named::Enter), Modifiers::empty());
    assert!(open(&app) && !dialog(&app, id).discarding, "Enter is Cancel");
    drive(&mut app, |ui| ui.click("Close").map(drop));
    assert!(open(&app) && dialog(&app, id).discarding);
    press_key(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    assert!(open(&app) && !dialog(&app, id).discarding, "Escape is Cancel too");
    drive(&mut app, |ui| ui.click(selector::id(chrome::DIALOG_CLOSE_ID)).map(drop));
    assert!(dialog(&app, id).discarding, "the x asks as Close does");
    drive(&mut app, |ui| ui.click(DISCARD).map(drop));
    assert!(!open(&app));

    // Enter outside the editor validates, it never closes or applies.
    let _ = app.update(Message::OpenCreate);
    press_key(&mut app, Key::Named(Named::Enter), Modifiers::empty());
    assert!(open(&app) && dialog(&app, id).state == State::Checking, "Enter starts on Validate");
    assert_eq!(stored(&server), 0);
    // The shortcuts of the app wait while the dialog is open.
    press_key(&mut app, Key::Character("k".into()), Modifiers::CTRL);
    assert!(app.palette.is_none());

    // Text that is no object cannot be sent, and the editor says where.
    let _ = app.update(Message::OpenCreate);
    let open_dialog = app.tabs.iter_mut().find(|tab| tab.id == id).unwrap().create.as_mut().unwrap();
    open_dialog.state = State::Editing;
    create(&runtime, &mut app, id, Event::Editor(plancia_ui::editor::Event::Action(Text::SelectAll)));
    let wrong = plancia_ui::editor::Event::Action(Text::Edit(Change::Paste(Arc::new("kind: Deployment\n".into()))));
    create(&runtime, &mut app, id, Event::Editor(wrong));
    assert!(dialog(&app, id).editor.has_errors() && !dialog(&app, id).can_send());
    create(&runtime, &mut app, id, Event::Apply);
    assert_eq!(stored(&server), 0);
    drive(&mut app, |ui| ui.click("Close").map(drop));
    drive(&mut app, |ui| ui.click(DISCARD).map(drop));
    assert!(!open(&app));
}

#[test]
fn a_protected_cluster_asks_for_its_name_and_a_read_only_one_only_validates() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    choose(&mut app, id, &["shop"]);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Protect(FAKE.into(), true))));

    let _ = app.update(Message::OpenCreate);
    let config = template(&app, id, "ConfigMap");
    create(&runtime, &mut app, id, Event::Choose(config));
    // The server's dry run is not asked about.
    create(&runtime, &mut app, id, Event::Validate);
    assert!(dialog(&app, id).ask.is_none());
    shows(&app, &["The server accepts 1 object: 1 would be created. Nothing was changed yet."]);

    // Apply asks, and goes nowhere until the name is typed.
    create(&runtime, &mut app, id, Event::Apply);
    assert_eq!(app.tab(id).unwrap().name_wanted(), Some(FAKE));
    shows(&app, &["Apply ConfigMap shop/my-config?", PROTECTED_ASK]);
    create(&runtime, &mut app, id, Event::Confirm);
    assert!(dialog(&app, id).ask.is_some());
    assert_eq!(stored(&server), 0, "{:?}", writes(&server));
    // Escape leaves the question, not the dialog.
    press_key(&mut app, Key::Named(iced::keyboard::key::Named::Escape), Modifiers::empty());
    assert!(dialog(&app, id).ask.is_none());
    assert_eq!(app.tab(id).unwrap().name_wanted(), None);
    create(&runtime, &mut app, id, Event::Apply);
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    create(&runtime, &mut app, id, Event::Confirm);
    assert!(dialog(&app, id).ask.is_none());
    assert_eq!(stored(&server), 1, "{:?}", writes(&server));
    assert!(server.object("configmaps", Some("shop"), "my-config").is_some());
    shows(&app, &["Applied 1 object."]);
    create(&runtime, &mut app, id, Event::Close);

    // A dialog that is open when the cluster becomes read-only can
    // still validate; Apply is off, and what is tried all the same is
    // refused before anything is sent.
    let _ = app.update(Message::OpenCreate);
    let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Lock(FAKE.into(), true))));
    let secret = template(&app, id, "Secret");
    create(&runtime, &mut app, id, Event::Choose(secret));
    create(&runtime, &mut app, id, Event::Validate);
    shows(&app, &["The server accepts 1 object: 1 would be created. Nothing was changed yet."]);
    let before = stored(&server);
    create(&runtime, &mut app, id, Event::Apply);
    assert!(matches!(&dialog(&app, id).note, Some(Note::Failed(said)) if said.contains("read-only in Plancia")));
    // A button that was missed: the session refuses the write unsent.
    let session = app.tab(id).unwrap().session.clone().unwrap();
    let catalog = app.tab(id).unwrap().browser.catalog().unwrap().clone();
    let documents = plancia_core::create::documents(dialog(&app, id).editor.text());
    let refused =
        runtime.block_on(session.apply_manifest(&catalog, documents[0].manifest.as_ref().unwrap(), "shop", false));
    assert!(matches!(refused, Err(SessionError::ReadOnly { .. })), "{refused:?}");
    assert_eq!(stored(&server), before);
    assert!(server.object("secrets", Some("shop"), "my-secret").is_none());
    create(&runtime, &mut app, id, Event::Close);

    // Closed, it does not open again on a read-only cluster: the menu
    // row is off, the palette has no such command, the + of the list
    // does nothing, and the key and a dropped file say why.
    let _ = app.update(Message::Menu(Some(2)));
    shows(&app, &[MENU_ROW]);
    drive(&mut app, |ui| ui.click(MENU_ROW).map(drop));
    let _ = app.update(Message::Menu(None));
    assert!(app.tab(id).unwrap().create.is_none(), "the row is disabled");
    assert!(!app.palette_entries().iter().any(|entry| entry.label == MENU_ROW));
    press_key(&mut app, Key::Character("n".into()), Modifiers::CTRL);
    assert!(app.tab(id).unwrap().create.is_none());
    let said = app.tab(id).unwrap().browser.toasts.shown().last().unwrap().text.clone();
    assert_eq!(said, "Create resource: this cluster is read-only in Plancia, so nothing was changed");
    send(&runtime, &mut app, Message::FileDropped("/tmp/any.yaml".into()));
    assert!(app.tab(id).unwrap().create.is_none());
}

#[test]
fn the_create_dialog_renders_in_both_themes() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable()));
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = connected(&runtime, &server);
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        choose(&mut app, id, &["shop"]);
        open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
        let _ = app.update(Message::OpenCreate);
        picture(&app, &format!("create-{theme}-template"));
        let config = template(&app, id, "ConfigMap");
        create(&runtime, &mut app, id, Event::Choose(config));
        create(&runtime, &mut app, id, Event::Validate);
        picture(&app, &format!("create-{theme}-validated"));
        create(&runtime, &mut app, id, Event::Naming(true));
        create(&runtime, &mut app, id, Event::Name("Feature flags".into()));
        picture(&app, &format!("create-{theme}-naming"));
        // A saved template, above the starters, with the icon of its
        // kind; the question before an object that exists is updated;
        // the question before a typed text is dropped.
        create(&runtime, &mut app, id, Event::Naming(false));
        let open = app.tabs.iter_mut().find(|tab| tab.id == id).unwrap().create.as_mut().unwrap();
        for (name, kind) in [("Feature flags", "ConfigMap"), ("Whole shop", "")] {
            open.templates.push(plancia_core::create::Template {
                name: name.into(),
                kind: kind.into(),
                text: String::new(),
                path: Some(PathBuf::from(format!("/nowhere/{name}.yaml"))),
            });
        }
        let settings = template(&app, id, "ConfigMap");
        create(&runtime, &mut app, id, Event::Choose(settings));
        let text = dialog(&app, id).editor.text().replace("my-config", "settings");
        create(
            &runtime,
            &mut app,
            id,
            Event::Editor(plancia_ui::editor::Event::Action(iced::widget::text_editor::Action::SelectAll)),
        );
        create(
            &runtime,
            &mut app,
            id,
            Event::Editor(plancia_ui::editor::Event::Action(iced::widget::text_editor::Action::Edit(
                iced::widget::text_editor::Edit::Paste(Arc::new(text)),
            ))),
        );
        create(&runtime, &mut app, id, Event::Validate);
        picture(&app, &format!("create-{theme}-would-update"));
        create(&runtime, &mut app, id, Event::Apply);
        picture(&app, &format!("create-{theme}-update-question"));
        create(&runtime, &mut app, id, Event::Cancel);
        create(&runtime, &mut app, id, Event::Close);
        picture(&app, &format!("create-{theme}-discard-question"));
        create(&runtime, &mut app, id, Event::Cancel);
        // The same in a small window: the dialog fits in it.
        let settings = iced::Settings {
            fonts: font::files().map(Cow::Borrowed).collect(),
            default_font: font::UI,
            ..iced::Settings::default()
        };
        let mut ui = Simulator::with_size(settings, Size::new(760.0, 480.0), app.view());
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
        let small = dir.join(format!("create-{theme}-small-window"));
        let _ = std::fs::remove_file(small.with_file_name(format!("create-{theme}-small-window-wgpu.png")));
        let snapshot = ui.snapshot(&app.iced_theme()).expect("a picture of the screen");
        assert!(snapshot.matches_image(small).expect("the picture is written"));
    }
}

/// The dialog is never larger than the window: in a small one it takes
/// what the window leaves, the editor gives way, and its buttons stay
/// inside.
#[test]
fn the_dialog_shrinks_with_the_window() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster().writable()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let _ = app.update(Message::OpenCreate);
    create(&runtime, &mut app, id, Event::Validate);
    let settings = || iced::Settings {
        fonts: font::files().map(Cow::Borrowed).collect(),
        default_font: font::UI,
        ..iced::Settings::default()
    };
    for (width, height) in [(1200.0, 800.0), (760.0, 480.0), (560.0, 400.0), (2400.0, 1500.0)] {
        let window = iced::Rectangle::with_size(Size::new(width, height));
        let mut ui = Simulator::with_size(settings(), window.size(), app.view());
        for label in [TITLE, "Close", "Validate", "Apply", OPEN_FILE, "Would be created"] {
            let found = ui.find(label).unwrap_or_else(|_| panic!("{label} at {width}x{height}"));
            let bounds = found.bounds();
            let inside = bounds.x >= 0.0
                && bounds.y >= 0.0
                && bounds.x + bounds.width <= window.width
                && bounds.y + bounds.height <= window.height;
            assert!(inside, "{label} is at {bounds:?} in a window of {width}x{height}");
        }
        // In a large window it keeps to its own size.
        let (title, apply) = (ui.find(TITLE).unwrap().bounds(), ui.find("Apply").unwrap().bounds());
        assert!(apply.x + apply.width - title.x <= 940.0 && apply.y + apply.height - title.y <= 760.0);
    }
    let _ = app.update(Message::Create(id, Event::Close));
}
