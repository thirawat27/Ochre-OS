//! The table of file locks, as POSIX describes them for `fcntl`, and locks of whole files.
//!
//! It only decides: who may have a lock, what is left of an older one, and whether waiting would
//! never end. The kernel calls it with a spin lock held, so it never waits and is bounded.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;

/// Most locks at a time, of all processes and of one.
pub const MAX_LOCKS: usize = 2048;
pub const MAX_OF_ONE: usize = 256;
/// Most threads that wait at a time, of all processes and of one.
pub const MAX_WAITING: usize = 128;
pub const MAX_WAITING_OF_ONE: usize = 16;

/// A file: its file system, and its number there.
pub type File = (u64, u64);

/// Who a lock belongs to. Locks of the two kinds do not see each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Process(u32),
    /// An open file, by a number that no other has at the same time.
    OpenFile(usize),
}

/// A lock on the bytes `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lock {
    pub file: File,
    pub owner: Owner,
    /// The process that took it, whose share of the table it uses.
    pub pid: u32,
    pub start: u64,
    pub end: u64,
    pub exclusive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Somebody else has a lock that is in the way.
    Taken,
    /// There is no room for another one.
    Full,
    /// Those in the way wait for this owner.
    Deadlock,
}

impl Lock {
    fn blocks(&self, want: &Lock) -> bool {
        self.file == want.file
            && self.owner != want.owner
            && matches!(self.owner, Owner::Process(_)) == matches!(want.owner, Owner::Process(_))
            && (self.exclusive || want.exclusive)
            && self.start < want.end
            && want.start < self.end
    }
}

pub struct Table {
    locks: Vec<Lock>,
    waiting: Vec<(u64, Lock)>,
    next: u64,
}

impl Table {
    pub const fn new() -> Table {
        Table { locks: Vec::new(), waiting: Vec::new(), next: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.locks.is_empty()
    }

    /// A lock that keeps `want` from being taken.
    pub fn in_the_way(&self, want: &Lock) -> Option<Lock> {
        self.locks.iter().filter(|l| l.blocks(want)).min_by_key(|l| l.start).copied()
    }

    /// Takes `want` instead of what its owner has on these bytes.
    pub fn set(&mut self, want: Lock) -> Result<(), Error> {
        if self.in_the_way(&want).is_some() {
            return Err(Error::Taken);
        }
        self.replace(&want, true)
    }

    /// Lets go of the owner's locks on the bytes of `at`. To take the middle out of a lock needs
    /// room for one more.
    pub fn unlock(&mut self, at: &Lock) -> Result<(), Error> {
        self.replace(at, false)
    }

    fn replace(&mut self, new: &Lock, take: bool) -> Result<(), Error> {
        let mut new = *new;
        let own = |l: &Lock| l.file == new.file && l.owner == new.owner;
        // Its own locks of the same kind that touch the new one become part of it.
        let joined = |l: &Lock, n: &Lock| take && own(l) && l.exclusive == n.exclusive && l.start <= n.end && n.start <= l.end;
        // They do not overlap, so that one look at each is enough.
        let (mut start, mut end) = (new.start, new.end);
        for l in self.locks.iter().filter(|l| joined(l, &new)) {
            start = start.min(l.start);
            end = end.max(l.end);
        }
        let cut = |l: &Lock| own(l) && !joined(l, &new) && l.start < new.end && new.start < l.end;
        let mut rest: Vec<Lock> = Vec::new();
        for l in self.locks.iter().filter(|l| cut(l)) {
            if l.start < new.start {
                rest.push(Lock { end: new.start, ..*l });
            }
            if l.end > new.end {
                rest.push(Lock { start: new.end, ..*l });
            }
        }
        let gone = |l: &Lock| joined(l, &new) || cut(l);
        let more = rest.len() + take as usize;
        let less = self.locks.iter().filter(|l| gone(l)).count();
        let of_one = self.locks.iter().filter(|l| l.pid == new.pid).count();
        if more > less && (self.locks.len() + more - less > MAX_LOCKS || of_one + more - less > MAX_OF_ONE) {
            return Err(Error::Full);
        }
        self.locks.retain(|l| !gone(l));
        (new.start, new.end) = (start, end);
        self.locks.append(&mut rest);
        if take {
            self.locks.push(new);
        }
        Ok(())
    }

    /// Lets go of all that `owner` has on `file`. Whether there was something.
    pub fn release(&mut self, file: File, owner: Owner) -> bool {
        let before = self.locks.len();
        self.locks.retain(|l| l.file != file || l.owner != owner);
        before != self.locks.len()
    }

    /// The same for all files.
    pub fn release_all(&mut self, owner: Owner) -> bool {
        let before = self.locks.len();
        self.locks.retain(|l| l.owner != owner);
        before != self.locks.len()
    }

    /// Notes that a thread waits for `want`, unless that could never end. The number is for
    /// [`done`](Table::done).
    pub fn wait(&mut self, want: Lock) -> Result<u64, Error> {
        if self.waiting.len() >= MAX_WAITING || self.waiting.iter().filter(|w| w.1.pid == want.pid).count() >= MAX_WAITING_OF_ONE {
            return Err(Error::Full);
        }
        if self.is_circle(&want) {
            return Err(Error::Deadlock);
        }
        self.next += 1;
        self.waiting.push((self.next, want));
        Ok(self.next)
    }

    pub fn done(&mut self, number: u64) {
        self.waiting.retain(|w| w.0 != number);
    }

    /// Whether one of those that `want` has to wait for waits, over however many others, for the
    /// owner of `want`.
    fn is_circle(&self, want: &Lock) -> bool {
        let mut seen = [false; MAX_WAITING];
        let mut todo: Vec<Lock> = Vec::new();
        todo.push(*want);
        while let Some(w) = todo.pop() {
            for l in self.locks.iter().filter(|l| l.blocks(&w)) {
                if l.owner == want.owner {
                    return true;
                }
                for (i, (_, next)) in self.waiting.iter().enumerate() {
                    if next.owner == l.owner && !seen[i] {
                        seen[i] = true;
                        todo.push(*next);
                    }
                }
            }
        }
        false
    }
}

impl Default for Table {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const F: File = (1, 7);

    fn lock(pid: u32, start: u64, end: u64, exclusive: bool) -> Lock {
        Lock { file: F, owner: Owner::Process(pid), pid, start, end, exclusive }
    }

    /// What `pid` has, in order: start, end, exclusive.
    fn of(t: &Table, pid: u32) -> Vec<(u64, u64, bool)> {
        let mut v: Vec<_> = t.locks.iter().filter(|l| l.pid == pid).map(|l| (l.start, l.end, l.exclusive)).collect();
        v.sort();
        v
    }

    #[test]
    fn readers_share_and_a_writer_is_alone() {
        let mut t = Table::new();
        t.set(lock(1, 0, 10, false)).unwrap();
        t.set(lock(2, 5, 15, false)).unwrap();
        assert_eq!(t.set(lock(3, 9, 11, true)), Err(Error::Taken));
        assert_eq!(t.in_the_way(&lock(3, 0, u64::MAX, true)), Some(lock(1, 0, 10, false)));
        // Beside them, and in another file.
        t.set(lock(3, 15, 16, true)).unwrap();
        t.set(Lock { file: (1, 8), ..lock(3, 0, 5, true) }).unwrap();
        // Its own lock is not in the way of a process, that of the other one is.
        assert_eq!(t.set(lock(1, 0, 10, true)), Err(Error::Taken));
        t.set(lock(1, 0, 5, true)).unwrap();
        assert_eq!(of(&t, 1), [(0, 5, true), (5, 10, false)]);
    }

    #[test]
    fn a_new_lock_replaces_joins_and_splits() {
        let mut t = Table::new();
        t.set(lock(1, 0, 100, false)).unwrap();
        t.set(lock(1, 40, 60, true)).unwrap();
        assert_eq!(of(&t, 1), [(0, 40, false), (40, 60, true), (60, 100, false)]);
        t.unlock(&lock(1, 50, 70, false)).unwrap();
        assert_eq!(of(&t, 1), [(0, 40, false), (40, 50, true), (70, 100, false)]);
        // Neighbours become one.
        t.set(lock(1, 40, 70, false)).unwrap();
        assert_eq!(of(&t, 1), [(0, 100, false)]);
        t.unlock(&lock(1, 0, u64::MAX, false)).unwrap();
        assert!(t.is_empty());
    }

    /// Every step against a map of single bytes.
    #[test]
    fn like_a_map_of_bytes() {
        let mut t = Table::new();
        let mut map = vec![[0u8; 32]; 3];
        let mut seed = 12345u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for _ in 0..20_000 {
            let (pid, start) = (random(3), random(31) as u64);
            let end = start + 1 + random(32 - start as u32) as u64;
            let kind = random(3) as u8;
            let at = lock(pid, start, end, kind == 2);
            let range = start as usize..end as usize;
            let blocked = kind != 0 && (0..3).any(|o| o != pid && map[o as usize][range.clone()].iter().any(|&b| b != 0 && (b == 2 || kind == 2)));
            let r = if kind == 0 { t.unlock(&at) } else { t.set(at) };
            assert_eq!(r, if blocked { Err(Error::Taken) } else { Ok(()) });
            if !blocked {
                map[pid as usize][range].fill(kind);
            }
            for p in 0..3 {
                let mut got = [0u8; 32];
                for (s, e, x) in of(&t, p) {
                    assert!(got[s as usize..e as usize].iter().all(|&b| b == 0), "two locks on one byte");
                    got[s as usize..e as usize].fill(1 + x as u8);
                }
                assert_eq!(got, map[p as usize]);
            }
        }
    }

    #[test]
    fn circles_are_found() {
        let mut t = Table::new();
        for pid in 1..=4 {
            t.set(lock(pid, pid as u64, pid as u64 + 1, true)).unwrap();
        }
        let first = t.wait(lock(1, 2, 3, true)).unwrap();
        t.wait(lock(2, 3, 4, true)).unwrap();
        // 3 waits for nobody of them.
        t.wait(lock(3, 4, 5, false)).unwrap();
        assert_eq!(t.wait(lock(4, 1, 2, true)), Err(Error::Deadlock));
        assert_eq!(t.wait(lock(3, 1, 2, true)), Err(Error::Deadlock));
        // One gave up.
        t.done(first);
        t.wait(lock(4, 1, 2, true)).unwrap();
    }

    #[test]
    fn locks_of_open_files_are_apart() {
        let mut t = Table::new();
        let whole = |n: usize, exclusive| Lock { owner: Owner::OpenFile(n), ..lock(1, 0, u64::MAX, exclusive) };
        t.set(whole(10, true)).unwrap();
        assert_eq!(t.set(whole(11, false)), Err(Error::Taken));
        t.set(lock(2, 0, 5, true)).unwrap();
        // The process that ends keeps the lock of the file that somebody else has open.
        assert!(!t.release_all(Owner::Process(1)));
        assert!(t.release(F, Owner::OpenFile(10)));
        t.set(whole(11, false)).unwrap();
        assert!(t.release_all(Owner::Process(2)) && !t.release(F, Owner::Process(2)));
    }

    #[test]
    fn it_is_bounded() {
        let mut t = Table::new();
        for i in 0..MAX_OF_ONE as u64 {
            t.set(lock(1, i * 10, i * 10 + 5, true)).unwrap();
        }
        assert_eq!(t.set(lock(1, 5000, 5001, false)), Err(Error::Full));
        assert_eq!(t.unlock(&lock(1, 1, 2, true)), Err(Error::Full));
        assert_eq!(of(&t, 1).len(), MAX_OF_ONE);
        // Replacing and letting go always work, and others have their share.
        t.set(lock(1, 0, 15, true)).unwrap();
        t.unlock(&lock(1, 0, 3, true)).unwrap();
        t.set(lock(2, 5000, 5001, false)).unwrap();
        for i in 0..MAX_WAITING {
            assert_eq!(t.waiting.len(), i);
            t.wait(lock(i as u32 / 16 + 10, 0, u64::MAX, false)).unwrap();
        }
        assert_eq!(t.wait(lock(9, 0, 1, false)), Err(Error::Full));
        // One of 16 of the same process gives its place up; the others have no use for it.
        t.done(1);
        t.done(127);
        t.wait(lock(10, 0, 1, false)).unwrap();
        assert_eq!(t.wait(lock(10, 0, 1, false)), Err(Error::Full));
    }
}
