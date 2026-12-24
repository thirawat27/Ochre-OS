//! How often something may happen, and how much may come.

use alloc::collections::VecDeque;

/// At most `most` times in `span` milliseconds.
#[derive(Clone, Debug)]
pub struct Limit {
    most: usize,
    span: u64,
    times: VecDeque<u64>,
}

impl Limit {
    pub const fn new(most: usize, span: u64) -> Limit {
        Limit { most, span, times: VecDeque::new() }
    }

    /// Whether it may happen at `now`. That does not count yet: see [`Limit::count`].
    pub fn allows(&mut self, now: u64) -> bool {
        while self.times.front().is_some_and(|t| now.saturating_sub(*t) >= self.span) {
            self.times.pop_front();
        }
        self.times.len() < self.most
    }

    /// It has happened.
    pub fn count(&mut self, now: u64) {
        if self.times.len() == self.most {
            self.times.pop_front();
        }
        self.times.push_back(now);
    }

    /// The last one that counted does not after all.
    pub fn undo(&mut self) {
        self.times.pop_back();
    }

    pub fn take(&mut self, now: u64) -> bool {
        let ok = self.allows(now);
        if ok {
            self.count(now);
        }
        ok
    }
}

/// What was offered and agreed to: so many files and folders, and so many bytes in them.
#[derive(Clone, Copy, Debug)]
pub struct Allowance {
    pub files: u32,
    pub bytes: u64,
}

impl Allowance {
    /// Whether one more with `size` bytes is within it.
    pub fn take(&mut self, size: u64) -> bool {
        let Some((files, bytes)) = self.files.checked_sub(1).zip(self.bytes.checked_sub(size)) else { return false };
        *self = Allowance { files, bytes };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_more_than_was_offered() {
        let mut a = Allowance { files: 3, bytes: 10 };
        assert!(a.take(4) && !a.take(7) && !a.take(u64::MAX) && a.take(6) && a.take(0) && !a.take(0));
    }

    #[test]
    fn so_often_and_no_more() {
        let mut l = Limit::new(3, 100);
        assert!(l.take(0) && l.take(10) && l.take(20) && !l.take(99));
        // What was refused does not count.
        assert!(l.take(100) && !l.take(100) && l.take(110));
        l.undo();
        assert!(l.take(110) && !l.take(110));
        for t in 0..1000 {
            l.count(t);
        }
        assert!(l.times.len() == 3 && !l.allows(1000) && l.allows(1200));
    }
}
