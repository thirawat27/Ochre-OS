//! In-memory filesystem used for `/tmp`.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use super::{FileSystem, FsResult, Inode, Owner, dirent};
use crate::sync::SpinLock;
use abi::{DirEntry, FileInfo, Stat, err};

enum Content {
    File(Vec<u8>),
    Dir(BTreeMap<String, Arc<RamInode>>),
    /// Symbolic link and its target.
    Link(String),
}

/// Unix time in seconds.
#[derive(Clone, Copy)]
struct Times {
    read: i64,
    written: i64,
    /// Anything about it.
    changed: i64,
}

pub struct RamInode {
    /// No two have the same, also in other file systems of this kind.
    number: u64,
    /// For a second name (`link`).
    me: Weak<RamInode>,
    dir: bool,
    /// Names of a file.
    links: AtomicU32,
    content: SpinLock<Content>,
    times: SpinLock<Times>,
    /// Owner, group, permission bits.
    attr: SpinLock<(u32, u32, u16)>,
}

impl RamInode {
    fn new(content: Content, o: Owner) -> Arc<RamInode> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let now = now();
        Arc::new_cyclic(|me| RamInode {
            me: me.clone(),
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            dir: matches!(content, Content::Dir(_)),
            links: AtomicU32::new(1),
            content: SpinLock::new(content),
            times: SpinLock::new(Times { read: now, written: now, changed: now }),
            attr: SpinLock::new((o.uid, o.gid, o.perm)),
        })
    }
    /// A new child's owner: as given, or like this directory.
    fn child_owner(&self, dir: bool, owner: Option<Owner>) -> Owner {
        owner.unwrap_or_else(|| {
            let (uid, gid, _) = *self.attr.lock();
            Owner { uid, gid, perm: if dir { 0o755 } else { 0o644 } }
        })
    }
    fn touch(&self) {
        let now = now();
        let mut t = self.times.lock();
        (t.written, t.changed) = (now, now);
    }
    fn changed(&self) {
        self.times.lock().changed = now();
    }
    /// One of its names is gone.
    fn unlinked(&self) {
        self.links.fetch_sub(1, Ordering::Relaxed);
        self.changed();
    }
}

fn now() -> i64 {
    crate::time::unix_time() as i64
}

/// Grow file data to `len` bytes (zero-filled). Files live in kernel memory,
/// so a size that does not fit, or would take more than half of the free
/// memory, is `ENOSPC`; the allocation itself is fallible. (An unchecked
/// resize here let any program panic the kernel with one write at a huge
/// offset.)
fn grow(d: &mut Vec<u8>, len: u64) -> FsResult<()> {
    let Ok(len) = usize::try_from(len) else { return Err(-err::ENOSPC) };
    if len <= d.len() {
        return Ok(());
    }
    let more = len - d.len();
    let free = crate::mm::frame::free_for_programs();
    if more > free / 2 {
        return Err(-err::ENOSPC);
    }
    // Room for half as much again: a file that is written piece by piece is not copied each time.
    let room = more.max(d.len() / 2);
    if len > d.capacity() && (room > free / 2 || d.try_reserve_exact(room).is_err()) {
        d.try_reserve_exact(more).map_err(|_| -err::ENOSPC)?;
    }
    d.resize(len, 0);
    Ok(())
}

impl Inode for RamInode {
    fn stat(&self) -> Stat {
        let m = self.times.lock().written as u64;
        let (uid, gid, mode) = *self.attr.lock();
        let base = Stat { mtime: m, uid, gid, mode, ..Default::default() };
        match &*self.content.lock() {
            Content::File(d) => Stat { size: d.len() as u64, ..base },
            Content::Dir(_) => Stat { is_dir: 1, ..base },
            Content::Link(t) => Stat { size: t.len() as u64, is_link: 1, ..base },
        }
    }
    fn id(&self) -> Option<(u64, u64)> {
        Some((super::DEV_RAMFS, self.number))
    }
    fn info(&self) -> FileInfo {
        let t = *self.times.lock();
        let links = match &*self.content.lock() {
            // Its own `.`, its name, and the `..` of those in it.
            Content::Dir(c) => 2 + c.values().filter(|n| n.dir).count() as u32,
            _ => self.links.load(Ordering::Relaxed),
        };
        FileInfo { atime: t.read, mtime: t.written, ctime: t.changed, links, ..super::info_of(&self.stat(), (super::DEV_RAMFS, self.number)) }
    }
    fn set_times(&self, atime: Option<i64>, mtime: Option<i64>) -> FsResult<()> {
        let now = now();
        let mut t = self.times.lock();
        *t = Times { read: atime.unwrap_or(t.read), written: mtime.unwrap_or(t.written), changed: now };
        Ok(())
    }
    fn link(&self, name: &str, file: &Arc<dyn Inode>) -> FsResult<()> {
        let file = file.as_any().downcast_ref::<RamInode>().ok_or(-err::EXDEV)?;
        // The directory needs the counted reference that is behind `file`.
        let file = file.me.upgrade().ok_or(-err::ENOENT)?;
        match &mut *self.content.lock() {
            Content::Dir(c) => {
                if c.contains_key(name) {
                    return Err(-err::EEXIST);
                }
                file.links.fetch_add(1, Ordering::Relaxed);
                file.changed();
                c.insert(String::from(name), file);
            }
            _ => return Err(-err::ENOTDIR),
        }
        self.touch();
        Ok(())
    }
    fn set_attr(&self, perm: Option<u16>, owner: Option<(u32, u32)>) -> FsResult<()> {
        let mut a = self.attr.lock();
        if let Some(p) = perm {
            a.2 = p;
        }
        if let Some((u, g)) = owner {
            a.0 = u;
            a.1 = g;
        }
        drop(a);
        self.changed();
        Ok(())
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> FsResult<usize> {
        self.times.lock().read = now();
        match &*self.content.lock() {
            Content::File(d) => {
                let off = off as usize;
                if off >= d.len() {
                    return Ok(0);
                }
                let n = buf.len().min(d.len() - off);
                buf[..n].copy_from_slice(&d[off..off + n]);
                Ok(n)
            }
            Content::Dir(_) => Err(-err::EISDIR),
            // The VFS follows links before reading or writing.
            Content::Link(_) => Err(-err::EINVAL),
        }
    }
    fn write_at(&self, off: u64, buf: &[u8]) -> FsResult<usize> {
        let r = match &mut *self.content.lock() {
            Content::File(d) => {
                let end = off.checked_add(buf.len() as u64).ok_or(-err::ENOSPC)?;
                grow(d, end)?;
                let off = off as usize;
                d[off..off + buf.len()].copy_from_slice(buf);
                Ok(buf.len())
            }
            Content::Dir(_) => Err(-err::EISDIR),
            // The VFS follows links before reading or writing.
            Content::Link(_) => Err(-err::EINVAL),
        };
        self.touch();
        r
    }
    fn truncate(&self, size: u64) -> FsResult<()> {
        self.touch();
        match &mut *self.content.lock() {
            Content::File(d) => {
                if size < d.len() as u64 {
                    d.truncate(size as usize);
                    d.shrink_to_fit();
                } else {
                    grow(d, size)?;
                }
                Ok(())
            }
            Content::Dir(_) => Err(-err::EISDIR),
            // The VFS follows links before reading or writing.
            Content::Link(_) => Err(-err::EINVAL),
        }
    }
    fn lookup(&self, name: &str) -> FsResult<Arc<dyn Inode>> {
        match &*self.content.lock() {
            Content::Dir(c) => c.get(name).map(|x| x.clone() as Arc<dyn Inode>).ok_or(-err::ENOENT),
            _ => Err(-err::ENOTDIR),
        }
    }
    fn readdir(&self) -> FsResult<Vec<DirEntry>> {
        let entries: Vec<(String, Arc<RamInode>)> = match &*self.content.lock() {
            Content::Dir(c) => c.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            _ => return Err(-err::ENOTDIR),
        };
        Ok(entries
            .iter()
            .map(|(n, i)| {
                let s = i.stat();
                dirent(n, s.size, s.is_dir != 0, s.mtime)
            })
            .collect())
    }
    fn create(&self, name: &str, dir: bool, owner: Option<Owner>) -> FsResult<Arc<dyn Inode>> {
        let o = self.child_owner(dir, owner);
        let r = match &mut *self.content.lock() {
            Content::Dir(c) => {
                if c.contains_key(name) {
                    return Err(-err::EEXIST);
                }
                let n = RamInode::new(if dir { Content::Dir(BTreeMap::new()) } else { Content::File(Vec::new()) }, o);
                c.insert(String::from(name), n.clone());
                Ok(n as Arc<dyn Inode>)
            }
            _ => Err(-err::ENOTDIR),
        };
        self.touch();
        r
    }
    fn unlink(&self, name: &str) -> FsResult<()> {
        match &mut *self.content.lock() {
            Content::Dir(c) => {
                let n = c.get(name).ok_or(-err::ENOENT)?;
                if let Content::Dir(sub) = &*n.content.lock()
                    && !sub.is_empty()
                {
                    return Err(-err::ENOTEMPTY);
                }
                n.unlinked();
                c.remove(name);
            }
            _ => return Err(-err::ENOTDIR),
        }
        self.touch();
        Ok(())
    }
    fn rename(&self, old: &str, new_dir: &Arc<dyn Inode>, new: &str) -> FsResult<()> {
        let target = new_dir.as_any().downcast_ref::<RamInode>().ok_or(-err::EXDEV)?;
        // With one lock at a time: all that change names have `FS_LOCK`.
        let entry = |dir: &RamInode, name: &str| match &*dir.content.lock() {
            Content::Dir(c) => Ok(c.get(name).cloned()),
            _ => Err(-err::ENOTDIR),
        };
        let node = entry(self, old)?.ok_or(-err::ENOENT)?;
        // Two names of one file: both stay (POSIX).
        if entry(target, new)?.is_some_and(|there| Arc::ptr_eq(&there, &node)) {
            return Ok(());
        }
        let change = |dir: &RamInode, name: &str, to: Option<Arc<RamInode>>| {
            let before = match &mut *dir.content.lock() {
                Content::Dir(c) => match to {
                    Some(n) => c.insert(String::from(name), n),
                    None => c.remove(name),
                },
                _ => None,
            };
            dir.touch();
            before
        };
        change(self, old, None);
        if let Some(replaced) = change(target, new, Some(node.clone())) {
            replaced.unlinked();
        }
        node.changed();
        Ok(())
    }
    fn readlink(&self) -> FsResult<String> {
        match &*self.content.lock() {
            Content::Link(t) => Ok(t.clone()),
            _ => Err(-err::EINVAL),
        }
    }
    fn symlink(&self, name: &str, target: &str, owner: Option<(u32, u32)>) -> FsResult<Arc<dyn Inode>> {
        let o = self.child_owner(false, owner.map(|(uid, gid)| Owner { uid, gid, perm: 0o777 }));
        let r = match &mut *self.content.lock() {
            Content::Dir(c) => {
                if c.contains_key(name) {
                    return Err(-err::EEXIST);
                }
                let n = RamInode::new(Content::Link(String::from(target)), Owner { perm: 0o777, ..o });
                c.insert(String::from(name), n.clone());
                Ok(n as Arc<dyn Inode>)
            }
            _ => Err(-err::ENOTDIR),
        };
        self.touch();
        r
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub struct RamFs {
    root: Arc<RamInode>,
}

impl RamFs {
    /// An empty file system whose root is shared by everyone like `/tmp`:
    /// root-owned, writable by all, sticky (only owners remove their entries).
    pub fn new() -> RamFs {
        RamFs { root: RamInode::new(Content::Dir(BTreeMap::new()), Owner { uid: 0, gid: 0, perm: 0o1777 }) }
    }
}

impl FileSystem for RamFs {
    fn root(&self) -> Arc<dyn Inode> {
        self.root.clone()
    }
    fn name(&self) -> &'static str {
        "ramfs"
    }
}
