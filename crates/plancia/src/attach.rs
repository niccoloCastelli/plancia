//! `plancia --attach`: a shell in a container, in the terminal this
//! process runs in.
//!
//! The Shell tab of the app is a terminal widget that runs a local program
//! in a pseudo-terminal. That program is Plancia itself, started with
//! `--attach`: it connects to the cluster like the app does, runs a shell
//! in the container through the API server, and carries keys one way and
//! output the other. So a shell needs no `kubectl`, and what works in the
//! tab works in any terminal.

use std::process::ExitCode;

use plancia_core::{Catalog, ClusterSession, ConnectOptions, ObjKey, Settings};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The terminal put in raw mode: keys arrive as they are pressed, nothing
/// is echoed, and Ctrl+C is a byte for the remote shell. It is put back
/// when this is dropped.
#[cfg(unix)]
pub(crate) struct Raw(libc::termios);

#[cfg(unix)]
impl Raw {
    pub(crate) fn enter() -> Option<Self> {
        // SAFETY: plain calls on the standard input's file descriptor with
        // a termios that the first call fills in.
        unsafe {
            let mut state = std::mem::zeroed::<libc::termios>();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut state) != 0 {
                return None;
            }
            let saved = state;
            libc::cfmakeraw(&mut state);
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &state);
            Some(Self(saved))
        }
    }
}

#[cfg(unix)]
impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: restores the state `enter` read from the same descriptor.
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0);
        }
    }
}

/// The size of the terminal in characters, as `(columns, rows)`.
#[cfg(unix)]
pub(crate) fn terminal_size() -> Option<(u16, u16)> {
    // SAFETY: the ioctl fills the winsize it is given.
    unsafe {
        let mut size = std::mem::zeroed::<libc::winsize>();
        (libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) == 0 && size.ws_col > 0)
            .then_some((size.ws_col, size.ws_row))
    }
}

pub fn run(context: &str, namespace: Option<&str>, pod: &str, container: &str) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("plancia: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    // The same kubeconfig files the app reads: the default ones and those
    // added in its settings.
    let extras = plancia_core::settings::default_path()
        .map(|path| Settings::load(&path).settings.kubeconfigs)
        .unwrap_or_default();
    let catalog = Catalog::load_with_extras(&extras);
    let key = ObjKey::new(namespace, pod);
    let ended = runtime.block_on(bridge(&catalog, context, &key, container));
    // Reading the standard input holds a thread that never ends by itself.
    runtime.shutdown_background();
    match ended {
        Ok(()) => {
            println!("\r\nThe shell ended.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!("\r\n{}", plancia_ui::widget::sentence(error));
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
async fn bridge(_: &Catalog, _: &str, _: &ObjKey, _: &str) -> Result<(), String> {
    Err("a shell in a container is not available on this system yet".to_string())
}

#[cfg(unix)]
async fn bridge(catalog: &Catalog, context: &str, pod: &ObjKey, container: &str) -> Result<(), String> {
    use tokio::signal::unix::{SignalKind, signal};
    println!("Opening a shell in {container} of {pod}...\r");
    let session =
        ClusterSession::connect(catalog, context, ConnectOptions::default()).await.map_err(|err| err.to_string())?;
    let command: Vec<String> = plancia_core::exec::DEFAULT_SHELL.iter().map(|part| part.to_string()).collect();
    let mut shell = session.shell(pod, container, &command).await.map_err(|err| err.to_string())?;
    let _raw = Raw::enter();
    if let Some((columns, rows)) = terminal_size() {
        shell.resize(columns, rows).await;
    }
    let mut resized = signal(SignalKind::window_change()).map_err(|err| err.to_string())?;
    let (mut keys, mut screen) = (tokio::io::stdin(), tokio::io::stdout());
    let (mut typed, mut written) = ([0u8; 1024], [0u8; 8192]);
    loop {
        tokio::select! {
            read = keys.read(&mut typed) => match read {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if shell.stdin.write_all(&typed[..count]).await.is_err() {
                        break;
                    }
                    let _ = shell.stdin.flush().await;
                }
            },
            read = shell.stdout.read(&mut written) => match read {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if screen.write_all(&written[..count]).await.is_err() {
                        break;
                    }
                    let _ = screen.flush().await;
                }
            },
            _ = resized.recv() => {
                if let Some((columns, rows)) = terminal_size() {
                    shell.resize(columns, rows).await;
                }
            }
        }
    }
    drop(_raw);
    shell.wait().await
}
