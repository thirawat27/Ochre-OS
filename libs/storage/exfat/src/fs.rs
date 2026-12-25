//! Mounting, the FAT, the map of free clusters and the contents of files.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use fat::cache::{Cache, PREFETCH_SECTORS, Src};

use crate::dir::{Dir, Item};
use crate::entry::{self, Set, Stream};
use crate::{BlockDev, Error, MAX_DIR, Meta, Node, SECTOR_SIZE, checksum32, rd16, rd32, rd64};

const SS: u64 = SECTOR_SIZE as u64;
/// Size of the cache in sectors (128 KiB).
const CACHE_SECTORS: usize = 256;
/// Sectors of the FAT and of the map read ahead.
const META_PREFETCH: u64 = 8;
/// Remembered positions in chains.
const POSITIONS: usize = 8;

/// Marks in the FAT.
const END: u32 = 0xFFFF_FFFF;
pub(crate) const BAD: u32 = 0xFFFF_FFF7;

/// Places in the boot sector that its checksum leaves out.
const FLAGS_AT: usize = 106;
const PERCENT_AT: usize = 112;
/// Flags of the volume.
const FLAG_DIRTY: u8 = 0x02;
const FLAG_CLEAR: u8 = 0x08;
/// Sectors in one of the two boot regions.
pub(crate) const BOOT_SECTORS: u64 = 12;

/// Where the parts of the volume are, in sectors of 512 bytes.
#[derive(Debug, Clone)]
pub(crate) struct Geometry {
    /// Sectors of 512 bytes in one of the volume, as a power of two.
    pub shift: u32,
    pub fat_start: u64,
    pub fat_sectors: u64,
    pub heap: u64,
    pub clusters: u32,
    pub cluster_bytes: u64,
    pub root: u32,
}

impl Geometry {
    /// From a boot region (the first or the second one) whose checksum is right.
    fn read<D: BlockDev>(dev: &D, second: bool) -> Result<Geometry, Error> {
        // The second region begins after 12 sectors, and only the region says how large those are.
        let shifts = if second { 0..4 } else { 0..1 };
        let mut last = Error::Corrupt;
        for shift in shifts {
            let mut bs = [0; SECTOR_SIZE];
            let at = if second { BOOT_SECTORS << shift } else { 0 };
            if at >= dev.sectors() || dev.read(at, &mut bs).is_err() {
                return Err(Error::Io);
            }
            match Geometry::parse(dev, &bs, at) {
                Ok(g) if !second || g.shift == shift => return Ok(g),
                Ok(_) => {}
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn parse<D: BlockDev>(dev: &D, bs: &[u8; SECTOR_SIZE], at: u64) -> Result<Geometry, Error> {
        if bs[3..11] != *b"EXFAT   " {
            return Err(Error::Unsupported);
        }
        if rd16(bs, 510) != 0xAA55 || bs[11..64].iter().any(|b| *b != 0) {
            return Err(Error::Corrupt);
        }
        let (sector, cluster) = (u32::from(bs[108]), u32::from(bs[109]));
        if !(9..=12).contains(&sector) || cluster > 25 - sector {
            return Err(Error::Corrupt);
        }
        let shift = sector - 9;
        let mut region = vec![0; SECTOR_SIZE << shift];
        let mut sum = 0;
        for i in 0..BOOT_SECTORS - 1 {
            dev.read(at + (i << shift), &mut region).map_err(|_| Error::Io)?;
            let left_out = |n: usize| i == 0 && (matches!(n, PERCENT_AT) || (FLAGS_AT..FLAGS_AT + 2).contains(&n));
            sum = checksum32(sum, region.iter().enumerate().filter(|(n, _)| !left_out(*n)).map(|(_, b)| *b));
        }
        dev.read(at + ((BOOT_SECTORS - 1) << shift), &mut region).map_err(|_| Error::Io)?;
        if region.as_chunks::<4>().0.iter().any(|c| rd32(c, 0) != sum) {
            return Err(Error::Corrupt);
        }
        if bs[105] != 1 || bs[110] != 1 {
            return Err(Error::Unsupported);
        }
        let clusters = rd32(bs, 92);
        // Half of what the specification allows, which is 64 TB with clusters of 32 KB.
        if clusters > 1 << 31 {
            return Err(Error::Unsupported);
        }
        let g = Geometry {
            shift,
            fat_start: u64::from(rd32(bs, 80)) << shift,
            fat_sectors: u64::from(rd32(bs, 84)) << shift,
            heap: u64::from(rd32(bs, 88)) << shift,
            clusters,
            cluster_bytes: 1 << (sector + cluster),
            root: rd32(bs, 96),
        };
        let volume = rd64(bs, 72).checked_mul(1 << shift).ok_or(Error::Corrupt)?;
        let end = g.heap + u64::from(clusters) * (g.cluster_bytes / SS);
        let fits = (24 << shift) <= g.fat_start
            && (u64::from(clusters) + 2) * 4 <= g.fat_sectors * SS
            && g.fat_start + g.fat_sectors <= g.heap
            && end <= volume
            && volume <= dev.sectors()
            && clusters > 0
            && g.has(g.root);
        if fits { Ok(g) } else { Err(Error::Corrupt) }
    }

    pub fn has(&self, cluster: u32) -> bool {
        cluster >= 2 && cluster - 2 < self.clusters
    }
}

/// Position `index` of the chain that begins with `first`.
#[derive(Clone, Copy, Default)]
struct Position {
    first: u32,
    index: u32,
    cluster: u32,
}

/// A mounted exFAT volume.
///
/// Changes stay in a cache until [`ExFat::flush`]. Handles of files are those
/// of `fat`: the directory and the place of the entries in it.
pub struct ExFat<D: BlockDev> {
    pub(crate) dev: D,
    pub(crate) cache: Cache,
    pub(crate) geo: Geometry,
    clock: fn() -> u64,
    label: String,
    /// Sectors of the map of clusters in use, a bit for each: start and number.
    map: Vec<(u64, u64)>,
    /// Upper case of each UTF-16 unit.
    upper: Vec<u16>,
    /// Clusters that hold the map and the table above.
    pub(crate) own: Vec<Stream>,
    free: Option<u32>,
    /// Where to look for free clusters first.
    next_free: u32,
    positions: [Position; POSITIONS],
    next_position: usize,
    /// Directories that were visited, by number. The root is 0.
    pub(crate) dirs: BTreeMap<u32, Dir>,
    pub(crate) numbers: BTreeMap<Node, u32>,
    pub(crate) next_dir: u32,
    /// The first boot region is damaged; the second one is good.
    pub(crate) boot_damaged: bool,
    /// Something was found that is not right, so the volume stays marked.
    pub(crate) damaged: bool,
}

impl<D: BlockDev> ExFat<D> {
    /// Mounts the volume on `dev`. If only the first boot region is damaged
    /// the second one is used, and [`ExFat::check`] can repair the first.
    pub fn mount(dev: D) -> Result<ExFat<D>, Error> {
        let (geo, boot_damaged) = match Geometry::read(&dev, false) {
            Ok(g) => (g, false),
            // Something else is there now. An old second region does not count.
            Err(Error::Unsupported) => return Err(Error::Unsupported),
            Err(e) => (Geometry::read(&dev, true).map_err(|_| e)?, true),
        };
        let mut fs = ExFat {
            dev,
            cache: Cache::new(CACHE_SECTORS),
            geo,
            clock: || 0,
            label: String::new(),
            map: Vec::new(),
            upper: Vec::new(),
            own: Vec::new(),
            free: None,
            next_free: 2,
            positions: [Position::default(); POSITIONS],
            next_position: 0,
            dirs: BTreeMap::new(),
            numbers: BTreeMap::new(),
            next_dir: 1,
            boot_damaged,
            damaged: false,
        };
        let root = fs.root_stream()?;
        fs.dirs.insert(0, Dir { node: fs.root(), stream: root });
        fs.read_root(root)?;
        Ok(fs)
    }

    /// The root has no entry that says how large it is: its chain does.
    fn root_stream(&mut self) -> Result<Stream, Error> {
        let (mut c, mut n) = (self.geo.root, 1);
        while let Some(next) = self.next_cluster(c)? {
            n += 1;
            if n > u64::from(self.geo.clusters) || n * self.geo.cluster_bytes > MAX_DIR.max(self.geo.cluster_bytes) {
                return Err(Error::Corrupt);
            }
            c = next;
        }
        let len = n * self.geo.cluster_bytes;
        Ok(Stream { first: self.geo.root, contiguous: false, len, valid: len })
    }

    /// Finds the map, the table of upper case and the label.
    fn read_root(&mut self, root: Stream) -> Result<(), Error> {
        let (mut map, mut upper) = (None, None);
        let mut at = self.cursor(root);
        while let Some((_, item)) = self.next_item(&mut at)? {
            let Item::Other(e) = item else { continue };
            let stream = Stream { first: rd32(&e, 20), contiguous: false, len: rd64(&e, 24), valid: rd64(&e, 24) };
            match e[0] {
                entry::BITMAP if e[1] & 1 == 0 && map.is_none() => map = Some(stream),
                entry::UPCASE if upper.is_none() => upper = Some((stream, rd32(&e, 4))),
                entry::LABEL => {
                    let units = (0..usize::from(e[1]).min(11)).map(|i| rd16(&e, 2 + 2 * i));
                    self.label = char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
                }
                entry::BITMAP | entry::UPCASE => {}
                kind if entry::is_benign(kind) => {}
                _ => return Err(Error::Unsupported),
            }
        }
        let (Some(map), Some((table, sum))) = (map, upper) else { return Err(Error::Corrupt) };
        let clusters = u64::from(self.geo.clusters);
        if map.len < clusters.div_ceil(8) || map.len > clusters * self.geo.cluster_bytes || table.len % 2 != 0 || !(2..=0x2_0000).contains(&table.len) {
            return Err(Error::Corrupt);
        }
        for i in 0..map.len.div_ceil(self.geo.cluster_bytes) {
            let c = self.cluster_at(&map, i as u32)?;
            let (lba, n) = (self.cluster_lba(c), self.geo.cluster_bytes / SS);
            match self.map.last_mut() {
                Some(last) if last.0 + last.1 == lba => last.1 += n,
                _ => self.map.push((lba, n)),
            }
        }
        let mut raw = vec![0; table.len as usize];
        self.read_stream(&table, 0, &mut raw)?;
        if checksum32(0, raw.iter().copied()) != sum {
            return Err(Error::Corrupt);
        }
        self.upper = upper_table(&raw)?;
        self.own = vec![map, table];
        Ok(())
    }

    /// Sets the clock for the times of files (Unix time in seconds, UTC).
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = clock;
    }

    pub(crate) fn now(&self) -> (u32, u8) {
        entry::time((self.clock)())
    }

    /// The label of the volume, empty if it has none.
    pub fn label(&self) -> String {
        self.label.clone()
    }

    /// Size of a cluster in bytes.
    pub fn cluster_size(&self) -> u32 {
        self.geo.cluster_bytes as u32
    }

    /// Size of all clusters in bytes.
    pub fn total_bytes(&self) -> u64 {
        u64::from(self.geo.clusters) * self.geo.cluster_bytes
    }

    /// Free space in bytes. The first call counts it.
    pub fn free_bytes(&mut self) -> Result<u64, Error> {
        Ok(u64::from(self.free_clusters()?) * self.geo.cluster_bytes)
    }

    /// The root directory.
    pub fn root(&self) -> Node {
        Node::from_id(u64::MAX)
    }

    /// The device.
    pub fn device(&self) -> &D {
        &self.dev
    }

    /// Writes everything that is only in the cache.
    pub fn flush(&mut self) -> Result<(), Error> {
        self.cache.flush(&self.dev)
    }

    /// Writes what it can and gives the device back.
    pub fn into_inner(mut self) -> D {
        let _ = self.flush();
        self.dev
    }

    /// Whether the volume was not unmounted cleanly, or its boot region needs
    /// a repair.
    pub fn is_marked_dirty(&mut self) -> Result<bool, Error> {
        let mut bs = [0; SECTOR_SIZE];
        self.dev.read(0, &mut bs).map_err(|_| Error::Io)?;
        Ok(self.boot_damaged || bs[FLAGS_AT] & FLAG_DIRTY != 0)
    }

    /// Marks the volume as in use, before the first change, or as unmounted,
    /// after everything was written. A volume with damage that is not
    /// repaired stays marked.
    pub fn set_dirty_mark(&mut self, dirty: bool) -> Result<(), Error> {
        self.flush()?;
        if !dirty && (self.damaged || self.boot_damaged) {
            return Ok(());
        }
        let mut bs = [0; SECTOR_SIZE];
        self.dev.read(0, &mut bs).map_err(|_| Error::Io)?;
        let old = bs;
        bs[FLAGS_AT] = if dirty { (bs[FLAGS_AT] | FLAG_DIRTY) & !FLAG_CLEAR } else { bs[FLAGS_AT] & !FLAG_DIRTY };
        bs[PERCENT_AT] = match self.free {
            // Nobody has counted: the old number is no longer sure.
            None if dirty => 0xFF,
            None => bs[PERCENT_AT],
            Some(free) => (u64::from(self.geo.clusters - free) * 100 / u64::from(self.geo.clusters)) as u8,
        };
        if bs != old {
            self.dev.write(0, &bs).map_err(|_| Error::Io)?;
        }
        Ok(())
    }

    /// Upper case as this volume has it, which decides whether two names are
    /// the same.
    pub(crate) fn upper(&self, unit: u16) -> u16 {
        self.upper[usize::from(unit)]
    }

    // ---- the FAT ----

    pub(crate) fn cluster_lba(&self, c: u32) -> u64 {
        self.geo.heap + u64::from(c - 2) * (self.geo.cluster_bytes / SS)
    }

    fn fat_slot(&mut self, c: u32) -> Result<(usize, usize), Error> {
        if !self.geo.has(c) {
            return Err(Error::Corrupt);
        }
        let at = u64::from(c) * 4;
        let sector = at / SS;
        let ahead = (self.geo.fat_sectors - sector).min(META_PREFETCH) as u32;
        Ok((self.cache.get(&self.dev, self.geo.fat_start + sector, ahead)?, (at % SS) as usize))
    }

    pub(crate) fn fat_get(&mut self, c: u32) -> Result<u32, Error> {
        let (slot, at) = self.fat_slot(c)?;
        Ok(rd32(self.cache.sector(slot), at))
    }

    fn fat_set(&mut self, c: u32, v: u32) -> Result<(), Error> {
        let (slot, at) = self.fat_slot(c)?;
        self.cache.sector_mut(slot)[at..at + 4].copy_from_slice(&v.to_le_bytes());
        Ok(())
    }

    /// The cluster after `c` in its chain, or nothing at the end.
    pub(crate) fn next_cluster(&mut self, c: u32) -> Result<Option<u32>, Error> {
        match self.fat_get(c)? {
            END => Ok(None),
            next if self.geo.has(next) && next != c => Ok(Some(next)),
            _ => Err(Error::Corrupt),
        }
    }

    /// Links `n` clusters that follow each other, the last one to `then`.
    fn link(&mut self, first: u32, n: u32, then: u32) -> Result<(), Error> {
        for c in first..first + n - 1 {
            self.fat_set(c, c + 1)?;
        }
        self.fat_set(first + n - 1, then)
    }

    // ---- the map of clusters in use ----

    /// The sector with the bit of `c`, and which bit in it that is.
    fn map_sector(&self, c: u32) -> Result<(u64, u64, u32), Error> {
        let bit = c - 2;
        let mut sector = u64::from(bit) / (8 * SS);
        for (lba, n) in &self.map {
            if sector < *n {
                return Ok((lba + sector, n - sector, bit % (8 * SS as u32)));
            }
            sector -= n;
        }
        Err(Error::Corrupt)
    }

    fn map_slot(&mut self, c: u32) -> Result<(usize, u32), Error> {
        let (lba, left, bit) = self.map_sector(c)?;
        Ok((self.cache.get(&self.dev, lba, left.min(META_PREFETCH) as u32)?, bit))
    }

    /// Marks `n` clusters from `c` on as used or free, and says how many of
    /// them were not so already.
    pub(crate) fn mark(&mut self, c: u32, n: u32, used: bool) -> Result<u32, Error> {
        let mut changed = 0;
        let mut at = c;
        while at < c + n {
            let (slot, bit) = self.map_slot(at)?;
            let here = (8 * SS as u32 - bit).min(c + n - at);
            let s = self.cache.sector_mut(slot);
            for b in bit..bit + here {
                let (byte, mask) = (&mut s[b as usize / 8], 1 << (b % 8));
                if (*byte & mask != 0) != used {
                    *byte ^= mask;
                    changed += 1;
                }
            }
            at += here;
        }
        if let Some(free) = &mut self.free {
            *free = if used { free.saturating_sub(changed) } else { (*free + changed).min(self.geo.clusters) };
        }
        Ok(changed)
    }

    /// The sector of the map that has the bit of `c`.
    pub(crate) fn copy_map_sector(&mut self, c: u32, to: &mut [u8; SECTOR_SIZE]) -> Result<(), Error> {
        let (slot, _) = self.map_slot(c)?;
        to.copy_from_slice(self.cache.sector(slot));
        Ok(())
    }

    /// Calls `each` with the first cluster and the bits of every sector of the map.
    fn each_map_sector(&mut self, mut each: impl FnMut(u32, &[u8])) -> Result<(), Error> {
        const AT_ONCE: u64 = 64;
        let mut buf = vec![0; (AT_ONCE * SS) as usize];
        let end = self.geo.clusters + 2;
        let mut c = 2;
        while c < end {
            let (lba, left, _) = self.map_sector(c)?;
            let n = left.min(AT_ONCE).min(u64::from(end - c).div_ceil(8 * SS));
            let part = &mut buf[..(n * SS) as usize];
            self.dev.read(lba, part).map_err(|_| Error::Io)?;
            self.cache.overlay(lba, part);
            for s in part.as_chunks::<SECTOR_SIZE>().0 {
                each(c, s);
                c = c.saturating_add(8 * SS as u32);
            }
        }
        Ok(())
    }

    fn free_clusters(&mut self) -> Result<u32, Error> {
        if let Some(n) = self.free {
            return Ok(n);
        }
        let end = self.geo.clusters + 2;
        let mut used = 0;
        self.each_map_sector(|first, bits| {
            let here = (end - first).min(8 * SS as u32) as usize;
            used += bits[..here / 8].iter().map(|b| b.count_ones()).sum::<u32>();
            used += if here.is_multiple_of(8) { 0 } else { (bits[here / 8] & ((1 << (here % 8)) - 1)).count_ones() };
        })?;
        let free = self.geo.clusters - used;
        self.free = Some(free);
        Ok(free)
    }

    /// Forgets how many clusters are free.
    pub(crate) fn count_again(&mut self) {
        self.free = None;
    }

    /// The first cluster from `from` to before `to` whose bit is `used`.
    fn find(&mut self, from: u32, to: u32, used: bool) -> Result<Option<u32>, Error> {
        let full = if used { 0 } else { 0xFF };
        let mut c = from;
        while c < to {
            let (slot, bit) = self.map_slot(c)?;
            let s = self.cache.sector(slot);
            let mut b = bit;
            while b < 8 * SS as u32 && c < to {
                let byte = s[b as usize / 8];
                if b % 8 == 0 && byte == full {
                    (b, c) = (b + 8, c.saturating_add(8));
                } else if (byte & 1 << (b % 8) != 0) == used {
                    return Ok(Some(c));
                } else {
                    (b, c) = (b + 1, c + 1);
                }
            }
        }
        Ok(None)
    }

    /// Takes up to `want` free clusters that follow each other, from `hint` on
    /// if there are some, and says how many it got.
    fn allocate(&mut self, want: u32, hint: u32) -> Result<(u32, u32), Error> {
        let end = self.geo.clusters + 2;
        let hint = if self.geo.has(hint) { hint } else { 2 };
        let found = match self.find(hint, end, false)? {
            None => self.find(2, hint, false)?,
            found => found,
        };
        let first = found.ok_or(Error::NoSpace)?;
        let last = first + want.min(end - first);
        let n = self.find(first, last, true)?.unwrap_or(last) - first;
        self.mark(first, n, true)?;
        self.next_free = first + n;
        Ok((first, n))
    }

    // ---- streams ----

    pub(crate) fn clusters_of(&self, len: u64) -> Result<u32, Error> {
        let n = len.div_ceil(self.geo.cluster_bytes);
        if n > u64::from(self.geo.clusters) { Err(Error::Corrupt) } else { Ok(n as u32) }
    }

    /// Cluster `index` of a stream that is long enough.
    pub(crate) fn cluster_at(&mut self, s: &Stream, index: u32) -> Result<u32, Error> {
        if s.contiguous {
            return s.first.checked_add(index).filter(|c| self.geo.has(s.first) && self.geo.has(*c)).ok_or(Error::Corrupt);
        }
        let near = self.positions.iter().find(|p| p.first == s.first && p.index <= index);
        let (mut i, mut c) = near.map_or((0, s.first), |p| (p.index, p.cluster));
        if index >= self.geo.clusters || !self.geo.has(c) {
            return Err(Error::Corrupt);
        }
        while i < index {
            c = self.next_cluster(c)?.ok_or(Error::Corrupt)?;
            i += 1;
        }
        self.remember(s, index, c);
        Ok(c)
    }

    fn remember(&mut self, s: &Stream, index: u32, cluster: u32) {
        if s.contiguous || index == 0 {
            return;
        }
        let new = Position { first: s.first, index, cluster };
        if let Some(p) = self.positions.iter_mut().find(|p| p.first == s.first) {
            *p = new;
            return;
        }
        self.positions[self.next_position] = new;
        self.next_position = (self.next_position + 1) % POSITIONS;
    }

    fn forget_positions(&mut self) {
        self.positions = [Position::default(); POSITIONS];
    }

    /// Where byte `pos` of a stream is (sector and byte in it), and how many of
    /// the `want` bytes from there on follow each other on the device.
    pub(crate) fn place(&mut self, s: &Stream, pos: u64, want: u64) -> Result<(u64, usize, u64), Error> {
        let cs = self.geo.cluster_bytes;
        let (index, inside) = ((pos / cs) as u32, pos % cs);
        let c = self.cluster_at(s, index)?;
        let most = (inside + want).div_ceil(cs).min(u64::from(self.geo.clusters)) as u32;
        let mut run = 1;
        if s.contiguous {
            run = most.min(self.geo.clusters + 2 - c);
        } else {
            while run < most && self.next_cluster(c + run - 1)? == Some(c + run) {
                run += 1;
            }
            self.remember(s, index + run - 1, c + run - 1);
        }
        Ok((self.cluster_lba(c) + inside / SS, (inside % SS) as usize, (u64::from(run) * cs - inside).min(want)))
    }

    /// Reads bytes that the clusters of a stream have.
    pub(crate) fn read_stream(&mut self, s: &Stream, mut pos: u64, mut buf: &mut [u8]) -> Result<(), Error> {
        while !buf.is_empty() {
            let want = buf.len() as u64;
            let ahead = want.max(PREFETCH_SECTORS * SS).min((s.len - pos).max(want));
            let (lba, at, run) = self.place(s, pos, ahead)?;
            let (now, rest) = buf.split_at_mut(run.min(want) as usize);
            self.cache.read_span(&self.dev, lba, at, now, (at as u64 + run).div_ceil(SS))?;
            pos += now.len() as u64;
            buf = rest;
        }
        Ok(())
    }

    /// Writes to clusters that a stream has. From byte `fresh` on there is
    /// nothing worth reading first.
    pub(crate) fn write_stream(&mut self, s: &Stream, mut pos: u64, src: Src, fresh: u64) -> Result<(), Error> {
        let mut done = 0;
        while done < src.len() {
            let (lba, at, run) = self.place(s, pos, (src.len() - done) as u64)?;
            self.cache.write_span(&self.dev, lba, at, &src, done, run as usize, pos, fresh)?;
            done += run as usize;
            pos += run;
        }
        Ok(())
    }

    /// Gives a stream the clusters for `len` bytes. If that fails it has those
    /// it had, though perhaps with a chain in the FAT.
    pub(crate) fn grow(&mut self, s: &mut Stream, len: u64) -> Result<(), Error> {
        let had = self.clusters_of(s.len)?;
        let need = len.div_ceil(self.geo.cluster_bytes);
        if need <= u64::from(had) {
            return Ok(());
        }
        if need - u64::from(had) > u64::from(self.free_clusters()?) {
            return Err(Error::NoSpace);
        }
        let need = need as u32;
        let mut have = had;
        let mut last = if had > 0 { self.cluster_at(s, had - 1)? } else { 0 };
        while have < need {
            let hint = if have > 0 { last + 1 } else { self.next_free };
            let got = self.allocate(need - have, hint).and_then(|(c, n)| {
                let linked = self.append(s, have, last, c, n);
                // Nobody has these clusters now, which the next check finds.
                self.damaged |= linked.is_err();
                linked.map(|()| (c, n))
            });
            match got {
                Ok((c, n)) => (have, last) = (have + n, c + n - 1),
                Err(e) => {
                    self.damaged |= self.cut(s, have, had).is_err();
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Puts `n` clusters from `c` on after the `have` ones that end with `last`.
    fn append(&mut self, s: &mut Stream, have: u32, last: u32, c: u32, n: u32) -> Result<(), Error> {
        if have == 0 {
            (s.first, s.contiguous) = (c, true);
            return Ok(());
        }
        if s.contiguous && c != last + 1 {
            self.link(s.first, have, END)?;
            s.contiguous = false;
        }
        if !s.contiguous {
            self.link(c, n, END)?;
            self.fat_set(last, c)?;
        }
        Ok(())
    }

    /// Frees the clusters of a stream that has `have` after the first `keep`.
    pub(crate) fn cut(&mut self, s: &mut Stream, have: u32, keep: u32) -> Result<(), Error> {
        if have <= keep {
            return Ok(());
        }
        let mut c = self.cluster_at(s, keep)?;
        if keep > 0 && !s.contiguous {
            let last = self.cluster_at(s, keep - 1)?;
            self.fat_set(last, END)?;
        }
        self.forget_positions();
        let whole = *s;
        if keep == 0 {
            (s.first, s.contiguous) = (0, false);
        }
        if whole.contiguous {
            self.cluster_at(&whole, have - 1)?;
            self.mark(c, have - keep, false)?;
            self.next_free = self.next_free.min(c);
            return Ok(());
        }
        for left in (keep..have).rev() {
            let next = if left > keep { self.next_cluster(c)? } else { None };
            self.mark(c, 1, false)?;
            self.next_free = self.next_free.min(c);
            match next {
                Some(n) => c = n,
                None if left > keep => return Err(Error::Corrupt),
                None => {}
            }
        }
        Ok(())
    }

    /// Frees all clusters of something that is no longer there. If its chain is
    /// damaged some stay in use until the next check.
    pub(crate) fn release(&mut self, mut s: Stream) {
        let done = self.clusters_of(s.len).and_then(|n| self.cut(&mut s, n, 0));
        self.damaged |= done.is_err();
    }

    // ---- contents of files ----

    fn load_file(&mut self, n: Node) -> Result<Set, Error> {
        let set = if n.is_root() { return Err(Error::IsDir) } else { self.load(n)? };
        if set.is_dir() { Err(Error::IsDir) } else { Ok(set) }
    }

    /// Size, kind and time of a file or directory.
    pub fn meta(&mut self, n: Node) -> Result<Meta, Error> {
        if n.is_root() {
            return Ok(Meta { size: 0, is_dir: true, mtime: 0, read_only: false });
        }
        Ok(self.load(n)?.meta())
    }

    /// Reads from `file` at `offset`; returns how much that was, 0 at its end.
    pub fn read(&mut self, file: Node, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let s = self.load_file(file)?.stream();
        let n = s.len.saturating_sub(offset).min(buf.len() as u64) as usize;
        self.clusters_of(s.len)?;
        let written = s.valid.saturating_sub(offset).min(n as u64) as usize;
        self.read_stream(&s, offset, &mut buf[..written])?;
        buf[written..n].fill(0);
        Ok(n)
    }

    /// Writes to `file` at `offset`; the file grows as needed, with zeros in a gap.
    pub fn write(&mut self, file: Node, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let mut set = self.load_file(file)?;
        if data.is_empty() {
            return Ok(0);
        }
        let end = offset.checked_add(data.len() as u64).ok_or(Error::NoSpace)?;
        let mut s = set.stream();
        let mut work = || {
            self.grow(&mut s, end)?;
            s.len = s.len.max(end);
            if offset > s.valid {
                self.write_stream(&s, s.valid, Src::Zero((offset - s.valid) as usize), s.valid)?;
                s.valid = offset;
            }
            self.write_stream(&s, offset, Src::Data(data), s.valid)?;
            s.valid = s.valid.max(end);
            Ok(data.len())
        };
        let done = work();
        self.store_changed(file, &mut set, s)?;
        done
    }

    /// Makes `file` shorter, or longer with zeros.
    pub fn truncate(&mut self, file: Node, size: u64) -> Result<(), Error> {
        let mut set = self.load_file(file)?;
        let mut s = set.stream();
        if size == s.len {
            return Ok(());
        }
        let done = if size > s.len {
            self.grow(&mut s, size).map(|()| s.len = size)
        } else {
            let (have, keep) = (self.clusters_of(s.len)?, self.clusters_of(size)?);
            self.damaged |= self.cut(&mut s, have, keep).is_err();
            (s.len, s.valid) = (size, s.valid.min(size));
            Ok(())
        };
        self.store_changed(file, &mut set, s)?;
        done
    }

    /// Sets the time of the last change (Unix time in seconds, kept from 1980 to 2107).
    pub fn set_modified(&mut self, n: Node, t: u64) -> Result<(), Error> {
        // The root has no entry that could keep it.
        if n.is_root() {
            return Err(Error::Unsupported);
        }
        let mut set = self.load(n)?;
        set.set_modified(entry::time(t));
        self.store(n, &mut set)
    }

    fn store_changed(&mut self, n: Node, set: &mut Set, s: Stream) -> Result<(), Error> {
        set.set_stream(s);
        set.set_modified(self.now());
        set.set_archive();
        self.store(n, set)
    }
}

/// Unpacks a table of upper case: a unit for each one from 0 on, where FFFF and
/// a number stand for that many units that stay as they are.
fn upper_table(raw: &[u8]) -> Result<Vec<u16>, Error> {
    let mut table: Vec<u16> = (0..=u16::MAX).collect();
    let mut at = 0;
    let mut units = raw.as_chunks::<2>().0.iter().map(|b| rd16(b, 0));
    while let Some(u) = units.next() {
        if u == 0xFFFF
            && let Some(n) = units.next()
        {
            at += usize::from(n);
        } else {
            *table.get_mut(at).ok_or(Error::Corrupt)? = u;
            at += 1;
        }
    }
    // These are the same on every volume.
    let ascii = |i: usize| (i as u8).to_ascii_uppercase().into();
    if at > table.len() || (0..128).any(|i| table[i] != ascii(i)) { Err(Error::Corrupt) } else { Ok(table) }
}
