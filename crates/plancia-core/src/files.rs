//! The files of a container: listing a directory, reading a small file,
//! and copying files out of a container and into it, the way
//! `kubectl cp` does.
//!
//! Everything runs a command in the container through the API server
//! (`exec`), so it needs what the image has: `ls` to list, `tar` to
//! copy. Where one is missing the next best thing is tried: a listing
//! made by the shell alone, a single file fetched with `cat`. An image
//! with none of them (a distroless one) is said to have none
//! ([`FilesError::NoTools`]); nothing is installed in a container.
//!
//! Listing, reading and downloading run commands that only read, and
//! are let through on a read-only cluster like logs. [`upload`] writes
//! into the container and asks the session's gate first.
//!
//! [`upload`]: ClusterSession::upload

pub mod listing;
pub mod tar;

use std::path::{Path, PathBuf};

use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, AttachParams, AttachedProcess};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

pub use listing::{Entry, EntryKind, Modified};
pub use tar::Moved;

use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, bounded, classify};

/// The most of a listing that is read: a directory with more entries
/// than fit is shown cut, and says so.
const LISTING_LIMIT: usize = 4 << 20;
/// The pipe between the connection and a transfer: large enough that a
/// copy is not carried a kilobyte at a time.
const PIPE: usize = 256 * 1024;

/// A container of a pod.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub pod: ObjKey,
    pub container: String,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} of {}", self.container, self.pod)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FilesError {
    #[error(transparent)]
    Session(#[from] SessionError),
    /// The image has neither `ls` nor a shell.
    #[error(
        "this container has no ls and no shell, as distroless images do, so its files cannot be listed from outside"
    )]
    NoTools,
    /// The image has no tar (and, for one file, no `cat` either).
    #[error("this container has no tar, which copying needs")]
    NoTar,
    #[error("{0} is not there")]
    NotFound(String),
    #[error("{0} is not a directory")]
    NotADirectory(String),
    #[error("{0} may not be read by the user the container runs as")]
    Denied(String),
    /// What the command in the container said.
    #[error("{0}")]
    Failed(String),
    /// A file of this computer could not be read or written.
    #[error("{0}")]
    Local(String),
}

/// How much a listing says about each entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    /// Sizes, permissions and dates.
    Full,
    /// Made by the shell alone: names and what they are.
    Names,
}

/// A directory of a container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// The directory, absolute and without `.` or `..`.
    pub path: String,
    /// Directories first, then by name.
    pub entries: Vec<Entry>,
    pub detail: Detail,
    /// What the listing could not say in full: entries it may not read,
    /// lines that were not understood, a directory too long to show whole.
    pub remark: Option<String>,
}

/// The start of a text file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub text: String,
    /// The file goes on after what was read.
    pub cut: bool,
}

/// A path of a container made plain: absolute, single slashes, no `.`
/// and no `..` (each takes away the part before it).
pub fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

/// `name` inside the directory `dir`.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

/// The directory a path is in, and its last part. The root has neither.
pub fn split(path: &str) -> Option<(String, String)> {
    let path = normalize(path);
    let (dir, name) = path.rsplit_once('/')?;
    (!name.is_empty()).then(|| (if dir.is_empty() { "/".to_string() } else { dir.to_string() }, name.to_string()))
}

/// The directory above; the root is its own.
pub fn parent(path: &str) -> String {
    split(path).map_or_else(|| "/".to_string(), |(dir, _)| dir)
}

/// A size as people read it: `0 B`, `1.5 KiB`, `2.0 GiB`.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// A moment as the clock of this computer shows it: `2026-12-01 10:11`.
pub fn when(seconds: i64) -> String {
    match jiff::Timestamp::from_second(seconds) {
        Ok(moment) => moment.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string(),
        Err(_) => String::new(),
    }
}

/// A command that ran to its end in a container.
struct Ran {
    stdout: Vec<u8>,
    stderr: String,
    /// What the server said when the command did not end well.
    failure: Option<String>,
    /// More was written than the limit let through.
    cut: bool,
}

/// Whether a failure says that the program is not in the image.
fn is_missing(message: &str) -> bool {
    let message = message.to_lowercase();
    message.contains("executable file not found")
        || message.contains("no such file or directory")
        || message.contains("not found in $path")
        || message.contains("exit code 127")
}

/// Whether what `ls` said means it does not know an option.
fn is_unknown_option(stderr: &str) -> bool {
    let stderr = stderr.to_lowercase();
    ["unrecognized option", "unknown option", "invalid option", "illegal option", "usage:"]
        .iter()
        .any(|sign| stderr.contains(sign))
}

/// Read a stream to its end, keeping up to `limit` bytes.
async fn collect(mut reader: impl AsyncRead + Unpin, limit: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut buffer = vec![0u8; 16 * 1024];
    let mut cut = false;
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let room = limit.saturating_sub(kept.len()).min(read);
                kept.extend_from_slice(&buffer[..room]);
                cut |= room < read;
            }
        }
    }
    (kept, cut)
}

/// How a command ended: `None` when it ended well.
async fn ending(mut process: AttachedProcess) -> Option<String> {
    let status = process.take_status();
    let joined = process.join().await;
    match status {
        Some(status) => match status.await {
            Some(status) if status.status.as_deref() == Some("Failure") => {
                Some(status.message.unwrap_or_else(|| "the command failed".to_string()))
            }
            _ => joined.err().map(|err| err.to_string()),
        },
        None => joined.err().map(|err| err.to_string()),
    }
}

/// What a command wrote on its error stream, as one sentence without
/// the program's name before it.
fn complaint(stderr: &str, failure: Option<&str>) -> String {
    let said = stderr.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("; ");
    if said.is_empty() { failure.unwrap_or("the command failed").to_string() } else { said }
}

fn words(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| part.to_string()).collect()
}

impl ClusterSession {
    fn pods(&self, pod: &ObjKey) -> Api<Pod> {
        match &pod.namespace {
            Some(namespace) => Api::namespaced(self.client.clone(), namespace),
            None => Api::default_namespaced(self.client.clone()),
        }
    }

    /// Start `command` in a container without a terminal. `Ok(Err(_))`
    /// is the server's refusal to start it, as when the program is not
    /// in the image.
    async fn start(
        &self,
        place: &Place,
        command: &[String],
        stdin: bool,
        action: &str,
    ) -> Result<Result<AttachedProcess, String>, SessionError> {
        let params = AttachParams::default()
            .container(place.container.clone())
            .stdin(stdin)
            .stdout(true)
            .stderr(true)
            .tty(false)
            .max_stdin_buf_size(PIPE)
            .max_stdout_buf_size(PIPE)
            .max_stderr_buf_size(PIPE);
        let api = self.pods(&place.pod);
        let started =
            bounded(&self.server, self.options.request_timeout, api.exec(&place.pod.name, command, &params)).await?;
        match started {
            Ok(process) => Ok(Ok(process)),
            Err(err) => {
                let said = err.to_string();
                if is_missing(&said) { Ok(Err(said)) } else { Err(classify(err, &self.server, action)) }
            }
        }
    }

    /// Run `command` in a container to its end and keep what it wrote.
    async fn run(&self, place: &Place, command: &[String], limit: usize, action: &str) -> Result<Ran, SessionError> {
        let mut process = match self.start(place, command, false, action).await? {
            Ok(process) => process,
            Err(failure) => {
                return Ok(Ran { stdout: Vec::new(), stderr: String::new(), failure: Some(failure), cut: false });
            }
        };
        let missing =
            || SessionError::Other { action: action.to_string(), message: "the server gave no output".into() };
        let (stdout, stderr) = (process.stdout().ok_or_else(missing)?, process.stderr().ok_or_else(missing)?);
        let ((stdout, cut), (stderr, _)) = tokio::join!(collect(stdout, limit), collect(stderr, 64 * 1024));
        let failure = ending(process).await;
        Ok(Ran { stdout, stderr: String::from_utf8_lossy(&stderr).into_owned(), failure, cut })
    }

    /// What the directory `path` of a container holds.
    pub async fn list_dir(&self, place: &Place, path: &str) -> Result<Listing, FilesError> {
        let path = normalize(path);
        let action = format!("list {path} in {place}");
        // With the slash a link to a directory is followed, and a file is
        // not taken for a directory of one entry.
        let dir = if path == "/" { path.clone() } else { format!("{path}/") };
        let mut ran =
            self.run(place, &words(&["ls", "-lAn", "--full-time", "--", &dir]), LISTING_LIMIT, &action).await?;
        if ran.failure.is_some() && ran.stdout.is_empty() && is_unknown_option(&ran.stderr) {
            // An `ls` without `--full-time`: its plain dates.
            ran = self.run(place, &words(&["ls", "-lAn", "--", &dir]), LISTING_LIMIT, &action).await?;
        }
        let no_ls = ran.failure.as_deref().is_some_and(|failure| ran.stderr.is_empty() && is_missing(failure));
        if no_ls {
            return self.list_by_shell(place, &path, &dir, &action).await;
        }
        let output = String::from_utf8_lossy(&ran.stdout);
        let (mut entries, unread) = listing::parse_long(&output);
        if entries.is_empty()
            && let Some(failure) = &ran.failure
        {
            return Err(refusal(&path, &ran.stderr, failure));
        }
        if entries.iter().any(|entry| entry.kind == EntryKind::Link) {
            // What the links lead to: the same directory with the links
            // followed. Without an answer they stay links of an unknown end.
            let followed = self.run(place, &words(&["ls", "-lAnL", "--", &dir]), LISTING_LIMIT, &action).await;
            // An `ls` that could not follow at all says nothing of any.
            if let Ok(followed) = followed
                && !followed.stdout.is_empty()
            {
                listing::resolve_links(&mut entries, &String::from_utf8_lossy(&followed.stdout));
            }
        }
        listing::sort(&mut entries);
        let mut remarks = Vec::new();
        if ran.cut {
            remarks.push(format!(
                "This directory is too long to show whole: the first {} entries are here.",
                entries.len()
            ));
        }
        if ran.failure.is_some() && !ran.stderr.trim().is_empty() {
            remarks.push(crate_sentence(&complaint(&ran.stderr, None)));
        }
        if unread > 0 && !ran.cut {
            remarks.push(format!("{unread} lines of the listing could not be read and are left out."));
        }
        let remark = (!remarks.is_empty()).then(|| remarks.join(" "));
        Ok(Listing { path, entries, detail: Detail::Full, remark })
    }

    /// The listing of an image with a shell and no `ls`.
    async fn list_by_shell(&self, place: &Place, path: &str, dir: &str, action: &str) -> Result<Listing, FilesError> {
        let command = words(&["sh", "-c", listing::SHELL_LISTING, "sh", dir]);
        let ran = self.run(place, &command, LISTING_LIMIT, action).await?;
        match &ran.failure {
            Some(failure) if ran.stderr.is_empty() && is_missing(failure) => return Err(FilesError::NoTools),
            Some(failure) if ran.stdout.is_empty() => return Err(refusal(path, &ran.stderr, failure)),
            _ => {}
        }
        let mut entries = listing::parse_names(&String::from_utf8_lossy(&ran.stdout));
        listing::sort(&mut entries);
        let remark = "This container has no ls: the shell listed the names, without sizes, permissions or dates.";
        Ok(Listing { path: path.to_string(), entries, detail: Detail::Names, remark: Some(remark.to_string()) })
    }

    /// The first `limit` bytes of a file, when it is text.
    pub async fn read_text(&self, place: &Place, path: &str, limit: usize) -> Result<Preview, FilesError> {
        let path = normalize(path);
        let action = format!("read {path} in {place}");
        let mut process = match self.start(place, &words(&["cat", "--", &path]), false, &action).await? {
            Ok(process) => process,
            Err(_) => return Err(FilesError::Failed("this container has no cat to read a file with".into())),
        };
        let missing = || SessionError::Other { action: action.clone(), message: "the server gave no output".into() };
        let (mut stdout, stderr) = (process.stdout().ok_or_else(missing)?, process.stderr().ok_or_else(missing)?);
        // One byte more than wanted says whether the file goes on; the
        // rest is not waited for.
        let read = async {
            let mut kept = Vec::new();
            let mut buffer = vec![0u8; 16 * 1024];
            while kept.len() <= limit {
                match stdout.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(read) => kept.extend_from_slice(&buffer[..read]),
                }
            }
            kept
        };
        let (mut bytes, (stderr, _)) = tokio::join!(read, async {
            tokio::time::timeout(std::time::Duration::from_secs(2), collect(stderr, 16 * 1024))
                .await
                .unwrap_or_default()
        });
        let cut = bytes.len() > limit;
        if cut {
            // The command still writes: it is left, not waited for.
            process.abort();
            bytes.truncate(limit);
        } else if let Some(failure) = ending(process).await {
            let stderr = String::from_utf8_lossy(&stderr);
            if is_missing(&failure) && stderr.is_empty() {
                return Err(FilesError::Failed("this container has no cat to read a file with".into()));
            }
            return Err(refusal(&path, &stderr, &failure));
        }
        if bytes.contains(&0) {
            return Err(FilesError::Failed(format!("{path} is not a text file")));
        }
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            // A character cut at the limit is no fault of the file.
            Err(error) if cut && error.utf8_error().error_len().is_none() => {
                let valid = error.utf8_error().valid_up_to();
                String::from_utf8_lossy(&error.as_bytes()[..valid]).into_owned()
            }
            Err(_) => return Err(FilesError::Failed(format!("{path} is not a text file"))),
        };
        Ok(Preview { text, cut })
    }

    /// Copy `path` of a container to this computer: a file to the file
    /// `to`, a directory with all it holds into the folder `to`, under
    /// its own name. `progress` hears what has arrived so far.
    pub async fn download(
        &self,
        place: &Place,
        path: &str,
        directory: bool,
        to: &Path,
        progress: &mut (dyn FnMut(Moved) + Send),
    ) -> Result<tar::Unpacked, FilesError> {
        let path = normalize(path);
        let action = format!("copy {path} from {place}");
        let Some((dir, name)) = split(&path) else {
            return Err(FilesError::Failed("the root directory is copied one directory at a time".into()));
        };
        // A file is fetched as what it is, also through a link (`h`). A
        // directory is entered (so a link to one is followed) and what
        // it holds is archived, its links kept as links.
        let command = match directory {
            true => words(&["tar", "cf", "-", "-C", &path, "."]),
            false => words(&["tar", "chf", "-", "-C", &dir, "--", &name]),
        };
        // The directory arrives under its own name in the folder chosen.
        let folder = to.join(&name);
        if directory {
            tokio::fs::create_dir_all(&folder)
                .await
                .map_err(|error| FilesError::Local(format!("{}: {error}", folder.display())))?;
        }
        let mut process = match self.start(place, &command, false, &action).await? {
            Ok(process) => process,
            Err(_) if !directory => return self.download_by_cat(place, &path, to, &action, progress).await,
            Err(_) => return Err(FilesError::NoTar),
        };
        let missing = || SessionError::Other { action: action.clone(), message: "the server gave no output".into() };
        let (mut stdout, stderr) = (process.stdout().ok_or_else(missing)?, process.stderr().ok_or_else(missing)?);
        let into = if directory { tar::Into::Folder(&folder) } else { tar::Into::File(to) };
        let (unpacked, (stderr, _)) =
            tokio::join!(tar::unpack(&mut stdout, into, progress), collect(stderr, 64 * 1024));
        let stderr = String::from_utf8_lossy(&stderr).into_owned();
        // What tar says of itself, not of the files: "Removing leading
        // `/' from member names".
        let said: Vec<&str> = stderr
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.contains("Removing leading"))
            .collect();
        match unpacked {
            Ok(mut done) => {
                let failure = ending(process).await;
                if failure.is_some() || !said.is_empty() {
                    // tar went on past what it could not read.
                    done.left_out.extend(said.iter().map(|line| line.to_string()));
                    if done.moved.files == 0 && !directory {
                        return Err(refusal(&path, &stderr, failure.as_deref().unwrap_or("")));
                    }
                }
                Ok(done)
            }
            Err(tar::TarError::Malformed(_)) if !said.is_empty() => {
                let failure = ending(process).await.unwrap_or_default();
                if is_missing(&failure) && !directory {
                    return self.download_by_cat(place, &path, to, &action, progress).await;
                }
                Err(refusal(&path, &stderr, &failure))
            }
            Err(tar::TarError::Malformed(message)) => {
                let failure = ending(process).await.unwrap_or_default();
                if is_missing(&failure) {
                    if directory {
                        return Err(FilesError::NoTar);
                    }
                    return self.download_by_cat(place, &path, to, &action, progress).await;
                }
                Err(FilesError::Failed(message))
            }
            Err(error @ tar::TarError::Local { .. }) => Err(FilesError::Local(error.to_string())),
            Err(error @ tar::TarError::Stream(_)) => Err(FilesError::Failed(error.to_string())),
        }
    }

    /// One file fetched with `cat`, for an image without `tar`.
    async fn download_by_cat(
        &self,
        place: &Place,
        path: &str,
        to: &Path,
        action: &str,
        progress: &mut (dyn FnMut(Moved) + Send),
    ) -> Result<tar::Unpacked, FilesError> {
        let mut process = match self.start(place, &words(&["cat", "--", path]), false, action).await? {
            Ok(process) => process,
            Err(_) => return Err(FilesError::NoTar),
        };
        let missing =
            || SessionError::Other { action: action.to_string(), message: "the server gave no output".into() };
        let (mut stdout, stderr) = (process.stdout().ok_or_else(missing)?, process.stderr().ok_or_else(missing)?);
        let local = |error: std::io::Error| FilesError::Local(format!("{}: {error}", to.display()));
        let mut file = tokio::fs::File::create(to).await.map_err(local)?;
        let mut moved = Moved::default();
        let copy = async {
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                match stdout.read(&mut buffer).await {
                    Ok(0) | Err(_) => break Ok(()),
                    Ok(read) => {
                        file.write_all(&buffer[..read]).await?;
                        moved.bytes += read as u64;
                        progress(moved);
                    }
                }
            }
        };
        let (copied, (stderr, _)) = tokio::join!(copy, collect(stderr, 64 * 1024));
        copied.map_err(local)?;
        file.flush().await.map_err(local)?;
        drop(file);
        if let Some(failure) = ending(process).await {
            let _ = tokio::fs::remove_file(to).await;
            let stderr = String::from_utf8_lossy(&stderr);
            if is_missing(&failure) && stderr.is_empty() {
                return Err(FilesError::NoTar);
            }
            return Err(refusal(path, &stderr, &failure));
        }
        moved.files = 1;
        Ok(tar::Unpacked { moved, left_out: Vec::new() })
    }

    /// Copy files and folders of this computer into the directory `dir`
    /// of a container, each under its own name; what is there under the
    /// same name is replaced. `progress` hears what has gone so far.
    pub async fn upload(
        &self,
        place: &Place,
        dir: &str,
        sources: &[PathBuf],
        progress: &mut (dyn FnMut(Moved) + Send),
    ) -> Result<Moved, FilesError> {
        let dir = normalize(dir);
        let action = format!("copy files into {dir} in {place}");
        self.gate.allow(&action)?;
        // `-o`: the files belong to whoever the container runs as, not
        // to the owner written in the archive.
        let command = words(&["tar", "-x", "-o", "-f", "-", "-C", &dir]);
        let mut process = match self.start(place, &command, true, &action).await? {
            Ok(process) => process,
            Err(_) => return Err(FilesError::NoTar),
        };
        let missing = || SessionError::Other { action: action.clone(), message: "the server gave no input".into() };
        let mut stdin = process.stdin().ok_or_else(missing)?;
        let (stdout, stderr) = (process.stdout().ok_or_else(missing)?, process.stderr().ok_or_else(missing)?);
        let status = process.take_status();
        // The command may end before it has read everything (no room, no
        // such directory): then the writing is given up, since nothing
        // reads it any more.
        let output = async {
            let ((_, _), (stderr, _)) = tokio::join!(collect(stdout, 1024), collect(stderr, 64 * 1024));
            String::from_utf8_lossy(&stderr).into_owned()
        };
        let send = async {
            let packed = tar::pack(&mut stdin, sources, progress).await;
            // The end of the input, which tar waits for.
            let _ = stdin.shutdown().await;
            packed
        };
        tokio::pin!(output);
        tokio::pin!(send);
        let (packed, stderr) = tokio::select! {
            packed = &mut send => {
                let closing = std::time::Duration::from_secs(30);
                (Some(packed), tokio::time::timeout(closing, &mut output).await.unwrap_or_default())
            }
            stderr = &mut output => (None, stderr),
        };
        let failure = match status {
            Some(status) => match tokio::time::timeout(std::time::Duration::from_secs(10), status).await {
                Ok(Some(status)) if status.status.as_deref() == Some("Failure") => {
                    Some(status.message.unwrap_or_else(|| "the command failed".to_string()))
                }
                _ => None,
            },
            None => None,
        };
        drop(process);
        let said = stderr.trim();
        if let Some(failure) = failure {
            if is_missing(&failure) && said.is_empty() {
                return Err(FilesError::NoTar);
            }
            return Err(refusal(&dir, said, &failure));
        }
        match packed {
            Some(Ok(moved)) if said.is_empty() => Ok(moved),
            Some(Ok(_)) | None => Err(FilesError::Failed(complaint(said, Some("the container stopped reading")))),
            Some(Err(error @ tar::TarError::Local { .. })) => Err(FilesError::Local(error.to_string())),
            Some(Err(error)) => Err(FilesError::Failed(error.to_string())),
        }
    }
}

/// A sentence: a capital first, a full stop last.
fn crate_sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => return String::new(),
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// Why a command could not do its work on `path`, from what it wrote.
fn refusal(path: &str, stderr: &str, failure: &str) -> FilesError {
    let said = stderr.to_lowercase();
    if said.contains("no such file or directory") {
        FilesError::NotFound(path.to_string())
    } else if said.contains("not a directory") {
        FilesError::NotADirectory(path.to_string())
    } else if said.contains("permission denied") || said.contains("operation not permitted") {
        FilesError::Denied(path.to_string())
    } else {
        FilesError::Failed(complaint(stderr, Some(failure).filter(|failure| !failure.is_empty())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_made_plain() {
        assert_eq!(normalize(""), "/");
        assert_eq!(normalize("etc"), "/etc");
        assert_eq!(normalize("//etc/./nginx/../ssl/"), "/etc/ssl");
        assert_eq!(normalize("/../.."), "/");
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(join("/etc", "hosts"), "/etc/hosts");
        assert_eq!(split("/etc/hosts"), Some(("/etc".into(), "hosts".into())));
        assert_eq!(split("/etc"), Some(("/".into(), "etc".into())));
        assert_eq!(split("/"), None);
        assert_eq!(parent("/etc/nginx"), "/etc");
        assert_eq!(parent("/etc"), "/");
        assert_eq!(parent("/"), "/");
    }

    #[test]
    fn sizes_read_as_people_write_them() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(5 << 20), "5.0 MiB");
        assert_eq!(human_size(3 << 30), "3.0 GiB");
    }

    #[test]
    fn what_a_command_said_becomes_the_reason() {
        let no_dir = "ls: cannot access '/nope/': No such file or directory";
        assert_eq!(refusal("/nope", no_dir, "exit 2"), FilesError::NotFound("/nope".into()));
        assert_eq!(
            refusal("/etc/hosts", "ls: /etc/hosts/: Not a directory", ""),
            FilesError::NotADirectory("/etc/hosts".into())
        );
        let denied = "ls: cannot open directory '/root/': Permission denied";
        assert_eq!(refusal("/root", denied, "").to_string(), "/root may not be read by the user the container runs as");
        assert_eq!(refusal("/x", "tar: short read\n", "exit 1"), FilesError::Failed("tar: short read".into()));
        assert_eq!(
            refusal("/x", "", "command terminated with exit code 1").to_string(),
            "command terminated with exit code 1"
        );

        // The runtime's words for a program that is not in the image.
        assert!(is_missing(
            "Internal error occurred: error executing command in container: failed to exec in container: \
             failed to start exec: OCI runtime exec failed: exec failed: unable to start container process: \
             exec: \"ls\": executable file not found in $PATH: unknown"
        ));
        assert!(!is_missing("command terminated with non-zero exit code: error executing command [ls], exit code 2"));
        assert!(is_unknown_option(
            "ls: unrecognized option '--full-time'\nBusyBox v1.30 multi-call binary.\nUsage: ls"
        ));
        assert!(!is_unknown_option("ls: /nope: No such file or directory"));
        assert_eq!(crate_sentence("ls: x: Permission denied"), "Ls: x: Permission denied.");
    }
}
