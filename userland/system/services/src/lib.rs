//! Services: programs that run without anybody at the screen.
//!
//! `services` is the manager. The kernel starts it as root at boot and again if it ends
//! (`kernel/src/services.rs`). `service` is the command that talks to it. How to write a service
//! file is in docs/SERVICES.md.

mod command;
mod control;
mod file;
mod log;
mod manager;
mod policy;

pub use command::{ask, main as service};
pub use manager::{kill_tree, main as services};
