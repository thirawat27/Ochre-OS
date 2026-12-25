//! A small program in a machine that does everything a machine can do to get out.

use alloc::string::String;
use core::arch::global_asm;

use super::{Exit, Machine};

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
    Ok(())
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
