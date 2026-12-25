//! A machine that runs Linux, for its drivers. It has one processor, the interrupt controller of
//! that, and memory; everything else that it sees is said here.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use guest::boot::{self, Kernel, Platform};
use guest::lapic::{self, Lapic, Write};
use guest::pci::{Bus, Device};
use guest::virtio::{Memory, Net};

use super::{Exit, Machine, device as given, iommu, nested};
use crate::arch::apic::TSC_HZ;
use crate::arch::port::{cpuid, rdtsc};
use crate::drivers::pci;
use crate::net::device::{self, NetDevice};
use crate::sched::{self, WaitQueue};
use crate::sync::SpinLock;
use crate::{fs, hal};

const KERNEL: &str = "/sys/drivers/linux";
const FILES: &str = "/sys/drivers/linux.files";
const MEMORY: usize = 96 << 20;
/// Without the picture and the keys of a PC, what it says goes to the first serial port.
const LINE: &str = "earlyprintk=ttyS0,115200,keep panic=-1 quiet loglevel=5";
const SERIAL: u16 = 0x3f8;
const LONGEST: usize = 400;

const MSR_TSC: u32 = 0x10;
const MSR_APIC: u32 = 0x1b;
const MSR_PAT: u32 = 0x277;
const MSR_EFER: u32 = 0xc000_0080;
/// Where the APIC is, on, in x2APIC mode, and of the first processor.
const APIC_BASE: u64 = 0xfee0_0000 | 1 << 11 | 1 << 10 | 1 << 8;

/// The ends of the cable from Ochre to the machine: ours, and that in the machine.
const MAC: [u8; 6] = [2, 0x0c, 0x4e, 0, 0, 1];
const MAC_INSIDE: [u8; 6] = [2, 0x0c, 0x4e, 0, 0, 2];
const CARD_PORTS: u16 = 0xc000;
/// Beside the memory of the machine, a page for the table of its card.
const CARD_TABLE: usize = 0xe000_0000;
/// Frames that may wait on their way. What comes after them is lost, as on a real cable.
const MOST: usize = 256;
/// The program in the machine says here whether the cable goes on to a network.
const LINK_PORT: u16 = CARD_PORTS + guest::virtio::PORTS;

/// What the machine waits for in `hlt`, beside its timer.
static CHANGED: WaitQueue = WaitQueue::new();
static CABLE: SpinLock<Cable> = SpinLock::named("linux-net", Cable { to: VecDeque::new(), from: VecDeque::new(), up: false });
/// The CPU that runs the machine now, or none.
static RUNS_ON: AtomicUsize = AtomicUsize::new(usize::MAX);
/// Something happened since the machine looked last.
static NEWS: AtomicBool = AtomicBool::new(false);

struct Cable {
    to: VecDeque<Vec<u8>>,
    from: VecDeque<Vec<u8>>,
    up: bool,
}

/// The cable as a network card of Ochre.
struct Card;

impl NetDevice for Card {
    fn name(&self) -> &'static str {
        "linux"
    }
    fn mac(&self) -> [u8; 6] {
        MAC
    }
    fn link_up(&self) -> bool {
        CABLE.lock().up
    }
    fn has_irq(&self) -> bool {
        true
    }
    fn can_transmit(&mut self) -> bool {
        CABLE.lock().to.len() < MOST
    }
    fn transmit(&mut self, frame: &[u8]) -> bool {
        {
            let mut c = CABLE.lock();
            if c.to.len() >= MOST {
                return false;
            }
            c.to.push_back(frame.into());
        }
        kick();
        true
    }
    fn receive(&mut self) -> Option<Vec<u8>> {
        CABLE.lock().from.pop_front()
    }
}

/// Something happened that the machine is to know. Also from an interrupt.
pub fn kick() {
    NEWS.store(true, Ordering::SeqCst);
    CHANGED.wake_all();
    let cpu = RUNS_ON.load(Ordering::SeqCst);
    if cpu != usize::MAX && cpu != hal::cpu_id() {
        // It ends the run.
        hal::send_ipi(cpu, hal::Ipi::Reschedule);
    }
}

impl Memory for nested::Memory {
    fn read(&self, at: usize, to: &mut [u8]) -> bool {
        self.read(at, to)
    }
    fn write(&self, at: usize, from: &[u8]) -> bool {
        self.write(at, from)
    }
}

pub fn start() {
    sched::spawn_kernel("linux", || match run() {
        Ok(()) => klog!("linux: the machine is off"),
        Err(why) => klog!("linux: the machine ended: {}", why),
    });
}

struct Linux {
    machine: Machine,
    apic: Lapic,
    bus: Bus,
    card: Arc<SpinLock<Net>>,
    given: Vec<given::Shared>,
    /// The line that it writes.
    says: String,
    /// The baud rate is at the first two serial registers now.
    rate: bool,
}

fn run() -> Result<(), String> {
    let read = |path| fs::read_file(path).map_err(|e| alloc::format!("{path}: error {e}"));
    let (image, files) = (read(KERNEL)?, read(FILES)?);
    let kernel = Kernel::read(&image)?;
    let platform = Platform { memory: MEMORY, tsc_khz: (TSC_HZ.load(Ordering::Relaxed) / 1000) as u32 };
    let mut machine = Machine::new(kernel.start(), boot::TABLES_AT as u64)?;
    for page in (0..MEMORY).step_by(4096) {
        machine.memory.add(page).ok_or("no memory left")?;
    }
    for (at, data) in boot::layout(&kernel, &files, LINE, &platform)? {
        if !machine.memory.write(at, &data) {
            return Err("the kernel does not fit".into());
        }
    }
    machine.set_segments(boot::GDT_AT as u64, boot::GDT.len(), boot::CODE, boot::DATA);
    machine.registers.rsi = boot::PARAMETERS_AT as u64;
    klog!("linux: a machine with {} MiB starts", MEMORY >> 20);
    machine.memory.add(CARD_TABLE).ok_or("no memory left")?;
    let card = Arc::new(SpinLock::named("linux-card", Net::new(MAC_INSIDE, CARD_PORTS, CARD_TABLE)));
    let mut bus = Bus::default();
    bus.devices.push(Box::new(OnBus(card.clone())));
    let given = devices(&mut machine);
    for d in &given {
        bus.devices.push(Box::new(OnBus(d.clone())));
    }
    let mut l = Linux { machine, apic: Lapic::new(0), bus, card, given, says: String::new(), rate: false };
    device::register(Box::new(Card));
    let end = l.serve();
    *CABLE.lock() = Cable { to: VecDeque::new(), from: VecDeque::new(), up: false };
    device::notify();
    end
}

/// Gives the machine the network cards that Ochre has no driver for, and what the command line says.
fn devices(machine: &mut Machine) -> Vec<given::Shared> {
    let all = pci::unused(|d| d.class == 0x02);
    if all.is_empty() {
        return Vec::new();
    }
    if let Err(why) = iommu::start() {
        klog!("linux: {}, so it gets no device", why);
        return Vec::new();
    }
    let mut window = given::Window::new();
    let give = |d| match given::give(d, machine, &mut window) {
        Ok(shared) => {
            klog!("linux: it gets {:02x}:{:02x}.{} {:04x}:{:04x}", d.bus, d.dev, d.func, d.vendor, d.device);
            Some(shared)
        }
        Err(why) => {
            klog!("linux: it does not get {:04x}:{:04x}: {}", d.vendor, d.device, why);
            None
        }
    };
    all.iter().filter_map(give).collect()
}

struct OnBus<T>(Arc<SpinLock<T>>);

impl<T: Device> Device for OnBus<T> {
    fn read(&mut self, at: u8, bytes: u8) -> u32 {
        self.0.lock().read(at, bytes)
    }
    fn write(&mut self, at: u8, bytes: u8, v: u32) {
        self.0.lock().write(at, bytes, v)
    }
}

impl Linux {
    fn serve(&mut self) -> Result<(), String> {
        loop {
            NEWS.store(false, Ordering::SeqCst);
            self.carry();
            self.apic.expire_timer(rdtsc());
            if self.apic.pending().is_some()
                && self.machine.takes_interrupts()
                && let Some(vector) = self.apic.acknowledge()
            {
                self.machine.interrupt(vector);
            }
            let exit = self.machine.run_unless(|cpu| {
                RUNS_ON.store(cpu, Ordering::SeqCst);
                NEWS.load(Ordering::SeqCst)
            })?;
            RUNS_ON.store(usize::MAX, Ordering::SeqCst);
            match exit {
                Exit::Interrupt => {}
                Exit::Port { port, bytes, write } => self.port(port, bytes, write),
                Exit::Cpuid => {
                    let r = &mut self.machine.registers;
                    let own = |leaf, part| <[u32; 4]>::from(cpuid(leaf, part));
                    let [a, b, c, d] = guest::cpuid::answer(r.rax as u32, r.rcx as u32, own);
                    (r.rax, r.rbx, r.rcx, r.rdx) = (a as u64, b as u64, c as u64, d as u64);
                }
                Exit::Msr { write } => {
                    if !self.msr(write) {
                        self.machine.refuse();
                    }
                }
                Exit::Halt => {
                    if !self.machine.can_be_woken() {
                        return Ok(());
                    }
                    self.rest();
                }
                other => return Err(alloc::format!("{other:x?} at {:#x}", self.machine.place())),
            }
        }
    }

    /// Frames from one end of the cable to the other, and the interrupts of that.
    fn carry(&mut self) {
        let mut card = self.card.lock();
        let memory = &self.machine.memory;
        let sent = card.sent(memory);
        let news = !sent.is_empty();
        {
            let mut c = CABLE.lock();
            for frame in sent {
                if c.from.len() < MOST {
                    c.from.push_back(frame);
                }
            }
        }
        while card.has_room(memory)
            && let Some(frame) = { CABLE.lock().to.pop_front() }
        {
            card.deliver(&frame, memory);
        }
        for vector in card.interrupts(memory) {
            self.apic.request(vector);
        }
        drop(card);
        for d in &self.given {
            let mut d = d.lock();
            let came = given::take_came(&d.function);
            d.interrupt(came);
            while let Some(vector) = d.next_interrupt(memory) {
                self.apic.request(vector);
            }
        }
        if news {
            device::notify();
        }
    }

    /// Nothing to do until an interrupt.
    fn rest(&mut self) {
        let hz = TSC_HZ.load(Ordering::Relaxed).max(1);
        let until = self.apic.timer_deadline().map(|at| {
            let ticks = at.saturating_sub(rdtsc());
            hal::now_ns().saturating_add((ticks as u128 * 1_000_000_000 / hz as u128) as u64)
        });
        CHANGED.wait_until_timeout(until, || NEWS.load(Ordering::SeqCst));
    }

    fn port(&mut self, port: u16, bytes: u8, write: bool) {
        let all = if bytes >= 4 { u32::MAX as u64 } else { (1 << (bytes * 8)) - 1 };
        let v = self.machine.registers.rax & all;
        if write {
            match port {
                _ if Bus::is_mine(port) => self.bus.write(port, bytes, v as u32),
                _ if self.card.lock().is_mine(port) => {
                    self.card.lock().write_port(port, v as u32);
                }
                LINK_PORT => {
                    CABLE.lock().up = v & 1 != 0;
                    device::notify();
                }
                SERIAL if !self.rate => self.say(v as u8),
                0x3fb => self.rate = v & 0x80 != 0,
                _ => {}
            }
            return;
        }
        let answer = match port {
            _ if Bus::is_mine(port) => self.bus.read(port, bytes) as u64,
            _ if self.card.lock().is_mine(port) => self.card.lock().read_port(port, bytes) as u64,
            // Nothing came, and the next byte can go.
            0x3fd => 0x60,
            0x3f9..=0x3ff => 0,
            // Nobody is there.
            _ => all,
        };
        let keep = if bytes >= 4 { 0 } else { !all };
        self.machine.registers.rax = self.machine.registers.rax & keep | answer & all;
    }

    fn say(&mut self, b: u8) {
        match b {
            b'\n' => {
                klog!("linux: {}", self.says);
                self.says.clear();
            }
            b' '..=b'~' if self.says.len() < LONGEST => self.says.push(b as char),
            _ => {}
        }
    }

    /// `false`: there is no such register, or it does not take this.
    fn msr(&mut self, write: bool) -> bool {
        let r = &mut self.machine.registers;
        let msr = r.rcx as u32;
        let v = r.rdx << 32 | r.rax & 0xffff_ffff;
        if write {
            return match msr {
                _ if lapic::is_lapic_msr(msr) => match self.apic.write(msr, v, rdtsc()) {
                    Write::Done | Write::EndOfLevel(_) => true,
                    Write::Refused => false,
                    Write::Ipi(i) => {
                        if self.apic.is_destination(i.destination, true)
                            && let lapic::Delivery::Fixed(vector) = i.delivery
                        {
                            self.apic.request(vector);
                        }
                        true
                    }
                },
                MSR_APIC => v == APIC_BASE,
                MSR_PAT => self.machine.set_pat(v),
                MSR_EFER => self.machine.set_efer(v),
                _ => false,
            };
        }
        let answer = match msr {
            _ if lapic::is_lapic_msr(msr) => self.apic.read(msr, rdtsc()),
            MSR_TSC => Some(rdtsc()),
            MSR_APIC => Some(APIC_BASE),
            MSR_PAT => Some(self.machine.pat()),
            MSR_EFER => Some(self.machine.efer()),
            _ => None,
        };
        if let Some(v) = answer {
            let r = &mut self.machine.registers;
            (r.rax, r.rdx) = (v & 0xffff_ffff, v >> 32);
        }
        answer.is_some()
    }
}
