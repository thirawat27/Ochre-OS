//! A self-contained exFAT filesystem library for `no_std` kernels, written
//! from Microsoft's published "exFAT file system specification" (revision
//! 1.00). USB sticks and SD cards of 64 GB and more use it.
//!
//! * Mounting, reading and writing volumes with sectors of 512 to 4096 bytes
//!   and clusters of up to 32 MB, and formatting new ones ([`format`]).
//! * Files in one piece need no cluster chain and get none as long as the
//!   clusters after them are free; files that were made longer without being
//!   written read as zeros from there on.
//! * Entries of other systems that this library does not know stay as they
//!   are, and go with the file they belong to.
//! * [`ExFat::check`] looks through a volume that was not unmounted cleanly
//!   and repairs its map of free clusters.
//! * Everything read from the volume is checked: damage gives
//!   [`Error::Corrupt`], never a panic or an endless loop.
//!
//! TexFAT volumes (with two FATs) are not supported. LBA 0 of the
//! [`BlockDev`] is the boot sector of the volume.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;

mod check;
mod dir;
mod entry;
mod format;
mod fs;

pub use fat::{BlockDev, DirEntryInfo, Error, Meta, Node, SECTOR_SIZE};
pub use format::format;
pub use fs::ExFat;

/// Largest size of a directory in bytes.
const MAX_DIR: u64 = 256 << 20;

fn rd16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn rd32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn rd64(b: &[u8], at: usize) -> u64 {
    u64::from(rd32(b, at)) | u64::from(rd32(b, at + 4)) << 32
}

/// The checksum of the boot region and of the up-case table: `sum` is that of
/// what came before.
fn checksum32(sum: u32, bytes: impl IntoIterator<Item = u8>) -> u32 {
    bytes.into_iter().fold(sum, |s, b| s.rotate_right(1).wrapping_add(u32::from(b)))
}

/// The same with 16 bits, for entry sets and the hashes of names.
fn checksum16(bytes: impl IntoIterator<Item = u8>) -> u16 {
    bytes.into_iter().fold(0, |s: u16, b| s.rotate_right(1).wrapping_add(u16::from(b)))
}
