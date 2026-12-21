//! What a directory of a container holds, read from what `ls` printed.
//!
//! Images differ in their `ls`: GNU coreutils, BusyBox and toybox all
//! print the long format, with small differences in the date. The lines
//! are read field by field, so that a name keeps its spaces, a device
//! its two numbers and a link its target. A line that cannot be read is
//! left out and counted, never guessed at.

/// What an entry of a directory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryKind {
    Directory,
    File,
    /// A symbolic link; where it points is the entry's `target`.
    Link,
    /// A device, a socket or a named pipe: listed, never copied.
    Other,
}

impl EntryKind {
    /// The word of the Type column.
    pub fn word(self) -> &'static str {
        match self {
            EntryKind::Directory => "Directory",
            EntryKind::File => "File",
            EntryKind::Link => "Link",
            EntryKind::Other => "Special",
        }
    }
}

/// When an entry was last changed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Modified {
    /// The listing did not say.
    Unknown,
    /// As the container wrote it, where the moment cannot be worked out:
    /// `Jan  5 10:11` or `Jan  5  2024`.
    Text(String),
    /// Seconds since the Unix epoch.
    At(i64),
}

/// One entry of a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    /// In bytes; a device has none, and a listing made without `ls`
    /// says none.
    pub size: Option<u64>,
    /// As `ls` writes it, `drwxr-xr-x`; empty when the listing did not say.
    pub mode: String,
    pub modified: Modified,
    /// Where a link points.
    pub target: Option<String>,
    /// What a link leads to, where that could be found out: a
    /// directory, a file or something special. `None` for what is not a
    /// link, and for a link that leads nowhere that can be reached.
    pub leads_to: Option<EntryKind>,
    /// A link that was followed and led nowhere: there is nothing to
    /// look at or to copy.
    pub broken: bool,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Directory
    }

    /// What the entry is for someone who opens it: a link counts as
    /// what it leads to, and as a link only while that is not known.
    pub fn opens_as(&self) -> EntryKind {
        match self.kind {
            EntryKind::Link => self.leads_to.unwrap_or(EntryKind::Link),
            kind => kind,
        }
    }
}

/// The entries `ls -lA` printed, in its order, and how many lines could
/// not be read. `.` and `..` are left out.
pub fn parse_long(output: &str) -> (Vec<Entry>, usize) {
    let mut entries = Vec::new();
    let mut unread = 0;
    for line in output.lines() {
        let line = line.trim_end_matches('\r');
        // The first line of a directory is its block count.
        if line.is_empty() || line.starts_with("total ") {
            continue;
        }
        match parse_line(line) {
            Some(entry) if entry.name == "." || entry.name == ".." => {}
            Some(entry) => entries.push(entry),
            None => unread += 1,
        }
    }
    (entries, unread)
}

/// The next field of a line: what stands before the next space, after
/// any spaces before it.
fn field<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let from = rest.trim_start_matches(' ');
    if from.is_empty() {
        return None;
    }
    let end = from.find(' ').unwrap_or(from.len());
    let (field, after) = from.split_at(end);
    *rest = after;
    Some(field)
}

/// Whether a field is the permissions `ls` writes: the type letter, nine
/// permission letters, and a mark for ACLs or a security context after
/// them on some systems.
fn is_mode(field: &str) -> bool {
    let bytes = field.as_bytes();
    (10..=11).contains(&bytes.len())
        && b"-dlcbpsDw".contains(&bytes[0])
        && bytes[1..10].iter().all(|byte| b"rwxsStT-".contains(byte))
}

fn is_iso_date(field: &str) -> bool {
    let bytes = field.as_bytes();
    bytes.len() == 10
        && bytes
            .iter()
            .enumerate()
            .all(|(at, byte)| if at == 4 || at == 7 { *byte == b'-' } else { byte.is_ascii_digit() })
}

/// `+0100` or `-0330` as seconds east of UTC.
fn offset(field: &str) -> Option<i64> {
    let bytes = field.as_bytes();
    if bytes.len() != 5 || !bytes[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let sign = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (hours, minutes) = (field[1..3].parse::<i64>().ok()?, field[3..5].parse::<i64>().ok()?);
    Some(sign * (hours * 3600 + minutes * 60))
}

/// Days from 1970-01-01 to a date of the Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The moment of `2026-01-05`, `10:11:12.123456789` (seconds and their
/// fraction may be missing) at `east` seconds east of UTC.
fn moment(date: &str, time: &str, east: i64) -> Option<i64> {
    let mut parts = date.split('-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let time = time.split('.').next()?;
    let mut parts = time.split(':').map(|part| part.parse::<i64>().ok());
    let (hour, minute) = (parts.next()??, parts.next()??);
    let second = parts.next().flatten().unwrap_or(0);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - east)
}

fn kind_of(letter: u8) -> EntryKind {
    match letter {
        b'd' => EntryKind::Directory,
        b'-' => EntryKind::File,
        b'l' => EntryKind::Link,
        _ => EntryKind::Other,
    }
}

/// One line of `ls -l`: permissions, links, owner, group, size (or the
/// two numbers of a device), the date in one of its forms, the name.
fn parse_line(line: &str) -> Option<Entry> {
    let mut rest = line;
    let mode = field(&mut rest).filter(|mode| is_mode(mode))?;
    let _links = field(&mut rest)?;
    let _owner = field(&mut rest)?;
    let _group = field(&mut rest)?;
    let size = field(&mut rest)?;
    let size = if size.ends_with(',') {
        // A device: major, minor.
        field(&mut rest)?;
        None
    } else {
        Some(size.parse::<u64>().ok()?)
    };
    let first = field(&mut rest)?;
    let modified = if is_iso_date(first) {
        let time = field(&mut rest)?;
        // The zone follows with `--full-time`; some styles leave it out.
        let mut ahead = rest;
        let east = field(&mut ahead).and_then(offset);
        if east.is_some() {
            rest = ahead;
        }
        match moment(first, time, east.unwrap_or(0)) {
            Some(at) => Modified::At(at),
            None => Modified::Text(format!("{first} {time}")),
        }
    } else {
        // Month, day, and the time or the year.
        let (day, last) = (field(&mut rest)?, field(&mut rest)?);
        Modified::Text(format!("{first} {day:>2} {last:>5}"))
    };
    // One space parts the date from the name; more belong to the name.
    let name = rest.strip_prefix(' ')?;
    if name.is_empty() {
        return None;
    }
    let kind = kind_of(mode.as_bytes()[0]);
    let (name, target) = match (kind, name.split_once(" -> ")) {
        (EntryKind::Link, Some((name, target))) => (name, Some(target.to_string())),
        _ => (name, None),
    };
    let (name, mode) = (name.to_string(), mode[..10].to_string());
    Some(Entry { name, kind, size, mode, modified, target, leads_to: None, broken: false })
}

/// Say what the links among `entries` lead to, from the same directory
/// listed with `ls -L`, which follows links: there a link to a
/// directory is a directory. A link that leads nowhere is listed as a
/// link still, or not at all, and stays unknown.
pub fn resolve_links(entries: &mut [Entry], followed: &str) {
    let (followed, _) = parse_long(followed);
    for entry in entries.iter_mut().filter(|entry| entry.kind == EntryKind::Link) {
        entry.leads_to = followed
            .iter()
            .find(|other| other.name == entry.name)
            .map(|other| other.kind)
            .filter(|kind| *kind != EntryKind::Link);
        entry.broken = entry.leads_to.is_none();
    }
}

/// The script that lists a directory with nothing but a shell, for an
/// image that has one and no `ls`: a letter for what each entry is, a
/// space, its name.
pub const SHELL_LISTING: &str = r#"cd -- "$1" || exit 2
for f in .* *; do
  [ "$f" = . ] && continue
  [ "$f" = .. ] && continue
  if [ -L "$f" ]; then k=l
  elif [ -d "$f" ]; then k=d
  elif [ -f "$f" ]; then k=-
  elif [ -e "$f" ]; then k=o
  else continue
  fi
  printf '%s %s\n' "$k" "$f"
done"#;

/// The entries [`SHELL_LISTING`] printed: names and what they are, no
/// sizes, permissions or dates.
pub fn parse_names(output: &str) -> Vec<Entry> {
    output
        .lines()
        .filter_map(|line| {
            let (letter, name) = line.split_once(' ')?;
            let kind = match letter {
                "d" => EntryKind::Directory,
                "-" => EntryKind::File,
                "l" => EntryKind::Link,
                "o" => EntryKind::Other,
                _ => return None,
            };
            (!name.is_empty()).then(|| Entry {
                name: name.to_string(),
                kind,
                size: None,
                mode: String::new(),
                modified: Modified::Unknown,
                target: None,
                leads_to: None,
                broken: false,
            })
        })
        .collect()
}

/// Directories first, links to directories among them, then by name
/// without regard to case: the order a file manager lists in.
pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        let key = |entry: &Entry| (entry.opens_as() != EntryKind::Directory, entry.name.to_lowercase());
        key(a).cmp(&key(b)).then_with(|| a.name.cmp(&b.name))
    });
}

/// A column a listing can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Mode,
    Modified,
}

/// Sort a listing by a column, as a file manager does: directories stay
/// first, links to directories among them, whichever way the column is
/// sorted, and inside each group the entries go by the column, then by
/// name. Sizes go by their bytes, dates from the oldest to the newest
/// (a date the container wrote in words after those that are known, by
/// its text), and an entry that has no value in the column comes last.
pub fn sort_by(entries: &mut Vec<Entry>, column: Column, descending: bool) {
    use crate::sort;
    use crate::view::CellValue;
    let key = |entry: &Entry| match column {
        Column::Name => sort::text(&entry.name),
        // Only a file has a size worth comparing.
        Column::Size => match (entry.kind, entry.size) {
            (EntryKind::File, Some(size)) => CellValue::Number(i64::try_from(size).unwrap_or(i64::MAX)),
            _ => CellValue::Empty,
        },
        Column::Mode => sort::text(&entry.mode),
        Column::Modified => match &entry.modified {
            Modified::At(seconds) => CellValue::Number(*seconds),
            Modified::Text(text) => sort::text(text),
            Modified::Unknown => CellValue::Empty,
        },
    };
    let (mut directories, mut others): (Vec<Entry>, Vec<Entry>) =
        std::mem::take(entries).into_iter().partition(|entry| entry.opens_as() == EntryKind::Directory);
    for group in [&mut directories, &mut others] {
        sort::rows(group, descending, key, |entry| entry.name.clone());
    }
    entries.extend(directories);
    entries.extend(others);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn gnu_full_time_lines_are_read_field_by_field() {
        let output = "total 24\n\
            drwxr-xr-x 2 0 0 4096 2026-12-01 10:11:12.123456789 +0000 .\n\
            drwxr-xr-x 1 0 0 4096 2026-12-01 10:11:12.123456789 +0000 ..\n\
            drwxr-xr-x  2    0    0  4096 2026-12-01 10:11:12.000000000 +0000 conf.d\n\
            -rw-r--r--  1 1000 1000 12345678901 2026-01-05 08:00:00.500000000 +0100 big file.bin\n\
            lrwxrwxrwx  1    0    0     7 2024-02-29 23:59:59.000000000 +0000 bin -> usr/bin\n\
            crw-rw-rw-  1    0    0  1, 3 2026-12-01 10:11:12.000000000 +0000 null\n\
            -rwsr-xr-x+ 1    0    0    10 2026-12-01 10:11:12.000000000 +0000  leading space\n";
        let (entries, unread) = parse_long(output);
        assert_eq!(unread, 0);
        assert_eq!(names(&entries), ["conf.d", "big file.bin", "bin", "null", " leading space"]);
        assert_eq!(entries[0].kind, EntryKind::Directory);
        assert_eq!(entries[0].mode, "drwxr-xr-x");
        // 2026-12-01T10:11:12Z.
        assert_eq!(entries[0].modified, Modified::At(1_796_119_872));
        assert_eq!(entries[1].size, Some(12_345_678_901));
        // 08:00 at +01:00 is 07:00 UTC.
        assert_eq!(entries[1].modified, Modified::At(days_from_civil(2026, 1, 5) * 86_400 + 7 * 3600));
        assert_eq!((entries[2].kind, entries[2].target.as_deref()), (EntryKind::Link, Some("usr/bin")));
        // A leap day.
        assert_eq!(entries[2].modified, Modified::At(1_709_251_199));
        assert_eq!((entries[3].kind, entries[3].size), (EntryKind::Other, None));
        // The mark for ACLs is not part of the permissions shown.
        assert_eq!(entries[4].mode, "-rwsr-xr-x");
    }

    #[test]
    fn busybox_and_plain_dates_are_read_too() {
        // BusyBox `--full-time` has no fraction.
        let busybox = "-rw-r--r--    1 0        0              104 2026-11-30 09:00:01 +0000 hosts\n\
            lrwxrwxrwx    1 0        0               12 2026-11-30 09:00:01 +0000 mtab -> /proc/mounts\n";
        let (entries, unread) = parse_long(busybox);
        assert_eq!((entries.len(), unread), (2, 0));
        assert_eq!(entries[0].modified, Modified::At(days_from_civil(2026, 11, 30) * 86_400 + 9 * 3600 + 1));
        assert_eq!(entries[1].target.as_deref(), Some("/proc/mounts"));

        // Without `--full-time`: the time for this year, the year for others.
        let plain = "-rw-r--r-- 1 0 0 104 Nov 30 09:00 hosts\n\
            drwxr-xr-x 2 0 0 4096 Jan  5  2024 old dir\n\
            -rw-r--r-- 1 0 0 7 2026-11-30 09:00 iso\n";
        let (entries, unread) = parse_long(plain);
        assert_eq!(unread, 0);
        assert_eq!(entries[0].modified, Modified::Text("Nov 30 09:00".into()));
        assert_eq!(
            (entries[1].name.as_str(), &entries[1].modified),
            ("old dir", &Modified::Text("Jan  5  2024".into()))
        );
        assert_eq!(entries[2].modified, Modified::At(days_from_civil(2026, 11, 30) * 86_400 + 9 * 3600));
    }

    #[test]
    fn lines_that_are_not_entries_are_counted_not_guessed() {
        let output = "ls: cannot access 'x': Permission denied\n\
            -rw-r--r-- 1 0 0 notanumber 2026-11-30 09:00:01 +0000 odd\n\
            -rw-r--r-- 1 0 0 1 2026-11-30 09:00:01 +0000 fine\n\
            a name with\n";
        let (entries, unread) = parse_long(output);
        assert_eq!(names(&entries), ["fine"]);
        assert_eq!(unread, 3);
        // Only a link's arrow is a target; in a file's name it stays.
        let (entries, _) = parse_long("-rw-r--r-- 1 0 0 1 2026-11-30 09:00:01 +0000 a -> b\n");
        assert_eq!((entries[0].name.as_str(), entries[0].target.as_ref()), ("a -> b", None));
    }

    #[test]
    fn links_say_what_they_lead_to_once_followed() {
        let (mut entries, _) = parse_long(
            "lrwxrwxrwx 1 0 0 7 2026-11-30 09:00:01 +0000 bin -> usr/bin\n\
             lrwxrwxrwx 1 0 0 9 2026-11-30 09:00:01 +0000 cert.pem -> certs/all\n\
             lrwxrwxrwx 1 0 0 4 2026-11-30 09:00:01 +0000 gone -> nope\n\
             lrwxrwxrwx 1 0 0 4 2026-11-30 09:00:01 +0000 lost -> nope\n\
             lrwxrwxrwx 1 0 0 9 2026-11-30 09:00:01 +0000 null -> /dev/null\n\
             -rw-r--r-- 1 0 0 1 2026-11-30 09:00:01 +0000 plain\n",
        );
        // GNU writes question marks for a link it cannot follow, BusyBox
        // lists it as the link it is, and some leave it out.
        let followed = "ls: cannot access 'gone': No such file or directory\n\
            drwxr-xr-x 2 0 0 4096 Nov 30 09:00 bin\n\
            -rw-r--r-- 1 0 0 200000 Nov 30 09:00 cert.pem\n\
            l????????? ? ? ? ?            ? gone\n\
            lrwxrwxrwx 1 0 0 4 Nov 30 09:00 lost -> nope\n\
            crw-rw-rw- 1 0 0 1, 3 Nov 30 09:00 null\n\
            -rw-r--r-- 1 0 0 1 Nov 30 09:00 plain\n";
        resolve_links(&mut entries, followed);
        let leads: Vec<_> =
            entries.iter().map(|entry| (entry.name.as_str(), entry.leads_to, entry.opens_as())).collect();
        assert_eq!(
            leads,
            [
                ("bin", Some(EntryKind::Directory), EntryKind::Directory),
                ("cert.pem", Some(EntryKind::File), EntryKind::File),
                ("gone", None, EntryKind::Link),
                ("lost", None, EntryKind::Link),
                ("null", Some(EntryKind::Other), EntryKind::Other),
                ("plain", None, EntryKind::File),
            ]
        );
        let broken: Vec<&str> = entries.iter().filter(|entry| entry.broken).map(|entry| entry.name.as_str()).collect();
        assert_eq!(broken, ["gone", "lost"]);
        // The link keeps its own size and target.
        assert_eq!((entries[1].size, entries[1].target.as_deref()), (Some(9), Some("certs/all")));
    }

    #[test]
    fn a_listing_made_by_the_shell_has_names_and_kinds() {
        let entries = parse_names("d etc\n- a file\nl bin\no fifo\n? what\n\n");
        assert_eq!(names(&entries), ["etc", "a file", "bin", "fifo"]);
        assert_eq!(entries[1].kind, EntryKind::File);
        assert_eq!((entries[0].size, &entries[0].modified), (None, &Modified::Unknown));
    }

    #[test]
    fn directories_come_first_then_names_whatever_their_case() {
        let (mut entries, _) = parse_long(
            "-rw-r--r-- 1 0 0 1 2026-11-30 09:00:01 +0000 b\n\
             drwxr-xr-x 1 0 0 1 2026-11-30 09:00:01 +0000 Zed\n\
             -rw-r--r-- 1 0 0 1 2026-11-30 09:00:01 +0000 A\n\
             drwxr-xr-x 1 0 0 1 2026-11-30 09:00:01 +0000 etc\n",
        );
        sort(&mut entries);
        assert_eq!(names(&entries), ["etc", "Zed", "A", "b"]);
    }

    #[test]
    fn a_listing_sorts_by_a_column_with_directories_still_first() {
        let (mut entries, _) = parse_long(
            "-rw-r--r-- 1 0 0 900 2026-11-30 09:00:01 +0000 b.log\n\
             drwxr-xr-x 1 0 0 4096 2026-11-02 09:00:01 +0000 Zed\n\
             -rw------- 1 0 0 12000 2026-10-01 09:00:01 +0000 A.txt\n\
             drwx------ 1 0 0 64 2026-11-20 09:00:01 +0000 etc\n\
             -rw-r--r-- 1 0 0 900 2026-12-01 09:00:01 +0000 a.log\n",
        );
        sort_by(&mut entries, Column::Size, false);
        assert_eq!(names(&entries), ["etc", "Zed", "a.log", "b.log", "A.txt"], "by bytes, then by name");
        sort_by(&mut entries, Column::Size, true);
        assert_eq!(names(&entries), ["etc", "Zed", "A.txt", "a.log", "b.log"]);
        sort_by(&mut entries, Column::Modified, false);
        assert_eq!(names(&entries), ["Zed", "etc", "A.txt", "b.log", "a.log"], "the oldest first");
        sort_by(&mut entries, Column::Modified, true);
        assert_eq!(names(&entries), ["etc", "Zed", "a.log", "b.log", "A.txt"]);
        sort_by(&mut entries, Column::Name, true);
        assert_eq!(names(&entries), ["Zed", "etc", "b.log", "A.txt", "a.log"]);
        sort_by(&mut entries, Column::Mode, false);
        assert_eq!(names(&entries), ["etc", "Zed", "A.txt", "a.log", "b.log"]);
    }
}
