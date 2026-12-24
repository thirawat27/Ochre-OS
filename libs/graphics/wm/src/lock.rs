//! Whether the screen is locked, and the check of the password.
//!
//! The lock screen itself is a window of the desktop program. While locked
//! the window server shows and reaches only that window, also when the
//! desktop has crashed and there is none. The system checks the password
//! ([`Host::check_password`]) while the window server goes on. An account
//! without a password unlocks with an empty one.

use super::*;

pub struct Lock {
    pub uid: u32,
    tries: u32,
    /// A check is on its way, or its answer waits.
    is_checking: bool,
    answer: Option<bool>,
}

impl Lock {
    fn new(uid: u32) -> Lock {
        Lock { uid, tries: 0, is_checking: false, answer: None }
    }

    /// Begins a check; false while another one is running.
    pub fn begin(&mut self) -> bool {
        !core::mem::replace(&mut self.is_checking, true)
    }

    /// The answer of a check that has just finished.
    fn answer(&mut self) -> Option<bool> {
        let right = self.answer.take()?;
        self.is_checking = false;
        self.tries += !right as u32;
        Some(right)
    }
}

impl<H: Host> Wm<H> {
    /// Lock the screen when nobody has used it for as long as the settings say.
    pub(crate) fn lock_when_idle(&mut self, now: u64) {
        let minutes = self.host.setting(abi::config::LOCK_AFTER) as u64;
        if minutes == 0 || self.lock.is_some() || self.desktop().is_none() {
            return;
        }
        if now.saturating_sub(self.last_input) >= minutes * 60_000_000_000 {
            log!(self.host, "wm: idle for {} min", minutes);
            self.lock_screen();
        }
    }

    /// Lock the screen over the running session.
    pub(crate) fn lock_screen(&mut self) {
        if self.lock.is_some() {
            return;
        }
        self.close_popups_except(None);
        if self.switching {
            self.switch(0);
        }
        (self.drag, self.pressed) = (None, None);
        self.end_carry();
        self.capture = None;
        self.gui_alone = false;
        let uid = self.desktop().and_then(|d| self.host.user_of(d.pid)).unwrap_or(abi::user::DEFAULT_UID);
        self.lock = Some(Lock::new(uid));
        // The window with the keyboard does not see the keys typed now.
        self.set_focus(None);
        self.announce_lock();
        log!(self.host, "wm: locked");
        self.damage_all();
    }

    /// Have the desktop show the lock screen, once it is known whether the account has a password.
    pub(crate) fn announce_lock(&self) {
        if let Some(l) = &self.lock {
            self.host.look_for_password(l.uid);
        }
    }

    /// Whether the account of a locked screen has a password ([`Host::look_for_password`]).
    pub fn lock_info(&self, has_password: bool) {
        if self.lock.is_some() {
            self.tell_desktop(Event { kind: ev::LOCKED, code: 1, x: has_password as i32, ..Default::default() });
        }
    }

    /// Whether the password was right ([`Host::check_password`]).
    pub fn password_checked(&mut self, right: bool) {
        if let Some(l) = self.lock.as_mut().filter(|l| l.is_checking) {
            l.answer = Some(right);
        }
    }

    /// The answer of a password check.
    pub(crate) fn tick_lock(&mut self) {
        let Some(l) = self.lock.as_mut() else { return };
        let Some(right) = l.answer() else { return };
        if right {
            log!(self.host, "wm: unlocked (after {} wrong tries)", l.tries);
            self.lock = None;
            let next = self.windows.iter().rev().find(|w| !w.minimized && w.flags & (win::DESKTOP | win::NO_FOCUS | win::LOCK) == 0).map(|w| w.id);
            self.set_focus(next);
            self.damage_all();
        }
        self.tell_desktop(Event { kind: ev::LOCKED, code: if right { 0 } else { 2 }, ..Default::default() });
    }
}
