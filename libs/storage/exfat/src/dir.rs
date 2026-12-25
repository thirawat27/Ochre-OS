//! Directories: finding, making, removing and renaming what is in them.

use alloc::string::String;

use alloc::vec::Vec;

use fat::cache::Src;

use crate::entry::{self, FILE, IN_USE, SIZE, Set, Stream};
use crate::{BlockDev, DirEntryInfo, Error, ExFat, MAX_DIR, Node, SECTOR_SIZE, checksum16};

/// Zeros written at once to a new cluster of a directory.
const ZEROS: u64 = 1 << 20;

/// A directory that was visited.
pub(crate) struct Dir {
    /// Its own entries.
    pub node: Node,
    pub stream: Stream,
}

/// A place in a directory, with the sector of it that was read last.
pub(crate) struct Cursor {
    stream: Stream,
    pub index: u32,
    sector: u64,
    bytes: [u8; SECTOR_SIZE],
}

/// What is at a place in a directory.
pub(crate) enum Item {
    File(Set),
    /// Entries in use of another kind: one, with those that belong to it.
    Other(Vec<u8>),
    /// The entries of a file or directory, which are damaged: those there are.
    Bad(Vec<u8>),
}

/// Where a node is: the number of its directory and its place there.
fn split(n: Node) -> (u32, u32) {
    ((n.id() >> 32) as u32, n.id() as u32)
}

fn node(dir: u32, index: u32) -> Node {
    Node::from_id(u64::from(dir) << 32 | u64::from(index))
}

impl<D: BlockDev> ExFat<D> {
    pub(crate) fn cursor(&self, stream: Stream) -> Cursor {
        Cursor { stream, index: 0, sector: u64::MAX, bytes: [0; SECTOR_SIZE] }
    }

    /// Entry `index`, or nothing after the last cluster of the directory.
    fn entry(&mut self, at: &mut Cursor, index: u32) -> Result<Option<[u8; SIZE]>, Error> {
        let pos = u64::from(index) * SIZE as u64;
        if pos >= at.stream.len {
            return Ok(None);
        }
        let sector = pos / SECTOR_SIZE as u64;
        if sector != at.sector {
            self.read_stream(&at.stream, sector * SECTOR_SIZE as u64, &mut at.bytes)?;
            at.sector = sector;
        }
        let from = pos as usize % SECTOR_SIZE;
        Ok(at.bytes[from..from + SIZE].try_into().ok())
    }

    /// What comes next in a directory, and where it begins.
    pub(crate) fn next_item(&mut self, at: &mut Cursor) -> Result<Option<(u32, Item)>, Error> {
        loop {
            let index = at.index;
            let Some(first) = self.entry(at, index)? else { return Ok(None) };
            if first[0] == 0 {
                return Ok(None);
            }
            at.index += 1;
            if first[0] & IN_USE == 0 {
                continue;
            }
            // One of these alone belongs to nothing.
            if entry::is_secondary(first[0]) {
                return Ok(Some((index, Item::Bad(first.to_vec()))));
            }
            let mut set = first.to_vec();
            // Of the critical ones only files have entries after them.
            let more = if first[0] == FILE || entry::is_benign(first[0]) { u32::from(first[1]) } else { 0 };
            for i in 1..=more {
                match self.entry(at, index + i)? {
                    Some(e) if entry::is_secondary(e[0]) => set.extend_from_slice(&e),
                    _ => return Ok(Some((index, if first[0] == FILE { Item::Bad(set) } else { Item::Other(set) }))),
                }
            }
            at.index += more;
            if first[0] != FILE {
                return Ok(Some((index, Item::Other(set))));
            }
            let set = Set(set);
            if set.sum() != u16::from_le_bytes([first[2], first[3]]) || !set.is_file() {
                return Ok(Some((index, Item::Bad(set.0))));
            }
            return Ok(Some((index, Item::File(set))));
        }
    }

    /// The entries of a file or directory.
    pub(crate) fn load(&mut self, n: Node) -> Result<Set, Error> {
        let (dir, index) = split(n);
        let mut at = self.cursor(self.dirs.get(&dir).ok_or(Error::NotFound)?.stream);
        at.index = index;
        match self.next_item(&mut at)? {
            Some((i, Item::File(set))) if i == index => Ok(set),
            _ => Err(Error::NotFound),
        }
    }

    /// Writes the entries of a file or directory back.
    pub(crate) fn store(&mut self, n: Node, set: &mut Set) -> Result<(), Error> {
        set.seal();
        let (dir, index) = split(n);
        self.put(dir, index, &set.0)
    }

    fn put(&mut self, dir: u32, index: u32, entries: &[u8]) -> Result<(), Error> {
        let stream = self.dirs.get(&dir).ok_or(Error::NotFound)?.stream;
        self.write_stream(&stream, u64::from(index) * SIZE as u64, Src::Data(entries), u64::MAX)
    }

    /// The number of a directory, which its files have in their nodes.
    pub(crate) fn number(&mut self, n: Node) -> Result<u32, Error> {
        if n.is_root() {
            return Ok(0);
        }
        if let Some(number) = self.numbers.get(&n) {
            return Ok(*number);
        }
        let set = self.load(n)?;
        if !set.is_dir() {
            return Err(Error::NotDir);
        }
        let stream = set.stream();
        self.check_dir(&stream)?;
        // A damaged volume could have a directory inside itself.
        let mut up = n;
        while !up.is_root() {
            let above = self.dirs.get(&split(up).0).ok_or(Error::NotFound)?;
            if stream.first != 0 && above.stream.first == stream.first {
                return Err(Error::Corrupt);
            }
            up = above.node;
        }
        let number = self.next_dir;
        self.next_dir = number.checked_add(1).filter(|n| *n < u32::MAX).ok_or(Error::NoSpace)?;
        self.dirs.insert(number, Dir { node: n, stream });
        self.numbers.insert(n, number);
        Ok(number)
    }

    /// Forgets a directory whose entries, at `index` in `dir`, were taken away.
    pub(crate) fn forget(&mut self, dir: &Stream, index: u32) {
        let above = self.dirs.iter().find(|(_, d)| d.stream.first == dir.first).map(|(number, _)| *number);
        if let Some(number) = above.and_then(|above| self.numbers.remove(&node(above, index))) {
            self.dirs.remove(&number);
        }
    }

    pub(crate) fn check_dir(&self, s: &Stream) -> Result<(), Error> {
        let whole = s.len.is_multiple_of(self.geo.cluster_bytes) && s.len <= MAX_DIR.max(self.geo.cluster_bytes);
        if whole && (s.len == 0) == (s.first == 0) { self.clusters_of(s.len).map(drop) } else { Err(Error::Corrupt) }
    }

    fn cursor_of(&self, dir: u32) -> Result<Cursor, Error> {
        Ok(self.cursor(self.dirs.get(&dir).ok_or(Error::NotFound)?.stream))
    }

    /// A name in upper case with its hash.
    pub(crate) fn key(&self, name: &[u16]) -> (Vec<u16>, u16) {
        let upper: Vec<u16> = name.iter().map(|u| self.upper(*u)).collect();
        let hash = checksum16(upper.iter().flat_map(|u| u.to_le_bytes()));
        (upper, hash)
    }

    fn find_name(&mut self, dir: u32, name: &[u16]) -> Result<Option<(Node, Set)>, Error> {
        let (upper, hash) = self.key(name);
        let mut at = self.cursor_of(dir)?;
        while let Some((index, item)) = self.next_item(&mut at)? {
            if let Item::File(set) = item
                && set.hash() == hash
                && set.units().map(|u| self.upper(u)).eq(upper.iter().copied())
            {
                return Ok(Some((node(dir, index), set)));
            }
        }
        Ok(None)
    }

    /// Finds a name in a directory, without regard to upper and lower case.
    pub fn lookup(&mut self, dir: Node, name: &str) -> Result<Node, Error> {
        let dir = self.number(dir)?;
        let name = entry::units(name).map_err(|_| Error::NotFound)?;
        Ok(self.find_name(dir, &name)?.ok_or(Error::NotFound)?.0)
    }

    /// Everything in a directory. Damaged entries are left out.
    pub fn readdir(&mut self, dir: Node) -> Result<Vec<DirEntryInfo>, Error> {
        let dir = self.number(dir)?;
        let mut at = self.cursor_of(dir)?;
        let mut all = Vec::new();
        while let Some((index, item)) = self.next_item(&mut at)? {
            if let Item::File(set) = item {
                all.push(DirEntryInfo { name: set.name(), node: node(dir, index), meta: set.meta() });
            }
        }
        Ok(all)
    }

    /// Writes new entries to a free place; the directory grows if there is none.
    pub(crate) fn add(&mut self, dir: u32, set: &mut Set) -> Result<Node, Error> {
        set.seal();
        let need = set.entries();
        let mut at = self.cursor_of(dir)?;
        let (mut index, mut run, mut ended) = (0, 0, false);
        while run < need {
            let Some(e) = self.entry(&mut at, index)? else {
                self.grow_dir(dir)?;
                at = self.cursor_of(dir)?;
                continue;
            };
            // After the first zero everything counts as free, whatever is there.
            ended |= e[0] == 0;
            run = if ended || e[0] & IN_USE == 0 { run + 1 } else { 0 };
            index += 1;
        }
        // The end must stay one: put it after the new entries first.
        if ended && self.entry(&mut at, index)?.is_some_and(|e| e[0] != 0) {
            self.put(dir, index, &[0; SIZE])?;
        }
        self.put(dir, index - need, &set.0)?;
        Ok(node(dir, index - need))
    }

    /// Gives a directory one more cluster of zeros.
    fn grow_dir(&mut self, dir: u32) -> Result<(), Error> {
        let Dir { node, stream: mut s } = *self.dirs.get(&dir).ok_or(Error::NotFound)?;
        let (old, new) = (s.len, s.len + self.geo.cluster_bytes);
        if new > MAX_DIR {
            return Err(Error::NoSpace);
        }
        self.grow(&mut s, new)?;
        (s.len, s.valid) = (new, new);
        let done = self.zero(&s, old).and_then(|()| {
            if node.is_root() {
                return Ok(());
            }
            let mut set = self.load(node)?;
            set.set_stream(s);
            self.store(node, &mut set)
        });
        self.damaged |= done.is_err();
        done?;
        if let Some(d) = self.dirs.get_mut(&dir) {
            d.stream = s;
        }
        Ok(())
    }

    /// Writes zeros from byte `from` to the end of a stream.
    fn zero(&mut self, s: &Stream, from: u64) -> Result<(), Error> {
        let mut at = from;
        while at < s.len {
            let n = (s.len - at).min(ZEROS);
            self.write_stream(s, at, Src::Zero(n as usize), from)?;
            at += n;
        }
        Ok(())
    }

    /// Makes a file or directory.
    pub fn create(&mut self, dir: Node, name: &str, is_dir: bool) -> Result<Node, Error> {
        let dir = self.number(dir)?;
        let name = entry::units(name)?;
        if self.find_name(dir, &name)?.is_some() {
            return Err(Error::Exists);
        }
        let mut stream = Stream::default();
        if is_dir {
            let size = self.geo.cluster_bytes;
            self.grow(&mut stream, size)?;
            (stream.len, stream.valid) = (size, size);
            if let Err(e) = self.zero(&stream, 0) {
                self.release(stream);
                return Err(e);
            }
        }
        let hash = self.key(&name).1;
        let made = self.add(dir, &mut Set::new(&name, hash, is_dir, stream, self.now()));
        if made.is_err() {
            self.release(stream);
        }
        made
    }

    /// Takes the entries of something out of its directory.
    fn take_out(&mut self, n: Node, set: &Set) -> Result<(), Error> {
        let (dir, index) = split(n);
        self.put(dir, index, &entry::unused(&set.0))
    }

    /// Removes a file, or a directory that is empty.
    pub fn remove(&mut self, dir: Node, name: &str) -> Result<(), Error> {
        let dir = self.number(dir)?;
        let name = entry::units(name).map_err(|_| Error::NotFound)?;
        let (n, set) = self.find_name(dir, &name)?.ok_or(Error::NotFound)?;
        let mut free: Vec<Stream> = set.others().collect();
        if set.is_dir() {
            let inside = self.number(n)?;
            let mut at = self.cursor_of(inside)?;
            while let Some((_, item)) = self.next_item(&mut at)? {
                match item {
                    Item::File(_) => return Err(Error::NotEmpty),
                    Item::Other(e) => free.extend(entry::others(&e)),
                    Item::Bad(_) => {}
                }
            }
            self.dirs.remove(&inside);
            self.numbers.remove(&n);
        }
        // First the entries: a cluster that is free must have no owner.
        self.take_out(n, &set)?;
        free.push(set.stream());
        free.into_iter().filter(|s| s.first != 0).for_each(|s| self.release(s));
        Ok(())
    }

    /// Gives something another name, in the same directory or in another one,
    /// and returns its new node.
    pub fn rename(&mut self, from: Node, old: &str, to: Node, new: &str) -> Result<Node, Error> {
        let (from, to) = (self.number(from)?, self.number(to)?);
        let old = entry::units(old).map_err(|_| Error::NotFound)?;
        let new = entry::units(new)?;
        let (n, before) = self.find_name(from, &old)?.ok_or(Error::NotFound)?;
        if self.find_name(to, &new)?.is_some_and(|(there, _)| there != n) {
            return Err(Error::Exists);
        }
        let number = self.numbers.get(&n).copied();
        // A directory cannot go into itself.
        let mut up = to;
        while up != 0 {
            if Some(up) == number {
                return Err(Error::InvalidName);
            }
            up = match self.dirs.get(&up) {
                Some(d) if !d.node.is_root() => split(d.node).0,
                _ => 0,
            };
        }
        let mut after = before.clone();
        after.set_name(&new, self.key(&new).1);
        if after.0.len() > 256 * SIZE {
            return Err(Error::InvalidName);
        }
        if from == to && after.0.len() == before.0.len() {
            self.store(n, &mut after)?;
            return Ok(n);
        }
        let there = self.add(to, &mut after)?;
        self.take_out(n, &before)?;
        if let Some(number) = number {
            self.numbers.remove(&n);
            self.numbers.insert(there, number);
            if let Some(d) = self.dirs.get_mut(&number) {
                d.node = there;
            }
        }
        Ok(there)
    }

    /// The path of a name in a directory, for reports.
    pub(crate) fn join(dir: &str, name: &str) -> String {
        alloc::format!("{}/{name}", dir.trim_end_matches('/'))
    }
}
