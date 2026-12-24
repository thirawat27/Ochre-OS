//! `ITIMER`: one timer for each process, which raises `SIGALRM`.
//!
//! A kernel thread sleeps until the first one is due, so that the clock interrupt has nothing
//! more to do. Everything is woken with no lock held.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::{Timer, sig};

use crate::hal::now_ns;
use crate::mm::user;
use crate::proc;
use crate::sched::WaitQueue;
use crate::sync::SpinLock;

/// A shorter interval would only keep the processor busy: signals of one kind do not add up.
const SHORTEST: u64 = 1_000_000;

/// When it goes off, and the time between that and the next.
static TIMERS: SpinLock<BTreeMap<u32, (u64, u64)>> = SpinLock::named("itimers", BTreeMap::new());
static CHANGED: AtomicBool = AtomicBool::new(false);
static WQ: WaitQueue = WaitQueue::new();

/// `ITIMER(new, old)`.
pub fn sys_itimer(new: usize, old: usize) -> Result<isize, isize> {
    let pid = proc::current_pid();
    let set: Option<Timer> = if new != 0 { Some(user::read_val(new)?) } else { None };
    let now = now_ns();
    let before = {
        let mut t = TIMERS.lock();
        let before = t.get(&pid).copied();
        match set {
            Some(Timer { value: 0, .. }) => {
                t.remove(&pid);
            }
            Some(s) => {
                let interval = if s.interval == 0 { 0 } else { s.interval.max(SHORTEST) };
                t.insert(pid, (now.saturating_add(s.value), interval));
            }
            None => {}
        }
        before
    };
    if set.is_some() {
        CHANGED.store(true, Ordering::Release);
        WQ.wake_all();
    }
    if old != 0 {
        // One that is due this moment has not gone off yet: not 0, which means that there is none.
        let was = before.map(|(at, interval)| Timer { value: at.saturating_sub(now).max(1), interval });
        user::write_val(old, &was.unwrap_or_default())?;
    }
    Ok(0)
}

pub fn process_exited(pid: u32) {
    TIMERS.lock().remove(&pid);
}

/// The thread.
pub fn main() {
    loop {
        let now = now_ns();
        let mut due = Vec::new();
        let next = {
            let mut t = TIMERS.lock();
            t.retain(|pid, (at, interval)| {
                if *at > now {
                    return true;
                }
                due.push(*pid);
                // Those that were missed are not made up for.
                *at = now.saturating_add(*interval - if *interval == 0 { 0 } else { (now - *at) % *interval });
                *interval != 0
            });
            t.values().map(|t| t.0).min()
        };
        for pid in due {
            if let Some(p) = proc::get(pid) {
                crate::signal::raise(&p, sig::ALRM);
            }
        }
        WQ.wait_until_timeout(next, || CHANGED.swap(false, Ordering::AcqRel));
    }
}
