//! What the tests share: a volume in memory, numbers by chance, and the parts
//! of the format written down a second time, from the specification.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};

use exfat::{BlockDev, Error, ExFat, Node, format};

pub const MB: usize = 1 << 20;

/// A volume in memory. After `left` calls it stops, so that nothing runs for ever.
pub struct MemDev {
    pub data: RefCell<Vec<u8>>,
    pub left: Cell<u64>,
    /// Writes until the power goes.
    pub writes: Cell<u64>,
}

impl MemDev {
    pub fn new(data: Vec<u8>) -> MemDev {
        MemDev { data: RefCell::new(data), left: Cell::new(u64::MAX), writes: Cell::new(u64::MAX) }
    }

    fn place(&self, lba: u64, len: usize) -> Result<std::ops::Range<usize>, ()> {
        assert_eq!(len % 512, 0);
        self.left.set(self.left.get().checked_sub(1).expect("this does not come to an end"));
        let start = usize::try_from(lba).ok().and_then(|l| l.checked_mul(512)).ok_or(())?;
        let end = start.checked_add(len).filter(|e| *e <= self.data.borrow().len()).ok_or(())?;
        Ok(start..end)
    }
}

impl BlockDev for MemDev {
    fn read(&self, lba: u64, buf: &mut [u8]) -> Result<(), ()> {
        buf.copy_from_slice(&self.data.borrow()[self.place(lba, buf.len())?]);
        Ok(())
    }
    fn write(&self, lba: u64, buf: &[u8]) -> Result<(), ()> {
        self.writes.set(self.writes.get().checked_sub(1).ok_or(())?);
        let at = self.place(lba, buf.len())?;
        self.data.borrow_mut()[at].copy_from_slice(buf);
        Ok(())
    }
    fn sectors(&self) -> u64 {
        self.data.borrow().len() as u64 / 512
    }
}

pub type Fs = ExFat<MemDev>;

/// A new volume of `bytes` with clusters of `sectors`.
pub fn made(bytes: usize, sectors: u32) -> Vec<u8> {
    let dev = MemDev::new(vec![0xA5; bytes]);
    format(&dev, "TEST", sectors, 0x1234_5678).unwrap();
    dev.data.into_inner()
}

pub fn mount(data: Vec<u8>) -> Fs {
    let mut fs = ExFat::mount(MemDev::new(data)).unwrap();
    fs.set_clock(|| 1_700_000_001);
    fs
}

pub fn image(fs: Fs) -> Vec<u8> {
    fs.into_inner().data.into_inner()
}

/// Nothing is wrong, neither now nor after mounting again.
pub fn sound(fs: Fs) -> Fs {
    let mut fs = mount(image(fs));
    let r = fs.check(false).unwrap();
    assert!(r.is_clean(), "{}", r.to_text());
    fs
}

pub fn find(fs: &mut Fs, path: &str) -> Result<Node, Error> {
    path.split('/').filter(|p| !p.is_empty()).try_fold(fs.root(), |n, p| fs.lookup(n, p))
}

pub fn contents(fs: &mut Fs, n: Node) -> Vec<u8> {
    let mut all = vec![0xEE; fs.meta(n).unwrap().size as usize];
    assert_eq!(fs.read(n, 0, &mut all).unwrap(), all.len());
    assert_eq!(fs.read(n, all.len() as u64, &mut [0; 10]).unwrap(), 0);
    all
}

pub fn put(fs: &mut Fs, dir: Node, name: &str, data: &[u8]) -> Node {
    let n = fs.create(dir, name, false).unwrap();
    assert_eq!(fs.write(n, 0, data).unwrap(), data.len());
    n
}

/// xorshift64*
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

// ---- the format ----

pub fn u32_at(d: &[u8], at: usize) -> usize {
    u32::from_le_bytes(d[at..at + 4].try_into().unwrap()) as usize
}

pub fn set_u32(d: &mut [u8], at: usize, v: u32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Where cluster `c` begins, in bytes.
pub fn cluster(d: &[u8], c: usize) -> usize {
    ((u32_at(d, 88) + ((c - 2) << d[109])) << d[108]).to_owned()
}

pub fn root(d: &[u8]) -> usize {
    cluster(d, u32_at(d, 96))
}

/// Where the entry of cluster `c` in the FAT is, in bytes.
pub fn fat(d: &[u8], c: usize) -> usize {
    (u32_at(d, 80) << d[108]) + 4 * c
}

/// The checksum of a boot region, written to its last sector (figure 1 of the specification).
pub fn seal_boot(d: &mut [u8], region: usize) {
    let sector = 1 << d[region + 108];
    let mut sum = 0u32;
    for i in 0..11 * sector {
        if !matches!(i, 106 | 107 | 112) {
            sum = (if sum & 1 != 0 { 0x8000_0000 } else { 0 }) + (sum >> 1);
            sum = sum.wrapping_add(d[region + i].into());
        }
    }
    (0..sector / 4).for_each(|i| set_u32(d, region + 11 * sector + 4 * i, sum));
}

/// The checksum of the entries of a file at `at` (figure 2).
pub fn seal_set(d: &mut [u8], at: usize) {
    let mut sum = 0u16;
    for i in 0..32 * (usize::from(d[at + 1]) + 1) {
        if i != 2 && i != 3 {
            sum = (if sum & 1 != 0 { 0x8000 } else { 0 }) + (sum >> 1);
            sum = sum.wrapping_add(d[at + i].into());
        }
    }
    d[at + 2..at + 4].copy_from_slice(&sum.to_le_bytes());
}

/// Where the entries of the file `index` in the root are. The first cluster of the root is enough.
pub fn set_in_root(d: &[u8], index: usize) -> usize {
    let files = (root(d)..root(d) + (512 << d[109])).step_by(32).filter(|at| d[*at] == 0x85);
    files.into_iter().nth(index).unwrap()
}
