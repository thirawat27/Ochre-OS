//! What a program can ask of the system: WASI, "preview 1".
//!
//! Numbers and layouts are those of `wasi_snapshot_preview1.witx`. A program has streams 0 to 2, and
//! after them the folders it may use. A path is always relative to a folder it has open, and cannot
//! lead out of it.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use wasmi::{Caller, Error, Extern, Linker};

/// `errno`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Errno(u16);

const ACCES: Errno = Errno(2);
const BADF: Errno = Errno(8);
const EXIST: Errno = Errno(20);
const FAULT: Errno = Errno(21);
const INVAL: Errno = Errno(28);
const IO: Errno = Errno(29);
const ISDIR: Errno = Errno(31);
const NOENT: Errno = Errno(44);
const NOSPC: Errno = Errno(51);
const NOTDIR: Errno = Errno(54);
const NOTEMPTY: Errno = Errno(55);
const NOTSUP: Errno = Errno(58);
const PIPE: Errno = Errno(64);
const ROFS: Errno = Errno(69);
const SPIPE: Errno = Errno(70);
const NOTCAPABLE: Errno = Errno(76);

type Done<T = ()> = Result<T, Errno>;

impl From<std::io::Error> for Errno {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            ErrorKind::NotFound => NOENT,
            ErrorKind::PermissionDenied => ACCES,
            ErrorKind::AlreadyExists => EXIST,
            ErrorKind::InvalidInput => INVAL,
            ErrorKind::IsADirectory => ISDIR,
            ErrorKind::NotADirectory => NOTDIR,
            ErrorKind::DirectoryNotEmpty => NOTEMPTY,
            ErrorKind::StorageFull => NOSPC,
            ErrorKind::ReadOnlyFilesystem => ROFS,
            ErrorKind::BrokenPipe => PIPE,
            ErrorKind::Unsupported => NOTSUP,
            _ => IO,
        }
    }
}

enum Open {
    In(Box<dyn Read>),
    Out(Box<dyn Write>),
    File(File),
    /// Where it is, and its name for the program if it had it from the start.
    Folder(PathBuf, Option<String>),
}

pub struct State {
    args: Vec<String>,
    env: Vec<String>,
    open: Vec<Option<Open>>,
    started: Instant,
}

impl State {
    pub fn new(args: Vec<String>, env: Vec<String>) -> Self {
        let streams = [Open::In(Box::new(std::io::stdin())), Open::Out(Box::new(std::io::stdout())), Open::Out(Box::new(std::io::stderr()))];
        Self { args, env, open: streams.map(Some).into(), started: Instant::now() }
    }

    #[cfg(test)]
    pub fn with_streams(args: &[&str], input: impl Read + 'static, output: impl Write + 'static) -> Self {
        let mut s = Self::new(args.iter().map(|a| (*a).to_owned()).collect(), vec!["COLOR=ochre".into()]);
        s.open[0] = Some(Open::In(Box::new(input)));
        s.open[1] = Some(Open::Out(Box::new(output)));
        s
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Lets the program use the folder `real`, which it knows as `name`.
    pub fn open_folder(&mut self, name: &str, real: &Path) {
        self.open.push(Some(Open::Folder(real.to_owned(), Some(name.to_owned()))));
    }

    fn get(&mut self, fd: u32) -> Done<&mut Open> {
        self.open.get_mut(fd as usize).and_then(Option::as_mut).ok_or(BADF)
    }

    fn file(&mut self, fd: u32) -> Done<&mut File> {
        match self.get(fd)? {
            Open::File(f) => Ok(f),
            Open::Folder(..) => Err(ISDIR),
            _ => Err(SPIPE),
        }
    }

    fn add(&mut self, o: Open) -> u32 {
        let i = self.open.iter().position(Option::is_none).unwrap_or_else(|| {
            self.open.push(None);
            self.open.len() - 1
        });
        self.open[i] = Some(o);
        i as u32
    }

    /// What `path` in the folder `fd` is outside.
    fn path(&mut self, m: &Mem, fd: u32, path: u32, len: u32) -> Done<PathBuf> {
        let Open::Folder(base, _) = self.get(fd)? else { return Err(NOTDIR) };
        within(base, m.text(path, len)?)
    }
}

/// `path` in `base`; it may go up with `..`, but not out.
fn within(base: &Path, path: &str) -> Done<PathBuf> {
    let mut inside = PathBuf::new();
    for c in Path::new(path).components() {
        match c {
            Component::Normal(name) => inside.push(name),
            Component::CurDir => {}
            Component::ParentDir if inside.pop() => {}
            _ => return Err(NOTCAPABLE),
        }
    }
    Ok(if inside.as_os_str().is_empty() { base.to_owned() } else { base.join(inside) })
}

/// The memory of the program. Every access is checked.
struct Mem<'a>(&'a mut [u8]);

impl Mem<'_> {
    fn part(&self, at: u32, len: u32) -> Done<&[u8]> {
        self.0.get(at as usize..at as usize + len as usize).ok_or(FAULT)
    }

    fn part_mut(&mut self, at: u32, len: u32) -> Done<&mut [u8]> {
        self.0.get_mut(at as usize..at as usize + len as usize).ok_or(FAULT)
    }

    fn put(&mut self, at: u32, bytes: &[u8]) -> Done {
        self.part_mut(at, bytes.len() as u32)?.copy_from_slice(bytes);
        Ok(())
    }

    fn u32(&self, at: u32) -> Done<u32> {
        Ok(u32::from_le_bytes(self.part(at, 4)?.try_into().map_err(|_| FAULT)?))
    }

    fn u64(&self, at: u32) -> Done<u64> {
        Ok(u64::from_le_bytes(self.part(at, 8)?.try_into().map_err(|_| FAULT)?))
    }

    fn put_u32(&mut self, at: u32, v: u32) -> Done {
        self.put(at, &v.to_le_bytes())
    }

    fn text(&self, at: u32, len: u32) -> Done<&str> {
        std::str::from_utf8(self.part(at, len)?).map_err(|_| INVAL)
    }

    /// The pieces of memory in a list of `n` places and lengths.
    fn pieces(&self, list: u32, n: u32) -> Done<Vec<(u32, u32)>> {
        self.part(list, n.checked_mul(8).ok_or(FAULT)?)?;
        (0..n).map(|i| Ok((self.u32(list + i * 8)?, self.u32(list + i * 8 + 4)?))).collect()
    }
}

/// A list of texts: how many, and how long together, with a zero byte after each.
fn sizes(m: &mut Mem, all: &[String], count: u32, bytes: u32) -> Done {
    m.put_u32(count, all.len() as u32)?;
    m.put_u32(bytes, all.iter().map(|a| a.len() as u32 + 1).sum())
}

fn texts(m: &mut Mem, all: &[String], places: u32, mut at: u32) -> Done {
    for (i, a) in all.iter().enumerate() {
        m.put_u32(places.checked_add(i as u32 * 4).ok_or(FAULT)?, at)?;
        m.put(at, a.as_bytes())?;
        at += a.len() as u32;
        m.put(at, &[0])?;
        at += 1;
    }
    Ok(())
}

fn args_sizes_get(m: &mut Mem, s: &mut State, count: u32, bytes: u32) -> Done {
    sizes(m, &s.args, count, bytes)
}

fn args_get(m: &mut Mem, s: &mut State, places: u32, at: u32) -> Done {
    texts(m, &s.args, places, at)
}

fn environ_sizes_get(m: &mut Mem, s: &mut State, count: u32, bytes: u32) -> Done {
    sizes(m, &s.env, count, bytes)
}

fn environ_get(m: &mut Mem, s: &mut State, places: u32, at: u32) -> Done {
    texts(m, &s.env, places, at)
}

/// Time of clock `id`: 0 is that of the day, the others only go on.
fn now(s: &State, id: u32) -> Done<Duration> {
    match id {
        0 => Ok(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()),
        1..=3 => Ok(s.started.elapsed()),
        _ => Err(INVAL),
    }
}

fn clock_res_get(m: &mut Mem, s: &mut State, id: u32, out: u32) -> Done {
    now(s, id)?;
    m.put(out, &1_000_000_u64.to_le_bytes())
}

fn clock_time_get(m: &mut Mem, s: &mut State, id: u32, _precision: u64, out: u32) -> Done {
    let t = now(s, id)?.as_nanos() as u64;
    m.put(out, &t.to_le_bytes())
}

fn random_get(m: &mut Mem, _: &mut State, at: u32, len: u32) -> Done {
    rt::random_fill(m.part_mut(at, len)?);
    Ok(())
}

fn sched_yield(_: &mut Mem, _: &mut State) -> Done {
    std::thread::yield_now();
    Ok(())
}

/// Reads until a piece was not filled.
fn read_from(from: &mut dyn Read, m: &mut Mem, list: u32, n: u32, out: u32) -> Done {
    let mut sum = 0;
    for (at, len) in m.pieces(list, n)? {
        let got = from.read(m.part_mut(at, len)?)? as u32;
        sum += got;
        if got < len {
            break;
        }
    }
    m.put_u32(out, sum)
}

fn write_to(to: &mut dyn Write, m: &mut Mem, list: u32, n: u32, out: u32) -> Done {
    let mut sum = 0;
    for (at, len) in m.pieces(list, n)? {
        to.write_all(m.part(at, len)?)?;
        sum += len;
    }
    to.flush()?;
    m.put_u32(out, sum)
}

fn fd_read(m: &mut Mem, s: &mut State, fd: u32, list: u32, n: u32, out: u32) -> Done {
    match s.get(fd)? {
        Open::In(f) => read_from(f, m, list, n, out),
        Open::File(f) => read_from(f, m, list, n, out),
        Open::Folder(..) => Err(ISDIR),
        Open::Out(_) => Err(BADF),
    }
}

fn fd_write(m: &mut Mem, s: &mut State, fd: u32, list: u32, n: u32, out: u32) -> Done {
    match s.get(fd)? {
        Open::Out(f) => write_to(f, m, list, n, out),
        Open::File(f) => write_to(f, m, list, n, out),
        Open::Folder(..) => Err(ISDIR),
        Open::In(_) => Err(BADF),
    }
}

/// Does something at another place of a file, and goes back.
fn elsewhere(f: &mut File, at: u64, what: impl FnOnce(&mut File) -> Done) -> Done {
    let back = f.stream_position()?;
    f.seek(SeekFrom::Start(at))?;
    let done = what(f);
    f.seek(SeekFrom::Start(back))?;
    done
}

fn fd_pread(m: &mut Mem, s: &mut State, fd: u32, list: u32, n: u32, at: u64, out: u32) -> Done {
    elsewhere(s.file(fd)?, at, |f| read_from(f, m, list, n, out))
}

fn fd_pwrite(m: &mut Mem, s: &mut State, fd: u32, list: u32, n: u32, at: u64, out: u32) -> Done {
    elsewhere(s.file(fd)?, at, |f| write_to(f, m, list, n, out))
}

fn fd_seek(m: &mut Mem, s: &mut State, fd: u32, by: i64, from: u32, out: u32) -> Done {
    let to = match from {
        0 => SeekFrom::Start(u64::try_from(by).map_err(|_| INVAL)?),
        1 => SeekFrom::Current(by),
        2 => SeekFrom::End(by),
        _ => return Err(INVAL),
    };
    let at = s.file(fd)?.seek(to)?;
    m.put(out, &at.to_le_bytes())
}

fn fd_tell(m: &mut Mem, s: &mut State, fd: u32, out: u32) -> Done {
    fd_seek(m, s, fd, 0, 1, out)
}

fn fd_close(_: &mut Mem, s: &mut State, fd: u32) -> Done {
    s.get(fd)?;
    s.open[fd as usize] = None;
    Ok(())
}

fn fd_renumber(_: &mut Mem, s: &mut State, fd: u32, to: u32) -> Done {
    s.get(fd)?;
    s.get(to)?;
    if fd != to {
        s.open[to as usize] = s.open[fd as usize].take();
    }
    Ok(())
}

fn fd_sync(_: &mut Mem, s: &mut State, fd: u32) -> Done {
    Ok(s.file(fd)?.sync_all()?)
}

/// Advice about how a file will be used. There is nothing to do with it.
fn fd_advise(_: &mut Mem, s: &mut State, fd: u32, _at: u64, _len: u64, _advice: u32) -> Done {
    s.get(fd).map(|_| ())
}

fn fd_allocate(_: &mut Mem, s: &mut State, fd: u32, at: u64, len: u64) -> Done {
    let f = s.file(fd)?;
    let size = at.checked_add(len).ok_or(INVAL)?;
    if f.metadata()?.len() < size {
        f.set_len(size)?;
    }
    Ok(())
}

const FOLDER: u8 = 3;
const FILE: u8 = 4;
const LINK: u8 = 7;
/// A terminal or a pipe.
const STREAM: u8 = 2;

fn kind(m: &Metadata) -> u8 {
    if m.is_dir() {
        FOLDER
    } else if m.is_symlink() {
        LINK
    } else {
        FILE
    }
}

fn fd_fdstat_get(m: &mut Mem, s: &mut State, fd: u32, out: u32) -> Done {
    let kind = match s.get(fd)? {
        Open::File(_) => FILE,
        Open::Folder(..) => FOLDER,
        _ => STREAM,
    };
    let mut st = [0; 24];
    st[0] = kind;
    // Every right; what is not possible fails when it is tried.
    st[8..].fill(0xff);
    // A stream cannot seek or tell (rights 2 and 5): so a program knows that it is a terminal.
    if kind == STREAM {
        st[8] = 0xff & !(1 << 2 | 1 << 5);
    }
    m.put(out, &st)
}

fn fd_fdstat_set_flags(_: &mut Mem, s: &mut State, fd: u32, flags: u32) -> Done {
    s.get(fd)?;
    if flags == 0 { Ok(()) } else { Err(NOTSUP) }
}

fn put_stat(m: &mut Mem, out: u32, kind: u8, st: Option<&Metadata>) -> Done {
    let mut b = [0; 64];
    b[16] = kind;
    b[24] = 1;
    if let Some(st) = st {
        b[32..40].copy_from_slice(&st.len().to_le_bytes());
        let changed = st.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        for at in [40, 48, 56] {
            b[at..at + 8].copy_from_slice(&(changed.as_nanos() as u64).to_le_bytes());
        }
    }
    m.put(out, &b)
}

fn fd_filestat_get(m: &mut Mem, s: &mut State, fd: u32, out: u32) -> Done {
    let st = match s.get(fd)? {
        Open::File(f) => f.metadata()?,
        Open::Folder(p, _) => fs::metadata(p)?,
        _ => return put_stat(m, out, STREAM, None),
    };
    put_stat(m, out, kind(&st), Some(&st))
}

fn fd_filestat_set_size(_: &mut Mem, s: &mut State, fd: u32, size: u64) -> Done {
    Ok(s.file(fd)?.set_len(size)?)
}

fn fd_prestat_get(m: &mut Mem, s: &mut State, fd: u32, out: u32) -> Done {
    let Open::Folder(_, Some(name)) = s.get(fd)? else { return Err(BADF) };
    m.put_u32(out, 0)?;
    m.put_u32(out.checked_add(4).ok_or(FAULT)?, name.len() as u32)
}

fn fd_prestat_dir_name(m: &mut Mem, s: &mut State, fd: u32, at: u32, len: u32) -> Done {
    let Open::Folder(_, Some(name)) = s.get(fd)? else { return Err(BADF) };
    if (len as usize) < name.len() {
        return Err(INVAL);
    }
    m.put(at, name.as_bytes())
}

/// The names in a folder from number `cookie` on, as many as fit; the last one may be cut, which
/// tells that there are more.
fn fd_readdir(m: &mut Mem, s: &mut State, fd: u32, at: u32, len: u32, cookie: u64, out: u32) -> Done {
    let Open::Folder(folder, _) = s.get(fd)? else { return Err(NOTDIR) };
    let mut all = vec![(String::from("."), FOLDER), (String::from(".."), FOLDER)];
    for e in fs::read_dir(folder)? {
        let e = e?;
        let kind = e.file_type().map_or(0, |t| {
            if t.is_dir() {
                FOLDER
            } else if t.is_symlink() {
                LINK
            } else {
                FILE
            }
        });
        all.push((e.file_name().to_string_lossy().into_owned(), kind));
    }
    // Always in the same order, for the next call.
    all.sort();
    let mut list = Vec::new();
    for (i, (name, kind)) in all.iter().enumerate().skip(cookie as usize) {
        if list.len() >= len as usize {
            break;
        }
        list.extend_from_slice(&(i as u64 + 1).to_le_bytes());
        list.extend_from_slice(&0_u64.to_le_bytes());
        list.extend_from_slice(&(name.len() as u32).to_le_bytes());
        list.extend_from_slice(&[*kind, 0, 0, 0]);
        list.extend_from_slice(name.as_bytes());
    }
    list.truncate(len as usize);
    m.put(at, &list)?;
    m.put_u32(out, list.len() as u32)
}

#[expect(clippy::too_many_arguments, reason = "WASI has them")]
fn path_open(m: &mut Mem, s: &mut State, fd: u32, follow: u32, path: u32, len: u32, how: u32, rights: u64, _inherit: u64, flags: u32, out: u32) -> Done {
    let (create, folder, new, empty) = (how & 1 != 0, how & 2 != 0, how & 4 != 0, how & 8 != 0);
    let p = s.path(m, fd, path, len)?;
    if follow & 1 == 0 && fs::symlink_metadata(&p).is_ok_and(|st| st.is_symlink()) {
        return Err(Errno(32)); // LOOP
    }
    let is_folder = fs::metadata(&p).is_ok_and(|st| st.is_dir());
    if folder && !is_folder {
        return Err(if p.exists() { NOTDIR } else { NOENT });
    }
    let open = if is_folder {
        if create && new {
            return Err(EXIST);
        }
        Open::Folder(p, None)
    } else {
        let (read, write) = (rights & 1 << 1 != 0, rights & 1 << 6 != 0 || create || empty);
        let append = flags & 1 != 0;
        let mut o = OpenOptions::new();
        o.read(read || !write).write(write && !append).append(append);
        Open::File(o.create(create && !new).create_new(create && new).truncate(empty).open(p)?)
    };
    let new = s.add(open);
    m.put_u32(out, new)
}

fn path_create_directory(m: &mut Mem, s: &mut State, fd: u32, path: u32, len: u32) -> Done {
    Ok(fs::create_dir(s.path(m, fd, path, len)?)?)
}

fn path_remove_directory(m: &mut Mem, s: &mut State, fd: u32, path: u32, len: u32) -> Done {
    Ok(fs::remove_dir(s.path(m, fd, path, len)?)?)
}

fn path_unlink_file(m: &mut Mem, s: &mut State, fd: u32, path: u32, len: u32) -> Done {
    Ok(fs::remove_file(s.path(m, fd, path, len)?)?)
}

fn path_filestat_get(m: &mut Mem, s: &mut State, fd: u32, follow: u32, path: u32, len: u32, out: u32) -> Done {
    let p = s.path(m, fd, path, len)?;
    let st = if follow & 1 != 0 { fs::metadata(p) } else { fs::symlink_metadata(p) }?;
    put_stat(m, out, kind(&st), Some(&st))
}

fn path_rename(m: &mut Mem, s: &mut State, fd: u32, path: u32, len: u32, to_fd: u32, to: u32, to_len: u32) -> Done {
    let (from, to) = (s.path(m, fd, path, len)?, s.path(m, to_fd, to, to_len)?);
    Ok(fs::rename(from, to)?)
}

fn path_readlink(m: &mut Mem, s: &mut State, fd: u32, path: u32, len: u32, at: u32, room: u32, out: u32) -> Done {
    let to = fs::read_link(s.path(m, fd, path, len)?)?;
    let to = to.to_string_lossy();
    let n = to.len().min(room as usize);
    m.put(at, &to.as_bytes()[..n])?;
    m.put_u32(out, n as u32)
}

fn path_symlink(m: &mut Mem, s: &mut State, to: u32, to_len: u32, fd: u32, path: u32, len: u32) -> Done {
    let link = s.path(m, fd, path, len)?;
    let to = m.text(to, to_len)?;
    // One that leads somewhere else is of no use to the program, and could deceive others.
    if Path::new(to).is_absolute() {
        return Err(NOTCAPABLE);
    }
    rt::fs::symlink(to, &link.to_string_lossy()).map_err(|e| Errno::from(std::io::Error::from_raw_os_error(-e as i32)))
}

/// Not here: hard links, times of files, signals and sockets.
fn path_link(_: &mut Mem, _: &mut State, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> Done {
    Err(NOTSUP)
}

fn path_filestat_set_times(_: &mut Mem, _: &mut State, _: u32, _: u32, _: u32, _: u32, _: u64, _: u64, _: u32) -> Done {
    Err(NOTSUP)
}

fn fd_filestat_set_times(_: &mut Mem, _: &mut State, _: u32, _: u64, _: u64, _: u32) -> Done {
    Err(NOTSUP)
}

fn fd_fdstat_set_rights(_: &mut Mem, _: &mut State, _: u32, _: u64, _: u64) -> Done {
    Err(NOTSUP)
}

fn proc_raise(_: &mut Mem, _: &mut State, _: u32) -> Done {
    Err(NOTSUP)
}

fn sock_accept(_: &mut Mem, _: &mut State, _: u32, _: u32, _: u32) -> Done {
    Err(NOTSUP)
}

fn sock_recv(_: &mut Mem, _: &mut State, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> Done {
    Err(NOTSUP)
}

fn sock_send(_: &mut Mem, _: &mut State, _: u32, _: u32, _: u32, _: u32, _: u32) -> Done {
    Err(NOTSUP)
}

fn sock_shutdown(_: &mut Mem, _: &mut State, _: u32, _: u32) -> Done {
    Err(NOTSUP)
}

/// Waits for the first of several things. Files and streams count as ready at once.
fn poll_oneoff(m: &mut Mem, s: &mut State, list: u32, events: u32, n: u32, out: u32) -> Done {
    if n == 0 {
        return Err(INVAL);
    }
    m.part(list, n.checked_mul(48).ok_or(FAULT)?)?;
    let mut waits = Vec::new();
    for at in (0..n).map(|i| list + i * 48) {
        let (user, tag) = (m.u64(at)?, m.part(at + 8, 1)?[0]);
        let wait = if tag == 0 {
            let time = Duration::from_nanos(m.u64(at + 24)?);
            let absolute = m.part(at + 40, 1)?[0] & 1 != 0;
            if absolute { time.saturating_sub(now(s, m.u32(at + 16)?)?) } else { time }
        } else {
            Duration::ZERO
        };
        waits.push((wait, user, tag));
    }
    let first = waits.iter().map(|w| w.0).min().unwrap_or_default();
    std::thread::sleep(first);
    let mut count = 0;
    for (_, user, tag) in waits.iter().filter(|w| w.0 <= first) {
        let mut e = [0; 32];
        e[..8].copy_from_slice(&user.to_le_bytes());
        e[10] = *tag;
        e[16] = (*tag != 0) as u8;
        m.put(events.checked_add(count * 32).ok_or(FAULT)?, &e)?;
        count += 1;
    }
    m.put_u32(out, count)
}

/// Gives a module these calls.
pub fn link(linker: &mut Linker<State>) -> Result<(), Error> {
    macro_rules! calls {
        ($($name:ident($($arg:ident: $ty:ty),*);)*) => {$(
            linker.func_wrap("wasi_snapshot_preview1", stringify!($name), |mut caller: Caller<'_, State>, $($arg: $ty),*| -> Result<u32, Error> {
                let Some(Extern::Memory(memory)) = caller.get_export("memory") else { return Err(Error::new("the program has no memory")) };
                let (memory, state) = memory.data_and_store_mut(&mut caller);
                Ok($name(&mut Mem(memory), state, $($arg),*).map_or_else(|e| e.0.into(), |()| 0))
            })?;
        )*};
    }
    calls! {
        args_sizes_get(a: u32, b: u32);
        args_get(a: u32, b: u32);
        environ_sizes_get(a: u32, b: u32);
        environ_get(a: u32, b: u32);
        clock_res_get(a: u32, b: u32);
        clock_time_get(a: u32, b: u64, c: u32);
        random_get(a: u32, b: u32);
        sched_yield();
        fd_read(a: u32, b: u32, c: u32, d: u32);
        fd_write(a: u32, b: u32, c: u32, d: u32);
        fd_pread(a: u32, b: u32, c: u32, d: u64, e: u32);
        fd_pwrite(a: u32, b: u32, c: u32, d: u64, e: u32);
        fd_seek(a: u32, b: i64, c: u32, d: u32);
        fd_tell(a: u32, b: u32);
        fd_close(a: u32);
        fd_renumber(a: u32, b: u32);
        fd_sync(a: u32);
        fd_advise(a: u32, b: u64, c: u64, d: u32);
        fd_allocate(a: u32, b: u64, c: u64);
        fd_fdstat_get(a: u32, b: u32);
        fd_fdstat_set_flags(a: u32, b: u32);
        fd_fdstat_set_rights(a: u32, b: u64, c: u64);
        fd_filestat_get(a: u32, b: u32);
        fd_filestat_set_size(a: u32, b: u64);
        fd_filestat_set_times(a: u32, b: u64, c: u64, d: u32);
        fd_prestat_get(a: u32, b: u32);
        fd_prestat_dir_name(a: u32, b: u32, c: u32);
        fd_readdir(a: u32, b: u32, c: u32, d: u64, e: u32);
        path_open(a: u32, b: u32, c: u32, d: u32, e: u32, f: u64, g: u64, h: u32, i: u32);
        path_create_directory(a: u32, b: u32, c: u32);
        path_remove_directory(a: u32, b: u32, c: u32);
        path_unlink_file(a: u32, b: u32, c: u32);
        path_filestat_get(a: u32, b: u32, c: u32, d: u32, e: u32);
        path_filestat_set_times(a: u32, b: u32, c: u32, d: u32, e: u64, f: u64, g: u32);
        path_rename(a: u32, b: u32, c: u32, d: u32, e: u32, f: u32);
        path_readlink(a: u32, b: u32, c: u32, d: u32, e: u32, f: u32);
        path_symlink(a: u32, b: u32, c: u32, d: u32, e: u32);
        path_link(a: u32, b: u32, c: u32, d: u32, e: u32, f: u32, g: u32);
        poll_oneoff(a: u32, b: u32, c: u32, d: u32);
        proc_raise(a: u32);
        sock_accept(a: u32, b: u32, c: u32);
        sock_recv(a: u32, b: u32, c: u32, d: u32, e: u32, f: u32);
        sock_send(a: u32, b: u32, c: u32, d: u32, e: u32);
        sock_shutdown(a: u32, b: u32);
    }
    linker.func_wrap("wasi_snapshot_preview1", "fd_datasync", |mut caller: Caller<'_, State>, fd: u32| -> u32 {
        fd_sync(&mut Mem(&mut []), caller.data_mut(), fd).map_or_else(|e| e.0.into(), |()| 0)
    })?;
    linker.func_wrap("wasi_snapshot_preview1", "proc_exit", |code: u32| -> Result<(), Error> { Err(Error::i32_exit(code as i32)) })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{NOTCAPABLE, within};
    use std::path::Path;

    #[test]
    fn a_path_cannot_lead_out_of_its_folder() {
        let base = Path::new("/base");
        for (path, to) in [("a/b", "/base/a/b"), ("./a//b/../c", "/base/a/c"), (".", "/base"), ("a/..", "/base")] {
            assert_eq!(within(base, path), Ok(to.into()), "{path}");
        }
        for path in ["..", "a/../../../../userland", "/etc", "a/../../base/x"] {
            assert_eq!(within(base, path), Err(NOTCAPABLE), "{path}");
        }
    }
}
