//! The PCI bus of a machine, read and written through the two ports of a PC. A device on it either
//! is made up here, or is a real one behind the same rules.

use alloc::boxed::Box;
use alloc::vec::Vec;

pub const ADDRESS_PORT: u16 = 0xcf8;
pub const DATA_PORT: u16 = 0xcfc;

pub trait Device: Send {
    /// `bytes` is 1, 2 or 4, and `at` a multiple of it below 256.
    fn read(&mut self, at: u8, bytes: u8) -> u32;
    fn write(&mut self, at: u8, bytes: u8, v: u32);
}

/// Bus 0. The place of a device in the list is its number.
#[derive(Default)]
pub struct Bus {
    pub devices: Vec<Box<dyn Device>>,
    address: u32,
}

impl core::fmt::Debug for Bus {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Bus({} devices, {:#x})", self.devices.len(), self.address)
    }
}

impl Bus {
    /// The device that is asked for, and where in it.
    fn place(&mut self, port: u16, bytes: u8) -> Option<(&mut Box<dyn Device>, u8)> {
        let within = (port - DATA_PORT) as u8;
        let whole = matches!(bytes, 1 | 2 | 4) && within.is_multiple_of(bytes);
        // On, bus 0, function 0.
        if !whole || self.address >> 31 == 0 || self.address & 0x00ff_0700 != 0 {
            return None;
        }
        let at = self.address as u8 & 0xfc | within;
        Some((self.devices.get_mut(self.address as usize >> 11 & 31)?, at))
    }

    pub fn is_mine(port: u16) -> bool {
        (ADDRESS_PORT..DATA_PORT + 4).contains(&port)
    }

    pub fn read(&mut self, port: u16, bytes: u8) -> u32 {
        if port < DATA_PORT {
            return if (port, bytes) == (ADDRESS_PORT, 4) { self.address } else { u32::MAX };
        }
        self.place(port, bytes).map_or(u32::MAX, |(d, at)| d.read(at, bytes))
    }

    pub fn write(&mut self, port: u16, bytes: u8, v: u32) {
        if port < DATA_PORT {
            if (port, bytes) == (ADDRESS_PORT, 4) {
                self.address = v;
            }
        } else if let Some((d, at)) = self.place(port, bytes) {
            d.write(at, bytes, v);
        }
    }
}

/// The 256 bytes that describe a made-up device: some of them can be written.
#[derive(Debug, Clone)]
pub struct Config {
    pub bytes: [u8; 256],
    writable: [u8; 256],
}

impl Config {
    pub fn new(vendor: u16, device: u16, class: u32) -> Self {
        let mut c = Self { bytes: [0; 256], writable: [0; 256] };
        c.put(0, &vendor.to_le_bytes());
        c.put(2, &device.to_le_bytes());
        c.put(8, &(class << 8 | 1).to_le_bytes());
        c.put(0x2c, &vendor.to_le_bytes());
        c.put(0x2e, &(device & 0x3f).to_le_bytes());
        // Ports, memory, reads by itself, and no interrupt by wire.
        c.let_write(4, &[0b111, 0b100]);
        c
    }

    pub fn put(&mut self, at: usize, v: &[u8]) {
        self.bytes[at..at + v.len()].copy_from_slice(v);
    }
    pub fn let_write(&mut self, at: usize, bits: &[u8]) {
        self.writable[at..at + bits.len()].copy_from_slice(bits);
    }

    /// Ports (`kind` 1) or memory (0) of the device: `size` bytes, a power of two, at `address`.
    pub fn bar(&mut self, n: usize, kind: u8, address: u32, size: u32) {
        self.put(0x10 + n * 4, &(address | kind as u32).to_le_bytes());
        // The bits below the size stay: that is how the size is asked for.
        self.let_write(0x10 + n * 4, &(!(size - 1)).to_le_bytes());
    }

    /// Adds a capability behind the others, and returns where it is.
    pub fn capability(&mut self, id: u8, body: &[u8]) -> usize {
        let (mut link, mut end) = (0x34, 0x40);
        while self.bytes[link] != 0 {
            let at = self.bytes[link] as usize;
            link = at + 1;
            end = at + self.bytes[at + 2] as usize;
        }
        // For the search above every capability here has its length in its third byte, but for that
        // of MSI-X, which is the last.
        let at = end.next_multiple_of(4);
        self.bytes[link] = at as u8;
        self.put(at, &[id, 0]);
        self.put(at + 2, body);
        self.bytes[6] |= 1 << 4;
        at
    }

    pub fn read(&self, at: u8, bytes: u8) -> u32 {
        (0..bytes as usize).fold(0, |v, i| v | (self.bytes[at as usize + i] as u32) << (i * 8))
    }

    pub fn write(&mut self, at: u8, bytes: u8, v: u32) {
        for i in 0..bytes as usize {
            let (place, can) = (at as usize + i, self.writable[at as usize + i]);
            self.bytes[place] = self.bytes[place] & !can | (v >> (i * 8)) as u8 & can;
        }
    }
}

/// An entry of a table of MSI-X, as the machine writes it: the interrupt, if it is let through.
pub fn vector(entry: &[u8; 16]) -> Option<u8> {
    (entry[12] & 1 == 0).then_some(entry[8]).filter(|v| *v >= 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One(Config);
    impl Device for One {
        fn read(&mut self, at: u8, bytes: u8) -> u32 {
            self.0.read(at, bytes)
        }
        fn write(&mut self, at: u8, bytes: u8, v: u32) {
            self.0.write(at, bytes, v)
        }
    }

    #[test]
    fn a_bus_is_asked_through_ports() {
        let mut c = Config::new(0x1af4, 0x1041, 0x02_0000);
        c.bar(0, 1, 0xc000, 256);
        let first = c.capability(9, &[16, 1]);
        assert_eq!((first, c.capability(17, &[2, 0])), (0x40, 0x50));
        let mut b = Bus::default();
        b.devices.push(Box::new(One(c)));
        let mut at = |device: u32, place: u32| {
            b.write(ADDRESS_PORT, 4, 1 << 31 | device << 11 | place);
            (b.read(DATA_PORT, 4), b.read(DATA_PORT + 2, 2), b.read(DATA_PORT + 1, 2))
        };
        assert_eq!(at(0, 0), (0x1041_1af4, 0x1041, u32::MAX));
        assert_eq!(at(1, 0).0, u32::MAX);
        assert_eq!(at(0, 8).0 >> 8, 0x02_0000);
        assert_eq!((at(0, 0x34).0, at(0, 0x40).0 >> 8 & 0xff, at(0, 0x50).0), (0x40, 0x50, 0x0002_0011));
        // How large is it?
        b.write(ADDRESS_PORT, 4, 1 << 31 | 0x10);
        b.write(DATA_PORT, 4, u32::MAX);
        assert_eq!(b.read(DATA_PORT, 4), 0xffff_ff01);
        b.write(DATA_PORT, 4, 0xc000);
        assert_eq!(b.read(DATA_PORT, 4), 0xc001);
        b.write(ADDRESS_PORT, 4, 0);
        assert_eq!(b.read(DATA_PORT, 4), u32::MAX);
    }

    #[test]
    fn an_interrupt_that_is_held_back_is_none() {
        let mut e = [0; 16];
        e[8] = 0x31;
        assert_eq!(vector(&e), Some(0x31));
        e[12] = 1;
        assert_eq!(vector(&e), None);
        assert_eq!(vector(&[0; 16]), None);
    }
}
