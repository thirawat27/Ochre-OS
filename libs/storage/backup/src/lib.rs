//! A backup of the home folder: one archive (`.tar.gz`, so that any computer can unpack it) on
//! another volume, and the way back.
//!
//! The first entry of the archive, [`MARK`], tells what it is. The last one, [`END`], tells that
//! nothing is missing, and which files could not be read to their end. A new archive is read
//! again and compared before it gets its name; an old one is read as a whole before the first file
//! comes out of it, so a damaged one changes nothing.
//!
//! Links are saved as links and never followed, neither on the way out nor on the way back.
//! Everything goes through memory in small parts, so the size of a file does not matter.

mod files;
mod gzip;
mod restore;
mod save;
mod system;
mod tar;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};

pub use files::{Files, Info, Kind, Out};
pub use restore::{Restored, restore};
pub use save::{Saved, save};
pub use system::{System, places};

use tar::Head;

/// The first and the last entry of an archive.
const MARK: &str = ".ochre-backup";
const END: &str = ".ochre-backup-end";
const VERSION: u32 = 1;
/// The largest first or last entry.
const MOST_TEXT: u64 = 1 << 20;
/// Names that are kept of what went wrong.
const MOST_NAMES: usize = 1000;

/// What a backup leaves out, from the home folder: the accounts and keys of this computer, the
/// trash and reports of crashes. A folder `cache` in one of a program is left out as well.
const LEFT_OUT: [&str; 7] = [".ochre", ".trash", "logs", ".cache", "lost+found", restore::STAGE, MARK];

/// The name of a new archive.
pub fn file_name(year: i32, month: u32, day: u32) -> String {
    format!("ochre-backup-{year}-{month:02}-{day:02}.tar.gz")
}

/// `name` in a folder, or with a number if there is such a file already.
pub fn free_name(files: &dyn Files, folder: &str, name: &str) -> String {
    let stem = name.strip_suffix(".tar.gz").unwrap_or(name);
    let named = |i: u32| join(folder, &if i < 2 { name.to_owned() } else { format!("{stem}-{i}.tar.gz") });
    (1..1000).map(named).find(|p| files.info(p).is_err()).unwrap_or_else(|| named(1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Saving,
    Checking,
    Restoring,
}

/// How far the work is.
#[derive(Clone, Copy, Debug)]
pub struct Progress<'a> {
    pub stage: Stage,
    pub files: u64,
    pub bytes: u64,
    /// How many bytes there will be, or 0 as long as that is not known.
    pub all: u64,
    /// What is worked on, from the home folder.
    pub path: &'a str,
}

/// Hears how far the work is. When it returns `false` the work ends.
pub type Watch<'a> = &'a mut dyn FnMut(Progress) -> bool;

/// Why nothing, or not everything, was done.
#[derive(Debug)]
pub enum Wrong {
    /// The archive would be on the disk that it is a copy of.
    SameVolume,
    /// There is something with this name.
    Exists,
    /// No space is left.
    Full,
    NotOurs,
    /// Made by a later version.
    Newer,
    Damaged(String),
    /// What was asked for is not in the archive.
    NotInside,
    Stopped,
    Io(String, io::Error),
}

impl Wrong {
    fn io(path: &str) -> impl FnOnce(io::Error) -> Wrong + '_ {
        |e| if matches!(e.kind(), io::ErrorKind::StorageFull | io::ErrorKind::WriteZero) { Wrong::Full } else { Wrong::Io(path.into(), e) }
    }

    /// What reading the archive says.
    fn reading(e: io::Error) -> Wrong {
        match e.kind() {
            io::ErrorKind::InvalidData => Wrong::Damaged(e.to_string()),
            io::ErrorKind::UnexpectedEof => Wrong::Damaged("the archive is cut short".into()),
            _ => Wrong::Io("the archive".into(), e),
        }
    }
}

impl std::fmt::Display for Wrong {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Wrong::SameVolume => write!(f, "a backup has to be on another disk, such as a USB stick"),
            Wrong::Exists => write!(f, "there is already a file with this name"),
            Wrong::Full => write!(f, "the disk is full"),
            Wrong::NotOurs => write!(f, "this is not a backup made by Ochre"),
            Wrong::Newer => write!(f, "the backup is from a newer Ochre"),
            Wrong::Damaged(why) => write!(f, "the backup is damaged: {why}"),
            Wrong::NotInside => write!(f, "this is not in the backup"),
            Wrong::Stopped => write!(f, "stopped"),
            Wrong::Io(path, e) => write!(f, "{path}: {e}"),
        }
    }
}

/// What an archive holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    /// When it was made, in seconds since 1970.
    pub made: u64,
    pub files: u64,
    pub folders: u64,
    pub links: u64,
    /// Size of all files.
    pub bytes: u64,
    /// Everything right in the home folder, with the size of what is in it.
    pub top: BTreeMap<String, u64>,
    /// Files that could not be read to their end when the backup was made, with `escape_default`.
    cut: BTreeSet<String>,
}

/// Reads all of an archive, compares its checksums and says what is in it.
pub fn look(files: &dyn Files, archive: &str, watch: Watch) -> Result<Contents, Wrong> {
    look_at(files, archive, watch, &mut |_| ())
}

fn look_at(files: &dyn Files, archive: &str, watch: Watch, each: &mut dyn FnMut(&Head)) -> Result<Contents, Wrong> {
    let mut c = Contents::default();
    let mut end = None;
    walk(files, archive, &mut |head, data| {
        if head.path == MARK || head.path == END {
            let text = short_text(head, data)?;
            let number = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.parse().ok());
            if head.path == MARK {
                c.made = number("time=").unwrap_or(0);
            } else {
                end = Some((number("files="), number("bytes=")));
                c.cut = text.lines().filter_map(|l| l.strip_prefix("cut=")).map(str::to_owned).collect();
            }
            return Ok(());
        }
        if !watch(Progress { stage: Stage::Checking, files: c.files, bytes: c.bytes, all: 0, path: &head.path }) {
            return Err(Wrong::Stopped);
        }
        match head.kind {
            Kind::File => c.files += 1,
            Kind::Folder => c.folders += 1,
            Kind::Link(_) => c.links += 1,
            Kind::Other => return Ok(()),
        }
        c.bytes = c.bytes.saturating_add(head.size);
        let first = head.path.split('/').next().unwrap_or_default();
        if c.top.len() < MOST_NAMES || c.top.contains_key(first) {
            *c.top.entry(first.to_owned()).or_default() += head.size;
        }
        each(head);
        Ok(())
    })?;
    match end {
        Some((files, bytes)) if (files, bytes) == (Some(c.files), Some(c.bytes)) => Ok(c),
        _ => Err(Wrong::Damaged("its end is missing".into())),
    }
}

/// The first or the last entry.
fn short_text(head: &Head, data: &mut dyn Read) -> Result<String, Wrong> {
    if head.size > MOST_TEXT {
        return Err(Wrong::Damaged("a part of it is too large".into()));
    }
    let mut text = String::new();
    data.read_to_string(&mut text).map_err(Wrong::reading)?;
    Ok(text)
}

/// Calls `each` with everything in an archive, in its order, and what it does not read is passed
/// over. That the archive is one of ours is certain before the first call.
fn walk(files: &dyn Files, archive: &str, each: &mut dyn FnMut(&Head, &mut dyn Read) -> Result<(), Wrong>) -> Result<(), Wrong> {
    let (from, _) = files.open(archive).map_err(Wrong::io(archive))?;
    let mut from = tar::Reader::new(gzip::Unpack::new(from));
    let mut first = true;
    loop {
        let head = match from.next() {
            // What is no archive at all is not a damaged backup.
            Err(e) if first && e.kind() == io::ErrorKind::InvalidData => return Err(Wrong::NotOurs),
            head => head.map_err(Wrong::reading)?,
        };
        let Some(head) = head else { break };
        if first {
            if head.path != MARK || head.kind != Kind::File {
                return Err(Wrong::NotOurs);
            }
            let text = short_text(&head, &mut from)?;
            let version = text.lines().next().and_then(|l| l.strip_prefix("ochre-backup ")?.parse::<u32>().ok()).ok_or(Wrong::NotOurs)?;
            if version > VERSION {
                return Err(Wrong::Newer);
            }
            each(&head, &mut text.as_bytes())?;
            first = false;
            continue;
        }
        each(&head, &mut from)?;
    }
    if first { Err(Wrong::NotOurs) } else { from.finish().map_err(Wrong::reading) }
}

/// Whether a path from the home folder is left out of a backup.
fn is_left_out(path: &str) -> bool {
    let mut parts = path.split('/');
    let of_a_program = parts.next().is_some_and(|p| p.starts_with('.'));
    LEFT_OUT.iter().any(|l| is_in(path, l)) || path == END || (of_a_program && parts.next() == Some("cache"))
}

/// Whether `path` is `folder` or in it.
fn is_in(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn join(folder: &str, path: &str) -> String {
    if path.is_empty() { folder.into() } else { format!("{}/{path}", folder.trim_end_matches('/')) }
}

/// Adds to a list that does not grow for ever.
fn note(list: &mut Vec<(String, String)>, path: &str, why: impl ToString) {
    if list.len() < MOST_NAMES {
        list.push((path.to_owned(), why.to_string()));
    }
}
