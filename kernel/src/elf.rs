//! Static ELF64 loader.

use crate::mm::paging::flags;
use crate::mm::vmm::{AddressSpace, VmError, VmaKind};
use crate::mm::{PAGE_SIZE, align_down, align_up};
use crate::sync::SpinLock;
use abi::err;
use alloc::vec::Vec;

/// The bytes of a program file.
pub enum Image {
    /// In memory for good: processes share the pages that they cannot write.
    Kept(&'static [u8]),
    Read(Vec<u8>),
}

impl core::ops::Deref for Image {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Kept(b) => b,
            Self::Read(v) => v,
        }
    }
}

/// The frames of `len` bytes from `off` of something that stays in memory, if they lie on whole pages.
pub fn frames_at(bytes: &'static [u8], off: usize, len: usize) -> Option<Vec<usize>> {
    let base = (bytes.as_ptr() as usize + off).checked_sub(crate::mm::hhdm())?;
    base.is_multiple_of(PAGE_SIZE).then(|| (0..len.div_ceil(PAGE_SIZE)).map(|i| base + i * PAGE_SIZE).collect())
}

/// Code of kept images that instruction fetch sees already (needed once on real ARM cores).
static SYNCED: SpinLock<Vec<usize>> = SpinLock::named("elf", Vec::new());

/// [`frames_at`] for a segment of a program.
fn frames_of(image: &'static [u8], off: usize, len: usize, exec: bool) -> Option<Vec<usize>> {
    let frames = frames_at(image, off, len)?;
    let (va, base) = (image.as_ptr() as usize + off, *frames.first()?);
    if exec && !SYNCED.lock().contains(&base) {
        crate::arch::sync_icache(va, len);
        SYNCED.lock().push(base);
    }
    Some(frames)
}

const PT_LOAD: u32 = 1;
const ET_EXEC: u16 = 2;
const PF_X: u32 = 1;
const PF_W: u32 = 2;

#[cfg(target_arch = "x86_64")]
const MACHINE: u16 = 62;
#[cfg(target_arch = "aarch64")]
const MACHINE: u16 = 183;

fn u16at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// Check the ELF identification for this CPU; returns
/// (type, phoff, phentsize, phnum) with the program header table in bounds.
fn header(image: &[u8]) -> Result<(u16, usize, usize, usize), isize> {
    if image.len() < 64 || &image[0..4] != b"\x7fELF" || image[4] != 2 || image[5] != 1 {
        return Err(-err::ENOEXEC);
    }
    if u16at(image, 18) != MACHINE {
        return Err(-err::ENOEXEC);
    }
    let phoff = u64at(image, 32) as usize;
    let phentsize = u16at(image, 54) as usize;
    let phnum = u16at(image, 56) as usize;
    if phentsize < 56 || phnum.checked_mul(phentsize).and_then(|n| n.checked_add(phoff)).is_none_or(|e| e > image.len()) {
        return Err(-err::ENOEXEC);
    }
    Ok((u16at(image, 16), phoff, phentsize, phnum))
}

/// Load a static executable (`ET_EXEC`) into `aspace`; returns the entry point.
pub fn load(image: &Image, aspace: &mut AddressSpace) -> Result<usize, isize> {
    let (etype, phoff, phentsize, phnum) = header(image)?;
    if etype != ET_EXEC {
        return Err(-err::ENOEXEC); // only static executables
    }
    let entry = u64at(image, 24) as usize;
    let mut loaded = 0;
    for i in 0..phnum {
        let ph = &image[phoff + i * phentsize..phoff + (i + 1) * phentsize];
        let ptype = u32at(ph, 0);
        let off = u64at(ph, 8) as usize;
        let vaddr = u64at(ph, 16) as usize;
        let filesz = u64at(ph, 32) as usize;
        if ptype != PT_LOAD {
            continue;
        }
        let pflags = u32at(ph, 4);
        let memsz = u64at(ph, 40) as usize;
        if memsz == 0 {
            continue;
        }
        // The segment must lie in user space; this also keeps the page
        // rounding of its end below from overflowing.
        if off.checked_add(filesz).is_none_or(|e| e > image.len())
            || filesz > memsz
            || vaddr < abi::layout::USER_MIN
            || vaddr.checked_add(memsz).is_none_or(|e| e > abi::layout::USER_MAX)
        {
            return Err(-err::ENOEXEC);
        }
        if pflags & PF_W != 0 && pflags & PF_X != 0 {
            klog!("elf: refusing writable+executable segment at {:#x} (W^X)", vaddr);
            return Err(-err::ENOEXEC);
        }
        let mut fl = 0;
        if pflags & PF_W != 0 {
            fl |= flags::WRITE;
        }
        if pflags & PF_X != 0 {
            fl |= flags::EXEC;
        }
        let start = align_down(vaddr, PAGE_SIZE);
        let end = align_up(vaddr + memsz, PAGE_SIZE);
        loaded += 1;
        // The rest of the last page is what follows in the file, which holds nothing secret.
        if let Image::Kept(kept) = image
            && pflags & PF_W == 0
            && filesz == memsz
            && let Some(first) = off.checked_sub(vaddr - start)
            && let Some(frames) = frames_of(kept, first, vaddr + memsz - start, pflags & PF_X != 0)
        {
            aspace.map_frames(start, &frames, fl).map_err(|e| if e == VmError::NoMemory { -err::ENOMEM } else { -err::ENOEXEC })?;
            continue;
        }
        aspace.add_vma(start, end - start, fl, VmaKind::Anon).map_err(|_| -err::ENOEXEC)?;
        if filesz > 0 {
            // What is behind the file's bytes comes on demand.
            aspace.populate(start, vaddr + filesz - start, &image[off..off + filesz], vaddr - start).map_err(|_| -err::ENOMEM)?;
        }
        if fl & flags::EXEC != 0 {
            // Code was written through the kernel's alias: make it visible to
            // instruction fetch (needed on real ARM cores).
            let mut va = start;
            while va < end {
                if let Some((pa, _)) = aspace.pt.translate(va) {
                    crate::arch::sync_icache(crate::mm::p2v(pa & !(PAGE_SIZE - 1)), PAGE_SIZE);
                }
                va += PAGE_SIZE;
            }
        }
    }
    if loaded == 0 || !aspace.find(entry).is_some_and(|v| v.flags & flags::EXEC != 0) {
        return Err(-err::ENOEXEC);
    }
    Ok(entry)
}
