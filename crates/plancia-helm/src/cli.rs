//! The `helm` CLI, for what changes a release: install, upgrade, rollback
//! and uninstall. Helm does these with hooks, waits and chart repositories
//! that are not worth doing twice; Plancia builds the command, shows it,
//! and runs it.
//!
//! The same binary answers what an install needs to know first: the
//! repositories the user has added, the charts in them and their
//! versions, the values a chart comes with, and what an install or an
//! upgrade would render ([`preview`]), which changes nothing.

use std::path::{Path, PathBuf};

use plancia_core::{Gate, HelmLogin};

pub use crate::access::Access;
use crate::access::{Lent, give_back};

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
        options: Options,
    },
    /// Install a chart as a new release, with these values.
    Install {
        chart: String,
        version: String,
        values: PathBuf,
        options: Options,
    },
}

/// How an install or an upgrade is carried out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Leave the chart's hooks out (`--no-hooks`).
    pub no_hooks: bool,
    /// Wait until what was installed is ready (`--wait`); otherwise Helm
    /// waits for the hooks only.
    pub wait: bool,
    /// Create the namespace of a new release when the cluster has none
    /// of that name (`--create-namespace`). An upgrade never does.
    pub create_namespace: bool,
}

impl Action {
    pub fn verb(&self) -> &'static str {
        match self {
            Action::Rollback(_) => "Roll back",
            Action::Uninstall => "Uninstall",
            Action::Upgrade { .. } => "Upgrade",
            Action::Install { .. } => "Install",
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

/// The `helm` binary on the `PATH`, if there is one. The `PATH` is the
/// user's shell's when Plancia was started from the desktop, which does
/// not give it one with Homebrew and the like.
pub fn find() -> Option<PathBuf> {
    find_in(plancia_core::shell_env::search_path()?.as_os_str())
}

/// A command that runs `helm`, with the `PATH` its plugins and the
/// kubeconfig's login command are found in.
fn command(helm: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(helm);
    if let Some(path) = plancia_core::shell_env::path() {
        command.env("PATH", path);
    }
    command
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
        Action::Upgrade { chart, version, values, options } | Action::Install { chart, version, values, options } => {
            let install = matches!(action, Action::Install { .. });
            let verb = if install { "install" } else { "upgrade" };
            let mut deploy = vec![verb.to_string(), target.name.clone(), chart.clone()];
            if !version.trim().is_empty() {
                deploy.extend(["--version".to_string(), version.trim().to_string()]);
            }
            deploy.extend(["--values".to_string(), values.display().to_string()]);
            if install && options.create_namespace {
                deploy.push("--create-namespace".to_string());
            }
            if options.no_hooks {
                deploy.push("--no-hooks".to_string());
            }
            if options.wait {
                deploy.push("--wait".to_string());
            }
            deploy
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
    line(arguments(action, target))
}

fn line(arguments: Vec<String>) -> String {
    let quoted = arguments.into_iter().map(|argument| {
        let plain = argument.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@".contains(c));
        if plain && !argument.is_empty() { argument } else { format!("'{}'", argument.replace('\'', "'\\''")) }
    });
    std::iter::once("helm".to_string()).chain(quoted).collect::<Vec<_>>().join(" ")
}

/// The command of an install or an upgrade as the page shows it while it
/// is filled in: the values are in a file that is only written when the
/// command runs, so the line names it by what it holds.
pub fn shown_line(action: &Action, target: &Target) -> String {
    let mut arguments = arguments(action, target);
    if let Some(at) = arguments.iter().position(|argument| argument == "--values") {
        arguments[at + 1] = "<the values>".to_string();
    }
    line(arguments)
}

/// Run `action` with the `helm` binary at `helm`. `Ok` carries what Helm
/// printed; `Err` what it printed when it failed, or why it did not run.
/// Every action changes a release, so each asks the cluster's `gate`
/// first: for a read-only cluster `helm` is not started.
pub async fn run(
    helm: &Path,
    action: &Action,
    target: &Target,
    gate: &Gate,
    access: &Access,
) -> Result<String, String> {
    let what = format!("{} {}", action.verb().to_lowercase(), target.name);
    gate.allow(&what).map_err(|refused| refused.to_string())?;
    output_with(helm, arguments(action, target), access).await
}

/// Run `helm` with these arguments: what it printed, or what it said
/// when it failed.
async fn output(helm: &Path, arguments: Vec<String>) -> Result<String, String> {
    started(helm, arguments, &Lent::default(), None).await
}

/// [`output`], with the logins of `access` lent to the command, and
/// what it printed scrubbed of them.
async fn output_with(helm: &Path, arguments: Vec<String>, access: &Access) -> Result<String, String> {
    if access.is_empty() {
        return output(helm, arguments).await;
    }
    let lent = lend(helm, access, false).await?;
    let result = started(helm, arguments, &lent, None).await;
    result.map(|said| access.scrub(&said)).map_err(|said| access.scrub(&said))
}

/// The copies of Helm's files with the logins in them, for one command.
async fn lend(helm: &Path, access: &Access, always: bool) -> Result<Lent, String> {
    let env = output(helm, vec!["env".to_string()]).await?;
    access.lend(&env, always)
}

/// Start `helm` pointed at what was `lent`, with `typed` on its
/// standard input (a password never goes among the arguments, which
/// every process of the computer can read).
async fn started(helm: &Path, arguments: Vec<String>, lent: &Lent, typed: Option<&str>) -> Result<String, String> {
    use tokio::io::AsyncWriteExt;
    let mut command = command(helm);
    command.args(arguments).envs(lent.env.iter().map(|(name, path)| (name, path)));
    command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    command.stdin(if typed.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() });
    let mut child = command.spawn().map_err(|err| format!("helm could not be started: {err}"))?;
    if let (Some(typed), Some(mut stdin)) = (typed, child.stdin.take()) {
        // Helm may end without reading it: that is its answer to give.
        let _ = stdin.write_all(typed.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }
    let output = child.wait_with_output().await.map_err(|err| format!("helm could not be waited for: {err}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    if output.status.success() {
        Ok(text(&output.stdout))
    } else {
        let said = failure(&text(&output.stderr));
        Err(if said.is_empty() { format!("helm ended with {}", output.status) } else { said })
    }
}

/// What Helm said went wrong, from what it printed: from its `Error:`
/// line on, without the word, when it wrote one (Helm 4 logs the same
/// failure once more before it, as `level=ERROR ...`), or everything.
pub fn failure(printed: &str) -> String {
    let lines: Vec<&str> = printed.lines().collect();
    match lines.iter().position(|line| line.starts_with("Error: ")) {
        Some(at) => {
            let told = lines[at..].iter().map(|line| line.strip_prefix("Error: ").unwrap_or(line));
            told.filter(|line| !line.trim().is_empty()).collect::<Vec<_>>().join("\n")
        }
        None => printed.trim().to_string(),
    }
}

/// [`run`], heard while it goes: `said` gets each line Helm logs as it
/// works (`--debug`: the chart it fetches, what it creates, what it
/// waits for), in plain words ([`log_line`]). The result is the same as
/// that of `run`.
pub async fn follow(
    helm: &Path,
    action: &Action,
    target: &Target,
    gate: &Gate,
    access: &Access,
    mut said: impl FnMut(String),
) -> Result<String, String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    let what = format!("{} {}", action.verb().to_lowercase(), target.name);
    gate.allow(&what).map_err(|refused| refused.to_string())?;
    let mut arguments = arguments(action, target);
    arguments.push("--debug".to_string());
    // The logins are lent until Helm has ended; nothing it says is
    // passed on before it was scrubbed of them.
    let lent = if access.is_empty() { Lent::default() } else { lend(helm, access, false).await? };
    let mut said = |line: String| said(access.scrub(&line));
    let mut child = command(helm)
        .args(arguments)
        .envs(lent.env.iter().map(|(name, path)| (name, path)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("helm could not be started: {err}"))?;
    let (Some(mut stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err("helm could not be heard".to_string());
    };
    // Both are read to their end at once: neither pipe may fill up.
    let printed = async {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text).await;
        text
    };
    let logged = async {
        let mut lines = BufReader::new(stderr).lines();
        let mut errors = String::new();
        while let Ok(Some(line)) = lines.next_line().await {
            match log_line(&line) {
                Some(told) => said(told),
                None => {
                    errors.push_str(&line);
                    errors.push('\n');
                }
            }
        }
        errors
    };
    let (printed, errors) = tokio::join!(printed, logged);
    let status = child.wait().await.map_err(|err| format!("helm could not be waited for: {err}"))?;
    drop(lent);
    let (printed, errors) = (access.scrub(&printed), access.scrub(&errors));
    if status.success() {
        // With --debug the release is printed at length: its head is enough.
        Ok(printed.lines().take_while(|line| !line.trim().is_empty()).collect::<Vec<_>>().join("\n"))
    } else {
        let told = failure(&errors);
        Err(if told.is_empty() { format!("helm ended with {status}") } else { told })
    }
}

/// A line of Helm's log in plain words: `level=DEBUG msg="waiting for
/// resource" name=web kind=Deployment` reads `waiting for resource:
/// name=web kind=Deployment`. `None` for a line that is not of the log
/// (the error Helm ends with), and for the error the log repeats.
pub fn log_line(line: &str) -> Option<String> {
    let rest = line.strip_prefix("level=")?;
    let (level, rest) = rest.split_once(' ')?;
    if level == "ERROR" {
        return None;
    }
    let rest = rest.strip_prefix("msg=")?;
    let (message, fields) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let end = quoted.find("\" ").unwrap_or(quoted.trim_end_matches('"').len());
            (&quoted[..end], quoted.get(end + 2..).unwrap_or_default())
        }
        None => rest.split_once(' ').unwrap_or((rest, "")),
    };
    Some(if fields.trim().is_empty() { message.to_string() } else { format!("{message}: {}", fields.trim()) })
}

/// What an install or an upgrade would make of the release, without
/// making it: Helm renders the chart with the values (`--dry-run=client`)
/// and prints the release it would store. Nothing is written, so the
/// gate is not asked. An install does not reach the cluster at all; an
/// upgrade reads the release it would replace.
pub async fn preview(helm: &Path, action: &Action, target: &Target, access: &Access) -> Result<crate::Release, String> {
    if !matches!(action, Action::Install { .. } | Action::Upgrade { .. }) {
        return Err("only an install or an upgrade has a preview".to_string());
    }
    let mut arguments = arguments(action, target);
    // The preview never waits and never creates a namespace.
    arguments.retain(|argument| argument != "--wait" && argument != "--create-namespace");
    arguments.extend(["--dry-run=client".to_string(), "--output".to_string(), "json".to_string()]);
    let printed = output_with(helm, arguments, access).await?;
    // Helm may print warnings before the release.
    let json = printed.find('{').map_or(printed.as_str(), |at| &printed[at..]);
    let release: serde_json::Value =
        serde_json::from_str(json).map_err(|err| format!("helm's answer could not be read: {err}"))?;
    Ok(crate::release_of(&release))
}

/// A chart repository the user has added to Helm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub name: String,
    pub url: String,
}

/// A chart found in the repositories: its newest version, or one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// As `helm install` takes it: `repository/chart`.
    pub name: String,
    pub version: String,
    pub app_version: String,
    pub description: String,
}

fn field(entry: &serde_json::Value, name: &str) -> String {
    entry.get(name).and_then(serde_json::Value::as_str).unwrap_or_default().to_string()
}

fn entries(printed: &str) -> Result<Vec<serde_json::Value>, String> {
    if printed.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(printed).map_err(|err| format!("helm's answer could not be read: {err}"))
}

/// The repositories of `helm repo list`, read from its JSON.
pub fn parse_repos(printed: &str) -> Result<Vec<Repo>, String> {
    Ok(entries(printed)?.iter().map(|entry| Repo { name: field(entry, "name"), url: field(entry, "url") }).collect())
}

/// The charts of `helm search repo`, read from its JSON.
pub fn parse_found(printed: &str) -> Result<Vec<Found>, String> {
    let found = entries(printed)?.into_iter().map(|entry| Found {
        name: field(&entry, "name"),
        version: field(&entry, "version"),
        app_version: field(&entry, "app_version"),
        description: field(&entry, "description"),
    });
    Ok(found.collect())
}

/// The repositories the user has added. None is not a failure.
pub async fn repos(helm: &Path) -> Result<Vec<Repo>, String> {
    let list = vec!["repo".to_string(), "list".to_string(), "--output".to_string(), "json".to_string()];
    match output(helm, list).await {
        Ok(printed) => parse_repos(&printed),
        // Older versions fail where newer ones print an empty list.
        Err(said) if said.contains("no repositories") => Ok(Vec::new()),
        Err(said) => Err(said),
    }
}

/// Add a repository under a name. It is written to the user's own Helm
/// configuration, as `helm repo add` in a terminal would; no cluster is
/// involved.
///
/// A repository that wants a `login` gets it for the download of its
/// index, the password on Helm's standard input, and Helm writes to a
/// copy of its repository list: what goes back into Helm's own file is
/// the repository without its login, which Plancia keeps.
pub async fn add_repo(helm: &Path, name: &str, url: &str, login: Option<&HelmLogin>) -> Result<String, String> {
    let (name, url) = (name.trim().to_string(), url.trim().to_string());
    let mut arguments = vec!["repo".to_string(), "add".to_string(), name.clone(), url];
    let Some(login) = login else { return output(helm, arguments).await };
    let lone = Access { repositories: vec![login.clone()], registries: Vec::new() };
    arguments.extend(["--username".to_string(), login.username.clone(), "--password-stdin".to_string()]);
    let lent = lend(helm, &Access::default(), true).await?;
    let result = started(helm, arguments, &lent, Some(login.password.expose())).await;
    let said = result.map_err(|said| lone.scrub(&said))?;
    give_back(&lent, &[name.as_str()])?;
    Ok(lone.scrub(&said))
}

/// Forget a repository.
pub async fn remove_repo(helm: &Path, name: &str) -> Result<String, String> {
    output(helm, vec!["repo".to_string(), "remove".to_string(), name.to_string()]).await
}

/// Fetch what the repositories hold now.
pub async fn update_repos(helm: &Path, access: &Access) -> Result<String, String> {
    output_with(helm, vec!["repo".to_string(), "update".to_string()], access).await
}

/// The charts of the added repositories whose name or description holds
/// `text`, each at its newest version; all of them for no text.
pub async fn search(helm: &Path, text: &str) -> Result<Vec<Found>, String> {
    let mut arguments = vec!["search".to_string(), "repo".to_string()];
    if !text.trim().is_empty() {
        arguments.push(text.trim().to_string());
    }
    arguments.extend(["--output".to_string(), "json".to_string()]);
    match output(helm, arguments).await {
        Ok(printed) => parse_found(&printed),
        Err(said) if said.contains("no repositories") => Ok(Vec::new()),
        Err(said) => Err(said),
    }
}

/// Every version of one chart of a repository (`repository/chart`),
/// newest first.
pub async fn versions(helm: &Path, chart: &str) -> Result<Vec<String>, String> {
    let arguments = ["search", "repo", chart, "--versions", "--output", "json"].map(str::to_string).to_vec();
    let found = parse_found(&output(helm, arguments).await?)?;
    // The search matches parts of names: keep the chart itself.
    Ok(found.into_iter().filter(|entry| entry.name == chart).map(|entry| entry.version).collect())
}

/// The values a chart comes with, as its own `values.yaml` has them,
/// comments and all. `chart` is what `helm install` takes.
pub async fn show_values(helm: &Path, chart: &str, version: &str, access: &Access) -> Result<String, String> {
    let mut arguments = vec!["show".to_string(), "values".to_string(), chart.trim().to_string()];
    if !version.trim().is_empty() {
        arguments.extend(["--version".to_string(), version.trim().to_string()]);
    }
    output_with(helm, arguments, access).await
}

/// Whether a chart reference names a chart of an added repository
/// (`repository/chart`), not an OCI reference, a URL, a folder or an
/// archive.
pub fn in_repository(chart: &str) -> bool {
    let chart = chart.trim();
    let mut parts = chart.split('/');
    let plain = |part: &str| !part.is_empty() && part != "." && part != ".." && part != "~";
    matches!((parts.next(), parts.next(), parts.next()), (Some(repo), Some(name), None) if plain(repo) && plain(name))
        && !chart.contains("://")
        && !chart.ends_with(".tgz")
}

/// Why a release cannot have this name, when it cannot: Helm takes
/// lower-case letters, digits, `-` and `.`, starting and ending with a
/// letter or a digit, up to 53 characters.
pub fn name_problem(name: &str) -> Option<&'static str> {
    let edge = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    if name.is_empty() {
        Some("A release needs a name.")
    } else if name.len() > 53 {
        Some("A release name has at most 53 characters.")
    } else if !name.chars().all(|c| edge(c) || c == '-' || c == '.') {
        Some("A release name has only lower-case letters, digits, - and .")
    } else if !name.starts_with(edge) || !name.ends_with(edge) {
        Some("A release name starts and ends with a letter or a digit.")
    } else {
        None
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
            let refused = run(missing, &action, &target(), &gate, &Access::default()).await.unwrap_err();
            assert!(refused.contains("read-only in Plancia") && refused.contains("web"), "{refused}");
        }
        let started =
            run(missing, &Action::Uninstall, &target(), &Gate::default(), &Access::default()).await.unwrap_err();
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
            options: Options::default(),
        };
        assert_eq!(
            command_line(&upgrade, &target()),
            format!("helm upgrade web bitnami/nginx --version 15.2.0 --values '/tmp/my values.yaml' {place}")
        );
        let unpinned = Action::Upgrade {
            chart: "./chart".into(),
            version: String::new(),
            values: "v.yaml".into(),
            options: Options::default(),
        };
        assert!(!arguments(&unpinned, &target()).contains(&"--version".to_string()));
    }

    #[test]
    fn an_install_names_its_options() {
        let place = "--namespace shop --kube-context lab --kubeconfig /home/me/.kube/config";
        let install = |options| Action::Install {
            chart: "oci://ghcr.io/acme/web".into(),
            version: "1.2.3".into(),
            values: "/tmp/v.yaml".into(),
            options,
        };
        assert_eq!(
            command_line(&install(Options::default()), &target()),
            format!("helm install web oci://ghcr.io/acme/web --version 1.2.3 --values /tmp/v.yaml {place}")
        );
        let all = Options { no_hooks: true, wait: true, create_namespace: true };
        assert_eq!(
            command_line(&install(all), &target()),
            format!(
                "helm install web oci://ghcr.io/acme/web --version 1.2.3 --values /tmp/v.yaml \
                 --create-namespace --no-hooks --wait {place}"
            )
        );
        // An upgrade never creates a namespace.
        let upgrade =
            Action::Upgrade { chart: "acme/web".into(), version: String::new(), values: "v.yaml".into(), options: all };
        assert_eq!(
            command_line(&upgrade, &target()),
            format!("helm upgrade web acme/web --values v.yaml --no-hooks --wait {place}")
        );
        assert!(shown_line(&install(Options::default()), &target()).contains("--values '<the values>'"));
    }

    #[test]
    fn a_failure_is_helm_s_error_line() {
        let printed = "level=ERROR msg=\"release name check failed\" error=\"cannot reuse a name\"\n\
                       Error: INSTALLATION FAILED: cannot reuse a name that is still in use";
        assert_eq!(failure(printed), "INSTALLATION FAILED: cannot reuse a name that is still in use");
        assert_eq!(failure(" something else \n"), "something else");
        // What follows the error belongs to it.
        let waited = "Error: INSTALLATION FAILED: resource Deployment/shop/web not ready\ncontext deadline exceeded\n";
        assert_eq!(
            failure(waited),
            "INSTALLATION FAILED: resource Deployment/shop/web not ready\ncontext deadline exceeded"
        );
    }

    #[test]
    fn helm_s_log_reads_in_plain_words() {
        assert_eq!(
            log_line("level=DEBUG msg=\"waiting for resource\" namespace=shop name=web kind=Deployment").as_deref(),
            Some("waiting for resource: namespace=shop name=web kind=Deployment")
        );
        assert_eq!(
            log_line("level=DEBUG msg=\"set up default downloader cache\"").as_deref(),
            Some("set up default downloader cache")
        );
        assert_eq!(
            log_line("level=DEBUG msg=fetching url=http://charts/web.tgz").as_deref(),
            Some("fetching: url=http://charts/web.tgz")
        );
        // The error is said once, by the line Helm ends with.
        assert_eq!(log_line("level=ERROR msg=\"release name check failed\" error=\"in use\""), None);
        assert_eq!(log_line("Error: INSTALLATION FAILED: in use"), None);
    }

    #[tokio::test]
    async fn a_followed_command_is_gated_and_says_when_it_cannot_start() {
        let gate = Gate::default();
        gate.set_read_only(true);
        let missing = Path::new("/nonexistent/helm");
        let refused =
            follow(missing, &Action::Uninstall, &target(), &gate, &Access::default(), |_| {}).await.unwrap_err();
        assert!(refused.contains("read-only in Plancia"), "{refused}");
        let started = follow(missing, &Action::Uninstall, &target(), &Gate::default(), &Access::default(), |_| {})
            .await
            .unwrap_err();
        assert!(started.starts_with("helm could not be started"), "{started}");
    }

    #[test]
    fn helm_s_lists_are_read() {
        let repos = parse_repos(r#"[{"name":"acme","url":"https://charts.acme.io"}]"#).unwrap();
        assert_eq!(repos, vec![Repo { name: "acme".into(), url: "https://charts.acme.io".into() }]);
        assert_eq!(parse_repos("").unwrap(), Vec::new());
        let found =
            parse_found(r#"[{"name":"acme/web","version":"1.2.3","app_version":"4.5","description":"A web server"}]"#)
                .unwrap();
        assert_eq!(found[0].name, "acme/web");
        assert_eq!((found[0].version.as_str(), found[0].app_version.as_str()), ("1.2.3", "4.5"));
        assert!(parse_found("not json").is_err());
    }

    #[test]
    fn a_chart_of_a_repository_is_told_from_the_rest() {
        for chart in ["acme/web", " bitnami/nginx "] {
            assert!(in_repository(chart), "{chart}");
        }
        for chart in ["oci://ghcr.io/acme/web", "./web", "../web", "/srv/charts/web", "web", "acme/web-1.0.0.tgz", ""] {
            assert!(!in_repository(chart), "{chart}");
        }
    }

    #[test]
    fn a_release_name_is_checked_as_helm_checks_it() {
        for name in ["web", "web-2", "a.b", "0x"] {
            assert_eq!(name_problem(name), None, "{name}");
        }
        for name in ["", "Web", "web_2", "-web", "web-", &"a".repeat(54)] {
            assert!(name_problem(name).is_some(), "{name}");
        }
    }

    #[tokio::test]
    async fn a_preview_is_only_for_an_install_or_an_upgrade() {
        let refused = preview(Path::new("/nonexistent/helm"), &Action::Uninstall, &target(), &Access::default())
            .await
            .unwrap_err();
        assert!(refused.contains("only an install"), "{refused}");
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
            run(Path::new("/nonexistent/helm"), &Action::Uninstall, &target(), &Gate::default(), &Access::default())
                .await
                .unwrap_err();
        assert!(missing.starts_with("helm could not be started"), "{missing}");
    }
}
