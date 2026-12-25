//! A real PCI device in a machine: its configuration space ([`crate::config`]), and its interrupts.
//!
//! The machine never says where an interrupt of the device goes. It sees the registers of MSI and
//! MSI-X as those of any device and writes its own numbers there, which stay here: the device gets
//! those of Ochre, and every interrupt goes through Ochre to the number that the machine wants.

use crate::config::{ConfigSpace, Write};
use crate::pci;
use crate::virtio::Memory;

/// More interrupts than this a device is said not to have.
pub const MOST_INTERRUPTS: usize = 8;

const POWER: u8 = 0x01;
const MSI: u8 = 0x05;
const MSIX: u8 = 0x11;

/// How the machine wants the interrupts of the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    None,
    Msi,
    Msix,
}

/// The real device.
pub trait Function: Send {
    /// 4 bytes of the configuration space.
    fn read(&self, at: u16) -> u32;
    fn write(&mut self, at: u16, bytes: u8, v: u32);
    /// From now on its interrupts come in this way, or not at all.
    fn interrupts(&mut self, kind: Kind);
}

/// Where the table of MSI-X is: the BAR, the place in it, and how many entries are in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    pub bar: u8,
    pub offset: usize,
    pub entries: usize,
}

/// The capabilities of a device: what each is, and where.
fn capabilities(d: &impl Function) -> impl Iterator<Item = (u8, u16)> {
    let has = d.read(4) & 1 << 20 != 0;
    let mut at = if has { d.read(0x34) as u16 & 0xfc } else { 0 };
    core::iter::from_fn(move || {
        (at >= 0x40).then(|| {
            let (v, here) = (d.read(at), at);
            at = (v >> 8) as u16 & 0xfc;
            (v as u8, here)
        })
    })
    .take(48)
}

/// Where the capability for PCI Express is.
pub fn express(d: &impl Function) -> Option<u16> {
    capabilities(d).find(|c| c.0 == crate::config::CAP_PCI_EXPRESS).map(|c| c.1)
}

pub fn table(d: &impl Function) -> Option<Table> {
    let at = capabilities(d).find(|c| c.0 == MSIX)?.1;
    let (control, place) = (d.read(at) >> 16, d.read(at + 4));
    Some(Table { bar: place as u8 & 7, offset: place as usize & !7, entries: (control as usize & 0x7ff) + 1 })
}

pub struct Given<F: Function> {
    pub function: F,
    config: ConfigSpace,
    power: Option<u16>,
    msi: Option<u16>,
    msix: Option<u16>,
    /// What the machine wrote into its 16 bytes of MSI, but for the first two.
    message: [u8; 16],
    /// The upper bits of the control of MSI-X: on, and all held back.
    control: u16,
    /// Where the table of MSI-X is in the memory of the machine.
    table: usize,
    entries: usize,
    /// Interrupts that came and are not told yet.
    came: u32,
}

impl<F: Function> Given<F> {
    /// `None`: it has only interrupts by wire, which are not for a machine.
    pub fn new(function: F, config: ConfigSpace) -> Option<Self> {
        let find = |id| capabilities(&function).find(|c| c.0 == id).map(|c| c.1);
        let (power, msi, msix) = (find(POWER), find(MSI), find(MSIX));
        let (mut at, mut entries) = (0, 0);
        if let Some(t) = table(&function) {
            at = config.bars().iter().find(|b| b.index == t.bar)?.address as usize + t.offset;
            entries = t.entries.min(MOST_INTERRUPTS);
        }
        msi.or(msix)?;
        Some(Self { function, config, power, msi, msix, message: [0; 16], control: 0, table: at, entries, came: 0 })
    }

    fn kind(&self) -> Kind {
        match () {
            _ if self.control & 0x8000 != 0 => Kind::Msix,
            _ if self.message[2] & 1 != 0 => Kind::Msi,
            _ => Kind::None,
        }
    }

    fn in_msi(&self, at: u16) -> bool {
        self.msi.is_some_and(|m| (m..m + 16).contains(&at) && at < m + self.msi_length(m))
    }

    /// With an address of 8 bytes or of 4.
    fn msi_length(&self, at: u16) -> u16 {
        if self.function.read(at) >> 16 & 0x80 != 0 { 16 } else { 12 }
    }

    fn word(&self, at: u16) -> u32 {
        let own = self.config.read(at, 4, |a| self.function.read(a));
        if self.power == Some(at) {
            // It has no way to be sent to sleep: it would wake up without its addresses. A
            // capability of the kind 0 is none.
            return own & 0xffff_ff00;
        }
        if self.power.is_some_and(|p| at == p + 4) {
            return 0;
        }
        if self.msix == Some(at) {
            return own & 0xffff | ((self.control as u32) | (self.entries as u32 - 1)) << 16;
        }
        if self.in_msi(at) {
            let i = (at - self.msi.unwrap_or(at)) as usize;
            let v = u32::from_le_bytes(core::array::from_fn(|n| self.message[i + n]));
            // One interrupt, which cannot be held back; the length of the address is its own.
            return if i == 0 { own & 0xffff | (v >> 16 & 1 | own >> 16 & 0x80) << 16 } else { v };
        }
        own
    }

    /// Something of the device came.
    pub fn interrupt(&mut self, which: u32) {
        self.came |= which;
    }

    pub fn has_interrupts(&self) -> bool {
        self.came != 0
    }

    /// The interrupts for the machine now, one after the other. One that it holds back waits.
    pub fn next_interrupt(&mut self, m: &impl Memory) -> Option<u8> {
        match self.kind() {
            Kind::None => {
                self.came = 0;
                None
            }
            Kind::Msi => {
                let long = self.msi.is_some_and(|m| self.msi_length(m) == 16);
                let v = self.message[if long { 12 } else { 8 }];
                (core::mem::take(&mut self.came) != 0 && v >= 16).then_some(v)
            }
            Kind::Msix if self.control & 0x4000 != 0 => None,
            Kind::Msix => (0..self.entries)
                .filter(|i| self.came & 1 << i != 0)
                .find_map(|i| {
                    let mut entry = [0; 16];
                    let v = m.read(self.table + i * 16, &mut entry).then(|| pci::vector(&entry))??;
                    Some((i, v))
                })
                .map(|(i, v)| {
                    self.came &= !(1 << i);
                    v
                }),
        }
    }
}

impl<F: Function> pci::Device for Given<F> {
    fn read(&mut self, at: u8, bytes: u8) -> u32 {
        let v = self.word(at as u16 & !3) >> (at as u32 % 4 * 8);
        if bytes == 4 { v } else { v & ((1 << (bytes * 8)) - 1) }
    }

    fn write(&mut self, at: u8, bytes: u8, v: u32) {
        let (at, before) = (at as u16, self.kind());
        let word = at & !3;
        if self.power.is_some_and(|p| (p..p + 8).contains(&at)) {
            return;
        }
        if self.msix.is_some_and(|m| (m..m + 12).contains(&at)) {
            // The upper byte of the control, in whatever is written.
            let control = self.msix.unwrap_or(at) + 3;
            if (at..at + bytes as u16).contains(&control) {
                self.control = ((v >> ((control - at) * 8)) as u16 & 0xc0) << 8;
            }
        } else if self.in_msi(word) {
            let i = (at - self.msi.unwrap_or(at)) as usize;
            for (n, b) in self.message[i..].iter_mut().take(bytes as usize).enumerate() {
                *b = (v >> (n * 8)) as u8;
            }
        } else if let Write::Device { offset, width, value } = self.config.write(at, bytes, v) {
            self.function.write(offset, width, value);
        }
        if self.kind() != before {
            self.function.interrupts(self.kind());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Bar;
    use crate::pci::Device;
    use alloc::vec;
    use alloc::vec::Vec;
    use core::cell::RefCell;

    struct Card {
        words: [u32; 64],
        written: Vec<(u16, u8, u32)>,
        kinds: Vec<Kind>,
    }
    impl Function for Card {
        fn read(&self, at: u16) -> u32 {
            self.words[at as usize / 4]
        }
        fn write(&mut self, at: u16, bytes: u8, v: u32) {
            self.written.push((at, bytes, v));
        }
        fn interrupts(&mut self, kind: Kind) {
            self.kinds.push(kind);
        }
    }

    struct Page(RefCell<[u8; 256]>);
    impl Memory for Page {
        fn read(&self, at: usize, to: &mut [u8]) -> bool {
            let from = at - 0xe000_2000;
            to.copy_from_slice(&self.0.borrow()[from..from + to.len()]);
            true
        }
        fn write(&self, _: usize, _: &[u8]) -> bool {
            false
        }
    }

    /// Power at 0x40, MSI at 0x50, MSI-X with 20 entries at 0x70.
    fn card() -> Given<Card> {
        let mut words = [0; 64];
        words[0] = 0x10d3_8086;
        words[1] = 1 << 20;
        words[0x34 / 4] = 0x40;
        words[0x40 / 4] = 0xc823_5001;
        words[0x44 / 4] = 0x2003;
        words[0x50 / 4] = 0x0186_7005;
        words[0x70 / 4] = 0x0013_0011;
        words[0x74 / 4] = 0x2003;
        words[0x78 / 4] = 0x3003;
        let bar = Bar { index: 3, address: 0xe000_0000, size: 0x4000, is64: false, prefetchable: false };
        let config = ConfigSpace::new(vec![bar], false, None, None);
        Given::new(Card { words, written: vec![], kinds: vec![] }, config).unwrap()
    }

    #[test]
    fn the_device_never_sees_the_numbers_of_the_machine() {
        let mut c = card();
        assert_eq!(table(&c.function), Some(Table { bar: 3, offset: 0x2000, entries: 20 }));
        // No sleep, one MSI, and fewer entries than there are.
        assert_eq!((c.read(0x40, 1), c.read(0x41, 1), c.read(0x44, 4)), (0, 0x50, 0));
        assert_eq!((c.read(0x52, 2), c.read(0x72, 2)), (0x80, 7));
        c.write(0x44, 2, 3);
        c.write(0x54, 4, 0xfee0_0000);
        c.write(0x5c, 2, 0x31);
        c.write(0x52, 2, 0x0181);
        assert_eq!((c.read(0x52, 2), c.read(0x54, 4), c.read(0x5c, 2)), (0x81, 0xfee0_0000, 0x31));
        assert!(c.function.written.is_empty());
        assert_eq!(c.function.kinds, [Kind::Msi]);
        let page = Page(RefCell::new([0; 256]));
        assert_eq!(c.next_interrupt(&page), None);
        c.interrupt(1);
        assert_eq!((c.next_interrupt(&page), c.next_interrupt(&page)), (Some(0x31), None));
        // Its own registers it can write.
        c.write(4, 2, 0x106);
        assert_eq!(c.function.written, [(4, 2, 6)]);
    }

    #[test]
    fn interrupts_of_a_table_wait_while_they_are_held_back() {
        let mut c = card();
        let page = Page(RefCell::new([0; 256]));
        let set = |i: usize, vector: u8, held: u8| {
            let mut p = page.0.borrow_mut();
            (p[i * 16 + 8], p[i * 16 + 12]) = (vector, held);
        };
        set(0, 0x41, 1);
        set(2, 0x42, 0);
        c.write(0x70, 4, 0xc000_0000);
        assert_eq!((c.read(0x72, 2), c.function.kinds.clone()), (0xc007, vec![Kind::Msix]));
        c.interrupt(0b101);
        assert_eq!(c.next_interrupt(&page), None);
        c.write(0x72, 2, 0x8000);
        assert_eq!((c.next_interrupt(&page), c.next_interrupt(&page)), (Some(0x42), None));
        set(0, 0x41, 0);
        assert_eq!((c.next_interrupt(&page), c.has_interrupts()), (Some(0x41), false));
        c.interrupt(1);
        c.write(0x73, 1, 0);
        assert_eq!((c.next_interrupt(&page), c.has_interrupts()), (None, false));
        assert_eq!(c.function.kinds, [Kind::Msix, Kind::None]);
    }
}
