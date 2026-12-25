//! The memory of a machine: a table from its addresses to pages that were given to it, and to
//! nothing else. The processor walks it below the page tables of the machine itself.

use alloc::collections::BTreeMap;

use super::table::Table;
use crate::mm::{PAGE_SIZE, frame, p2v};

pub struct Memory {
    table: Table,
    /// Address in the machine, and the page that is there.
    pages: BTreeMap<usize, usize>,
}

impl Memory {
    pub fn new() -> Option<Memory> {
        // Present, writable, and for "users": the processor looks at every access of a machine as
        // one.
        Some(Memory { table: Table::new(|_| 0b111)?, pages: BTreeMap::new() })
    }

    pub fn root(&self) -> usize {
        self.table.root()
    }

    pub fn pages(&self) -> impl Iterator<Item = (usize, usize)> {
        self.pages.iter().map(|p| (*p.0, *p.1))
    }

    /// Gives the machine an empty page at `address`. `None`: no memory left.
    pub fn add(&mut self, address: usize) -> Option<()> {
        let address = address & !(PAGE_SIZE - 1);
        if self.page(address).is_some() {
            return Some(());
        }
        let page = frame::alloc_zeroed()?;
        self.pages.insert(address, page);
        self.table.set(address, page)
    }

    /// Lets the machine use registers of a device, in the page `registers` of the computer. They are
    /// not its memory: nothing here reads or writes them, and no other device reaches them.
    pub fn lend(&mut self, address: usize, registers: usize) -> Option<()> {
        // Not cached.
        self.table.set_marked(address, registers, 0b11000)
    }

    fn page(&self, address: usize) -> Option<usize> {
        self.pages.get(&address).copied()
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

impl Drop for Memory {
    fn drop(&mut self) {
        self.pages.values().for_each(|&p| frame::free(p));
    }
}
