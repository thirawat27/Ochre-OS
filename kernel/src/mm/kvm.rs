//! Kernel virtual memory: a region above the direct map used for kernel
//! stacks (with guard pages), window buffers and other non-contiguous
//! allocations, plus MMIO mappings into the direct map.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use super::paging::{PageTable, flags};
use super::{PAGE_SIZE, align_down, align_up, frame, p2v};
use crate::hal::{Arch, Mmu};
use crate::sync::SpinLock;

pub const KVM_BASE: usize = 0xffff_c000_0000_0000;
pub const KVM_SIZE: usize = 0x0000_1000_0000_0000; // 16 TiB

struct Space {
    /// free ranges: start -> len
    free: BTreeMap<usize, usize>,
}

static SPACE: SpinLock<Option<Space>> = SpinLock::named("kvm", None);

pub fn init() {
    let mut free = BTreeMap::new();
    free.insert(KVM_BASE, KVM_SIZE);
    *SPACE.lock() = Some(Space { free });
}

/// Guards the kernel's page table: every CPU maps stacks and buffers into it,
/// and two that made the same missing table at once would lose the entries of
/// one of them. The last lock taken before the frame allocator's.
static TABLE: SpinLock<()> = SpinLock::named("kernel page table", ());

/// Work on the kernel's page table. `f` must not use the heap, which may grow
/// through here, nor wait for other CPUs.
fn with_kernel_pt<R>(f: impl FnOnce(&PageTable) -> R) -> R {
    let _g = TABLE.lock();
    f(&PageTable::from_root(Arch::kernel_root()))
}

/// Reserve `pages` of virtual address space.
pub fn reserve(pages: usize) -> Option<usize> {
    let size = pages * PAGE_SIZE;
    let mut g = SPACE.lock();
    let s = g.as_mut()?;
    let (&start, &len) = s.free.iter().find(|&(_, &l)| l >= size)?;
    s.free.remove(&start);
    if len > size {
        s.free.insert(start + size, len - size);
    }
    Some(start)
}

pub fn release(va: usize, pages: usize) {
    let mut g = SPACE.lock();
    let s = g.as_mut().unwrap();
    let mut start = va;
    let mut len = pages * PAGE_SIZE;
    // merge with next
    if let Some(&nl) = s.free.get(&(start + len)) {
        s.free.remove(&(start + len));
        len += nl;
    }
    // merge with previous
    if let Some((&ps, &pl)) = s.free.range(..start).next_back()
        && ps + pl == start
    {
        s.free.remove(&ps);
        start = ps;
        len += pl;
    }
    s.free.insert(start, len);
}

/// A kernel stack with a guard page below it.
pub struct KStack {
    pub base: usize, // lowest mapped address
    pub pages: usize,
    frames: Vec<usize>,
}

impl KStack {
    pub fn top(&self) -> usize {
        self.base + self.pages * PAGE_SIZE
    }
}

pub fn alloc_stack(size: usize) -> Option<KStack> {
    let pages = size.div_ceil(PAGE_SIZE);
    let va = reserve(pages + 1)?; // +1 guard
    let base = va + PAGE_SIZE;
    // Dropped on the way out if there is not enough memory, which gives back what it has.
    let mut stack = KStack { base, pages, frames: Vec::with_capacity(pages) };
    with_kernel_pt(|pt| {
        for i in 0..pages {
            let pa = frame::alloc()?;
            stack.frames.push(pa);
            pt.map(base + i * PAGE_SIZE, pa, flags::WRITE | flags::GLOBAL).ok()?;
        }
        Some(())
    })?;
    Some(stack)
}

impl Drop for KStack {
    fn drop(&mut self) {
        with_kernel_pt(|pt| {
            for i in 0..self.pages {
                pt.unmap(self.base + i * PAGE_SIZE);
            }
        });
        if !crate::arch::tlb_shootdown_kernel() {
            return;
        }
        for &f in &self.frames {
            frame::free(f);
        }
        release(self.base - PAGE_SIZE, self.pages + 1);
    }
}

/// Map a list of frames contiguously in kernel virtual space. The frames stay the caller's, also
/// when there is no room for them.
pub fn map_frames(frames: &[usize], fl: usize) -> Option<usize> {
    let va = reserve(frames.len())?;
    let mapped = with_kernel_pt(|pt| frames.iter().enumerate().try_for_each(|(i, &pa)| pt.map(va + i * PAGE_SIZE, pa, fl | flags::GLOBAL)));
    if mapped.is_err() {
        // Nobody knew the address, so no processor remembers it.
        let _ = unmap_frames(va, frames.len());
        return None;
    }
    Some(va)
}

/// Put other frames, each given with its page, into what [`map_frames`] has mapped.
pub fn change_frames(va: usize, new: &[(usize, usize)], fl: usize) {
    // The tables are there, so mapping needs no memory and cannot fail.
    with_kernel_pt(|pt| new.iter().for_each(|(page, _)| _ = pt.unmap(va + page * PAGE_SIZE)));
    // Without an answer a processor may see the old frames for longer: they stay as they are.
    let _ = crate::arch::tlb_shootdown_kernel();
    with_kernel_pt(|pt| new.iter().for_each(|(page, pa)| _ = pt.map(va + page * PAGE_SIZE, *pa, fl | flags::GLOBAL)));
}

/// False if a processor may still use the mapping: the frames must then stay as they are.
#[must_use]
pub fn unmap_frames(va: usize, n: usize) -> bool {
    with_kernel_pt(|pt| {
        for i in 0..n {
            pt.unmap(va + i * PAGE_SIZE);
        }
    });
    let forgotten = crate::arch::tlb_shootdown_kernel();
    if forgotten {
        release(va, n);
    }
    forgotten
}

/// Map device memory into the direct map region (idempotent).
pub fn map_mmio(pa: usize, size: usize) -> usize {
    map_phys(pa, size, flags::WRITE | flags::DEVICE | flags::GLOBAL)
}

/// Map a framebuffer (write-combining) into the direct map.
pub fn map_wc(pa: usize, size: usize) -> usize {
    map_phys(pa, size, flags::WRITE | flags::WC | flags::GLOBAL)
}

/// Map normal cacheable memory (e.g. firmware tables) into the direct map.
pub fn map_normal(pa: usize, size: usize) -> usize {
    map_phys(pa, size, flags::GLOBAL)
}

fn map_phys(pa: usize, size: usize, fl: usize) -> usize {
    let start = align_down(pa, PAGE_SIZE);
    let end = align_up(pa + size, PAGE_SIZE);
    with_kernel_pt(|pt| {
        for p in (start..end).step_by(PAGE_SIZE) {
            let va = p2v(p);
            match pt.translate(va) {
                Some((mapped, f)) if mapped == p && (f & (flags::DEVICE | flags::WC)) == (fl & (flags::DEVICE | flags::WC)) => {}
                _ => {
                    let _ = pt.map_replace(va, p, fl);
                }
            }
        }
    });
    p2v(pa)
}
