//! Keeps the service manager running (`userland/system/services`), which starts and watches the
//! services. A manager that crashes is started again and told the pid of the one before it, so that
//! it ends the services that were left alone. Before the power goes off it ends them all.

use alloc::string::ToString;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::{fs, proc, recovery, sched, users};

const PROGRAM: &str = "/sys/apps/services";
/// So many times in a row the manager may end right after its start.
const MOST_FAILED: u32 = 5;
/// It gives services less than this to end.
const STOP_MS: u64 = 8_000;

/// The manager that runs now, or 0.
static PID: AtomicU32 = AtomicU32::new(0);
static OFF: AtomicBool = AtomicBool::new(false);

pub fn start() {
    // Disks are repaired and installed with nothing else at work.
    if !recovery::active() && !recovery::install_mode() && fs::stat(PROGRAM).is_ok() {
        sched::spawn_kernel("services", keep);
    }
}

fn keep() {
    let mut failed = 0;
    let mut args = alloc::vec::Vec::new();
    while failed < MOST_FAILED && !OFF.load(Ordering::Acquire) {
        let began = crate::hal::now_ns();
        let opts = proc::SpawnOpts { cred: Some(users::Cred::ROOT), ..Default::default() };
        match proc::spawn_ex(PROGRAM, &args, 0, opts) {
            Ok(pid) => {
                PID.store(pid, Ordering::Release);
                let code = proc::wait(pid, None);
                PID.store(0, Ordering::Release);
                klog!("init: services exited ({:?})", code);
                args = alloc::vec![pid.to_string()];
            }
            Err(e) => klog!("init: cannot start the services: {}", abi::err::name(e)),
        }
        failed = if crate::hal::now_ns() - began < 5_000_000_000 { failed + 1 } else { 0 };
        sched::sleep_ms(500);
    }
    if !OFF.load(Ordering::Acquire) {
        klog!("init: the service manager does not work");
    }
}

/// Ends the services, before the disks are closed.
pub fn stop() {
    OFF.store(true, Ordering::Release);
    let pid = PID.load(Ordering::Acquire);
    if pid != 0 && crate::signal::send(pid, abi::sig::TERM).is_ok() && proc::wait(pid, Some(STOP_MS)).is_err() {
        klog!("services: did not end in time");
    }
}
