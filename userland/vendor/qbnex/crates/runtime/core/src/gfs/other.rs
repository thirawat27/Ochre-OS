//! `gfs/unix.rs` for a system of which only `std::fs` is known: no locks that other
//! programs see and no serial ports.
use super::Slot;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

pub struct Handle(pub Option<File>);
impl Handle {
    pub const NONE: Handle = Handle(None);
    pub fn close(&mut self) {
        self.0 = None;
    }
}

/// Opens like `CreateFileA` with `OPEN_ALWAYS` (`how` != 0) or
/// `OPEN_EXISTING`: a missing file is created, an existing one is kept as it is
/// ([`open`] empties it for `how` 2). Writes go to the current position (no
/// O_APPEND: APPEND mode seeks to LOF itself, PUT/SEEK need real positions).
/// The file, or whether the open was refused for lack of permission (as opposed
/// to a missing file or path).
fn try_open(name: &std::path::Path, access: i32, how: i32) -> Result<File, bool> {
    let mut o = OpenOptions::new();
    match access {
        1 => o.read(true),
        2 => o.write(true),
        _ => o.read(true).write(true),
    };
    let writes = access & 2 != 0;
    o.create(how != 0 && writes).truncate(false);
    let denied = |e: std::io::Error| e.kind() == std::io::ErrorKind::PermissionDenied;
    match o.open(name) {
        Ok(f) => Ok(f),
        Err(e) if how != 0 && !writes && e.kind() == std::io::ErrorKind::NotFound => {
            // read-only OPEN_ALWAYS: create the missing file, leave an existing one alone
            let _ = OpenOptions::new().write(true).create_new(true).open(name);
            OpenOptions::new().read(true).open(name).map_err(denied)
        }
        Err(e) => Err(denied(e)),
    }
}

pub fn open(s: &mut Slot, namez: &[u8], access: i32, _restrictions: i32, how: i32) -> i32 {
    // a serial port, not a file called COM1:9600,N,8,1 in the current folder
    if s.file.com_port != 0 {
        return -8; // "Device unavailable"
    }
    let name = super::os_path(&namez[..namez.len() - 1]);
    let mut h = try_open(&name, access, how);
    let mut denied = matches!(h, Err(true));
    if how == 3 && h.is_err() {
        // like GFS_WINDOWS: read+write, then read-only, then write-only
        s.file.read = 1;
        s.file.write = 0;
        h = try_open(&name, 1, how);
        denied |= matches!(h, Err(true));
        if h.is_err() {
            s.file.read = 0;
            s.file.write = 1;
            h = try_open(&name, 2, how);
            denied |= matches!(h, Err(true));
        }
    }
    match h {
        Ok(f) => {
            // one fstat for all: the file's identity, whether it is a regular file, and a
            // folder, which opens for reading but is "Permission denied" as on Windows
            let meta = f.metadata().ok();
            if meta.as_ref().is_some_and(std::fs::Metadata::is_dir) {
                return -7;
            }
            s.ident = meta.filter(std::fs::Metadata::is_file).and_then(|_| identity(&name));
            // OUTPUT empties the file only once it is this program's to write
            let empty = how == 2 && access & 2 != 0;
            if s.ident.is_some() && empty && f.set_len(0).is_err() {
                s.ident = None;
                return -7;
            }
            s.os = Handle(Some(f));
            0
        }
        // the file is there (or its folder is) but may not be opened this way:
        // "Permission denied", not "File not found" / "Bad file name"
        Err(_) if denied => -7,
        Err(_) if how != 0 => -11,
        Err(_) => -5,
    }
}

pub fn lof(s: &mut Slot) -> i64 {
    match s.os.0.as_ref().and_then(|f| f.metadata().ok()) {
        Some(m) if s.file.read != 0 || s.file.write != 0 => m.len() as i64,
        _ => -1,
    }
}

pub fn setpos(s: &mut Slot, position: i64) -> i32 {
    if let Some(f) = s.os.0.as_mut()
        && f.seek(SeekFrom::Start(position as u64)).is_err()
    {
        return -3; // as GFS_WINDOWS
    }
    0
}

pub fn write(s: &mut Slot, data: &[u8]) -> i32 {
    let e = write_raw(s, data);
    if e == 0 {
        s.file.pos += data.len() as i64;
    }
    e
}

/// [`write`] that leaves `file.pos` alone when it succeeds (the bytes are
/// already counted in it).
pub fn write_raw(s: &mut Slot, data: &[u8]) -> i32 {
    let Some(f) = s.os.0.as_mut() else { return -7 };
    // (write_all goes on after an interrupted call)
    if let Err(e) = f.write_all(data) {
        // what did get written moved the file position: read it back, so that
        // the next statement does not work from a position the file is not at
        if let Ok(p) = f.stream_position() {
            s.file.pos = p as i64;
        }
        // a full disk is "Disk full" (61), not "Permission denied"
        return if matches!(e.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded) { -13 } else { -7 };
    }
    0
}

pub fn read(s: &mut Slot, data: &mut [u8]) -> (i32, i64) {
    let Some(f) = s.os.0.as_mut() else { return (-7, 0) };
    let mut done = 0;
    while done < data.len() {
        match f.read(&mut data[done..]) {
            Ok(0) => break,
            Ok(n) => done += n,
            // a signal arrived during the call: nothing was read, ask again
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // the OS offset moved by what was read: keep the position with it
            Err(_) => {
                s.file.pos += done as i64;
                return (-7, done as i64);
            }
        }
    }
    s.file.pos += done as i64;
    if done < data.len() {
        data[done..].fill(0);
        s.file.eof_passed = 1;
        return (-10, done as i64);
    }
    s.file.eof_passed = 0;
    (0, done as i64)
}

/// Up to `buf.len()` bytes at the file offset; `Ok(0)` at the end of the file.
pub fn read_some(s: &mut Slot, buf: &mut [u8]) -> Result<usize, ()> {
    let Some(f) = s.os.0.as_mut() else { return Err(()) };
    loop {
        match f.read(buf) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(()),
        }
    }
}

/// What tells a file from others: a hash of its whole path, without links.
fn identity(name: &std::path::Path) -> Option<(u64, u64)> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    std::fs::canonicalize(name).ok()?.hash(&mut h);
    Some((0, h.finish()))
}

/// The identity [`open`] found; `None` for a device or a pipe.
pub fn regular(s: &Slot) -> Option<(u64, u64)> {
    s.ident
}

/// Other programs do not see the locks; the ranges are checked and kept as on Linux and macOS.
pub fn lock(s: &mut Slot, start: i64, end: i64, lock: bool) -> i32 {
    if end != -1 && end < start {
        return -4;
    }
    if s.os.0.is_none() {
        return -9;
    }
    let start_u = start as u64;
    let len: u64 = if end == -1 || (end - start) as u64 >= i64::MAX as u64 { 0 } else { (end - start) as u64 + 1 };
    let last = |a: u64, n: u64| if n == 0 { u64::MAX } else { a + (n - 1) };
    if lock {
        if s.locks.iter().any(|&(a, n)| a <= last(start_u, len) && start_u <= last(a, n)) {
            return -7;
        }
        s.locks.push((start_u, len));
    } else {
        if !s.locks.contains(&(start_u, len)) {
            return -7;
        }
        s.locks.retain(|&r| r != (start_u, len));
    }
    0
}

pub fn com_in_queue(_s: &Slot) -> i64 {
    0
}
