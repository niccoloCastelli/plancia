//! The logins in the desktop's keyring: read at startup, moved out of
//! `logins.toml`, kept there after a change, and the file where there
//! is no keyring. The keyring here is one in memory.

use std::path::Path;
use std::sync::Arc;

use super::*;
use crate::clusters::{ClusterMsg, LoginKind};
use crate::shell::Msg;
use plancia_core::Logins;
use plancia_core::prometheus::{Login, Secret};
use plancia_core::vault::{Memory, Place};

fn cluster(runtime: &Runtime, app: &mut App, message: ClusterMsg) {
    let task = app.update(Message::Shell(Msg::Cluster(message)));
    run_task(runtime, app, task);
}

fn token(token: &str) -> Login {
    Login::Bearer { token: Secret::new(token) }
}

/// An app whose settings are in `dir`, with this keyring, and the
/// clusters of a fixture; the keyring is not asked yet.
fn app_with(dir: &Path, keyring: &Arc<Memory>) -> App {
    let path = dir.join("plancia/settings.toml");
    let (mut app, _) = App::with_vault(None, Settings::default(), Some(path), None, Ok(keyring.clone()));
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&[fixture("first.yaml")])));
    app
}

/// What the app does at startup with the keyring.
fn ask_keyring(runtime: &Runtime, app: &mut App) {
    let task = app.read_logins();
    run_task(runtime, app, task);
}

fn set_token(runtime: &Runtime, app: &mut App, context: &str, value: &str) {
    cluster(runtime, app, ClusterMsg::Edit(context.into(), true));
    cluster(runtime, app, ClusterMsg::Prometheus("https://prometheus.example".into()));
    cluster(runtime, app, ClusterMsg::LoginKind(LoginKind::Bearer));
    cluster(runtime, app, ClusterMsg::Token(Secret::new(value)));
    cluster(runtime, app, ClusterMsg::Save);
}

#[test]
fn the_logins_of_an_older_version_move_into_the_keyring_at_startup() {
    let runtime = Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plancia/logins.toml");
    let source = Catalog::from_paths(&[fixture("first.yaml")]).get("alpha").unwrap().source.clone();
    let mut old = Logins::default();
    old.set_prometheus(&source, "alpha", token("tok-alpha"));
    old.save(&file).unwrap();
    let keyring = Arc::new(Memory::default());

    // Until the keyring answers, the logins of the file are used.
    let mut app = app_with(dir.path(), &keyring);
    assert_eq!((app.logins.clone(), app.logins_place.clone()), (old.clone(), Place::Asking));
    let _ = app.update(Message::ShowDialog(Some(Dialog::Settings)));
    shows(&app, &["Logins", "Asking the system keyring"]);

    ask_keyring(&runtime, &mut app);
    assert_eq!((app.logins.clone(), app.logins_place.clone()), (old.clone(), Place::Keyring));
    assert!(!file.exists(), "the file is gone once the keyring holds its logins");
    assert_eq!(Logins::from_text(&keyring.text().unwrap()), Some(old.clone()));
    shows(&app, &["In the system keyring, as \"Plancia logins\""]);
    let said: Vec<_> = app.shell.toasts.shown().iter().map(|toast| toast.text.clone()).collect();
    assert_eq!(said, ["Moved 1 login from logins.toml into the keyring"]);
    assert_eq!(app.notice, None);

    // The next start reads them from the keyring, and says nothing.
    let mut app = app_with(dir.path(), &keyring);
    assert_eq!(app.logins, Logins::default());
    ask_keyring(&runtime, &mut app);
    assert_eq!((app.logins.clone(), app.logins_place.clone()), (old, Place::Keyring));
    assert!(app.shell.toasts.shown().is_empty());
}

#[test]
fn a_login_typed_in_the_dialog_is_kept_in_the_keyring_and_not_in_a_file() {
    let runtime = Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plancia/logins.toml");
    let keyring = Arc::new(Memory::default());
    let mut app = app_with(dir.path(), &keyring);
    ask_keyring(&runtime, &mut app);
    let source = app.catalog.get("alpha").unwrap().source.clone();

    cluster(&runtime, &mut app, ClusterMsg::Edit("alpha".into(), true));
    cluster(&runtime, &mut app, ClusterMsg::LoginKind(LoginKind::Bearer));
    shows(&app, &["The login is kept in the system keyring."]);
    set_token(&runtime, &mut app, "alpha", "tok-1");
    let kept = Logins::from_text(&keyring.text().unwrap()).unwrap();
    assert_eq!(kept.prometheus_of(&source, "alpha"), token("tok-1"));
    assert!(!file.exists());
    // Neither the settings file nor the folder holds the token.
    for entry in std::fs::read_dir(dir.path().join("plancia")).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap_or_default();
        assert!(!text.contains("tok-1"));
    }

    // Forgotten, the keyring's entry goes.
    cluster(&runtime, &mut app, ClusterMsg::Edit("alpha".into(), true));
    cluster(&runtime, &mut app, ClusterMsg::LoginKind(LoginKind::None));
    cluster(&runtime, &mut app, ClusterMsg::Save);
    assert_eq!(keyring.text(), None);

    // A keyring that goes away while the app runs: the file takes the
    // logins, and the app says so.
    keyring.refuse(Some("it went away"));
    set_token(&runtime, &mut app, "alpha", "tok-2");
    assert_eq!(app.logins_place, Place::File("it went away".into()));
    assert_eq!(Logins::load(&file).0.prometheus_of(&source, "alpha"), token("tok-2"));
    let notice = app.notice.clone().unwrap();
    assert!(notice.contains("it went away") && notice.contains("logins.toml") && !notice.contains("tok-2"));
}

#[test]
fn without_a_keyring_the_logins_file_is_used_and_settings_say_why() {
    let runtime = Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plancia/logins.toml");
    let keyring = Arc::new(Memory::default());
    keyring.refuse(Some("it cannot be reached"));
    let mut app = app_with(dir.path(), &keyring);
    ask_keyring(&runtime, &mut app);
    assert_eq!(app.logins_place, Place::File("it cannot be reached".into()));
    let _ = app.update(Message::ShowDialog(Some(Dialog::Settings)));
    shows(
        &app,
        &["In logins.toml beside the settings file, readable by you alone and not encrypted. The system keyring \
           is not used: it cannot be reached."],
    );
    let _ = app.update(Message::ShowDialog(None));

    let source = app.catalog.get("alpha").unwrap().source.clone();
    cluster(&runtime, &mut app, ClusterMsg::Edit("alpha".into(), true));
    cluster(&runtime, &mut app, ClusterMsg::LoginKind(LoginKind::Bearer));
    shows(
        &app,
        &["The login is kept in logins.toml beside Plancia's settings, as typed, in a file only you can \
                   read: the system keyring is not used (Settings says why)."],
    );
    set_token(&runtime, &mut app, "alpha", "tok-1");
    assert_eq!(Logins::load(&file).0.prometheus_of(&source, "alpha"), token("tok-1"));
    assert_eq!(keyring.text(), None);
    assert_eq!(app.notice, None);
}

#[test]
fn a_login_changed_before_the_keyring_answers_is_kept_once_it_has() {
    let runtime = Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plancia/logins.toml");
    let source = Catalog::from_paths(&[fixture("first.yaml")]).get("alpha").unwrap().source.clone();
    let mut held = Logins::default();
    held.set_prometheus(&source, "alpha", token("old"));
    held.set_prometheus(&source, "beta", token("tok-beta"));
    let keyring = Arc::new(Memory::holding(&held.to_text()));
    let mut app = app_with(dir.path(), &keyring);

    set_token(&runtime, &mut app, "alpha", "new");
    assert!(!file.exists(), "nothing is written while the keyring is asked");
    assert_eq!(Logins::from_text(&keyring.text().unwrap()), Some(held));

    ask_keyring(&runtime, &mut app);
    let kept = Logins::from_text(&keyring.text().unwrap()).unwrap();
    assert_eq!(kept, app.logins);
    assert_eq!(
        (kept.prometheus_of(&source, "alpha"), kept.prometheus_of(&source, "beta")),
        (token("new"), token("tok-beta"))
    );
    assert!(!file.exists());
}
