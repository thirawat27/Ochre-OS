//! `FILE_LOCK`: record locks of processes and locks of whole open files (`abi::lock`).
//!
//! The rules are in `libs/system/filelock`. A thread that waits holds nothing: it looks again
//! whenever a lock has gone. Locks go with the process ([`process_exited`]), with any descriptor
//! of the file that it closes ([`closed`]), and those of an open file with that ([`dropped`]).

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use abi::{FileLock, err, lock, open};
use filelock::{Error, Lock, Owner, Table};

use crate::fs::OpenFile;
use crate::mm::user;
use crate::proc::{self, FdObj, Process};
use crate::sched::WaitQueue;
use crate::sync::SpinLock;

static TABLE: SpinLock<Table> = SpinLock::named("file-locks", Table::new());
/// How often a lock has gone, for those that wait.
static GONE: AtomicU64 = AtomicU64::new(0);
static WAITING: WaitQueue = WaitQueue::new();
/// Locks taken and not known to be gone: closing a file is not slower while there are none.
static ANY: AtomicUsize = AtomicUsize::new(0);

fn gone() {
    GONE.fetch_add(1, Ordering::AcqRel);
    WAITING.wake_all();
}

/// Lets go of what `f` says, and wakes those who wait if that was something.
fn release(f: impl FnOnce(&mut Table) -> bool) {
    if ANY.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut t = TABLE.lock();
    let some = f(&mut t);
    if t.is_empty() {
        ANY.store(0, Ordering::Release);
    }
    drop(t);
    if some {
        gone();
    }
}

pub fn process_exited(pid: u32) {
    release(|t| t.release_all(Owner::Process(pid)));
}

/// `p` has closed a descriptor of `o`, perhaps not its only one (POSIX: the locks go anyway).
pub fn closed(p: &Process, o: &FdObj) {
    if let FdObj::File(f) = o
        && let Some(id) = f.inode.id()
    {
        release(|t| t.release(id, Owner::Process(p.pid)));
    }
}

/// The last descriptor of an open file is gone.
pub fn dropped(f: &OpenFile) {
    release(|t| t.release_all(Owner::OpenFile(core::ptr::from_ref(f) as usize)));
}

fn code(e: Error) -> isize {
    match e {
        Error::Taken => -err::EAGAIN,
        Error::Full => -err::ENOLCK,
        Error::Deadlock => -err::EDEADLK,
    }
}

/// `FILE_LOCK(fd, command, *mut FileLock)`.
pub fn sys_lock(fd: usize, command: usize, at: usize) -> Result<isize, isize> {
    let p = proc::current_process().ok_or(-err::ESRCH)?;
    let ask: FileLock = user::read_val(at)?;
    let FdObj::File(f) = p.get_fd(fd)? else { return Err(-err::EINVAL) };
    let file = f.inode.id().ok_or(-err::EINVAL)?;
    let whole = command & lock::WHOLE != 0;
    let command = command & !lock::WHOLE;
    let (start, end) = if whole { (0, u64::MAX) } else { (ask.start, if ask.end == 0 { u64::MAX } else { ask.end }) };
    if command > lock::GET || (whole && command == lock::GET) || ask.kind > lock::UNLOCK || start >= end {
        return Err(-err::EINVAL);
    }
    let owner = if whole { Owner::OpenFile(alloc::sync::Arc::as_ptr(&f) as usize) } else { Owner::Process(p.pid) };
    let want = Lock { file, owner, pid: p.pid, start, end, exclusive: ask.kind == lock::EXCLUSIVE };
    if command == lock::GET {
        let there = if ask.kind == lock::UNLOCK { None } else { TABLE.lock().in_the_way(&want) };
        let answer = match there {
            Some(l) => FileLock {
                start: l.start,
                end: if l.end == u64::MAX { 0 } else { l.end },
                kind: if l.exclusive { lock::EXCLUSIVE } else { lock::SHARED },
                pid: l.pid,
            },
            None => FileLock { kind: lock::UNLOCK, ..ask },
        };
        user::write_val(at, &answer)?;
        return Ok(0);
    }
    if ask.kind == lock::UNLOCK {
        TABLE.lock().unlock(&want).map_err(code)?;
        gone();
        return Ok(0);
    }
    let needs = if want.exclusive { open::WRITE } else { open::READ };
    if !whole && f.flags & needs == 0 {
        return Err(-err::EBADF);
    }
    take(want, command == lock::SET_WAIT)?;
    // Another thread may have closed the file meanwhile, and nobody would let go of the lock.
    if !matches!(p.get_fd(fd), Ok(FdObj::File(now)) if alloc::sync::Arc::ptr_eq(&now, &f)) {
        release(|t| t.release(file, owner));
        return Err(-err::EBADF);
    }
    Ok(0)
}

fn take(want: Lock, wait: bool) -> Result<(), isize> {
    loop {
        let (number, seen) = {
            let mut t = TABLE.lock();
            // First: who lets go looks at it with the table locked.
            ANY.store(1, Ordering::Release);
            match t.set(want) {
                Ok(()) => {
                    drop(t);
                    // It may have replaced one that kept others from reading.
                    gone();
                    return Ok(());
                }
                Err(Error::Taken) if wait => (t.wait(want).map_err(code)?, GONE.load(Ordering::Acquire)),
                Err(e) => return Err(code(e)),
            }
        };
        let changed = || GONE.load(Ordering::Acquire) != seen;
        let woke = WAITING.wait_until_timeout(None, || changed() || crate::signal::deliverable());
        TABLE.lock().done(number);
        if !woke || crate::signal::deliverable() {
            return Err(-err::EINTR);
        }
    }
}
