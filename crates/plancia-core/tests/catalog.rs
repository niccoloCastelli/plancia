//! Kubeconfig discovery, merging and the catalog, against the synthetic
//! files in `tests/fixtures`. No cluster is needed.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use plancia_core::kubeconfig::{self, paths_from};
use plancia_core::{Catalog, ConnectionState};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn joined(paths: &[&Path]) -> OsString {
    std::env::join_paths(paths).unwrap()
}

#[test]
fn kubeconfig_env_lists_files_in_order() {
    let env = joined(&[Path::new("/a/one"), Path::new("/b/two"), Path::new("/a/one")]);
    let paths = paths_from(Some(&env), Some(Path::new("/home/someone")));
    assert_eq!(paths, [PathBuf::from("/a/one"), PathBuf::from("/b/two")], "order kept, duplicate dropped");
}

#[test]
fn kubeconfig_env_ignores_empty_entries() {
    let paths = paths_from(Some(&OsString::from(":/a/one::/b/two:")), None);
    assert_eq!(paths, [PathBuf::from("/a/one"), PathBuf::from("/b/two")]);
}

#[test]
fn unset_or_empty_env_falls_back_to_home() {
    let home = Path::new("/home/someone");
    let expected = [PathBuf::from("/home/someone/.kube/config")];
    assert_eq!(paths_from(None, Some(home)), expected);
    assert_eq!(paths_from(Some(&OsString::new()), Some(home)), expected);
    assert!(paths_from(None, None).is_empty());
}

#[test]
fn first_file_wins_when_merging() {
    let loaded = kubeconfig::load(&[fixture("first.yaml"), fixture("second.yaml")]);
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.files, [fixture("first.yaml"), fixture("second.yaml")]);

    let names: Vec<&str> = loaded.kubeconfig.contexts.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["alpha", "shared", "beta", "orphan"]);
    assert_eq!(loaded.kubeconfig.current_context.as_deref(), Some("alpha"));
    assert_eq!(loaded.context_sources["shared"], fixture("first.yaml"));
    assert_eq!(loaded.context_sources["beta"], fixture("second.yaml"));
}

#[test]
fn catalog_has_one_entry_per_context() {
    let catalog = Catalog::from_paths(&[fixture("first.yaml"), fixture("second.yaml")]);
    assert_eq!(catalog.entries().len(), 4);
    assert_eq!(catalog.current_context(), Some("alpha"));

    let alpha = catalog.get("alpha").unwrap();
    assert_eq!(alpha.cluster, "alpha");
    assert_eq!(alpha.user.as_deref(), Some("alice"));
    assert_eq!(alpha.namespace.as_deref(), Some("team-a"));
    assert_eq!(alpha.server.as_deref(), Some("https://alpha.example.test:6443"));
    assert_eq!(alpha.source, fixture("first.yaml"));
    assert!(alpha.is_current);
    assert_eq!(alpha.state, ConnectionState::Disconnected);
    assert_eq!(catalog.current().unwrap().context, "alpha");

    // Both files define `shared`; only the first file's values are used.
    let shared = catalog.get("shared").unwrap();
    assert_eq!(shared.user.as_deref(), Some("alice"));
    assert_eq!(shared.namespace, None);
    assert_eq!(shared.server.as_deref(), Some("https://shared-from-first.example.test:6443"));
    assert_eq!(shared.source, fixture("first.yaml"));
    assert!(!shared.is_current);

    let beta = catalog.get("beta").unwrap();
    assert_eq!(beta.source, fixture("second.yaml"));
    assert!(!beta.is_current, "current-context of a later file is ignored");

    // A context whose cluster is not defined still shows, without a server.
    let orphan = catalog.get("orphan").unwrap();
    assert_eq!(orphan.cluster, "does-not-exist");
    assert_eq!(orphan.server, None);
}

#[test]
fn file_order_decides_the_winner() {
    let catalog = Catalog::from_paths(&[fixture("second.yaml"), fixture("first.yaml")]);
    assert_eq!(catalog.current_context(), Some("beta"));
    let shared = catalog.get("shared").unwrap();
    assert_eq!(shared.user.as_deref(), Some("bob"));
    assert_eq!(shared.server.as_deref(), Some("https://shared-from-second.example.test:6443"));
    assert_eq!(shared.source, fixture("second.yaml"));
}

#[test]
fn missing_files_are_skipped_silently() {
    let catalog = Catalog::from_paths(&[fixture("no-such-file.yaml"), fixture("first.yaml")]);
    assert!(catalog.warnings().is_empty());
    assert_eq!(catalog.files(), [fixture("first.yaml")]);
    assert_eq!(catalog.entries().len(), 2);
}

#[test]
fn nothing_to_load_gives_an_empty_catalog() {
    let catalog = Catalog::from_paths(&[fixture("no-such-file.yaml")]);
    assert!(catalog.is_empty());
    assert_eq!(catalog.searched(), [fixture("no-such-file.yaml")]);
    assert!(catalog.files().is_empty());
    assert_eq!(catalog.current_context(), None);
    assert!(catalog.current().is_none());
}

#[test]
fn a_broken_file_becomes_a_warning_and_the_rest_still_loads() {
    let catalog = Catalog::from_paths(&[fixture("broken.yaml"), fixture("second.yaml")]);
    assert_eq!(catalog.warnings().len(), 1);
    assert_eq!(catalog.warnings()[0].path, fixture("broken.yaml"));
    assert!(!catalog.warnings()[0].message.is_empty());
    assert_eq!(catalog.files(), [fixture("second.yaml")]);
    assert_eq!(catalog.current_context(), Some("beta"));
    assert_eq!(catalog.entries().len(), 3);
}

#[test]
fn current_context_naming_a_missing_context_is_not_an_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    std::fs::write(&path, "apiVersion: v1\nkind: Config\ncurrent-context: gone\n").unwrap();
    let catalog = Catalog::from_paths(&[path]);
    assert_eq!(catalog.current_context(), Some("gone"));
    assert!(catalog.current().is_none());
    assert!(catalog.is_empty());
}

#[test]
fn connection_state_is_tracked_per_context() {
    let mut catalog = Catalog::from_paths(&[fixture("first.yaml")]);
    assert!(catalog.set_state("alpha", ConnectionState::Connecting));
    assert_eq!(catalog.get("alpha").unwrap().state, ConnectionState::Connecting);
    assert!(catalog.set_state("alpha", ConnectionState::Connected { version: "v1.34.1".into() }));
    assert!(catalog.get("alpha").unwrap().state.is_connected());
    assert_eq!(catalog.get("shared").unwrap().state, ConnectionState::Disconnected);
    assert!(!catalog.set_state("nope", ConnectionState::Connecting));

    // Reloading the files keeps the state of contexts that still exist.
    let mut reloaded = Catalog::from_paths(&[fixture("first.yaml"), fixture("second.yaml")]);
    reloaded.carry_states_from(&catalog);
    assert!(reloaded.get("alpha").unwrap().state.is_connected());
    assert_eq!(reloaded.get("beta").unwrap().state, ConnectionState::Disconnected);
}

#[test]
fn debug_output_holds_no_credentials() {
    let paths = [fixture("first.yaml"), fixture("second.yaml")];
    let loaded = format!("{:?}", kubeconfig::load(&paths));
    let catalog = format!("{:?}", Catalog::from_paths(&paths));
    for text in [loaded, catalog] {
        assert!(!text.contains("placeholder-token"), "{text}");
    }
}
