//! The only program of the machine that has the drivers of Linux. What it says goes through the log
//! of its kernel to that of Ochre.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::time::{Duration, Instant};

/// As a warning, so that a quiet kernel shows it.
fn say(log: &mut File, text: &str) {
    let _ = log.write_all(format!("<4>init: {text}\n").as_bytes());
}

fn main() {
    // `devtmpfs` is mounted by the kernel only for a real root.
    let _ = std::fs::create_dir_all("/dev");
    mount("devtmpfs", "/dev");
    mount("proc", "/proc");
    mount("sysfs", "/sys");
    let Ok(mut log) = OpenOptions::new().write(true).open("/dev/kmsg") else { return };
    let version = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    say(&mut log, &format!("Linux {} is up", version.trim()));
    let start = Instant::now();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
    }
    say(&mut log, &format!("20 times 10 ms are {} ms", start.elapsed().as_millis()));
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn mount(kind: &str, at: &str) {
    unsafe extern "C" {
        fn mount(from: *const i8, at: *const i8, kind: *const i8, flags: u64, data: *const u8) -> i32;
    }
    let _ = std::fs::create_dir_all(at);
    let text = |s: &str| std::ffi::CString::new(s).unwrap_or_default();
    let (kind, at) = (text(kind), text(at));
    // SAFETY: three texts that end with 0, which live until the end of the call.
    unsafe { mount(kind.as_ptr(), at.as_ptr(), kind.as_ptr(), 0, std::ptr::null()) };
}
