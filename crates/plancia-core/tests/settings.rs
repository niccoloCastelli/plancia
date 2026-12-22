//! The settings file and the kubeconfig files added through it.

use std::path::{Path, PathBuf};

use plancia_core::settings::{self, Loaded};
use plancia_core::{Catalog, Favourite, Settings, ThemeChoice, TitleBar};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

#[test]
fn settings_path_follows_xdg() {
    let home = Path::new("/home/someone");
    assert_eq!(
        settings::path_from(Some(Path::new("/custom/config")), Some(home)),
        Some(PathBuf::from("/custom/config/plancia/settings.toml"))
    );
    let fallback = Some(PathBuf::from("/home/someone/.config/plancia/settings.toml"));
    assert_eq!(settings::path_from(None, Some(home)), fallback);
    assert_eq!(settings::path_from(Some(Path::new("")), Some(home)), fallback);
    assert_eq!(settings::path_from(Some(Path::new("relative/dir")), Some(home)), fallback, "XDG wants absolute paths");
    assert_eq!(settings::path_from(None, None), None);
}

#[test]
fn a_missing_file_gives_defaults_without_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = Settings::load(&dir.path().join("plancia/settings.toml"));
    assert_eq!(loaded, Loaded::default());
    assert_eq!(loaded.settings.theme, ThemeChoice::System);
    assert_eq!(loaded.settings.title_bar, TitleBar::Auto);
    assert!(loaded.settings.kubeconfigs.is_empty() && loaded.settings.favourites.is_empty());
}

#[test]
fn settings_round_trip_through_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deep/er/plancia/settings.toml");
    let mut settings = Settings { theme: ThemeChoice::Dark, title_bar: TitleBar::System, ..Settings::default() };
    assert!(settings.add_kubeconfig(PathBuf::from("/clusters/dev.yaml")));
    assert!(settings.add_kubeconfig(PathBuf::from("/clusters/lab config.yaml")));
    assert!(settings.toggle_favourite(Path::new("/clusters/dev.yaml"), "dev"));
    settings.save(&path).expect("save creates the folders");

    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    assert_eq!(loaded.settings, settings);

    // Saving again replaces the file and leaves no temporary file behind.
    settings.theme = ThemeChoice::Light;
    settings.save(&path).unwrap();
    assert_eq!(Settings::load(&path).settings.theme, ThemeChoice::Light);
    let names: Vec<String> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["settings.toml"]);
}

#[test]
fn the_file_is_plain_toml_without_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let mut settings = Settings::default();
    settings.add_kubeconfig(fixture("first.yaml"));
    settings.toggle_favourite(&fixture("first.yaml"), "alpha");
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("theme = \"system\""), "{text}");
    assert!(text.contains("title-bar = \"auto\""), "{text}");
    assert!(text.contains("first.yaml"), "{text}");
    assert!(text.contains("context = \"alpha\""), "{text}");
    assert!(!text.contains("placeholder-token"), "the kubeconfig is referenced, not copied: {text}");
}

#[test]
fn missing_and_unknown_fields_are_tolerated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        "theme = \"dark\"\nfrom-a-newer-version = 3\n\n[[favourites]]\nkubeconfig = \"/k/a.yaml\"\ncontext = \"a\"\nnote = \"x\"\n\n[future]\nkey = true\n",
    )
    .unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    assert_eq!(loaded.settings.theme, ThemeChoice::Dark);
    assert_eq!(loaded.settings.title_bar, TitleBar::Auto);
    assert!(loaded.settings.kubeconfigs.is_empty());
    assert_eq!(loaded.settings.favourites, [Favourite { kubeconfig: "/k/a.yaml".into(), context: "a".into() }]);

    std::fs::write(&path, "").unwrap();
    assert_eq!(Settings::load(&path), Loaded::default(), "an empty file is the defaults");
}

#[test]
fn an_invalid_file_gives_defaults_a_warning_and_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    for bad in ["theme = [not toml", "theme = \"purple\"\n", "kubeconfigs = 7\n"] {
        std::fs::write(&path, bad).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.settings, Settings::default(), "{bad}");
        let warning = loaded.warning.expect("a warning");
        assert!(warning.contains("is not valid"), "{warning}");
        assert_eq!(std::fs::read_to_string(dir.path().join("settings.toml.invalid")).unwrap(), bad);
    }
}

#[test]
fn kubeconfig_list_has_no_duplicates() {
    let mut settings = Settings::default();
    assert!(settings.add_kubeconfig("/a.yaml".into()));
    assert!(!settings.add_kubeconfig("/a.yaml".into()));
    assert!(!settings.add_kubeconfig(PathBuf::new()));
    assert!(settings.add_kubeconfig("/b.yaml".into()));
    assert_eq!(settings.kubeconfigs, [PathBuf::from("/a.yaml"), PathBuf::from("/b.yaml")]);
    assert!(settings.remove_kubeconfig(Path::new("/a.yaml")));
    assert!(!settings.remove_kubeconfig(Path::new("/a.yaml")));
    assert_eq!(settings.kubeconfigs, [PathBuf::from("/b.yaml")]);
}

#[test]
fn favourites_are_keyed_by_file_and_context() {
    let mut settings = Settings::default();
    let (one, two) = (Path::new("/k/one.yaml"), Path::new("/k/two.yaml"));
    assert!(settings.toggle_favourite(one, "dev"));
    assert!(settings.is_favourite(one, "dev"));
    assert!(!settings.is_favourite(two, "dev"), "the same context name in another file is another cluster");
    assert!(!settings.is_favourite(one, "prod"));
    assert!(settings.toggle_favourite(two, "dev"));
    assert_eq!(settings.favourites.len(), 2);
    assert!(!settings.toggle_favourite(one, "dev"));
    assert!(!settings.is_favourite(one, "dev"));
    assert!(settings.is_favourite(two, "dev"));

    // Removing a kubeconfig keeps its favourites for when it comes back.
    settings.add_kubeconfig(two.to_path_buf());
    settings.remove_kubeconfig(two);
    assert!(settings.is_favourite(two, "dev"));
}

#[test]
fn added_kubeconfigs_join_the_catalog_after_the_defaults() {
    let catalog = Catalog::from_sources(&[fixture("first.yaml")], &[fixture("closed-port.yaml")]);
    assert!(catalog.warnings().is_empty(), "{:?}", catalog.warnings());
    let names: Vec<&str> = catalog.entries().iter().map(|e| e.context.as_str()).collect();
    assert_eq!(names, ["alpha", "shared", "closed"]);
    assert_eq!(catalog.get("closed").unwrap().source, fixture("closed-port.yaml"));
    assert_eq!(catalog.current_context(), Some("alpha"), "a default file keeps the current context");
    assert_eq!(catalog.files(), [fixture("first.yaml"), fixture("closed-port.yaml")]);

    // Listing a default file again as an extra changes nothing.
    let same = Catalog::from_sources(&[fixture("first.yaml")], &[fixture("first.yaml")]);
    assert!(same.warnings().is_empty());
    assert_eq!(same.entries().len(), 2);
}

#[test]
fn a_missing_or_broken_added_kubeconfig_is_a_warning() {
    let catalog = Catalog::from_sources(&[fixture("first.yaml")], &[fixture("gone.yaml"), fixture("broken.yaml")]);
    assert_eq!(catalog.entries().len(), 2, "the rest still loads");
    let warnings = catalog.warnings();
    assert_eq!(warnings.len(), 2);
    assert_eq!(warnings[0].path, fixture("gone.yaml"));
    assert_eq!(warnings[0].message, "the file does not exist");
    assert_eq!(warnings[1].path, fixture("broken.yaml"));

    // A default path that does not exist stays silent, as before.
    let quiet = Catalog::from_sources(&[fixture("gone.yaml"), fixture("first.yaml")], &[]);
    assert!(quiet.warnings().is_empty());
}

#[test]
fn contexts_hidden_by_an_earlier_file_are_named() {
    // second.yaml defines `shared` too; first.yaml wins and says so.
    let catalog = Catalog::from_sources(&[fixture("first.yaml")], &[fixture("second.yaml")]);
    let names: Vec<&str> = catalog.entries().iter().map(|e| e.context.as_str()).collect();
    assert_eq!(names, ["alpha", "shared", "beta", "orphan"]);
    assert_eq!(catalog.get("shared").unwrap().source, fixture("first.yaml"));
    assert_eq!(catalog.warnings().len(), 1);
    assert_eq!(catalog.warnings()[0].path, fixture("second.yaml"));
    assert_eq!(
        catalog.warnings()[0].message,
        "not shown, because an earlier kubeconfig already has a context of the same name: shared"
    );

    // Between default files the same overlap is ordinary and not reported.
    let defaults = Catalog::from_sources(&[fixture("first.yaml"), fixture("second.yaml")], &[]);
    assert!(defaults.warnings().is_empty());
}

#[test]
fn open_sidebar_groups_are_remembered() {
    let mut settings = Settings::default();
    assert_eq!(settings.sidebar_open, ["workloads"], "a first start opens Workloads");
    assert!(settings.set_sidebar_open("network", true));
    assert!(!settings.set_sidebar_open("network", true), "already open");
    assert!(settings.set_sidebar_open("workloads", false));
    assert!(!settings.set_sidebar_open("storage", false), "already closed");
    assert!(settings.is_sidebar_open("network") && !settings.is_sidebar_open("workloads"));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("sidebar-open = [\"network\"]"));
    assert_eq!(Settings::load(&path).settings.sidebar_open, ["network"]);

    // Every group closed is kept as such; a file without the field gets the default.
    settings.set_sidebar_open("network", false);
    settings.save(&path).unwrap();
    assert!(Settings::load(&path).settings.sidebar_open.is_empty());
    std::fs::write(&path, "theme = \"dark\"\n").unwrap();
    assert_eq!(Settings::load(&path).settings.sidebar_open, ["workloads"]);
}

#[test]
fn the_zoom_is_remembered() {
    let mut settings = Settings::default();
    assert_eq!(settings.zoom, 100);
    settings.zoom = 125;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("zoom = 125"), "{text}");
    assert_eq!(Settings::load(&path).settings.zoom, 125);
    // A file from before the zoom existed gets the normal size.
    std::fs::write(&path, "theme = \"light\"\n").unwrap();
    assert_eq!(Settings::load(&path).settings.zoom, 100);
}

#[test]
fn the_dock_height_is_remembered() {
    let mut settings = Settings::default();
    assert_eq!(settings.dock_height, 280);
    settings.dock_height = 412;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("dock-height = 412"), "{text}");
    assert_eq!(Settings::load(&path).settings.dock_height, 412);
    // A file from before the dock existed gets the default.
    std::fs::write(&path, "theme = \"light\"\n").unwrap();
    assert_eq!(Settings::load(&path).settings.dock_height, 280);
}

#[test]
fn the_number_of_automation_runs_at_a_time_is_remembered() {
    let mut settings = Settings::default();
    assert_eq!(settings.automation_runs, 4);
    settings.automation_runs = 8;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("automation-runs = 8"), "{text}");
    assert_eq!(Settings::load(&path).settings.automation_runs, 8);
    // A file from before the setting existed gets the default.
    std::fs::write(&path, "theme = \"light\"\n").unwrap();
    assert_eq!(Settings::load(&path).settings.automation_runs, 4);
}

#[test]
fn sidebar_width_and_collapse_are_remembered() {
    let mut settings = Settings::default();
    assert_eq!((settings.sidebar_width, settings.sidebar_collapsed), (208, false));
    settings.sidebar_width = 300;
    settings.sidebar_collapsed = true;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("sidebar-width = 300") && text.contains("sidebar-collapsed = true"), "{text}");
    let loaded = Settings::load(&path).settings;
    assert_eq!((loaded.sidebar_width, loaded.sidebar_collapsed), (300, true));
    // A file from before these settings existed gets the defaults.
    std::fs::write(&path, "theme = \"light\"\n").unwrap();
    let old = Settings::load(&path).settings;
    assert_eq!((old.sidebar_width, old.sidebar_collapsed), (208, false));
}

#[test]
fn clusters_are_named_in_the_settings_by_file_and_context() {
    let file = Path::new("/home/someone/.kube/config");
    let mut settings = Settings::default();
    assert_eq!(settings.cluster_name(file, "dev"), None);
    assert!(settings.set_cluster_names(file, "dev", "  Development ", " dv1 "));
    assert_eq!(settings.cluster_name(file, "dev"), Some("Development"));
    assert_eq!(settings.cluster_short(file, "dev"), Some("dv"), "two letters at most");
    assert!(!settings.set_cluster_names(file, "dev", "Development", "dv"), "nothing changed");
    // The same context in another file is another cluster.
    assert_eq!(settings.cluster_name(Path::new("/other/config"), "dev"), None);

    // A name equal to the context is no name; a short name can stand alone.
    assert!(settings.set_cluster_names(file, "prod", "prod", "P"));
    assert_eq!(settings.cluster_name(file, "prod"), None);
    assert_eq!(settings.cluster_short(file, "prod"), Some("P"));
    // Renaming keeps the place in the file.
    assert!(settings.set_cluster_names(file, "dev", "Dev", ""));
    assert_eq!(settings.clusters[0].context, "dev");
    assert_eq!(settings.cluster_short(file, "dev"), None);

    // The names survive the file, and empty names leave nothing behind.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    assert_eq!(Settings::load(&path).settings, settings);
    assert!(settings.set_cluster_names(file, "dev", "", " "));
    assert!(settings.set_cluster_names(file, "prod", "", ""));
    assert!(settings.clusters.is_empty());
    settings.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("clusters"));
}

#[test]
fn clusters_can_be_hidden_and_shown_again() {
    let file = fixture("first.yaml");
    let mut settings = Settings::default();
    let mut catalog = Catalog::from_paths(std::slice::from_ref(&file));
    let all: Vec<String> = catalog.entries().iter().map(|e| e.context.clone()).collect();
    assert!(all.len() > 1, "the fixture has several contexts");
    let gone = all[0].clone();

    assert!(settings.set_hidden(&file, &gone, true));
    assert!(!settings.set_hidden(&file, &gone, true), "already hidden");
    assert!(settings.is_hidden(&file, &gone));
    catalog.retain(|entry| !settings.is_hidden(&entry.source, &entry.context));
    assert!(catalog.get(&gone).is_none());
    assert_eq!(catalog.entries().len(), all.len() - 1);

    // The list is in the file, and the kubeconfig is as it was.
    let before = std::fs::read(&file).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    assert_eq!(Settings::load(&path).settings.hidden, settings.hidden);
    assert_eq!(std::fs::read(&file).unwrap(), before);

    assert!(settings.set_hidden(&file, &gone, false));
    assert!(!settings.set_hidden(&file, &gone, false));
    let catalog = Catalog::from_paths(std::slice::from_ref(&file));
    assert!(catalog.get(&gone).is_some());
}

#[test]
fn the_arranged_order_comes_first_and_new_clusters_follow() {
    let file = Path::new("/home/someone/.kube/config");
    let key = |context: &str| Favourite { kubeconfig: file.to_path_buf(), context: context.to_string() };
    let mut settings = Settings::default();
    let contexts = || vec!["a", "b", "c", "d"];
    let arranged = |settings: &Settings| settings.arranged(contexts(), |context| (file, *context));
    assert_eq!(arranged(&settings), ["a", "b", "c", "d"], "kubeconfig order until arranged");

    assert!(settings.set_cluster_order(vec![key("c"), key("a")]));
    assert!(!settings.set_cluster_order(vec![key("c"), key("a")]));
    assert_eq!(settings.cluster_rank(file, "a"), Some(1));
    assert_eq!(arranged(&settings), ["c", "a", "b", "d"]);

    // A cluster that left the kubeconfig keeps its place for when it returns.
    assert!(settings.set_cluster_order(vec![key("gone"), key("d"), key("b")]));
    assert_eq!(arranged(&settings), ["d", "b", "a", "c"]);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("cluster-order"));
    assert_eq!(Settings::load(&path).settings.cluster_order, settings.cluster_order);
}

#[test]
fn where_prometheus_is_is_kept_for_each_cluster() {
    let file = Path::new("/home/someone/.kube/config");
    let mut settings = Settings::default();
    assert_eq!(settings.prometheus_of(file, "lab"), "", "not said: Plancia looks for it");
    assert!(settings.set_prometheus(file, "lab", " monitoring/prometheus:9090 "));
    assert!(!settings.set_prometheus(file, "lab", "monitoring/prometheus:9090"));
    assert!(settings.set_prometheus(file, "prod", "off"));
    assert_eq!(settings.prometheus_of(file, "lab"), "monitoring/prometheus:9090");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    assert_eq!(Settings::load(&path).settings.prometheus, settings.prometheus);

    // Emptied, it is forgotten, and nothing of it stays in the file.
    assert!(settings.set_prometheus(file, "lab", ""));
    assert!(settings.set_prometheus(file, "prod", " "));
    settings.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("prometheus"));
}

#[test]
fn the_login_of_a_prometheus_is_kept_apart_for_its_owner_alone() {
    use plancia_core::Logins;
    use plancia_core::prometheus::{Login, Secret};
    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("plancia/settings.toml");
    let path = Logins::path_beside(&settings_path);
    assert_eq!(path, dir.path().join("plancia/logins.toml"));
    let file = Path::new("/home/ada/.kube/config");

    // Nothing kept, nothing written.
    let (mut logins, warning) = Logins::load(&path);
    assert_eq!((logins.clone(), warning), (Logins::default(), None));
    assert_eq!(logins.prometheus_of(file, "lab"), Login::None);
    assert!(!logins.set_prometheus(file, "lab", Login::None));
    logins.save(&path).unwrap();
    assert!(!path.exists());

    let basic = Login::Basic { username: "ada".into(), password: Secret::new("s3cret \"quoted\"") };
    let bearer = Login::Bearer { token: Secret::new("tok-123") };
    assert!(logins.set_prometheus(file, "lab", basic.clone()));
    assert!(!logins.set_prometheus(file, "lab", basic.clone()));
    assert!(logins.set_prometheus(file, "prod", bearer.clone()));
    logins.save(&path).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let (read, warning) = Logins::load(&path);
    assert_eq!((read.prometheus_of(file, "lab"), read.prometheus_of(file, "prod"), warning), (basic, bearer, None));

    // The settings file never holds them.
    let mut settings = Settings::default();
    settings.set_prometheus(file, "lab", "https://prometheus.example");
    settings.save(&settings_path).unwrap();
    let text = std::fs::read_to_string(&settings_path).unwrap();
    assert!(!text.contains("s3cret") && !text.contains("ada\""), "{text}");

    // A file that is not valid: no login, and a warning that quotes nothing of it.
    std::fs::write(&path, "[[prometheus]]\npassword = \"hunter2\nkind = ").unwrap();
    let (read, warning) = Logins::load(&path);
    assert_eq!(read, Logins::default());
    assert!(warning.as_deref().is_some_and(|said| said.contains("not valid") && !said.contains("hunter2")));

    // The last login gone, the file goes too.
    assert!(logins.set_prometheus(file, "lab", Login::None));
    assert!(logins.set_prometheus(file, "prod", Login::Bearer { token: Secret::new(" ") }));
    logins.save(&path).unwrap();
    assert!(!path.exists());
}

#[test]
fn port_forwards_are_kept_for_each_cluster() {
    use plancia_core::SavedForward;
    use plancia_core::forward::{Scheme, Target};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");
    let (file, other) = (Path::new("/clusters/dev.yaml"), Path::new("/clusters/lab.yaml"));
    let mut settings = Settings::default();
    assert!(settings.forwards_of(file, "dev").is_empty());

    let web = SavedForward {
        local: Some(8080),
        label: "Shop front".to_string(),
        ..SavedForward::new(Target::service("shop", "web"), 80, "http")
    };
    let admin = SavedForward { autostart: false, ..SavedForward::new(Target::pod("shop", "admin-0"), 8443, "") };
    assert_eq!(admin.scheme, Scheme::Https, "the scheme follows the port");
    assert!(settings.set_forwards(file, "dev", vec![web.clone(), admin.clone()]));
    assert!(!settings.set_forwards(file, "dev", vec![web.clone(), admin.clone()]), "nothing changed");
    // The same context name in another file is another cluster.
    assert!(settings.forwards_of(other, "dev").is_empty());

    settings.save(&path).unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    assert_eq!(loaded.settings, settings);
    assert_eq!(loaded.settings.forwards_of(file, "dev"), [web.clone(), admin]);

    // Forgetting the last one forgets the cluster's entry.
    assert!(settings.set_forwards(file, "dev", vec![web]));
    assert!(settings.set_forwards(file, "dev", Vec::new()));
    assert!(settings.port_forwards.is_empty());
    assert!(!settings.set_forwards(file, "dev", Vec::new()));
    settings.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("port-forwards"));
}

#[test]
fn settings_of_older_versions_load_without_port_forwards() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    // What 1.0 wrote: no `port-forwards` at all.
    let old = "theme = \"dark\"\ntitle-bar = \"auto\"\nsidebar-open = [\"workloads\"]\nsidebar-width = 208\n\
               sidebar-collapsed = false\ndock-height = 280\nzoom = 100\nautomation-runs = 4\nclose-to-tray = true\n\
               kubeconfigs = []\nfavourites = []\n\n[[namespaces]]\nkubeconfig = \"/clusters/dev.yaml\"\n\
               context = \"dev\"\nchosen = [\"shop\"]\n";
    std::fs::write(&path, old).unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    assert_eq!(loaded.settings.theme, ThemeChoice::Dark);
    assert!(loaded.settings.port_forwards.is_empty());
    assert_eq!(loaded.settings.namespaces_of(Path::new("/clusters/dev.yaml"), "dev"), ["shop"]);

    // A forward written by hand with only what is needed takes the
    // defaults for the rest: a pod, any free local port, HTTP, autostart.
    let minimal = format!(
        "{old}\n[[port-forwards]]\nkubeconfig = \"/clusters/dev.yaml\"\ncontext = \"dev\"\n\n\
         [[port-forwards.forwards]]\nnamespace = \"shop\"\nname = \"web-0\"\nport = 8080\n"
    );
    std::fs::write(&path, minimal).unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    let kept = loaded.settings.forwards_of(Path::new("/clusters/dev.yaml"), "dev");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].target, plancia_core::forward::Target::pod("shop", "web-0"));
    assert_eq!((kept[0].port, kept[0].local, kept[0].autostart), (8080, None, true));
    assert_eq!(kept[0].scheme, plancia_core::forward::Scheme::Http);
}

#[test]
fn a_cluster_is_protected_or_read_only_and_the_file_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");
    let (file, other) = (Path::new("/clusters/prod.yaml"), Path::new("/clusters/dev.yaml"));
    let mut settings = Settings::default();
    assert!(!settings.is_protected(file, "prod") && !settings.is_read_only(file, "prod"));
    assert!(!settings.set_guard(file, "prod", false, false), "neither is what it was");

    assert!(settings.set_guard(file, "prod", true, false));
    assert!(!settings.set_guard(file, "prod", true, false), "nothing changed");
    assert!(settings.is_protected(file, "prod") && !settings.is_read_only(file, "prod"));
    // The pair of file and context is the cluster: the same context of
    // another file is another cluster.
    assert!(!settings.is_protected(other, "prod") && !settings.is_protected(file, "dev"));

    assert!(settings.set_guard(other, "dev", false, true));
    assert!(settings.is_read_only(other, "dev") && !settings.is_protected(other, "dev"));
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[[guards]]") && text.contains("protected = true") && text.contains("read-only = true"));
    assert!(!text.contains("protected = false") && !text.contains("read-only = false"), "{text}");
    assert_eq!(Settings::load(&path).settings, settings);

    // Neither any more: the cluster leaves the file.
    assert!(settings.set_guard(file, "prod", false, false));
    assert!(settings.set_guard(other, "dev", false, false));
    assert!(settings.guards.is_empty());
    settings.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("guards"));
}

#[test]
fn a_settings_file_from_before_protection_reads_as_unprotected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "theme = \"dark\"\n").unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    assert!(loaded.settings.guards.is_empty());
}

#[test]
fn log_highlights_and_saved_searches_are_remembered() {
    use plancia_core::{Colour, FieldFilter, Highlight, SavedSearch};
    let mut settings = Settings::default();
    assert!(settings.log_highlights.is_empty() && settings.log_searches.is_empty());
    settings.log_highlights = vec![
        Highlight { pattern: "error".into(), colour: Colour::Red, line: true },
        Highlight { pattern: "/\\d{3}/".into(), colour: Colour::Blue, line: false },
    ];
    let filter = FieldFilter { field: "level".into(), value: "warn".into() };
    let slow = SavedSearch { name: "Slow".into(), text: "took".into(), filters: vec![filter.clone()] };
    assert!(settings.save_log_search(slow.clone()));
    assert!(!settings.save_log_search(slow.clone()), "the same again changes nothing");
    assert!(settings.save_log_search(SavedSearch {
        name: " Refused ".into(),
        text: "/refused/".into(),
        filters: vec![]
    }));
    // A search without a name, or that looks for nothing, is not kept.
    assert!(!settings.save_log_search(SavedSearch { name: "  ".into(), text: "x".into(), filters: vec![] }));
    assert!(!settings.save_log_search(SavedSearch { name: "Empty".into(), ..Default::default() }));
    // The same name again replaces the search where it is.
    assert!(settings.save_log_search(SavedSearch { name: "Slow".into(), text: "slow".into(), filters: vec![] }));
    let names: Vec<&str> = settings.log_searches.iter().map(|search| search.name.as_str()).collect();
    assert_eq!(names, ["Slow", "Refused"]);
    assert_eq!(settings.log_searches[0].text, "slow");
    assert!(settings.save_log_search(slow.clone()));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    for part in [
        "[[log-highlights]]",
        "pattern = \"error\"",
        "colour = \"red\"",
        "whole-line = true",
        "[[log-searches]]",
        "name = \"Slow\"",
        "field = \"level\"",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    let read = Settings::load(&path).settings;
    assert_eq!(read, settings);
    assert_eq!(read.log_searches[0], slow);

    assert!(settings.remove_log_search("Slow") && !settings.remove_log_search("Slow"));
    assert_eq!(settings.log_searches.len(), 1);
    // A file from before the log features has neither; a rule with only
    // a pattern is yellow and marks the text it finds.
    std::fs::write(&path, "theme = \"light\"\n\n[[log-highlights]]\npattern = \"oom\"\n").unwrap();
    let read = Settings::load(&path).settings;
    assert_eq!(read.log_highlights, [Highlight { pattern: "oom".into(), colour: Colour::Yellow, line: false }]);
    assert!(read.log_searches.is_empty());
}

#[test]
fn the_order_of_the_columns_is_remembered_and_old_files_still_load() {
    use plancia_core::ColumnSettings;
    use plancia_core::settings::arranged_columns;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");

    // A file written before columns could be moved: widths and hidden
    // columns, no order. It loads as it always did.
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "[columns.pods]\nhidden = [\"IP\"]\n\n[columns.pods.widths]\nNode = 140\n").unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    let mut settings = loaded.settings;
    let pods = settings.columns["pods"].clone();
    assert_eq!((pods.hidden.as_slice(), pods.widths["Node"]), (["IP".to_string()].as_slice(), 140));
    assert!(pods.order.is_empty(), "the order the kind comes with");

    // An order is written beside them and read back.
    let order: Vec<String> = ["Status", "Namespace", "Ready"].map(String::from).to_vec();
    assert!(settings.set_columns("pods", ColumnSettings { order: order.clone(), ..pods.clone() }));
    assert!(!settings.set_columns("pods", ColumnSettings { order: order.clone(), ..pods.clone() }), "nothing changed");
    // An order alone is a layout worth keeping.
    assert!(settings.set_columns("nodes", ColumnSettings { order: vec!["Age".into()], ..ColumnSettings::default() }));
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[columns.pods]") && text.contains("order = [") && text.contains("\"Status\","), "{text}");
    let again = Settings::load(&path);
    assert_eq!(again.warning, None);
    assert_eq!(again.settings, settings);
    assert_eq!(again.settings.columns["pods"].order, order);
    assert_eq!(again.settings.columns["pods"].widths["Node"], 140);

    // Back to nothing set: the kind is forgotten, and so is its section.
    assert!(settings.set_columns("nodes", ColumnSettings::default()));
    assert!(!settings.columns.contains_key("nodes"));

    // Applying an order: the name stays first whatever the order says, a
    // column it does not name follows the one before it in the kind's
    // own order, and a name that is no column is passed over.
    let titles = ["Name", "Namespace", "Ready", "Status", "Restarts", "Age"];
    assert_eq!(arranged_columns(&titles, &[]), [0, 1, 2, 3, 4, 5]);
    assert_eq!(arranged_columns(&titles, &order), [0, 3, 4, 5, 1, 2]);
    let odd: Vec<String> = ["Age", "Name", "Gone", "Ready", "Age"].map(String::from).to_vec();
    assert_eq!(arranged_columns(&titles, &odd), [0, 1, 5, 2, 3, 4]);
    assert_eq!(arranged_columns(&[], &order), Vec::<usize>::new());
}

#[test]
fn saved_views_are_kept_for_a_cluster_or_for_every_cluster() {
    use plancia_core::{ColumnSettings, SavedSort, SavedView};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");
    let (dev, lab) = (Path::new("/clusters/dev.yaml"), Path::new("/clusters/lab.yaml"));
    let crashing = SavedView {
        name: "Crashing".into(),
        kind: "pods".into(),
        namespaces: vec!["shop".into(), "billing".into()],
        filter: "CrashLoop".into(),
        columns: ColumnSettings {
            hidden: vec!["IP".into()],
            widths: [("Node".to_string(), 140)].into(),
            order: vec!["Status".into(), "Restarts".into()],
        },
        sort: Some(SavedSort { column: "Restarts".into(), descending: true }),
    };
    let plain = SavedView { name: "Everything".into(), kind: "deployments.apps".into(), ..SavedView::default() };

    let mut settings = Settings::default();
    assert!(settings.save_view(Some((dev, "dev")), crashing.clone()));
    assert!(!settings.save_view(Some((dev, "dev")), crashing.clone()), "nothing changed");
    assert!(settings.save_view(None, plain.clone()));
    assert!(!settings.save_view(None, SavedView { name: "  ".into(), ..plain.clone() }), "a view needs a name");
    // A cluster has its own views, then those of every cluster.
    assert_eq!(settings.views_of(dev, "dev"), [(false, &crashing), (true, &plain)]);
    assert_eq!(settings.views_of(lab, "lab"), [(true, &plain)]);
    assert_eq!(settings.views_of(dev, "other"), [(true, &plain)], "the context is part of what a cluster is");

    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[[views]]") && text.contains("[[cluster-views]]"), "{text}");
    let read = Settings::load(&path);
    assert_eq!(read.warning, None);
    assert_eq!(read.settings, settings);
    assert_eq!(read.settings.view(Some((dev, "dev")), "pods", "Crashing"), Some(&crashing));

    // Saving under the same kind and name replaces the view where it is.
    let wider = SavedView { filter: "Error".into(), ..crashing.clone() };
    assert!(settings.save_view(Some((dev, "dev")), wider.clone()));
    assert_eq!(settings.views_of(dev, "dev")[0], (false, &wider));
    // The same name for another kind is another view.
    assert!(settings.save_view(Some((dev, "dev")), SavedView { kind: "services".into(), ..wider.clone() }));
    assert_eq!(settings.views_of(dev, "dev").len(), 3);

    // Renaming: not onto nothing, not onto a name the kind already has.
    assert!(!settings.rename_view(Some((dev, "dev")), "pods", "Crashing", "  "));
    assert!(!settings.rename_view(Some((dev, "dev")), "pods", "Missing", "New"));
    assert!(settings.rename_view(Some((dev, "dev")), "pods", "Crashing", " Broken "));
    assert!(settings.view(Some((dev, "dev")), "pods", "Broken").is_some());
    assert!(settings.view(Some((dev, "dev")), "pods", "Crashing").is_none());

    // To every cluster and back.
    assert!(settings.move_view(dev, "dev", "pods", "Broken", true));
    assert_eq!(settings.views_of(lab, "lab").len(), 2, "the other cluster has it now");
    assert!(!settings.move_view(dev, "dev", "pods", "Broken", true), "it is no longer the cluster's");
    assert!(settings.move_view(lab, "lab", "pods", "Broken", false), "any cluster can take it for itself");
    assert_eq!(settings.views_of(dev, "dev").iter().filter(|(_, view)| view.name == "Broken").count(), 0);
    // Where a view of that kind and name already is, nothing moves.
    assert!(settings.save_view(None, SavedView { name: "Broken".into(), kind: "pods".into(), ..SavedView::default() }));
    assert!(!settings.move_view(lab, "lab", "pods", "Broken", true));

    // Removing the last view of a cluster forgets the cluster's entry.
    assert!(settings.remove_view(Some((lab, "lab")), "pods", "Broken"));
    assert!(!settings.remove_view(Some((lab, "lab")), "pods", "Broken"));
    assert!(settings.cluster_views.iter().all(|cluster| cluster.context != "lab"));
    assert!(
        settings.remove_view(None, "pods", "Broken") && settings.remove_view(None, "deployments.apps", "Everything")
    );
    assert!(settings.views.is_empty());
}

#[test]
fn pinned_objects_are_kept_for_each_cluster() {
    use plancia_core::Pin;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");
    let (dev, lab) = (Path::new("/clusters/dev.yaml"), Path::new("/clusters/lab.yaml"));
    let web = Pin::new("apps", "v1", "Deployment", Some("shop"), "web");
    let node = Pin::new("", "v1", "Node", None, "node-1");
    let release = Pin::release("shop", "web");

    let mut settings = Settings::default();
    assert!(settings.pin(dev, "dev", web.clone()));
    assert!(!settings.pin(dev, "dev", web.clone()), "it was pinned");
    assert!(settings.pin(dev, "dev", node.clone()));
    assert!(settings.pin(lab, "lab", release.clone()));
    assert_eq!(settings.pins_of(dev, "dev"), [web.clone(), node.clone()], "in the order they were pinned");
    assert!(settings.is_pinned(dev, "dev", &web) && !settings.is_pinned(lab, "lab", &web));
    // The same object served in another version is still the pinned one.
    assert!(settings.is_pinned(dev, "dev", &Pin::new("apps", "v2", "Deployment", Some("shop"), "web")));
    // A release called like a Deployment is another thing.
    assert!(!settings.is_pinned(dev, "dev", &release));

    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[[pins]]") && text.contains("[[pins.pins]]"), "{text}");
    // The core group and a missing namespace are simply not written.
    assert!(!text.contains("group = \"\"") && !text.contains("namespace = \"\""), "{text}");
    let read = Settings::load(&path);
    assert_eq!(read.warning, None);
    assert_eq!(read.settings, settings);

    assert!(settings.unpin(dev, "dev", &web) && !settings.unpin(dev, "dev", &web));
    assert_eq!(settings.pins_of(dev, "dev"), std::slice::from_ref(&node));
    assert!(settings.unpin(dev, "dev", &node));
    assert!(settings.pins.iter().all(|cluster| cluster.context != "dev"), "a cluster without pins has no entry");
    assert_eq!(settings.pins_of(lab, "lab"), [release]);
}

#[test]
fn settings_of_older_versions_load_without_views_and_pins() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // What 1.1.0 wrote: no views, no pins.
    std::fs::write(&path, "theme = \"dark\"\nzoom = 110\n\n[columns.pods]\nhidden = [\"IP\"]\n").unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    assert!(loaded.settings.views.is_empty() && loaded.settings.cluster_views.is_empty());
    assert!(loaded.settings.pins.is_empty());
    assert_eq!(loaded.settings.zoom, 110);
    // Writing it back adds none of the new sections.
    loaded.settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("views") && !text.contains("pins"), "{text}");

    // A view or a pin with only what it must have reads with the rest
    // at its defaults: all namespaces, no filter, the kind's own columns.
    let hand = "[[views]]\nname = \"All\"\nkind = \"pods\"\n\n[[cluster-views]]\nkubeconfig = \"/k\"\ncontext = \"dev\"\n\n\
                [[pins]]\nkubeconfig = \"/k\"\ncontext = \"dev\"\n\n[[pins.pins]]\nversion = \"v1\"\nkind = \"Node\"\nname = \"n1\"\n";
    std::fs::write(&path, hand).unwrap();
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    let view = &loaded.settings.views[0];
    assert!(view.namespaces.is_empty() && view.filter.is_empty() && view.columns.is_empty() && view.sort.is_none());
    assert!(loaded.settings.views_of(Path::new("/k"), "dev").len() == 1, "a cluster's empty entry holds no view");
    let pin = &loaded.settings.pins_of(Path::new("/k"), "dev")[0];
    assert_eq!((pin.group.as_str(), pin.namespace.as_deref(), pin.name.as_str()), ("", None, "n1"));
}

#[test]
fn the_widths_of_the_other_tables_are_kept_by_table_and_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plancia/settings.toml");
    let mut settings = Settings::default();
    let widths: std::collections::BTreeMap<String, u16> = [("Version".to_string(), 148)].into();
    assert!(settings.set_table_widths("helm-releases", widths.clone()));
    assert!(!settings.set_table_widths("helm-releases", widths.clone()), "nothing changed");
    assert!(!settings.set_table_widths("clusters", Default::default()), "nothing to forget");
    settings.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[table-widths.helm-releases]") && text.contains("Version = 148"), "{text}");
    let again = Settings::load(&path);
    assert_eq!(again.warning, None);
    assert_eq!(again.settings.table_widths["helm-releases"], widths);
    // No width left: the table is forgotten.
    assert!(settings.set_table_widths("helm-releases", Default::default()));
    assert!(settings.table_widths.is_empty());
}
