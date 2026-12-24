//! Kernel heap.
//!
//! A small front end of per-size-class free lists (one set per CPU, the
//! "slab" layer) over a set of `linked_list_allocator` heaps. When all heaps
//! are full a new physically contiguous chunk is taken from the frame
//! allocator and added as another region. Regions stay. Large blocks, mostly
//! pictures and files, are frames of their own, which go back when they are freed.

use core::alloc::{GlobalAlloc, Layout};
use core::ptr::NonNull;
use core::sync::atomic::{AtomicUsize, Ordering};

use linked_list_allocator::Heap;

use super::{PAGE_SIZE, frame, p2v};
use crate::sync::SpinLock;

const MAX_REGIONS: usize = 64;
/// The heap grows by at least this, or by [`LEAST_GROWTH`] when the memory has no such piece.
const GROWTH: usize = 16 << 20;
const LEAST_GROWTH: usize = 1 << 20;
const MAX_CPUS: usize = crate::percpu::MAX_CPUS;

struct Regions {
    heaps: [Option<(usize, usize, Heap)>; MAX_REGIONS],
    count: usize,
}

static REGIONS: SpinLock<Regions> = SpinLock::named("heap", Regions { heaps: [const { None }; MAX_REGIONS], count: 0 });
static HEAP_BYTES: AtomicUsize = AtomicUsize::new(0);
/// In blocks of [`LARGE`] and more that are not in a region.
static LARGE_BYTES: AtomicUsize = AtomicUsize::new(0);

/// Blocks from this size on are frames of their own, if there are enough in a row.
const LARGE: usize = 256 << 10;

/// Size classes served by the per-CPU caches.
const CLASSES: [usize; 8] = [16, 32, 64, 128, 256, 512, 1024, 2048];
const CACHE_MAX: usize = 64;

struct Cache {
    lists: [usize; CLASSES.len()], // singly linked free lists (next ptr stored in block)
    counts: [usize; CLASSES.len()],
}

static CACHES: [SpinLock<Cache>; MAX_CPUS] = [const { SpinLock::named("slab", Cache { lists: [0; CLASSES.len()], counts: [0; CLASSES.len()] }) }; MAX_CPUS];

fn class_of(l: &Layout) -> Option<usize> {
    if l.align() > 16 {
        return None;
    }
    CLASSES.iter().position(|&c| l.size() <= c)
}

pub struct KernelAllocator;

impl KernelAllocator {
    fn alloc_backend(&self, layout: Layout) -> *mut u8 {
        if layout.size() >= LARGE && layout.align() <= PAGE_SIZE {
            let frames = layout.size().div_ceil(PAGE_SIZE);
            if let Some(pa) = frame::alloc_contig(frames, PAGE_SIZE) {
                LARGE_BYTES.fetch_add(frames * PAGE_SIZE, Ordering::Relaxed);
                return p2v(pa) as *mut u8;
            }
        }
        loop {
            {
                let mut r = REGIONS.lock();
                let n = r.count;
                for (_, _, h) in r.heaps[..n].iter_mut().flatten() {
                    if let Ok(p) = h.allocate_first_fit(layout) {
                        return p.as_ptr();
                    }
                }
            }
            // Grow: twice the request, or what it needs (the heap has some words of its own).
            let least = layout.size().saturating_add(layout.align()).saturating_add(PAGE_SIZE);
            if !grow(least.saturating_mul(2).max(GROWTH)) && !grow(least.max(LEAST_GROWTH)) {
                return core::ptr::null_mut();
            }
        }
    }
    fn dealloc_backend(&self, ptr: *mut u8, layout: Layout) {
        let mut r = REGIONS.lock();
        let a = ptr as usize;
        let n = r.count;
        for (s, e, h) in r.heaps[..n].iter_mut().flatten() {
            if (*s..*e).contains(&a) {
                unsafe { h.deallocate(NonNull::new_unchecked(ptr), layout) };
                return;
            }
        }
        drop(r);
        if layout.size() >= LARGE && a.is_multiple_of(PAGE_SIZE) {
            let frames = layout.size().div_ceil(PAGE_SIZE);
            frame::free_contig(a - super::hhdm(), frames);
            LARGE_BYTES.fetch_sub(frames * PAGE_SIZE, Ordering::Relaxed);
            return;
        }
        panic!("heap: dealloc of foreign pointer {:#x}", a);
    }
}

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if let Some(c) = class_of(&layout) {
            let cpu = crate::hal::cpu_id();
            {
                let mut cache = CACHES[cpu].lock();
                let head = cache.lists[c];
                if head != 0 {
                    cache.lists[c] = unsafe { *(head as *const usize) };
                    cache.counts[c] -= 1;
                    return head as *mut u8;
                }
            }
            let l = Layout::from_size_align(CLASSES[c], 16).unwrap();
            return self.alloc_backend(l);
        }
        self.alloc_backend(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if let Some(c) = class_of(&layout) {
            let cpu = crate::hal::cpu_id();
            {
                let mut cache = CACHES[cpu].lock();
                if cache.counts[c] < CACHE_MAX {
                    unsafe { *(ptr as *mut usize) = cache.lists[c] };
                    cache.lists[c] = ptr as usize;
                    cache.counts[c] += 1;
                    return;
                }
            }
            let l = Layout::from_size_align(CLASSES[c], 16).unwrap();
            return self.dealloc_backend(ptr, l);
        }
        self.dealloc_backend(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: KernelAllocator = KernelAllocator;

/// Add a new heap region of at least `bytes` bytes. Returns false when out of memory.
pub fn grow(bytes: usize) -> bool {
    let frames = bytes.div_ceil(PAGE_SIZE);
    let Some(pa) = frame::alloc_contig(frames, PAGE_SIZE) else {
        return false;
    };
    let start = p2v(pa);
    let size = frames * PAGE_SIZE;
    let mut r = REGIONS.lock();
    if r.count >= MAX_REGIONS {
        drop(r);
        frame::free_contig(pa, frames);
        return false;
    }
    let h = unsafe { Heap::new(start as *mut u8, size) };
    let i = r.count;
    r.heaps[i] = Some((start, start + size, h));
    r.count += 1;
    HEAP_BYTES.fetch_add(size, Ordering::Relaxed);
    true
}

pub fn init(initial: usize) {
    assert!(grow(initial), "cannot allocate initial kernel heap");
}

pub fn total_bytes() -> usize {
    HEAP_BYTES.load(Ordering::Relaxed) + LARGE_BYTES.load(Ordering::Relaxed)
}

pub fn used_bytes() -> usize {
    let r = REGIONS.lock();
    r.heaps[..r.count].iter().flatten().map(|(_, _, h)| h.used()).sum::<usize>() + LARGE_BYTES.load(Ordering::Relaxed)
}
