//! The `PATH` of the user's shell, for a Plancia that was not started
//! from one.
//!
//! A program opened from the Finder, the Dock or a desktop launcher does
//! not get the `PATH` a terminal has: on macOS it is `/usr/bin:/bin:
//! /usr/sbin:/sbin`, without Homebrew or a cloud SDK, and on Linux it
//! lacks what the shell's own files add. The login command a kubeconfig
//! names (`aws`, `gke-gcloud-auth-plugin`, `kubelogin`...), `helm` and
//! `kubectl` are then not found, although they are in a terminal.
//!
//! [`start`] asks the user's login shell for its `PATH` on a thread of
//! its own, so the window does not wait for it; [`path`] is the answer,
//! for whoever starts a program. Plancia's own environment is never
//! changed (that is not safe once there are threads): the `PATH` is
//! handed to each program started.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// How long the shell may take to answer. Past it the usual places are
/// still added, so a shell with slow start files costs only this once.
const LIMIT: Duration = Duration::from_secs(4);

static PENDING: Mutex<Option<std::thread::JoinHandle<Option<OsString>>>> = Mutex::new(None);
static FOUND: OnceLock<Option<OsString>> = OnceLock::new();

/// Start to find the shell's `PATH`, unless Plancia was started from a
/// terminal, where it already has it. Call it once, early in `main`; it
/// returns at once.
pub fn start() {
    if !cfg!(unix) || from_terminal() {
        return;
    }
    let Ok(mut pending) = PENDING.lock() else { return };
    if pending.is_none() && FOUND.get().is_none() {
        *pending = std::thread::Builder::new().name("shell-env".into()).spawn(find).ok();
    }
}

/// The `PATH` to give to a program Plancia starts: the shell's, then
/// Plancia's own, then the usual places of command-line tools. `None`
/// when Plancia's own is the one to use: it was started from a terminal,
/// or [`start`] was never called. Waits for the shell's answer the first
/// time, for [`LIMIT`] at most, so do not call it before it is needed.
pub fn path() -> Option<OsString> {
    FOUND
        .get_or_init(|| {
            let handle = PENDING.lock().ok().and_then(|mut pending| pending.take());
            handle.and_then(|handle| handle.join().ok().flatten())
        })
        .clone()
}

/// The `PATH` programs are looked for in: [`path`], or Plancia's own.
pub fn search_path() -> Option<OsString> {
    path().or_else(|| std::env::var_os("PATH"))
}

/// Whether a terminal started this process: it has a terminal on its
/// standard input or error, or a controlling terminal at all.
fn from_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() || std::io::stderr().is_terminal() || std::fs::File::open("/dev/tty").is_ok()
}

fn find() -> Option<OsString> {
    let own = std::env::var_os("PATH").unwrap_or_default();
    let shell = shell().and_then(|shell| ask(&shell, LIMIT));
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let usual: Vec<PathBuf> = usual_places(home.as_deref()).into_iter().filter(|dir| dir.is_dir()).collect();
    let merged = merge(shell.as_deref(), &own, &usual);
    (merged != own).then_some(merged)
}

/// The user's shell: `SHELL`, which the desktop sets too, or the one the
/// system gives a new user.
fn shell() -> Option<PathBuf> {
    let named = std::env::var_os("SHELL").map(PathBuf::from).filter(|shell| shell.is_absolute() && shell.is_file());
    let default = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" };
    named.or_else(|| Some(PathBuf::from(default)).filter(|shell| shell.is_file()))
}

const MARK: &str = "__plancia_path__";

/// Ask `shell`, started as a login and interactive one so that it reads
/// every file a terminal's shell reads, for its `PATH`. `None` when it
/// does not answer within `limit` or answers nothing usable.
fn ask(shell: &Path, limit: Duration) -> Option<OsString> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    // `printenv` is a program, so the answer is spelled the same by every
    // shell; the marks keep it apart from what the start files print.
    let script = format!("echo {MARK}; /usr/bin/printenv PATH; echo {MARK}");
    let mut command = Command::new(shell);
    command.args(["-l", "-i", "-c", &script]);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // A hint for start files that want to do less when no one is there.
    command.env("PLANCIA_RESOLVING_ENVIRONMENT", "1");
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = stdout.read_to_end(&mut said);
        let _ = sender.send(said);
    });
    let said = receiver.recv_timeout(limit);
    if said.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    between_marks(&said.ok()?)
}

/// The line between the two marks of what the shell printed.
fn between_marks(said: &[u8]) -> Option<OsString> {
    let mark = MARK.as_bytes();
    let find = |from: usize| said[from..].windows(mark.len()).position(|window| window == mark).map(|at| at + from);
    let start = find(0)? + mark.len();
    let end = find(start)?;
    let line = said[start..end].trim_ascii();
    if line.is_empty() || line.contains(&b'\n') {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(OsString::from_vec(line.to_vec()))
    }
    #[cfg(not(unix))]
    {
        String::from_utf8(line.to_vec()).ok().map(OsString::from)
    }
}

/// Where command-line tools are installed without the system's `PATH`
/// naming the place. They come last, so they only add what was missing.
fn usual_places(home: Option<&Path>) -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/home/linuxbrew/.linuxbrew/bin",
        "/snap/bin",
        "/run/current-system/sw/bin",
        "/nix/var/nix/profiles/default/bin",
        "/opt/homebrew/share/google-cloud-sdk/bin",
        "/usr/local/share/google-cloud-sdk/bin",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = home {
        let under = [
            ".local/bin",
            "bin",
            "google-cloud-sdk/bin",
            ".krew/bin",
            ".rd/bin",
            ".docker/bin",
            ".nix-profile/bin",
            ".asdf/shims",
            ".local/share/mise/shims",
            ".cargo/bin",
            "go/bin",
        ];
        places.extend(under.iter().map(|dir| home.join(dir)));
    }
    places
}

/// One `PATH` of the shell's, Plancia's own and the usual places, in
/// that order, each folder once.
fn merge(shell: Option<&OsStr>, own: &OsStr, usual: &[PathBuf]) -> OsString {
    let mut folders: Vec<PathBuf> = Vec::new();
    let listed = shell.into_iter().flat_map(std::env::split_paths).chain(std::env::split_paths(own));
    for folder in listed.chain(usual.iter().cloned()) {
        if !folder.as_os_str().is_empty() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    // A folder with the separator in its name cannot be in a `PATH`.
    std::env::join_paths(&folders).unwrap_or_else(|_| own.to_os_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_the_line_between_the_marks() {
        let said = format!("welcome back\n{MARK}\n/opt/homebrew/bin:/usr/bin\n{MARK}\nbye\n");
        assert_eq!(between_marks(said.as_bytes()), Some(OsString::from("/opt/homebrew/bin:/usr/bin")));
    }

    #[test]
    fn an_answer_without_both_marks_or_without_a_path_is_none() {
        assert_eq!(between_marks(b"/usr/bin\n"), None);
        assert_eq!(between_marks(format!("{MARK}\n/usr/bin\n").as_bytes()), None);
        assert_eq!(between_marks(format!("{MARK}\n\n{MARK}\n").as_bytes()), None);
        assert_eq!(between_marks(format!("{MARK}\n/a\n/b\n{MARK}\n").as_bytes()), None);
    }

    #[test]
    fn the_shell_comes_first_and_no_folder_twice() {
        let merged = merge(
            Some(OsStr::new("/opt/homebrew/bin:/usr/bin")),
            OsStr::new("/usr/bin:/bin"),
            &[PathBuf::from("/usr/local/bin"), PathBuf::from("/opt/homebrew/bin")],
        );
        assert_eq!(merged, OsString::from("/opt/homebrew/bin:/usr/bin:/bin:/usr/local/bin"));
    }

    #[test]
    fn without_a_shell_the_usual_places_follow_the_own_path() {
        let merged = merge(None, OsStr::new("/usr/bin::/bin"), &[PathBuf::from("/usr/local/bin")]);
        assert_eq!(merged, OsString::from("/usr/bin:/bin:/usr/local/bin"));
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_is_asked_for_its_path() {
        // `sh` reads no start file that changes the PATH given to it
        // here... unless the machine's profile does, so only what must
        // hold is checked: an answer, with folders in it.
        let answer = ask(Path::new("/bin/sh"), Duration::from_secs(20)).expect("sh answers");
        assert!(std::env::split_paths(&answer).any(|folder| folder.is_absolute()), "{answer:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_that_does_not_answer_is_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let slow = dir.path().join("slow");
        std::fs::write(&slow, "#!/bin/sh\nexec sleep 30\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let before = std::time::Instant::now();
        assert_eq!(ask(&slow, Duration::from_millis(200)), None);
        assert!(before.elapsed() < Duration::from_secs(10));
    }
}
