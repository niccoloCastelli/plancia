//! The logins in a real keyring. It writes an entry of its own (never
//! "logins"), so it only runs when asked for, and is best run inside a
//! D-Bus session with a keyring of its own:
//!
//! ```sh
//! XDG_DATA_HOME=$(mktemp -d) dbus-run-session -- sh -c \
//!   'printf pw | gnome-keyring-daemon --unlock --components=secrets >/dev/null;
//!    PLANCIA_KEYRING_LIVE=1 cargo test -p plancia-core --test vault_live'
//! ```

use std::path::Path;

use plancia_core::Logins;
use plancia_core::prometheus::{Login, Secret};
use plancia_core::vault::{self, Place};

#[test]
fn live_logins_move_into_the_keyring_and_come_back() {
    if std::env::var("PLANCIA_KEYRING_LIVE").is_err() {
        eprintln!("skipped: set PLANCIA_KEYRING_LIVE=1 to run against this session's keyring");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("plancia/settings.toml");
    let file = Logins::path_beside(&settings);
    let mut old = Logins::default();
    let basic = Login::Basic { username: "ada".into(), password: Secret::new("pw \"quoted\" è\n2") };
    old.set_prometheus(Path::new("/kube/config"), "lab", basic.clone());
    old.set_prometheus(Path::new("/kube/config"), "prod", Login::Bearer { token: Secret::new("tok-123") });
    old.save(&file).unwrap();

    let keyring = vault::system(&settings).expect("a keyring in this session");
    let kept = vault::load(Ok(&*keyring), &file);
    assert_eq!((kept.logins.clone(), kept.place.clone(), kept.moved), (old.clone(), Place::Keyring, 2));
    assert!(!file.exists());

    // Another process' view: a second handle on the same entry.
    let second = vault::system(&settings).unwrap();
    assert_eq!(vault::load(Ok(&*second), &file).logins, old);

    // A change, then the last login gone: the entry goes too.
    let mut fewer = old.clone();
    fewer.set_prometheus(Path::new("/kube/config"), "prod", Login::None);
    assert_eq!(vault::save(&fewer, &Place::Keyring, Some(&*keyring), &file), Ok(Place::Keyring));
    assert_eq!(vault::load(Ok(&*second), &file).logins.prometheus_of(Path::new("/kube/config"), "lab"), basic);
    assert_eq!(vault::save(&Logins::default(), &Place::Keyring, Some(&*keyring), &file), Ok(Place::Keyring));
    assert_eq!(second.read(), Ok(None));
    assert!(!file.exists());
}
