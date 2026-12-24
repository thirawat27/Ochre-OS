//! The mounted file system: mounting, the public file and directory
//! operations, and committing changes to disk.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use crate::bytes::{le32, set_le32};
use crate::cache::{Cache, Kind};
use crate::crc::crc32c_le;
use crate::dir::{FT_DIR, FT_REG, ftype_of_mode};
use crate::extent::{Map, init_root};
use crate::inode::{FL_ENCRYPT, FL_EXTENTS, FL_PROJINHERIT, Inode, ROOT_INO, S_IFDIR, S_IFLNK, S_IFREG};
use crate::journal::Journal;
use crate::quota::QuotaFile;
use crate::sb::*;
use crate::{BlockDev, DirEntryInfo, Error, FileKind, Meta, Node, ReplayStats, SECTOR_SIZE};

/// Default cache size in blocks (2 MiB with 4 KiB blocks).
pub const DEFAULT_CACHE_BLOCKS: usize = 512;
/// Directories may have at most this many links (`dir_nlink` beyond).
const LINK_MAX: u16 = 65000;
/// Largest transfer handed to the device in one call.
const MAX_IO_BYTES: usize = 256 * 1024;

/// Magic at the end of every orphan file block.
const ORPHAN_BLOCK_MAGIC: u32 = 0x0B10_CA04;
/// Size of an orphan file block's tail (magic + checksum).
const ORPHAN_TAIL: usize = 8;

/// Options for [`Ext4Fs::mount_with`].
#[derive(Debug, Clone, Copy)]
pub struct MountOptions {
    /// Cache size in blocks.
    pub cache_blocks: usize,
    /// Never write to the device (a dirty journal is not replayed).
    pub read_only: bool,
}

impl Default for MountOptions {
    fn default() -> Self {
        MountOptions { cache_blocks: DEFAULT_CACHE_BLOCKS, read_only: false }
    }
}

fn default_clock() -> u64 {
    0
}

/// Whether the superblock's geometry is usable on a device of `sectors`
/// sectors (block, group and inode sizes, counts).
pub(crate) fn geometry_ok(sb: &Superblock, sectors: u64) -> Result<(), Error> {
    if sb.log_block_size() > 6 {
        return Err(Error::Corrupt);
    }
    let bs = 1024usize << sb.log_block_size();
    let isz = sb.inode_size();
    let bpg = sb.blocks_per_group();
    let ipg = sb.inodes_per_group();
    if !isz.is_power_of_two()
        || !(128..=bs).contains(&isz)
        || bpg == 0
        || !(sb.log_block_size()..=20).contains(&sb.log_cluster_size())
        || (sb.log_cluster_size() != sb.log_block_size()) && !sb.has_ro_compat(RO_COMPAT_BIGALLOC)
        || bpg as u64 > bs as u64 * 8 * sb.cluster_ratio() as u64
        || !bpg.is_multiple_of(sb.cluster_ratio())
        || bpg / sb.cluster_ratio() != sb.clusters_per_group()
        || ipg == 0
        || ipg as usize > bs * 8
        || sb.blocks_count() <= sb.first_data_block() as u64
        || sb.blocks_count().checked_mul((bs / SECTOR_SIZE) as u64).is_none_or(|n| n > sectors)
        || (sb.first_data_block() != 0) != (bs == 1024 && sb.cluster_ratio() == 1)
    {
        return Err(Error::Corrupt);
    }
    if sb.desc_size() < 32 || !sb.desc_size().is_power_of_two() || sb.desc_size() > bs {
        return Err(Error::Corrupt);
    }
    let group_count = (sb.blocks_count() - sb.first_data_block() as u64).div_ceil(bpg as u64);
    if group_count > u32::MAX as u64 || group_count * ipg as u64 != sb.inodes_count() as u64 {
        return Err(Error::Corrupt);
    }
    Ok(())
}

/// A mounted ext4 file system on a [`BlockDev`].
pub struct Ext4Fs<D: BlockDev> {
    pub(crate) dev: D,
    pub(crate) sb: Superblock,
    pub(crate) groups: Vec<GroupDesc>,
    pub(crate) dirty_groups: BTreeSet<u32>,
    pub(crate) sb_dirty: bool,
    pub(crate) cache: Cache,
    pub(crate) bs: usize,
    pub(crate) inode_size: usize,
    pub(crate) group_count: u32,
    /// First block of the group descriptor table.
    pub(crate) gdt_start: u64,
    /// Number of group descriptor table blocks.
    pub(crate) gdt_blocks: u64,
    /// Blocks per cluster (1 without `bigalloc`).
    pub(crate) ratio: u32,
    /// The quota files kept up to date.
    pub(crate) quota: Vec<QuotaFile>,
    pub(crate) csum_seed: u32,
    pub(crate) ro_reason: Option<&'static str>,
    pub(crate) clock: fn() -> u64,
    pub(crate) journal: Option<Journal>,
    /// Why the journal cannot be used (set when opened for checking).
    pub(crate) journal_problem: Option<&'static str>,
    /// Blocks freed since the last commit (start -> count).
    pub(crate) pending_free: BTreeMap<u64, u64>,
    pub(crate) rng: u64,
    pub(crate) replay: ReplayStats,
    /// Test hook: stop a commit right after the journal commit block.
    pub(crate) crash_after_commit: bool,
}

impl<D: BlockDev> Ext4Fs<D> {
    /// Mount the volume on `dev` with default options.
    pub fn mount(dev: D) -> Result<Self, Error> {
        Self::mount_with(dev, MountOptions::default())
    }

    /// Mount the volume on `dev`. A volume with features this library can
    /// read but not write is mounted read-only (see
    /// [`Ext4Fs::read_only_reason`]); a dirty journal is replayed first
    /// unless the volume is read-only.
    pub fn mount_with(dev: D, opts: MountOptions) -> Result<Self, Error> {
        let mut fs = Self::open(dev, opts, false)?;
        if fs.ro_reason.is_none() && !fs.quota_open()? {
            fs.ro_reason = Some("quota files are damaged or of a version this driver cannot write");
        }
        if fs.ro_reason.is_none() && (fs.sb.last_orphan() != 0 || fs.sb.has_ro_compat(RO_COMPAT_ORPHAN_PRESENT)) {
            fs.process_orphans()?;
        }
        if fs.ro_reason.is_none() {
            let mc = fs.sb.mnt_count().wrapping_add(1);
            fs.sb.set_mnt_count(mc);
            let now = fs.now();
            if now > 0 {
                fs.sb.set_mtime(now as u32);
            }
            fs.sb_dirty = true;
            if let Some(j) = fs.journal.as_mut() {
                j.mounted = true;
            }
        }
        Ok(fs)
    }

    /// Open the volume: validate the superblock, load the group
    /// descriptors, open the journal and replay it if needed.
    ///
    /// With `for_check` (the consistency checker, which works on a private
    /// overlay of the device) checksum mismatches and a damaged journal do
    /// not make the volume read-only; `ro_reason` then only records
    /// features this library cannot write, and `journal_problem` why the
    /// journal could not be used.
    pub(crate) fn open(dev: D, opts: MountOptions, for_check: bool) -> Result<Self, Error> {
        let mut raw = alloc::vec![0u8; 1024];
        dev.read(2, &mut raw).map_err(|_| Error::Io)?;
        let sb = Superblock::from_bytes(&raw);
        if sb.magic() != EXT4_MAGIC {
            return Err(Error::Unsupported);
        }
        if sb.has_incompat(!INCOMPAT_READ) {
            return Err(Error::Unsupported);
        }
        let bs = 1024usize.checked_shl(sb.log_block_size()).filter(|&b| b <= 65536).ok_or(Error::Unsupported)?;
        geometry_ok(&sb, dev.sectors())?;
        if sb.has_incompat(INCOMPAT_META_BG) {
            return Err(Error::Unsupported);
        }
        let bpg = sb.blocks_per_group();
        let isz = sb.inode_size();
        let group_count = (sb.blocks_count() - sb.first_data_block() as u64).div_ceil(bpg as u64) as u32;
        let ds = sb.desc_size();
        let gdt_blocks = (group_count as u64 * ds as u64).div_ceil(bs as u64);
        let gdt_start = sb.gdt_start();
        let ratio = sb.cluster_ratio();

        let mut ro_reason = None;
        if opts.read_only {
            ro_reason = Some("read-only mount requested");
        } else if sb.has_incompat(!INCOMPAT_WRITE) {
            ro_reason = Some("volume uses an incompatible feature this driver cannot write");
        } else if sb.has_ro_compat(!RO_COMPAT_WRITE) {
            ro_reason = Some("volume uses a read-only-compatible feature this driver cannot write");
        } else if !sb.checksum_ok() && !for_check {
            ro_reason = Some("superblock checksum mismatch");
        } else if sb.has_compat(COMPAT_HAS_JOURNAL) && sb.journal_inum() == 0 {
            ro_reason = Some("external journals are not supported");
        } else if ratio > 1 && (!sb.has_incompat(INCOMPAT_EXTENTS) || !sb.blocks_count().is_multiple_of(ratio as u64)) {
            ro_reason = Some("volume uses clusters in a way this driver cannot write");
        }
        let csum_seed = sb.csum_seed();
        let seed = u64::from_le_bytes(sb.uuid()[..8].try_into().unwrap_or([1; 8])) | 1;
        let mut fs = Ext4Fs {
            dev,
            sb,
            groups: Vec::new(),
            dirty_groups: BTreeSet::new(),
            sb_dirty: false,
            cache: Cache::new(bs, opts.cache_blocks),
            bs,
            inode_size: isz,
            group_count,
            gdt_start,
            gdt_blocks,
            ratio,
            quota: Vec::new(),
            csum_seed,
            ro_reason,
            clock: default_clock,
            journal: None,
            journal_problem: None,
            pending_free: BTreeMap::new(),
            rng: seed,
            replay: ReplayStats::default(),
            crash_after_commit: false,
        };
        fs.load_groups(for_check)?;
        if fs.sb.has_compat(COMPAT_HAS_JOURNAL) && fs.sb.journal_inum() != 0 {
            match fs.journal_open() {
                Ok(()) => {}
                Err(Error::Unsupported) => {
                    fs.journal_problem = Some("the journal uses unsupported features");
                    if fs.ro_reason.is_none() {
                        fs.ro_reason = Some("journal uses unsupported features");
                    }
                }
                Err(Error::Corrupt) if for_check => {
                    fs.journal_problem = Some("the journal is damaged");
                }
                Err(e) => return Err(e),
            }
            if fs.sb.has_incompat(INCOMPAT_RECOVER) {
                if fs.ro_reason.is_none() && fs.journal.is_some() {
                    match fs.journal_replay() {
                        Ok(()) => fs.load_groups(for_check)?,
                        Err(Error::Unsupported) => {
                            fs.journal_problem = Some("the journal holds fast commits, which cannot be replayed here,");
                            fs.ro_reason = Some("journal holds fast commits this driver cannot replay");
                        }
                        Err(e) => return Err(e),
                    }
                } else if fs.ro_reason.is_none() {
                    fs.ro_reason = Some("journal needs recovery but cannot be replayed");
                }
            }
        }
        Ok(fs)
    }

    fn load_groups(&mut self, for_check: bool) -> Result<(), Error> {
        let ds = self.sb.desc_size();
        let mut groups = Vec::with_capacity(self.group_count as usize);
        let mut bad = false;
        for g in 0..self.group_count {
            let byte = g as usize * ds;
            let blk = self.gdt_start + (byte / self.bs) as u64;
            let off = byte % self.bs;
            let b = self.cache.get(&self.dev, blk)?;
            let gd = GroupDesc::new(&b[off..off + ds]);
            if !gd.checksum_ok(&self.sb, g) {
                bad = true;
            }
            let lim = self.sb.blocks_count();
            if gd.block_bitmap() >= lim || gd.inode_bitmap() >= lim || gd.inode_table() >= lim {
                return Err(Error::Corrupt);
            }
            groups.push(gd);
        }
        if bad && self.ro_reason.is_none() && !for_check {
            self.ro_reason = Some("group descriptor checksum mismatch");
        }
        self.groups = groups;
        Ok(())
    }

    /// Set the function returning the current unix time (for timestamps).
    pub fn set_clock(&mut self, f: fn() -> u64) {
        self.clock = f;
        self.rng ^= f().wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    }

    pub(crate) fn now(&self) -> i64 {
        (self.clock)() as i64
    }

    /// Volume label.
    pub fn label(&self) -> String {
        self.sb.label()
    }

    /// Why the volume is mounted read-only (`None` if writable).
    pub fn read_only_reason(&self) -> Option<&'static str> {
        self.ro_reason
    }

    /// Whether the volume is mounted read-only.
    pub fn read_only(&self) -> bool {
        self.ro_reason.is_some()
    }

    /// Whether the superblock says errors were found on the volume
    /// (`s_state` error bit, set by another system or [`Ext4Fs::mark_errors`]); the
    /// volume should then be checked ([`crate::check_device`]).
    pub fn has_errors(&self) -> bool {
        self.sb.state() & STATE_ERROR != 0
    }

    /// Record in the superblock that the volume has errors (written with the
    /// next flush), so that it is checked before it is used again.
    pub fn mark_errors(&mut self) {
        if self.ro_reason.is_none() && !self.has_errors() {
            let s = self.sb.state() | STATE_ERROR;
            self.sb.set_state(s);
            self.sb_dirty = true;
        }
    }

    /// Stop using the volume for writes and forget every cached block (the
    /// device was changed behind this instance's back).
    pub fn set_read_only(&mut self, why: &'static str) {
        self.ro_reason = Some(why);
        self.cache.clear();
        self.dirty_groups.clear();
        self.sb_dirty = false;
        self.pending_free.clear();
    }

    /// What the journal replay during mount did.
    pub fn replay_stats(&self) -> ReplayStats {
        self.replay
    }

    /// Whether the volume has a jbd2 journal that is used for writes.
    pub fn has_journal(&self) -> bool {
        self.journal.is_some()
    }

    /// Block size in bytes.
    pub fn block_size(&self) -> usize {
        self.bs
    }

    /// Size of the volume in bytes.
    pub fn total_bytes(&self) -> u64 {
        self.sb.blocks_count() * self.bs as u64
    }

    /// Free space in bytes.
    pub fn free_bytes(&self) -> u64 {
        self.sb.free_blocks() * self.bs as u64
    }

    /// The underlying device.
    pub fn device(&self) -> &D {
        &self.dev
    }

    /// The root directory.
    pub fn root(&self) -> Node {
        Node { ino: ROOT_INO, generation: 0 }
    }

    pub(crate) fn check_writable(&self) -> Result<(), Error> {
        if self.ro_reason.is_some() { Err(Error::ReadOnly) } else { Ok(()) }
    }

    /// Resolve a node: the root node matches any generation.
    fn inode_of(&mut self, n: Node) -> Result<Inode, Error> {
        if n.ino == ROOT_INO {
            let ind = self.read_inode(ROOT_INO)?;
            if !ind.is_dir() {
                return Err(Error::Corrupt);
            }
            return Ok(ind);
        }
        self.node_inode(n)
    }

    /// [`inode_of`](Self::inode_of) for its contents: an encrypted file or
    /// folder has none to give (or change) without its key.
    fn plain_inode(&mut self, n: Node) -> Result<Inode, Error> {
        let ind = self.inode_of(n)?;
        if ind.flags() & FL_ENCRYPT != 0 { Err(Error::Unsupported) } else { Ok(ind) }
    }

    fn node_of(&self, ind: &Inode) -> Node {
        if ind.ino == ROOT_INO { self.root() } else { ind.node() }
    }

    /// Goal block for new blocks of inode `ino`: the start of its group.
    pub(crate) fn inode_goal(&self, ino: u32) -> u64 {
        let g = ((ino.max(1) - 1) / self.sb.inodes_per_group()).min(self.group_count - 1);
        self.group_first_block(g)
    }

    fn meta_of(&self, ind: &Inode) -> Meta {
        let huge = self.sb.has_ro_compat(RO_COMPAT_HUGE_FILE);
        Meta {
            ino: ind.ino,
            size: ind.size(),
            kind: ind.kind(),
            is_dir: ind.is_dir(),
            mode: ind.mode(),
            uid: ind.uid(),
            gid: ind.gid(),
            links: ind.links() as u32,
            mtime: ind.mtime(),
            ctime: ind.ctime(),
            atime: ind.atime(),
            crtime: ind.crtime(),
            allocated: ind.blocks512(self.bs, huge) * 512,
            read_only: self.ro_reason.is_some() || ind.mode() & 0o222 == 0,
        }
    }

    fn check_name(name: &str) -> Result<&[u8], Error> {
        let b = name.as_bytes();
        if b.is_empty() || b.len() > 255 || b.contains(&b'/') || b.contains(&0) || name == "." || name == ".." {
            return Err(Error::InvalidName);
        }
        Ok(b)
    }

    // ---- lookups ----------------------------------------------------------------------

    /// Metadata of a node.
    pub fn meta(&mut self, n: Node) -> Result<Meta, Error> {
        let ind = self.inode_of(n)?;
        Ok(self.meta_of(&ind))
    }

    /// Look up `name` in directory `dir`.
    pub fn lookup(&mut self, dir: Node, name: &str) -> Result<Node, Error> {
        let d = self.plain_inode(dir)?;
        if !d.is_dir() {
            return Err(Error::NotDir);
        }
        if name.is_empty() || name.len() > 255 || name.contains('/') {
            return Err(Error::NotFound);
        }
        let (ino, _) = self.dir_lookup(&d, name.as_bytes())?.ok_or(Error::NotFound)?;
        let ind = self.read_inode(ino)?;
        if ind.links() == 0 || ind.mode() == 0 {
            return Err(Error::Corrupt);
        }
        Ok(self.node_of(&ind))
    }

    /// Look up a `/`-separated path relative to the root.
    pub fn lookup_path(&mut self, path: &str) -> Result<Node, Error> {
        let mut n = self.root();
        for c in path.split('/').filter(|c| !c.is_empty()) {
            n = self.lookup(n, c)?;
        }
        Ok(n)
    }

    /// List a directory (without `.` and `..`).
    pub fn readdir(&mut self, dir: Node) -> Result<Vec<DirEntryInfo>, Error> {
        let d = self.plain_inode(dir)?;
        if !d.is_dir() {
            return Err(Error::NotDir);
        }
        let mut out = Vec::new();
        for (name, ino, _) in self.dir_entries(&d)? {
            if name == b"." || name == b".." {
                continue;
            }
            let Ok(ind) = self.read_inode(ino) else { continue };
            if ind.mode() == 0 {
                continue;
            }
            out.push(DirEntryInfo { name: String::from_utf8_lossy(&name).into_owned(), node: self.node_of(&ind), meta: self.meta_of(&ind) });
        }
        Ok(out)
    }

    // ---- file data -------------------------------------------------------------------

    /// Read file data at `offset`; returns the number of bytes read (0 at
    /// end of file). Symbolic links read as their target.
    pub fn read(&mut self, n: Node, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let mut ind = self.plain_inode(n)?;
        match ind.kind() {
            FileKind::Dir => return Err(Error::IsDir),
            FileKind::Other => return Ok(0),
            FileKind::Symlink if !ind.has_extents() && ind.size() < 60 && !ind.is_inline() => {
                let size = ind.size() as usize;
                let off = (offset as usize).min(size);
                let k = (size - off).min(buf.len());
                buf[..k].copy_from_slice(&ind.i_block()[off..off + k]);
                return Ok(k);
            }
            _ => {}
        }
        let size = ind.size();
        if offset >= size || buf.is_empty() {
            return Ok(0);
        }
        let total = (size - offset).min(buf.len() as u64) as usize;
        let bs = self.bs as u64;
        let mut done = 0usize;
        if ind.is_inline() {
            let data = ind.inline_data()?;
            let from = offset.min(data.len() as u64) as usize;
            let k = (data.len() - from).min(total);
            buf[..k].copy_from_slice(&data[from..from + k]);
            buf[k..total].fill(0);
            done = total;
        }
        while done < total {
            let pos = offset + done as u64;
            let lblk = u32::try_from(pos / bs).map_err(|_| Error::Corrupt)?;
            let boff = (pos % bs) as usize;
            let want = total - done;
            match self.map_block(&ind, lblk)? {
                Map::Hole { len } | Map::Mapped { len, unwritten: true, .. } => {
                    let k = ((len as u64 * bs - boff as u64).min(want as u64)) as usize;
                    buf[done..done + k].fill(0);
                    done += k;
                }
                Map::Mapped { pblk, len, .. } => {
                    if pblk + len as u64 > self.sb.blocks_count() {
                        return Err(Error::Corrupt);
                    }
                    if boff == 0 && want >= self.bs {
                        // Whole blocks straight from the device.
                        let nblk = (want / self.bs).min(len as usize).min(MAX_IO_BYTES / self.bs).max(1);
                        let bytes = nblk * self.bs;
                        let dst = &mut buf[done..done + bytes];
                        self.cache.dev_read(&self.dev, pblk, dst)?;
                        self.cache.overlay(pblk, dst);
                        done += bytes;
                    } else {
                        let k = (self.bs - boff).min(want);
                        let b = self.cache.get(&self.dev, pblk)?;
                        buf[done..done + k].copy_from_slice(&b[boff..boff + k]);
                        done += k;
                    }
                }
            }
        }
        // relatime: update atime if older than mtime/ctime or a day old.
        if self.ro_reason.is_none() {
            let now = self.now();
            let a = ind.atime();
            if a <= ind.mtime() || a <= ind.ctime() || now - a >= 86400 {
                ind.set_atime(now);
                self.write_inode(&mut ind)?;
            }
        }
        Ok(total)
    }

    /// Goal for a new block at logical `lblk`: after the previous block.
    fn data_goal(&mut self, ind: &Inode, lblk: u32) -> Result<u64, Error> {
        if lblk > 0
            && let Map::Mapped { pblk, .. } = self.map_block(ind, lblk - 1)?
        {
            return Ok(pblk + 1);
        }
        Ok(self.inode_goal(ind.ino))
    }

    /// Write file data at `offset` (gaps read back as zeros); returns the
    /// number of bytes written.
    pub fn write(&mut self, n: Node, offset: u64, data: &[u8]) -> Result<usize, Error> {
        self.check_writable()?;
        let mut ind = self.plain_inode(n)?;
        match ind.kind() {
            FileKind::Dir => return Err(Error::IsDir),
            FileKind::File => {}
            _ => return Err(Error::Unsupported),
        }
        if data.is_empty() {
            return Ok(0);
        }
        if !ind.has_extents() && !ind.is_inline() {
            return Err(Error::Unsupported);
        }
        let bs = self.bs as u64;
        let end = offset.checked_add(data.len() as u64).ok_or(Error::NoSpace)?;
        if end.div_ceil(bs) > u32::MAX as u64 {
            return Err(Error::NoSpace);
        }
        let r = if self.write_inline(&mut ind, offset, data)? { Ok(()) } else { self.write_inner(&mut ind, offset, data) };
        // Even after an error, keep the inode consistent with what was done.
        let now = self.now();
        let written = match r {
            Ok(()) => data.len(),
            Err(e) => {
                // What was written past the end of the file must not show up
                // when the file grows.
                if ind.has_extents() {
                    let size = ind.size();
                    self.cut(&mut ind, size)?;
                }
                self.write_inode(&mut ind)?;
                return Err(e);
            }
        };
        if end > ind.size() {
            ind.set_size(end);
        }
        ind.set_mtime(now);
        ind.set_ctime(now);
        self.write_inode(&mut ind)?;
        self.maybe_commit()?;
        Ok(written)
    }

    /// Write into the inode itself if the file is (or may be) inline and
    /// still fits; returns false, with the file's data in blocks, otherwise.
    fn write_inline(&mut self, ind: &mut Inode, offset: u64, data: &[u8]) -> Result<bool, Error> {
        let inline = ind.is_inline();
        if !inline && !self.may_inline(ind) {
            return Ok(false);
        }
        let end = offset + data.len() as u64;
        if self.resize_inline(ind, end.max(ind.size()))? {
            let mut b = ind.inline_data()?;
            b[offset as usize..end as usize].copy_from_slice(data);
            return if ind.set_inline_data(&b) { Ok(true) } else { Err(Error::Corrupt) };
        }
        if inline {
            self.inline_to_blocks(ind)?;
        }
        Ok(false)
    }

    /// Make room for `size` bytes in the inode, with zeros past the current
    /// end of the file; false (and no change) if they do not fit.
    fn resize_inline(&mut self, ind: &mut Inode, size: u64) -> Result<bool, Error> {
        if size > ind.max_inline() as u64 {
            return Ok(false);
        }
        let mut b = if ind.is_inline() { ind.inline_data()? } else { Vec::new() };
        b.truncate(ind.size().min(size) as usize);
        b.resize(size as usize, 0);
        Ok(ind.set_inline_data(&b))
    }

    pub(crate) fn write_inner(&mut self, ind: &mut Inode, offset: u64, data: &[u8]) -> Result<(), Error> {
        let bs = self.bs as u64;
        let end = offset + data.len() as u64;
        let last_blk = (end - 1) / bs; // inclusive
        let mut pos = offset;
        while pos < end {
            let lblk = (pos / bs) as u32;
            let (pblk, run, fresh) = match self.map_block(ind, lblk)? {
                Map::Hole { len } => {
                    let need = (last_blk - lblk as u64 + 1).min(len as u64).min(u32::MAX as u64) as u32;
                    let goal = self.data_goal(ind, lblk)?;
                    let (p, got) = self.map_new(ind, lblk, need, goal)?;
                    (p, got, true)
                }
                Map::Mapped { unwritten: true, .. } => {
                    self.convert_unwritten(ind, lblk)?;
                    continue;
                }
                Map::Mapped { pblk, len, .. } => {
                    let need = (last_blk - lblk as u64 + 1).min(len as u64) as u32;
                    (pblk, need, false)
                }
            };
            if pblk + run as u64 > self.sb.blocks_count() {
                return Err(Error::Corrupt);
            }
            // Copy into the run [lblk, lblk + run).
            let run_end = ((lblk as u64 + run as u64) * bs).min(end);
            while pos < run_end {
                let boff = (pos % bs) as usize;
                let p = pblk + (pos / bs - lblk as u64);
                let src = &data[(pos - offset) as usize..];
                if boff == 0 && run_end - pos >= bs {
                    let nblk = (((run_end - pos) / bs) as usize).min(MAX_IO_BYTES / self.bs).max(1);
                    let bytes = nblk * self.bs;
                    self.cache.dev_write(&self.dev, p, &src[..bytes])?;
                    self.cache.absorb(p, &src[..bytes]);
                    pos += bytes as u64;
                } else {
                    let k = ((bs - boff as u64).min(run_end - pos)) as usize;
                    let b = if fresh { self.cache.get_new(&self.dev, p, Kind::Data)? } else { self.cache.get_mut(&self.dev, p, Kind::Data)? };
                    b[boff..boff + k].copy_from_slice(&src[..k]);
                    pos += k as u64;
                }
            }
        }
        Ok(())
    }

    /// Zero the blocks of the unwritten extent containing `lblk` on disk
    /// and mark it written.
    fn convert_unwritten(&mut self, ind: &mut Inode, lblk: u32) -> Result<(), Error> {
        let ext = self.extent_list(ind)?.into_iter().find(|&(l, _, n, _)| l <= lblk && lblk - l < n).ok_or(Error::Corrupt)?;
        let (_, p, n, _) = ext;
        if p + n as u64 > self.sb.blocks_count() {
            return Err(Error::Corrupt);
        }
        let chunk = (MAX_IO_BYTES / self.bs).max(1) as u64;
        let zeros = alloc::vec![0u8; chunk as usize * self.bs];
        let mut b = p;
        while b < p + n as u64 {
            let k = chunk.min(p + n as u64 - b);
            let z = &zeros[..k as usize * self.bs];
            self.cache.dev_write(&self.dev, b, z)?;
            self.cache.absorb(b, z);
            b += k;
        }
        self.extent_mark_written(ind, lblk)
    }

    /// Drop what a file has in blocks past `size`.
    fn cut(&mut self, ind: &mut Inode, size: u64) -> Result<(), Error> {
        let bs = self.bs as u64;
        // Zero the tail of the last block.
        if !size.is_multiple_of(bs)
            && let Map::Mapped { pblk, unwritten: false, .. } = self.map_block(ind, (size / bs) as u32)?
        {
            let b = self.cache.get_mut(&self.dev, pblk, Kind::Data)?;
            b[(size % bs) as usize..].fill(0);
        }
        let from = size.div_ceil(bs) as u32;
        if ind.has_extents() { self.extent_truncate(ind, from) } else { self.indirect_truncate(ind, from) }
    }

    /// Set the size of a file (growing makes a sparse tail).
    pub fn truncate(&mut self, n: Node, size: u64) -> Result<(), Error> {
        self.check_writable()?;
        let mut ind = self.plain_inode(n)?;
        match ind.kind() {
            FileKind::Dir => return Err(Error::IsDir),
            FileKind::File => {}
            _ => return Err(Error::Unsupported),
        }
        let bs = self.bs as u64;
        if size.div_ceil(bs) > u32::MAX as u64 {
            return Err(Error::NoSpace);
        }
        let cur = ind.size();
        if ind.is_inline() {
            if size != cur && !self.resize_inline(&mut ind, size)? {
                self.inline_to_blocks(&mut ind)?;
            }
        } else if size < cur {
            self.cut(&mut ind, size)?;
        }
        if size != cur {
            ind.set_size(size);
            let now = self.now();
            ind.set_mtime(now);
            ind.set_ctime(now);
            self.write_inode(&mut ind)?;
        }
        self.maybe_commit()
    }

    // ---- namespace -------------------------------------------------------------------

    /// Create a file or directory `name` in `dir`, owned like `dir`, with
    /// permissions 0644 (files) or 0755 (directories).
    pub fn create(&mut self, dir: Node, name: &str, is_dir: bool) -> Result<Node, Error> {
        self.create_as(dir, name, is_dir, None)
    }

    /// Change permission bits (`perm`, at most `0o7777`; the file type is
    /// kept) and/or owner and group of a node.
    pub fn set_attr(&mut self, n: Node, perm: Option<u16>, owner: Option<(u32, u32)>) -> Result<(), Error> {
        self.check_writable()?;
        let mut ind = self.inode_of(n)?;
        if let Some(p) = perm {
            if p & !0o7777 != 0 {
                return Err(Error::InvalidName);
            }
            ind.set_mode((ind.mode() & crate::inode::S_IFMT) | p);
        }
        if let Some((u, g)) = owner {
            ind.set_uid(u);
            ind.set_gid(g);
        }
        ind.set_ctime(self.now());
        self.write_inode(&mut ind)?;
        self.maybe_commit()
    }

    /// Set the time of the last access and of the last change (unix seconds, `None` leaves it).
    pub fn set_times(&mut self, n: Node, atime: Option<i64>, mtime: Option<i64>) -> Result<(), Error> {
        self.check_writable()?;
        let mut ind = self.inode_of(n)?;
        // What 32 bits and the two extra ones hold.
        let fit = |t: i64| t.clamp(i32::MIN as i64, i32::MAX as i64 + (3 << 32));
        if let Some(t) = atime {
            ind.set_atime(fit(t));
        }
        if let Some(t) = mtime {
            ind.set_mtime(fit(t));
        }
        ind.set_ctime(self.now());
        self.write_inode(&mut ind)?;
        self.maybe_commit()
    }

    /// Give the file `n` (no directory) the name `name` in `dir` as well.
    pub fn link(&mut self, dir: Node, name: &str, n: Node) -> Result<(), Error> {
        self.check_writable()?;
        let nb = Self::check_name(name)?;
        let mut d = self.inode_of(dir)?;
        if !d.is_dir() {
            return Err(Error::NotDir);
        }
        let mut ind = self.inode_of(n)?;
        if ind.is_dir() {
            return Err(Error::IsDir);
        }
        if self.dir_lookup(&d, nb)?.is_some() {
            return Err(Error::Exists);
        }
        let links = ind.links();
        if links >= LINK_MAX {
            return Err(Error::NoSpace);
        }
        let now = self.now();
        // The count first: too high a one is harmless, with too low a one the file would go while
        // it still has a name.
        ind.set_links(links + 1);
        ind.set_ctime(now);
        self.write_inode(&mut ind)?;
        if let Err(e) = self.dir_add(&mut d, nb, ind.ino, ftype_of_mode(ind.mode())) {
            ind.set_links(links);
            let _ = self.write_inode(&mut ind);
            return Err(e);
        }
        d.set_mtime(now);
        d.set_ctime(now);
        self.write_inode(&mut d)?;
        self.maybe_commit()
    }

    /// Create a file or directory `name` in `dir` with the given owner and
    /// permissions (`None`: owned like `dir`, 0644 / 0755).
    pub fn create_as(&mut self, dir: Node, name: &str, is_dir: bool, owner: Option<crate::Owner>) -> Result<Node, Error> {
        if owner.is_some_and(|o| o.perm & !0o7777 != 0) {
            return Err(Error::InvalidName);
        }
        self.check_writable()?;
        let nb = Self::check_name(name)?;
        let mut d = self.plain_inode(dir)?;
        if !d.is_dir() {
            return Err(Error::NotDir);
        }
        if self.dir_lookup(&d, nb)?.is_some() {
            return Err(Error::Exists);
        }
        if is_dir && d.links() >= LINK_MAX && !self.sb.has_ro_compat(RO_COMPAT_DIR_NLINK) {
            return Err(Error::NoSpace);
        }
        let pref = (d.ino - 1) / self.sb.inodes_per_group();
        let ino = self.alloc_inode(pref, is_dir)?;
        let now = self.now();
        let o = owner.unwrap_or(crate::Owner { uid: d.uid(), gid: d.gid(), perm: if is_dir { 0o755 } else { 0o644 } });
        let mode = if is_dir { S_IFDIR } else { S_IFREG } | o.perm;
        let mut ind = self.new_inode_record(ino, mode, now);
        ind.set_uid(o.uid);
        ind.set_gid(o.gid);
        if self.sb.has_incompat(INCOMPAT_EXTENTS) {
            ind.set_flags(FL_EXTENTS);
            init_root(&mut ind);
        }
        self.inherit_project(&d, &mut ind);
        ind.set_links(if is_dir { 2 } else { 1 });
        let r = (|| -> Result<(), Error> {
            if is_dir {
                self.dir_init(&mut ind, d.ino)?;
            }
            self.write_inode(&mut ind)?;
            self.dir_add(&mut d, nb, ino, if is_dir { FT_DIR } else { FT_REG })
        })();
        if let Err(e) = r {
            // Roll back the allocation.
            if ind.has_extents() {
                let _ = self.extent_truncate(&mut ind, 0);
            }
            ind.set_links(0);
            ind.set_dtime(now as u32);
            let _ = self.write_inode(&mut ind);
            let _ = self.free_inode(ino, is_dir);
            return Err(e);
        }
        if is_dir {
            let l = d.links();
            if l >= LINK_MAX || l == 1 {
                d.set_links(1);
            } else {
                d.set_links(l + 1);
            }
        }
        d.set_mtime(now);
        d.set_ctime(now);
        self.write_inode(&mut d)?;
        self.maybe_commit()?;
        Ok(ind.node())
    }

    /// New files in a folder with the flag belong to the folder's project.
    fn inherit_project(&self, dir: &Inode, ind: &mut Inode) {
        if self.sb.has_ro_compat(RO_COMPAT_PROJECT) && dir.flags() & FL_PROJINHERIT != 0 {
            ind.set_project(dir.project());
            if ind.is_dir() {
                ind.set_flags(ind.flags() | FL_PROJINHERIT);
            }
        }
    }

    /// Create a symbolic link `name` in `dir` whose target is `target`, stored
    /// as given (never resolved here). A target shorter than 60 bytes lives in
    /// the inode itself (a "fast" link, as `ln -s` makes them); a longer one in
    /// one data block. Targets must be non-empty, without NUL bytes and shorter
    /// than a block.
    pub fn symlink(&mut self, dir: Node, name: &str, target: &str) -> Result<Node, Error> {
        self.symlink_as(dir, name, target, None)
    }

    /// [`symlink`](Self::symlink) owned by `owner` (uid, gid; `None`: like `dir`).
    pub fn symlink_as(&mut self, dir: Node, name: &str, target: &str, owner: Option<(u32, u32)>) -> Result<Node, Error> {
        self.check_writable()?;
        let nb = Self::check_name(name)?;
        let t = target.as_bytes();
        if t.is_empty() || t.contains(&0) {
            return Err(Error::InvalidName);
        }
        if t.len() >= self.bs {
            return Err(Error::NoSpace);
        }
        let mut d = self.plain_inode(dir)?;
        if !d.is_dir() {
            return Err(Error::NotDir);
        }
        if self.dir_lookup(&d, nb)?.is_some() {
            return Err(Error::Exists);
        }
        let pref = (d.ino - 1) / self.sb.inodes_per_group();
        let ino = self.alloc_inode(pref, false)?;
        let now = self.now();
        let mut ind = self.new_inode_record(ino, S_IFLNK | 0o777, now);
        let (u, g) = owner.unwrap_or((d.uid(), d.gid()));
        ind.set_uid(u);
        ind.set_gid(g);
        self.inherit_project(&d, &mut ind);
        ind.set_links(1);
        let fast = t.len() < 60;
        if fast {
            ind.i_block_mut()[..t.len()].copy_from_slice(t);
        } else if self.sb.has_incompat(INCOMPAT_EXTENTS) {
            ind.set_flags(ind.flags() | FL_EXTENTS);
            init_root(&mut ind);
        }
        let r = (|| -> Result<(), Error> {
            if !fast {
                if !ind.has_extents() {
                    return Err(Error::Unsupported);
                }
                self.write_inner(&mut ind, 0, t)?;
            }
            ind.set_size(t.len() as u64);
            self.write_inode(&mut ind)?;
            self.dir_add(&mut d, nb, ino, ftype_of_mode(S_IFLNK))
        })();
        if let Err(e) = r {
            if ind.has_extents() {
                let _ = self.extent_truncate(&mut ind, 0);
            }
            ind.set_links(0);
            ind.set_dtime(now as u32);
            let _ = self.write_inode(&mut ind);
            let _ = self.free_inode(ino, false);
            return Err(e);
        }
        d.set_mtime(now);
        d.set_ctime(now);
        self.write_inode(&mut d)?;
        self.maybe_commit()?;
        Ok(ind.node())
    }

    /// The target of symbolic link `n` (`InvalidName` if `n` is not a link).
    pub fn read_link(&mut self, n: Node) -> Result<String, Error> {
        let ind = self.inode_of(n)?;
        if ind.kind() != FileKind::Symlink {
            return Err(Error::InvalidName);
        }
        let size = ind.size();
        if size == 0 || size >= self.bs as u64 {
            return Err(Error::Corrupt);
        }
        let mut buf = alloc::vec![0u8; size as usize];
        let mut off = 0;
        while off < buf.len() {
            let k = self.read(n, off as u64, &mut buf[off..])?;
            if k == 0 {
                return Err(Error::Corrupt);
            }
            off += k;
        }
        String::from_utf8(buf).map_err(|_| Error::Corrupt)
    }

    /// Drop one link of inode `ino`; frees it when none remain.
    fn drop_link(&mut self, ino: u32) -> Result<(), Error> {
        let mut ind = self.read_inode(ino)?;
        let now = self.now();
        let l = ind.links();
        if ind.is_dir() || l <= 1 {
            self.release_inode(&mut ind)?;
        } else {
            ind.set_links(l - 1);
            ind.set_ctime(now);
            self.write_inode(&mut ind)?;
        }
        Ok(())
    }

    /// Free an inode's blocks, its extended attribute block, and the inode.
    pub(crate) fn release_inode(&mut self, ind: &mut Inode) -> Result<(), Error> {
        let now = self.now();
        let is_dir = ind.is_dir();
        let fast_symlink = ind.kind() == FileKind::Symlink && !ind.has_extents() && ind.size() < 60;
        if ind.is_inline() || fast_symlink {
            // Nothing allocated in i_block.
        } else if ind.has_extents() {
            self.extent_truncate(ind, 0)?;
        } else if matches!(ind.kind(), FileKind::File | FileKind::Dir | FileKind::Symlink) {
            self.indirect_truncate(ind, 0)?;
        }
        self.release_xattr_block(ind)?;
        ind.set_links(0);
        ind.set_size(0);
        ind.set_dtime(now as u32);
        ind.set_ctime(now);
        self.write_inode(ind)?;
        self.free_inode(ind.ino, is_dir)
    }

    /// Drop the inode's reference to its extended attribute block.
    fn release_xattr_block(&mut self, ind: &mut Inode) -> Result<(), Error> {
        let blk = ind.file_acl();
        if blk == 0 {
            return Ok(());
        }
        if blk >= self.sb.blocks_count() {
            return Err(Error::Corrupt);
        }
        let mut b = self.cache.get(&self.dev, blk)?.to_vec();
        if le32(&b, 0) != 0xEA02_0000 {
            return Err(Error::Corrupt);
        }
        let refs = le32(&b, 4);
        if refs <= 1 {
            self.free_blocks(blk, 1)?;
        } else {
            set_le32(&mut b, 4, refs - 1);
            if self.sb.metadata_csum() {
                set_le32(&mut b, 0x10, 0);
                let c = crc32c_le(self.csum_seed, &blk.to_le_bytes());
                let c = crc32c_le(c, &b);
                set_le32(&mut b, 0x10, c);
            }
            self.cache.get_new(&self.dev, blk, Kind::Meta)?.copy_from_slice(&b);
        }
        ind.set_file_acl(0);
        self.add_inode_blocks(ind, -(self.ratio as i64));
        Ok(())
    }

    /// Remove the file or empty directory `name` from `dir`.
    pub fn remove(&mut self, dir: Node, name: &str) -> Result<(), Error> {
        self.check_writable()?;
        let nb = Self::check_name(name)?;
        let mut d = self.plain_inode(dir)?;
        if !d.is_dir() {
            return Err(Error::NotDir);
        }
        let (ino, _) = self.dir_lookup(&d, nb)?.ok_or(Error::NotFound)?;
        let child = self.read_inode(ino)?;
        if child.is_dir() && !self.dir_is_empty(&child)? {
            return Err(Error::NotEmpty);
        }
        self.dir_remove(&mut d, nb)?;
        let now = self.now();
        if child.is_dir() {
            let l = d.links();
            if l > 2 {
                d.set_links(l - 1);
            }
        }
        d.set_mtime(now);
        d.set_ctime(now);
        self.write_inode(&mut d)?;
        self.drop_link(ino)?;
        self.maybe_commit()
    }

    /// Removes everything in `dir`, whatever is in the folders below, except the entry `keep` of
    /// `dir` itself. The volume's `lost+found` is emptied and stays. What cannot be removed stays and
    /// does not stop the rest. Says how many entries went and how many stayed.
    pub fn clear(&mut self, dir: Node, keep: Option<&str>) -> Result<(usize, usize), Error> {
        self.check_writable()?;
        let (mut gone, mut stayed) = (0, 0);
        // The folders on the way to where it is, with what is left to do in each.
        let mut way = alloc::vec![(dir, String::new(), self.readdir(dir)?)];
        while let Some((at, name, left)) = way.last_mut() {
            let at = *at;
            let Some(e) = left.pop() else {
                let name = core::mem::take(name);
                way.pop();
                if let Some((above, ..)) = way.last()
                    && !(above.is_root() && name == "lost+found")
                {
                    if self.remove(*above, &name).is_ok() { gone += 1 } else { stayed += 1 }
                }
                continue;
            };
            if way.len() == 1 && keep == Some(e.name.as_str()) {
                continue;
            }
            // In a damaged volume a folder can be inside of itself.
            if e.meta.kind == FileKind::Dir && !way.iter().any(|w| w.0 == e.node) {
                let inside = self.readdir(e.node).unwrap_or_default();
                way.push((e.node, e.name, inside));
            } else if self.remove(at, &e.name).is_ok() {
                gone += 1;
            } else {
                stayed += 1;
            }
        }
        Ok((gone, stayed))
    }

    /// Whether `ino` is `anc` or lies below it.
    fn is_inside(&mut self, mut ino: u32, anc: u32) -> Result<bool, Error> {
        for _ in 0..65536 {
            if ino == anc {
                return Ok(true);
            }
            if ino == ROOT_INO {
                return Ok(false);
            }
            let ind = self.read_inode(ino)?;
            ino = self.dir_parent(&ind)?;
        }
        Err(Error::Corrupt)
    }

    /// Rename `old` in `dir` to `new` in `new_dir`, replacing an existing
    /// file (or empty directory) of that name, like POSIX `rename`.
    pub fn rename(&mut self, dir: Node, old: &str, new_dir: Node, new: &str) -> Result<(), Error> {
        self.check_writable()?;
        let ob = Self::check_name(old)?;
        let nbn = Self::check_name(new)?;
        let od = self.plain_inode(dir)?;
        let nd = self.plain_inode(new_dir)?;
        if !od.is_dir() || !nd.is_dir() {
            return Err(Error::NotDir);
        }
        let (sino, sft) = self.dir_lookup(&od, ob)?.ok_or(Error::NotFound)?;
        if od.ino == nd.ino && ob == nbn {
            return Ok(());
        }
        let mut src = self.read_inode(sino)?;
        let src_dir = src.is_dir();
        if nd.flags() & FL_PROJINHERIT != 0 && src.project() != nd.project() {
            // The folder only takes files of its project.
            return Err(Error::Unsupported);
        }
        if src_dir && od.ino != nd.ino && self.is_inside(nd.ino, sino)? {
            return Err(Error::InvalidName);
        }
        let ft = if sft != 0 { sft } else { ftype_of_mode(src.mode()) };
        let now = self.now();
        let mut nd = nd;
        let existing = self.dir_lookup(&nd, nbn)?;
        let mut replaced_dir = false;
        match existing {
            Some((tino, _)) if tino == sino => return Ok(()),
            Some((tino, _)) => {
                let t = self.read_inode(tino)?;
                if t.is_dir() {
                    if !src_dir {
                        return Err(Error::IsDir);
                    }
                    if !self.dir_is_empty(&t)? {
                        return Err(Error::NotEmpty);
                    }
                    replaced_dir = true;
                } else if src_dir {
                    return Err(Error::NotDir);
                }
                self.dir_set_entry(&mut nd, nbn, sino, ft)?;
                self.write_inode(&mut nd)?;
                self.drop_link(tino)?;
            }
            None => {
                self.dir_add(&mut nd, nbn, sino, ft)?;
                self.write_inode(&mut nd)?;
            }
        }
        let mut od = self.read_inode(od.ino)?;
        self.dir_remove(&mut od, ob)?;
        if src_dir && od.ino != nd.ino {
            // Re-point '..' and move the link from the old parent to the new.
            src = self.read_inode(sino)?;
            let ft_dir = FT_DIR;
            let nd_ino = nd.ino;
            self.dir_set_entry(&mut src, b"..", nd_ino, ft_dir)?;
            self.write_inode(&mut src)?;
            let l = od.links();
            if l > 2 {
                od.set_links(l - 1);
            }
        }
        od.set_mtime(now);
        od.set_ctime(now);
        self.write_inode(&mut od)?;
        let mut nd = self.read_inode(nd.ino)?;
        if src_dir && od.ino != nd.ino && !replaced_dir {
            let l = nd.links();
            nd.set_links(if l >= LINK_MAX || l == 1 { 1 } else { l + 1 });
        } else if replaced_dir && od.ino == nd.ino {
            // Same directory: the replaced directory's link goes away.
            let l = nd.links();
            if l > 2 {
                nd.set_links(l - 1);
            }
        }
        nd.set_mtime(now);
        nd.set_ctime(now);
        self.write_inode(&mut nd)?;
        let mut src = self.read_inode(sino)?;
        src.set_ctime(now);
        self.write_inode(&mut src)?;
        self.maybe_commit()
    }

    // ---- orphans ---------------------------------------------------------------------

    /// Finish what an interrupted session left on the orphan inode list and
    /// in the orphan file: inodes without links are freed, the others
    /// truncated to their size. Each one leaves the list as it is done, so a
    /// commit in between is fine.
    fn process_orphans(&mut self) -> Result<(), Error> {
        let mut guard = 0;
        while self.sb.last_orphan() != 0 && guard < 100_000 {
            guard += 1;
            let ino = self.sb.last_orphan();
            let Ok(ind) = self.read_inode(ino) else { break };
            let next = ind.dtime();
            self.finish_orphan(ind)?;
            self.sb.set_last_orphan(if next <= self.sb.inodes_count() { next } else { 0 });
            self.sb_dirty = true;
            self.maybe_commit()?;
        }
        self.sb.set_last_orphan(0);
        if self.sb.has_ro_compat(RO_COMPAT_ORPHAN_PRESENT) {
            for (of, blk) in self.orphan_file_blocks()? {
                let Some(list) = self.orphan_block(&of, blk)? else {
                    self.ro_reason = Some("orphan file checksum mismatch");
                    return Ok(());
                };
                for ino in list {
                    if let Ok(ind) = self.read_inode(ino) {
                        self.finish_orphan(ind)?;
                        self.maybe_commit()?;
                    }
                }
                self.clear_orphan_block(&of, blk)?;
            }
            let f = self.sb.feature_ro_compat() & !RO_COMPAT_ORPHAN_PRESENT;
            self.sb.set_feature_ro_compat(f);
        }
        self.sb_dirty = true;
        self.commit()
    }

    fn finish_orphan(&mut self, mut ind: Inode) -> Result<(), Error> {
        if ind.mode() == 0 || ind.ino < self.sb.first_ino() || !self.inode_in_use(ind.ino)? {
            return Ok(());
        }
        if ind.links() == 0 {
            self.quota_orphan(&ind)?;
            return self.release_inode(&mut ind);
        }
        if ind.kind() == FileKind::File && !ind.is_inline() {
            let from = ind.size().div_ceil(self.bs as u64).min(u32::MAX as u64) as u32;
            if ind.has_extents() { self.extent_truncate(&mut ind, from)? } else { self.indirect_truncate(&mut ind, from)? }
        }
        ind.set_dtime(0);
        self.write_inode(&mut ind)
    }

    /// The orphan file's inode with each of its blocks.
    pub(crate) fn orphan_file_blocks(&mut self) -> Result<Vec<(Inode, u64)>, Error> {
        let ino = self.sb.orphan_file_inum();
        if !self.sb.has_compat(COMPAT_ORPHAN_FILE) || ino == 0 {
            return Ok(Vec::new());
        }
        let of = self.read_inode(ino)?;
        let n = of.size() / self.bs as u64;
        // Other systems make at most 512 blocks.
        if n > 1 << 16 {
            return Err(Error::Corrupt);
        }
        let mut v = Vec::new();
        for l in 0..n as u32 {
            if let Map::Mapped { pblk, unwritten: false, .. } = self.map_block(&of, l)? {
                v.push((of.clone(), pblk));
            }
        }
        Ok(v)
    }

    /// The inode numbers in a block of the orphan file; `None` if the block
    /// is damaged.
    pub(crate) fn orphan_block(&mut self, of: &Inode, blk: u64) -> Result<Option<Vec<u32>>, Error> {
        let tail = self.bs - ORPHAN_TAIL;
        if blk >= self.sb.blocks_count() {
            return Err(Error::Corrupt);
        }
        let b = self.cache.get(&self.dev, blk)?.to_vec();
        if le32(&b, tail) != ORPHAN_BLOCK_MAGIC || (self.sb.metadata_csum() && le32(&b, tail + 4) != self.orphan_csum(of, blk, &b[..tail])) {
            return Ok(None);
        }
        Ok(Some((0..tail / 4).map(|i| le32(&b, i * 4)).filter(|&i| i != 0).collect()))
    }

    fn orphan_csum(&self, of: &Inode, blk: u64, entries: &[u8]) -> u32 {
        crc32c_le(crc32c_le(of.csum_seed(self.csum_seed), &blk.to_le_bytes()), entries)
    }

    /// Write a block of the orphan file without entries.
    pub(crate) fn clear_orphan_block(&mut self, of: &Inode, blk: u64) -> Result<(), Error> {
        let tail = self.bs - ORPHAN_TAIL;
        let sum = if self.sb.metadata_csum() { self.orphan_csum(of, blk, &alloc::vec![0; tail]) } else { 0 };
        let b = self.cache.get_new(&self.dev, blk, Kind::Meta)?;
        b.fill(0);
        set_le32(b, tail, ORPHAN_BLOCK_MAGIC);
        set_le32(b, tail + 4, sum);
        Ok(())
    }

    // ---- commit ----------------------------------------------------------------------

    /// Commit if many metadata blocks are waiting (bounds memory use and
    /// keeps transactions within the journal).
    fn maybe_commit(&mut self) -> Result<(), Error> {
        let limit = match &self.journal {
            Some(j) => j.max_transaction_blocks() / 2,
            None => 1024,
        };
        if self.cache.dirty_meta_count() >= limit.max(16) {
            self.commit()?;
        }
        Ok(())
    }

    /// Write the superblock into its cached block.
    fn stage_superblock(&mut self) -> Result<(), Error> {
        let now = self.now();
        if now > 0 {
            self.sb.set_wtime(now as u32);
        }
        self.sb.update_checksum();
        let blk = (1024 / self.bs) as u64;
        let off = 1024 % self.bs;
        let raw = self.sb.raw.clone();
        let b = self.cache.get_mut(&self.dev, blk, Kind::Meta)?;
        b[off..off + 1024].copy_from_slice(&raw);
        Ok(())
    }

    /// Write the superblock directly to disk (outside a transaction).
    pub(crate) fn write_superblock_direct(&mut self) -> Result<(), Error> {
        self.sb.update_checksum();
        self.dev.write(2, &self.sb.raw).map_err(|_| Error::Io)?;
        let blk = (1024 / self.bs) as u64;
        let off = 1024 % self.bs;
        // Keep a cached copy coherent.
        if self.cache.peek(blk).is_some() {
            let raw = self.sb.raw.clone();
            let b = self.cache.get(&self.dev, blk)?.to_vec();
            let mut nb = b;
            nb[off..off + 1024].copy_from_slice(&raw);
            self.cache.absorb(blk, &nb);
        }
        Ok(())
    }

    /// Write everything to disk: file data first, then metadata as one
    /// journal transaction (or directly without a journal), checkpointed
    /// in place.
    pub(crate) fn commit(&mut self) -> Result<(), Error> {
        if self.ro_reason.is_some() {
            return Ok(());
        }
        let data = self.cache.dirty_blocks(Kind::Data);
        if data.is_empty() && self.cache.dirty_meta_count() == 0 && !self.sb_dirty && self.dirty_groups.is_empty() {
            self.pending_free.clear();
            return Ok(());
        }
        self.cache.write_back(&self.dev, &data)?;
        if !self.dirty_groups.is_empty() || self.sb_dirty {
            self.write_group_descs()?;
            self.sb_dirty = true;
        }
        if self.sb_dirty || self.cache.dirty_meta_count() > 0 {
            if self.journal.is_some() {
                // The copy in the transaction says a transaction is live.
                let f = self.sb.feature_incompat() | INCOMPAT_RECOVER;
                self.sb.set_feature_incompat(f);
            }
            self.stage_superblock()?;
            self.sb_dirty = false;
        }
        let metas = self.cache.dirty_blocks(Kind::Meta);
        if !metas.is_empty() {
            if self.journal.is_some() {
                self.journal_commit(&metas)?;
            } else {
                self.dev.flush().map_err(|_| Error::Io)?;
                self.cache.write_back(&self.dev, &metas)?;
            }
        }
        self.dev.flush().map_err(|_| Error::Io)?;
        self.pending_free.clear();
        self.cache.trim();
        Ok(())
    }

    /// Write all changes to disk.
    pub fn flush(&mut self) -> Result<(), Error> {
        self.commit()
    }

    /// Testing aid: make the next commit stop after writing the journal
    /// commit block, as if the machine crashed before the checkpoint.
    #[doc(hidden)]
    pub fn set_crash_after_commit(&mut self, on: bool) {
        self.crash_after_commit = on;
    }

    /// Return the device without writing anything (simulates a crash).
    #[doc(hidden)]
    pub fn abandon(self) -> D {
        self.dev
    }

    /// Flush and return the device.
    pub fn into_inner(mut self) -> D {
        let _ = self.commit();
        self.dev
    }
}
