//! The logins between the keyring and `logins.toml`, with a keyring in
//! memory.

use std::path::Path;

use plancia_core::Logins;
use plancia_core::prometheus::{Login, Secret};
use plancia_core::vault::{self, Kept, Memory, Place, Vault};

fn bearer(token: &str) -> Login {
    Login::Bearer { token: Secret::new(token) }
}

fn logins(of: &[(&str, &str)]) -> Logins {
    let mut logins = Logins::default();
    for (context, token) in of {
        logins.set_prometheus(Path::new("/kube/config"), context, bearer(token));
    }
    logins
}

#[test]
fn a_logins_file_moves_into_the_keyring_and_goes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("logins.toml");
    let old = logins(&[("lab", "tok-lab"), ("prod", "tok-prod")]);
    old.save(&file).unwrap();
    let keyring = Memory::default();

    let kept = vault::load(Ok(&keyring), &file);
    assert_eq!(kept, Kept { logins: old.clone(), place: Place::Keyring, moved: 2, warning: None });
    assert!(!file.exists(), "the file is removed once the keyring has its logins");
    assert_eq!(Logins::from_text(&keyring.text().unwrap()), Some(old.clone()));

    // The next start finds them there, and nothing to move.
    let again = vault::load(Ok(&keyring), &file);
    assert_eq!(again, Kept { logins: old, place: Place::Keyring, moved: 0, warning: None });
}

#[test]
fn a_file_written_after_the_keyring_wins_cluster_by_cluster() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("logins.toml");
    let keyring = Memory::holding(&logins(&[("lab", "old"), ("prod", "tok-prod")]).to_text());
    logins(&[("lab", "new"), ("edge", "tok-edge")]).save(&file).unwrap();

    let kept = vault::load(Ok(&keyring), &file);
    assert_eq!((kept.place, kept.moved), (Place::Keyring, 2));
    let of = |context| kept.logins.prometheus_of(Path::new("/kube/config"), context);
    assert_eq!((of("lab"), of("prod"), of("edge")), (bearer("new"), bearer("tok-prod"), bearer("tok-edge")));
    assert!(!file.exists());
}

#[test]
fn without_a_keyring_the_file_stays_and_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("logins.toml");
    let old = logins(&[("lab", "tok-lab")]);
    old.save(&file).unwrap();

    // Turned off.
    let kept = vault::load(Err("it is turned off".into()), &file);
    assert_eq!(
        kept,
        Kept { logins: old.clone(), place: Place::File("it is turned off".into()), moved: 0, warning: None }
    );
    assert!(file.exists());

    // Not answering.
    let keyring = Memory::default();
    keyring.refuse(Some("it stays locked"));
    let kept = vault::load(Ok(&keyring), &file);
    assert_eq!((kept.logins, kept.place), (old.clone(), Place::File("it stays locked".into())));
    assert!(file.exists());
    assert_eq!(keyring.text(), None);

    // Saving there writes the file.
    let more = old.with(&logins(&[("prod", "tok-prod")]));
    let place = Place::File("it stays locked".into());
    assert_eq!(vault::save(&more, &place, Some(&keyring), &file), Ok(place));
    assert_eq!(Logins::load(&file), (more, None));
}

#[test]
fn an_entry_this_version_cannot_read_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("logins.toml");
    let old = logins(&[("lab", "tok-lab")]);
    old.save(&file).unwrap();
    let keyring = Memory::holding("prometheus = 3");

    let kept = vault::load(Ok(&keyring), &file);
    assert_eq!(kept.logins, old);
    assert!(matches!(kept.place, Place::File(_)));
    assert_eq!(keyring.text().as_deref(), Some("prometheus = 3"));
    assert!(file.exists());
}

#[test]
fn a_file_that_is_not_valid_is_kept_and_told_without_quoting_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("logins.toml");
    std::fs::write(&file, "[[prometheus]]\npassword = \"hunter2").unwrap();
    let keyring = Memory::holding(&logins(&[("lab", "tok-lab")]).to_text());

    let kept = vault::load(Ok(&keyring), &file);
    assert_eq!((kept.logins, kept.place, kept.moved), (logins(&[("lab", "tok-lab")]), Place::Keyring, 0));
    let warning = kept.warning.unwrap();
    assert!(warning.contains("logins.toml") && !warning.contains("hunter2"), "{warning}");
    assert!(file.exists());
}

#[test]
fn saving_goes_to_the_keyring_and_falls_back_to_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("logins.toml");
    let keyring = Memory::default();
    let one = logins(&[("lab", "tok-lab")]);

    assert_eq!(vault::save(&one, &Place::Keyring, Some(&keyring), &file), Ok(Place::Keyring));
    assert_eq!(Logins::from_text(&keyring.text().unwrap()), Some(one.clone()));
    assert!(!file.exists(), "nothing is written beside the settings");

    // The last login gone, the entry goes.
    assert_eq!(vault::save(&Logins::default(), &Place::Keyring, Some(&keyring), &file), Ok(Place::Keyring));
    assert_eq!(keyring.text(), None);
    assert_eq!(keyring.read(), Ok(None));

    // A keyring that went away in the middle: the file takes the logins.
    keyring.refuse(Some("it went away"));
    assert_eq!(vault::save(&one, &Place::Keyring, Some(&keyring), &file), Ok(Place::File("it went away".into())));
    assert_eq!(Logins::load(&file), (one.clone(), None));

    // At the next start it is back: the file moves in.
    keyring.refuse(None);
    let kept = vault::load(Ok(&keyring), &file);
    assert_eq!((kept.logins, kept.place, kept.moved), (one, Place::Keyring, 1));
    assert!(!file.exists());
}

#[test]
fn the_logins_of_helm_are_kept_and_moved_with_the_others() {
    use plancia_core::{HelmKind, HelmLogin, registry_host};
    let login = |name: &str, password: &str| HelmLogin {
        name: name.into(),
        username: "ada".into(),
        password: Secret::new(password),
    };
    let mut kept = logins(&[("lab", "tok-lab")]);
    assert!(kept.set_helm(HelmKind::Repository, login("private", "pw-1")));
    assert!(!kept.set_helm(HelmKind::Repository, login("private", "pw-1")));
    assert!(kept.set_helm(HelmKind::Registry, login("ghcr.io", "pw-2")));
    assert_eq!(kept.len(), 3);
    assert_eq!(Logins::from_text(&kept.to_text()), Some(kept.clone()));

    // A newer login of the same name takes the place of the older.
    let mut newer = Logins::default();
    newer.set_helm(HelmKind::Repository, login("private", "pw-3"));
    newer.set_helm(HelmKind::Repository, login("other", "pw-4"));
    let all = kept.clone().with(&newer);
    assert_eq!(all.helm(HelmKind::Repository), &vec![login("other", "pw-4"), login("private", "pw-3")]);
    assert_eq!(all.helm(HelmKind::Registry), &vec![login("ghcr.io", "pw-2")]);

    assert!(kept.forget_helm(HelmKind::Registry, "ghcr.io") && !kept.forget_helm(HelmKind::Registry, "ghcr.io"));
    // Nothing of a login shows when it is printed for debugging.
    assert!(!format!("{kept:?}").contains("pw-1"));

    assert_eq!(registry_host("oci://GHCR.io/org/chart"), "ghcr.io");
    assert_eq!(registry_host(" https://registry.example:5000/ "), "registry.example:5000");
    assert_eq!(registry_host("ghcr.io"), "ghcr.io");
}
