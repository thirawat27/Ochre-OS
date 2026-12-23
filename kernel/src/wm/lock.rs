//! Whether the screen is locked, and the check of the password.
//!
//! The lock screen itself is a window of the desktop program. While locked
//! the window server shows and reaches only that window, also when the
//! desktop has crashed and there is none. The password is checked on a
//! kernel thread (the check takes PBKDF2 time and waits a second after a
//! wrong password, which the window server must not spend). An account
//! without a password unlocks with an empty one.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8, Ordering};

/// Result of the last check: 0 none pending, 1 checking, 2 right, 3 wrong.
static RESULT: AtomicU8 = AtomicU8::new(0);

pub struct Lock {
    pub uid: u32,
    pub tries: u32,
}

impl Lock {
    pub fn new(uid: u32) -> Lock {
        RESULT.store(0, Ordering::Release);
        Lock { uid, tries: 0 }
    }

    /// Start a check; false while another one is running.
    pub fn check(&mut self, password: Vec<u8>) -> bool {
        if RESULT.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return false;
        }
        let uid = self.uid;
        crate::sched::spawn_kernel("unlock", move || {
            let ok = password.len() <= abi::user::MAX_PASSWORD && crate::users::check_password(uid, &password);
            RESULT.store(if ok { 2 } else { 3 }, Ordering::Release);
            super::wake();
        });
        true
    }

    /// The answer of a check that has just finished.
    pub fn answer(&mut self) -> Option<bool> {
        let r = RESULT.load(Ordering::Acquire);
        if r < 2 {
            return None;
        }
        RESULT.store(0, Ordering::Release);
        self.tries += (r == 3) as u32;
        Some(r == 2)
    }
}
