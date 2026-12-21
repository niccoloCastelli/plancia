//! Command line: argument parsing and the headless `--check` path.

use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

use iced::futures::StreamExt;
use plancia_core::object::{age, now};
use plancia_core::{
    Catalog, CellValue, ClusterSession, ConnectOptions, ListView, ObjKey, Query, StoreOptions, WatchStatus,
    display_path,
};

pub const USAGE: &str = "\
Plancia, a lightweight native Kubernetes desktop UI

Usage:
  plancia [--context NAME]           Open the app, optionally connecting to a context
  plancia --check [--context NAME]   No window: list the kubeconfig contexts, connect to
                                     NAME (default: the current context), print the
                                     server version and the namespaces, then exit
  plancia --check --list             No window, no network: only list the contexts
  plancia --check --kinds            Also list every kind the cluster serves
  plancia --check --get KIND [--namespace NS] [--watch SECONDS]
                                     Also list the objects of KIND (pods, deployments.apps,
                                     a custom kind...) through the resource store, then
                                     print their changes for SECONDS
  plancia --attach POD --container NAME --context NAME [--namespace NS]
                                     No window: a shell in that container, in this
                                     terminal. The app runs this for its Shell tab
  plancia --node-shell NODE --context NAME
                                     No window: a root shell on that node, in this
                                     terminal, through a privileged pod that is deleted
                                     when the shell ends. The app runs this for a
                                     node's Shell tab
  plancia --run-plan FILE            No window: run the automation planned in FILE in
                                     this terminal and record the run. The app runs
                                     this for the terminal of an automation
  plancia --help | --version

Kubeconfig files come from KUBECONFIG (several files separated by ':'),
or ~/.kube/config when it is not set.

Exit status of --check: 0 connected, 1 could not connect, 2 bad arguments.
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Gui {
        context: Option<String>,
    },
    Check {
        context: Option<String>,
        list_only: bool,
        resources: Option<Resources>,
    },
    /// A shell in a container, bridged to the terminal this runs in.
    Attach {
        context: String,
        namespace: Option<String>,
        pod: String,
        container: String,
    },
    /// A shell on a node, bridged to the terminal this runs in.
    NodeShell {
        context: String,
        node: String,
    },
    /// An automation, planned by the app and written to a file, run in
    /// the terminal this runs in.
    RunPlan {
        file: std::path::PathBuf,
    },
    Help,
    Version,
}

/// What `--check` reads through the resource engine after connecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resources {
    Kinds,
    Get { kind: String, namespace: Option<String>, watch: u64 },
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut check = false;
    let mut list_only = false;
    let mut context = None;
    let (mut kinds, mut get, mut namespace, mut watch) = (false, None, None, None);
    let (mut attach, mut container) = (None, None);
    let mut plan = None;
    let mut node = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "--check" => check = true,
            "--list" => list_only = true,
            "--kinds" => kinds = true,
            "--get" | "--namespace" | "-n" | "--watch" | "--attach" | "--container" | "--run-plan" | "--node-shell" => {
                let Some(value) = args.next().filter(|v| !v.is_empty()) else {
                    return Err(format!("{arg} needs a value"));
                };
                match arg.as_str() {
                    "--get" => get = Some(value),
                    "--attach" => attach = Some(value),
                    "--run-plan" => plan = Some(value),
                    "--node-shell" => node = Some(value),
                    "--container" => container = Some(value),
                    "--watch" => {
                        watch = Some(value.parse::<u64>().map_err(|_| "--watch needs a number of seconds".to_string())?)
                    }
                    _ => namespace = Some(value),
                }
            }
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
    if let Some(file) = plan {
        let alone = !check && !list_only && !kinds && context.is_none();
        let alone = alone && get.is_none() && namespace.is_none() && watch.is_none() && attach.is_none();
        return match alone && container.is_none() && node.is_none() {
            true => Ok(Command::RunPlan { file: file.into() }),
            false => Err("--run-plan takes a file and nothing else".to_string()),
        };
    }
    if let Some(node) = node {
        let alone = !check && !list_only && !kinds && get.is_none() && namespace.is_none() && watch.is_none();
        return match (alone && attach.is_none() && container.is_none(), context) {
            (true, Some(context)) => Ok(Command::NodeShell { context, node }),
            _ => Err("--node-shell needs a node and --context, and nothing else".to_string()),
        };
    }
    match (attach, container, &context) {
        (Some(pod), Some(container), Some(context)) if !check => {
            return Ok(Command::Attach { context: context.clone(), namespace, pod, container });
        }
        (None, None, _) => {}
        _ => return Err("--attach needs a pod, --container and --context, and nothing else".to_string()),
    }
    let resources = match (kinds, get) {
        (true, Some(_)) => return Err("--kinds and --get do not go together".to_string()),
        (true, None) => Some(Resources::Kinds),
        (false, Some(kind)) => {
            Some(Resources::Get { kind, namespace: namespace.take(), watch: watch.take().unwrap_or(0) })
        }
        (false, None) => None,
    };
    if namespace.is_some() || watch.is_some() {
        return Err("--namespace and --watch only work with --get".to_string());
    }
    match (check, list_only || resources.is_some()) {
        (true, _) => Ok(Command::Check { context, list_only, resources }),
        (false, true) => Err("--list, --kinds and --get only work with --check".to_string()),
        (false, false) => Ok(Command::Gui { context }),
    }
}

/// `plancia --check`: read-only. It makes two GET requests, `/version` and
/// the namespace list; with `--kinds` or `--get` also API discovery and
/// the list and watch of one kind.
pub fn check(context: Option<String>, list_only: bool, resources: Option<Resources>) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("plancia: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let catalog = Catalog::load();
    let mut out = std::io::stdout().lock();
    let ok = runtime.block_on(run_check(
        &mut out,
        &catalog,
        context.as_deref(),
        list_only,
        resources.as_ref(),
        ConnectOptions::default(),
    ));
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
    resources: Option<&Resources>,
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
    let rows: Vec<Vec<String>> = catalog
        .entries()
        .iter()
        .map(|e| {
            vec![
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
    write_table(out, &header, &rows)?;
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
    let listed = match session.namespaces().await {
        Ok(namespaces) => {
            writeln!(out, "Namespaces ({}):", namespaces.len())?;
            let width = namespaces.iter().map(|n| n.name.chars().count()).max().unwrap_or(0);
            for ns in &namespaces {
                writeln!(out, "  {:<width$}  {}", ns.name, ns.phase.label())?;
            }
            true
        }
        Err(err) => {
            writeln!(out, "Namespaces: {err}")?;
            false
        }
    };
    match resources {
        Some(resources) => run_resources(out, &session, resources).await,
        None => Ok(listed),
    }
}

/// The widths that line up `rows` under `header`.
fn write_table(out: &mut impl Write, header: &[String], rows: &[Vec<String>]) -> std::io::Result<()> {
    let mut widths = vec![1usize; header.len()];
    for row in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)) {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    for row in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)) {
        let line: Vec<String> = row.iter().zip(&widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        writeln!(out, "  {}", line.join("  ").trim_end())?;
    }
    Ok(())
}

/// The most rows `--get` prints; the count says how many there are.
const SHOWN: usize = 15;

/// `--kinds` and `--get`: the resource engine without a window. Reads only:
/// discovery, then a list and a watch of one kind.
async fn run_resources(out: &mut impl Write, session: &ClusterSession, resources: &Resources) -> std::io::Result<bool> {
    let started = Instant::now();
    let catalog = match session.discover().await {
        Ok(catalog) => catalog,
        Err(err) => {
            writeln!(out, "\nDiscovery: {err}")?;
            return Ok(false);
        }
    };
    let custom = catalog.custom().count();
    writeln!(
        out,
        "\nDiscovered {} kinds ({} built in, {custom} custom) in {} ms",
        catalog.len(),
        catalog.len() - custom,
        started.elapsed().as_millis()
    )?;
    let (name, namespace, watch) = match resources {
        Resources::Kinds => {
            let header = ["KIND", "API VERSION", "NAME", "SCOPE", "CUSTOM"].map(String::from);
            let rows: Vec<Vec<String>> = catalog
                .kinds()
                .iter()
                .map(|k| {
                    let scope = if k.namespaced { "Namespaced" } else { "Cluster" };
                    let custom = if k.custom { "yes" } else { "" };
                    vec![k.kind.clone(), k.api_version(), k.id(), scope.to_string(), custom.to_string()]
                })
                .collect();
            write_table(out, &header, &rows)?;
            return Ok(true);
        }
        Resources::Get { kind, namespace, watch } => (kind, namespace, *watch),
    };
    let Some(kind) = catalog.lookup(name).cloned() else {
        writeln!(out, "The cluster serves no kind called {name}. Try --kinds.")?;
        return Ok(false);
    };
    let printer = match session.printer_columns(&kind).await {
        Ok(columns) => columns,
        Err(err) => {
            writeln!(out, "Printer columns: {err}")?;
            Vec::new()
        }
    };
    let view = ListView::for_kind(&kind, &printer);
    let query = Query::new(kind.clone(), namespace.clone(), view.metadata_only);
    let scope = match &query.namespace {
        Some(namespace) => format!("in namespace {namespace}"),
        None if kind.namespaced => "in all namespaces".to_string(),
        None => "cluster-wide".to_string(),
    };
    let mode = if view.metadata_only { "metadata only" } else { "whole objects" };
    writeln!(out, "Watching {} ({}) {scope}, {mode}", kind.id(), kind.api_version())?;
    out.flush()?;

    let store = session.store(StoreOptions::default());
    let mut updates = std::pin::pin!(store.updates());
    let started = Instant::now();
    let _handle = store.subscribe(query.clone());
    let (mut batches, mut first_rows, mut status) = (0, None, WatchStatus::Loading);
    while status == WatchStatus::Loading {
        let Ok(Some(batch)) = tokio::time::timeout(std::time::Duration::from_secs(30), updates.next()).await else {
            writeln!(out, "No answer after 30 s.")?;
            return Ok(false);
        };
        batches += 1;
        for update in batch {
            if !update.applied.is_empty() && first_rows.is_none() {
                first_rows = Some(started.elapsed());
            }
            status = update.status.unwrap_or(status);
        }
    }
    if let WatchStatus::Failed(error) = &status {
        writeln!(out, "Failed: {error}")?;
        return Ok(false);
    }
    let mut objects = store.snapshot(&query).map(|(objects, _)| objects).unwrap_or_default();
    objects.sort_by_key(|o| ObjKey::of(o));
    writeln!(
        out,
        "{} {} listed in {} ms ({} to the first rows, {batches} {})",
        objects.len(),
        kind.plural,
        started.elapsed().as_millis(),
        first_rows.map_or("no rows".to_string(), |d| format!("{} ms", d.as_millis())),
        if batches == 1 { "batch" } else { "batches" },
    )?;
    let at = now();
    let text = |cell: CellValue| match cell {
        CellValue::Time(time) => age(at - time),
        other => other.text(),
    };
    let header: Vec<String> = view.columns.iter().map(|c| c.title.to_uppercase()).collect();
    let rows: Vec<Vec<String>> =
        objects.iter().take(SHOWN).map(|o| view.cells(o).into_iter().map(text).collect()).collect();
    write_table(out, &header, &rows)?;
    if objects.len() > SHOWN {
        writeln!(out, "  ... and {} more", objects.len() - SHOWN)?;
    }

    if watch > 0 {
        writeln!(out, "Changes for {watch} s:")?;
        out.flush()?;
        let until = tokio::time::Instant::now() + std::time::Duration::from_secs(watch);
        let (mut batches, mut changes) = (0, 0);
        while let Ok(Some(batch)) = tokio::time::timeout_at(until, updates.next()).await {
            batches += 1;
            for update in batch {
                changes += update.applied.len() + update.deleted.len();
                for object in &update.applied {
                    let cells: Vec<String> =
                        view.cells(object).into_iter().map(text).filter(|c| !c.is_empty()).collect();
                    writeln!(out, "  changed  {}", cells.join("  "))?;
                }
                for key in &update.deleted {
                    writeln!(out, "  deleted  {key}")?;
                }
                if let Some(WatchStatus::Failed(error)) = &update.status {
                    writeln!(out, "  watch failed: {error}")?;
                }
            }
            out.flush()?;
        }
        let total = store.snapshot(&query).map_or(0, |(objects, _)| objects.len());
        writeln!(out, "{changes} changes in {batches} batches; {total} {} now", kind.plural)?;
    }
    Ok(true)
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
        let ok = run_check(&mut out, catalog, context, list_only, None, options).await.unwrap();
        (ok, String::from_utf8(out).unwrap())
    }

    #[test]
    fn run_plan_takes_the_file_of_a_planned_automation() {
        assert_eq!(args(&["--run-plan", "/tmp/plan.json"]), Ok(Command::RunPlan { file: "/tmp/plan.json".into() }));
        assert!(args(&["--run-plan"]).is_err());
        assert!(args(&["--run-plan", "plan.json", "--context", "lab"]).is_err(), "the plan names the cluster");
    }

    #[test]
    fn attach_names_the_container_to_open_a_shell_in() {
        let parse = |args: &[&str]| parse(args.iter().map(|a| a.to_string()));
        assert_eq!(
            parse(&["--attach", "web-1", "--container", "main", "--context", "lab", "-n", "shop"]),
            Ok(Command::Attach {
                context: "lab".into(),
                namespace: Some("shop".into()),
                pod: "web-1".into(),
                container: "main".into()
            })
        );
        assert_eq!(
            parse(&["--node-shell", "worker-1", "--context", "lab"]),
            Ok(Command::NodeShell { context: "lab".into(), node: "worker-1".into() })
        );
        assert!(parse(&["--node-shell", "worker-1"]).is_err(), "the cluster is not guessed");
        assert!(parse(&["--node-shell", "worker-1", "--context", "lab", "-n", "shop"]).is_err());
        assert!(parse(&["--attach", "web-1", "--context", "lab"]).is_err(), "the container is not guessed");
        assert!(parse(&["--attach", "web-1", "--container", "main"]).is_err(), "nor the cluster");
    }

    #[test]
    fn parses_the_documented_forms() {
        assert_eq!(args(&[]), Ok(Command::Gui { context: None }));
        assert_eq!(args(&["--context", "dev"]), Ok(Command::Gui { context: Some("dev".into()) }));
        let check = |context: Option<&str>, list_only, resources| {
            Ok(Command::Check { context: context.map(String::from), list_only, resources })
        };
        assert_eq!(args(&["--check"]), check(None, false, None));
        assert_eq!(args(&["--check", "--context=dev"]), check(Some("dev"), false, None));
        assert_eq!(args(&["-c", "dev", "--check"]), check(Some("dev"), false, None));
        assert_eq!(args(&["--check", "--list"]), check(None, true, None));
        assert_eq!(args(&["--check", "--kinds"]), check(None, false, Some(Resources::Kinds)));
        assert_eq!(
            args(&["--check", "--get", "pods", "-n", "shop", "--watch", "5"]),
            check(None, false, Some(Resources::Get { kind: "pods".into(), namespace: Some("shop".into()), watch: 5 }))
        );
        assert_eq!(
            args(&["--check", "--get", "nodes"]),
            check(None, false, Some(Resources::Get { kind: "nodes".into(), namespace: None, watch: 0 }))
        );
        assert_eq!(args(&["--help"]), Ok(Command::Help));
        assert_eq!(args(&["--version"]), Ok(Command::Version));
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(args(&["--context"]).is_err());
        assert!(args(&["--context="]).is_err());
        assert!(args(&["--list"]).is_err());
        assert!(args(&["--kinds"]).is_err());
        assert!(args(&["--get", "pods"]).is_err());
        assert!(args(&["--check", "--get"]).is_err());
        assert!(args(&["--check", "--kinds", "--get", "pods"]).is_err());
        assert!(args(&["--check", "--namespace", "shop"]).is_err());
        assert!(args(&["--check", "--get", "pods", "--watch", "soon"]).is_err());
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
