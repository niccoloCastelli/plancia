//! The tar archives that carry files to and from a container, the way
//! `kubectl cp` does: written and read as a stream, a block at a time, so
//! that a file of any size passes without being held in memory.
//!
//! [`pack`] writes what GNU tar and BusyBox read: ustar headers, a GNU
//! long-name entry before a name of more than 100 bytes. [`unpack`] reads
//! what they write: ustar with its prefix field, GNU long names and
//! links, pax records.
//!
//! An archive comes from a container, which is not trusted with this
//! computer: [`unpack`] writes nowhere but under the folder it is given.
//! A name that climbs out (`../`), a link that points outside, an entry
//! that would be written through a link: each is left out and named in
//! [`Unpacked::left_out`], and the rest is unpacked.

use std::io;
use std::path::{Component, Path, PathBuf};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const BLOCK: usize = 512;
/// GNU tar reads an archive in records of 20 blocks, and waits for a
/// whole one: an archive ends on a record's boundary.
const RECORD: usize = 20 * BLOCK;
/// The most a name, a link's target or a pax header may take.
const MAX_META: u64 = 1 << 20;
const CHUNK: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum TarError {
    /// What arrived is not a tar archive, or it ends early.
    #[error("{0}")]
    Malformed(String),
    /// A file of this computer could not be read or written.
    #[error("{}: {source}", path.display())]
    Local { path: PathBuf, source: io::Error },
    /// The stream to or from the container broke.
    #[error("the transfer was interrupted: {0}")]
    Stream(io::Error),
}

fn local(path: &Path) -> impl FnOnce(io::Error) -> TarError + '_ {
    move |source| TarError::Local { path: path.to_path_buf(), source }
}

/// What a transfer has moved so far, or in all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Moved {
    pub files: u64,
    /// The bytes of the files, without the archive's own blocks.
    pub bytes: u64,
}

/// What [`unpack`] did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Unpacked {
    pub moved: Moved,
    /// What was not written and why: `"../x: outside the folder"`.
    pub left_out: Vec<String>,
}

/// Where an archive is unpacked.
#[derive(Debug, Clone, Copy)]
pub enum Into<'a> {
    /// Under this folder, with the names of the archive.
    Folder(&'a Path),
    /// The first file of the archive, as this file, whatever its name.
    File(&'a Path),
}

// The fields of a header block.
const NAME: std::ops::Range<usize> = 0..100;
const MODE: std::ops::Range<usize> = 100..108;
const UID: std::ops::Range<usize> = 108..116;
const GID: std::ops::Range<usize> = 116..124;
const SIZE: std::ops::Range<usize> = 124..136;
const MTIME: std::ops::Range<usize> = 136..148;
const CHECKSUM: std::ops::Range<usize> = 148..156;
const TYPE: usize = 156;
const LINK: std::ops::Range<usize> = 157..257;
const MAGIC: std::ops::Range<usize> = 257..263;
const VERSION: std::ops::Range<usize> = 263..265;
const PREFIX: std::ops::Range<usize> = 345..500;

/// A text field: up to its first NUL.
fn text(field: &[u8]) -> String {
    let end = field.iter().position(|byte| *byte == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// A number field: octal digits, or binary when the first bit is set
/// (GNU, for a size past 8 GiB).
fn number(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|byte| byte & 0x80 != 0) {
        let mut value: u64 = (field[0] & 0x7f) as u64;
        for byte in &field[1..] {
            value = value.checked_mul(256)?.checked_add(*byte as u64)?;
        }
        return Some(value);
    }
    let digits: Vec<u8> =
        field.iter().copied().skip_while(|b| *b == b' ').take_while(|b| (b'0'..=b'7').contains(b)).collect();
    if digits.is_empty() {
        // An empty field is zero.
        return field.iter().all(|byte| matches!(byte, 0 | b' ')).then_some(0);
    }
    digits.iter().try_fold(0u64, |value, digit| value.checked_mul(8)?.checked_add((digit - b'0') as u64))
}

/// The sum of a header's bytes, its own field counted as spaces.
fn checksum(block: &[u8; BLOCK]) -> u64 {
    block.iter().enumerate().map(|(at, byte)| if CHECKSUM.contains(&at) { 32 } else { *byte as u64 }).sum()
}

fn padding(size: u64) -> u64 {
    (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64
}

/// An octal number in a field, ending in a NUL.
fn put_octal(field: &mut [u8], value: u64) {
    let width = field.len() - 1;
    let digits = format!("{value:0width$o}");
    if digits.len() > width {
        // Too large for the digits: binary, as GNU tar writes it.
        field.fill(0);
        field[0] = 0x80;
        let bytes = value.to_be_bytes();
        let at = field.len() - bytes.len();
        field[at..].copy_from_slice(&bytes);
    } else {
        field[..width].copy_from_slice(digits.as_bytes());
        field[width] = 0;
    }
}

struct Head<'a> {
    name: &'a str,
    size: u64,
    mode: u32,
    mtime: u64,
    kind: u8,
    link: &'a str,
}

/// One header block. The name and the link must fit their fields.
fn block(head: &Head) -> [u8; BLOCK] {
    let mut block = [0u8; BLOCK];
    block[..head.name.len()].copy_from_slice(head.name.as_bytes());
    put_octal(&mut block[MODE], head.mode as u64 & 0o7777);
    put_octal(&mut block[UID], 0);
    put_octal(&mut block[GID], 0);
    put_octal(&mut block[SIZE], head.size);
    put_octal(&mut block[MTIME], head.mtime);
    block[TYPE] = head.kind;
    block[LINK.start..LINK.start + head.link.len()].copy_from_slice(head.link.as_bytes());
    block[MAGIC].copy_from_slice(b"ustar\0");
    block[VERSION].copy_from_slice(b"00");
    let sum = checksum(&block);
    block[CHECKSUM].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    block
}

/// The blocks that announce an entry: its header, and before it a GNU
/// long-name or long-link entry for what does not fit the header.
fn header(head: &Head) -> Vec<u8> {
    let mut out = Vec::with_capacity(BLOCK);
    let mut long = |kind: u8, value: &str| {
        let size = value.len() as u64 + 1;
        out.extend_from_slice(&block(&Head { name: "././@LongLink", size, mode: 0o644, mtime: 0, kind, link: "" }));
        out.extend_from_slice(value.as_bytes());
        out.push(0);
        out.resize(out.len() + padding(size) as usize, 0);
    };
    let fits = |value: &str| value.len() <= 100;
    if !fits(head.link) {
        long(b'K', head.link);
    }
    if !fits(head.name) {
        long(b'L', head.name);
    }
    // The fields keep the start, cut at a character, for a reader that
    // does not know the long entries.
    let cut = |value: &'_ str| {
        let mut end = value.len().min(100);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        end
    };
    let (name, link) = (&head.name[..cut(head.name)], &head.link[..cut(head.link)]);
    out.extend_from_slice(&block(&Head { name, link, ..*head }));
    out
}

fn mtime_of(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs())
}

#[cfg(unix)]
fn mode_of(meta: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode_of(meta: &std::fs::Metadata) -> u32 {
    if meta.is_dir() { 0o755 } else { 0o644 }
}

/// The name a local path is carried under: its last part.
pub fn carried_name(path: &Path) -> Option<String> {
    path.file_name().map(|name| name.to_string_lossy().into_owned())
}

/// How much [`pack`] will carry for `sources`: every file under them,
/// and their bytes. It reads the folders, so call it off the window's
/// thread.
pub fn measure(sources: &[PathBuf]) -> io::Result<Moved> {
    let mut moved = Moved::default();
    let mut pending: Vec<(PathBuf, bool)> = sources.iter().map(|path| (path.clone(), true)).collect();
    while let Some((path, top)) = pending.pop() {
        // What was picked is followed if it is a link; inside a folder a
        // link is carried as a link.
        let meta = if top { std::fs::metadata(&path)? } else { std::fs::symlink_metadata(&path)? };
        if meta.is_dir() {
            for entry in std::fs::read_dir(&path)? {
                pending.push((entry?.path(), false));
            }
        } else if meta.is_file() {
            moved.files += 1;
            moved.bytes += meta.len();
        }
    }
    Ok(moved)
}

/// Write `sources` (files, or folders with all they hold) to `writer` as
/// one archive. Each is named by its last part, so the archive unpacks
/// into the folder it is sent to. `progress` hears what has gone so far.
pub async fn pack<W: AsyncWrite + Unpin>(
    writer: &mut W,
    sources: &[PathBuf],
    progress: &mut (dyn FnMut(Moved) + Send),
) -> Result<Moved, TarError> {
    let mut moved = Moved::default();
    let mut written: u64 = 0;
    // What is still to write, last first: a path, its name in the
    // archive, whether it was picked itself.
    let mut pending: Vec<(PathBuf, String, bool)> = Vec::new();
    for path in sources.iter().rev() {
        let name = carried_name(path).ok_or_else(|| TarError::Local {
            path: path.clone(),
            source: io::Error::new(io::ErrorKind::InvalidInput, "it has no name"),
        })?;
        pending.push((path.clone(), name, true));
    }
    let mut buffer = vec![0u8; CHUNK];
    while let Some((path, name, top)) = pending.pop() {
        let meta = if top { tokio::fs::metadata(&path).await } else { tokio::fs::symlink_metadata(&path).await };
        let meta = meta.map_err(local(&path))?;
        let (mode, mtime) = (mode_of(&meta), mtime_of(&meta));
        if meta.is_dir() {
            let head = Head { name: &format!("{name}/"), size: 0, mode, mtime, kind: b'5', link: "" };
            let bytes = header(&head);
            writer.write_all(&bytes).await.map_err(TarError::Stream)?;
            written += bytes.len() as u64;
            let mut inside = Vec::new();
            let mut reader = tokio::fs::read_dir(&path).await.map_err(local(&path))?;
            while let Some(entry) = reader.next_entry().await.map_err(local(&path))? {
                let child = entry.file_name().to_string_lossy().into_owned();
                inside.push((entry.path(), format!("{name}/{child}"), false));
            }
            // In the order of their names; the stack gives the last first.
            inside.sort_by(|a, b| b.1.cmp(&a.1));
            pending.extend(inside);
        } else if meta.is_symlink() {
            let target = tokio::fs::read_link(&path).await.map_err(local(&path))?;
            let target = target.to_string_lossy();
            let bytes = header(&Head { name: &name, size: 0, mode, mtime, kind: b'2', link: &target });
            writer.write_all(&bytes).await.map_err(TarError::Stream)?;
            written += bytes.len() as u64;
        } else if meta.is_file() {
            let size = meta.len();
            let mut file = tokio::fs::File::open(&path).await.map_err(local(&path))?;
            let bytes = header(&Head { name: &name, size, mode, mtime, kind: b'0', link: "" });
            writer.write_all(&bytes).await.map_err(TarError::Stream)?;
            written += bytes.len() as u64;
            // Exactly the size the header promised, also for a file that
            // shrinks or grows meanwhile.
            let mut left = size;
            while left > 0 {
                let want = left.min(CHUNK as u64) as usize;
                let read = file.read(&mut buffer[..want]).await.map_err(local(&path))?;
                if read == 0 {
                    buffer[..want].fill(0);
                    writer.write_all(&buffer[..want]).await.map_err(TarError::Stream)?;
                    left -= want as u64;
                    continue;
                }
                writer.write_all(&buffer[..read]).await.map_err(TarError::Stream)?;
                left -= read as u64;
                moved.bytes += read as u64;
                progress(moved);
            }
            let pad = padding(size) as usize;
            writer.write_all(&[0u8; BLOCK][..pad]).await.map_err(TarError::Stream)?;
            written += size + pad as u64;
            moved.files += 1;
            progress(moved);
        }
        // Devices, sockets and pipes are not carried.
    }
    // Two empty blocks end an archive; then up to the record's end.
    let end = 2 * BLOCK as u64;
    let tail = end + (RECORD as u64 - (written + end) % RECORD as u64) % RECORD as u64;
    writer.write_all(&vec![0u8; tail as usize]).await.map_err(TarError::Stream)?;
    writer.flush().await.map_err(TarError::Stream)?;
    Ok(moved)
}

/// The path of an archive's name under a folder: its parts without `.`
/// and empty ones. `None` for a name that climbs out with `..`, and for
/// one that names nothing.
fn contained(name: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            // A separator of another system inside a part, or a NUL.
            part if part.contains('\\') && cfg!(windows) => return None,
            part if part.contains('\0') => return None,
            part => path.push(part),
        }
    }
    (path.components().next().is_some() && path.components().all(|part| matches!(part, Component::Normal(_))))
        .then_some(path)
}

/// Whether a link at `place` (a path inside the folder) that points to
/// `target` stays inside the folder: a relative target that never
/// climbs above the folder's top.
fn link_stays_inside(place: &Path, target: &str) -> bool {
    if target.starts_with('/') || target.is_empty() {
        return false;
    }
    let mut depth = place.components().count() as i64 - 1;
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => depth += 1,
        }
    }
    true
}

/// Whether a part of `inside` on the way from `root` is a link: writing
/// through it would land wherever it points.
async fn through_a_link(root: &Path, inside: &Path) -> bool {
    let mut path = root.to_path_buf();
    let mut parts = inside.components().peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        if parts.peek().is_none() {
            break;
        }
        if tokio::fs::symlink_metadata(&path).await.is_ok_and(|meta| meta.is_symlink()) {
            return true;
        }
    }
    false
}

/// Take away what stands where an entry is to be written, when it is a
/// link: the entry replaces the link, it does not follow it.
async fn clear_link(path: &Path) {
    if tokio::fs::symlink_metadata(path).await.is_ok_and(|meta| meta.is_symlink()) {
        let _ = tokio::fs::remove_file(path).await;
    }
}

async fn read_block<R: AsyncRead + Unpin>(reader: &mut R, block: &mut [u8; BLOCK]) -> Result<bool, TarError> {
    let mut filled = 0;
    while filled < BLOCK {
        let read = reader.read(&mut block[filled..]).await.map_err(TarError::Stream)?;
        if read == 0 {
            return if filled == 0 {
                Ok(false)
            } else {
                Err(TarError::Malformed("the archive ends in the middle of a block".into()))
            };
        }
        filled += read;
    }
    Ok(true)
}

/// Read `size` bytes of an entry and the padding after them, into
/// memory: a long name or a pax header.
async fn read_meta<R: AsyncRead + Unpin>(reader: &mut R, size: u64) -> Result<Vec<u8>, TarError> {
    if size > MAX_META {
        return Err(TarError::Malformed("the archive has a name longer than any file's".into()));
    }
    let mut data = vec![0u8; (size + padding(size)) as usize];
    reader.read_exact(&mut data).await.map_err(|_| TarError::Malformed("the archive ends early".into()))?;
    data.truncate(size as usize);
    Ok(data)
}

async fn skip<R: AsyncRead + Unpin>(reader: &mut R, mut bytes: u64, buffer: &mut [u8]) -> Result<(), TarError> {
    while bytes > 0 {
        let want = bytes.min(buffer.len() as u64) as usize;
        let read = reader.read(&mut buffer[..want]).await.map_err(TarError::Stream)?;
        if read == 0 {
            return Err(TarError::Malformed("the archive ends early".into()));
        }
        bytes -= read as u64;
    }
    Ok(())
}

/// The records of a pax header: `path`, `linkpath` and `size`.
#[derive(Default)]
struct Pax {
    path: Option<String>,
    link: Option<String>,
    size: Option<u64>,
}

fn pax(data: &[u8]) -> Pax {
    let mut found = Pax::default();
    let mut rest = data;
    // Each record: its length in digits, a space, key=value, a newline.
    while let Some(space) = rest.iter().position(|byte| *byte == b' ') {
        let Some(length) = std::str::from_utf8(&rest[..space]).ok().and_then(|digits| digits.parse::<usize>().ok())
        else {
            break;
        };
        if length <= space + 1 || length > rest.len() {
            break;
        }
        let record = &rest[space + 1..length - 1];
        if let Some(equals) = record.iter().position(|byte| *byte == b'=') {
            let value = String::from_utf8_lossy(&record[equals + 1..]).into_owned();
            match &record[..equals] {
                b"path" => found.path = Some(value),
                b"linkpath" => found.link = Some(value),
                b"size" => found.size = value.parse().ok(),
                _ => {}
            }
        }
        rest = &rest[length..];
    }
    found
}

#[cfg(unix)]
async fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    // The owner can always read what was fetched; no set-uid bits.
    let _ = tokio::fs::set_permissions(path, std::fs::Permissions::from_mode((mode & 0o777) | 0o400)).await;
}

#[cfg(not(unix))]
async fn set_mode(_: &Path, _: u32) {}

/// Read an archive from `reader` and write its files where `into` says.
/// `progress` hears what has been written so far. Nothing is written
/// outside the folder (see the module's words); what is left out is in
/// the result.
pub async fn unpack<R: AsyncRead + Unpin>(
    reader: &mut R,
    into: Into<'_>,
    progress: &mut (dyn FnMut(Moved) + Send),
) -> Result<Unpacked, TarError> {
    let mut done = Unpacked::default();
    let mut block = [0u8; BLOCK];
    let mut buffer = vec![0u8; CHUNK];
    // What the entries before a header said of it.
    let (mut long_name, mut long_link, mut extended) = (None::<String>, None::<String>, Pax::default());
    let mut seen = false;
    let mut single_done = false;
    loop {
        if !read_block(reader, &mut block).await? {
            break;
        }
        if block.iter().all(|byte| *byte == 0) {
            // The end of the archive; what follows is padding.
            while reader.read(&mut buffer).await.map_err(TarError::Stream)? > 0 {}
            break;
        }
        if number(&block[CHECKSUM]) != Some(checksum(&block)) {
            return Err(TarError::Malformed(if seen {
                "the archive is damaged".into()
            } else {
                "what the container sent is not a tar archive".into()
            }));
        }
        seen = true;
        let kind = block[TYPE];
        let size = number(&block[SIZE]).ok_or_else(|| TarError::Malformed("the archive is damaged".into()))?;
        match kind {
            b'L' => {
                long_name = Some(text(&read_meta(reader, size).await?));
                continue;
            }
            b'K' => {
                long_link = Some(text(&read_meta(reader, size).await?));
                continue;
            }
            b'x' => {
                extended = pax(&read_meta(reader, size).await?);
                continue;
            }
            b'g' => {
                skip(reader, size + padding(size), &mut buffer).await?;
                continue;
            }
            _ => {}
        }
        let ustar = &block[MAGIC.start..MAGIC.start + 5] == b"ustar";
        let short = match (ustar, text(&block[PREFIX])) {
            (true, prefix) if !prefix.is_empty() && block[MAGIC.start + 5] == 0 => {
                format!("{prefix}/{}", text(&block[NAME]))
            }
            _ => text(&block[NAME]),
        };
        let pax = std::mem::take(&mut extended);
        let name = pax.path.or(long_name.take()).unwrap_or(short);
        let link = pax.link.or(long_link.take()).unwrap_or_else(|| text(&block[LINK]));
        let size = pax.size.unwrap_or(size);
        let mode = number(&block[MODE]).unwrap_or(0o644) as u32;
        let mtime = number(&block[MTIME]).unwrap_or(0);
        // Only a file has bytes after its header.
        let data = if matches!(kind, b'0' | 0 | b'7') { size } else { 0 };
        macro_rules! leave_out {
            ($why:expr) => {
                done.left_out.push(format!("{}: {}", name.strip_prefix("./").unwrap_or(&name), $why))
            };
        }

        // One file, under the name the user chose.
        if let Into::File(path) = into {
            if matches!(kind, b'0' | 0 | b'7') && !single_done {
                write_file(reader, path, data, mode, mtime, &mut buffer, &mut done.moved, progress).await?;
                single_done = true;
            } else {
                skip(reader, data + padding(data), &mut buffer).await?;
                if kind == b'5' && !single_done {
                    return Err(TarError::Malformed(format!("{name} is a directory, not a file")));
                }
            }
            continue;
        }
        let Into::Folder(root) = into else { unreachable!() };
        let Some(inside) = contained(&name) else {
            // The folder itself (`./`) needs nothing; the rest is refused.
            if !name.split('/').all(|part| part.is_empty() || part == ".") {
                leave_out!("its name leads outside the folder");
            }
            skip(reader, data + padding(data), &mut buffer).await?;
            continue;
        };
        if through_a_link(root, &inside).await {
            leave_out!("it would be written through a link");
            skip(reader, data + padding(data), &mut buffer).await?;
            continue;
        }
        let path = root.join(&inside);
        match kind {
            b'5' => {
                clear_link(&path).await;
                tokio::fs::create_dir_all(&path).await.map_err(local(&path))?;
            }
            b'0' | 0 | b'7' => {
                if let Some(parent) = path.parent() {
                    tokio::fs::create_dir_all(parent).await.map_err(local(parent))?;
                }
                clear_link(&path).await;
                write_file(reader, &path, data, mode, mtime, &mut buffer, &mut done.moved, progress).await?;
            }
            b'2' => {
                if !link_stays_inside(&inside, &link) {
                    leave_out!(&format!("a link to {link}, outside the folder"));
                } else if let Err(error) = make_link(&path, &link).await {
                    leave_out!(&format!("the link could not be made ({error})"));
                }
            }
            b'1' => {
                // A second name of a file that came earlier in the archive.
                let first = contained(&link);
                match first {
                    Some(first) if !through_a_link(root, &first).await => {
                        let first = root.join(first);
                        if let Some(parent) = path.parent() {
                            tokio::fs::create_dir_all(parent).await.map_err(local(parent))?;
                        }
                        clear_link(&path).await;
                        let _ = tokio::fs::remove_file(&path).await;
                        if tokio::fs::hard_link(&first, &path).await.is_err() {
                            match tokio::fs::copy(&first, &path).await {
                                Ok(_) => {}
                                Err(error) => {
                                    leave_out!(&format!("its other name {link} could not be copied ({error})"))
                                }
                            }
                        }
                    }
                    _ => leave_out!(&format!("another name of {link}, outside the folder")),
                }
            }
            _ => leave_out!("a device, socket or pipe"),
        }
    }
    if !seen {
        return Err(TarError::Malformed("the container sent nothing".into()));
    }
    Ok(done)
}

#[cfg(unix)]
async fn make_link(path: &Path, target: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    if tokio::fs::symlink_metadata(path).await.is_ok_and(|meta| !meta.is_dir()) {
        tokio::fs::remove_file(path).await?;
    }
    tokio::fs::symlink(target, path).await
}

#[cfg(not(unix))]
async fn make_link(_: &Path, _: &str) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "links are not made on this system"))
}

#[allow(clippy::too_many_arguments)]
async fn write_file<R: AsyncRead + Unpin>(
    reader: &mut R,
    path: &Path,
    size: u64,
    mode: u32,
    mtime: u64,
    buffer: &mut [u8],
    moved: &mut Moved,
    progress: &mut (dyn FnMut(Moved) + Send),
) -> Result<(), TarError> {
    let mut file = tokio::fs::File::create(path).await.map_err(local(path))?;
    let mut left = size;
    while left > 0 {
        let want = left.min(buffer.len() as u64) as usize;
        let read = reader.read(&mut buffer[..want]).await.map_err(TarError::Stream)?;
        if read == 0 {
            return Err(TarError::Malformed("the archive ends in the middle of a file".into()));
        }
        file.write_all(&buffer[..read]).await.map_err(local(path))?;
        left -= read as u64;
        moved.bytes += read as u64;
        progress(*moved);
    }
    file.flush().await.map_err(local(path))?;
    let file = file.into_std().await;
    if mtime > 0 {
        let _ = file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime));
    }
    drop(file);
    set_mode(path, mode).await;
    skip(reader, padding(size), buffer).await?;
    moved.files += 1;
    progress(*moved);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> impl FnMut(Moved) + Send {
        |_| {}
    }

    /// An archive made by hand, entry by entry.
    #[derive(Default)]
    struct Archive(Vec<u8>);

    impl Archive {
        fn entry(mut self, name: &str, kind: u8, link: &str, data: &[u8]) -> Self {
            let head = Head { name, size: data.len() as u64, mode: 0o644, mtime: 1_700_000_000, kind, link };
            self.0.extend_from_slice(&header(&head));
            self.0.extend_from_slice(data);
            self.0.resize(self.0.len() + padding(data.len() as u64) as usize, 0);
            self
        }
        fn file(self, name: &str, data: &[u8]) -> Self {
            self.entry(name, b'0', "", data)
        }
        fn end(mut self) -> Vec<u8> {
            self.0.extend_from_slice(&[0u8; 2 * BLOCK]);
            self.0
        }
    }

    async fn unpacked(archive: &[u8], root: &Path) -> Unpacked {
        unpack(&mut &archive[..], Into::Folder(root), &mut quiet()).await.expect("unpacks")
    }

    fn tree(root: &Path) -> Vec<String> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                let meta = std::fs::symlink_metadata(&path).unwrap();
                if meta.is_symlink() {
                    found.push(format!("{name} -> {}", std::fs::read_link(&path).unwrap().display()));
                } else if meta.is_dir() {
                    found.push(format!("{name}/"));
                    pending.push(path);
                } else {
                    found.push(name);
                }
            }
        }
        found.sort();
        found
    }

    #[tokio::test]
    async fn what_is_packed_unpacks_the_same() {
        let from = tempfile::tempdir().unwrap();
        let site = from.path().join("site");
        std::fs::create_dir_all(site.join("css/deep")).unwrap();
        std::fs::write(site.join("index.html"), b"<h1>hello</h1>").unwrap();
        std::fs::write(site.join("css/deep/empty"), b"").unwrap();
        // More than one chunk, and not a whole number of blocks.
        let big: Vec<u8> = (0..200_001u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(site.join("css/big.bin"), &big).unwrap();
        let long = "n".repeat(140);
        std::fs::write(site.join(&long), b"long").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::os::unix::fs::symlink("index.html", site.join("home")).unwrap();
            std::fs::set_permissions(site.join("index.html"), std::fs::Permissions::from_mode(0o640)).unwrap();
        }
        let alone = from.path().join("notes.txt");
        std::fs::write(&alone, b"alone").unwrap();
        let sources = [site.clone(), alone];

        assert_eq!(measure(&sources).unwrap(), Moved { files: 5, bytes: 14 + 200_001 + 4 + 5 });
        let mut archive = Vec::new();
        let mut heard = Vec::new();
        let moved = pack(&mut archive, &sources, &mut |moved| heard.push(moved)).await.unwrap();
        assert_eq!(moved, Moved { files: 5, bytes: 14 + 200_001 + 4 + 5 });
        assert_eq!(heard.last(), Some(&moved));
        assert!(heard.windows(2).all(|pair| pair[0].bytes <= pair[1].bytes), "progress only grows");
        assert_eq!(archive.len() % RECORD, 0, "an archive ends on a record's boundary");

        let to = tempfile::tempdir().unwrap();
        let done = unpacked(&archive, to.path()).await;
        assert_eq!(done.moved, moved);
        assert_eq!(done.left_out, Vec::<String>::new());
        let mut expected = vec![
            "notes.txt".to_string(),
            "site/".into(),
            "site/css/".into(),
            "site/css/big.bin".into(),
            "site/css/deep/".into(),
            "site/css/deep/empty".into(),
            "site/index.html".into(),
            format!("site/{long}"),
        ];
        if cfg!(unix) {
            expected.push("site/home -> index.html".into());
        }
        expected.sort();
        assert_eq!(tree(to.path()), expected);
        assert_eq!(std::fs::read(to.path().join("site/css/big.bin")).unwrap(), big);
        assert_eq!(std::fs::read(to.path().join("site").join(&long)).unwrap(), b"long");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(to.path().join("site/index.html")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o640, "permissions travel");
        }
        let was = std::fs::metadata(site.join("index.html")).unwrap().modified().unwrap();
        let is = std::fs::metadata(to.path().join("site/index.html")).unwrap().modified().unwrap();
        let apart = is.duration_since(was).or_else(|_| was.duration_since(is)).unwrap();
        assert!(apart.as_secs() <= 1, "the time of the last change travels");
    }

    #[tokio::test]
    async fn names_that_climb_out_are_left_out() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("into");
        std::fs::create_dir(&root).unwrap();
        let archive = Archive::default()
            .file("../escaped", b"no")
            .file("a/../../escaped", b"no")
            .file("/abs/olute", b"taken as relative")
            .file("./fine/./file", b"yes")
            .entry("./", b'5', "", b"")
            .end();
        let done = unpacked(&archive, &root).await;
        assert_eq!(tree(outer.path()), ["into/", "into/abs/", "into/abs/olute", "into/fine/", "into/fine/file"]);
        assert_eq!(done.moved.files, 2);
        assert_eq!(
            done.left_out,
            ["../escaped: its name leads outside the folder", "a/../../escaped: its name leads outside the folder"]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn links_cannot_lead_a_write_outside() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("into");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(outer.path().join("secret"), b"mine").unwrap();
        // A link that was in the folder before the archive came.
        std::os::unix::fs::symlink(outer.path(), root.join("old")).unwrap();
        let archive = Archive::default()
            // A link out of the folder, then a file through it.
            .entry("out", b'2', "..", b"")
            .file("out/planted", b"no")
            .entry("abs", b'2', "/etc", b"")
            .entry("sub/up", b'2', "../../secret", b"")
            // Through the link that was already there.
            .file("old/planted", b"no")
            // Links that stay inside are made, and may be written through
            // only as themselves.
            .entry("sub/ok", b'2', "../kept", b"")
            .file("kept", b"yes")
            // A file in place of a link replaces it, without following it.
            .entry("swap", b'2', "kept", b"")
            .file("swap", b"swapped")
            // Another name for a file outside.
            .entry("hard", b'1', "../secret", b"")
            .entry("twin", b'1', "kept", b"")
            .entry("dev", b'3', "", b"")
            .end();
        let done = unpacked(&archive, &root).await;
        assert_eq!(std::fs::read(outer.path().join("secret")).unwrap(), b"mine");
        assert!(!outer.path().join("planted").exists(), "nothing was written through a link");
        let inside: Vec<String> = tree(&root).into_iter().filter(|name| !name.starts_with("old")).collect();
        // `out` was not made, so `out/planted` is a plain file in a plain folder.
        assert_eq!(inside, ["kept", "out/", "out/planted", "sub/", "sub/ok -> ../kept", "swap", "twin"]);
        assert_eq!(std::fs::read(root.join("kept")).unwrap(), b"yes");
        assert_eq!(std::fs::read(root.join("swap")).unwrap(), b"swapped");
        assert_eq!(std::fs::read(root.join("twin")).unwrap(), b"yes");
        assert_eq!(
            done.left_out,
            [
                "out: a link to .., outside the folder",
                "abs: a link to /etc, outside the folder",
                "sub/up: a link to ../../secret, outside the folder",
                "old/planted: it would be written through a link",
                "hard: another name of ../secret, outside the folder",
                "dev: a device, socket or pipe",
            ]
        );
    }

    #[tokio::test]
    async fn one_file_is_written_under_the_name_chosen() {
        let to = tempfile::tempdir().unwrap();
        let path = to.path().join("chosen.txt");
        let archive = Archive::default().file("etc/hosts", b"127.0.0.1 localhost\n").file("other", b"x").end();
        let done = unpack(&mut &archive[..], Into::File(&path), &mut quiet()).await.unwrap();
        assert_eq!(done.moved, Moved { files: 1, bytes: 20 });
        assert_eq!(std::fs::read(&path).unwrap(), b"127.0.0.1 localhost\n");
        assert_eq!(tree(to.path()), ["chosen.txt"]);
        // A directory is not a file.
        let archive = Archive::default().entry("etc/", b'5', "", b"").end();
        let error = unpack(&mut &archive[..], Into::File(&path), &mut quiet()).await.unwrap_err();
        assert_eq!(error.to_string(), "etc/ is a directory, not a file");
    }

    #[tokio::test]
    async fn what_is_not_an_archive_is_said_so() {
        let to = tempfile::tempdir().unwrap();
        let folder = Into::Folder(to.path());
        let error = unpack(&mut &b""[..], folder, &mut quiet()).await.unwrap_err();
        assert_eq!(error.to_string(), "the container sent nothing");
        let noise = vec![b'x'; 2 * BLOCK];
        let error = unpack(&mut &noise[..], folder, &mut quiet()).await.unwrap_err();
        assert_eq!(error.to_string(), "what the container sent is not a tar archive");
        // Cut in the middle of a file.
        let whole = Archive::default().file("a", &[7u8; 2000]).end();
        let error = unpack(&mut &whole[..BLOCK + 700], folder, &mut quiet()).await.unwrap_err();
        assert_eq!(error.to_string(), "the archive ends in the middle of a file");
        assert!(tree(to.path()).len() <= 1);
    }

    #[tokio::test]
    async fn pax_and_prefix_names_and_large_sizes_are_read() {
        // A pax header gives the name and the size of the entry after it.
        let record = |key: &str, value: &str| {
            let body = format!(" {key}={value}\n");
            let mut length = body.len();
            loop {
                let whole = format!("{length}{body}");
                if whole.len() == length {
                    break whole;
                }
                length = whole.len();
            }
        };
        let extended = format!("{}{}", record("path", "deep/päx name"), record("mtime", "1700000000.5"));
        let mut archive = Archive::default().entry("PaxHeader", b'x', "", extended.as_bytes()).file("short", b"pax");
        // A ustar name split over the prefix and the name.
        let mut split = block(&Head { name: "leaf", size: 3, mode: 0o644, mtime: 0, kind: b'0', link: "" });
        split[PREFIX.start..PREFIX.start + 6].copy_from_slice(b"pre/fx");
        let sum = checksum(&split);
        split[CHECKSUM].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        archive.0.extend_from_slice(&split);
        archive.0.extend_from_slice(b"abc");
        archive.0.resize(archive.0.len() + 509, 0);
        let to = tempfile::tempdir().unwrap();
        let done = unpacked(&archive.end(), to.path()).await;
        assert_eq!(done.left_out, Vec::<String>::new());
        assert_eq!(tree(to.path()), ["deep/", "deep/päx name", "pre/", "pre/fx/", "pre/fx/leaf"]);

        // Sizes: octal, and binary past what eleven digits hold.
        let mut field = [0u8; 12];
        put_octal(&mut field, 0o777);
        assert_eq!((&field[..], number(&field)), (&b"00000000777\0"[..], Some(0o777)));
        put_octal(&mut field, 1 << 40);
        assert_eq!((field[0], number(&field)), (0x80, Some(1 << 40)));
        assert_eq!(number(b"   \0\0\0\0\0"), Some(0));
        assert_eq!(number(b"12x"), Some(0o12));
    }

    /// The system's `tar` reads what is packed here, and what it writes
    /// is unpacked here. Skipped where there is no `tar`.
    #[tokio::test]
    async fn the_archives_agree_with_the_system_tar() {
        let have = std::process::Command::new("tar").arg("--version").output().is_ok_and(|out| out.status.success());
        if !have {
            eprintln!("no tar on this system: skipped");
            return;
        }
        let from = tempfile::tempdir().unwrap();
        let long = format!("{}/{}", "d".repeat(90), "f".repeat(90));
        std::fs::create_dir_all(from.path().join("top").join("d".repeat(90))).unwrap();
        std::fs::write(from.path().join("top").join(&long), b"long name").unwrap();
        std::fs::write(from.path().join("top/a b.txt"), b"spaces").unwrap();

        // Packed here, read by tar.
        let mut archive = Vec::new();
        pack(&mut archive, &[from.path().join("top")], &mut quiet()).await.unwrap();
        let file = from.path().join("ours.tar");
        std::fs::write(&file, &archive).unwrap();
        let theirs = tempfile::tempdir().unwrap();
        let out =
            std::process::Command::new("tar").arg("-xf").arg(&file).arg("-C").arg(theirs.path()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(out.stderr.is_empty(), "tar has remarks: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(std::fs::read(theirs.path().join("top").join(&long)).unwrap(), b"long name");
        assert_eq!(std::fs::read(theirs.path().join("top/a b.txt")).unwrap(), b"spaces");

        // Written by tar, in its own format and in pax, unpacked here.
        for format in ["gnu", "pax", "ustar"] {
            let out = std::process::Command::new("tar")
                .args(["--format", format, "-cf", "-", "-C"])
                .arg(from.path())
                .arg("top")
                .output()
                .unwrap();
            if !out.status.success() {
                // Not GNU tar, or a name too long for plain ustar.
                continue;
            }
            let ours = tempfile::tempdir().unwrap();
            let done = unpacked(&out.stdout, ours.path()).await;
            assert_eq!(done.left_out, Vec::<String>::new(), "{format}");
            assert_eq!(std::fs::read(ours.path().join("top").join(&long)).unwrap(), b"long name", "{format}");
            assert_eq!(std::fs::read(ours.path().join("top/a b.txt")).unwrap(), b"spaces", "{format}");
        }
    }
}
