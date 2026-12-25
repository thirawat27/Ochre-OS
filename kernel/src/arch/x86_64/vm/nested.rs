//! The memory of a machine: a table from its addresses to pages that were given to it, and to
//! nothing else. The processor walks it below the page tables of the machine itself.

use alloc::vec::Vec;

use crate::mm::{PAGE_SIZE, frame, p2v};

/// Present, writable, and for "users": the processor looks at every access of a machine as one.
const ENTRY: u64 = 0b111;
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;

pub struct Memory {
    root: usize,
    tables: Vec<usize>,
    /// Pages with their address in the machine.
    pages: Vec<(usize, usize)>,
}

impl Memory {
    pub fn new() -> Option<Memory> {
        let root = frame::alloc_zeroed()?;
        Some(Memory { root, tables: Vec::from([root]), pages: Vec::new() })
    }

    pub fn root(&self) -> usize {
        self.root
    }

    /// Gives the machine an empty page at `address`. `None`: no memory left.
    pub fn add(&mut self, address: usize) -> Option<()> {
        let address = address & !(PAGE_SIZE - 1);
        if self.page(address).is_some() {
            return Some(());
        }
        let mut table = self.root;
        for level in [3, 2, 1] {
            let entry = entry(table, address, level);
            // SAFETY: a table of this machine, which does not run now.
            let old = unsafe { entry.read_volatile() };
            table = if old == 0 {
                let new = frame::alloc_zeroed()?;
                self.tables.push(new);
                unsafe { entry.write_volatile(new as u64 | ENTRY) };
                new
            } else {
                (old & ADDRESS) as usize
            };
        }
        let page = frame::alloc_zeroed()?;
        self.pages.push((address, page));
        unsafe { entry(table, address, 0).write_volatile(page as u64 | ENTRY) };
        Some(())
    }

    fn page(&self, address: usize) -> Option<usize> {
        self.pages.iter().find(|p| p.0 == address).map(|p| p.1)
    }

    /// Where the kernel finds `address`, and how much follows it in the page.
    fn place(&self, address: usize) -> Option<(*mut u8, usize)> {
        let offset = address % PAGE_SIZE;
        Some(((p2v(self.page(address - offset)?) + offset) as *mut u8, PAGE_SIZE - offset))
    }

    /// `false` if a part of it is not memory of the machine.
    pub fn write(&self, mut address: usize, mut data: &[u8]) -> bool {
        while !data.is_empty() {
            let Some((to, room)) = self.place(address) else { return false };
            let n = room.min(data.len());
            // SAFETY: `n` bytes in a page that belongs to this machine.
            unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), to, n) };
            (address, data) = (address + n, &data[n..]);
        }
        true
    }

    pub fn read(&self, mut address: usize, data: &mut [u8]) -> bool {
        let mut done = 0;
        while done < data.len() {
            let Some((from, room)) = self.place(address) else { return false };
            let n = room.min(data.len() - done);
            // SAFETY: as in `write`.
            unsafe { core::ptr::copy_nonoverlapping(from, data[done..].as_mut_ptr(), n) };
            (address, done) = (address + n, done + n);
        }
        true
    }
}

fn entry(table: usize, address: usize, level: usize) -> *mut u64 {
    let index = (address >> (12 + 9 * level)) & 511;
    (p2v(table) as *mut u64).wrapping_add(index)
}

impl Drop for Memory {
    fn drop(&mut self) {
        let pages = self.pages.iter().map(|p| p.1);
        pages.chain(self.tables.iter().copied()).for_each(frame::free);
    }
}
