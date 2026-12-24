//! virtio-scsi disk controller (VIRTIO 1.2, 5.6): what cloud servers and virtual machine hosts
//! often give instead of virtio-blk. Every disk behind it becomes a block device `sc<letter>`.
//!
//! One command at a time goes through the first request queue. Disks are looked for once, at boot;
//! those with sectors of another size than 512 bytes are left out.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::{DmaBuf, IrqSignal, Transport, Virtqueue};
use crate::drivers::block::{self, BlockDevice};
use crate::drivers::pci::PciDevice;
use crate::sched::Mutex;

/// The control queue and the event queue come before it.
const REQUEST_QUEUE: u16 = 2;
/// Sizes of a command and of the sense data that the device begins with.
const CDB: usize = 32;
const SENSE: usize = 96;
/// LUN, tag, three bytes and the command.
const REQUEST: usize = 19 + CDB;
/// Lengths of the sense data and of what was not moved, a qualifier, status, response; sense data.
const ANSWER: usize = 12 + SENSE;
/// Where the answer is in the buffer of the request.
const ANSWER_AT: usize = 128;
const MAX_XFER: usize = 128 * 1024;
const TIMEOUT_MS: u64 = 20_000;

static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Which way the data of a command goes.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Read,
    Write,
}

#[derive(Debug, PartialEq)]
enum Error {
    /// There is no such target or unit.
    Absent,
    /// The command failed: sense key and additional code.
    Failed(u8, u8),
    /// The device does not answer. Its buffers cannot be used again.
    Broken,
}

struct Inner {
    q: Virtqueue,
    req: DmaBuf,
    data: DmaBuf,
    broken: bool,
}

struct Controller {
    _t: Transport,
    inner: Mutex<Inner>,
    sig: &'static IrqSignal,
    has_irq: bool,
    /// The most bytes in a command.
    most: usize,
}

unsafe impl Send for Controller {}
unsafe impl Sync for Controller {}

impl Controller {
    /// Runs a command once, with `len` bytes in `inner.data`. Returns how many were moved.
    fn once(&self, inner: &mut Inner, unit: (u8, u16), cdb: &[u8], len: usize, way: Way) -> Result<usize, Error> {
        if inner.broken {
            return Err(Error::Broken);
        }
        let req = inner.req.as_mut_slice();
        req[..ANSWER_AT + ANSWER].fill(0);
        // One level of units, with flat addresses.
        req[..4].copy_from_slice(&[1, unit.0, 0x40 | (unit.1 >> 8) as u8, unit.1 as u8]);
        req[19..19 + cdb.len()].copy_from_slice(cdb);
        // The response is none of those that the device may write.
        req[ANSWER_AT + 11] = 0xff;
        let head = (inner.req.pa, REQUEST, false);
        let answer = (inner.req.pa + ANSWER_AT, ANSWER, true);
        let data = (inner.data.pa, len, way == Way::Read);
        let sent = match way {
            _ if len == 0 => inner.q.add(&[head, answer]),
            Way::Read => inner.q.add(&[head, answer, data]),
            Way::Write => inner.q.add(&[head, data, answer]),
        };
        sent.ok_or(Error::Broken)?;
        inner.q.kick();
        let q = &inner.q;
        if !self.sig.wait(self.has_irq, TIMEOUT_MS, || q.has_used()) {
            klog!("virtio-scsi: target {}: command {:#04x} timed out", unit.0, cdb[0]);
            inner.broken = true;
            return Err(Error::Broken);
        }
        while inner.q.pop_used().is_some() {}
        let a = &inner.req.as_slice()[ANSWER_AT..ANSWER_AT + ANSWER];
        let left = u32::from_le_bytes([a[4], a[5], a[6], a[7]]) as usize;
        match (a[11], a[10]) {
            (0, 0) => Ok(len.saturating_sub(left)),
            // Bad target.
            (3, _) => Err(Error::Absent),
            (0, _) => Err(Error::Failed(a[12 + 2] & 0xf, a[12 + 12])),
            (r, _) => Err(Error::Failed(0, r)),
        }
    }

    /// Runs a command. A unit may refuse the first ones after a reset (unit attention).
    fn command(&self, inner: &mut Inner, unit: (u8, u16), cdb: &[u8], len: usize, way: Way) -> Result<usize, Error> {
        let mut r = self.once(inner, unit, cdb, len, way);
        for _ in 0..3 {
            if !matches!(r, Err(Error::Failed(..))) {
                break;
            }
            r = self.once(inner, unit, cdb, len, way);
        }
        r
    }

    /// The units of a target, 0 if it does not tell.
    fn units(&self, inner: &mut Inner, target: u8) -> Vec<u16> {
        const LIST: usize = 8 + 64 * 8;
        let mut cdb = [0u8; 12];
        cdb[0] = 0xa0;
        cdb[6..10].copy_from_slice(&(LIST as u32).to_be_bytes());
        let Ok(n) = self.command(inner, (target, 0), &cdb, LIST, Way::Read) else { return alloc::vec![0] };
        let d = &inner.data.as_slice()[..n.min(LIST)];
        let told = if n >= 8 { u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as usize } else { 0 };
        let list = d.get(8..).unwrap_or_default();
        list[..told.min(list.len())].as_chunks::<8>().0.iter().map(|u| u16::from_be_bytes([u[0] & 0x3f, u[1]])).collect()
    }
}

struct Disk {
    on: Arc<Controller>,
    unit: (u8, u16),
    sectors: u64,
    name: String,
    model: String,
}

impl Disk {
    fn rw(&self, inner: &mut Inner, lba: u64, len: usize, way: Way) -> Result<(), ()> {
        let mut cdb = [0u8; 16];
        cdb[0] = if way == Way::Write { 0x8a } else { 0x88 };
        cdb[2..10].copy_from_slice(&lba.to_be_bytes());
        cdb[10..14].copy_from_slice(&(len as u32 / 512).to_be_bytes());
        match self.on.command(inner, self.unit, &cdb, len, way) {
            Ok(n) if n == len => Ok(()),
            r => {
                klog!("{}: {} at {} failed: {:?}", self.name, if way == Way::Write { "write" } else { "read" }, lba, r);
                Err(())
            }
        }
    }
}

impl BlockDevice for Disk {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn model(&self) -> String {
        self.model.clone()
    }
    fn sectors(&self) -> u64 {
        self.sectors
    }
    fn read(&self, lba: u64, buf: &mut [u8]) -> Result<(), ()> {
        if !block::in_range(lba, buf.len(), self.sectors) {
            return Err(());
        }
        let mut inner = self.on.inner.lock();
        let mut at = lba;
        for part in buf.chunks_mut(self.on.most) {
            self.rw(&mut inner, at, part.len(), Way::Read)?;
            part.copy_from_slice(&inner.data.as_slice()[..part.len()]);
            at += part.len() as u64 / 512;
        }
        Ok(())
    }
    fn write(&self, lba: u64, buf: &[u8]) -> Result<(), ()> {
        if !block::in_range(lba, buf.len(), self.sectors) {
            return Err(());
        }
        let mut inner = self.on.inner.lock();
        let mut at = lba;
        for part in buf.chunks(self.on.most) {
            inner.data.as_mut_slice()[..part.len()].copy_from_slice(part);
            self.rw(&mut inner, at, part.len(), Way::Write)?;
            at += part.len() as u64 / 512;
        }
        Ok(())
    }
    fn flush(&self) -> Result<(), ()> {
        let mut inner = self.on.inner.lock();
        // SYNCHRONIZE CACHE (10) of everything.
        match self.on.command(&mut inner, self.unit, &[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, Way::Read) {
            // A disk without a cache may not know the command (illegal request).
            Ok(_) | Err(Error::Failed(5, _)) => Ok(()),
            r => {
                klog!("{}: flush failed: {:?}", self.name, r);
                Err(())
            }
        }
    }
}

/// The disk at a unit: its size in sectors and its model.
fn disk_at(c: &Controller, inner: &mut Inner, unit: (u8, u16)) -> Option<(u64, String)> {
    let n = c.command(inner, unit, &[0x12, 0, 0, 0, 36, 0], 36, Way::Read).ok()?;
    let d = &inner.data.as_slice()[..36];
    // Something is connected, and it is a disk.
    if n < 32 || d[0] != 0 {
        return None;
    }
    let text: String = d[8..32].iter().map(|c| if (0x20..0x7f).contains(c) { *c as char } else { ' ' }).collect();
    let model = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let no = |what| {
        klog!("virtio-scsi: target {} unit {} ({}): {}", unit.0, unit.1, model, what);
        None
    };
    let Ok(8) = c.command(inner, unit, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], 8, Way::Read) else { return no("no medium") };
    let d = inner.data.as_slice();
    let (mut last, mut size) = (u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as u64, u32::from_be_bytes([d[4], d[5], d[6], d[7]]));
    if last == u32::MAX as u64 {
        let mut cdb = [0u8; 16];
        (cdb[0], cdb[1], cdb[13]) = (0x9e, 0x10, 32);
        let Ok(12..) = c.command(inner, unit, &cdb, 32, Way::Read) else { return no("does not tell its size") };
        let d = inner.data.as_slice();
        last = u64::from_be_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]);
        size = u32::from_be_bytes([d[8], d[9], d[10], d[11]]);
    }
    if size != 512 {
        return no("its sectors have not 512 bytes");
    }
    Some((last.checked_add(1)?, model))
}

pub fn probe(pci: PciDevice) {
    let Some(mut t) = Transport::new(pci) else { return };
    let Some(_) = t.begin_init(0) else { return };
    let sectors = (t.cfg32(8) as usize).clamp(8, MAX_XFER / 512);
    let targets = t.cfg16(30);
    let sig = IrqSignal::new();
    let has_irq = t.bind_signal(sig);
    let Some(q) = t.setup_queue(REQUEST_QUEUE, 64) else { return };
    t.finish_init();
    let (Some(req), Some(data)) = (DmaBuf::new(512), DmaBuf::new(MAX_XFER)) else { return };
    let c = Arc::new(Controller { _t: t, inner: Mutex::new(Inner { q, req, data, broken: false }), sig, has_irq, most: sectors * 512 });
    let mut found = Vec::new();
    {
        let mut inner = c.inner.lock();
        for target in 0..=targets.min(255) as u8 {
            if c.once(&mut inner, (target, 0), &[0; 6], 0, Way::Read) == Err(Error::Absent) {
                continue;
            }
            for unit in c.units(&mut inner, target) {
                found.extend(disk_at(&c, &mut inner, (target, unit)).map(|(sectors, model)| ((target, unit), sectors, model)));
            }
            if inner.broken {
                break;
            }
        }
    }
    klog!("virtio-scsi: {} disks", found.len());
    for (unit, sectors, model) in found {
        let name = alloc::format!("sc{}", (b'a' + (COUNT.fetch_add(1, Ordering::Relaxed) % 26) as u8) as char);
        klog!("{}: {} at target {} unit {}", name, model, unit.0, unit.1);
        block::register(Arc::new(Disk { on: c.clone(), unit, sectors, name, model }));
    }
}
