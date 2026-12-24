//! The log of a kernel panic, kept over the restart.
//!
//! One small part of the memory is given to nobody ([`reserve`]). A panic writes the end of the
//! log there; a restart without a power cut leaves it, and the next start finds it if the memory
//! map is the same. Nothing says that it is so: what is found counts only if its sum is right.

use alloc::string::String;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::mm::frame::Region;
use crate::mm::p2v;
use crate::sync::SpinLock;

const SIZE: usize = 32 << 10;
const ALIGN: usize = 2 << 20;
/// Magic, sum, then what the sum is about: panics in a row, length of the log, time, uptime; log.
const MAGIC: &[u8; 16] = b"ochre panic log1";
const SUM: usize = MAGIC.len();
const HEAD: usize = SUM + 32;
const TEXT: usize = HEAD + 32;
/// A panic later than this after the start has nothing to do with the one before.
const GOOD_START_MS: u64 = 5 * 60 * 1000;

/// Physical address (0 = none).
static PLACE: AtomicUsize = AtomicUsize::new(0);
static IN_ROW: AtomicU32 = AtomicU32::new(0);
static FOUND: SpinLock<Option<Panic>> = SpinLock::named("kept", None);

pub struct Panic {
    pub in_row: u32,
    pub unix: u64,
    pub uptime_ms: u64,
    pub log: String,
}

/// Takes the place out of the middle of the largest region: firmware and boot loader use the ends.
/// Returns the rest of that region, to be added to the list.
pub fn reserve(regions: &mut [Region]) -> Option<Region> {
    let r = regions.iter_mut().max_by_key(|r| r.len)?;
    let place = (r.base + r.len / 2).next_multiple_of(ALIGN);
    let end = r.base + r.len;
    if r.len < 8 * ALIGN {
        return None;
    }
    PLACE.store(place, Ordering::Relaxed);
    r.len = place - r.base;
    Some(Region { base: place + SIZE, len: end - place - SIZE })
}

fn place() -> Option<&'static mut [u8]> {
    let pa = PLACE.load(Ordering::Relaxed);
    // SAFETY: only `load` (one CPU runs) and `save` (the others are halted) use it.
    (pa != 0).then(|| unsafe { core::slice::from_raw_parts_mut(p2v(pa) as *mut u8, SIZE) })
}

fn number(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(core::array::from_fn(|n| b[HEAD + i * 8 + n]))
}

/// At the start: is there something from before? It is found once.
pub fn load() {
    let Some(b) = place() else { return };
    let len = number(b, 1) as usize;
    if b[..SUM] == MAGIC[..] && len <= SIZE - TEXT && b[SUM..HEAD] == sha256::digest(&b[HEAD..TEXT + len]) {
        // Whoever starts again after the system stayed halted begins anew.
        let in_row = number(b, 0) as u32;
        IN_ROW.store(if in_row < crate::panic::MOST_IN_ROW { in_row } else { 0 }, Ordering::Relaxed);
        let log = String::from_utf8_lossy(&b[TEXT..TEXT + len]).into_owned();
        *FOUND.lock() = Some(Panic { in_row, unix: number(b, 2), uptime_ms: number(b, 3), log });
    }
    b[..SUM].fill(0);
    crate::arch::write_back(b);
}

/// Panics just before this start, one after another.
pub fn in_row() -> u32 {
    IN_ROW.load(Ordering::Relaxed)
}

pub fn take() -> Option<Panic> {
    FOUND.lock().take()
}

/// In a panic: keeps the end of the log. Returns how many panics there were in a row.
pub fn save() -> u32 {
    let ready = crate::time::ready();
    let uptime = if ready { crate::time::uptime_ms() } else { 0 };
    let in_row = if uptime < GOOD_START_MS { in_row() + 1 } else { 1 };
    let Some(b) = place() else { return in_row };
    let len = crate::log::read(&mut b[TEXT..]);
    for (i, v) in [in_row as u64, len as u64, crate::time::unix_time(), uptime].into_iter().enumerate() {
        b[HEAD + i * 8..HEAD + i * 8 + 8].copy_from_slice(&v.to_le_bytes());
    }
    let sum = sha256::digest(&b[HEAD..TEXT + len]);
    b[SUM..HEAD].copy_from_slice(&sum);
    b[..SUM].copy_from_slice(MAGIC);
    // Processors begin with empty caches.
    crate::arch::write_back(b);
    in_row
}
