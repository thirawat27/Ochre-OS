//! Kernel panic handling: blue screen, register dump, backtrace, and a new start after a while.
//!
//! What was on the log goes to a part of the memory that nothing else uses and that a restart
//! leaves alone ([`crate::kept`]); the next start writes it to `/home/logs`. After
//! [`MOST_IN_ROW`] panics in a row the system stays halted.
//!
//! Words of the kernel command line: `restart=off` never restarts. For the test suite only,
//! `fail=once`, `fail=always` and `fail=hang` make the kernel fail on purpose.

use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::hal::{self, Arch, Ipi, IrqController, Platform, TrapFrame};

/// After so many the system stays halted.
pub const MOST_IN_ROW: u32 = 3;
const RESTART_AFTER_S: u64 = 10;

/// CPU id + 1 of the CPU that panicked first (0 = none).
static PANICKING: AtomicUsize = AtomicUsize::new(0);
static NESTED: AtomicBool = AtomicBool::new(false);
static RESTART: AtomicBool = AtomicBool::new(true);

pub fn configure(cmdline: &str) {
    RESTART.store(!cmdline.split_whitespace().any(|w| w == "restart=off"), Ordering::Relaxed);
}

fn begin() {
    hal::irq_disable();
    let me = hal::cpu_id() + 1;
    if let Err(first) = PANICKING.compare_exchange(0, me, Ordering::SeqCst, Ordering::SeqCst) {
        // Another CPU is at it, or this one failed while it was reporting: then only the restart
        // is left, and if that fails too, nothing.
        if first != me || NESTED.swap(true, Ordering::SeqCst) {
            hal::halt_forever();
        }
        unsafe { crate::log::force_unlock() };
        finish();
    }
    if crate::percpu::online_count() > 1 {
        <Arch as IrqController>::send_ipi_all_others(Ipi::Halt);
    }
    unsafe { crate::log::force_unlock() };
    crate::wm::panic_takeover();
    crate::textmode::free_serial();
    crate::log::CONSOLE_ECHO.store(true, Ordering::Relaxed);
    crate::console::panic_screen();
    kprintln!("*** OCHRE KERNEL PANIC on CPU {} ***", hal::cpu_id());
    if let Some(t) = crate::sched::current() {
        kprintln!("thread '{}' (tid {})", t.name, t.tid);
    }
}

fn backtrace(fp: usize) {
    kprintln!("Backtrace:");
    crate::arch::backtrace(fp, |ret| kprintln!("  {:#018x}", ret));
}

/// Keeps the log for the next start, which follows by itself if that can help.
fn finish() -> ! {
    let in_row = crate::kept::save();
    kprintln!("\n`ochre trace` tells the lines of the addresses, `ochre debug` attaches GDB.");
    // Without a clock it failed so early that it would only fail again.
    if !RESTART.load(Ordering::Relaxed) || in_row >= MOST_IN_ROW || !crate::time::ready() {
        kprintln!("The system has been halted ({} in a row).", in_row);
        hal::halt_forever();
    }
    kprintln!("The system restarts in {} seconds ({} in a row).", RESTART_AFTER_S, in_row);
    let start = hal::now_ns();
    while hal::now_ns() - start < RESTART_AFTER_S * 1_000_000_000 {
        core::hint::spin_loop();
    }
    <Arch as Platform>::reboot()
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    begin();
    kprintln!("{}", info.message());
    if let Some(l) = info.location() {
        kprintln!("at {}:{}", l.file(), l.line());
    }
    backtrace(crate::arch::current_fp());
    finish()
}

/// Unhandled CPU exception in kernel mode.
pub fn kernel_fault(what: &str, info: usize, f: &TrapFrame) -> ! {
    begin();
    kprintln!("{} (info {:#x})", what, info);
    crate::arch::dump_frame(f);
    backtrace(crate::arch::frame_fp(f));
    finish()
}

/// Fails on purpose if the command line asks for it.
pub fn test() {
    let words = crate::cmdline();
    let after_one = crate::kept::in_row() > 0;
    for w in words.split_whitespace() {
        match w {
            "fail=once" if !after_one => panic!("panic asked for on the command line"),
            "fail=always" => panic!("panic asked for on the command line"),
            // One CPU stops doing anything: the others have to notice.
            "fail=hang" if !after_one => {
                klog!("panic: cpu {} hangs from now on", hal::cpu_id());
                hal::irq_disable();
                loop {
                    core::hint::spin_loop();
                }
            }
            _ => {}
        }
    }
}
