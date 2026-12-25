//! Four levels of tables from the addresses of a machine to pages. The processor and the IOMMU
//! walk the same shape, with other marks on the entries.

use alloc::vec::Vec;

use crate::mm::{frame, p2v};

const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
pub const LEVELS: u64 = 4;

/// The marks of an entry whose target is a table of this level (0 = a page).
pub type Marks = fn(level: u64) -> u64;

pub struct Table {
    root: usize,
    tables: Vec<usize>,
    marks: Marks,
}

impl Table {
    pub fn new(marks: Marks) -> Option<Table> {
        let root = frame::alloc_zeroed()?;
        Some(Table { root, tables: Vec::from([root]), marks })
    }

    pub fn root(&self) -> usize {
        self.root
    }

    /// `address` leads to `page` from now on. `None`: no memory left.
    pub fn set(&mut self, address: usize, page: usize) -> Option<()> {
        self.set_marked(address, page, 0)
    }

    /// The same, with more marks on the entry.
    pub fn set_marked(&mut self, address: usize, page: usize, more: u64) -> Option<()> {
        let mut table = self.root;
        for level in (1..LEVELS).rev() {
            let entry = entry(table, address, level);
            // SAFETY: a table of this tree. Others only read it, and an entry changes as a whole.
            let old = unsafe { entry.read_volatile() };
            table = if old == 0 {
                let new = frame::alloc_zeroed()?;
                self.tables.push(new);
                unsafe { entry.write_volatile(new as u64 | (self.marks)(level)) };
                new
            } else {
                (old & ADDRESS) as usize
            };
        }
        unsafe { entry(table, address, 0).write_volatile(page as u64 | (self.marks)(0) | more) };
        Some(())
    }
}

fn entry(table: usize, address: usize, level: u64) -> *mut u64 {
    let index = (address >> (12 + 9 * level)) & 511;
    (p2v(table) as *mut u64).wrapping_add(index)
}

impl Drop for Table {
    fn drop(&mut self) {
        self.tables.iter().copied().for_each(frame::free);
    }
}
