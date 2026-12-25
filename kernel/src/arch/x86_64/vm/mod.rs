//! Virtual machines on processors with AMD's SVM.
//!
//! A [`Machine`] has memory of its own and one processor. Whatever it does that reaches outside
//! (ports, MSRs, memory it does not have, a failure it cannot handle) ends [`Machine::run`] with
//! an [`Exit`], and the kernel says what happens. Nothing starts one by itself: `vm=check` on the
//! kernel command line runs the check of [`check`], for the test suite.

mod check;
mod iommu;
mod linux;
mod nested;
mod svm;
mod table;

pub use svm::{Exit, Machine};

/// Starts the machine with the drivers of Linux if the command line has `vm=linux`. The files of
/// the system are there.
pub fn start(cmdline: &str) {
    if cmdline.split_whitespace().any(|w| w == "vm=linux") {
        linux::start();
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
