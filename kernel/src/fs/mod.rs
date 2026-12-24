//! Virtual file system: mount table, path resolution and open files.
//!
//! Mounts: `/sys` (initrd tar, read only), `/tmp` (ramfs), `/home` (ext4 on
//! the first disk), `/usb` (FAT32, exFAT or ext4 on a USB flash drive), `/proc` and `/dev`.

pub mod devfs;
pub mod ext4;
pub mod fat;
pub mod initrd;
pub mod private;
pub mod procfs;
pub mod ramfs;

use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crate::sched::Mutex;
use crate::sync::SpinLock;
use abi::{DirEntry, FileInfo, Stat, err, kind};

pub type FsResult<T> = Result<T, isize>;

use crate::users::{self, Cred, R, W, X};

/// Owner and permission bits of a new file or directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
    pub perm: u16,
}

impl Owner {
    /// What a process creates: owned by it, 0644 for files, 0755 for directories.
    pub fn of(c: Cred, dir: bool) -> Owner {
        Owner { uid: c.uid, gid: c.gid, perm: if dir { 0o755 } else { 0o644 } }
    }
}

/// Numbers of the file systems that there is one of; volumes come after them ([`new_dev`]).
pub const DEV_INITRD: u64 = 1;
pub const DEV_RAMFS: u64 = 2;
pub const DEV_DEVFS: u64 = 3;

/// The number of a volume that is mounted now.
pub fn new_dev() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(16);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub trait Inode: Send + Sync {
    fn stat(&self) -> Stat;
    /// The file system and the file's number there, also while it has no name any more. `None`
    /// for one that is made anew at every look (`/proc`): there are no locks on it.
    fn id(&self) -> Option<(u64, u64)> {
        None
    }
    fn info(&self) -> FileInfo {
        info_of(&self.stat(), self.id().unwrap_or_default())
    }
    /// Set the time of the last access and of the last change (Unix time in seconds, `None`
    /// leaves it).
    fn set_times(&self, _atime: Option<i64>, _mtime: Option<i64>) -> FsResult<()> {
        Err(-err::EROFS)
    }
    /// Give `file`, which is no directory, the name `name` in this directory as well.
    fn link(&self, _name: &str, _file: &Arc<dyn Inode>) -> FsResult<()> {
        Err(-err::EPERM)
    }
    fn read_at(&self, _off: u64, _buf: &mut [u8]) -> FsResult<usize> {
        Err(-err::EISDIR)
    }
    fn write_at(&self, _off: u64, _buf: &[u8]) -> FsResult<usize> {
        Err(-err::EROFS)
    }
    fn truncate(&self, _size: u64) -> FsResult<()> {
        Err(-err::EROFS)
    }
    fn lookup(&self, _name: &str) -> FsResult<Arc<dyn Inode>> {
        Err(-err::ENOTDIR)
    }
    fn readdir(&self) -> FsResult<Vec<DirEntry>> {
        Err(-err::ENOTDIR)
    }
    /// Create `name`; `owner` `None` means "like this directory" (file
    /// systems without owners ignore it).
    fn create(&self, _name: &str, _dir: bool, _owner: Option<Owner>) -> FsResult<Arc<dyn Inode>> {
        Err(-err::EROFS)
    }
    /// Change permission bits and/or owner (`EPERM` where the file system
    /// has no owners, such as FAT).
    fn set_attr(&self, _perm: Option<u16>, _owner: Option<(u32, u32)>) -> FsResult<()> {
        Err(-err::EPERM)
    }
    fn unlink(&self, _name: &str) -> FsResult<()> {
        Err(-err::EROFS)
    }
    /// Rename `old` in this directory to `new` in `new_dir` (same filesystem).
    fn rename(&self, _old: &str, _new_dir: &Arc<dyn Inode>, _new: &str) -> FsResult<()> {
        Err(-err::EROFS)
    }
    fn sync(&self) -> FsResult<()> {
        Ok(())
    }
    /// The whole file, if it is in memory for good and never changes.
    fn bytes(&self) -> Option<&'static [u8]> {
        None
    }
    /// Whether every change of the content is seen in the time of the file at once.
    fn keeps_time(&self) -> bool {
        false
    }
    /// Size and free space in bytes of the file system it is on (`EINVAL` if that is not on a disk).
    fn space(&self) -> FsResult<(u64, u64)> {
        Err(-err::EINVAL)
    }
    /// The target of this symbolic link (`EINVAL` if it is not one).
    fn readlink(&self) -> FsResult<String> {
        Err(-err::EINVAL)
    }
    /// Create symbolic link `name` -> `target` in this directory
    /// (`EPERM` on file systems without links, such as FAT).
    fn symlink(&self, _name: &str, _target: &str, _owner: Option<(u32, u32)>) -> FsResult<Arc<dyn Inode>> {
        Err(-err::EPERM)
    }
    fn as_any(&self) -> &dyn Any;
}

/// What is known of a file whose file system keeps no more than `st`.
pub fn info_of(st: &Stat, (dev, ino): (u64, u64)) -> FileInfo {
    let time = st.mtime as i64;
    FileInfo {
        size: st.size,
        dev,
        ino,
        atime: time,
        mtime: time,
        ctime: time,
        allocated: st.size,
        links: 1,
        uid: st.uid,
        gid: st.gid,
        mode: st.mode,
        kind: match (st.is_dir, st.is_link) {
            (0, 0) => kind::FILE,
            (0, _) => kind::LINK,
            _ => kind::DIR,
        },
        read_only: st.read_only,
    }
}

pub trait FileSystem: Send + Sync {
    fn root(&self) -> Arc<dyn Inode>;
    fn name(&self) -> &'static str;
    fn sync(&self) -> FsResult<()> {
        Ok(())
    }
}

struct Mount {
    path: String,
    fs: Arc<dyn FileSystem>,
    source: String,
}

static MOUNTS: SpinLock<Vec<Mount>> = SpinLock::named("mounts", Vec::new());
/// Serialises metadata-changing operations (simple but safe).
static FS_LOCK: Mutex<()> = Mutex::new(());

pub fn mount(path: &str, fs: Arc<dyn FileSystem>, source: &str) {
    let mut m = MOUNTS.lock();
    m.retain(|x| x.path != path);
    klog!("vfs: mounted {} ({}) on {}", source, fs.name(), path);
    m.push(Mount { path: path.to_string(), fs, source: source.to_string() });
    // longest prefix first
    m.sort_by_key(|x| core::cmp::Reverse(x.path.len()));
}

pub fn unmount(path: &str) -> bool {
    // Sync without holding MOUNTS (see `lookup`).
    let fs = MOUNTS.lock().iter().find(|x| x.path == path).map(|x| x.fs.clone());
    if let Some(f) = &fs {
        let _ = f.sync();
    }
    let mut m = MOUNTS.lock();
    let before = m.len();
    m.retain(|x| x.path != path);
    before != m.len()
}

pub fn mounts() -> Vec<(String, String, &'static str)> {
    MOUNTS.lock().iter().map(|m| (m.path.clone(), m.source.clone(), m.fs.name())).collect()
}

pub fn sync_all() {
    let fss: Vec<Arc<dyn FileSystem>> = MOUNTS.lock().iter().map(|m| m.fs.clone()).collect();
    for f in fss {
        let _ = f.sync();
    }
}

pub fn sync_all_quiet() -> FsResult<()> {
    sync_all();
    Ok(())
}

/// Write everything and mark the disk volumes as cleanly unmounted
/// (before power off / reboot).
pub fn shutdown_all() {
    sync_all();
    fat::mark_all_clean();
}

/// Background thread that writes dirty filesystem data every few seconds
/// (and marks FAT and exFAT volumes clean once they are idle, see [`fat`]).
pub fn flusher_main() {
    loop {
        crate::sched::sleep_ms(3000);
        sync_all();
        fat::idle_tick();
    }
}

/// Normalise a path: absolute, no `.`/`..`/empty components.
pub fn normalize(cwd: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let full = if path.starts_with('/') { String::from(path) } else { alloc::format!("{}/{}", cwd, path) };
    for c in full.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            x => parts.push(x),
        }
    }
    let mut s = String::from("/");
    s.push_str(&parts.join("/"));
    s
}

/// Virtual root directory listing the mount points.
struct RootDir;

impl Inode for RootDir {
    fn stat(&self) -> Stat {
        Stat { is_dir: 1, read_only: 1, mode: 0o755, ..Default::default() }
    }
    fn lookup(&self, name: &str) -> FsResult<Arc<dyn Inode>> {
        let want = alloc::format!("/{}", name);
        let fs = MOUNTS.lock().iter().find(|x| x.path == want).map(|x| x.fs.clone()).ok_or(-err::ENOENT)?;
        Ok(fs.root())
    }
    fn readdir(&self) -> FsResult<Vec<DirEntry>> {
        let m = MOUNTS.lock();
        Ok(m.iter().filter(|x| x.path != "/" && x.path.matches('/').count() == 1).map(|x| dirent(&x.path[1..], 0, true, 0)).collect())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub fn dirent(name: &str, size: u64, dir: bool, mtime: u64) -> DirEntry {
    let mut d = DirEntry::default();
    let b = name.as_bytes();
    let n = b.len().min(255);
    d.name[..n].copy_from_slice(&b[..n]);
    d.name_len = n as u8;
    d.size = size;
    d.is_dir = dir as u8;
    d.mtime = mtime;
    d
}

/// Resolve an absolute normalised path to an inode.
///
/// Never call into a file system while holding `MOUNTS`: it is a spin lock
/// (interrupts off), and a file system may sleep (ext4 and FAT take a mutex
/// that a disk check holds for seconds). That used to deadlock the machine
/// during a repair of the mounted /home: a lookup slept holding `MOUNTS`, the
/// flusher spun on it with interrupts off, and the disk interrupt the repair
/// waited for never came.
pub fn lookup(path: &str) -> FsResult<Arc<dyn Inode>> {
    resolve(path, true, None, false)
}

/// Like [`lookup`], with the path after all symbolic links.
pub fn locate(path: &str) -> FsResult<(Arc<dyn Inode>, String)> {
    walk(path, true, None, false)
}

/// Like [`lookup`], but a symbolic link as the last component is returned
/// itself (for `READLINK` and `lstat`-like uses).
pub fn lookup_nofollow(path: &str) -> FsResult<Arc<dyn Inode>> {
    resolve(path, false, None, false)
}

/// Most symbolic links followed while resolving one path (then `ELOOP`).
const MAX_LINK_HOPS: usize = 40;

/// Walk `path` component by component, following symbolic links: a link in the
/// middle always, the last one if `follow_last`. A link's target is resolved
/// against the directory holding the link (or `/` if absolute), then the walk
/// restarts with the rest of the path; paths stay lexical (`..` is resolved
/// textually, as everywhere in the VFS).
///
/// With credentials, every directory walked through must be searchable
/// (`X`) by them, else `EACCES`.
///
/// They also stand for a process, so its sandbox has a say: about reading
/// where the path leads, and with `change` about changing that. Outside of it
/// a missing file is refused like any other, so nobody can learn what is there.
fn resolve(path: &str, follow_last: bool, cred: Option<Cred>, change: bool) -> FsResult<Arc<dyn Inode>> {
    walk(path, follow_last, cred, change).map(|found| found.0)
}

/// [`resolve`], and where that is after all links.
fn walk(path: &str, follow_last: bool, cred: Option<Cred>, change: bool) -> FsResult<(Arc<dyn Inode>, String)> {
    let mut path = String::from(path);
    let mut hops = 0;
    'restart: loop {
        let (mut cur, start) = mount_root(&path);
        let comps: Vec<String> = path[start..].split('/').filter(|c| !c.is_empty()).map(String::from).collect();
        let mut walked = String::from(&path[..start]);
        for (i, comp) in comps.iter().enumerate() {
            if let Some(c) = cred
                && !users::may(c, &cur.stat(), X)
            {
                return Err(-err::EACCES);
            }
            let next = match cur.lookup(comp) {
                Err(e) if cred.is_some() => return Err(crate::sandbox::check_path(&path, change).err().unwrap_or(e)),
                found => found?,
            };
            let last = i + 1 == comps.len();
            if (!last || follow_last) && next.stat().is_link != 0 {
                hops += 1;
                if hops > MAX_LINK_HOPS {
                    return Err(-err::ELOOP);
                }
                let target = next.readlink()?;
                let rest = comps[i + 1..].join("/");
                let dir = if walked.is_empty() { String::from("/") } else { walked.clone() };
                path = normalize(&dir, &alloc::format!("{}/{}", target, rest));
                continue 'restart;
            }
            if !walked.ends_with('/') {
                walked.push('/');
            }
            walked.push_str(comp);
            cur = next;
        }
        if cred.is_some() {
            crate::sandbox::check_path(&path, change)?;
        }
        return Ok((cur, path));
    }
}

/// The root inode of the mount holding `path` and the length of the mount path
/// (or the virtual root directory and 0).
fn mount_root(path: &str) -> (Arc<dyn Inode>, usize) {
    let found = {
        let m = MOUNTS.lock();
        m.iter()
            .find(|x| path == x.path || (path.starts_with(&x.path) && path.as_bytes().get(x.path.len()) == Some(&b'/')))
            .map(|x| (x.fs.clone(), x.path.len()))
    };
    match found {
        Some((fs, n)) => (fs.root(), n),
        None => (Arc::new(RootDir) as Arc<dyn Inode>, 0),
    }
}

fn split_parent(path: &str) -> FsResult<(&str, &str)> {
    let i = path.rfind('/').ok_or(-err::EINVAL)?;
    let parent = if i == 0 { "/" } else { &path[..i] };
    let name = &path[i + 1..];
    if name.is_empty() {
        return Err(-err::EINVAL);
    }
    if name.len() > 255 {
        return Err(-err::ENAMETOOLONG);
    }
    Ok((parent, name))
}

pub fn read_file(path: &str) -> FsResult<Vec<u8>> {
    read_all(&lookup(path)?)
}

/// All that is in a file.
pub fn read_all(ino: &Arc<dyn Inode>) -> FsResult<Vec<u8>> {
    let st = ino.stat();
    if st.is_dir != 0 {
        return Err(-err::EISDIR);
    }
    // The size is only what the disk says: a file with holes can claim more than there is memory.
    let size = usize::try_from(st.size).map_err(|_| -err::ENOMEM)?;
    let mut v = Vec::new();
    v.try_reserve_exact(size).map_err(|_| -err::ENOMEM)?;
    v.resize(size, 0u8);
    let mut off = 0;
    while off < v.len() {
        let n = ino.read_at(off as u64, &mut v[off..])?;
        if n == 0 {
            break;
        }
        off += n;
    }
    v.truncate(off);
    Ok(v)
}

pub fn write_file(path: &str, data: &[u8]) -> FsResult<()> {
    let f = open(path, abi::open::WRITE | abi::open::CREATE | abi::open::TRUNCATE)?;
    let mut off = 0;
    while off < data.len() {
        off += f.write(&data[off..])?;
    }
    f.inode.sync()?;
    Ok(())
}

pub fn mkdir(path: &str) -> FsResult<()> {
    let _g = FS_LOCK.lock();
    let (p, n) = split_parent(path)?;
    let dir = lookup(p)?;
    if dir.lookup(n).is_ok() {
        return Err(-err::EEXIST);
    }
    dir.create(n, true, kernel_owner(path, true))?;
    Ok(())
}

pub fn unlink(path: &str) -> FsResult<()> {
    let _g = FS_LOCK.lock();
    let (p, n) = split_parent(path)?;
    lookup(p)?.unlink(n)
}

pub fn rename(old: &str, new: &str) -> FsResult<()> {
    let _g = FS_LOCK.lock();
    let (op, on) = split_parent(old)?;
    let (np, nn) = split_parent(new)?;
    let odir = lookup(op)?;
    let ndir = lookup(np)?;
    // Must be on the same mount.
    if mount_of(old) != mount_of(new) {
        return Err(-err::EXDEV);
    }
    odir.rename(on, &ndir, nn)
}

fn mount_of(path: &str) -> String {
    let m = MOUNTS.lock();
    for x in m.iter() {
        if path == x.path || (path.starts_with(&x.path) && path.as_bytes().get(x.path.len()) == Some(&b'/')) {
            return x.path.clone();
        }
    }
    String::from("/")
}

// ---- open files ---------------------------------------------------------------------

pub struct OpenFile {
    pub inode: Arc<dyn Inode>,
    pub flags: usize,
    /// `APPEND` and `NONBLOCK`, which can change while it is open.
    status: AtomicUsize,
    /// What it was opened as (empty for a whole disk), for `/proc/PID/fd`.
    pub path: String,
    pub offset: SpinLock<u64>,
    /// Directory listing snapshot for readdir.
    pub dir: SpinLock<Option<(Vec<DirEntry>, usize)>>,
}

impl OpenFile {
    /// An open file on `inode` at offset 0.
    pub fn new(inode: Arc<dyn Inode>, flags: usize) -> OpenFile {
        let status = AtomicUsize::new(flags & Self::STATUS);
        OpenFile { inode, flags, status, path: String::new(), offset: SpinLock::new(0), dir: SpinLock::new(None) }
    }
    const STATUS: usize = abi::open::APPEND | abi::open::NONBLOCK;
    /// What `GETFL` says.
    pub fn status(&self) -> usize {
        self.flags & (abi::open::READ | abi::open::WRITE) | self.status.load(Ordering::Relaxed)
    }
    pub fn set_status(&self, flags: usize) {
        self.status.store(flags & Self::STATUS, Ordering::Relaxed);
    }
    pub fn read(&self, buf: &mut [u8]) -> FsResult<usize> {
        if self.flags & abi::open::READ == 0 {
            return Err(-err::EBADF);
        }
        let off = *self.offset.lock();
        let n = self.inode.read_at(off, buf)?;
        *self.offset.lock() = off + n as u64;
        Ok(n)
    }
    pub fn write(&self, buf: &[u8]) -> FsResult<usize> {
        if self.flags & abi::open::WRITE == 0 {
            return Err(-err::EBADF);
        }
        let off = if self.status() & abi::open::APPEND != 0 { self.inode.stat().size } else { *self.offset.lock() };
        let n = self.inode.write_at(off, buf)?;
        *self.offset.lock() = off + n as u64;
        Ok(n)
    }
    pub fn seek(&self, off: i64, whence: usize) -> FsResult<u64> {
        // The size comes from the file system, which may sleep: ask before
        // taking the offset's spin lock (interrupts are off while it is held).
        let end = if whence == abi::seek::END { self.inode.stat().size as i64 } else { 0 };
        let mut o = self.offset.lock();
        let base = match whence {
            abi::seek::SET => 0i64,
            abi::seek::CUR => *o as i64,
            abi::seek::END => end,
            _ => return Err(-err::EINVAL),
        };
        // An offset that overflows is as invalid as a negative one.
        let n = base.checked_add(off).filter(|&n| n >= 0).ok_or(-err::EINVAL)?;
        *o = n as u64;
        Ok(*o)
    }
    pub fn readdir(&self, max: usize) -> FsResult<Vec<DirEntry>> {
        // Read the entries without the spin lock held: the file system may
        // sleep (with two readers at once, the second one's list is dropped).
        if self.dir.lock().is_none() {
            let ents = self.inode.readdir()?;
            let mut d = self.dir.lock();
            if d.is_none() {
                *d = Some((ents, 0));
            }
        }
        let mut d = self.dir.lock();
        let Some((ents, pos)) = d.as_mut() else { return Ok(Vec::new()) };
        let end = (*pos + max).min(ents.len());
        let out = ents[*pos..end].to_vec();
        *pos = end;
        Ok(out)
    }
}

impl Drop for OpenFile {
    fn drop(&mut self) {
        crate::filelock::dropped(self);
    }
}

pub fn open(path: &str, flags: usize) -> FsResult<Arc<OpenFile>> {
    open_inner(path, flags, None)
}

/// What the kernel creates in `/home` (settings, crash reports, the standard
/// folders) belongs to the desktop's account; elsewhere, and for the private
/// `/home/.ochre`, it is owned like its directory.
fn kernel_owner(path: &str, dir: bool) -> Option<Owner> {
    let home = path.starts_with("/home/") && !path.starts_with("/home/.ochre");
    home.then(|| Owner::of(Cred::USER, dir))
}

fn open_inner(path: &str, flags: usize, cred: Option<Cred>) -> FsResult<Arc<OpenFile>> {
    use abi::open::*;
    let owner = cred.map(|c| Owner::of(c, false));
    let check = |i: &Arc<dyn Inode>| {
        // Without READ or WRITE a file is opened for reading.
        let mut want = 0;
        if flags & READ != 0 || flags & (READ | WRITE) == 0 {
            want |= R;
        }
        if flags & WRITE != 0 {
            want |= W;
        }
        if cred.is_some_and(|c| !users::may(c, &i.stat(), want)) { Err(-err::EACCES) } else { Ok(()) }
    };
    let new = flags & (CREATE | EXCLUSIVE) == CREATE | EXCLUSIVE;
    // Only a name that nobody has will do: a link counts, wherever it leads.
    let ino = match resolve(path, !new, cred, flags & (WRITE | TRUNCATE) != 0) {
        Ok(_) if new => return Err(-err::EEXIST),
        Ok(i) => {
            check(&i)?;
            if flags & CREATE != 0 && flags & DIRECTORY == 0 && i.stat().is_dir != 0 && flags & WRITE != 0 {
                return Err(-err::EISDIR);
            }
            i
        }
        Err(e) if e == -err::ENOENT && flags & CREATE != 0 => {
            let _g = FS_LOCK.lock();
            let (p, n) = split_parent(path)?;
            let dir = resolve(p, true, cred, true)?;
            if let Some(c) = cred
                && !users::may(c, &dir.stat(), W | X)
            {
                return Err(-err::EACCES);
            }
            match dir.lookup(n) {
                Ok(_) if new => return Err(-err::EEXIST),
                // A link that leads nowhere.
                Ok(i) if i.stat().is_link != 0 => return Err(-err::ENOENT),
                // Somebody made it a moment ago: its rights count like those of any other file.
                Ok(i) => {
                    check(&i)?;
                    i
                }
                Err(_) => dir.create(n, false, owner.or(kernel_owner(path, false)))?,
            }
        }
        Err(e) => return Err(e),
    };
    let st = ino.stat();
    if flags & DIRECTORY != 0 && st.is_dir == 0 {
        return Err(-err::ENOTDIR);
    }
    if st.is_dir != 0 && flags & WRITE != 0 {
        return Err(-err::EISDIR);
    }
    if flags & TRUNCATE != 0 && flags & WRITE != 0 {
        ino.truncate(0)?;
    }
    let mut fl = flags;
    if fl & (READ | WRITE) == 0 {
        fl |= READ;
    }
    let mut f = OpenFile::new(ino, fl);
    f.path = String::from(path);
    Ok(Arc::new(f))
}

pub fn stat(path: &str) -> FsResult<Stat> {
    Ok(lookup(path)?.stat())
}

// ---- checked operations (system calls) ------------------------------------------------
//
// The functions above are the kernel's own and check nothing. These act for a
// process: directories on the way must be searchable, and the usual Unix rules
// apply (write and search permission on the directory to create, remove or
// rename an entry; in a sticky directory only the entry's owner, the
// directory's owner or root may remove or rename it).

/// Directory `p` for changing its entries: searchable and writable by `c`.
fn writable_dir(c: Cred, p: &str) -> FsResult<Arc<dyn Inode>> {
    let dir = resolve(p, true, Some(c), true)?;
    let st = dir.stat();
    if st.is_dir == 0 {
        return Err(-err::ENOTDIR);
    }
    if !users::may(c, &st, W | X) {
        return Err(-err::EACCES);
    }
    Ok(dir)
}

/// Directory `p` for a new entry `n`. What is there already is `EEXIST`, also
/// where `c` may not write: "make it if it is missing" (Rust's
/// `create_dir_all`) relies on that for `/home`.
fn dir_for_new(c: Cred, p: &str, n: &str) -> FsResult<Arc<dyn Inode>> {
    let dir = resolve(p, true, Some(c), false)?;
    if users::may(c, &dir.stat(), X) && dir.lookup(n).is_ok() {
        return Err(-err::EEXIST);
    }
    writable_dir(c, p)
}

/// The sticky-directory rule for removing or replacing entry `n` of `dir`.
fn sticky_ok(c: Cred, dir: &Arc<dyn Inode>, n: &str) -> FsResult<()> {
    let ds = dir.stat();
    if c.is_root() || ds.mode & abi::user::S_ISVTX == 0 || ds.uid == c.uid {
        return Ok(());
    }
    match dir.lookup(n) {
        Ok(e) if e.stat().uid != c.uid => Err(-err::EPERM),
        _ => Ok(()),
    }
}

pub fn lookup_as(c: Cred, path: &str) -> FsResult<Arc<dyn Inode>> {
    resolve(path, true, Some(c), false)
}

pub fn lookup_nofollow_as(c: Cred, path: &str) -> FsResult<Arc<dyn Inode>> {
    resolve(path, false, Some(c), false)
}

pub fn open_as(c: Cred, path: &str, flags: usize) -> FsResult<Arc<OpenFile>> {
    open_inner(path, flags, Some(c))
}

pub fn mkdir_as(c: Cred, path: &str) -> FsResult<()> {
    let _g = FS_LOCK.lock();
    let (p, n) = split_parent(path)?;
    let dir = dir_for_new(c, p, n)?;
    dir.create(n, true, Some(Owner::of(c, true)))?;
    Ok(())
}

pub fn unlink_as(c: Cred, path: &str) -> FsResult<()> {
    let _g = FS_LOCK.lock();
    let (p, n) = split_parent(path)?;
    let dir = writable_dir(c, p)?;
    sticky_ok(c, &dir, n)?;
    dir.unlink(n)
}

pub fn rename_as(c: Cred, old: &str, new: &str) -> FsResult<()> {
    let _g = FS_LOCK.lock();
    let (op, on) = split_parent(old)?;
    let (np, nn) = split_parent(new)?;
    let odir = writable_dir(c, op)?;
    let ndir = writable_dir(c, np)?;
    sticky_ok(c, &odir, on)?;
    sticky_ok(c, &ndir, nn)?;
    if mount_of(old) != mount_of(new) {
        return Err(-err::EXDEV);
    }
    odir.rename(on, &ndir, nn)
}

pub fn symlink_as(c: Cred, target: &str, link: &str) -> FsResult<()> {
    if target.is_empty() || target.contains('\0') {
        return Err(-err::EINVAL);
    }
    let _g = FS_LOCK.lock();
    let (p, n) = split_parent(link)?;
    let dir = dir_for_new(c, p, n)?;
    dir.symlink(n, target, Some((c.uid, c.gid))).map(|_| ())
}

/// `LINK`. A link itself gets the second name, not what it leads to.
pub fn link_as(c: Cred, old: &str, new: &str) -> FsResult<()> {
    let _g = FS_LOCK.lock();
    // Through the new name the file can be changed: a sandbox has to permit that for the old one.
    let file = resolve(old, false, Some(c), true)?;
    let (p, n) = split_parent(new)?;
    let dir = dir_for_new(c, p, n)?;
    let st = file.stat();
    // Nobody can keep somebody else's file from being deleted, unless he could write it anyway.
    if st.is_dir != 0 || (!c.is_root() && st.uid != c.uid && (st.is_link != 0 || !users::may(c, &st, R | W))) {
        return Err(-err::EPERM);
    }
    if mount_of(old) != mount_of(new) {
        return Err(-err::EXDEV);
    }
    dir.link(n, &file)
}

/// `SET_TIMES`: the owner or root; everybody who may write to it can say that he did now.
pub fn set_times_as(c: Cred, i: &Arc<dyn Inode>, t: &abi::FileTimes) -> FsResult<()> {
    use abi::times::{KEEP, NOW};
    let st = i.stat();
    let now = t.atime == NOW && t.mtime == NOW;
    if !c.is_root() && st.uid != c.uid && !(now && users::may(c, &st, W)) {
        return Err(if now { -err::EACCES } else { -err::EPERM });
    }
    let time = |t: i64| match t {
        KEEP => Ok(None),
        NOW => Ok(Some(crate::time::unix_time() as i64)),
        // Programs get the time of a change without a sign from `STAT`.
        t if t < 0 => Err(-err::EINVAL),
        t => Ok(Some(t)),
    };
    let (atime, mtime) = (time(t.atime)?, time(t.mtime)?);
    if atime.is_none() && mtime.is_none() {
        return Ok(());
    }
    let _g = FS_LOCK.lock();
    i.set_times(atime, mtime)
}

/// The path of `SET_TIMES`, which a sandbox may keep from being changed.
pub fn lookup_change_as(c: Cred, path: &str, follow: bool) -> FsResult<Arc<dyn Inode>> {
    resolve(path, follow, Some(c), true)
}

/// `CHMOD`: the owner or root; only permission bits.
pub fn chmod_as(c: Cred, path: &str, mode: usize) -> FsResult<()> {
    if mode & !0o7777 != 0 {
        return Err(-err::EINVAL);
    }
    let i = resolve(path, true, Some(c), true)?;
    if !c.is_root() && i.stat().uid != c.uid {
        return Err(-err::EPERM);
    }
    let _g = FS_LOCK.lock();
    i.set_attr(Some(mode as u16), None)
}

/// `CHOWN`: root only (giving files away would let users plant files in
/// each other's names). `KEEP` leaves an id unchanged.
pub fn chown_as(c: Cred, path: &str, uid: u32, gid: u32) -> FsResult<()> {
    if !c.is_root() {
        return Err(-err::EPERM);
    }
    let i = resolve(path, true, Some(c), true)?;
    let st = i.stat();
    let uid = if uid == abi::user::KEEP { st.uid } else { uid };
    let gid = if gid == abi::user::KEEP { st.gid } else { gid };
    let _g = FS_LOCK.lock();
    i.set_attr(None, Some((uid, gid)))
}
