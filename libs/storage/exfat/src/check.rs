//! Looking through a volume that was not unmounted cleanly.
//!
//! What a sudden end leaves behind on exFAT is a map of clusters that does not
//! fit the files. The check walks through all of them and repairs the map:
//! clusters in use are marked so, and those of nobody are freed. The entries of
//! a file may lie in two sectors of which only one was written: then their
//! checksum is made right again. Contents without a name get one in the root,
//! `lost-` and a number, and what is left of others is taken away. Of two names
//! for the same contents, as a rename leaves them for a moment, one goes. Other damage is only reported, and then nothing is freed
//! either, as it may belong to what is damaged.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use fat::cache::Src;
use fat::{Issue, IssueKind, Report};

use crate::dir::Item;
use crate::entry::{self, SIZE, Set, Stream};
use crate::fs::{BAD, BOOT_SECTORS};
use crate::{BlockDev, Error, ExFat, SECTOR_SIZE};

/// Largest volume in clusters that is checked: 16 MB of memory for the map.
const MAX_CLUSTERS: u32 = 1 << 27;
/// Reports of one kind that are kept.
const MAX_ISSUES: usize = 1000;

/// A map of clusters in memory, laid out as on the volume.
struct Map(Vec<u8>);

impl Map {
    /// Marks a cluster, and says whether it was marked already.
    fn mark(&mut self, c: u32) -> bool {
        let (byte, mask) = (&mut self.0[(c - 2) as usize / 8], 1 << ((c - 2) % 8));
        let was = *byte & mask != 0;
        *byte |= mask;
        was
    }
}

enum Mended {
    /// Only the checksum was wrong.
    File(Set),
    /// There are contents, but not the name.
    Lost(Set),
    /// No contents belong to them, so they can go.
    Nothing,
    No,
}

struct Look {
    map: Map,
    report: Report,
}

impl Look {
    fn issue(&mut self, kind: IssueKind, path: &str, detail: String, fixed: bool) {
        if self.report.issues.len() < MAX_ISSUES {
            self.report.issues.push(Issue { kind, path: path.to_string(), detail, fixed });
        }
    }
}

impl<D: BlockDev> ExFat<D> {
    /// Looks through the volume. With `repair` the map of free clusters, a
    /// damaged first boot region and entries that were half written are
    /// repaired. What is left is in the report, and then the volume stays
    /// marked as not clean.
    pub fn check(&mut self, repair: bool) -> Result<Report, Error> {
        let clusters = self.geo.clusters;
        // Until the end is reached nobody knows.
        self.damaged |= repair;
        if clusters > MAX_CLUSTERS {
            return Err(Error::Unsupported);
        }
        let size = (clusters as usize).div_ceil(8);
        let mut map = Vec::new();
        map.try_reserve_exact(size).map_err(|_| Error::NoSpace)?;
        map.resize(size, 0);
        let report = Report { repair, was_dirty: self.is_marked_dirty()?, total_clusters: clusters, cluster_size: self.cluster_size(), ..Report::default() };
        let mut look = Look { map: Map(map), report };
        if self.boot_damaged {
            let fixed = repair && self.copy_boot_region().is_ok();
            look.issue(IssueKind::BootSector, "/", "the first boot region is damaged".into(), fixed);
        }
        for s in self.own.clone() {
            self.look_at(&mut look, "/", &s)?;
        }
        self.look_through(&mut look, repair)?;
        self.compare(&mut look, repair)?;
        if repair {
            self.count_again();
            self.flush()?;
            self.damaged = look.report.fixed() < look.report.problems();
        }
        look.report.free_clusters = (self.free_bytes()? / u64::from(look.report.cluster_size)) as u32;
        Ok(look.report)
    }

    /// Marks the clusters of a stream. Says whether they are all there and
    /// belong to nobody else.
    fn look_at(&mut self, look: &mut Look, path: &str, s: &Stream) -> Result<bool, Error> {
        let Ok(n) = self.clusters_of(s.len) else {
            look.issue(IssueKind::BadEntry, path, "it is larger than the volume".into(), false);
            return Ok(false);
        };
        if n == 0 {
            return Ok(true);
        }
        let mut c = s.first;
        for i in 0..n {
            if !self.geo.has(c) {
                let kind = if i == 0 { IssueKind::BadFirstCluster } else { IssueKind::BadLink };
                look.issue(kind, path, format!("cluster {c} is not on the volume"), false);
                return Ok(false);
            }
            if look.map.mark(c) {
                look.issue(IssueKind::CrossLinked, path, format!("cluster {c} belongs to something else as well"), false);
                return Ok(false);
            }
            if i + 1 == n {
                break;
            }
            c = match self.next_of(s, c) {
                Ok(Some(next)) => next,
                Err(Error::Io) => return Err(Error::Io),
                Ok(None) | Err(_) => {
                    look.issue(IssueKind::ChainTooShort, path, format!("its chain ends after {} of {n} clusters", i + 1), false);
                    return Ok(false);
                }
            };
        }
        Ok(true)
    }

    fn next_of(&mut self, s: &Stream, c: u32) -> Result<Option<u32>, Error> {
        if s.contiguous { Ok(Some(c + 1)) } else { self.next_cluster(c) }
    }

    /// Goes through all directories. Each has clusters of its own, so this ends
    /// also when a damaged one is inside itself.
    fn look_through(&mut self, look: &mut Look, repair: bool) -> Result<(), Error> {
        let root = self.dirs.get(&0).ok_or(Error::NotFound)?.stream;
        // What gets a name in the root, and which entries it had.
        let mut lost = Vec::new();
        // The contents of every name, by the first cluster.
        let mut known = BTreeMap::new();
        let mut open = vec![(root, String::from("/"))];
        look.report.dirs = 1;
        if !self.look_at(look, "/", &root)? {
            return Ok(());
        }
        while let Some((dir, path)) = open.pop() {
            let mut at = self.cursor(dir);
            while let Some((index, item)) = self.next_item(&mut at)? {
                let set = match item {
                    Item::File(set) => set,
                    Item::Bad(e) => match self.mend(&e) {
                        Mended::File(set) => {
                            look.issue(IssueKind::BadEntry, &path, format!("the checksum of '{}' was wrong", set.name()), repair);
                            if repair {
                                self.write_entries(&dir, index, &set.0)?;
                            }
                            set
                        }
                        Mended::Lost(set) => {
                            at.index = at.index.max(index + (e.len() / SIZE) as u32);
                            lost.push((dir, index, e, set.clone()));
                            set
                        }
                        Mended::Nothing => {
                            look.issue(IssueKind::BadEntry, &path, format!("entry {index} was half written"), repair);
                            if repair {
                                self.write_entries(&dir, index, &entry::unused(&e))?;
                            }
                            continue;
                        }
                        Mended::No => {
                            look.issue(IssueKind::BadEntry, &path, format!("entry {index} is damaged"), false);
                            continue;
                        }
                    },
                    Item::Other(e) => {
                        for s in entry::others(&e) {
                            self.look_at(look, &path, &s)?;
                        }
                        continue;
                    }
                };
                let name = Self::join(&path, &set.name());
                let s = set.stream();
                if s.first != 0 && known.get(&s.first) == Some(&(s.len, s.contiguous, set.is_dir())) {
                    look.issue(IssueKind::CrossLinked, &name, "there is another name for the same contents".into(), repair);
                    if repair {
                        self.write_entries(&dir, index, &entry::unused(&set.0))?;
                        self.forget(&dir, index);
                    }
                    continue;
                }
                known.insert(s.first, (s.len, s.contiguous, set.is_dir()));
                for s in set.others() {
                    self.look_at(look, &name, &s)?;
                }
                if !set.is_dir() {
                    look.report.files += 1;
                    self.look_at(look, &name, &s)?;
                    continue;
                }
                look.report.dirs += 1;
                if self.check_dir(&s).is_err() {
                    look.issue(IssueKind::DirSize, &name, format!("a folder cannot have {} bytes", s.len), false);
                } else if self.look_at(look, &name, &s)? && s.len > 0 {
                    open.push((s, name));
                }
            }
        }
        for (dir, index, old, mut set) in lost {
            let fixed = repair && self.add(0, &mut set).is_ok();
            if fixed {
                self.write_entries(&dir, index, &entry::unused(&old))?;
            }
            look.issue(IssueKind::BadEntry, "/", format!("the name of '{}' is lost", set.name()), fixed);
        }
        Ok(())
    }

    fn write_entries(&mut self, dir: &Stream, index: u32, entries: &[u8]) -> Result<(), Error> {
        self.write_stream(dir, u64::from(index) * SIZE as u64, Src::Data(entries), u64::MAX)
    }

    /// What can be done about damaged entries.
    fn mend(&self, entries: &[u8]) -> Mended {
        let mut set = Set(entries.to_vec());
        let whole = set.0[0] == entry::FILE && set.entries() == u32::from(set.0[1]) + 1 && set.is_file();
        if whole {
            // With the right hash the name is that of the file.
            let name: Vec<u16> = set.units().collect();
            if self.key(&name).1 == set.hash() {
                set.seal();
                return Mended::File(set);
            }
        }
        let mut contents = entry::others(entries);
        let Some(first) = contents.next() else { return Mended::Nothing };
        let at = if entries[0] == entry::FILE { SIZE } else { 0 };
        if contents.next().is_some() || entries.get(at) != Some(&entry::STREAM) {
            return Mended::No;
        }
        let name: Vec<u16> = format!("lost-{}", first.first).encode_utf16().collect();
        Mended::Lost(Set::new(&name, self.key(&name).1, at > 0 && set.is_dir(), first, self.now()))
    }

    /// Compares the map on the volume with what was found, a sector at a time.
    fn compare(&mut self, look: &mut Look, repair: bool) -> Result<(), Error> {
        let (mut unmarked, mut lost) = (0, 0);
        // What is damaged may still have its clusters.
        let sure = look.report.issues.iter().all(|i| i.fixed);
        let end = self.geo.clusters + 2;
        let mut there = [0; SECTOR_SIZE];
        for first in (2..end).step_by(8 * SECTOR_SIZE) {
            self.copy_map_sector(first, &mut there)?;
            let from = (first - 2) as usize / 8;
            for i in 0..SECTOR_SIZE.min(look.map.0.len() - from) {
                let found = look.map.0[from + i];
                for bit in (0..8).filter(|b| (found ^ there[i]) & 1 << b != 0) {
                    let c = first + i as u32 * 8 + bit;
                    if c >= end {
                        break;
                    }
                    if found & 1 << bit != 0 {
                        unmarked += 1;
                        if repair {
                            self.mark(c, 1, true)?;
                        }
                    // The FAT names the clusters that the medium cannot keep.
                    } else if self.fat_get(c)? == BAD {
                        look.report.bad_clusters += 1;
                    } else {
                        lost += 1;
                        if repair && sure {
                            self.mark(c, 1, false)?;
                        }
                    }
                }
            }
        }
        if unmarked > 0 {
            look.issue(IssueKind::FreeCount, "/", format!("{unmarked} clusters in use were marked as free"), repair);
        }
        if lost > 0 {
            look.report.lost_clusters = lost;
            look.issue(IssueKind::LostClusters, "/", format!("{lost} clusters belong to no file"), repair && sure);
        }
        Ok(())
    }

    /// Writes the second boot region, which is good, over the first.
    fn copy_boot_region(&mut self) -> Result<(), Error> {
        let sectors = BOOT_SECTORS << self.geo.shift;
        let mut region = vec![0; sectors as usize * SECTOR_SIZE];
        self.dev.read(sectors, &mut region).map_err(|_| Error::Io)?;
        // The mark stays until the check has ended.
        region[106] |= 0x02;
        self.dev.write(0, &region).map_err(|_| Error::Io)?;
        self.boot_damaged = false;
        Ok(())
    }
}
