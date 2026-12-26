//! One processor of a machine, on SVM ("AMD64 Architecture Programmer's Manual", volume 2,
//! chapter 15 and appendices B and C).

use core::arch::global_asm;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::nested::Memory;
use crate::arch::port::{cpuid, rdmsr, wrmsr};
use crate::hal;
use crate::mm::{frame, p2v};
use crate::percpu::MAX_CPUS;

const EFER: u32 = 0xc000_0080;
const EFER_SVME: u64 = 1 << 12;
const VM_CR: u32 = 0xc001_0114;
const VM_CR_OFF: u64 = 1 << 4;
const HOST_SAVE: u32 = 0xc001_0117;

// Places in the control block: what ends a run, and how it is to run.
const ON_MISC: usize = 0x00c;
const ON_SVM: usize = 0x010;
const PORT_MAP: usize = 0x040;
const MSR_MAP: usize = 0x048;
const TAG: usize = 0x058;
const FLUSH: usize = 0x05c;
const VIRTUAL_INTERRUPTS: usize = 0x060;
const SHADOW: usize = 0x068;
const EXIT_CODE: usize = 0x070;
const EXIT_INFO: usize = 0x078;
const EXIT_INFO_2: usize = 0x080;
const INTERRUPTED: usize = 0x088;
const NESTED: usize = 0x090;
const EVENT: usize = 0x0a8;
const NESTED_ROOT: usize = 0x0b0;
// And the state of the machine.
const SEGMENTS: usize = 0x400;
const S_GDT: usize = 0x460;
const S_TR: usize = 0x490;
const S_EFER: usize = 0x4d0;
const S_CR4: usize = 0x548;
const S_CR3: usize = 0x550;
const S_CR0: usize = 0x558;
const S_DR7: usize = 0x560;
const S_DR6: usize = 0x568;
const S_FLAGS: usize = 0x570;
const S_RIP: usize = 0x578;
const S_RSP: usize = 0x5d8;
const S_RAX: usize = 0x5f8;
const S_PAT: usize = 0x668;

/// Interrupts (also NMI, SMI and INIT), CPUID, HLT, INVLPGA, ports, MSRs and a failure that nothing
/// handles.
const MISC: u32 = 0b1111 | 1 << 18 | 1 << 24 | 1 << 26 | 1 << 27 | 1 << 28 | 1 << 31;
/// Everything of SVM itself (without the first the processor refuses to run), MONITOR, MWAIT and
/// XSETBV.
const SVM: u32 = 0x7f | 1 << 10 | 1 << 11 | 1 << 13;

/// The end of a time in which the machine takes no interrupts.
const WINDOW: u32 = 1 << 4;
/// An interrupt waits, whatever the priority of the machine is.
const WAITS: u64 = 1 << 8 | 1 << 20;
/// Where the vector of what waits is.
const WAITS_VECTOR: u32 = 32;
/// The kernel's flag for interrupts counts, not that of the machine.
const OWN_FLAG: u64 = 1 << 24;

/// The registers of `syscall` and `sysenter`, and the bases of FS and GS, which are in the control
/// block: they are of the machine alone.
const FREE_MSRS: [(u32, u32); 3] = [(0x174, 0x176), (0xc000_0081, 0xc000_0084), (0xc000_0100, 0xc000_0102)];

const PORT_PAGES: usize = 3;
const MSR_PAGES: usize = 2;

/// Why a machine stopped running. The instruction that did it is over, but for `Memory`.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Exit {
    /// The answer to a read goes to `regs.rax`.
    Port {
        port: u16,
        bytes: u8,
        write: bool,
    },
    /// The answer goes to `regs`.
    Cpuid,
    /// The register is in `regs.rcx`, the value in `regs.rdx` and `regs.rax`.
    Msr {
        write: bool,
    },
    /// The machine asks the kernel for something.
    Call,
    Halt,
    /// There is no memory at this address. The next run tries it again.
    Memory {
        address: usize,
        write: bool,
    },
    /// The processor had an interrupt for Ochre, and it has been handled.
    Interrupt,
    /// The machine failed so that a real one would restart.
    Failed,
    Other(u64),
}

/// The registers that are not in the control block, and RAX, which is.
#[repr(C)]
#[derive(Default)]
pub struct Registers {
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rbp: u64,
    r: [u64; 8],
    pub rax: u64,
}

#[repr(C, align(16))]
struct Fpu([u8; 512]);

// Interrupts are held back from CLGI to STGI, but for the run itself, which they end. `vmsave` and
// `vmload` change what `vmrun` leaves alone, among it the base of GS, where the kernel has the data
// of the CPU.
global_asm!(
    ".global svm_run",
    "svm_run:", // rdi = control block, rsi = Registers, rdx = page for the state of the kernel
    "    push rbx",
    "    push rbp",
    "    push r12",
    "    push r13",
    "    push r14",
    "    push r15",
    "    push rsi",
    "    push rdx",
    "    push rdi",
    "    clgi",
    "    sti",
    "    mov rax, rdx",
    "    vmsave rax",
    "    mov rax, rdi",
    "    vmload rax",
    "    mov rbx, [rsi]",
    "    mov rcx, [rsi + 8]",
    "    mov rdx, [rsi + 16]",
    "    mov rdi, [rsi + 32]",
    "    mov rbp, [rsi + 40]",
    "    mov r8, [rsi + 48]",
    "    mov r9, [rsi + 56]",
    "    mov r10, [rsi + 64]",
    "    mov r11, [rsi + 72]",
    "    mov r12, [rsi + 80]",
    "    mov r13, [rsi + 88]",
    "    mov r14, [rsi + 96]",
    "    mov r15, [rsi + 104]",
    "    mov rsi, [rsi + 24]",
    "    vmrun rax",
    "    push rsi",
    "    mov rsi, [rsp + 24]",
    "    mov [rsi], rbx",
    "    mov [rsi + 8], rcx",
    "    mov [rsi + 16], rdx",
    "    pop qword ptr [rsi + 24]",
    "    mov [rsi + 32], rdi",
    "    mov [rsi + 40], rbp",
    "    mov [rsi + 48], r8",
    "    mov [rsi + 56], r9",
    "    mov [rsi + 64], r10",
    "    mov [rsi + 72], r11",
    "    mov [rsi + 80], r12",
    "    mov [rsi + 88], r13",
    "    mov [rsi + 96], r14",
    "    mov [rsi + 104], r15",
    "    pop rax",
    "    vmsave rax",
    "    pop rax",
    "    vmload rax",
    "    cli",
    "    stgi",
    "    pop rsi",
    "    pop r15",
    "    pop r14",
    "    pop r13",
    "    pop r12",
    "    pop rbp",
    "    pop rbx",
    "    ret",
);

unsafe extern "C" {
    fn svm_run(block: usize, registers: *mut Registers, host: usize);
}

/// Two pages of every CPU that ran a machine: one for `vmrun`, one for `vmsave`. 0 = none yet.
static HOST: [AtomicUsize; MAX_CPUS] = [const { AtomicUsize::new(0) }; MAX_CPUS];
/// The tags that machines have (bit 0: the kernel's own).
static TAGS: AtomicU64 = AtomicU64::new(1);

/// How many machines there can be at once, the kernel included, or why there can be none.
fn supported() -> Result<u32, &'static str> {
    if cpuid(0x8000_0000, 0).0 < 0x8000_000a || cpuid(0x8000_0001, 0).2 & (1 << 2) == 0 {
        return Err("the processor has no SVM");
    }
    // SAFETY: processors with SVM have this register.
    if unsafe { rdmsr(VM_CR) } & VM_CR_OFF != 0 {
        return Err("the firmware has turned SVM off");
    }
    let (_, tags, _, features) = cpuid(0x8000_000a, 0);
    if features & 1 == 0 {
        return Err("the processor has no nested pages");
    }
    Ok(tags.min(u64::BITS))
}

/// Turns SVM on for this CPU and returns the page for `vmsave`. Interrupts are off.
fn prepare_cpu() -> Option<usize> {
    let mine = &HOST[hal::cpu_id()];
    let mut pages = mine.load(Ordering::Relaxed);
    if pages == 0 {
        pages = frame::alloc_contig_zeroed(2, 1)?;
        // SAFETY: only after `supported`.
        unsafe {
            wrmsr(EFER, rdmsr(EFER) | EFER_SVME);
            wrmsr(HOST_SAVE, pages as u64);
        }
        mine.store(pages, Ordering::Relaxed);
    }
    Some(pages + 4096)
}

pub struct Machine {
    pub memory: Memory,
    pub registers: Registers,
    block: usize,
    /// Which ports and MSRs end a run: all ports, and the MSRs but for `FREE_MSRS`.
    maps: usize,
    tag: u32,
    fpu: Fpu,
    /// CPU id + 1 of the last run.
    ran_on: usize,
}

impl Machine {
    /// A machine without memory. It starts at `start` in 64-bit mode, with the page tables that are
    /// at `tables` in its memory. (Not without paging: there QEMU 8.2 forgets that the machine has
    /// memory of its own, and lets it into that of Ochre.)
    pub fn new(start: u64, tables: u64) -> Result<Machine, &'static str> {
        const NO_MEMORY: &str = "no memory left";
        let tags = supported()?;
        let tag = claim_tag(tags).ok_or("too many machines")?;
        // What is made so far is given back by `drop`.
        let mut m = Machine {
            memory: Memory::new().ok_or(NO_MEMORY).inspect_err(|_| free_tag(tag))?,
            registers: Registers::default(),
            block: 0,
            maps: 0,
            tag,
            fpu: Fpu([0; 512]),
            ran_on: 0,
        };
        crate::arch::context::fpu_init(m.fpu.0.as_mut_ptr());
        m.block = frame::alloc_zeroed().ok_or(NO_MEMORY)?;
        m.maps = frame::alloc_contig_zeroed(PORT_PAGES + MSR_PAGES, 1).ok_or(NO_MEMORY)?;
        // SAFETY: just allocated.
        unsafe { core::ptr::write_bytes(p2v(m.maps) as *mut u8, 0xff, (PORT_PAGES + MSR_PAGES) * 4096) };
        // Not the debug registers: Ochre uses none, and the end of a run turns them off.
        m.set32(ON_MISC, MISC);
        m.set32(ON_SVM, SVM);
        m.set(PORT_MAP, m.maps as u64);
        m.set(MSR_MAP, (m.maps + PORT_PAGES * 4096) as u64);
        m.set32(TAG, tag);
        for msr in FREE_MSRS.iter().flat_map(|&(first, last)| first..=last) {
            // Two bits for each, from 0 and from 0xc0000000.
            let bit = (msr as usize & 0x1fff) * 2 + if msr >> 30 == 3 { 0x800 * 8 } else { 0 };
            let byte = (p2v(m.maps + PORT_PAGES * 4096) + bit / 8) as *mut u8;
            // SAFETY: in the map, which nobody else has yet.
            unsafe { *byte &= !(0b11 << (bit % 8)) };
        }
        m.set(VIRTUAL_INTERRUPTS, OWN_FLAG);
        m.set(NESTED, 1);
        m.set(NESTED_ROOT, m.memory.root() as u64);
        const CODE: u64 = 0xa9b;
        const DATA: u64 = 0xc93;
        // ES, CS, SS, DS, FS, GS: selector, attributes and limit; the base is 0.
        for (i, (selector, attributes)) in [(16, DATA), (8, CODE), (16, DATA), (16, DATA), (16, DATA), (16, DATA)].into_iter().enumerate() {
            m.set(SEGMENTS + i * 16, selector | attributes << 16 | 0xffff_ffff << 32);
        }
        // A task that runs, as the processor wants it.
        m.set(S_TR, 0x8b << 16 | 0xffff << 32);
        // 64-bit mode, on and in use. The processor wants its own bit there too.
        m.set(S_EFER, EFER_SVME | 1 << 8 | 1 << 10);
        // Paging, write protection, protected mode, and the bit that is always set.
        m.set(S_CR0, 0x8001_0011);
        m.set(S_CR3, tables);
        // Entries of 8 bytes.
        m.set(S_CR4, 1 << 5);
        m.set(S_DR6, 0xffff_0ff0);
        m.set(S_DR7, 0x400);
        m.set(S_FLAGS, 2);
        m.set(S_RIP, start);
        m.set(S_PAT, 0x0007_0406_0007_0406);
        Ok(m)
    }

    fn field(&self, at: usize) -> *mut u64 {
        (p2v(self.block) + at) as *mut u64
    }
    fn get(&self, at: usize) -> u64 {
        // SAFETY: inside of the control block, which only this machine has.
        unsafe { self.field(at).read_volatile() }
    }
    fn set(&mut self, at: usize, v: u64) {
        unsafe { self.field(at).write_volatile(v) };
    }
    fn get32(&self, at: usize) -> u32 {
        // SAFETY: as in `get`.
        unsafe { self.field(at).cast::<u32>().read_volatile() }
    }
    fn set32(&mut self, at: usize, v: u32) {
        unsafe { self.field(at).cast::<u32>().write_volatile(v) };
    }

    /// Tells this machine from the others that there are now.
    pub fn tag(&self) -> u32 {
        self.tag
    }

    pub fn set_stack(&mut self, address: u64) {
        self.set(S_RSP, address);
    }

    /// A table of descriptors, and which of them are for code and for data.
    pub fn set_segments(&mut self, table: u64, entries: usize, code: u16, data: u16) {
        self.set(S_GDT, (entries as u64 * 8 - 1) << 32);
        self.set(S_GDT + 8, table);
        for i in 0..6 {
            let at = SEGMENTS + i * 16;
            let selector = if i == 1 { code } else { data };
            self.set(at, self.get(at) & !0xffff | selector as u64);
        }
    }

    pub fn efer(&self) -> u64 {
        self.get(S_EFER) & !EFER_SVME
    }
    /// `false`: there is no such bit.
    pub fn set_efer(&mut self, v: u64) -> bool {
        const KNOWN: u64 = 1 | 1 << 8 | 1 << 10 | 1 << 11;
        if v & !KNOWN != 0 {
            return false;
        }
        // Whether the mode is in use is for the processor to say.
        self.set(S_EFER, v & !(1 << 10) | self.get(S_EFER) & (1 << 10) | EFER_SVME);
        true
    }

    pub fn pat(&self) -> u64 {
        self.get(S_PAT)
    }
    pub fn set_pat(&mut self, v: u64) -> bool {
        let known = v.to_le_bytes().iter().all(|b| matches!(b, 0 | 1 | 4..=7));
        if known {
            self.set(S_PAT, v);
        }
        known
    }

    /// Whether an interrupt can be given to the machine now. If not, a run ends when it can.
    pub fn takes_interrupts(&mut self) -> bool {
        if self.has_vector() {
            return false;
        }
        let free = self.get(S_FLAGS) & (1 << 9) != 0 && self.get(SHADOW) & 1 == 0 && self.get(EVENT) == 0;
        self.set(VIRTUAL_INTERRUPTS, if free { OWN_FLAG } else { OWN_FLAG | WAITS });
        self.set32(ON_MISC, if free { MISC } else { MISC | WINDOW });
        free
    }

    /// Whether anything can end a `hlt`: with interrupts off it is the end.
    pub fn can_be_woken(&self) -> bool {
        self.get(S_FLAGS) & (1 << 9) != 0
    }

    /// The machine takes the interrupt when it goes on. Only after `takes_interrupts`.
    ///
    /// Not as an event of the next run, which would do on a real processor: QEMU (8.2 as well as
    /// 11.1) remembers that one, and if it is asked to stop before the run ends, the machine gets
    /// it once more, also while it takes no interrupts.
    pub fn interrupt(&mut self, vector: u8) {
        self.set(VIRTUAL_INTERRUPTS, OWN_FLAG | WAITS | (vector as u64) << WAITS_VECTOR);
        self.set32(ON_MISC, MISC);
    }

    /// Whether the machine has yet to take the last one. Without a vector to take, the one that
    /// waits is only there to end the run (`WINDOW`).
    fn has_vector(&self) -> bool {
        self.get(VIRTUAL_INTERRUPTS) & (1 << 8) != 0 && self.get32(ON_MISC) & WINDOW == 0
    }

    /// The access to an MSR that ended the run was not allowed: a failure of the machine, there.
    pub fn refuse(&mut self) {
        self.set(S_RIP, self.get(S_RIP) - 2);
        self.set(EVENT, 13 | 3 << 8 | 1 << 11 | 1 << 31);
    }

    /// Where it is, for a report.
    pub fn place(&self) -> u64 {
        self.get(S_RIP)
    }

    /// Runs the machine until something is to be done for it.
    pub fn run(&mut self) -> Result<Exit, &'static str> {
        self.run_unless(|_| false)
    }

    /// The same, but not if `news` says so. It is asked, with the number of this CPU, when no
    /// interrupt can come any more before the machine runs: one that comes then ends the run.
    pub fn run_unless(&mut self, news: impl FnOnce(usize) -> bool) -> Result<Exit, &'static str> {
        let irq = hal::irq_save();
        if news(hal::cpu_id()) {
            hal::irq_restore(irq);
            return Ok(Exit::Interrupt);
        }
        let Some(host) = prepare_cpu() else {
            hal::irq_restore(irq);
            return Err("no memory left");
        };
        let cpu = hal::cpu_id() + 1;
        // Another CPU may still know an old state of the memory.
        self.set32(FLUSH, (self.ran_on != cpu) as u32);
        self.ran_on = cpu;
        self.set(S_RAX, self.registers.rax);
        let mut fpu = Fpu([0; 512]);
        // SAFETY: SVM is on, the control block is complete, and the registers that `vmrun` leaves
        // as the machine had them are put back.
        unsafe {
            crate::arch::context::fpu_save(fpu.0.as_mut_ptr());
            crate::arch::context::fpu_restore(self.fpu.0.as_ptr());
            svm_run(self.block, &mut self.registers, host);
            crate::arch::context::fpu_save(self.fpu.0.as_mut_ptr());
            crate::arch::context::fpu_restore(fpu.0.as_ptr());
        }
        self.registers.rax = self.get(S_RAX);
        // What it was about to take when the run ended comes again; else nothing.
        let taken = self.get(INTERRUPTED);
        let (again, kind) = (taken & (1 << 31) != 0, taken >> 8 & 7);
        self.set(EVENT, if again && kind != 0 { taken } else { 0 });
        if again && kind == 0 {
            self.interrupt(taken as u8);
        }
        // What ended the run is handled here, if it was an interrupt.
        hal::irq_restore(irq);
        let info = self.get(EXIT_INFO);
        Ok(match self.get(EXIT_CODE) {
            0x60..=0x64 => Exit::Interrupt,
            0x72 => self.after(2, Exit::Cpuid),
            0x78 => self.after(1, Exit::Halt),
            0x7b => {
                self.set(S_RIP, self.get(EXIT_INFO_2));
                Exit::Port { port: (info >> 16) as u16, bytes: (info >> 4) as u8 & 7, write: info & 1 == 0 }
            }
            0x7c => self.after(2, Exit::Msr { write: info & 1 != 0 }),
            0x7f => Exit::Failed,
            0x81 => self.after(3, Exit::Call),
            0x400 => Exit::Memory { address: self.get(EXIT_INFO_2) as usize, write: info & 2 != 0 },
            u64::MAX => return Err("the processor refuses the state of the machine"),
            other => Exit::Other(other),
        })
    }

    /// The machine goes on behind the instruction of `bytes` bytes.
    fn after(&mut self, bytes: u64, exit: Exit) -> Exit {
        self.set(S_RIP, self.get(S_RIP) + bytes);
        self.set(SHADOW, self.get(SHADOW) & !1);
        exit
    }

    /// The memory has changed: the processor is not to use what it remembers.
    pub fn memory_changed(&mut self) {
        self.ran_on = 0;
    }
}

fn claim_tag(tags: u32) -> Option<u32> {
    let free = |used: u64| (1..tags).find(|t| used & (1 << t) == 0);
    TAGS.try_update(Ordering::Relaxed, Ordering::Relaxed, |used| Some(used | 1 << free(used)?)).ok().and_then(free)
}

fn free_tag(tag: u32) {
    TAGS.fetch_and(!(1 << tag), Ordering::Relaxed);
}

impl Drop for Machine {
    fn drop(&mut self) {
        free_tag(self.tag);
        if self.block != 0 {
            frame::free(self.block);
        }
        if self.maps != 0 {
            frame::free_contig(self.maps, PORT_PAGES + MSR_PAGES);
        }
    }
}
