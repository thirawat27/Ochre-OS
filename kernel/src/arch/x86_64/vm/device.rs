//! A PCI device of the computer in a machine. The machine has its registers, and the device has the
//! memory of the machine; both have nothing more. Its interrupts come here first.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use guest::config::{Bar, ConfigSpace};
use guest::given::{self, Function, Kind, MOST_INTERRUPTS};

use super::{Machine, iommu, linux};
use crate::drivers::pci::PciDevice;
use crate::mm::kvm;
use crate::sync::SpinLock;
use crate::{irq, percpu, sched};

/// How many devices can be given away, and what came from each: a bit for every interrupt.
const MOST_DEVICES: usize = 8;
static CAME: [AtomicU32; MOST_DEVICES] = [const { AtomicU32::new(0) }; MOST_DEVICES];
/// The devices that were ever given, by their place, with the interrupts of Ochre that each keeps:
/// a machine that starts again gets the same.
static KNOWN: SpinLock<Vec<Known>> = SpinLock::named("linux-given", Vec::new());

struct Known {
    place: (u8, u8, u8),
    vectors: Vec<u8>,
}

/// The number of the device in [`CAME`], and its first `n` interrupts.
fn known(d: &PciDevice, n: usize) -> Result<(usize, Vec<u8>), &'static str> {
    let mut all = KNOWN.lock();
    let place = (d.bus, d.dev, d.func);
    let slot = all.iter().position(|k| k.place == place).unwrap_or(all.len());
    if slot == all.len() {
        if slot == MOST_DEVICES {
            return Err("too many devices");
        }
        all.push(Known { place, vectors: Vec::new() });
    }
    let vectors = &mut all[slot].vectors;
    while vectors.len() < n {
        let (vector, ..) = irq::alloc_msi(came, slot * MOST_INTERRUPTS + vectors.len()).ok_or("no interrupts left")?;
        vectors.push(vector as u8);
    }
    CAME[slot].store(0, Ordering::Release);
    Ok((slot, vectors[..n].to_vec()))
}

/// Puts the device back to how it was when the computer started, if it can do that by itself: the
/// machine before may have left it in any state. (Else its driver has to.)
fn reset(d: &PciDevice) {
    const CAN_RESET: u32 = 1 << 28;
    const RESET: u16 = 1 << 15;
    let Some(cap) = d.find_cap(0x10).filter(|cap| d.read32(cap + 4) & CAN_RESET != 0) else { return };
    let header: [u32; 16] = core::array::from_fn(|i| d.read32(i * 4));
    let control = d.read16(cap + 8);
    d.write16(cap + 8, control | RESET);
    // "PCI Express Base Specification", 6.6.2.
    sched::sleep_ms(100);
    for (i, v) in header.into_iter().enumerate().skip(3) {
        d.write32(i * 4, v);
    }
    d.write16(cap + 8, control);
}

pub type Shared = Arc<SpinLock<given::Given<Real>>>;

/// Addresses in the machine for registers of devices, below and above 4 GiB.
pub struct Window {
    low: usize,
    high: usize,
}

const LOW_END: usize = 0xf000_0000;
/// What is larger goes above, if the device can be there.
const LARGE: usize = 32 << 20;

impl Window {
    pub fn new() -> Window {
        Window { low: 0xe010_0000, high: 1 << 36 }
    }

    fn take(&mut self, size: usize, is64: bool) -> Option<usize> {
        let next = if is64 && size >= LARGE { &mut self.high } else { &mut self.low };
        let at = next.next_multiple_of(size);
        *next = at + size;
        (at >= 1 << 36 || at + size <= LOW_END).then_some(at)
    }
}

/// The device itself, and what Ochre wants from it.
pub struct Real {
    pci: PciDevice,
    /// The table of MSI-X, and how many entries it has.
    table: Option<(usize, usize)>,
    interrupts: usize,
    slot: usize,
    _given: iommu::Given,
}

fn came(which: usize) {
    CAME[which / MOST_INTERRUPTS].fetch_or(1 << (which % MOST_INTERRUPTS), Ordering::Release);
    linux::kick();
}

pub fn take_came(d: &Real) -> u32 {
    CAME[d.slot].swap(0, Ordering::Acquire)
}

/// Only its configuration space, to ask what it is.
struct Look(PciDevice);

impl Function for Look {
    fn read(&self, at: u16) -> u32 {
        self.0.read32(at as usize)
    }
    fn write(&mut self, _: u16, _: u8, _: u32) {}
    fn interrupts(&mut self, _: Kind) {}
}

/// After all of the memory of the machine is there: what comes later, the device does not reach.
pub fn give(d: &PciDevice, machine: &mut Machine, window: &mut Window) -> Result<Shared, &'static str> {
    const NO_MEMORY: &str = "no memory left";
    // It does nothing while it changes hands.
    d.write16(4, 0);
    reset(d);
    let look = Look(*d);
    let table = given::table(&look);
    if table.is_none() && d.find_cap(5).is_none() {
        return Err("it has only interrupts by wire");
    }
    let interrupts = table.map_or(1, |t| t.entries.min(MOST_INTERRUPTS));
    let (slot, vectors) = known(d, interrupts)?;
    let given = iommu::give(d, &machine.memory, machine.tag())?;
    let mut bars = Vec::new();
    let mut places = Vec::new();
    let mut index = 0;
    while index < 6 {
        let kind = d.read32(0x10 + index * 4);
        let is64 = kind & 0b111 == 0b100;
        // Ports it does not get.
        if kind & 1 == 0
            && let Some((from, size, _)) = d.bar(index)
        {
            let size = size.max(4096);
            if from % 4096 != 0 {
                return Err("its registers are in a page with others");
            }
            let at = window.take(size, is64).ok_or("no place for its registers")?;
            for page in (0..size).step_by(4096) {
                machine.memory.lend(at + page, from + page).ok_or(NO_MEMORY)?;
            }
            bars.push(Bar { index: index as u8, address: at as u64, size: size as u64, is64, prefetchable: kind & 8 != 0 });
            places.push((index as u8, from, at));
        }
        index += 1 + is64 as usize;
    }
    let mut real = None;
    if let Some(t) = table {
        let &(_, from, at) = places.iter().find(|p| p.0 == t.bar).ok_or("its table of interrupts is nowhere")?;
        // The machine gets memory in place of the table of the device, and writes only there.
        for page in (t.offset & !4095..t.offset + t.entries * 16).step_by(4096) {
            machine.memory.add(at + page).ok_or(NO_MEMORY)?;
        }
        real = Some((kvm::map_mmio(from + t.offset, t.entries * 16), t.entries));
    }
    for (i, vector) in vectors.into_iter().enumerate() {
        given.set_interrupt(i, vector, percpu::get(0).hw_id.load(Ordering::Relaxed) as u8)?;
    }
    let config = ConfigSpace::new(bars, false, given::express(&look), None);
    let real = Real { pci: *d, table: real, interrupts, slot, _given: given };
    let both = given::Given::new(real, config).ok_or("its table of interrupts is nowhere")?;
    Ok(Arc::new(SpinLock::named("linux-device", both)))
}

/// Where a device writes an interrupt. What it writes there is its number in the table of the
/// IOMMU.
const INTERRUPT_ADDRESS: u32 = 0xfee0_0000;

impl Function for Real {
    fn read(&self, at: u16) -> u32 {
        self.pci.read32(at as usize)
    }

    fn write(&mut self, at: u16, bytes: u8, v: u32) {
        let at = at as usize;
        match bytes {
            1 => self.pci.write8(at, v as u8),
            2 => self.pci.write16(at, v as u16),
            _ => self.pci.write32(at, v),
        }
    }

    fn interrupts(&mut self, kind: Kind) {
        let d = &self.pci;
        if let Some(cap) = d.find_cap(0x11) {
            d.write16(cap + 2, d.read16(cap + 2) & !0x8000);
        }
        if let Some(cap) = d.find_cap(5) {
            d.write16(cap + 2, d.read16(cap + 2) & !1);
        }
        match kind {
            Kind::None => {}
            Kind::Msi => {
                let Some(cap) = d.find_cap(5) else { return };
                let control = d.read16(cap + 2);
                d.write32(cap + 4, INTERRUPT_ADDRESS);
                let data = if control & 0x80 != 0 { 12 } else { 8 };
                if data == 12 {
                    d.write32(cap + 8, 0);
                }
                d.write16(cap + data, 0);
                d.write16(cap + 2, control & !(7 << 4) | 1);
            }
            Kind::Msix => {
                let (Some(cap), Some((table, entries))) = (d.find_cap(0x11), self.table) else { return };
                let control = d.read16(cap + 2) & 0x7ff;
                // The table can be read and written only while the memory of the device is on, which
                // the machine has done by now; all entries are held back meanwhile.
                d.write16(cap + 2, control | 0xc000);
                for i in 0..entries {
                    let held = (i >= self.interrupts) as u32;
                    for (n, v) in [INTERRUPT_ADDRESS, 0, i as u32, held].into_iter().enumerate() {
                        // SAFETY: an entry of the table, which only Ochre has.
                        unsafe { ((table + i * 16 + n * 4) as *mut u32).write_volatile(v) };
                    }
                }
                d.write16(cap + 2, control | 0x8000);
            }
        }
    }
}

impl Drop for Real {
    fn drop(&mut self) {
        // Quiet before it loses the memory.
        self.pci.write16(4, 0);
    }
}
