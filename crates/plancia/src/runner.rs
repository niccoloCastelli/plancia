//! `plancia --run-plan`: an automation, run in the terminal this process
//! runs in.
//!
//! The app plans an automation (what runs, where, with which values),
//! writes the plan to a file and shows a terminal that runs Plancia
//! itself with `--run-plan`. This process then does what the plan says:
//! a local command with a kubeconfig that points at the selected cluster
//! and namespace, a command in a container, a temporary pod, a debug
//! container. It carries keys one way and output the other, and records
//! the run: its values, its exit code and what it wrote.

use std::path::Path;
use std::process::ExitCode;

use plancia_automation::history::{self, Record};
use plancia_automation::{Mode, Plan};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, Settings};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn now() -> std::time::Duration {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
}

/// What the run wrote, for the record: the end of it when it is long.
#[derive(Default)]
struct Captured(Vec<u8>);

impl Captured {
    fn push(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
        if self.0.len() > history::OUTPUT_LIMIT * 2 {
            self.0.drain(..history::OUTPUT_LIMIT);
        }
    }
}

/// Write to the terminal and keep for the record. A terminal that went
/// away is not an error: the run is finished and recorded all the same.
async fn show(captured: &mut Captured, bytes: &[u8]) {
    captured.push(bytes);
    let mut screen = tokio::io::stdout();
    let _ = screen.write_all(bytes).await;
    let _ = screen.flush().await;
}

pub fn run(file: &Path) -> ExitCode {
    let plan = std::fs::read_to_string(file)
        .map_err(|err| err.to_string())
        .and_then(|text| serde_json::from_str::<Plan>(&text).map_err(|err| err.to_string()));
    // The plan is for this run alone.
    let _ = std::fs::remove_file(file);
    let plan = match plan {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("plancia: cannot read the plan in {}: {error}", file.display());
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("plancia: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let mut record = Record::start(&plan, now().as_secs() as i64);
    let write = |record: &Record| {
        if let Some(path) = &plan.record
            && let Err(error) = record.write(path)
        {
            eprintln!("plancia: the run is not recorded: {error}");
        }
    };
    write(&record);
    println!("\x1b[2m{}\r\n$ {}\x1b[0m\r\n\r", plan.place(), plan.command_line());

    let mut captured = Captured::default();
    let ended = runtime.block_on(carry(&plan, &mut captured));
    // Reading the standard input holds a thread that never ends by itself.
    runtime.shutdown_background();
    record.ended = Some(now().as_secs() as i64);
    record.output = history::plain(&captured.0, history::OUTPUT_LIMIT);
    match ended {
        Ok(code) => record.exit_code = Some(code),
        Err(error) => record.error = Some(error),
    }
    write(&record);
    if let Some(dir) = plan.record.as_deref().and_then(Path::parent) {
        history::prune(dir, history::KEPT);
    }
    let colour = if record.succeeded() { 32 } else { 31 };
    println!("\r\n\x1b[{colour}m{}.\x1b[0m\r", plancia_ui::widget::sentence(record.outcome()));
    match record.exit_code {
        Some(0) => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        None => ExitCode::FAILURE,
    }
}

#[cfg(not(unix))]
async fn carry(_: &Plan, _: &mut Captured) -> Result<i32, String> {
    Err("automations do not run on this system yet".to_string())
}

/// The kubeconfig files the app reads: the default ones and those added
/// in its settings.
#[cfg(unix)]
fn catalog() -> Catalog {
    let extras = plancia_core::settings::default_path()
        .map(|path| Settings::load(&path).settings.kubeconfigs)
        .unwrap_or_default();
    Catalog::load_with_extras(&extras)
}

#[cfg(unix)]
async fn carry(plan: &Plan, captured: &mut Captured) -> Result<i32, String> {
    let catalog = catalog();
    match plan.mode {
        Mode::Local => local(plan, &catalog, captured).await,
        _ => remote(plan, &catalog, captured).await,
    }
}

/// A local command. Its kubeconfig is a copy with the cluster and the
/// namespace of the plan as the current ones. An interactive command
/// gets the terminal itself, so what it writes is not in the record.
#[cfg(unix)]
async fn local(plan: &Plan, catalog: &Catalog, captured: &mut Captured) -> Result<i32, String> {
    use std::process::Stdio;
    use tokio::signal::unix::{SignalKind, signal};
    let entry = catalog.get(&plan.context).ok_or_else(|| format!("no kubeconfig has a context {}", plan.context))?;
    let kubeconfig =
        plancia_automation::local::TempKubeconfig::write(&entry.source, &plan.context, plan.namespace.as_deref())?;
    let (program, arguments) = plan.command.split_first().ok_or("the plan has no command")?;
    let mut command = tokio::process::Command::new(program);
    command
        .args(arguments)
        .env("KUBECONFIG", &kubeconfig.path)
        .env("PLANCIA_CONTEXT", &plan.context)
        .env("PLANCIA_NAMESPACE", plan.namespace.as_deref().unwrap_or_default())
        .kill_on_drop(true);
    if !plan.interactive {
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let mut child = command.spawn().map_err(|err| format!("cannot start {program}: {err}"))?;
    let failed = |err: std::io::Error| err.to_string();
    // Ctrl+C goes to the command, which shares the terminal; this
    // process stays to record how it ended.
    let mut interrupted = signal(SignalKind::interrupt()).map_err(failed)?;
    let mut hung_up = signal(SignalKind::hangup()).map_err(failed)?;
    let mut terminated = signal(SignalKind::terminate()).map_err(failed)?;
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    let (mut out_buffer, mut err_buffer) = ([0u8; 8192], [0u8; 8192]);
    let status = loop {
        tokio::select! {
            read = async { out.as_mut().unwrap().read(&mut out_buffer).await }, if out.is_some() => match read {
                Ok(count @ 1..) => show(captured, &out_buffer[..count]).await,
                _ => out = None,
            },
            read = async { err.as_mut().unwrap().read(&mut err_buffer).await }, if err.is_some() => match read {
                Ok(count @ 1..) => show(captured, &err_buffer[..count]).await,
                _ => err = None,
            },
            status = child.wait(), if out.is_none() && err.is_none() => break status.map_err(failed)?,
            _ = interrupted.recv() => {}
            _ = hung_up.recv() => {
                let _ = child.kill().await;
                return Err(history::STOPPED.to_string());
            }
            _ = terminated.recv() => {
                let _ = child.kill().await;
                return Err(history::STOPPED.to_string());
            }
        }
    };
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        (Some(code), _) => Ok(code),
        (None, Some(signal)) => Err(format!("ended by signal {signal}")),
        (None, None) => Err("ended without saying how".to_string()),
    }
}

/// A command in the cluster: in a container, a temporary pod or a debug
/// container.
#[cfg(unix)]
async fn remote(plan: &Plan, catalog: &Catalog, captured: &mut Captured) -> Result<i32, String> {
    use tokio::signal::unix::{SignalKind, signal};
    let session = ClusterSession::connect(catalog, &plan.context, ConnectOptions::default())
        .await
        .map_err(|err| err.to_string())?;
    let say = |said: String| println!("\x1b[2m{said}\x1b[0m\r");
    let failed = |err: std::io::Error| err.to_string();
    let mut hung_up = signal(SignalKind::hangup()).map_err(failed)?;
    let mut terminated = signal(SignalKind::terminate()).map_err(failed)?;
    let mut interrupted = signal(SignalKind::interrupt()).map_err(failed)?;
    let mut resized = signal(SignalKind::window_change()).map_err(failed)?;
    // A stop that arrives while a temporary pod starts is acted on once
    // it has: the pod is then known, and removed.
    let mut remote = plancia_automation::run::open(session.client(), plan, &say).await?;
    let leaves = remote.leaves();
    // With a terminal, keys go as they are pressed and Ctrl+C is a byte
    // for the command; without one, Ctrl+C stops the run.
    let raw = plan.interactive.then(crate::attach::Raw::enter).flatten();
    if let Some((columns, rows)) = crate::attach::terminal_size() {
        remote.resize(columns, rows).await;
    }
    let mut keys = tokio::io::stdin();
    let mut typed = [0u8; 1024];
    let mut typing = remote.stdin.is_some();
    let stopped = loop {
        tokio::select! {
            read = keys.read(&mut typed), if typing => match (read, remote.stdin.as_mut()) {
                (Ok(count @ 1..), Some(stdin)) => {
                    if stdin.write_all(&typed[..count]).await.is_err() {
                        typing = false;
                    }
                    let _ = stdin.flush().await;
                }
                _ => typing = false,
            },
            written = remote.output.recv() => match written {
                Some(bytes) => show(captured, &bytes).await,
                None => break false,
            },
            _ = resized.recv() => {
                if let Some((columns, rows)) = crate::attach::terminal_size() {
                    remote.resize(columns, rows).await;
                }
            }
            _ = interrupted.recv() => break true,
            _ = hung_up.recv() => break true,
            _ = terminated.recv() => break true,
        }
    };
    drop(raw);
    if stopped {
        remote.cancel().await;
        return Err(history::STOPPED.to_string());
    }
    let code = remote.finish().await;
    if let Some(leaves) = leaves {
        say(leaves);
    }
    code
}
