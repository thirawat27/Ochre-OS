//! Virtual machines on processors with AMD's SVM.
//!
//! A [`Machine`] has memory of its own and one processor. Whatever it does that reaches outside
//! (ports, MSRs, memory it does not have, a failure it cannot handle) ends [`Machine::run`] with
//! an [`Exit`], and the kernel says what happens. Nothing starts one by itself: `vm=check` on the
//! kernel command line runs the check of [`check`], for the test suite.

mod check;
mod device;
mod iommu;
mod linux;
mod nested;
mod sound;
mod svm;
mod table;

pub use svm::{Exit, Machine};

/// Keeps the devices from the drivers of Ochre that the command line has for those of Linux:
/// `linux.pci=8086:10d3,10ec:8168`. Before the drivers start.
pub fn reserve(cmdline: &str) {
    let hex = |s: &str| u16::from_str_radix(s, 16).ok();
    let one = |s: &str| s.split_once(':').and_then(|(vendor, device)| Some((hex(vendor)?, hex(device)?)));
    if wants_linux(cmdline)
        && let Some(list) = cmdline.split_whitespace().find_map(|w| w.strip_prefix("linux.pci="))
    {
        crate::drivers::pci::reserve(list.split(',').filter_map(one).collect());
    }
}

fn wants_linux(cmdline: &str) -> bool {
    cmdline.split_whitespace().any(|w| w == "vm=linux")
}

/// Starts the machine with the drivers of Linux if the command line has `vm=linux`. The files of
/// the system are there.
pub fn start(cmdline: &str) {
    if wants_linux(cmdline) {
        linux::start(cmdline.split_whitespace().any(|w| w == "linux.check=fail"));
    }
}

/// Runs the check if the command line asks for it.
pub fn configure(cmdline: &str) {
    if cmdline.split_whitespace().any(|w| w == "vm=check") {
        match check::run() {
            Ok(()) => klog!("vm: check PASS"),
            Err(why) => klog!("vm: check FAIL: {}", why),
        }
    }
}
