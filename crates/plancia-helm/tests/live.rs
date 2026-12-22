//! Helm against a real cluster and the real `helm` command. Runs only when
//! `PLANCIA_LIVE_CONTEXT` names a context of the kubeconfig in
//! `KUBECONFIG` (one file) and `helm` is installed; it installs, upgrades,
//! rolls back and uninstalls a release of its own in `default`, so point
//! it at a throwaway cluster.

use std::path::PathBuf;
use std::process::Command;

use plancia_core::{Catalog, ClusterSession, ConnectOptions, ObjKey, ResourceKind};
use plancia_helm::cli::{self, Action, Target};
use plancia_helm::{DiffLine, Release};

const NAME: &str = "plancia-live";

async fn revision(session: &ClusterSession, revision: i64) -> Result<Release, String> {
    let secrets = ResourceKind::new("", "v1", "Secret", "secrets", true);
    let key = ObjKey::new(Some("default"), &format!("sh.helm.release.v1.{NAME}.v{revision}"));
    let secret = session.fetch(&secrets, &key).await.map_err(|err| err.to_string())?;
    assert!(plancia_helm::is_release(&secret));
    assert_eq!(plancia_helm::revision(&secret).map(|listed| listed.revision), Some(revision));
    plancia_helm::decode(&secret)
}

#[tokio::test]
async fn live_release_is_decoded_compared_rolled_back_and_uninstalled() {
    let (Ok(context), Some(helm)) = (std::env::var("PLANCIA_LIVE_CONTEXT"), cli::find()) else { return };
    let kubeconfig = PathBuf::from(std::env::var("KUBECONFIG").expect("KUBECONFIG names the cluster's file"));
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let target = Target {
        name: NAME.into(),
        namespace: "default".into(),
        kubeconfig: kubeconfig.clone(),
        context: context.clone(),
    };

    // A chart of one ConfigMap, so nothing has to be pulled.
    let chart = std::env::temp_dir().join(format!("plancia-live-chart-{}", std::process::id()));
    std::fs::create_dir_all(chart.join("templates")).unwrap();
    std::fs::write(
        chart.join("Chart.yaml"),
        "apiVersion: v2\nname: plancia-live\nversion: 0.1.0\nappVersion: \"1.0\"\n",
    )
    .unwrap();
    std::fs::write(chart.join("values.yaml"), "mode: slow\nkept: true\n").unwrap();
    std::fs::write(
        chart.join("templates/config.yaml"),
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {{ .Release.Name }}\ndata:\n  mode: {{ .Values.mode | quote }}\n",
    )
    .unwrap();
    std::fs::write(chart.join("templates/NOTES.txt"), "Installed {{ .Release.Name }}.\n").unwrap();
    let place = ["--namespace", "default", "--kube-context", &context, "--kubeconfig"];
    let helm_run = |args: &[&str]| {
        let done = Command::new(&helm).args(args).args(place).arg(&kubeconfig).output().expect("helm runs");
        assert!(done.status.success(), "helm {args:?}: {}", String::from_utf8_lossy(&done.stderr));
    };
    let _ = Command::new(&helm).args(["uninstall", NAME]).args(place).arg(&kubeconfig).output();
    helm_run(&["install", NAME, chart.to_str().unwrap()]);
    helm_run(&["upgrade", NAME, chart.to_str().unwrap(), "--set", "mode=fast"]);

    // What Helm stored is read without it.
    let first = revision(&session, 1).await.expect("revision 1");
    let second = revision(&session, 2).await.expect("revision 2");
    assert_eq!(
        (first.chart.as_str(), first.chart_version.as_str(), first.app_version.as_str()),
        ("plancia-live", "0.1.0", "1.0")
    );
    assert_eq!((second.revision, second.status.as_str()), (2, "deployed"));
    assert!(second.updated.is_some() && second.notes.contains("Installed plancia-live."));
    assert_eq!(second.values["mode"], "fast");
    assert_eq!(plancia_helm::merged(&second.defaults, &second.values)["kept"], true);
    let objects = plancia_helm::manifest_objects(&second.manifest);
    assert_eq!((objects.len(), objects[0].kind.as_str(), objects[0].name.as_str()), (1, "ConfigMap", NAME));
    let changed = plancia_helm::diff(&first.manifest, &second.manifest, 0);
    assert!(changed.contains(&DiffLine::Removed("  mode: \"slow\"".into())), "{changed:?}");
    assert!(changed.contains(&DiffLine::Added("  mode: \"fast\"".into())), "{changed:?}");

    // Changes go through the helm command, as the app runs it.
    let said = cli::run(&helm, &Action::Rollback(1), &target, &plancia_core::Gate::default(), &cli::Access::default())
        .await
        .expect("rollback");
    assert!(said.to_lowercase().contains("rollback"), "{said}");
    let third = revision(&session, 3).await.expect("revision 3");
    assert!(third.manifest.contains("mode: \"slow\""), "the rollback deployed revision 1 again");
    let values = chart.join("upgrade-values.yaml");
    std::fs::write(&values, "mode: faster\n").unwrap();
    let upgrade = Action::Upgrade {
        chart: chart.display().to_string(),
        version: String::new(),
        values,
        options: Default::default(),
    };
    cli::run(&helm, &upgrade, &target, &plancia_core::Gate::default(), &cli::Access::default()).await.expect("upgrade");
    assert_eq!(revision(&session, 4).await.expect("revision 4").values["mode"], "faster");
    cli::run(&helm, &Action::Uninstall, &target, &plancia_core::Gate::default(), &cli::Access::default())
        .await
        .expect("uninstall");
    assert!(revision(&session, 4).await.is_err(), "the release is gone");
    // A command that fails says what Helm said.
    let failed =
        cli::run(&helm, &Action::Rollback(1), &target, &plancia_core::Gate::default(), &cli::Access::default())
            .await
            .unwrap_err();
    assert!(failed.to_lowercase().contains("not found"), "{failed}");
    let _ = std::fs::remove_dir_all(&chart);
}

/// A chart is previewed, installed with its hook into a namespace of its
/// own, and its upgrade previewed, the way the install page does it.
#[tokio::test]
async fn live_chart_is_previewed_and_installed_with_its_hooks() {
    use plancia_helm::cli::Options;
    let (Ok(context), Some(helm)) = (std::env::var("PLANCIA_LIVE_CONTEXT"), cli::find()) else { return };
    let kubeconfig = PathBuf::from(std::env::var("KUBECONFIG").expect("KUBECONFIG names the cluster's file"));
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let namespace = "plancia-live-install";
    let target = Target {
        name: "plancia-installed".into(),
        namespace: namespace.into(),
        kubeconfig: kubeconfig.clone(),
        context: context.clone(),
    };
    let gate = plancia_core::Gate::default();
    let chart = std::env::temp_dir().join(format!("plancia-live-install-{}", std::process::id()));
    std::fs::create_dir_all(chart.join("templates")).unwrap();
    std::fs::write(chart.join("Chart.yaml"), "apiVersion: v2\nname: plancia-hooked\nversion: 0.2.0\n").unwrap();
    std::fs::write(chart.join("values.yaml"), "# How fast.\nmode: slow\nkept: true\n").unwrap();
    std::fs::write(
        chart.join("templates/config.yaml"),
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {{ .Release.Name }}\ndata:\n  mode: {{ .Values.mode | quote }}\n",
    )
    .unwrap();
    std::fs::write(
        chart.join("templates/hook.yaml"),
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {{ .Release.Name }}-before\n  annotations:\n    \
         \"helm.sh/hook\": pre-install\n    \"helm.sh/hook-weight\": \"3\"\n    \
         \"helm.sh/hook-delete-policy\": before-hook-creation\ndata:\n  ran: \"yes\"\n",
    )
    .unwrap();
    let reference = chart.display().to_string();
    let values = chart.join("my-values.yaml");
    let action = |options: Options| {
        std::fs::write(&values, "mode: fast\n").unwrap();
        Action::Install { chart: reference.clone(), version: String::new(), values: values.clone(), options }
    };
    let _ = cli::run(&helm, &Action::Uninstall, &target, &gate, &cli::Access::default()).await;

    // The chart's own values come with their comments.
    let defaults = cli::show_values(&helm, &reference, "", &cli::Access::default()).await.expect("the chart's values");
    assert!(defaults.contains("# How fast.") && defaults.contains("mode: slow"), "{defaults}");

    // A preview renders everything and leaves the cluster alone: the
    // namespace does not even exist yet.
    let all = Options { create_namespace: true, wait: true, no_hooks: false };
    let previewed = cli::preview(&helm, &action(all), &target, &cli::Access::default()).await.expect("a preview");
    assert_eq!((previewed.chart.as_str(), previewed.chart_version.as_str()), ("plancia-hooked", "0.2.0"));
    assert_eq!(previewed.values["mode"], "fast");
    assert_eq!(plancia_helm::merged(&previewed.defaults, &previewed.values)["kept"], true);
    assert!(previewed.manifest.contains("mode: \"fast\""), "{}", previewed.manifest);
    let hook = &previewed.hooks[0];
    assert_eq!((hook.name.as_str(), hook.kind.as_str(), hook.weight), ("plancia-installed-before", "ConfigMap", 3));
    assert_eq!(
        (hook.when(), hook.delete_policies.join(",")),
        ("pre-install".to_string(), "before-hook-creation".into())
    );
    let secrets = ResourceKind::new("", "v1", "Secret", "secrets", true);
    let stored = |revision: i64| {
        let (session, secrets) = (session.clone(), secrets.clone());
        async move {
            let name = format!("sh.helm.release.v1.plancia-installed.v{revision}");
            session.fetch(&secrets, &ObjKey::new(Some(namespace), &name)).await.map_err(|err| err.to_string())
        }
    };
    assert!(stored(1).await.is_err(), "a preview installs nothing");

    // A read-only cluster is not installed into.
    let locked = plancia_core::Gate::default();
    locked.set_read_only(true);
    assert!(
        cli::run(&helm, &action(all), &target, &locked, &cli::Access::default())
            .await
            .unwrap_err()
            .contains("read-only")
    );

    // Installed, the release is there with its hook, which ran.
    // Followed, Helm says what it does while it does it.
    let mut heard = Vec::new();
    cli::follow(&helm, &action(all), &target, &gate, &cli::Access::default(), |line| heard.push(line))
        .await
        .expect("install");
    assert!(heard.iter().any(|line| line.starts_with("creating release")), "{heard:?}");
    assert!(heard.iter().all(|line| !line.starts_with("level=")), "{heard:?}");
    let release = plancia_helm::decode(&stored(1).await.expect("revision 1")).expect("decoded");
    assert_eq!((release.status.as_str(), release.values["mode"].as_str()), ("deployed", Some("fast")));
    assert_eq!(release.hooks[0].last_phase, "Succeeded");

    // The same name again is refused, in Helm's words.
    let again = cli::follow(&helm, &action(Options::default()), &target, &gate, &cli::Access::default(), |_| {})
        .await
        .unwrap_err();
    assert!(again.contains("cannot reuse a name") && !again.contains("level="), "{again}");

    // The preview of an upgrade reads the release and changes nothing.
    std::fs::write(&values, "mode: faster\n").unwrap();
    let upgrade = Action::Upgrade {
        chart: reference.clone(),
        version: String::new(),
        values: values.clone(),
        options: Options::default(),
    };
    let next =
        cli::preview(&helm, &upgrade, &target, &cli::Access::default()).await.expect("the preview of an upgrade");
    assert_eq!(next.values["mode"], "faster");
    assert!(stored(2).await.is_err(), "the preview of an upgrade upgrades nothing");

    // Without hooks, none runs.
    cli::run(&helm, &Action::Uninstall, &target, &gate, &cli::Access::default()).await.expect("uninstall");
    let quiet = Options { no_hooks: true, ..Options::default() };
    cli::run(&helm, &action(quiet), &target, &gate, &cli::Access::default()).await.expect("install without hooks");
    let release = plancia_helm::decode(&stored(1).await.expect("revision 1")).expect("decoded");
    assert_eq!(release.hooks[0].last_phase, "", "the hook did not run");
    cli::run(&helm, &Action::Uninstall, &target, &gate, &cli::Access::default()).await.expect("uninstall");
    let _ = Command::new("kubectl")
        .args(["delete", "namespace", namespace, "--wait=false", "--context", &context, "--kubeconfig"])
        .arg(&kubeconfig)
        .output();
    let _ = std::fs::remove_dir_all(&chart);
}
