//! Block and inode allocation through the group bitmaps.
//!
//! Group descriptors and superblock counters are updated in memory and
//! written (with bitmap and descriptor checksums) at commit time. Blocks
//! freed since the last commit are remembered in `pending_free` and never
//! handed out again before that commit, so a crash cannot leave committed
//! metadata pointing at blocks that new data has already overwritten.
//!
//! With `bigalloc` a bit of a block bitmap, and the free count of a group,
//! stand for a cluster of blocks. Blocks are then allocated and freed in whole
//! clusters; the free count of the superblock is in blocks all the same.

use alloc::vec::Vec;

use crate::cache::Kind;
use crate::crc::crc32c_le;
use crate::fs::Ext4Fs;
use crate::sb::{BG_BLOCK_UNINIT, BG_INODE_UNINIT, GroupDesc, group_has_super};
use crate::{BlockDev, Error};

fn bit(b: &[u8], i: usize) -> bool {
    b[i / 8] & (1 << (i % 8)) != 0
}

fn set_bit(b: &mut [u8], i: usize) {
    b[i / 8] |= 1 << (i % 8);
}

fn clear_bit(b: &mut [u8], i: usize) {
    b[i / 8] &= !(1 << (i % 8));
}

/// First clear bit at or after `from` and below `end`.
fn find_zero(b: &[u8], from: usize, end: usize) -> Option<usize> {
    let mut i = from;
    while i < end {
        if i.is_multiple_of(8) && i + 8 <= end && b[i / 8] == 0xFF {
            i += 8;
            continue;
        }
        if !bit(b, i) {
            return Some(i);
        }
        i += 1;
    }
    None
}

impl<D: BlockDev> Ext4Fs<D> {
    /// First block of group `g`.
    pub(crate) fn group_first_block(&self, g: u32) -> u64 {
        self.sb.first_data_block() as u64 + g as u64 * self.sb.blocks_per_group() as u64
    }

    /// Number of blocks in group `g` (the last group may be short).
    pub(crate) fn group_blocks(&self, g: u32) -> u64 {
        let first = self.group_first_block(g);
        (self.sb.blocks_count() - first).min(self.sb.blocks_per_group() as u64)
    }

    /// Number of clusters in group `g`.
    pub(crate) fn group_clusters(&self, g: u32) -> u64 {
        self.group_blocks(g).div_ceil(self.ratio as u64)
    }

    pub(crate) fn group_of_block(&self, blk: u64) -> u32 {
        ((blk.saturating_sub(self.sb.first_data_block() as u64)) / self.sb.blocks_per_group() as u64) as u32
    }

    /// Number of blocks used by the superblock, GDT and reserved GDT
    /// blocks in group `g` (0 if the group has no backup).
    pub(crate) fn group_super_overhead(&self, g: u32) -> u64 {
        if !group_has_super(&self.sb, g) {
            return 0;
        }
        // Block 0 of a 1 KiB volume with clusters is the boot block.
        let boot = if g == 0 { self.gdt_start - 1 - self.sb.first_data_block() as u64 } else { 0 };
        boot + 1 + self.gdt_blocks + self.sb.reserved_gdt_blocks() as u64
    }

    fn mark_group(&mut self, g: u32) {
        self.dirty_groups.insert(g);
        self.sb_dirty = true;
    }

    /// The block bitmap of a group that holds only its own metadata.
    pub(crate) fn fresh_block_bitmap(&self, g: u32, gd: &GroupDesc) -> Vec<u8> {
        let first = self.group_first_block(g);
        let n = self.group_blocks(g);
        let itable_len = (self.sb.inodes_per_group() as u64 * self.inode_size as u64).div_ceil(self.bs as u64);
        let mut b = alloc::vec![0; self.bs];
        for (start, len) in [(first, self.group_super_overhead(g)), (gd.block_bitmap(), 1), (gd.inode_bitmap(), 1), (gd.inode_table(), itable_len)] {
            for x in start.max(first)..(start + len).min(first + n) {
                set_bit(&mut b, ((x - first) / self.ratio as u64) as usize);
            }
        }
        for i in self.group_clusters(g) as usize..self.bs * 8 {
            set_bit(&mut b, i);
        }
        b
    }

    /// Block number of group `g`'s block bitmap, initialising an
    /// uninitialised (`BLOCK_UNINIT`) bitmap in the cache first.
    fn block_bitmap(&mut self, g: u32) -> Result<u64, Error> {
        let gd = self.groups[g as usize].clone();
        let blk = gd.block_bitmap();
        if blk == 0 || blk >= self.sb.blocks_count() {
            return Err(Error::Corrupt);
        }
        if gd.flags() & BG_BLOCK_UNINIT != 0 {
            let fresh = self.fresh_block_bitmap(g, &gd);
            self.cache.get_new(&self.dev, blk, Kind::Meta)?.copy_from_slice(&fresh);
            let f = gd.flags() & !BG_BLOCK_UNINIT;
            self.groups[g as usize].set_flags(f);
            self.mark_group(g);
        }
        Ok(blk)
    }

    /// Block number of group `g`'s inode bitmap (initialised if needed).
    fn inode_bitmap(&mut self, g: u32) -> Result<u64, Error> {
        let gd = self.groups[g as usize].clone();
        let blk = gd.inode_bitmap();
        if blk == 0 || blk >= self.sb.blocks_count() {
            return Err(Error::Corrupt);
        }
        if gd.flags() & BG_INODE_UNINIT != 0 {
            let ipg = self.sb.inodes_per_group() as usize;
            let bs = self.bs;
            let b = self.cache.get_new(&self.dev, blk, Kind::Meta)?;
            b.fill(0);
            for i in ipg..bs * 8 {
                set_bit(b, i);
            }
            let f = gd.flags() & !BG_INODE_UNINIT;
            self.groups[g as usize].set_flags(f);
            self.mark_group(g);
        }
        Ok(blk)
    }

    /// End of the pending-free range containing `blk`, if any.
    fn pending_end(&self, blk: u64) -> Option<u64> {
        let (&s, &len) = self.pending_free.range(..=blk).next_back()?;
        if blk < s + len { Some(s + len) } else { None }
    }

    /// Allocate up to `want` contiguous blocks, preferably at `goal`.
    /// Returns the first block and the number allocated (at least 1; whole
    /// clusters, so there may be more than `want`).
    pub(crate) fn alloc_blocks(&mut self, goal: u64, want: u32) -> Result<(u64, u32), Error> {
        self.check_writable()?;
        if self.sb.free_blocks() == 0 {
            return Err(Error::NoSpace);
        }
        let ngroups = self.group_count;
        let r = self.ratio as u64;
        let want = want.div_ceil(self.ratio);
        let goal = goal.clamp(self.sb.first_data_block() as u64, self.sb.blocks_count() - 1);
        let g0 = self.group_of_block(goal).min(ngroups - 1);
        for i in 0..=ngroups {
            let g = (g0 + i) % ngroups;
            if self.groups[g as usize].free_blocks() == 0 {
                continue;
            }
            let first = self.group_first_block(g);
            let n = self.group_clusters(g) as usize;
            let mut start = if i == 0 { ((goal - first) / r) as usize } else { 0 };
            let bmp = self.block_bitmap(g)?;
            loop {
                let found = {
                    let b = self.cache.get(&self.dev, bmp)?;
                    find_zero(b, start, n)
                };
                let Some(idx) = found else { break };
                let blk = first + idx as u64 * r;
                if let Some(end) = self.pending_end(blk) {
                    start = (end - first).div_ceil(r) as usize;
                    continue;
                }
                // Extend the run.
                let mut len = 1usize;
                {
                    let b = self.cache.get(&self.dev, bmp)?;
                    while len < want as usize && idx + len < n && !bit(b, idx + len) {
                        len += 1;
                    }
                }
                // Cut at the next pending-free range.
                if let Some((&s, _)) = self.pending_free.range(blk + 1..blk + len as u64 * r).next() {
                    len = ((s - blk) / r) as usize;
                }
                let b = self.cache.get_mut(&self.dev, bmp, Kind::Meta)?;
                for k in idx..idx + len {
                    set_bit(b, k);
                }
                let gd = &mut self.groups[g as usize];
                let fb = gd.free_blocks().saturating_sub(len as u32);
                gd.set_free_blocks(fb);
                let total = self.sb.free_blocks().saturating_sub(len as u64 * r);
                self.sb.set_free_blocks(total);
                self.mark_group(g);
                return Ok((blk, len as u32 * self.ratio));
            }
        }
        Err(Error::NoSpace)
    }

    /// Return `count` blocks starting at `start` to the free pool, with the
    /// whole clusters they are in.
    pub(crate) fn free_blocks(&mut self, start: u64, count: u64) -> Result<(), Error> {
        self.check_writable()?;
        if count == 0 {
            return Ok(());
        }
        if start < self.sb.first_data_block() as u64 || start.checked_add(count).is_none_or(|e| e > self.sb.blocks_count()) {
            return Err(Error::Corrupt);
        }
        let r = self.ratio as u64;
        let end = (start + count).next_multiple_of(r).min(self.sb.blocks_count());
        let start = if r > 1 { start - start % r } else { start };
        let count = end - start;
        self.cache.discard(start, count);
        let mut blk = start;
        while blk < end {
            let g = self.group_of_block(blk);
            let first = self.group_first_block(g);
            let gend = (first + self.group_blocks(g)).min(end);
            let bmp = self.block_bitmap(g)?;
            let b = self.cache.get_mut(&self.dev, bmp, Kind::Meta)?;
            let mut freed = 0u32;
            for x in (blk..gend).step_by(r as usize) {
                let i = ((x - first) / r) as usize;
                if bit(b, i) {
                    clear_bit(b, i);
                    freed += 1;
                }
            }
            let gd = &mut self.groups[g as usize];
            let fb = gd.free_blocks() + freed;
            gd.set_free_blocks(fb);
            let total = self.sb.free_blocks() + freed as u64 * r;
            self.sb.set_free_blocks(total);
            self.mark_group(g);
            blk = gend;
        }
        // Remember the range until the next commit (merge with a neighbour).
        if let Some((&s, len)) = self.pending_free.range_mut(..=start).next_back()
            && s + *len == start
        {
            *len += count;
        } else {
            self.pending_free.insert(start, count);
        }
        Ok(())
    }

    /// Allocate an inode, preferably in group `pref`. Directories are spread
    /// over groups with more than average free inodes.
    pub(crate) fn alloc_inode(&mut self, pref: u32, is_dir: bool) -> Result<u32, Error> {
        self.check_writable()?;
        if self.sb.free_inodes() == 0 {
            return Err(Error::NoSpace);
        }
        let ngroups = self.group_count;
        let ipg = self.sb.inodes_per_group();
        let mut start = pref.min(ngroups - 1);
        if is_dir && ngroups > 1 {
            let avg = self.sb.free_inodes() / ngroups;
            let mut best = None;
            for i in 0..ngroups {
                let g = (pref + 1 + i) % ngroups;
                let gd = &self.groups[g as usize];
                if gd.free_inodes() > 0 && gd.free_inodes() >= avg {
                    let score = gd.free_blocks();
                    if best.is_none_or(|(_, s)| score > s) {
                        best = Some((g, score));
                    }
                }
            }
            if let Some((g, _)) = best {
                start = g;
            }
        }
        for i in 0..ngroups {
            let g = (start + i) % ngroups;
            if self.groups[g as usize].free_inodes() == 0 {
                continue;
            }
            let from = if g == 0 { self.sb.first_ino().saturating_sub(1) as usize } else { 0 };
            let bmp = self.inode_bitmap(g)?;
            let found = {
                let b = self.cache.get(&self.dev, bmp)?;
                find_zero(b, from, ipg as usize)
            };
            let Some(idx) = found else { continue };
            let b = self.cache.get_mut(&self.dev, bmp, Kind::Meta)?;
            set_bit(b, idx);
            if !self.quota.is_empty() {
                // What the record held (perhaps never written) is not charged.
                let (blk, off) = self.inode_location(g * ipg + idx as u32 + 1)?;
                let isz = self.inode_size;
                self.cache.get_mut(&self.dev, blk, Kind::Meta)?[off..off + isz].fill(0);
            }
            let csum_groups = GroupDesc::has_checksum(&self.sb);
            let gd = &mut self.groups[g as usize];
            let fi = gd.free_inodes().saturating_sub(1);
            gd.set_free_inodes(fi);
            if is_dir {
                let d = gd.used_dirs() + 1;
                gd.set_used_dirs(d);
            }
            if csum_groups {
                let used = ipg - gd.itable_unused().min(ipg);
                if idx as u32 + 1 > used {
                    gd.set_itable_unused(ipg - (idx as u32 + 1));
                }
            }
            let total = self.sb.free_inodes().saturating_sub(1);
            self.sb.set_free_inodes(total);
            self.mark_group(g);
            return Ok(g * ipg + idx as u32 + 1);
        }
        Err(Error::NoSpace)
    }

    /// Whether the inode bitmap has `ino` in use.
    pub(crate) fn inode_in_use(&mut self, ino: u32) -> Result<bool, Error> {
        let ipg = self.sb.inodes_per_group();
        if ino == 0 || ino > self.sb.inodes_count() {
            return Ok(false);
        }
        let bmp = self.inode_bitmap((ino - 1) / ipg)?;
        Ok(bit(self.cache.get(&self.dev, bmp)?, ((ino - 1) % ipg) as usize))
    }

    /// Release inode `ino` in the bitmap.
    pub(crate) fn free_inode(&mut self, ino: u32, is_dir: bool) -> Result<(), Error> {
        let ipg = self.sb.inodes_per_group();
        let g = (ino - 1) / ipg;
        let idx = ((ino - 1) % ipg) as usize;
        if g >= self.group_count {
            return Err(Error::Corrupt);
        }
        let bmp = self.inode_bitmap(g)?;
        let b = self.cache.get_mut(&self.dev, bmp, Kind::Meta)?;
        if !bit(b, idx) {
            return Ok(());
        }
        clear_bit(b, idx);
        let gd = &mut self.groups[g as usize];
        let fi = gd.free_inodes() + 1;
        gd.set_free_inodes(fi);
        if is_dir {
            let d = gd.used_dirs().saturating_sub(1);
            gd.set_used_dirs(d);
        }
        let total = self.sb.free_inodes() + 1;
        self.sb.set_free_inodes(total);
        self.mark_group(g);
        Ok(())
    }

    /// Recompute the bitmap and descriptor checksums of modified groups and
    /// write the descriptors (and the superblock) into their cached blocks.
    pub(crate) fn write_group_descs(&mut self) -> Result<(), Error> {
        let groups: Vec<u32> = self.dirty_groups.iter().copied().collect();
        let seed = self.csum_seed;
        let csum = self.sb.metadata_csum();
        let ds = self.sb.desc_size();
        for g in groups {
            let gd = self.groups[g as usize].clone();
            let mut gd2 = gd.clone();
            if csum {
                if gd.flags() & BG_BLOCK_UNINIT == 0 {
                    let n = self.sb.clusters_per_group() as usize / 8;
                    let b = self.cache.get(&self.dev, gd.block_bitmap())?;
                    gd2.set_block_bitmap_csum(crc32c_le(seed, &b[..n.min(b.len())]));
                }
                if gd.flags() & BG_INODE_UNINIT == 0 {
                    let n = self.sb.inodes_per_group() as usize / 8;
                    let b = self.cache.get(&self.dev, gd.inode_bitmap())?;
                    gd2.set_inode_bitmap_csum(crc32c_le(seed, &b[..n.min(b.len())]));
                }
            }
            gd2.update_checksum(&self.sb, g);
            let byte = g as usize * ds;
            let blk = self.gdt_start + (byte / self.bs) as u64;
            let off = byte % self.bs;
            let b = self.cache.get_mut(&self.dev, blk, Kind::Meta)?;
            b[off..off + ds].copy_from_slice(&gd2.raw);
            self.groups[g as usize] = gd2;
        }
        self.dirty_groups.clear();
        Ok(())
    }
}
