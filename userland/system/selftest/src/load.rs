//! `selftest load SECONDS [MIB INTERRUPTS]`: what the system takes, in the log: memory of every process and of the
//! kernel, and for each second of that time the interrupts, the switches between threads and what
//! the window server drew. These are counts, which are the same on slow and on busy machines. With
//! two limits it also tells whether no more than that is in use, and interrupts in a second.

use alloc::format;
use alloc::string::String;

struct Counts {
    interrupts: u64,
    switches: u64,
    frames: u64,
    pixels: u64,
}

fn counts() -> Counts {
    let stat = rt::fs::read_to_string("/proc/stat").unwrap_or_default();
    let line = |name: &str| stat.lines().find_map(|l| l.strip_prefix(name)?.trim().parse().ok()).unwrap_or(0);
    let drawn = rt::win::wm_stats();
    Counts { interrupts: line("intr "), switches: line("ctxt "), frames: drawn.frames, pixels: drawn.pixels }
}

pub fn report(seconds: u64, limits: Option<(u64, u64)>) -> i32 {
    let mut ps = rt::proc::ps();
    ps.sort_by_key(|p| core::cmp::Reverse(p.mem_kb));
    let all: u64 = ps.iter().map(|p| p.mem_kb).sum();
    let each = ps.iter().fold(String::new(), |s, p| s + &format!(" {} {}", p.name(), p.mem_kb));
    let i = rt::sysinfo();
    let used = (i.total_mem - i.free_mem) >> 10;
    rt::log(&format!("load: {used} KiB in use, kernel heap {} KiB, processes {all} KiB:{each}", i.kernel_heap >> 10));
    let seconds = seconds.clamp(1, 120);
    let a = counts();
    rt::time::sleep_ms(1000 * seconds);
    let b = counts();
    let per = |a: u64, b: u64| (b - a) / seconds;
    rt::log(&format!(
        "load: each second {} interrupts, {} switches, {} frames, {} pixels",
        per(a.interrupts, b.interrupts),
        per(a.switches, b.switches),
        per(a.frames, b.frames),
        per(a.pixels, b.pixels)
    ));
    let Some((mib, interrupts)) = limits else { return 0 };
    let within = used <= mib << 10 && per(a.interrupts, b.interrupts) <= interrupts;
    rt::log(&format!("load: {} {mib} MiB and {interrupts} interrupts", if within { "within" } else { "MORE THAN" }));
    i32::from(!within)
}
