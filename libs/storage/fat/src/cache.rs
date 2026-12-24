//! Write-back LRU sector cache.
//!
//! All metadata (FAT, directories) and small data transfers go through the
//! cache. Large transfers bypass it ([`Cache::overlay`] / [`Cache::absorb`]
//! keep the two paths coherent: the cache is always authoritative).
//!
//! Sectors in the primary FAT region can be mirrored: whenever such a sector
//! is written back, the same data is also written to every additional FAT
//! copy, so the FAT copies never diverge on disk.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

use crate::{BlockDev, Error, SECTOR_SIZE as SS};

/// Smallest supported cache size, in sectors.
const MIN_CAPACITY: usize = 8;
/// Largest number of sectors coalesced into one write during a flush.
const MAX_FLUSH_RUN: usize = 128;
/// Transfers of at least this many whole sectors bypass the cache.
const DIRECT_MIN_SECTORS: usize = 16;
/// Read-ahead on cache misses for file data, in sectors.
pub const PREFETCH_SECTORS: u64 = 32;

/// Mirroring of the primary FAT onto its copies.
#[derive(Debug, Clone, Copy)]
pub struct Mirror {
    /// First LBA of the primary FAT.
    pub start: u64,
    /// Length of one FAT in sectors (also the stride between copies).
    pub len: u64,
    /// Number of additional copies following the primary one.
    pub copies: u32,
}

/// Source of data for [`FatFs::write_data`].
#[derive(Clone, Copy)]
pub enum Src<'a> {
    Data(&'a [u8]),
    Zero(usize),
}

impl Src<'_> {
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        match self {
            Src::Data(d) => d.len(),
            Src::Zero(n) => *n,
        }
    }
    fn copy_to(&self, from: usize, dst: &mut [u8]) {
        match self {
            Src::Data(d) => dst.copy_from_slice(&d[from..from + dst.len()]),
            Src::Zero(_) => dst.fill(0),
        }
    }
}

#[derive(Clone, Copy)]
struct SlotMeta {
    lba: u64,
    used: u64,
    dirty: bool,
}

pub struct Cache {
    data: Vec<u8>,
    slots: Vec<SlotMeta>,
    map: BTreeMap<u64, usize>,
    free: Vec<usize>,
    tick: u64,
    mirror: Option<Mirror>,
}

impl Cache {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(MIN_CAPACITY);
        Cache {
            data: vec![0; cap * SS],
            slots: vec![SlotMeta { lba: 0, used: 0, dirty: false }; cap],
            map: BTreeMap::new(),
            free: (0..cap).rev().collect(),
            tick: 0,
            mirror: None,
        }
    }

    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    pub fn set_mirror(&mut self, m: Option<Mirror>) {
        self.mirror = m;
    }

    /// Contents of a slot returned by [`Cache::get`] / [`Cache::get_overwrite`].
    pub fn sector(&self, slot: usize) -> &[u8] {
        &self.data[slot * SS..][..SS]
    }

    /// Mutable contents of a slot; marks it dirty.
    pub fn sector_mut(&mut self, slot: usize) -> &mut [u8] {
        self.slots[slot].dirty = true;
        &mut self.data[slot * SS..][..SS]
    }

    fn touch(&mut self, slot: usize) {
        self.tick += 1;
        self.slots[slot].used = self.tick;
    }

    /// Write `buf` to the device at `lba`, plus FAT mirror copies.
    fn write_out<D: BlockDev>(&self, dev: &D, lba: u64, buf: &[u8]) -> Result<(), Error> {
        dev.write(lba, buf).map_err(|_| Error::Io)?;
        if let Some(m) = self.mirror {
            let n = (buf.len() / SS) as u64;
            let s = lba.max(m.start);
            let e = (lba + n).min(m.start + m.len);
            if s < e {
                let part = &buf[((s - lba) as usize) * SS..((e - lba) as usize) * SS];
                for k in 1..=m.copies as u64 {
                    dev.write(s + k * m.len, part).map_err(|_| Error::Io)?;
                }
            }
        }
        Ok(())
    }

    /// Get a free slot, evicting the least recently used one if necessary.
    /// If the victim is dirty, all dirty sectors are flushed (coalesced).
    fn take_slot<D: BlockDev>(&mut self, dev: &D) -> Result<usize, Error> {
        if let Some(s) = self.free.pop() {
            return Ok(s);
        }
        let mut victim = 0;
        let mut best = u64::MAX;
        for (i, s) in self.slots.iter().enumerate() {
            if s.used < best {
                best = s.used;
                victim = i;
            }
        }
        if self.slots[victim].dirty {
            self.flush(dev)?;
        }
        let lba = self.slots[victim].lba;
        self.map.remove(&lba);
        Ok(victim)
    }

    fn install(&mut self, slot: usize, lba: u64) {
        self.slots[slot] = SlotMeta { lba, used: 0, dirty: false };
        self.map.insert(lba, slot);
        self.touch(slot);
    }

    /// Look up `lba`, reading it from the device on a miss. On a miss up to
    /// `prefetch` consecutive sectors (starting at `lba`) are read in a single
    /// device call; the caller guarantees they are inside the volume.
    pub fn get<D: BlockDev>(&mut self, dev: &D, lba: u64, prefetch: u32) -> Result<usize, Error> {
        if let Some(&s) = self.map.get(&lba) {
            self.touch(s);
            return Ok(s);
        }
        let n = (prefetch as usize).clamp(1, (self.capacity() / 4).max(1));
        if n == 1 {
            let s = self.take_slot(dev)?;
            if dev.read(lba, &mut self.data[s * SS..][..SS]).is_err() {
                self.free.push(s);
                return Err(Error::Io);
            }
            self.install(s, lba);
            return Ok(s);
        }
        let mut buf = vec![0u8; n * SS];
        dev.read(lba, &mut buf).map_err(|_| Error::Io)?;
        for i in 1..n {
            let l = lba + i as u64;
            if self.map.contains_key(&l) {
                continue;
            }
            let s = self.take_slot(dev)?;
            self.data[s * SS..][..SS].copy_from_slice(&buf[i * SS..][..SS]);
            self.install(s, l);
        }
        let s = self.take_slot(dev)?;
        self.data[s * SS..][..SS].copy_from_slice(&buf[..SS]);
        self.install(s, lba);
        Ok(s)
    }

    /// Slot for `lba` whose contents the caller is going to overwrite: on a
    /// miss no device read is done and the slot is zero-filled.
    pub fn get_overwrite<D: BlockDev>(&mut self, dev: &D, lba: u64) -> Result<usize, Error> {
        if let Some(&s) = self.map.get(&lba) {
            self.touch(s);
            return Ok(s);
        }
        let s = self.take_slot(dev)?;
        self.data[s * SS..][..SS].fill(0);
        self.install(s, lba);
        Ok(s)
    }

    /// After a direct device read of `buf` at `lba`, copy any cached (and
    /// therefore newer or equal) sectors over it.
    pub fn overlay(&self, lba: u64, buf: &mut [u8]) {
        let n = (buf.len() / SS) as u64;
        for (&l, &s) in self.map.range(lba..lba + n) {
            let off = (l - lba) as usize * SS;
            buf[off..off + SS].copy_from_slice(&self.data[s * SS..][..SS]);
        }
    }

    /// After a direct device write of `buf` at `lba`, refresh cached copies
    /// of those sectors and mark them clean.
    pub fn absorb(&mut self, lba: u64, buf: &[u8]) {
        let n = (buf.len() / SS) as u64;
        for (&l, &s) in self.map.range(lba..lba + n) {
            let off = (l - lba) as usize * SS;
            self.data[s * SS..][..SS].copy_from_slice(&buf[off..off + SS]);
            self.slots[s].dirty = false;
        }
    }

    /// Write back all dirty sectors, coalescing consecutive LBAs.
    pub fn flush<D: BlockDev>(&mut self, dev: &D) -> Result<(), Error> {
        let dirty: Vec<(u64, usize)> = self.map.iter().filter(|&(_, &s)| self.slots[s].dirty).map(|(&l, &s)| (l, s)).collect();
        let mut buf = Vec::new();
        let mut i = 0;
        while i < dirty.len() {
            let mut j = i + 1;
            while j < dirty.len() && dirty[j].0 == dirty[j - 1].0 + 1 && j - i < MAX_FLUSH_RUN {
                j += 1;
            }
            if j - i == 1 {
                self.write_out(dev, dirty[i].0, self.sector(dirty[i].1))?;
            } else {
                buf.clear();
                for &(_, s) in &dirty[i..j] {
                    buf.extend_from_slice(self.sector(s));
                }
                self.write_out(dev, dirty[i].0, &buf)?;
            }
            for &(_, s) in &dirty[i..j] {
                self.slots[s].dirty = false;
            }
            i = j;
        }
        Ok(())
    }

    /// Read `buf` from physically contiguous sectors starting at byte `off`
    /// of sector `lba`. `avail` sectors from `lba` may be prefetched.
    pub fn read_span<D: BlockDev>(&mut self, dev: &D, mut lba: u64, mut off: usize, buf: &mut [u8], avail: u64) -> Result<(), Error> {
        let end_lba = lba + avail;
        let mut i = 0;
        while i < buf.len() {
            let pf = (end_lba.saturating_sub(lba)).clamp(1, PREFETCH_SECTORS) as u32;
            if off != 0 || buf.len() - i < SS {
                let k = (SS - off).min(buf.len() - i);
                let slot = self.get(dev, lba, pf)?;
                buf[i..i + k].copy_from_slice(&self.sector(slot)[off..off + k]);
                i += k;
                off = 0;
                lba += 1;
                continue;
            }
            let full = (buf.len() - i) / SS;
            if full >= DIRECT_MIN_SECTORS {
                let b = &mut buf[i..i + full * SS];
                dev.read(lba, b).map_err(|_| Error::Io)?;
                self.overlay(lba, b);
            } else {
                for j in 0..full {
                    let l = lba + j as u64;
                    let pf = (end_lba.saturating_sub(l)).clamp(1, PREFETCH_SECTORS) as u32;
                    let slot = self.get(dev, l, pf)?;
                    buf[i + j * SS..][..SS].copy_from_slice(self.sector(slot));
                }
            }
            i += full * SS;
            lba += full as u64;
        }
        Ok(())
    }

    /// Write `n` bytes of `src` (from `src_off`) to contiguous sectors
    /// starting at byte `off` of `lba`; `fpos` is the file offset.
    #[allow(clippy::too_many_arguments)]
    pub fn write_span<D: BlockDev>(
        &mut self,
        dev: &D,
        mut lba: u64,
        mut off: usize,
        src: &Src<'_>,
        src_off: usize,
        n: usize,
        mut fpos: u64,
        old_size: u64,
    ) -> Result<(), Error> {
        let mut i = 0;
        while i < n {
            if off != 0 || n - i < SS {
                let k = (SS - off).min(n - i);
                let sector_start = fpos - off as u64;
                let slot = if sector_start >= old_size { self.get_overwrite(dev, lba)? } else { self.get(dev, lba, 1)? };
                src.copy_to(src_off + i, &mut self.sector_mut(slot)[off..off + k]);
                i += k;
                fpos += k as u64;
                off = 0;
                lba += 1;
                continue;
            }
            let full = (n - i) / SS;
            let bytes = full * SS;
            if full >= DIRECT_MIN_SECTORS {
                match src {
                    Src::Data(d) => {
                        let b = &d[src_off + i..src_off + i + bytes];
                        dev.write(lba, b).map_err(|_| Error::Io)?;
                        self.absorb(lba, b);
                    }
                    Src::Zero(_) => {
                        let chunk = full.min(256);
                        let zeros = vec![0u8; chunk * SS];
                        let mut s = 0;
                        while s < full {
                            let m = (full - s).min(chunk);
                            let b = &zeros[..m * SS];
                            dev.write(lba + s as u64, b).map_err(|_| Error::Io)?;
                            self.absorb(lba + s as u64, b);
                            s += m;
                        }
                    }
                }
            } else {
                for j in 0..full {
                    let slot = self.get_overwrite(dev, lba + j as u64)?;
                    src.copy_to(src_off + i + j * SS, self.sector_mut(slot));
                }
            }
            i += bytes;
            fpos += bytes as u64;
            lba += full as u64;
        }
        Ok(())
    }
}
