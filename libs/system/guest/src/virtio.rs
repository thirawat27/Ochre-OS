//! A network card of virtio 1 ("Virtual I/O Device (VIRTIO)", 4.1 and 5.1), which a machine finds
//! on its PCI bus: the cable from Ochre to the machine.
//!
//! All registers are ports, so that nobody has to understand an instruction of the machine. Only
//! the table of MSI-X must be memory: that is a page of the machine itself, read when there is an
//! interrupt for it.
//!
//! What the machine writes into its memory is not believed: every length and address is checked,
//! and a list of buffers that goes in a circle ends.

use alloc::vec::Vec;

use crate::pci::{self, Config};

/// The memory of a machine. `false`: a part of it does not exist.
pub trait Memory {
    fn read(&self, at: usize, to: &mut [u8]) -> bool;
    fn write(&self, at: usize, from: &[u8]) -> bool;
}

const QUEUES: usize = 2;
/// What the machine gets goes into the first, what it sends comes from the second.
const TO_MACHINE: usize = 0;
const FROM_MACHINE: usize = 1;
const LONGEST_QUEUE: u16 = 256;
/// A frame with its header of virtio.
const HEADER: usize = 12;
const LONGEST_FRAME: usize = 1514 + 4;

/// Its MAC address and whether there is a cable; and that this is version 1.
const FEATURES: u64 = 1 << 5 | 1 << 16 | 1 << 32;

// The parts of the ports.
pub const PORTS: u16 = 0x80;
const INTERRUPT: u16 = 0x38;
const NOTIFY: u16 = 0x3c;
const DEVICE: u16 = 0x40;

const MSIX_ENTRIES: u16 = 3;
const NO_VECTOR: u16 = 0xffff;

#[derive(Debug, Clone, Copy, Default)]
struct Queue {
    size: u16,
    vector: u16,
    on: bool,
    /// Buffers, those that the machine offers, and those that it gets back.
    places: [u64; 3],
    seen: u16,
    done: u16,
}

#[derive(Debug)]
pub struct Net {
    config: Config,
    msix: usize,
    mac: [u8; 6],
    ports: u16,
    table: usize,
    status: u8,
    chosen_offer: u32,
    chosen_answer: u32,
    answer: u64,
    config_vector: u16,
    chosen: u16,
    queues: [Queue; QUEUES],
    /// The entries of the table that are to be told, a bit for each.
    raised: u16,
}

impl Net {
    /// `ports`: the first of [`PORTS`]. `table`: a page of the machine, for the table of MSI-X.
    pub fn new(mac: [u8; 6], ports: u16, table: usize) -> Self {
        let mut c = Config::new(0x1af4, 0x1041, 0x02_0000);
        c.bar(0, 1, ports as u32, PORTS as u32);
        c.bar(1, 0, table as u32, 4096);
        // Which part of which ports is what: the third is followed by a factor, which is 0 here,
        // so that all queues have the same port.
        for (kind, at, len) in [(1u8, 0, INTERRUPT), (3, INTERRUPT, 1), (2, NOTIFY, 2), (4, DEVICE, 8)] {
            let len_of_all = if kind == 2 { 20 } else { 16 };
            let mut body = alloc::vec![len_of_all, kind, 0, 0, 0, 0];
            body.extend((at as u32).to_le_bytes());
            body.extend((len as u32).to_le_bytes());
            body.resize(len_of_all as usize - 2, 0);
            c.capability(9, &body);
        }
        let mut body = (MSIX_ENTRIES - 1).to_le_bytes().to_vec();
        body.extend(1u32.to_le_bytes());
        body.extend(0x801u32.to_le_bytes());
        let msix = c.capability(17, &body);
        // On, and all held back.
        c.let_write(msix + 3, &[0b1100_0000]);
        Self {
            config: c,
            msix,
            mac,
            ports,
            table,
            status: 0,
            chosen_offer: 0,
            chosen_answer: 0,
            answer: 0,
            config_vector: NO_VECTOR,
            chosen: 0,
            queues: [Self::EMPTY; QUEUES],
            raised: 0,
        }
    }

    const EMPTY: Queue = Queue { size: LONGEST_QUEUE, vector: NO_VECTOR, on: false, places: [0; 3], seen: 0, done: 0 };

    fn reset(&mut self) {
        (self.status, self.answer, self.config_vector, self.raised) = (0, 0, NO_VECTOR, 0);
        self.queues = [Self::EMPTY; QUEUES];
    }

    /// The driver of the machine is there.
    pub fn is_ready(&self) -> bool {
        self.status & 0b100 != 0
    }

    pub fn is_mine(&self, port: u16) -> bool {
        (self.ports..self.ports + PORTS).contains(&port)
    }

    pub fn read_port(&mut self, port: u16, bytes: u8) -> u32 {
        let at = port - self.ports;
        let q = self.queues.get(self.chosen as usize).copied().unwrap_or_default();
        let half = |v: u64, which: u16| (v >> (which * 32)) as u32;
        match at {
            0x00 => self.chosen_offer,
            0x04 => FEATURES.checked_shr(self.chosen_offer.saturating_mul(32)).unwrap_or(0) as u32,
            0x08 => self.chosen_answer,
            0x0c => self.answer.checked_shr(self.chosen_answer.saturating_mul(32)).unwrap_or(0) as u32,
            0x10 => self.config_vector as u32,
            0x12 => QUEUES as u32,
            0x14 => self.status as u32,
            0x16 => self.chosen as u32,
            0x18 => q.size as u32,
            0x1a => q.vector as u32,
            0x1c => q.on as u32,
            0x20..0x38 if at.is_multiple_of(4) => half(q.places[(at as usize - 0x20) / 8], at / 4 % 2),
            DEVICE..0x48 => {
                // The address, and that the cable is in.
                let all = [&self.mac[..], &[1, 0]].concat();
                let from = (at - DEVICE) as usize;
                all[from..].iter().take(bytes as usize).rev().fold(0, |v, b| v << 8 | *b as u32)
            }
            _ => 0,
        }
    }

    /// `true`: there may be something in the queues.
    pub fn write_port(&mut self, port: u16, v: u32) -> bool {
        let at = port - self.ports;
        let known = |v: u32| if v < MSIX_ENTRIES as u32 { v as u16 } else { NO_VECTOR };
        match at {
            0x00 => self.chosen_offer = v,
            0x08 => self.chosen_answer = v,
            0x0c if self.chosen_answer < 2 => {
                let by = self.chosen_answer * 32;
                self.answer = self.answer & !(0xffff_ffff << by) | (v as u64) << by & FEATURES;
            }
            0x10 => self.config_vector = known(v),
            0x14 if v as u8 == 0 => self.reset(),
            0x14 => self.status = v as u8,
            0x16 => self.chosen = v as u16,
            NOTIFY => return true,
            _ => {
                let Some(q) = self.queues.get_mut(self.chosen as usize) else { return false };
                match at {
                    0x1a => q.vector = known(v),
                    _ if q.on => {}
                    0x18 if (v as u16).is_power_of_two() && v as u16 <= LONGEST_QUEUE => q.size = v as u16,
                    0x1c => q.on = v == 1,
                    0x20..0x38 if at.is_multiple_of(4) => {
                        let by = at / 4 % 2 * 32;
                        let p = &mut q.places[(at as usize - 0x20) / 8];
                        *p = *p & !(0xffff_ffff << by) | (v as u64) << by;
                    }
                    _ => {}
                }
            }
        }
        false
    }

    /// The frames that the machine has sent.
    pub fn sent(&mut self, m: &impl Memory) -> Vec<Vec<u8>> {
        let mut all = Vec::new();
        while let Some((head, buffers)) = self.next(FROM_MACHINE, m) {
            let mut data = Vec::new();
            for &(at, len, _) in buffers.iter().filter(|b| !b.2) {
                let len = (len as usize).min(HEADER + LONGEST_FRAME - data.len());
                let from = data.len();
                data.resize(from + len, 0);
                if !m.read(at, &mut data[from..]) {
                    data.clear();
                    break;
                }
            }
            if data.len() > HEADER + 14 {
                all.push(data.split_off(HEADER));
            }
            self.give_back(FROM_MACHINE, head, 0, m);
        }
        all
    }

    /// Whether the machine has a buffer for one more frame.
    pub fn has_room(&self, m: &impl Memory) -> bool {
        self.offered(TO_MACHINE, m).is_some_and(|n| n != self.queues[TO_MACHINE].seen)
    }

    /// Puts a frame into a buffer of the machine. `false`: there is none, or it is too small.
    pub fn deliver(&mut self, frame: &[u8], m: &impl Memory) -> bool {
        let Some((head, buffers)) = self.next(TO_MACHINE, m) else { return false };
        let mut data = alloc::vec![0; HEADER];
        // It lies in one buffer.
        data[10] = 1;
        data.extend(frame);
        let mut done = 0;
        for &(at, len, _) in buffers.iter().filter(|b| b.2) {
            let n = (len as usize).min(data.len() - done);
            if !m.write(at, &data[done..done + n]) {
                break;
            }
            done += n;
        }
        let whole = done == data.len();
        self.give_back(TO_MACHINE, head, if whole { done as u32 } else { 0 }, m);
        whole
    }

    /// How many buffers the machine has offered so far.
    fn offered(&self, queue: usize, m: &impl Memory) -> Option<u16> {
        let q = &self.queues[queue];
        let mut n = [0; 2];
        (q.on && self.is_ready() && m.read(place(q.places[1], 2), &mut n)).then_some(u16::from_le_bytes(n))
    }

    /// The next list of buffers: its number, then place, length, and whether it is to be written.
    #[allow(clippy::type_complexity)]
    fn next(&mut self, queue: usize, m: &impl Memory) -> Option<(u16, Vec<(usize, u32, bool)>)> {
        const MORE: u16 = 1;
        const TO_WRITE: u16 = 2;
        if self.offered(queue, m)? == self.queues[queue].seen {
            return None;
        }
        let q = &mut self.queues[queue];
        let mut head = [0; 2];
        if !m.read(place(q.places[1], 4 + (q.seen % q.size) as usize * 2), &mut head) {
            return None;
        }
        q.seen = q.seen.wrapping_add(1);
        let head = u16::from_le_bytes(head);
        let (mut n, mut all) = (head, Vec::new());
        // No list is longer than the queue.
        for _ in 0..q.size {
            let mut d = [0; 16];
            if n >= q.size || !m.read(place(q.places[0], n as usize * 16), &mut d) {
                break;
            }
            let word = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
            let at = u64::from_le_bytes(core::array::from_fn(|i| d[i]));
            all.push((at as usize, u32::from_le_bytes(core::array::from_fn(|i| d[8 + i])), word(12) & TO_WRITE != 0));
            if word(12) & MORE == 0 {
                break;
            }
            n = word(14);
        }
        Some((head, all))
    }

    fn give_back(&mut self, queue: usize, head: u16, len: u32, m: &impl Memory) {
        let q = &mut self.queues[queue];
        let at = |n| place(q.places[2], n);
        let mut entry = [0; 8];
        entry[..2].copy_from_slice(&head.to_le_bytes());
        entry[4..].copy_from_slice(&len.to_le_bytes());
        m.write(at(4 + (q.done % q.size) as usize * 8), &entry);
        q.done = q.done.wrapping_add(1);
        m.write(at(2), &q.done.to_le_bytes());
        // The machine may say that it looks by itself.
        let mut flags = [0; 2];
        let silent = m.read(place(q.places[1], 0), &mut flags) && flags[0] & 1 != 0;
        if !silent && q.vector != NO_VECTOR {
            self.raised |= 1 << q.vector;
        }
    }

    /// The interrupts for the machine now. One that it holds back waits.
    pub fn interrupts(&mut self, m: &impl Memory) -> Vec<u8> {
        let control = self.config.bytes[self.msix + 3];
        let mut all = Vec::new();
        if self.raised == 0 || control >> 6 != 0b10 {
            return all;
        }
        let raised = self.raised;
        for i in (0..MSIX_ENTRIES).filter(|i| raised & 1 << i != 0) {
            let mut entry = [0; 16];
            if m.read(self.table + i as usize * 16, &mut entry)
                && let Some(v) = pci::vector(&entry)
            {
                self.raised &= !(1 << i);
                all.push(v);
            }
        }
        all
    }
}

/// `n` bytes into a ring of the machine. A place that is no memory is found out when it is used.
fn place(ring: u64, n: usize) -> usize {
    (ring as usize).wrapping_add(n)
}

impl pci::Device for Net {
    fn read(&mut self, at: u8, bytes: u8) -> u32 {
        self.config.read(at, bytes)
    }
    fn write(&mut self, at: u8, bytes: u8, v: u32) {
        self.config.write(at, bytes, v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pci::Device;
    use core::cell::RefCell;

    struct Ram(RefCell<Vec<u8>>);
    impl Memory for Ram {
        fn read(&self, at: usize, to: &mut [u8]) -> bool {
            let r = self.0.borrow();
            let Some(from) = at.checked_add(to.len()).and_then(|end| r.get(at..end)) else { return false };
            to.copy_from_slice(from);
            true
        }
        fn write(&self, at: usize, from: &[u8]) -> bool {
            let mut r = self.0.borrow_mut();
            let Some(to) = at.checked_add(from.len()).and_then(|end| r.get_mut(at..end)) else { return false };
            to.copy_from_slice(from);
            true
        }
    }

    const P: u16 = 0xc000;
    const TABLE: usize = 0xf000;
    /// Buffers, offered and given back, for each queue.
    const RINGS: [[u64; 3]; 2] = [[0x1000, 0x2000, 0x3000], [0x4000, 0x5000, 0x6000]];

    /// A card whose driver has done all that one does.
    fn ready() -> (Net, Ram) {
        let ram = Ram(RefCell::new(alloc::vec![0; 0x1_0000]));
        let mut n = Net::new([2, 0, 0, 0, 0, 9], P, TABLE);
        n.write_port(P + 0x14, 3);
        for half in 0..2 {
            n.write_port(P, half);
            let offered = n.read_port(P + 4, 4);
            n.write_port(P + 8, half);
            n.write_port(P + 0xc, offered);
        }
        for (i, places) in RINGS.iter().enumerate() {
            n.write_port(P + 0x16, i as u32);
            n.write_port(P + 0x18, 8);
            n.write_port(P + 0x1a, i as u32 + 1);
            for (j, p) in places.iter().enumerate() {
                n.write_port(P + 0x20 + j as u16 * 8, *p as u32);
            }
            n.write_port(P + 0x1c, 1);
            ram.write(TABLE + (i + 1) * 16 + 8, &[0x40 + i as u8]);
        }
        n.write_port(P + 0x14, 0xf);
        let msix = n.msix as u8;
        n.write(msix + 2, 2, 0x8000);
        (n, ram)
    }

    fn buffer(ram: &Ram, queue: usize, n: u16, at: u64, len: u32, flags: u16, next: u16) {
        let mut d = at.to_le_bytes().to_vec();
        d.extend(len.to_le_bytes());
        d.extend(flags.to_le_bytes());
        d.extend(next.to_le_bytes());
        ram.write(RINGS[queue][0] as usize + n as usize * 16, &d);
    }

    fn offer(ram: &Ram, queue: usize, count: u16, heads: &[u16]) {
        let at = RINGS[queue][1] as usize;
        for (i, h) in heads.iter().enumerate() {
            ram.write(at + 4 + ((count as usize - heads.len() + i) % 8) * 2, &h.to_le_bytes());
        }
        ram.write(at + 2, &count.to_le_bytes());
    }

    #[test]
    fn a_driver_finds_the_card() {
        let (mut n, _) = ready();
        assert_eq!(n.answer, FEATURES);
        assert_eq!((n.read_port(P + 0x40, 4), n.read_port(P + 0x44, 2), n.read_port(P + 0x46, 2)), (2, 0x900, 1));
        assert!(n.is_ready() && n.is_mine(P + 0x7f) && !n.is_mine(P + 0x80));
        // Five capabilities, and the last is MSI-X with 3 entries.
        let (mut at, mut ids) = (n.read(0x34, 1), Vec::new());
        while at != 0 {
            ids.push(n.read(at as u8, 1));
            at = n.read(at as u8 + 1, 1);
        }
        assert_eq!(ids, [9, 9, 9, 9, 17]);
        assert_eq!(n.read(n.msix as u8 + 2, 2), 0x8002);
        n.write_port(P + 0x14, 0);
        assert!(!n.is_ready());
        // A queue that does not exist has the length 0.
        n.write_port(P + 0x16, 2);
        assert_eq!(n.read_port(P + 0x18, 2), 0);
    }

    #[test]
    fn frames_go_both_ways() {
        let (mut n, ram) = ready();
        assert!(!n.has_room(&ram) && !n.deliver(&[1; 60], &ram));
        buffer(&ram, 0, 0, 0x8000, 40, 3, 1);
        buffer(&ram, 0, 1, 0x9000, 2000, 2, 0);
        offer(&ram, 0, 1, &[0]);
        assert!(n.has_room(&ram) && n.deliver(&[5; 60], &ram));
        let mut there = [0; 32];
        assert!(ram.read(0x9000, &mut there) && there == [5; 32] && !n.has_room(&ram));
        let mut done = [0; 12];
        ram.read(RINGS[0][2] as usize, &mut done);
        assert_eq!(done, [0, 0, 1, 0, 0, 0, 0, 0, 72, 0, 0, 0]);
        assert_eq!((n.interrupts(&ram), n.interrupts(&ram)), (alloc::vec![0x40], alloc::vec![]));

        ram.write(0xa000, &[7; 100]);
        buffer(&ram, 1, 3, 0xa000, 12, 1, 4);
        buffer(&ram, 1, 4, 0xa000, 64, 0, 0);
        offer(&ram, 1, 2, &[3, 3]);
        // The driver holds the interrupt back for a while.
        ram.write(TABLE + 2 * 16 + 12, &[1]);
        assert_eq!(n.sent(&ram), [[7; 64], [7; 64]]);
        assert!(n.interrupts(&ram).is_empty());
        ram.write(TABLE + 2 * 16 + 12, &[0]);
        assert_eq!(n.interrupts(&ram), [0x41]);
    }

    #[test]
    fn nonsense_of_the_machine_does_no_harm() {
        let (mut n, ram) = ready();
        // A circle, a place outside of the memory, a number that does not exist, a huge length.
        buffer(&ram, 1, 0, 0xa000, 4, 1, 0);
        buffer(&ram, 1, 1, u64::MAX - 3, 100, 0, 0);
        buffer(&ram, 1, 2, 0xa000, u32::MAX, 0, 0);
        offer(&ram, 1, 4, &[0, 1, 200, 2]);
        let all = n.sent(&ram);
        assert_eq!(all.iter().map(Vec::len).collect::<Vec<_>>(), [20, LONGEST_FRAME]);
        // Nothing to write into, or not enough.
        buffer(&ram, 0, 0, 0x8000, 20, 2, 0);
        buffer(&ram, 0, 1, 0x8000, 2000, 0, 0);
        offer(&ram, 0, 2, &[0, 1]);
        assert!(!n.deliver(&[1; 60], &ram) && !n.deliver(&[1; 60], &ram));
        // Queues at the end of all addresses.
        n.write_port(P + 0x14, 0);
        n.write_port(P + 0x16, 1);
        for at in (0x20..0x38).step_by(4) {
            n.write_port(P + at, u32::MAX - 1);
        }
        n.write_port(P + 0x1c, 1);
        n.write_port(P + 0x14, 0xf);
        assert!(n.sent(&ram).is_empty());
    }
}
