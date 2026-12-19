//! Command line: argument parsing and the headless `--check` path.

use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

use plancia_core::{Catalog, ClusterSession, ConnectOptions, display_path};

pub const USAGE: &str = "\
Plancia, a lightweight native Kubernetes desktop UI

Usage:
  plancia [--context NAME]           Open the app, optionally connecting to a context
  plancia --check [--context NAME]   No window: list the kubeconfig contexts, connect to
                                     NAME (default: the current context), print the
                                     server version and the namespaces, then exit
  plancia --check --list             No window, no network: only list the contexts
  plancia --help | --version

Kubeconfig files come from KUBECONFIG (several files separated by ':'),
or ~/.kube/config when it is not set.

Exit status of --check: 0 connected, 1 could not connect, 2 bad arguments.
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Gui { context: Option<String> },
    Check { context: Option<String>, list_only: bool },
    Help,
    Version,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut check = false;
    let mut list_only = false;
    let mut context = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "--check" => check = true,
            "--list" => list_only = true,
            "-c" | "--context" => match args.next() {
                Some(name) if !name.is_empty() => context = Some(name),
                _ => return Err(format!("{arg} needs a context name")),
            },
            other => match other.strip_prefix("--context=") {
                Some(name) if !name.is_empty() => context = Some(name.to_string()),
                _ => return Err(format!("unknown argument: {other}")),
            },
        }
    }
    match (check, list_only) {
        (true, _) => Ok(Command::Check { context, list_only }),
        (false, true) => Err("--list only works with --check".to_string()),
        (false, false) => Ok(Command::Gui { context }),
    }
}

/// `plancia --check`: read-only. It makes two GET requests, `/version` and
/// the namespace list.
pub fn check(context: Option<String>, list_only: bool) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("plancia: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let catalog = Catalog::load();
    let mut out = std::io::stdout().lock();
    let ok = runtime.block_on(run_check(&mut out, &catalog, context.as_deref(), list_only, ConnectOptions::default()));
    match ok {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("plancia: cannot write the output: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Writes the report to `out`; `Ok(false)` when the check failed.
pub async fn run_check(
    out: &mut impl Write,
    catalog: &Catalog,
    context: Option<&str>,
    list_only: bool,
    options: ConnectOptions,
) -> std::io::Result<bool> {
    for warning in catalog.warnings() {
        writeln!(out, "Warning: skipped {}: {}", display_path(&warning.path), warning.message)?;
    }
    if catalog.files().is_empty() {
        let searched: Vec<String> = catalog.searched().iter().map(|p| display_path(p)).collect();
        writeln!(out, "No kubeconfig found (looked for: {}).", searched.join(", "))?;
        return Ok(false);
    }
    let files: Vec<String> = catalog.files().iter().map(|p| display_path(p)).collect();
    writeln!(out, "Kubeconfig: {}", files.join(", "))?;

    writeln!(out, "Contexts ({}):", catalog.entries().len())?;
    let rows: Vec<[String; 6]> = catalog
        .entries()
        .iter()
        .map(|e| {
            [
                if e.is_current { "*".to_string() } else { " ".to_string() },
                e.context.clone(),
                e.cluster.clone(),
                e.server.clone().unwrap_or_else(|| "(no server)".into()),
                e.namespace.clone().unwrap_or_else(|| "-".into()),
                display_path(&e.source),
            ]
        })
        .collect();
    let header = ["", "CONTEXT", "CLUSTER", "SERVER", "NAMESPACE", "KUBECONFIG"].map(String::from);
    let mut widths = [1usize; 6];
    for row in std::iter::once(&header).chain(&rows) {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    for row in std::iter::once(&header).chain(&rows) {
        let line: Vec<String> = row.iter().zip(widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        writeln!(out, "  {}", line.join("  ").trim_end())?;
    }
    if list_only {
        return Ok(true);
    }

    let Some(context) = context.or(catalog.current().map(|e| e.context.as_str())) else {
        writeln!(out, "\nNo context to connect to: the kubeconfig sets no current-context. Pass --context NAME.")?;
        return Ok(false);
    };
    let server = catalog.get(context).and_then(|e| e.server.as_deref()).unwrap_or("unknown server");
    writeln!(out, "\nConnecting to {context} ({server})...")?;
    out.flush()?;
    let started = Instant::now();
    let session = match ClusterSession::connect(catalog, context, options).await {
        Ok(session) => session,
        Err(err) => {
            writeln!(out, "Failed: {err}")?;
            return Ok(false);
        }
    };
    let version = session.version();
    writeln!(out, "Connected in {} ms", started.elapsed().as_millis())?;
    writeln!(out, "Server version: {} ({})", version.git_version, version.platform)?;
    match session.namespaces().await {
        Ok(namespaces) => {
            writeln!(out, "Namespaces ({}):", namespaces.len())?;
            let width = namespaces.iter().map(|n| n.name.chars().count()).max().unwrap_or(0);
            for ns in &namespaces {
                writeln!(out, "  {:<width$}  {}", ns.name, ns.phase.label())?;
            }
            Ok(true)
        }
        Err(err) => {
            writeln!(out, "Namespaces: {err}")?;
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;

    fn args(list: &[&str]) -> Result<Command, String> {
        parse(list.iter().map(|s| s.to_string()))
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plancia-core/tests/fixtures").join(name)
    }

    async fn report(catalog: &Catalog, context: Option<&str>, list_only: bool) -> (bool, String) {
        let options =
            ConnectOptions { connect_timeout: Duration::from_secs(2), request_timeout: Duration::from_secs(4) };
        let mut out = Vec::new();
        let ok = run_check(&mut out, catalog, context, list_only, options).await.unwrap();
        (ok, String::from_utf8(out).unwrap())
    }

    #[test]
    fn parses_the_documented_forms() {
        assert_eq!(args(&[]), Ok(Command::Gui { context: None }));
        assert_eq!(args(&["--context", "dev"]), Ok(Command::Gui { context: Some("dev".into()) }));
        assert_eq!(args(&["--check"]), Ok(Command::Check { context: None, list_only: false }));
        assert_eq!(
            args(&["--check", "--context=dev"]),
            Ok(Command::Check { context: Some("dev".into()), list_only: false })
        );
        assert_eq!(
            args(&["-c", "dev", "--check"]),
            Ok(Command::Check { context: Some("dev".into()), list_only: false })
        );
        assert_eq!(args(&["--check", "--list"]), Ok(Command::Check { context: None, list_only: true }));
        assert_eq!(args(&["--help"]), Ok(Command::Help));
        assert_eq!(args(&["--version"]), Ok(Command::Version));
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(args(&["--context"]).is_err());
        assert!(args(&["--context="]).is_err());
        assert!(args(&["--list"]).is_err());
        assert!(args(&["--frobnicate"]).is_err());
    }

    #[tokio::test]
    async fn list_only_prints_contexts_without_connecting() {
        let catalog = Catalog::from_paths(&[fixture("first.yaml"), fixture("second.yaml")]);
        let (ok, text) = report(&catalog, None, true).await;
        assert!(ok, "{text}");
        assert!(text.contains("Contexts (4):"), "{text}");
        assert!(text.contains("*  alpha "), "{text}");
        assert!(text.contains("https://beta.example.test:6443"), "{text}");
        assert!(!text.contains("Connecting"), "{text}");
        assert!(!text.contains("placeholder-token"), "{text}");
    }

    #[tokio::test]
    async fn unreachable_cluster_fails_with_the_reason() {
        let catalog = Catalog::from_paths(&[fixture("closed-port.yaml")]);
        let (ok, text) = report(&catalog, None, false).await;
        assert!(!ok);
        assert!(text.contains("Connecting to closed (https://127.0.0.1:1)..."), "{text}");
        assert!(text.contains("Failed: cannot reach https://127.0.0.1:1"), "{text}");
    }

    #[tokio::test]
    async fn unknown_context_and_missing_kubeconfig_fail() {
        let catalog = Catalog::from_paths(&[fixture("first.yaml")]);
        let (ok, text) = report(&catalog, Some("nope"), false).await;
        assert!(!ok);
        assert!(text.contains("context \"nope\" is not in the kubeconfig"), "{text}");

        let empty = Catalog::from_paths(&[fixture("no-such-file.yaml")]);
        let (ok, text) = report(&empty, None, false).await;
        assert!(!ok);
        assert!(text.starts_with("No kubeconfig found"), "{text}");
    }
}
