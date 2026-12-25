//! The runner as a part of another program: what that program supplies where the
//! runner would otherwise go to a desktop itself (feature `desktop`: winit, softbuffer,
//! arboard, crossterm). Everything has a stand-in, so a program that installs nothing
//! runs without a window and with a clipboard of its own.

use std::sync::OnceLock;

use crate::window::Host;

pub struct System {
    /// A window system for the program's window. `None`: there is no desktop.
    pub window: fn() -> Option<Box<dyn Host>>,
    /// The text on the clipboard.
    pub clip_get: fn() -> Vec<u8>,
    pub clip_set: fn(&[u8]),
    /// Whether standard stream 0, 1 or 2 is a terminal.
    pub is_terminal: fn(usize) -> bool,
    /// Whether standard input is a terminal, which then gives keys one at a time and
    /// without echo (`true`) or lines again (`false`).
    pub key_mode: fn(bool) -> bool,
    /// What is typed: waits so many milliseconds for it (`None`: forever). An empty
    /// answer: nothing came. `None`: nothing will come any more.
    pub typed: fn(Option<u64>) -> Option<Vec<u8>>,
    /// Runs a command line, or the shell itself without one, and returns its exit code
    /// (0 if it does not wait).
    pub shell: fn(Option<&[u8]>, crate::shell::Mode) -> i64,
    /// Bytes that can still be written on the disk of a folder (0: not known).
    pub free_space: fn(&std::path::Path) -> i64,
}

static SYSTEM: OnceLock<System> = OnceLock::new();

/// Call this before a program runs. Only the first call counts.
pub fn install(system: System) {
    let _ = SYSTEM.set(system);
}

pub(crate) fn system() -> Option<&'static System> {
    SYSTEM.get()
}
