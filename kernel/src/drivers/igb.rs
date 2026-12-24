//! Intel 82576, I350 and I210 gigabit Ethernet ("igb"), common in servers.
//!
//! They follow the e1000, but each queue has registers of its own and descriptors of the advanced
//! format. One receive and one transmit queue are used, with one 2 KiB buffer per descriptor.
//! QEMU has the 82576; the driver is not tried on the other two.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::drivers::pci::PciDevice;
use crate::drivers::spin_until;
use crate::drivers::virtio::{DmaBuf, dma_barrier};
use crate::net::device::{self, MAX_FRAME, NetDevice};

// Registers.
const CTRL: usize = 0x0000;
const STATUS: usize = 0x0008;
const MDIC: usize = 0x0020;
const RCTL: usize = 0x0100;
const TCTL: usize = 0x0400;
const EEMNGCTL: usize = 0x1010;
const ICR: usize = 0x1500;
const IMS: usize = 0x1508;
const IMC: usize = 0x150c;
const GPIE: usize = 0x1514;
const EIMS: usize = 0x1524;
const EIMC: usize = 0x1528;
const EIAC: usize = 0x152c;
const EICR: usize = 0x1580;
const IVAR0: usize = 0x1700;
const MTA: usize = 0x5200;
const RAL0: usize = 0x5400;
const RAH0: usize = 0x5404;
/// The registers of receive queue 0 and transmit queue 0, and what is where in them.
const RXQ: usize = 0xc000;
const TXQ: usize = 0xe000;
const BASE_LOW: usize = 0x00;
const BASE_HIGH: usize = 0x04;
const LENGTH: usize = 0x08;
const SRRCTL: usize = 0x0c;
const HEAD: usize = 0x10;
const TAIL: usize = 0x18;
const DCTL: usize = 0x28;

const CTRL_SLU: u32 = 1 << 6;
const CTRL_RST: u32 = 1 << 26;
const STATUS_LU: u32 = 1 << 1;
const RAH_VALID: u32 = 1 << 31;
/// The control register of the PHY, which has the address 1.
const MDIC_PCTRL: u32 = 1 << 21;
const MDIC_WRITE: u32 = 1 << 26;
const MDIC_READ: u32 = 2 << 26;
const MDIC_READY: u32 = 1 << 28;
const MDIC_ERROR: u32 = 1 << 30;
const PCTRL_RESTART: u32 = 1 << 9;
const PCTRL_AUTO: u32 = 1 << 12;
const RCTL_EN: u32 = 1 << 1;
const RCTL_MPE: u32 = 1 << 4;
const RCTL_BAM: u32 = 1 << 15;
const RCTL_SECRC: u32 = 1 << 26;
const TCTL_EN: u32 = 1 << 1;
const TCTL_PSP: u32 = 1 << 3;
/// Buffers of 2 KiB, advanced descriptors with one buffer.
const SRRCTL_ONE_BUFFER: u32 = 2 | 1 << 25;
const DCTL_ENABLE: u32 = 1 << 25;
const GPIE_MSIX: u32 = 1 << 4;
const IVAR_VALID: u32 = 1 << 7;

const INT_LSC: u32 = 1 << 2;
const INT_RXO: u32 = 1 << 6;
const INT_RXDW: u32 = 1 << 7;

/// An advanced data descriptor that is a whole frame: add the checksum, report when it is done.
const TX_FRAME: u32 = 3 << 20 | 1 << 24 | 1 << 25 | 1 << 27 | 1 << 29;
const DD: u32 = 1 << 0;
const RX_EOP: u32 = 1 << 1;
/// The errors of a received frame.
const RX_ERRORS: u32 = 0xfff << 20;

/// Room for a burst: what comes while the ring is full is lost.
const NRX: usize = 256;
const NTX: usize = 64;
const BUF: usize = 2048;

pub struct Igb {
    mmio: usize,
    rx_ring: DmaBuf,
    tx_ring: DmaBuf,
    rx_bufs: DmaBuf,
    tx_bufs: DmaBuf,
    rx_next: usize,
    rx_tail: usize,
    tx_tail: usize,
    tx_clean: usize,
    mac: [u8; 6],
    has_irq: bool,
}

unsafe impl Send for Igb {}

fn rd(mmio: usize, r: usize) -> u32 {
    unsafe { ((mmio + r) as *const u32).read_volatile() }
}
fn wr(mmio: usize, r: usize, v: u32) {
    unsafe { ((mmio + r) as *mut u32).write_volatile(v) }
}

/// Interrupt handler. With MSI-X the causes clear themselves; reading ICR takes back INTx.
fn irq(mmio: usize) {
    rd(mmio, ICR);
    device::notify();
}

impl Igb {
    /// A word of the descriptor `i` of a ring.
    fn word(ring: &DmaBuf, i: usize, word: usize) -> *mut u32 {
        ring.ptr::<u32>(i * 16 + word * 4)
    }

    /// Gives the card a buffer to receive into.
    fn offer(&self, i: usize) {
        let pa = (self.rx_bufs.pa + i * BUF) as u64;
        for (w, v) in [pa as u32, (pa >> 32) as u32, 0, 0].into_iter().enumerate() {
            unsafe { Self::word(&self.rx_ring, i, w).write_volatile(v) };
        }
    }

    /// Gives the emptied descriptors back, many at a time: when a full ring has room again, QEMU
    /// delivers what waited for it, and drops all that does not fit.
    fn give_back(&mut self) {
        // The tail points at the last valid one.
        let last = (self.rx_next + NRX - 1) % NRX;
        if last != self.rx_tail {
            dma_barrier();
            wr(self.mmio, RXQ + TAIL, last as u32);
            self.rx_tail = last;
        }
    }
}

impl NetDevice for Igb {
    fn name(&self) -> &'static str {
        "igb"
    }
    fn mac(&self) -> [u8; 6] {
        self.mac
    }
    fn link_up(&self) -> bool {
        rd(self.mmio, STATUS) & STATUS_LU != 0
    }
    fn has_irq(&self) -> bool {
        self.has_irq
    }
    fn can_transmit(&mut self) -> bool {
        // Reclaim descriptors the card has finished with.
        while self.tx_clean != self.tx_tail && unsafe { Self::word(&self.tx_ring, self.tx_clean, 3).read_volatile() } & DD != 0 {
            self.tx_clean = (self.tx_clean + 1) % NTX;
        }
        (self.tx_tail + 1) % NTX != self.tx_clean
    }
    fn transmit(&mut self, frame: &[u8]) -> bool {
        if frame.len() > MAX_FRAME || !self.can_transmit() {
            return false;
        }
        let i = self.tx_tail;
        let off = i * BUF;
        self.tx_bufs.as_mut_slice()[off..off + frame.len()].copy_from_slice(frame);
        let (pa, len) = ((self.tx_bufs.pa + off) as u64, frame.len() as u32);
        for (w, v) in [pa as u32, (pa >> 32) as u32, TX_FRAME | len, len << 14].into_iter().enumerate() {
            unsafe { Self::word(&self.tx_ring, i, w).write_volatile(v) };
        }
        dma_barrier();
        self.tx_tail = (i + 1) % NTX;
        wr(self.mmio, TXQ + TAIL, self.tx_tail as u32);
        true
    }
    fn receive(&mut self) -> Option<Vec<u8>> {
        loop {
            let i = self.rx_next;
            let status = unsafe { Self::word(&self.rx_ring, i, 2).read_volatile() };
            if status & DD == 0 {
                self.give_back();
                return None;
            }
            dma_barrier();
            let len = unsafe { Self::word(&self.rx_ring, i, 3).read_volatile() } as usize & 0xffff;
            // Frames never span buffers (2 KiB > max frame), so a descriptor
            // without EOP or with errors is dropped.
            let ok = status & RX_EOP != 0 && status & RX_ERRORS == 0 && len <= BUF;
            let frame = ok.then(|| self.rx_bufs.as_slice()[i * BUF..i * BUF + len].to_vec());
            self.offer(i);
            self.rx_next = (i + 1) % NRX;
            if self.rx_next.is_multiple_of(NRX / 2) {
                self.give_back();
            }
            if frame.is_some() {
                return frame;
            }
        }
    }
}

pub fn init() {
    // 82576 with copper, fibre and SerDes, I350 and I210 with copper.
    for pci in crate::drivers::pci::find(|d| d.vendor == 0x8086 && matches!(d.device, 0x10c9 | 0x10e6 | 0x10e7 | 0x1521 | 0x1533)) {
        probe(pci);
    }
}

/// Where a queue has its ring.
fn set_ring(mmio: usize, queue: usize, ring: &DmaBuf, n: usize) {
    wr(mmio, queue + BASE_LOW, ring.pa as u32);
    wr(mmio, queue + BASE_HIGH, (ring.pa as u64 >> 32) as u32);
    wr(mmio, queue + LENGTH, (n * 16) as u32);
    wr(mmio, queue + HEAD, 0);
    wr(mmio, queue + TAIL, 0);
}

/// Switches a queue on. The tail may move only after that.
fn enable(mmio: usize, queue: usize) -> bool {
    wr(mmio, queue + DCTL, rd(mmio, queue + DCTL) | DCTL_ENABLE);
    spin_until(10, || rd(mmio, queue + DCTL) & DCTL_ENABLE != 0)
}

/// Lets the PHY negotiate the link anew. A real one does so by itself after a reset, QEMU's does not.
fn negotiate(mmio: usize) {
    // The PHY is left alone while the card sets it up; there is a bit for each port. QEMU has none.
    let port = rd(mmio, STATUS) >> 2 & 3;
    spin_until(100, || rd(mmio, EEMNGCTL) & 1 << (18 + port) != 0);
    let run = |command: u32| {
        wr(mmio, MDIC, MDIC_PCTRL | command);
        let done = spin_until(10, || rd(mmio, MDIC) & MDIC_READY != 0);
        Some(rd(mmio, MDIC)).filter(|v| done && v & MDIC_ERROR == 0)
    };
    // Cards for fibre have no PHY that answers.
    if let Some(v) = run(MDIC_READ) {
        run(MDIC_WRITE | v & 0xffff | PCTRL_AUTO | PCTRL_RESTART);
    }
}

fn probe(pci: PciDevice) {
    pci.enable(false);
    let Some(mmio) = pci.map_bar(0) else {
        klog!("igb: BAR0 is not memory mapped");
        return;
    };
    // Reset the controller and mask all interrupts.
    let quiet = || {
        wr(mmio, IMC, 0xffff_ffff);
        wr(mmio, EIMC, 0xffff_ffff);
        rd(mmio, ICR);
    };
    quiet();
    wr(mmio, CTRL, rd(mmio, CTRL) | CTRL_RST);
    crate::hal::udelay(1000);
    // The card then reads its address from its own memory and marks it as valid. (That the reading
    // is over is also in EECD, but QEMU never says so there.)
    if !spin_until(100, || rd(mmio, CTRL) & CTRL_RST == 0 && rd(mmio, RAH0) & RAH_VALID != 0) {
        klog!("igb: the card does not come back from a reset");
        return;
    }
    quiet();
    wr(mmio, CTRL, rd(mmio, CTRL) | CTRL_SLU);
    let (low, high) = (rd(mmio, RAL0).to_le_bytes(), rd(mmio, RAH0).to_le_bytes());
    let mac = [low[0], low[1], low[2], low[3], high[0], high[1]];
    if mac == [0; 6] || mac[0] & 1 != 0 {
        klog!("igb: the card has no address");
        return;
    }
    for i in 0..128 {
        wr(mmio, MTA + i * 4, 0);
    }

    let (Some(rx_ring), Some(tx_ring), Some(rx_bufs), Some(tx_bufs)) =
        (DmaBuf::new(NRX * 16), DmaBuf::new(NTX * 16), DmaBuf::new(NRX * BUF), DmaBuf::new(NTX * BUF))
    else {
        klog!("igb: out of memory");
        return;
    };
    let mut dev = Igb { mmio, rx_ring, tx_ring, rx_bufs, tx_bufs, rx_next: 0, rx_tail: NRX - 1, tx_tail: 0, tx_clean: 0, mac, has_irq: false };
    (0..NRX).for_each(|i| dev.offer(i));
    dma_barrier();

    set_ring(mmio, RXQ, &dev.rx_ring, NRX);
    wr(mmio, RXQ + SRRCTL, SRRCTL_ONE_BUFFER);
    set_ring(mmio, TXQ, &dev.tx_ring, NTX);
    if !enable(mmio, RXQ) || !enable(mmio, TXQ) {
        klog!("igb: a queue does not start");
        return;
    }
    // Broadcast and multicast accept (IPv6 neighbour discovery needs the
    // all-nodes and solicited-node groups), strip CRC.
    wr(mmio, RCTL, RCTL_EN | RCTL_BAM | RCTL_MPE | RCTL_SECRC);
    wr(mmio, TCTL, TCTL_EN | TCTL_PSP | (0x10 << 4));
    wr(mmio, RXQ + TAIL, (NRX - 1) as u32);

    let kind = pci.setup_irq(irq, mmio);
    dev.has_irq = kind.is_some();
    if kind == Some("MSI-X") {
        // What queue 0 receives is vector 0, which clears itself.
        wr(mmio, GPIE, GPIE_MSIX);
        wr(mmio, IVAR0, IVAR_VALID);
        wr(mmio, EIAC, 1);
        wr(mmio, EICR, 1);
        wr(mmio, EIMS, 1);
    } else if dev.has_irq {
        wr(mmio, IMS, INT_RXDW | INT_RXO | INT_LSC);
    }
    negotiate(mmio);
    klog!("igb: {:04x} with {} rx / {} tx descriptors ({})", pci.device, NRX, NTX, kind.unwrap_or("polled"));
    device::register(Box::new(dev));
}
