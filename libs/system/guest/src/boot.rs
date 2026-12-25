// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Starting a Linux kernel (`Documentation/arch/x86/boot.rst`): a `bzImage` is entered in 64-bit
//! mode, on page tables that map everything as it is. After Veda's `hv::linux`.

use alloc::boxed::Box;
use alloc::vec::Vec;

/// Where the setup header starts in the image and in the boot parameters.
const HEADER: usize = 0x1f1;
/// The protocol that brought the entry in 64-bit mode.
const MIN_VERSION: u16 = 0x020c;

/// Where things are in the machine. The kernel comes last, where it wants to be.
pub const GDT_AT: usize = 0x1000;
pub const TABLES_AT: usize = 0x2000;
pub const PARAMETERS_AT: usize = 0x8000;
pub const COMMAND_LINE_AT: usize = 0x9000;
pub const PLATFORM_AT: usize = 0xa000;
/// Memory from here to 1 MiB is of the firmware in a PC, and Linux leaves it alone.
const LOW_END: u64 = 0x9_f000;

/// Null, null, code, data.
pub const GDT: [u64; 4] = [0, 0, 0x00af_9a00_0000_ffff, 0x00cf_9200_0000_ffff];
pub const CODE: u16 = 0x10;
pub const DATA: u16 = 0x18;

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

#[derive(Debug)]
pub struct Kernel<'a> {
    header: &'a [u8],
    /// What is loaded, as it is.
    pub program: &'a [u8],
    /// Where to.
    pub at: usize,
    /// How much memory it needs there until it has unpacked itself.
    pub needs: usize,
    longest_line: usize,
}

impl<'a> Kernel<'a> {
    pub fn read(image: &'a [u8]) -> Result<Self, &'static str> {
        if image.len() < 0x268 || &image[0x202..0x206] != b"HdrS" {
            return Err("this is not a kernel of Linux");
        }
        if u16_at(image, 0x206) < MIN_VERSION || image[0x236] & 1 == 0 {
            return Err("the kernel cannot be started in 64-bit mode");
        }
        let sectors = if image[HEADER] == 0 { 4 } else { image[HEADER] as usize };
        let (program, header_end) = ((sectors + 1) * 512, 0x202 + image[0x201] as usize);
        let at = u64::from_le_bytes(image[0x258..0x260].try_into().unwrap_or_default());
        if program >= image.len() || header_end > program {
            return Err("the kernel is cut off");
        }
        if !(0x10_0000..0x4000_0000).contains(&at) {
            return Err("the kernel wants to be at a strange place");
        }
        Ok(Self {
            header: &image[HEADER..header_end],
            program: &image[program..],
            at: at as usize,
            needs: u32_at(image, 0x260) as usize,
            longest_line: u32_at(image, 0x238) as usize,
        })
    }

    pub fn start(&self) -> u64 {
        self.at as u64 + 0x200
    }
}

/// What the machine is.
#[derive(Debug, Clone, Copy)]
pub struct Platform {
    pub memory: usize,
    pub tsc_khz: u32,
}

/// `struct setup_data` with a `struct jailhouse_setup_data` in it, version 1: one processor (its
/// APIC has the number 0), no timer but that of the APIC, which counts as the TSC does, no
/// interrupt controller beside it, and PCI through ports.
fn platform(p: &Platform) -> Vec<u8> {
    const JAILHOUSE: u32 = 6;
    let mut d = Vec::new();
    d.extend([1u16, 1, 0, 1].iter().flat_map(|v| v.to_le_bytes()));
    d.extend(0u64.to_le_bytes());
    d.extend(p.tsc_khz.to_le_bytes());
    d.extend(p.tsc_khz.to_le_bytes());
    d.extend([0; 256]);
    let mut all = Vec::new();
    all.extend(0u64.to_le_bytes());
    all.extend(JAILHOUSE.to_le_bytes());
    all.extend((d.len() as u32).to_le_bytes());
    all.extend(d);
    all
}

/// Everything that is in memory before the machine starts, with its addresses.
pub fn layout(kernel: &Kernel, files: &[u8], line: &str, p: &Platform) -> Result<Vec<(usize, Vec<u8>)>, &'static str> {
    if line.len() >= kernel.longest_line.min(4096) {
        return Err("the command line is too long");
    }
    // At the end of the memory, away from what the kernel unpacks.
    let files_at = p.memory.saturating_sub(files.len()) & !4095;
    if files_at < kernel.at + kernel.needs.max(kernel.program.len()) {
        return Err("the machine has too little memory");
    }
    let mut b: Box<[u8; 4096]> = Box::new([0; 4096]);
    b[HEADER..HEADER + kernel.header.len()].copy_from_slice(kernel.header);
    let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0x214, kernel.at as u32);
    put(0x218, files_at as u32);
    put(0x21c, files.len() as u32);
    put(0x228, COMMAND_LINE_AT as u32);
    put(0x250, PLATFORM_AT as u32);
    put(0x254, 0);
    let ram = [(0, LOW_END), (0x10_0000, p.memory as u64 - 0x10_0000)];
    for (i, (start, len)) in ram.into_iter().enumerate() {
        let at = 0x2d0 + i * 20;
        put(at, start as u32);
        put(at + 8, len as u32);
        put(at + 16, 1);
    }
    b[0x1e8] = ram.len() as u8;
    // A loader of no kind that is known.
    b[0x210] = 0xff;
    let mut line = line.as_bytes().to_vec();
    line.push(0);
    Ok(alloc::vec![
        (GDT_AT, GDT.iter().flat_map(|e| e.to_le_bytes()).collect()),
        (TABLES_AT, tables()),
        (PARAMETERS_AT, b.to_vec()),
        (COMMAND_LINE_AT, line),
        (PLATFORM_AT, platform(p)),
        (kernel.at, kernel.program.to_vec()),
        (files_at, files.to_vec()),
    ])
}

/// Page tables for the first 4 GiB, each address itself, in pages of 2 MiB.
fn tables() -> Vec<u8> {
    let at = TABLES_AT as u64;
    let mut t = alloc::vec![0u64; 6 * 512];
    t[0] = (at + 0x1000) | 0b11;
    for i in 0..4 {
        t[512 + i] = (at + 0x2000 + i as u64 * 0x1000) | 0b11;
    }
    for (i, e) in t[1024..].iter_mut().enumerate() {
        *e = (i as u64) << 21 | 0b1000_0011;
    }
    t.iter().flat_map(|e| e.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Vec<u8> {
        let mut i = alloc::vec![0u8; 0x268];
        i.resize(5 * 512 + 100, 0x90);
        i[HEADER] = 4;
        i[0x201] = 0x66;
        i[0x202..0x206].copy_from_slice(b"HdrS");
        i[0x206..0x208].copy_from_slice(&0x20fu16.to_le_bytes());
        i[0x236] = 1;
        i[0x238..0x23c].copy_from_slice(&2047u32.to_le_bytes());
        i[0x258..0x260].copy_from_slice(&0x100_0000u64.to_le_bytes());
        i[0x260..0x264].copy_from_slice(&0x20_0000u32.to_le_bytes());
        i
    }

    #[test]
    fn a_kernel_is_read_and_others_are_refused() {
        let i = image();
        let k = Kernel::read(&i).unwrap();
        assert_eq!((k.program.len(), k.at, k.needs, k.start()), (100, 0x100_0000, 0x20_0000, 0x100_0200));
        let change = |at: usize, v: u8| {
            let mut i = image();
            i[at] = v;
            Kernel::read(&i).is_err()
        };
        assert!([(0x202, 0), (0x207, 1), (0x236, 0), (HEADER, 200), (0x25c, 1), (0x25b, 0x50)].iter().all(|&(a, v)| change(a, v)));
        assert!((0..image().len()).step_by(97).all(|n| Kernel::read(&i[..n.min(5 * 512)]).is_err()));
    }

    #[test]
    fn everything_has_a_place_of_its_own() {
        let i = image();
        let k = Kernel::read(&i).unwrap();
        let p = Platform { memory: 64 << 20, tsc_khz: 3_000_000 };
        let all = layout(&k, &[7; 5000], "quiet", &p).unwrap();
        let mut ends = 0;
        for (at, data) in &all {
            assert!(*at >= ends, "{at:#x}");
            ends = at + data.len();
        }
        assert!(ends <= p.memory);
        let b = &all[2].1;
        assert_eq!((u32_at(b, 0x218), u32_at(b, 0x21c)), ((64 << 20) - 8192, 5000));
        assert_eq!((b[0x1e8], u32_at(b, 0x2d0 + 20), u32_at(b, 0x2d0 + 28)), (2, 0x10_0000, 63 << 20));
        let d = &all[4].1;
        // Type and length, then version, processors and the clock.
        assert_eq!((u32_at(d, 8), u32_at(d, 12) as usize, d.len()), (6, 280, 296));
        assert_eq!((u16_at(d, 16), u16_at(d, 22), u32_at(d, 32)), (1, 1, 3_000_000));
        let small = Platform { memory: 17 << 20, ..p };
        assert!(layout(&k, &[], "", &small).is_err());
        assert!(layout(&k, &[], &"x".repeat(2047), &p).is_err());
    }
}
