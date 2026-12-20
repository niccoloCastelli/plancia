//! The `helm` CLI, for what changes a release: rollback, uninstall and
//! upgrade. Helm does these with hooks, waits and chart repositories that
//! are not worth doing twice; Plancia builds the command, shows it, and
//! runs it.

use std::path::{Path, PathBuf};

use plancia_core::Gate;

/// A change to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Go back to an earlier revision.
    Rollback(i64),
    Uninstall,
    /// Upgrade to a chart with new values. `chart` is what `helm upgrade`
    /// takes: `repo/name`, an `oci://` reference, a folder or an archive.
    Upgrade {
        chart: String,
        version: String,
        values: PathBuf,
    },
}

impl Action {
    pub fn verb(&self) -> &'static str {
        match self {
            Action::Rollback(_) => "Roll back",
            Action::Uninstall => "Uninstall",
            Action::Upgrade { .. } => "Upgrade",
        }
    }
}

/// Where the release is: its name and namespace, and the kubeconfig file
/// and context of its cluster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub namespace: String,
    pub kubeconfig: PathBuf,
    pub context: String,
}

/// The `helm` binary on the `PATH`, if there is one.
pub fn find() -> Option<PathBuf> {
    find_in(std::env::var_os("PATH")?.as_os_str())
}

fn find_in(path: &std::ffi::OsStr) -> Option<PathBuf> {
    let name = if cfg!(windows) { "helm.exe" } else { "helm" };
    std::env::split_paths(path).map(|dir| dir.join(name)).find(|candidate| candidate.is_file())
}

/// The arguments of the command for `action` on `target`. The cluster and
/// the namespace are always spelled out: nothing depends on what the
/// user's shell has selected.
pub fn arguments(action: &Action, target: &Target) -> Vec<String> {
    let mut arguments: Vec<String> = match action {
        Action::Rollback(revision) => vec!["rollback".into(), target.name.clone(), revision.to_string()],
        Action::Uninstall => vec!["uninstall".into(), target.name.clone()],
        Action::Upgrade { chart, version, values } => {
            let mut upgrade = vec!["upgrade".to_string(), target.name.clone(), chart.clone()];
            if !version.trim().is_empty() {
                upgrade.extend(["--version".to_string(), version.trim().to_string()]);
            }
            upgrade.extend(["--values".to_string(), values.display().to_string()]);
            upgrade
        }
    };
    arguments.extend([
        "--namespace".to_string(),
        target.namespace.clone(),
        "--kube-context".to_string(),
        target.context.clone(),
        "--kubeconfig".to_string(),
        target.kubeconfig.display().to_string(),
    ]);
    arguments
}

/// The command as one line, for showing it before it runs.
pub fn command_line(action: &Action, target: &Target) -> String {
    let quoted = arguments(action, target).into_iter().map(|argument| {
        let plain = argument.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@".contains(c));
        if plain && !argument.is_empty() { argument } else { format!("'{}'", argument.replace('\'', "'\\''")) }
    });
    std::iter::once("helm".to_string()).chain(quoted).collect::<Vec<_>>().join(" ")
}

/// Run `action` with the `helm` binary at `helm`. `Ok` carries what Helm
/// printed; `Err` what it printed when it failed, or why it did not run.
/// Every action changes a release, so each asks the cluster's `gate`
/// first: for a read-only cluster `helm` is not started.
pub async fn run(helm: &Path, action: &Action, target: &Target, gate: &Gate) -> Result<String, String> {
    let what = format!("{} {}", action.verb().to_lowercase(), target.name);
    gate.allow(&what).map_err(|refused| refused.to_string())?;
    let output = tokio::process::Command::new(helm)
        .args(arguments(action, target))
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|err| format!("helm could not be started: {err}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    if output.status.success() {
        Ok(text(&output.stdout))
    } else {
        let said = text(&output.stderr);
        Err(if said.is_empty() { format!("helm ended with {}", output.status) } else { said })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> Target {
        Target {
            name: "web".into(),
            namespace: "shop".into(),
            kubeconfig: "/home/me/.kube/config".into(),
            context: "lab".into(),
        }
    }

    #[tokio::test]
    async fn a_read_only_cluster_never_starts_helm() {
        let gate = Gate::default();
        gate.set_read_only(true);
        // A binary that does not exist: were it started, the error would
        // say so and not this.
        let missing = Path::new("/nonexistent/helm");
        for action in [Action::Uninstall, Action::Rollback(2)] {
            let refused = run(missing, &action, &target(), &gate).await.unwrap_err();
            assert!(refused.contains("read-only in Plancia") && refused.contains("web"), "{refused}");
        }
        let started = run(missing, &Action::Uninstall, &target(), &Gate::default()).await.unwrap_err();
        assert!(started.starts_with("helm could not be started"), "{started}");
    }

    #[test]
    fn commands_spell_out_the_cluster_and_the_namespace() {
        let place = "--namespace shop --kube-context lab --kubeconfig /home/me/.kube/config";
        assert_eq!(command_line(&Action::Rollback(2), &target()), format!("helm rollback web 2 {place}"));
        assert_eq!(command_line(&Action::Uninstall, &target()), format!("helm uninstall web {place}"));
        let upgrade = Action::Upgrade {
            chart: "bitnami/nginx".into(),
            version: " 15.2.0 ".into(),
            values: "/tmp/my values.yaml".into(),
        };
        assert_eq!(
            command_line(&upgrade, &target()),
            format!("helm upgrade web bitnami/nginx --version 15.2.0 --values '/tmp/my values.yaml' {place}")
        );
        let unpinned = Action::Upgrade { chart: "./chart".into(), version: String::new(), values: "v.yaml".into() };
        assert!(!arguments(&unpinned, &target()).contains(&"--version".to_string()));
    }

    #[test]
    fn helm_is_found_on_the_path_or_not() {
        let dir = std::env::temp_dir().join(format!("plancia-helm-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(find_in(dir.as_os_str()), None);
        let name = if cfg!(windows) { "helm.exe" } else { "helm" };
        std::fs::write(dir.join(name), "").unwrap();
        assert_eq!(find_in(dir.as_os_str()), Some(dir.join(name)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_command_that_cannot_start_or_fails_says_so() {
        let missing =
            run(Path::new("/nonexistent/helm"), &Action::Uninstall, &target(), &Gate::default()).await.unwrap_err();
        assert!(missing.starts_with("helm could not be started"), "{missing}");
    }
}
