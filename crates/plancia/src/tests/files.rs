//! The files of a container and the shell on a node, driven through the
//! app: where they open from, what the tab shows, and what a protected
//! or a read-only cluster makes of them. The fake API server runs no
//! commands, so what a container answers is handed to the app as the
//! messages the cluster would have caused.

use std::path::PathBuf;

use super::*;
use crate::browser::{Ask, AskEvent, Command};
use crate::clusters::ClusterMsg;
use crate::dock::{Content, DockId};
use crate::files::{Event, Outcome, Standing};
use crate::shell::Msg;
use plancia_core::files::{Detail, Entry, EntryKind, FilesError, Listing, Modified, Moved, Preview};
use plancia_ui::confirm::PROTECTED_ASK;

const FAKE: &str = fake_apiserver::CONTEXT;

fn entry(name: &str, kind: EntryKind, size: Option<u64>) -> Entry {
    let mode = match kind {
        EntryKind::Directory => "drwxr-xr-x",
        EntryKind::Link => "lrwxrwxrwx",
        _ => "-rw-r--r--",
    };
    // 2026-12-01 10:11:12 UTC.
    let modified = Modified::At(1_796_119_872);
    Entry { name: name.into(), kind, size, mode: mode.into(), modified, target: None, leads_to: None, broken: false }
}

fn etc() -> Listing {
    let mut link = entry("mtab", EntryKind::Link, Some(12));
    link.target = Some("/proc/mounts".into());
    link.leads_to = Some(EntryKind::File);
    let mut dir_link = entry("certs", EntryKind::Link, Some(9));
    (dir_link.target, dir_link.leads_to) = (Some("ssl/certs".into()), Some(EntryKind::Directory));
    let mut broken = entry("old.conf", EntryKind::Link, Some(4));
    (broken.target, broken.broken) = (Some("gone".into()), true);
    Listing {
        path: "/etc".into(),
        entries: vec![
            dir_link,
            entry("ssl", EntryKind::Directory, Some(4096)),
            entry("hosts", EntryKind::File, Some(1536)),
            link,
            broken,
            entry("random", EntryKind::Other, None),
        ],
        detail: Detail::Full,
        remark: None,
    }
}

fn files_of(app: &App, dock: DockId) -> &crate::files::Files {
    app.tabs[0].dock.tab(dock).and_then(|tab| tab.files()).expect("a files tab")
}

fn send(app: &mut App, id: TabId, dock: DockId, event: Event) {
    let _ = app.update(Message::Files(id, dock, event));
}

fn run(app: &mut App, id: TabId, command: Command) {
    let _ = app.update(Message::Browse(id, Action::Run(command)));
}

fn answer(app: &mut App, id: TabId, event: AskEvent) {
    let _ = app.update(Message::Browse(id, Action::Ask(event)));
}

fn toasts(app: &App) -> Vec<String> {
    app.shell.toasts.shown().iter().map(|toast| toast.text.clone()).collect()
}

/// The pods of the shop on screen, with the files of `web-new-a` open
/// in the dock and `/etc` listed.
fn browsing(runtime: &Runtime, server: &FakeApiServer) -> (App, TabId, DockId) {
    let (mut app, id) = connected(runtime, server);
    open_kind(runtime, &mut app, id, Section::Workloads, "pods");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-a").unwrap();
    let _ = app.update(Message::Browse(id, Action::Context(position)));
    pump(runtime, &mut app, id, "the row's menu", |app| menu_labels(app, id).contains(&"Files".to_string()));
    run(&mut app, id, Command::Files);
    let dock = app.tabs[0].dock.active.expect("a tab of the dock");
    assert_eq!(files_of(&app, dock).loading.as_deref(), Some("/"));
    send(&mut app, id, dock, Event::Listed(1, Ok(Listing { path: "/".into(), ..etc() })));
    send(&mut app, id, dock, Event::Typed("/etc".into()));
    send(&mut app, id, dock, Event::Go);
    send(&mut app, id, dock, Event::Listed(2, Ok(etc())));
    (app, id, dock)
}

#[test]
fn the_files_of_a_pod_open_in_the_dock_and_are_walked() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-a").unwrap();
    let _ = app.update(Message::Browse(id, Action::Context(position)));
    pump(&runtime, &mut app, id, "the row's menu", |app| menu_labels(app, id).contains(&"Files".to_string()));
    // Files stands after Shell in the menu of a pod.
    let labels = menu_labels(&app, id);
    let shell = labels.iter().position(|label| label == "Shell").unwrap();
    assert_eq!(labels[shell + 1], "Files");

    run(&mut app, id, Command::Files);
    assert_eq!(dock_tabs(&app, id), ["web-new-a", "> web-new-a"]);
    let dock = app.tabs[0].dock.active.unwrap();
    assert!(matches!(app.tabs[0].dock.tab(dock).unwrap().content, Content::Files(_)));
    assert!(app.shell.focus.is_current(crate::keys::DOCK));
    let place = &files_of(&app, dock).place;
    assert_eq!((place.pod.to_string(), place.container.as_str()), ("shop/web-new-a".into(), "main"));
    shows(&app, &["Reading /...", "Upload files\u{2026}", "Upload folder\u{2026}"]);
    // The same container again: its tab, not a second one.
    run(&mut app, id, Command::Files);
    assert_eq!(dock_tabs(&app, id).len(), 2);

    // The directory arrives: names, sizes, permissions, dates; a link
    // says where it points.
    send(&mut app, id, dock, Event::Listed(1, Ok(Listing { path: "/".into(), ..etc() })));
    shows(
        &app,
        &["NAME", "SIZE", "MODE", "MODIFIED", "ssl", "hosts", "1.5 KiB", "-rw-r--r--", "mtab", "\u{2192} /proc/mounts"],
    );
    let when = plancia_core::files::when(1_796_119_872);
    assert!(when.starts_with("2026-1"), "{when}");
    assert!(simulator(&app).find(when.as_str()).is_ok(), "the date in this computer's time");
    // What a link cannot reach, and what is no file, is said in words.
    shows(&app, &["\u{2192} ssl/certs", "\u{2192} gone (not found)", "device, socket or pipe"]);
    for name in ["certs", "ssl", "hosts", "mtab", "old.conf", "random"] {
        assert!(has(&app, crate::files_view::entry_id(name)), "{name}");
    }

    // Into a directory by a press on its name.
    let mut ui = simulator(&app);
    ui.click("ssl").expect("the directory's name");
    for message in ui.into_messages().collect::<Vec<_>>() {
        let _ = app.update(message);
    }
    assert_eq!(files_of(&app, dock).loading.as_deref(), Some("/ssl"));
    let inside = Listing { path: "/ssl".into(), entries: vec![], detail: Detail::Full, remark: None };
    send(&mut app, id, dock, Event::Listed(2, Ok(inside)));
    shows(&app, &["Empty directory", "/ssl holds nothing."]);
    assert_eq!(files_of(&app, dock).typed, "/ssl");

    // A path that is not there: the reason, over the list that was.
    send(&mut app, id, dock, Event::Typed("/nope".into()));
    send(&mut app, id, dock, Event::Go);
    send(&mut app, id, dock, Event::Listed(3, Err(FilesError::NotFound("/nope".into()))));
    shows(&app, &["/nope is not there.", "Empty directory"]);

    // What the listing could not say in full stands over it.
    let partial = Listing { remark: Some("Ls: cannot open directory 'private': Permission denied.".into()), ..etc() };
    send(&mut app, id, dock, Event::Refresh);
    send(&mut app, id, dock, Event::Listed(4, Ok(partial)));
    shows(&app, &["Ls: cannot open directory 'private': Permission denied.", "hosts"]);

    // A file is looked at in place; its text can be selected.
    send(&mut app, id, dock, Event::Open("hosts".into()));
    shows(&app, &["Reading the file...", "/etc/hosts", "Files"]);
    let read = Preview { text: "127.0.0.1 localhost\n".into(), cut: true };
    send(&mut app, id, dock, Event::Read("/etc/hosts".into(), Ok(read)));
    shows(&app, &["The first 256.0 KiB. Download the file for the rest."]);
    hides(&app, &["Upload files\u{2026}"]);
    send(&mut app, id, dock, Event::ClosePreview);
    shows(&app, &["Upload files\u{2026}", "hosts"]);

    // A copy that runs has a line with a way to stop it; one that ended
    // well is a toast, one that left something out stays to be read.
    let to = PathBuf::from("/tmp/plancia-test/hosts");
    send(
        &mut app,
        id,
        dock,
        Event::SavePicked { path: "/etc/hosts".into(), directory: false, size: Some(1536), to: Some(to) },
    );
    send(&mut app, id, dock, Event::Progress(1, Moved { files: 0, bytes: 768 }));
    shows(&app, &["Downloading hosts: 768 B of 1.5 KiB", "Cancel"]);
    let done = Outcome { moved: Moved { files: 1, bytes: 1536 }, left_out: vec![] };
    send(&mut app, id, dock, Event::Finished(1, Ok(done)));
    assert_eq!(toasts(&app), ["Downloaded hosts to /tmp/plancia-test/hosts (1 file, 1.5 KiB)."]);
    hides(&app, &["Cancel"]);
    let to = PathBuf::from("/tmp/plancia-test");
    send(&mut app, id, dock, Event::SavePicked { path: "/etc/ssl".into(), directory: true, size: None, to: Some(to) });
    shows(&app, &["Downloading ssl: 0 B"]);
    let left = vec!["ssl/ca.pem: a link to /usr/share/ca.crt, outside the folder".to_string()];
    send(
        &mut app,
        id,
        dock,
        Event::Finished(2, Ok(Outcome { moved: Moved { files: 3, bytes: 4096 }, left_out: left })),
    );
    assert!(matches!(files_of(&app, dock).transfers[0].standing, Standing::Ended { failed: false, .. }));
    shows(&app, &["Dismiss"]);
    send(&mut app, id, dock, Event::Dismiss(2));
    hides(&app, &["Dismiss"]);

    // An image with nothing to list with says so, and what to do.
    send(&mut app, id, dock, Event::Refresh);
    send(&mut app, id, dock, Event::Listed(5, Err(FilesError::NoTools)));
    shows(&app, &["Nothing to browse with"]);

    // The side panel of a pod has the same way in.
    select_row(&runtime, &mut app, id, position);
    shows(&app, &["Logs", "Shell", "Files"]);
    let _ = app.update(Message::Browse(id, Action::OpenFiles));
    assert_eq!(dock_tabs(&app, id).len(), 2, "the tab that is open comes to the front");

    // Closing the tab ends it.
    let _ = app.update(Message::Dock(id, crate::dock::Event::Close(dock)));
    assert!(app.tabs[0].dock.is_empty());
    // What arrives late for a tab that is gone changes nothing.
    send(&mut app, id, dock, Event::Listed(6, Ok(etc())));
}

#[test]
fn the_keyboard_walks_the_files_while_the_dock_has_it() {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id, dock) = browsing(&runtime, &server);
    let named = |app: &mut App, key: Named, modifiers: Modifiers| press_key(app, Key::Named(key), modifiers, false);
    let none = Modifiers::empty();
    assert!(app.shell.focus.is_current(crate::keys::DOCK), "the tab took the keyboard when it opened");
    let height = app.dock.height();

    // Down and Up move the current row, and do not resize the dock as
    // they do over a log or a shell.
    assert_eq!(files_of(&app, dock).current, None);
    named(&mut app, Named::ArrowDown, none);
    named(&mut app, Named::ArrowDown, none);
    assert_eq!(files_of(&app, dock).current, Some(1));
    named(&mut app, Named::ArrowUp, none);
    assert_eq!(files_of(&app, dock).current, Some(0));
    named(&mut app, Named::End, none);
    assert_eq!(files_of(&app, dock).current, Some(5));
    named(&mut app, Named::Home, none);
    assert_eq!(app.dock.height(), height);
    assert!(app.shows_ring(crate::keys::DOCK), "the keyboard is in use: the row wears the ring");

    // Enter goes into the directory (here a link to one); Backspace and
    // Alt+Up come back up, with the keyboard on the row that was left.
    named(&mut app, Named::Enter, none);
    assert_eq!(files_of(&app, dock).loading.as_deref(), Some("/etc/certs"));
    let inside = Listing { path: "/etc/certs".into(), entries: vec![], detail: Detail::Full, remark: None };
    send(&mut app, id, dock, Event::Listed(3, Ok(inside.clone())));
    named(&mut app, Named::Backspace, none);
    assert_eq!(files_of(&app, dock).loading.as_deref(), Some("/etc"));
    send(&mut app, id, dock, Event::Listed(4, Ok(etc())));
    assert_eq!(files_of(&app, dock).current, Some(0));
    named(&mut app, Named::ArrowDown, none);
    named(&mut app, Named::Enter, none);
    send(&mut app, id, dock, Event::Listed(5, Ok(Listing { path: "/etc/ssl".into(), ..inside })));
    named(&mut app, Named::ArrowUp, Modifiers::ALT);
    assert_eq!(files_of(&app, dock).loading.as_deref(), Some("/etc"));
    send(&mut app, id, dock, Event::Listed(6, Ok(etc())));
    assert_eq!(files_of(&app, dock).current, Some(1));

    // Enter on a file looks at it; Backspace is the way back to the list.
    named(&mut app, Named::ArrowDown, none);
    named(&mut app, Named::Enter, none);
    assert_eq!(files_of(&app, dock).preview.as_ref().map(|preview| preview.path.as_str()), Some("/etc/hosts"));
    named(&mut app, Named::Backspace, none);
    assert!(files_of(&app, dock).preview.is_none() && files_of(&app, dock).loading.is_none());

    // A key a text field took is the field's: nothing moves.
    press_key(&mut app, Key::Named(Named::ArrowDown), none, true);
    press_key(&mut app, Key::Named(Named::Backspace), none, true);
    assert_eq!((files_of(&app, dock).current, files_of(&app, dock).loading.as_deref()), (Some(2), None));

    // Ctrl+L is the path field's also from another field; Escape puts
    // the path of the directory shown back.
    press_key(&mut app, Key::Character("l".into()), Modifiers::CTRL, true);
    send(&mut app, id, dock, Event::Typed("/var/lo".into()));
    press_key(&mut app, Key::Named(Named::Escape), none, true);
    assert_eq!(files_of(&app, dock).typed, "/etc");
    assert!(has(&app, crate::files_view::PATH_ID));

    // With another tab in front, or the keyboard elsewhere, the keys are
    // not the files'.
    let _ = app.update(Message::Browse(id, Action::Context(0)));
    let _ = app.update(Message::Browse(id, Action::Run(Command::Logs)));
    named(&mut app, Named::Home, none);
    named(&mut app, Named::Enter, none);
    assert_eq!((files_of(&app, dock).current, files_of(&app, dock).preview.is_none()), (Some(2), true));
    let _ = app.update(Message::Dock(id, crate::dock::Event::Select(dock)));
    app.shell.focus.pointer(crate::keys::TABLE);
    named(&mut app, Named::Home, none);
    assert_eq!(files_of(&app, dock).current, Some(2));
}

/// The files tab takes no drops: a file dropped on the window goes
/// where it goes without the tab, and nothing is copied anywhere.
#[test]
fn a_file_dropped_while_a_files_tab_is_open_uploads_nothing() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, _, dock) = browsing(&runtime, &server);
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("map.yaml");
    std::fs::write(&manifest, "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: dropped\n").unwrap();
    let other = dir.path().join("notes.txt");
    std::fs::write(&other, "not a manifest").unwrap();
    let untouched = |app: &App| {
        let files = files_of(app, dock);
        files.transfers.is_empty() && files.loading.is_none() && files.path() == "/etc"
    };
    let exec = |server: &FakeApiServer| server.requests().iter().any(|request| request.contains("/exec"));

    // What is not a manifest: the toast of the window, and nothing else.
    let _ = app.update(Message::FileDropped(other));
    assert_eq!(toasts(&app), ["Only .yaml, .yml and .json files can be dropped here"]);
    assert!(untouched(&app) && app.tabs[0].create.is_none() && app.tabs[0].browser.ask.is_none());

    // A manifest opens Create resource, as it does without a files tab.
    let task = app.update(Message::FileDropped(manifest));
    run_task(&runtime, &mut app, task);
    assert!(app.tabs[0].create.is_some(), "the dialog that creates resources opened");
    assert!(untouched(&app) && app.tabs[0].browser.ask.is_none());
    assert!(!exec(&server), "{:?}", server.requests());
    assert!(server.requests().iter().all(|request| request.starts_with("GET ")), "{:?}", server.requests());
}

#[test]
fn an_upload_asks_where_it_replaces_and_on_a_protected_cluster() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id, dock) = browsing(&runtime, &server);
    let ask = |app: &App| app.tabs[0].browser.ask.clone();
    let new = vec![PathBuf::from("/home/me/new.conf")];
    let both = vec![PathBuf::from("/home/me/hosts"), PathBuf::from("/home/me/new.conf")];

    // A new name on an ordinary cluster: it starts without a question.
    send(&mut app, id, dock, Event::UploadPicked(new.clone()));
    assert!(ask(&app).is_none());
    shows(&app, &["Uploading new.conf: 0 B", "Cancel"]);
    send(&mut app, id, dock, Event::Total(1, Moved { files: 1, bytes: 2048 }));
    send(&mut app, id, dock, Event::Progress(1, Moved { files: 0, bytes: 1024 }));
    shows(&app, &["Uploading new.conf: 1.0 KiB of 2.0 KiB"]);
    send(
        &mut app,
        id,
        dock,
        Event::Finished(1, Ok(Outcome { moved: Moved { files: 1, bytes: 2048 }, left_out: vec![] })),
    );
    assert_eq!(toasts(&app).last().unwrap(), "Uploaded new.conf (1 file, 2.0 KiB).");
    assert_eq!(files_of(&app, dock).loading.as_deref(), Some("/etc"), "the directory is read again");

    // A name that is there already: asked first, and it says which.
    send(&mut app, id, dock, Event::UploadPicked(both.clone()));
    let Some(Ask::Upload { ask: question, .. }) = ask(&app) else { panic!("a question") };
    assert_eq!(question.title, "Upload 2 items to /etc?");
    assert_eq!(question.sentence, "hosts is already there and is replaced.");
    assert_eq!((question.action.as_str(), question.destructive), ("Upload and replace", false));
    shows(&app, &["Upload 2 items to /etc?", "hosts is already there and is replaced.", "new.conf"]);
    hides(&app, &[PROTECTED_ASK]);
    assert!(files_of(&app, dock).transfers.is_empty(), "nothing starts before the answer");
    answer(&mut app, id, AskEvent::Cancel);
    assert!(ask(&app).is_none() && files_of(&app, dock).transfers.is_empty());
    send(&mut app, id, dock, Event::UploadPicked(both.clone()));
    answer(&mut app, id, AskEvent::Confirm);
    assert!(ask(&app).is_none());
    shows(&app, &["Uploading 2 items: 0 B"]);
    send(&mut app, id, dock, Event::Cancel(2));
    assert!(toasts(&app).last().unwrap().starts_with("The upload of 2 items was stopped."));

    // A protected cluster asks before every upload: a plain question,
    // as before what moves things, not the name.
    let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Protect(FAKE.into(), true))));
    send(&mut app, id, dock, Event::UploadPicked(new.clone()));
    let Some(Ask::Upload { ask: question, .. }) = ask(&app) else { panic!("a question") };
    assert_eq!((question.action.as_str(), question.destructive), ("Upload", false));
    assert_eq!(question.sentence, "They are copied into container main of pod web-new-a.");
    assert!(!app.tabs[0].browser.guarded() && app.tabs[0].name_wanted().is_none());
    hides(&app, &[PROTECTED_ASK]);
    answer(&mut app, id, AskEvent::Confirm);
    shows(&app, &["Uploading new.conf: 0 B"]);
    send(&mut app, id, dock, Event::Cancel(3));

    // A read-only cluster: the buttons are off, and files that are
    // picked all the same go nowhere. Browsing and downloads stay.
    let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Lock(FAKE.into(), true))));
    let mut ui = simulator(&app);
    assert!(ui.click("Upload files\u{2026}").is_ok());
    let pressed: Vec<Message> = ui.into_messages().collect();
    assert!(!pressed.iter().any(|message| matches!(message, Message::Files(..))), "the upload buttons are disabled");
    send(&mut app, id, dock, Event::UploadPicked(new.clone()));
    assert!(ask(&app).is_none() && files_of(&app, dock).transfers.is_empty());
    let refused = toasts(&app).last().unwrap().clone();
    assert!(refused.contains("read-only in Plancia, so nothing was changed"), "{refused}");
    // Even an upload that got as far as the session is refused unsent.
    let session = app.tabs[0].session.clone().unwrap();
    let place = files_of(&app, dock).place.clone();
    let sent = runtime.block_on(session.upload(&place, "/etc", &new, &mut |_| {}));
    assert!(matches!(sent, Err(FilesError::Session(SessionError::ReadOnly { .. }))), "{sent:?}");
    assert!(server.requests().iter().all(|request| !request.contains("/exec")), "{:?}", server.requests());
    send(&mut app, id, dock, Event::Refresh);
    assert_eq!(files_of(&app, dock).loading.as_deref(), Some("/etc"));
    send(&mut app, id, dock, Event::Listed(7, Ok(etc())));
    send(&mut app, id, dock, Event::Download(Some("hosts".into())));
    send(
        &mut app,
        id,
        dock,
        Event::SavePicked { path: "/etc/hosts".into(), directory: false, size: None, to: Some("/tmp/x".into()) },
    );
    shows(&app, &["Downloading hosts: 0 B"]);
    // The menu of a pod keeps Files on a read-only cluster, not Shell.
    let enabled: Vec<String> = app.tabs[0]
        .browser
        .context_items()
        .iter()
        .filter(|item| item.is_enabled())
        .filter_map(|item| item.label().map(str::to_string))
        .collect();
    assert!(enabled.contains(&"Files".to_string()) && !enabled.contains(&"Shell".to_string()), "{enabled:?}");
}

#[test]
fn a_shell_on_a_node_asks_first_and_opens_in_the_dock() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    let ask = |app: &App| app.tabs[0].browser.ask.clone();
    let _ = app.update(Message::Browse(id, Action::Context(0)));
    assert!(menu_labels(&app, id).contains(&"Shell on node\u{2026}".to_string()), "{:?}", menu_labels(&app, id));

    // Asked on every cluster: it is root on the node.
    run(&mut app, id, Command::NodeShell);
    let Some(Ask::NodeShell { ask: question, node }) = ask(&app) else { panic!("a question") };
    assert_eq!((node.as_str(), question.title.as_str()), ("node-00", "Open a shell on node node-00?"));
    shows(&app, &["Open a shell on node node-00?", "Open root shell"]);
    hides(&app, &[PROTECTED_ASK]);
    assert!(app.tabs[0].dock.is_empty());
    answer(&mut app, id, AskEvent::Cancel);
    assert!(ask(&app).is_none() && app.tabs[0].dock.is_empty());

    run(&mut app, id, Command::NodeShell);
    answer(&mut app, id, AskEvent::Confirm);
    assert_eq!(dock_tabs(&app, id), ["node-00 (root)", "> node-00 (root)"]);
    let open = app.tabs[0].dock.active_tab().unwrap();
    assert!(open.is_shell() && matches!(&open.content, Content::NodeShell { node, .. } if node == "node-00"));
    // A test starts no process: the tab says so, with a way to try again.
    shows(&app, &["A root shell on node node-00, through a pod that is deleted when the shell ends.", "Open again"]);
    // Nothing was sent by the app itself: the pod is the shell process's.
    assert!(server.requests().iter().all(|request| request.starts_with("GET ")), "{:?}", server.requests());

    // The side panel of a node has the same way in.
    select_row(&runtime, &mut app, id, 0);
    shows(&app, &["Shell on node\u{2026}"]);
    let _ = app.update(Message::Browse(id, Action::OpenNodeShell));
    assert!(matches!(ask(&app), Some(Ask::NodeShell { .. })));
    answer(&mut app, id, AskEvent::Cancel);

    // A protected cluster wants its name typed: the shell can change
    // anything on the node.
    let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Protect(FAKE.into(), true))));
    run(&mut app, id, Command::NodeShell);
    assert!(app.tabs[0].browser.guarded());
    assert_eq!(app.tabs[0].name_wanted(), Some(FAKE));
    shows(&app, &[PROTECTED_ASK]);
    answer(&mut app, id, AskEvent::Confirm);
    assert!(ask(&app).is_some() && app.tabs[0].dock.tabs.len() == 1, "held back until the name is typed");
    let _ = app.update(Message::TypeName(id, FAKE.into()));
    answer(&mut app, id, AskEvent::Confirm);
    assert!(ask(&app).is_none());
    assert_eq!(app.tabs[0].dock.tabs.len(), 2, "every shell on a node is one of its own");

    // A read-only cluster: the shells that are open close, the menu's
    // row is off, and asking all the same opens nothing.
    let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Lock(FAKE.into(), true))));
    assert!(app.tabs[0].dock.is_empty(), "the shells closed");
    let _ = app.update(Message::Browse(id, Action::Context(0)));
    let items = app.tabs[0].browser.context_items();
    let row = items.iter().find(|item| item.label() == Some("Shell on node\u{2026}")).unwrap();
    assert!(!row.is_enabled());
    run(&mut app, id, Command::NodeShell);
    let _ = app.update(Message::Browse(id, Action::OpenNodeShell));
    assert!(ask(&app).is_none() && app.tabs[0].dock.is_empty());
    let said: Vec<String> = app.tabs[0].browser.toasts.shown().iter().map(|toast| toast.text.clone()).collect();
    assert_eq!(
        said.last().unwrap(),
        "No shell was opened: this cluster is read-only in Plancia, so nothing was changed"
    );
    // A question that was confirmed just as the cluster was locked.
    let task = app.update(Message::Browse(id, Action::Ask(AskEvent::Confirm)));
    drop(task);
    let session = app.tabs[0].session.clone().unwrap();
    let options = plancia_core::node_shell::Options::default();
    let pod = plancia_core::node_shell::pod_key("node-00", &options);
    let refused = runtime.block_on(session.start_node_shell("node-00", &pod, &options));
    assert!(matches!(refused, Err(SessionError::ReadOnly { .. })), "{refused:?}");
    assert!(server.requests().iter().all(|request| request.starts_with("GET ")), "{:?}", server.requests());
}

#[test]
fn the_settings_name_the_image_and_the_namespace_of_a_node_shell() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");
    let (mut app, _) = App::with_settings(None, Settings::default(), Some(path.clone()), None);
    let _ = app.update(Message::ShowDialog(Some(crate::app::Dialog::Settings)));
    // Empty fields show the defaults as what will be used.
    shows(&app, &["Shell on a node", "Image", "Namespace"]);
    let options = |app: &App| {
        plancia_core::node_shell::Options::from_settings(
            &app.settings.node_shell_image,
            &app.settings.node_shell_namespace,
        )
    };
    assert_eq!(options(&app), plancia_core::node_shell::Options::default());

    let _ = app.update(Message::SetNodeShellImage(" registry.local/tools/alpine:3.22 ".into()));
    // What cannot be in a namespace's name is not taken.
    let _ = app.update(Message::SetNodeShellNamespace("Ops Tools_1".into()));
    assert_eq!(app.settings.node_shell_image, "registry.local/tools/alpine:3.22");
    assert_eq!(app.settings.node_shell_namespace, "psools1");
    let _ = app.update(Message::SetNodeShellNamespace("ops-tools".into()));
    let chosen = options(&app);
    assert_eq!((chosen.image.as_str(), chosen.namespace.as_str()), ("registry.local/tools/alpine:3.22", "ops-tools"));

    // The file keeps them, and leaves the defaults out.
    app.settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("node-shell-image = \"registry.local/tools/alpine:3.22\""), "{text}");
    assert!(text.contains("node-shell-namespace = \"ops-tools\""), "{text}");
    let _ = app.update(Message::SetNodeShellImage(String::new()));
    let _ = app.update(Message::SetNodeShellNamespace(String::new()));
    app.settings.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("node-shell"));
    assert_eq!(options(&app), plancia_core::node_shell::Options::default());
}

/// The files tab, a file that is looked at, and the questions, drawn
/// into `target/snapshots/files-<theme>-*.png` with the other screens.
#[test]
fn the_files_tab_renders_in_both_themes() -> Result<(), Error> {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id, dock) = browsing(&runtime, &server);
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        let to = PathBuf::from("/home/me/Downloads");
        send(
            &mut app,
            id,
            dock,
            Event::SavePicked { path: "/etc/ssl".into(), directory: true, size: None, to: Some(to) },
        );
        send(&mut app, id, dock, Event::StartUpload { dir: "/etc".into(), sources: vec!["/home/me/site.tar".into()] });
        send(&mut app, id, dock, Event::Total(2, Moved { files: 1, bytes: 10 << 20 }));
        send(&mut app, id, dock, Event::Progress(2, Moved { files: 0, bytes: 4 << 20 }));
        send(
            &mut app,
            id,
            dock,
            Event::SavePicked { path: "/etc/hosts".into(), directory: false, size: None, to: Some("/x".into()) },
        );
        send(&mut app, id, dock, Event::Finished(3, Err("this container has no tar, which copying needs".into())));
        picture(&app, &format!("files-{theme}-list"));

        send(&mut app, id, dock, Event::Open("hosts".into()));
        let text = "127.0.0.1 localhost\n::1 localhost ip6-localhost\n10.42.0.17 web-new-a\n";
        send(&mut app, id, dock, Event::Read("/etc/hosts".into(), Ok(Preview { text: text.into(), cut: false })));
        picture(&app, &format!("files-{theme}-preview"));
        send(&mut app, id, dock, Event::ClosePreview);

        send(&mut app, id, dock, Event::UploadPicked(vec!["/home/me/hosts".into()]));
        picture(&app, &format!("files-{theme}-replace"));
        answer(&mut app, id, AskEvent::Cancel);

        // The dock at its largest: every row and column, a file too
        // large to look at, and the keyboard on the second row.
        let mut all = etc();
        all.entries.push(entry("dump.sql", EntryKind::File, Some(48 << 20)));
        send(&mut app, id, dock, Event::Refresh);
        send(&mut app, id, dock, Event::Listed(3, Ok(all)));
        for _ in 0..2 {
            let down = iced::keyboard::Key::Named(iced::keyboard::key::Named::ArrowDown);
            press_key(&mut app, down, Default::default(), false);
        }
        let _ = app.update(Message::Dock(id, crate::dock::Event::Mode(plancia_ui::dock::Mode::Maximised)));
        picture(&app, &format!("files-{theme}-rows"));
        let _ = app.update(Message::Dock(id, crate::dock::Event::Mode(plancia_ui::dock::Mode::Open)));

        send(&mut app, id, dock, Event::Open("ssl".into()));
        picture(&app, &format!("files-{theme}-reading"));
        let empty = Listing { path: "/etc/ssl".into(), entries: vec![], detail: Detail::Full, remark: None };
        send(&mut app, id, dock, Event::Listed(4, Ok(empty)));
        picture(&app, &format!("files-{theme}-empty"));

        send(&mut app, id, dock, Event::Refresh);
        send(&mut app, id, dock, Event::Listed(5, Err(FilesError::NoTools)));
        picture(&app, &format!("files-{theme}-no-tools"));

        open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
        let _ = app.update(Message::Browse(id, Action::Context(0)));
        run(&mut app, id, Command::NodeShell);
        picture(&app, &format!("files-{theme}-node-shell"));
        answer(&mut app, id, AskEvent::Cancel);
        let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Protect(FAKE.into(), true))));
        run(&mut app, id, Command::NodeShell);
        picture(&app, &format!("files-{theme}-node-shell-protected"));
        let _ = app.update(Message::Shell(Msg::Cluster(ClusterMsg::Protect(FAKE.into(), false))));
    }
    Ok(())
}
