//! Files and folders from one machine to the other. The same for both directions: one gives, one
//! takes. What arrives grows in a hidden folder next to its place and is moved there when it is whole,
//! so a transfer that broke off goes on where it was, and nothing that is there is ever overwritten.

use std::time::{Duration, Instant};

use abi::{open, seek};
use peers::limit::Allowance;
use peers::names;
use peers::wire::{MOST, Message, Why};
use rt::fs::{self, File};

use crate::talk::{Done, Fail, Wire};

/// Files and folders in one transfer.
pub const MOST_FILES: u32 = 100_000;
/// So long the other side may be silent.
pub const PATIENCE: Duration = Duration::from_secs(60);
/// What waits for its other half has this at the start of its name.
const HALF: &str = ".incoming-";
/// It is kept for so long (seconds).
const KEPT: u64 = 7 * 24 * 3600;
/// Always left free on the disk.
const SPARE: u64 = 16 << 20;

/// Something that is to be sent.
pub struct Offer {
    /// The whole path here.
    from: String,
    pub name: String,
    pub folder: bool,
    /// Paths below it (its own name if it is a file), whether that is a folder, and the size.
    entries: Vec<(String, bool, u64)>,
    pub bytes: u64,
    /// How many were left out, because they are links or have a name that others would refuse.
    pub left_out: usize,
}

impl Offer {
    /// Looks at what `path` is. Links are never followed. Without `hidden` files that begin with a dot
    /// are left out.
    pub fn new(path: &str, hidden: bool) -> Result<Offer, Fail> {
        let name = path.rsplit('/').next().unwrap_or_default().to_owned();
        if !names::is_file(&name) || name.starts_with('.') {
            return Err(Fail::Own(format!("{name:?} cannot be sent under this name")));
        }
        let st = fs::lstat(path)?;
        if st.is_link != 0 {
            return Err(Fail::Refused(Why::NotThere));
        }
        let mut o = Offer { from: path.into(), name, folder: st.is_dir != 0, entries: Vec::new(), bytes: 0, left_out: 0 };
        if !o.folder {
            o.add(o.name.clone(), false, st.size)?;
            return Ok(o);
        }
        // Folders come before what is in them.
        let mut open = vec![String::new()];
        while let Some(folder) = open.pop() {
            for e in fs::read_dir(&if folder.is_empty() { path.into() } else { fs::join(path, &folder) })? {
                let below = if folder.is_empty() { e.name().to_owned() } else { format!("{folder}/{}", e.name()) };
                if !hidden && e.name().starts_with('.') {
                    continue;
                }
                let known = names::is_path(&below).then(|| fs::lstat(&fs::join(path, &below)).ok()).flatten().filter(|s| s.is_link == 0);
                let Some(st) = known else {
                    o.left_out += 1;
                    continue;
                };
                o.add(below.clone(), st.is_dir != 0, st.size)?;
                if st.is_dir != 0 {
                    open.push(below);
                }
            }
        }
        Ok(o)
    }

    fn add(&mut self, path: String, folder: bool, size: u64) -> Done {
        if self.entries.len() >= MOST_FILES as usize {
            return Err(Fail::Own(format!("more than {MOST_FILES} files cannot be sent at once")));
        }
        let size = if folder { 0 } else { size };
        self.bytes += size;
        self.entries.push((path, folder, size));
        Ok(())
    }

    pub fn message(&self) -> Message {
        Message::Send { name: self.name.clone(), folder: self.folder, files: self.entries.len() as u32, bytes: self.bytes }
    }

    /// Sends everything, once the other side wants it. Returns the name that it got there.
    pub fn give(&self, wire: &mut Wire, mut seen: impl FnMut(u64)) -> Done<String> {
        let mut done = 0;
        for (path, folder, size) in &self.entries {
            wire.send(&Message::Entry { path: path.clone(), folder: *folder, size: *size })?;
            if *folder {
                continue;
            }
            let file = File::open_read(&if self.folder { fs::join(&self.from, path) } else { self.from.clone() })?;
            let Message::Have { offset, hash } = wire.recv(PATIENCE)? else { return Err(Fail::Odd) };
            let same = offset <= *size && offset > 0 && hash_of(&file, offset, wire)? == Some(hash);
            let offset = if same { offset } else { 0 };
            wire.send(&Message::Start { offset, size: *size })?;
            file.seek(offset as i64, seek::SET)?;
            let mut left = size - offset;
            done += offset;
            let mut buf = vec![0; MOST];
            while left > 0 {
                let most = left.min(MOST as u64) as usize;
                let n = file.read(&mut buf[..most])?;
                if n == 0 {
                    let _ = wire.send(&Message::Refuse(Why::Failed));
                    return Err(Fail::Own(format!("{path} became shorter meanwhile")));
                }
                wire.send(&Message::Data(buf[..n].to_vec()))?;
                (left, done) = (left - n as u64, done + n as u64);
                seen(done);
            }
        }
        wire.send(&Message::End)?;
        match wire.recv(PATIENCE)? {
            Message::Done { name } => Ok(name),
            _ => Err(Fail::Odd),
        }
    }
}

/// SHA-256 of the first `len` bytes, `None` if there are fewer. The other side hears that this one is
/// still there, since it can take long.
fn hash_of(file: &File, len: u64, wire: &mut Wire) -> Done<Option<[u8; 32]>> {
    let (mut h, mut left, mut buf) = (sha256::Sha256::new(), len, vec![0; 64 * 1024]);
    let mut told = Instant::now();
    file.seek(0, seek::SET)?;
    while left > 0 {
        let most = left.min(buf.len() as u64) as usize;
        let n = file.read(&mut buf[..most])?;
        if n == 0 {
            return Ok(None);
        }
        h.update(&buf[..n]);
        left -= n as u64;
        if told.elapsed() > Duration::from_secs(5) {
            wire.send(&Message::Alive)?;
            told = Instant::now();
        }
    }
    Ok(Some(h.finish()))
}

/// What another machine wants to send.
#[derive(Clone)]
pub struct Coming {
    pub name: String,
    pub folder: bool,
    pub files: u32,
    pub bytes: u64,
}

impl Coming {
    /// Whether it can be taken at all. The names were checked when the message was read.
    pub fn fits(&self, into: &str) -> Result<(), Why> {
        if self.files == 0 && !self.folder || self.files > MOST_FILES || !self.folder && self.files != 1 {
            return Err(Why::Odd);
        }
        let free = match fs::space(into) {
            Ok(s) => s.free,
            // What is in memory, like /tmp, does not know; it says so when it is full.
            Err(e) if e == -abi::err::EINVAL => u64::MAX,
            Err(_) => return Err(Why::Failed),
        };
        if self.bytes > free.saturating_sub(SPARE) { Err(Why::NoSpace) } else { Ok(()) }
    }

    /// Where it grows: another one for each sender and each thing.
    fn half(&self, into: &str, from: &peers::Key) -> String {
        let mut h = sha256::Sha256::new();
        h.update(from);
        h.update(&[self.folder as u8]);
        h.update(&self.files.to_le_bytes());
        h.update(&self.bytes.to_le_bytes());
        h.update(self.name.as_bytes());
        let d = h.finish();
        fs::join(into, &format!("{HALF}{}", &peers::hex(&d)[..24]))
    }

    /// Takes it into the folder `into`. Returns the name that it got.
    pub fn take(&self, wire: &mut Wire, into: &str, from: &peers::Key, seen: impl FnMut(u64)) -> Done<String> {
        let half = self.half(into, from);
        let done = self.fill(wire, &half, seen).and_then(|()| self.place(into, &half));
        match &done {
            Ok(name) => wire.send(&Message::Done { name: name.clone() })?,
            Err(Fail::Refused(_) | Fail::Gone | Fail::Late) => {}
            Err(Fail::Odd) => _ = wire.send(&Message::Refuse(Why::Odd)),
            Err(Fail::Own(e)) => {
                let full = *e == crate::why(-abi::err::ENOSPC);
                let _ = wire.send(&Message::Refuse(if full { Why::NoSpace } else { Why::Failed }));
            }
        }
        done
    }

    fn fill(&self, wire: &mut Wire, half: &str, mut seen: impl FnMut(u64)) -> Done {
        folder(half)?;
        let mut allowed = Allowance { files: self.files, bytes: self.bytes };
        let mut done = 0;
        loop {
            let (path, is_folder, size) = match wire.recv(PATIENCE)? {
                Message::Entry { path, folder, size } => (path, folder, size),
                Message::End => return Ok(()),
                _ => return Err(Fail::Odd),
            };
            // One file is only that: with the name that the user saw.
            if !allowed.take(size) || !self.folder && (is_folder || path != self.name) {
                return Err(Fail::Odd);
            }
            // The path has no way out, and there is never a link in here.
            let place = fs::join(half, &path);
            if is_folder {
                folder(&place)?;
                continue;
            }
            let file = File::open(&place, open::READ | open::WRITE | open::CREATE)?;
            let there = file.stat()?.size;
            let there = if there <= size { there } else { 0 };
            let hash = hash_of(&file, there, wire)?.unwrap_or_default();
            wire.send(&Message::Have { offset: there, hash })?;
            let Message::Start { offset, size: again } = wire.recv(PATIENCE)? else { return Err(Fail::Odd) };
            if again != size || (offset != there && offset != 0) {
                return Err(Fail::Odd);
            }
            file.set_len(offset)?;
            file.seek(offset as i64, seek::SET)?;
            let mut left = size - offset;
            done += offset;
            while left > 0 {
                let Message::Data(d) = wire.recv(PATIENCE)? else { return Err(Fail::Odd) };
                if d.is_empty() || d.len() as u64 > left {
                    return Err(Fail::Odd);
                }
                file.write_all(&d)?;
                (left, done) = (left - d.len() as u64, done + d.len() as u64);
                seen(done);
            }
            file.sync()?;
        }
    }

    /// Moves what is whole to where the user finds it, under a name that is free.
    fn place(&self, into: &str, half: &str) -> Done<String> {
        let whole = if self.folder { half.to_owned() } else { fs::join(half, &self.name) };
        if !self.folder && fs::lstat(&whole).is_err() {
            return Err(Fail::Odd);
        }
        for n in 1..10_000 {
            let name = names::numbered(&self.name, n);
            let place = fs::join(into, &name);
            if fs::lstat(&place).is_ok() {
                continue;
            }
            fs::rename(&whole, &place)?;
            if !self.folder {
                let _ = fs::remove_all(half);
            }
            return Ok(name);
        }
        Err(Fail::Own("too many files have this name".into()))
    }
}

/// Makes a folder, or takes the one that is there.
fn folder(path: &str) -> Done {
    match fs::mkdir(path) {
        Err(e) if fs::lstat(path).map_or(true, |s| s.is_dir == 0) => Err(e.into()),
        _ => Ok(()),
    }
}

/// Removes halves whose rest did not come for a week.
pub fn tidy(folder: &str) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    for e in fs::read_dir(folder).unwrap_or_default() {
        if e.name().starts_with(HALF) && e.mtime + KEPT < now {
            let _ = fs::remove_all(&fs::join(folder, e.name()));
        }
    }
}

/// A size for people.
pub fn size(bytes: u64) -> String {
    alovira::files::size(bytes)
}
