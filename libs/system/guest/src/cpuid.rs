// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What `cpuid` tells a machine: of what the processor says, only what the machine can use. After
//! Veda's `hv::cpuid`, for processors of AMD.
//!
//! Not told: machines in the machine, MONITOR, performance counters, machine checks, power and
//! heat, speculation controls, and the registers that Ochre does not keep for programs (AVX and all
//! else of XSAVE). It has one processor, an x2APIC with a timer that never stops, and a TSC that
//! runs evenly.

/// SSE3, PCLMULQDQ, SSSE3, CMPXCHG16B, PCID, SSE4.1, SSE4.2, MOVBE, POPCNT, AES, RDRAND.
const LEAF1_ECX: u32 = 1 | 1 << 1 | 1 << 9 | 1 << 13 | 1 << 17 | 1 << 19 | 1 << 20 | 1 << 22 | 1 << 23 | 1 << 25 | 1 << 30;
/// x2APIC, a timer that ends at a value of the TSC, and that this is a virtual machine.
const LEAF1_ECX_ALWAYS: u32 = 1 << 21 | 1 << 24 | 1 << 31;
/// FPU, VME, DE, PSE, TSC, MSR, PAE, CX8, APIC, SEP, PGE, CMOV, PAT, PSE36, CLFSH, MMX, FXSR, SSE
/// and SSE2.
const LEAF1_EDX: u32 = 0x3ff & !(1 << 7) | 1 << 11 | 1 << 13 | 1 << 15 | 1 << 16 | 1 << 17 | 1 << 19 | 0b1111 << 23;
/// FSGSBASE, BMI1, SMEP, BMI2, ERMS, INVPCID, RDSEED, ADX, SMAP, CLFLUSHOPT, CLWB, SHA.
const LEAF7_EBX: u32 = 1 | 1 << 3 | 1 << 7 | 1 << 8 | 1 << 9 | 1 << 10 | 1 << 18 | 1 << 19 | 1 << 20 | 1 << 23 | 1 << 24 | 1 << 29;
/// UMIP, RDPID needs RDTSCP's register, which the machine does not have.
const LEAF7_ECX: u32 = 1 << 2;
/// Fast short REP MOV.
const LEAF7_EDX: u32 = 1 << 4;
/// LAHF, LZCNT, SSE4A, PREFETCHW.
const EXTENDED_ECX: u32 = 1 | 1 << 5 | 1 << 6 | 1 << 8;
/// SYSCALL, NX, pages of 1 GiB, 64-bit mode.
const EXTENDED_EDX: u32 = 1 << 11 | 1 << 20 | 1 << 26 | 1 << 29;
const EVEN_TSC: u32 = 1 << 8;
/// The timer of the APIC runs also when the processor rests.
const TIMER_RUNS: u32 = 1 << 2;

/// Where a machine says which system it is in.
const SYSTEM: u32 = 0x4000_0000;
const NAME: [u8; 12] = *b"Jailhouse\0\0\0";

/// EAX, EBX, ECX and EDX for a question, with the answers of the processor itself.
pub fn answer(leaf: u32, part: u32, own: impl Fn(u32, u32) -> [u32; 4]) -> [u32; 4] {
    let word = |i: usize| u32::from_le_bytes([NAME[i], NAME[i + 1], NAME[i + 2], NAME[i + 3]]);
    match leaf {
        0 => {
            let [most, b, c, d] = own(0, 0);
            [most.min(7), b, c, d]
        }
        1 => {
            let [a, b, c, d] = own(1, 0);
            // Bytes in a line of the cache; one processor with the number 0.
            [a, b & 0xff00 | 1 << 16, c & LEAF1_ECX | LEAF1_ECX_ALWAYS, d & LEAF1_EDX]
        }
        6 => [TIMER_RUNS, 0, 0, 0],
        7 if part == 0 && own(0, 0)[0] >= 7 => {
            let [_, b, c, d] = own(7, 0);
            [0, b & LEAF7_EBX, c & LEAF7_ECX, d & LEAF7_EDX]
        }
        SYSTEM => [SYSTEM + 1, word(0), word(4), word(8)],
        0x8000_0000 => {
            let [most, b, c, d] = own(leaf, 0);
            [most.min(0x8000_0008), b, c, d]
        }
        0x8000_0001..=0x8000_0008 if own(0x8000_0000, 0)[0] >= leaf => {
            let [a, b, c, d] = own(leaf, 0);
            match leaf {
                0x8000_0001 => [a, 0, c & EXTENDED_ECX, d & EXTENDED_EDX],
                0x8000_0007 => [0, 0, 0, EVEN_TSC],
                // How long addresses are.
                0x8000_0008 => [a & 0xffff, 0, 0, 0],
                // The name of the processor and its caches.
                _ => [a, b, c, d],
            }
        }
        _ => [0; 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_machine_can_use() {
        let all = |leaf: u32, _| if leaf & 0x7fff_ffff == 0 { [leaf + 0x40, 1, 2, 3] } else { [u32::MAX; 4] };
        let ask = |leaf| answer(leaf, 0, all);
        assert_eq!(ask(0), [7, 1, 2, 3]);
        let [_, b, c, d] = ask(1);
        assert_eq!(b, 0x1ff00);
        // No VMX, MONITOR, XSAVE, OSXSAVE or AVX; an x2APIC and a system above.
        assert_eq!(c & (1 << 5 | 1 << 3 | 1 << 26 | 1 << 27 | 1 << 28), 0);
        assert_eq!(c & LEAF1_ECX_ALWAYS, LEAF1_ECX_ALWAYS);
        // No machine checks or MTRR.
        assert_eq!(d & (1 << 7 | 1 << 12 | 1 << 14), 0);
        // No AVX2, no RDTSCP, no SVM.
        assert_eq!(ask(7)[1] & (1 << 5 | 1 << 16), 0);
        assert_eq!((ask(0x8000_0001)[2] & (1 << 2), ask(0x8000_0001)[3] & (1 << 27)), (0, 0));
        assert_eq!(ask(SYSTEM)[1].to_le_bytes(), *b"Jail");
        assert_eq!([ask(5), ask(0xb), ask(0xd), ask(0x8000_000a), ask(0x4000_0001)], [[0; 4]; 5]);
        assert_eq!(answer(0x8000_0008, 0, |_, _| [0; 4]), [0; 4]);
    }
}
