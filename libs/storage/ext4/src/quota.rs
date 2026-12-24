//! Quota files (`quota` and `project` features): how much space and how many
//! files every user, group and project has.
//!
//! The usage changes with the inode records ([`Ext4Fs::write_inode`]), in the
//! same transaction. Limits are kept, but not enforced here.
//!
//! A quota file is a tree in blocks of 1 KiB (of any block size of the
//! volume). Block 0 is the header; block 1 the root of a tree with a level for
//! every byte of the 32-bit id, the highest first; the leaves hold 14 records
//! in any order. Unused blocks, and leaves with room, are on lists.

use alloc::collections::btree_map::Entry;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

use crate::bytes::*;
use crate::cache::Kind;
use crate::extent::Map;
use crate::fs::Ext4Fs;
use crate::inode::{Inode, ROOT_INO, S_IFMT, S_IFREG};
use crate::sb::*;
use crate::{BlockDev, Error};

/// Size of a quota block.
const QBS: usize = 1024;
/// Magic numbers of the files for users, groups and projects.
const MAGIC: [u32; 3] = [0xD9C0_1F11, 0xD9C0_1927, 0xD9C0_3F14];
/// The version with 64-bit fields.
const VERSION: u32 = 1;

// Header fields.
const H_BLOCKS: usize = 0x14;
const H_FREE_BLOCK: usize = 0x18;
const H_FREE_ENTRY: usize = 0x1C;

/// Levels of the tree above the leaves.
const DEPTH: u32 = 4;
/// Header of a leaf: next and previous leaf with room, number of records.
const LEAF_HEADER: usize = 16;
const RECORD: usize = 72;
const RECORDS: usize = (QBS - LEAF_HEADER) / RECORD;

// Record fields.
const R_SOFT_INODES: usize = 16;
const R_INODES: usize = 24;
const R_SOFT_KIB: usize = 40;
const R_BYTES: usize = 48;
const R_TIME_BYTES: usize = 56;
const R_TIME_INODES: usize = 64;

/// A quota file in use.
#[derive(Clone, Copy)]
pub(crate) struct QuotaFile {
    /// 0: users, 1: groups, 2: projects.
    pub kind: usize,
    pub ino: u32,
}

/// Blocks of a quota file being changed.
type Staged = BTreeMap<u32, Vec<u8>>;

/// Whom an inode is charged to, and its size in bytes.
#[derive(PartialEq, Eq)]
struct Charge {
    ids: [u32; 3],
    bytes: u64,
}

fn unused(record: &[u8]) -> bool {
    record.iter().all(|&b| b == 0)
}

/// Add to the usage of a record, and stop a grace time that is over.
fn charge_record(r: &mut [u8], bytes: i64, inodes: i64) {
    let b = le64(r, R_BYTES).saturating_add_signed(bytes);
    let n = le64(r, R_INODES).saturating_add_signed(inodes);
    set_le64(r, R_BYTES, b);
    set_le64(r, R_INODES, n);
    if b.div_ceil(1024) <= le64(r, R_SOFT_KIB) {
        set_le64(r, R_TIME_BYTES, 0);
    }
    if n <= le64(r, R_SOFT_INODES) {
        set_le64(r, R_TIME_INODES, 0);
    }
    if unused(r) {
        // The record of id 0 would look unused.
        set_le64(r, R_TIME_INODES, 1);
    }
}

impl<D: BlockDev> Ext4Fs<D> {
    /// The quota files the superblock names.
    pub(crate) fn quota_files(&self) -> Vec<QuotaFile> {
        if !self.sb.has_ro_compat(RO_COMPAT_QUOTA) {
            return Vec::new();
        }
        let inos = [self.sb.usr_quota_inum(), self.sb.grp_quota_inum(), self.sb.prj_quota_inum()];
        inos.into_iter().enumerate().filter(|&(_, ino)| ino != 0).map(|(kind, ino)| QuotaFile { kind, ino }).collect()
    }

    /// Start keeping the quota files; false if one cannot be used.
    pub(crate) fn quota_open(&mut self) -> Result<bool, Error> {
        let files = self.quota_files();
        for f in &files {
            match self.quota_header(f) {
                Ok(_) => {}
                Err(Error::Io) => return Err(Error::Io),
                Err(_) => return Ok(false),
            }
        }
        self.quota = files;
        Ok(true)
    }

    fn quota_header(&mut self, f: &QuotaFile) -> Result<Vec<u8>, Error> {
        let ind = self.read_inode(f.ino)?;
        let h = self.qblock(f, 0)?;
        let blocks = le32(&h, H_BLOCKS);
        let ok = ind.mode() & S_IFMT == S_IFREG
            && ind.has_extents()
            && le32(&h, 0) == MAGIC[f.kind]
            && le32(&h, 4) == VERSION
            && blocks >= 2
            && blocks as u64 * QBS as u64 <= ind.size()
            && le32(&h, H_FREE_BLOCK) < blocks
            && le32(&h, H_FREE_ENTRY) < blocks;
        if ok { Ok(h) } else { Err(Error::Corrupt) }
    }

    /// Where quota block `n` is on the volume.
    fn qpos(&mut self, f: &QuotaFile, n: u32) -> Result<(u64, usize), Error> {
        let ind = self.read_inode(f.ino)?;
        let at = n as u64 * QBS as u64;
        match self.map_block(&ind, (at / self.bs as u64) as u32)? {
            Map::Mapped { pblk, unwritten: false, .. } if pblk < self.sb.blocks_count() => Ok((pblk, (at % self.bs as u64) as usize)),
            _ => Err(Error::Corrupt),
        }
    }

    fn qblock(&mut self, f: &QuotaFile, n: u32) -> Result<Vec<u8>, Error> {
        let (blk, off) = self.qpos(f, n)?;
        Ok(self.cache.get(&self.dev, blk)?[off..off + QBS].to_vec())
    }

    fn put_qblock(&mut self, f: &QuotaFile, n: u32, b: &[u8]) -> Result<(), Error> {
        let (blk, off) = self.qpos(f, n)?;
        self.cache.get_mut(&self.dev, blk, Kind::Meta)?[off..off + QBS].copy_from_slice(b);
        Ok(())
    }

    /// Quota block `n`, to be changed.
    fn staged<'a>(&mut self, f: &QuotaFile, st: &'a mut Staged, n: u32) -> Result<&'a mut Vec<u8>, Error> {
        match st.entry(n) {
            Entry::Occupied(e) => Ok(e.into_mut()),
            Entry::Vacant(e) => Ok(e.insert(self.qblock(f, n)?)),
        }
    }

    /// Give a quota file room for `blocks` quota blocks.
    fn quota_grow(&mut self, f: &QuotaFile, blocks: u64) -> Result<(), Error> {
        let mut ind = self.read_inode(f.ino)?;
        let bs = self.bs as u64;
        while ind.size() < blocks * QBS as u64 {
            let l = ind.size().div_ceil(bs);
            if l * bs < blocks * QBS as u64 {
                let goal = match l.checked_sub(1).map(|p| self.map_block(&ind, p as u32)).transpose()? {
                    Some(Map::Mapped { pblk, .. }) => pblk + 1,
                    _ => self.inode_goal(f.ino),
                };
                let (p, _) = self.map_new(&mut ind, l as u32, 1, goal)?;
                self.cache.get_new(&self.dev, p, Kind::Meta)?.fill(0);
                ind.set_size((l + 1) * bs);
            } else {
                ind.set_size(l * bs);
            }
            self.write_inode(&mut ind)?;
        }
        Ok(())
    }

    /// Where the record of `id` is: (quota block, offset).
    fn quota_find(&mut self, f: &QuotaFile, id: u32) -> Result<Option<(u32, usize)>, Error> {
        let blocks = le32(&self.quota_header(f)?, H_BLOCKS);
        let mut n = 1;
        for i in id.to_be_bytes() {
            n = le32(&self.qblock(f, n)?, i as usize * 4);
            if n == 0 {
                return Ok(None);
            }
            if n >= blocks {
                return Err(Error::Corrupt);
            }
        }
        let b = self.qblock(f, n)?;
        let mut offs = (0..RECORDS).map(|i| LEAF_HEADER + i * RECORD);
        Ok(offs.find(|&o| le32(&b, o) == id && !unused(&b[o..o + RECORD])).map(|o| (n, o)))
    }

    /// Take a quota block: an unused one, or the next at the end.
    fn quota_alloc(&mut self, f: &QuotaFile, st: &mut Staged) -> Result<u32, Error> {
        let h = self.staged(f, st, 0)?;
        let (n, blocks) = (le32(h, H_FREE_BLOCK), le32(h, H_BLOCKS));
        if n == 0 {
            set_le32(h, H_BLOCKS, blocks + 1);
            st.insert(blocks, vec![0; QBS]);
            return Ok(blocks);
        }
        if n >= blocks || st.contains_key(&n) {
            return Err(Error::Corrupt);
        }
        let next = le32(&self.qblock(f, n)?, 0);
        set_le32(self.staged(f, st, 0)?, H_FREE_BLOCK, next);
        st.insert(n, vec![0; QBS]);
        Ok(n)
    }

    /// Add a record for `id`, which has none; returns where it is.
    fn quota_add(&mut self, f: &QuotaFile, id: u32) -> Result<(u32, usize), Error> {
        let blocks = le32(&self.quota_header(f)?, H_BLOCKS);
        self.quota_grow(f, blocks as u64 + DEPTH as u64)?;
        let mut st = Staged::new();
        // A leaf with room.
        let mut leaf = le32(self.staged(f, &mut st, 0)?, H_FREE_ENTRY);
        if leaf == 0 {
            leaf = self.quota_alloc(f, &mut st)?;
            set_le32(self.staged(f, &mut st, 0)?, H_FREE_ENTRY, leaf);
        }
        if leaf < 2 {
            return Err(Error::Corrupt);
        }
        let b = self.staged(f, &mut st, leaf)?;
        let slot = (0..RECORDS).map(|i| LEAF_HEADER + i * RECORD).find(|&o| unused(&b[o..o + RECORD])).ok_or(Error::Corrupt)?;
        let count = le16(b, 8) + 1;
        set_le16(b, 8, count);
        set_le32(b, slot, id);
        if id == 0 {
            set_le64(b, slot + R_TIME_INODES, 1);
        }
        if count as usize >= RECORDS {
            // Full: off the list.
            let (next, prev) = (le32(b, 0), le32(b, 4));
            b[..8].fill(0);
            if next >= blocks || prev >= blocks {
                return Err(Error::Corrupt);
            }
            if next != 0 {
                set_le32(self.staged(f, &mut st, next)?, 4, prev);
            }
            let (n, at) = if prev != 0 { (prev, 0) } else { (0, H_FREE_ENTRY) };
            set_le32(self.staged(f, &mut st, n)?, at, next);
        }
        // The way to it.
        let mut n = 1;
        for (level, i) in id.to_be_bytes().into_iter().enumerate() {
            let at = i as usize * 4;
            let mut child = le32(self.staged(f, &mut st, n)?, at);
            if level as u32 == DEPTH - 1 {
                if child != 0 {
                    return Err(Error::Corrupt);
                }
                child = leaf;
            } else if child == 0 {
                child = self.quota_alloc(f, &mut st)?;
            } else if child >= blocks {
                return Err(Error::Corrupt);
            }
            set_le32(self.staged(f, &mut st, n)?, at, child);
            n = child;
        }
        for (n, b) in st {
            self.put_qblock(f, n, &b)?;
        }
        Ok((leaf, slot))
    }

    fn quota_charge(&mut self, f: &QuotaFile, id: u32, bytes: i64, inodes: i64) -> Result<(), Error> {
        let (n, o) = match self.quota_find(f, id)? {
            Some(at) => at,
            None if bytes > 0 || inodes > 0 => self.quota_add(f, id)?,
            None => return Ok(()),
        };
        let mut b = self.qblock(f, n)?;
        charge_record(&mut b[o..o + RECORD], bytes, inodes);
        self.put_qblock(f, n, &b)
    }

    /// Whom `ind` is charged to (`None`: a free inode, or one of the file
    /// system's own).
    fn charge_of(&self, ind: &Inode) -> Option<Charge> {
        let own = [self.sb.journal_inum(), self.sb.usr_quota_inum(), self.sb.grp_quota_inum(), self.sb.prj_quota_inum(), self.sb.orphan_file_inum()];
        if ind.mode() == 0 || (ind.ino < self.sb.first_ino() && ind.ino != ROOT_INO) || own.contains(&ind.ino) {
            return None;
        }
        let project = if self.sb.has_ro_compat(RO_COMPAT_PROJECT) { ind.project() } else { 0 };
        let bytes = ind.blocks512(self.bs, self.sb.has_ro_compat(RO_COMPAT_HUGE_FILE)).saturating_mul(512);
        Some(Charge { ids: [ind.uid(), ind.gid(), project], bytes })
    }

    /// Charge what changes when the record of `ind` is written. Fails, with
    /// nothing changed, if there is no room for a new user.
    pub(crate) fn quota_change(&mut self, ind: &Inode) -> Result<(), Error> {
        if self.quota.is_empty() {
            return Ok(());
        }
        let (blk, off) = self.inode_location(ind.ino)?;
        let raw = self.cache.get(&self.dev, blk)?[off..off + self.inode_size].to_vec();
        let old = Inode { ino: ind.ino, raw };
        let old = if old.links() > 0 { self.charge_of(&old) } else { None };
        let new = if ind.links() > 0 { self.charge_of(ind) } else { None };
        self.quota_move(old, new)
    }

    /// Take back the charge of an inode without links that an interrupted
    /// session did not free.
    pub(crate) fn quota_orphan(&mut self, ind: &Inode) -> Result<(), Error> {
        let old = self.charge_of(ind);
        self.quota_move(old, None)
    }

    fn quota_move(&mut self, old: Option<Charge>, new: Option<Charge>) -> Result<(), Error> {
        if old == new {
            return Ok(());
        }
        let files = self.quota.clone();
        if let Some(c) = &new {
            for f in &files {
                if self.quota_find(f, c.ids[f.kind])?.is_none() {
                    self.quota_add(f, c.ids[f.kind])?;
                }
            }
        }
        for f in &files {
            match (&old, &new) {
                (Some(a), Some(b)) if a.ids[f.kind] == b.ids[f.kind] => {
                    if a.bytes != b.bytes {
                        self.quota_charge(f, a.ids[f.kind], b.bytes as i64 - a.bytes as i64, 0)?;
                    }
                }
                _ => {
                    if let Some(a) = &old {
                        self.quota_charge(f, a.ids[f.kind], -(a.bytes as i64), -1)?;
                    }
                    if let Some(b) = &new {
                        self.quota_charge(f, b.ids[f.kind], b.bytes as i64, 1)?;
                    }
                }
            }
        }
        Ok(())
    }

    // ---- the check ----

    /// Every record of a quota file, or `None` if the file is damaged; then
    /// `found` has the records that could be read.
    fn quota_records(&mut self, f: &QuotaFile, found: &mut BTreeMap<u32, [u8; RECORD]>) -> Result<bool, Error> {
        let h = match self.quota_header(f) {
            Ok(h) => h,
            Err(Error::Io) => return Err(Error::Io),
            Err(_) => return Ok(false),
        };
        let blocks = le32(&h, H_BLOCKS);
        let mut ok = true;
        let mut tree = BTreeSet::from([0, 1]);
        // Leaves, with the ids the tree has for each.
        let mut leaves: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        let mut todo = vec![(1u32, 0u32, 0u32)];
        while let Some((n, level, id)) = todo.pop() {
            let Ok(b) = self.qblock(f, n) else {
                ok = false;
                continue;
            };
            for i in 0..QBS / 4 {
                let child = le32(&b, i * 4);
                let id = id << 8 | (i & 0xFF) as u32;
                if child == 0 {
                    continue;
                }
                if child < 2 || child >= blocks || tree.contains(&child) || (level < DEPTH - 1 && leaves.contains_key(&child)) {
                    ok = false;
                } else if level == DEPTH - 1 {
                    leaves.entry(child).or_default().insert(id);
                } else {
                    tree.insert(child);
                    todo.push((child, level + 1, id));
                }
            }
        }
        let mut room = BTreeSet::new();
        for (&n, ids) in &leaves {
            let Ok(b) = self.qblock(f, n) else {
                ok = false;
                continue;
            };
            let mut count = 0;
            for r in b[LEAF_HEADER..].as_chunks::<RECORD>().0.iter().filter(|r| !unused(&r[..])) {
                count += 1;
                ok &= ids.contains(&le32(r, 0)) && found.insert(le32(r, 0), *r).is_none();
            }
            ok &= count == ids.len() && count == le16(&b, 8) as usize;
            if count < RECORDS {
                room.insert(n);
            }
        }
        // The lists: leaves with room both ways, unused blocks one way.
        let (mut n, mut prev) = (le32(&h, H_FREE_ENTRY), 0);
        while n != 0 && ok {
            let b = if room.remove(&n) { self.qblock(f, n)? } else { vec![0xFF; QBS] };
            ok = le32(&b, 4) == prev;
            (prev, n) = (n, le32(&b, 0));
        }
        let mut n = le32(&h, H_FREE_BLOCK);
        while n != 0 && ok {
            ok = n < blocks && !leaves.contains_key(&n) && tree.insert(n);
            n = if ok { le32(&self.qblock(f, n)?, 0) } else { 0 };
        }
        Ok(ok)
    }

    /// Compare the quota files with the inodes `used` and make them right.
    /// Returns what was wrong with each of the files, and whether it is
    /// repaired.
    pub(crate) fn quota_check(&mut self, used: &dyn Fn(u32) -> bool) -> Result<Vec<(QuotaFile, &'static str, bool)>, Error> {
        let files = self.quota_files();
        let mut out = Vec::new();
        if files.is_empty() {
            return Ok(out);
        }
        let mut want: [BTreeMap<u32, (u64, u64)>; 3] = Default::default();
        for ino in 1..=self.sb.inodes_count() {
            if !used(ino) {
                continue;
            }
            let ind = self.read_inode(ino)?;
            if let Some(c) = self.charge_of(&ind) {
                for f in &files {
                    let u = want[f.kind].entry(c.ids[f.kind]).or_default();
                    *u = (u.0.saturating_add(c.bytes), u.1 + 1);
                }
            }
        }
        for f in files {
            let mut have = BTreeMap::new();
            let intact = self.quota_records(&f, &mut have)?;
            let usage = |r: &[u8; RECORD]| (le64(r, R_BYTES), le64(r, R_INODES));
            let same =
                have.iter().all(|(id, r)| want[f.kind].get(id).copied().unwrap_or_default() == usage(r)) && want[f.kind].keys().all(|id| have.contains_key(id));
            if intact && same {
                continue;
            }
            let r = self.quota_write(&f, intact, &have, &want[f.kind]);
            if let Err(Error::Io) = r {
                return Err(Error::Io);
            }
            let why = if intact { "the usage in the quota file is wrong" } else { "the quota file is damaged" };
            out.push((f, why, r.is_ok()));
        }
        Ok(out)
    }

    /// Store the usage `want` in a quota file; one that is not `intact` is
    /// made anew, with the limits of the records `have`.
    fn quota_write(&mut self, f: &QuotaFile, intact: bool, have: &BTreeMap<u32, [u8; RECORD]>, want: &BTreeMap<u32, (u64, u64)>) -> Result<(), Error> {
        let ids: BTreeSet<u32> = have.keys().chain(want.keys()).copied().collect();
        if !intact {
            let ind = self.read_inode(f.ino)?;
            if ind.mode() & S_IFMT != S_IFREG || !ind.has_extents() {
                return Err(Error::Corrupt);
            }
            // The grace times stay if they are sensible (up to a year).
            let mut h = vec![0; QBS];
            if let Ok(old) = self.qblock(f, 0)
                && le32(&old, 0) == MAGIC[f.kind]
            {
                h[8..16].copy_from_slice(&old[8..16]);
            }
            for at in [8, 12] {
                if !(1..=365 * 86400).contains(&le32(&h, at)) {
                    set_le32(&mut h, at, 7 * 86400);
                }
            }
            set_le32(&mut h, 0, MAGIC[f.kind]);
            set_le32(&mut h, 4, VERSION);
            set_le32(&mut h, H_BLOCKS, 2);
            self.quota_grow(f, 2)?;
            self.put_qblock(f, 0, &h)?;
            self.put_qblock(f, 1, &[0; QBS])?;
        }
        for id in ids {
            let (n, o) = match self.quota_find(f, id)? {
                Some(at) => at,
                None => self.quota_add(f, id)?,
            };
            let mut b = self.qblock(f, n)?;
            let r = &mut b[o..o + RECORD];
            if let Some(old) = have.get(&id) {
                r.copy_from_slice(old);
            }
            let (bytes, inodes) = want.get(&id).copied().unwrap_or_default();
            set_le64(r, R_BYTES, bytes);
            set_le64(r, R_INODES, inodes);
            charge_record(r, 0, 0);
            self.put_qblock(f, n, &b)?;
        }
        Ok(())
    }
}
