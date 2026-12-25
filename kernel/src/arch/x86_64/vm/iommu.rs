//! AMD's IOMMU: what a device reads and writes by itself goes through a table, as what a program
//! does. A device that was given to a machine reaches the memory of that machine and no other
//! ("AMD I/O Virtualization Technology (IOMMU) Specification", chapters 2, 3 and 5).
//!
//! All other devices go on without a table, as if there were no IOMMU.
//!
//! An interrupt of a device is a write too, to the interrupt controller, and what is written says
//! which. So a device of a machine says only a number, and a second table says what that is. All
//! else that it writes there is lost.

use alloc::vec::Vec;

use super::nested::Memory;
use super::table::{LEVELS, Marks, Table};
use crate::acpi;
use crate::drivers::pci::PciDevice;
use crate::drivers::spin_until;
use crate::mm::{frame, kvm, p2v};
use crate::sync::{Once, SpinLock};

// Registers.
const DEVICES: usize = 0x00;
const COMMANDS: usize = 0x08;
const EVENTS: usize = 0x10;
const CONTROL: usize = 0x18;
const COMMAND_HEAD: usize = 0x2000;
const COMMAND_TAIL: usize = 0x2008;
const EVENT_HEAD: usize = 0x2010;
const EVENT_TAIL: usize = 0x2018;
const REGISTERS: usize = 0x4000;

const ON: u64 = 1;
const EVENTS_ON: u64 = 1 << 2;
const COMMANDS_ON: u64 = 1 << 12;

/// 32 bytes for each of the 65536 devices of a PCI segment.
const DEVICE_PAGES: usize = 512;
const RING_BYTES: usize = 4096;
/// The length of a ring as the registers want it: 2^8 entries of 16 bytes.
const RING: u64 = 8 << 56;

const READ: u64 = 1 << 61;
const WRITE: u64 = 1 << 62;
const PAGE_FAULT: u64 = 2;
/// The machine of a device that has none (machines have 1 to 63).
const NOBODY: u64 = 0xffff;

/// The table of interrupts: 2^8 entries of 4 bytes, and the third word of a device that has one.
const INTERRUPTS: usize = 256;
const INTERRUPTS_ON: u64 = 1 | 8 << 1 | 0b10 << 60;

const MARKS: Marks = |level| 1 | level << 9 | READ | WRITE;

/// Something that a device was refused.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused {
    pub device: u16,
    pub address: u64,
}

struct Unit {
    registers: usize,
    commands: usize,
    events: usize,
}

struct Units {
    units: Vec<Unit>,
    devices: usize,
    /// Leads nowhere: for the devices that nobody may use.
    nothing: Table,
}

static UNITS: Once<SpinLock<Units>> = Once::new();

/// The place of a device in the table.
pub fn number(d: &PciDevice) -> u16 {
    (d.bus as u16) << 8 | (d.dev as u16) << 3 | d.func as u16
}

/// Turns on every unit that the firmware tells of. All devices go on as before.
pub fn start() -> Result<usize, &'static str> {
    if let Some(units) = UNITS.get() {
        return Ok(units.lock().units.len());
    }
    let table = acpi::info().and_then(|i| i.tables.iter().find(|t| &t.0 == b"IVRS")).ok_or("no IOMMU of AMD")?;
    const NO_MEMORY: &str = "no memory left";
    let devices = frame::alloc_contig_zeroed(DEVICE_PAGES, 1).ok_or(NO_MEMORY)?;
    let mut units = Units { units: Vec::new(), devices, nothing: Table::new(MARKS).ok_or(NO_MEMORY)? };
    for (base, flags) in found(acpi::table(table.1)) {
        let registers = kvm::map_mmio(base, REGISTERS);
        let commands = frame::alloc_zeroed().ok_or(NO_MEMORY)?;
        let events = frame::alloc_zeroed().ok_or(NO_MEMORY)?;
        let unit = Unit { registers, commands, events };
        // The firmware may have used it.
        unit.write(CONTROL, 0);
        unit.write(DEVICES, devices as u64 | (DEVICE_PAGES as u64 - 1));
        unit.write(COMMANDS, commands as u64 | RING);
        unit.write(EVENTS, events as u64 | RING);
        for at in [COMMAND_HEAD, COMMAND_TAIL, EVENT_HEAD, EVENT_TAIL] {
            unit.write(at, 0);
        }
        // How the board is wired: tunnel, posted writes (two flags), isochronous, and whether the
        // unit sees the caches when it reads the tables.
        let wiring = [(0, 1), (1, 8), (2, 9), (3, 11), (5, 10)].iter().fold(0, |all, &(flag, bit)| all | (flags >> flag & 1) << bit);
        unit.write(CONTROL, ON | EVENTS_ON | COMMANDS_ON | wiring);
        units.units.push(unit);
    }
    let n = units.units.len();
    if n == 0 {
        return Err("the table of the firmware names no IOMMU");
    }
    UNITS.set(SpinLock::named("iommu", units));
    Ok(n)
}

/// Address and flags of each unit. One that the table describes in several ways counts once.
fn found(t: &[u8]) -> Vec<(usize, u64)> {
    let mut all: Vec<(usize, u64)> = Vec::new();
    let mut at = 48;
    while at + 24 <= t.len() {
        let len = acpi::rd16(t, at + 2) as usize;
        if matches!(t[at], 0x10 | 0x11 | 0x40) {
            let base = acpi::rd64(t, at + 8) as usize;
            if base != 0 && all.iter().all(|u| u.0 != base) {
                all.push((base, t[at + 1] as u64));
            }
        }
        if len == 0 {
            break;
        }
        at += len;
    }
    all
}

impl Unit {
    fn read(&self, at: usize) -> u64 {
        // SAFETY: a register of the unit, mapped by `start`.
        unsafe { ((self.registers + at) as *const u64).read_volatile() }
    }
    fn write(&self, at: usize, v: u64) {
        unsafe { ((self.registers + at) as *mut u64).write_volatile(v) }
    }

    fn command(&self, words: [u64; 2]) {
        let tail = self.read(COMMAND_TAIL) as usize;
        // SAFETY: `tail` stays inside of the ring, and `finish` leaves it empty.
        unsafe { ((p2v(self.commands) + tail) as *mut [u64; 2]).write_volatile(words) };
        self.write(COMMAND_TAIL, ((tail + 16) % RING_BYTES) as u64);
    }

    /// Waits until the unit has read all commands and the last, which waits for the others.
    fn finish(&self) -> Result<(), &'static str> {
        self.command([1 << 60, 0]);
        let done = spin_until(100, || self.read(COMMAND_HEAD) == self.read(COMMAND_TAIL));
        done.then_some(()).ok_or("the IOMMU does not answer")
    }

    fn refused(&self) -> Option<Refused> {
        loop {
            let head = self.read(EVENT_HEAD) as usize;
            let place = (p2v(self.events) + head) as *mut [u64; 2];
            // SAFETY: as in `command`.
            let event = unsafe { place.read_volatile() };
            // An entry is there when it is not empty: QEMU 8.2 does not move the tail.
            if event[0] >> 60 == 0 {
                return None;
            }
            unsafe { place.write_volatile([0; 2]) };
            self.write(EVENT_HEAD, ((head + 16) % RING_BYTES) as u64);
            if event[0] >> 60 == PAGE_FAULT {
                return Some(Refused { device: event[0] as u16, address: event[1] });
            }
        }
    }
}

/// The first word of a device that has this table: valid, but with nothing allowed yet.
fn leads_to(table: &Table) -> u64 {
    0b11 | LEVELS << 9 | table.root() as u64
}

impl Units {
    /// From now on `device` has the memory in `table`, and what was known of it is forgotten.
    fn set(&self, device: u16, table: &Table, allowed: u64, machine: u64, interrupts: u64) -> Result<(), &'static str> {
        let entry = (p2v(self.devices) + device as usize * 32) as *mut u64;
        // SAFETY: inside of the table.
        let before = unsafe {
            let before = entry.add(1).read_volatile();
            // Nothing at all while it changes: an empty entry would let everything through.
            entry.write_volatile(leads_to(&self.nothing));
            entry.add(1).write_volatile(machine);
            // Without a table: none at all.
            entry.add(2).write_volatile(if interrupts == 0 { 1 } else { interrupts | INTERRUPTS_ON });
            entry.write_volatile(leads_to(table) | allowed);
            before
        };
        for unit in &self.units {
            unit.command([device as u64 | 2 << 60, 0]);
            unit.command([device as u64 | 5 << 60, 0]);
            // The unit remembers pages by machine: also those of the one that had the device.
            for m in [before, machine] {
                unit.command([m << 32 | 3 << 60, 0x7fff_ffff_ffff_f000 | 0b11]);
            }
            unit.finish()?;
        }
        Ok(())
    }
}

/// A device that belongs to a machine. When it ends, the device reaches nothing any more, and it is
/// not for Ochre again either: nobody knows what it was told.
pub struct Given {
    device: u16,
    table: Table,
    interrupts: usize,
}

impl Given {
    /// The device says `number` from now on when it wants the interrupt `vector` of the CPU whose
    /// controller is `cpu`.
    pub fn set_interrupt(&self, number: usize, vector: u8, cpu: u8) -> Result<(), &'static str> {
        assert!(number < INTERRUPTS);
        let entry = (p2v(self.interrupts) + number * 4) as *mut u32;
        // SAFETY: inside of the table, which only the unit reads.
        unsafe { entry.write_volatile(1 | (cpu as u32) << 8 | (vector as u32) << 16) };
        let units = UNITS.get().ok_or("the IOMMU is off")?.lock();
        units.units.iter().try_for_each(|unit| {
            unit.command([self.device as u64 | 5 << 60, 0]);
            unit.finish()
        })
    }
}

/// Gives the device to the machine with this memory (as it is now) and this tag.
pub fn give(d: &PciDevice, memory: &Memory, tag: u32) -> Result<Given, &'static str> {
    let units = UNITS.get().ok_or("the IOMMU is off")?;
    let mut table = Table::new(MARKS).ok_or("no memory left")?;
    for (address, page) in memory.pages() {
        table.set(address, page).ok_or("no memory left")?;
    }
    let interrupts = frame::alloc_zeroed().ok_or("no memory left")?;
    let given = Given { device: number(d), table, interrupts };
    units.lock().set(given.device, &given.table, READ | WRITE, tag as u64, interrupts as u64)?;
    Ok(given)
}

impl Drop for Given {
    fn drop(&mut self) {
        if let Some(units) = UNITS.get() {
            let units = units.lock();
            if let Err(why) = units.set(self.device, &units.nothing, 0, NOBODY, 0) {
                // The device may still know the pages, so they must not get another use.
                panic!("a device cannot be taken from a machine: {why}");
            }
            frame::free(self.interrupts);
        }
    }
}

/// The oldest thing that was refused and not told yet.
pub fn refused() -> Option<Refused> {
    UNITS.get()?.lock().units.iter().find_map(Unit::refused)
}
