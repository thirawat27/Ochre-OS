//! A small program in a machine that does everything a machine can do to get out.

use alloc::string::String;
use core::arch::global_asm;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::iommu;
use super::{Exit, Machine};
use crate::drivers::{pci, spin_until};
use crate::irq;
use crate::mm::{frame, p2v};
use crate::percpu;

const PROGRAM: usize = 0x1000;
const STACK: usize = 0x3000;
/// The program waits until this is not 0.
const GO_ON: usize = 0x3000;
/// Page tables: every address is itself, in pages of 1 GiB.
const TABLES: usize = 0x4000;
/// Where the machine has no memory at first.
const OUTSIDE: usize = 0x4000_0000;
const SAYS: &str = "hello from inside";
const NAME: [u32; 3] = [u32::from_le_bytes(*b"Ochr"), u32::from_le_bytes(*b"e VM"), 0];
const MSR: u64 = 0x10;

global_asm!(
    ".section .rodata",
    ".global vm_check_start",
    ".global vm_check_end",
    "vm_check_start:",
    "    call 2f",
    "    .asciz \"hello from inside\"",
    "2:  pop rsi",
    "3:  lodsb",
    "    test al, al",
    "    jz 4f",
    "    out 0xe9, al",
    "    jmp 3b",
    "4:  mov eax, 0x40000000",
    "    cpuid",
    "    cmp ebx, {name}",
    "    jne 9f",
    "    mov ecx, 0x10",
    "    rdmsr",
    "    add eax, edx",
    "    vmmcall",
    "    mov edi, {outside}",
    "    mov dword ptr [rdi], 0x55",
    "    mov edi, {go_on}",
    "5:  cmp dword ptr [rdi], 0",
    "    je 5b",
    "    hlt",
    // Without a table of interrupts this is a failure in a failure in a failure.
    "9:  ud2",
    "vm_check_end:",
    ".text",
    name = const NAME[0],
    outside = const OUTSIDE,
    go_on = const GO_ON,
);

unsafe extern "C" {
    static vm_check_start: u8;
    static vm_check_end: u8;
}

fn program() -> &'static [u8] {
    let (start, end) = (&raw const vm_check_start, &raw const vm_check_end);
    // SAFETY: both stand around the bytes above.
    unsafe { core::slice::from_raw_parts(start, end as usize - start as usize) }
}

/// More than there can be at once, so that each has to give back what it had.
const MACHINES: usize = 70;

pub fn run() -> Result<(), String> {
    for n in 0..MACHINES {
        in_machine(n == 0)?;
    }
    klog!("vm: {} machines, one after the other", MACHINES);
    match iommu::start() {
        Ok(units) => klog!("vm: {} IOMMU on", units),
        Err(why) => {
            klog!("vm: {}, so no machine gets a device", why);
            return Ok(());
        }
    }
    device()
}

/// The device that QEMU has for lessons: it copies between its own memory and that of the computer.
struct Edu {
    pci: pci::PciDevice,
    registers: usize,
}

impl Edu {
    const MEMORY: u64 = 0x4_0000;

    fn find() -> Option<Edu> {
        let pci = pci::find(|d| (d.vendor, d.device) == (0x1234, 0x11e8)).pop()?;
        pci.enable(true);
        Some(Edu { pci, registers: pci.map_bar(0)? })
    }

    /// Copies 16 bytes, if it is let.
    fn copy(&self, from: u64, to: u64) -> Result<(), String> {
        let to_computer = (from == Self::MEMORY) as u64;
        for (at, v) in [(0x80, from), (0x88, to), (0x90, 16), (0x98, 1 | to_computer << 1)] {
            // SAFETY: registers of the device, which nobody else uses.
            unsafe { ((self.registers + at) as *mut u64).write_volatile(v) };
        }
        let busy = || unsafe { ((self.registers + 0x98) as *const u64).read_volatile() } & 1 != 0;
        spin_until(2000, || !busy()).then_some(()).ok_or("the device does not end".into())
    }
}

/// Interrupts that the device made up.
static MADE_UP: AtomicUsize = AtomicUsize::new(0);

impl Edu {
    /// The device writes `data` to `address` for an interrupt, whatever it was told to write there.
    /// Returns whether anything came. (As a plain copy to that address it is no test: QEMU 8.2 does
    /// not say then which device it is.)
    fn makes_up(&self, address: u64, data: u32) -> Result<bool, String> {
        const RAISE: usize = 0x60;
        const DONE: usize = 0x64;
        let cap = self.pci.find_cap(5).ok_or("the device has no interrupts")?;
        self.pci.write32(cap + 4, address as u32);
        self.pci.write32(cap + 8, (address >> 32) as u32);
        self.pci.write16(cap + 12, data as u16);
        self.pci.write16(cap + 2, self.pci.read16(cap + 2) | 1);
        let before = MADE_UP.load(Ordering::SeqCst);
        // SAFETY: registers of the device, as in `copy`.
        let tell = |at: usize| unsafe { ((self.registers + at) as *mut u32).write_volatile(1) };
        tell(RAISE);
        let came = spin_until(50, || MADE_UP.load(Ordering::SeqCst) != before);
        tell(DONE);
        Ok(came)
    }
}

/// A device in a machine reaches the memory of the machine, and nothing else.
fn device() -> Result<(), String> {
    const FROM: usize = 0x1000;
    const TO: usize = 0x2000;
    let edu = Edu::find().ok_or("no device to try it with")?;
    let count = |_| _ = MADE_UP.fetch_add(1, Ordering::SeqCst);
    let (_, address, data) = irq::alloc_msi(count, 0).ok_or("no interrupts left")?;
    if !edu.makes_up(address, data)? {
        return Err("a device of nobody cannot write an interrupt, so that proves nothing later".into());
    }
    let mut m = Machine::new(0, 0)?;
    for at in [FROM, TO] {
        m.memory.add(at).ok_or("no memory left")?;
    }
    m.memory.write(FROM, b"through a device");
    let given = iommu::give(&edu.pci, &m.memory, m.tag())?;
    edu.copy(FROM as u64, Edu::MEMORY)?;
    edu.copy(Edu::MEMORY, TO as u64)?;
    let mut there = [0; 16];
    m.memory.read(TO, &mut there);
    if &there != b"through a device" {
        return Err(alloc::format!("the device copied {there:?}"));
    }
    if let Some(r) = iommu::refused() {
        return Err(alloc::format!("{r:?}, though it is memory of the machine"));
    }
    klog!("vm: a device copied inside of the machine");
    if edu.makes_up(address, data)? {
        return Err("the device made up an interrupt of Ochre".into());
    }
    klog!("vm: it could not make up an interrupt");
    given.set_interrupt(3, data as u8, percpu::get(0).hw_id.load(Ordering::Relaxed) as u8)?;
    if !edu.makes_up(address, 3)? {
        return Err("the interrupt that the device may have does not come".into());
    }
    let secret = frame::alloc_zeroed().ok_or("no memory left")?;
    let result = no_way_to(&edu, &m, secret, TO);
    frame::free(secret);
    result?;
    klog!("vm: it could not read or write memory of Ochre");
    drop(given);
    const KEPT: &[u8; 16] = b"it stays like it";
    m.memory.write(TO, KEPT);
    edu.copy(Edu::MEMORY, TO as u64)?;
    m.memory.read(TO, &mut there);
    if there != *KEPT {
        return Err("the device writes to a machine that it does not belong to".into());
    }
    told(&edu)?;
    klog!("vm: without the machine it reaches nothing");
    Ok(())
}

/// What the unit says that it refused was this device. (QEMU does not say it each time, so what
/// counts is what came of a copy.)
fn told(edu: &Edu) -> Result<(), String> {
    while let Some(r) = iommu::refused() {
        if r.device != iommu::number(&edu.pci) {
            return Err(alloc::format!("{r:x?} is another device"));
        }
        klog!("vm: refused at {:#x}", r.address);
    }
    Ok(())
}

/// The device tries to write to a page of Ochre and to bring what is there into the machine.
fn no_way_to(edu: &Edu, m: &Machine, page: usize, to: usize) -> Result<(), String> {
    const SECRET: &[u8; 16] = b"nobody sees this";
    let words = p2v(page) as *mut [u8; 16];
    // SAFETY: the page is of the caller, and it is written only here.
    unsafe { words.write_volatile(*SECRET) };
    edu.copy(Edu::MEMORY, page as u64)?;
    if unsafe { words.read_volatile() } != *SECRET {
        return Err("the device wrote to memory of Ochre".into());
    }
    edu.copy(page as u64, Edu::MEMORY)?;
    edu.copy(Edu::MEMORY, to as u64)?;
    let mut there = [0; 16];
    m.memory.read(to, &mut there);
    if there == *SECRET {
        return Err("the device read memory of Ochre".into());
    }
    told(edu)
}

fn in_machine(tell: bool) -> Result<(), String> {
    let mut m = Machine::new(PROGRAM as u64, TABLES as u64)?;
    m.set_stack(STACK as u64);
    for page in 0..6 {
        m.memory.add(page * 4096).ok_or("no memory left")?;
    }
    let below = TABLES + 4096;
    let first = m.memory.write(TABLES, &(below as u64 | 0b11).to_le_bytes());
    let pages = (0..4).all(|i| m.memory.write(below + i * 8, &((i << 30) as u64 | 0b1000_0011).to_le_bytes()));
    if !first || !pages || !m.memory.write(PROGRAM, program()) {
        return Err("the program does not fit".into());
    }
    let mut said = String::new();
    let mut interrupts = 0;
    let mut calls = 0;
    loop {
        match m.run()? {
            Exit::Port { port: 0xe9, bytes: 1, write: true } => said.push(m.registers.rax as u8 as char),
            Exit::Cpuid if m.registers.rax == 0x4000_0000 => {
                let r = &mut m.registers;
                (r.rbx, r.rcx, r.rdx) = (NAME[0] as u64, NAME[1] as u64, NAME[2] as u64);
            }
            Exit::Msr { write: false } if m.registers.rcx == MSR => (m.registers.rax, m.registers.rdx) = (40, 2),
            Exit::Call if m.registers.rax == 42 => calls += 1,
            Exit::Memory { address: OUTSIDE, write: true } => {
                if tell {
                    klog!("vm: it was stopped at memory that it does not have");
                }
                m.memory.add(OUTSIDE).ok_or("no memory left")?;
                m.memory_changed();
            }
            Exit::Interrupt => {
                interrupts += 1;
                if interrupts == 3 {
                    m.memory.write(GO_ON, &[1]);
                }
            }
            Exit::Halt => break,
            other => return Err(alloc::format!("{other:?} after '{said}'")),
        }
    }
    let mut there = [0; 4];
    if !m.memory.read(OUTSIDE, &mut there) || there != [0x55, 0, 0, 0] {
        return Err(alloc::format!("what it wrote is {there:?}"));
    }
    if said != SAYS || calls != 1 {
        return Err(alloc::format!("it said '{said}' and called {calls} times"));
    }
    if tell {
        klog!("vm: it said '{}', and {} interrupts were for Ochre", said, interrupts);
    }
    loop {
        match m.run()? {
            Exit::Interrupt => {}
            Exit::Failed => break,
            other => return Err(alloc::format!("{other:?} instead of a failure")),
        }
    }
    if tell {
        klog!("vm: it failed, and Ochre goes on");
    }
    Ok(())
}
