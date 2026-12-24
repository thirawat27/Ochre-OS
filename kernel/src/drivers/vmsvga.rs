//! The graphics adapter of VMware's machines (PCI 15ad:0405): sizes of the screen other than the one
//! the firmware left.
//!
//! BAR 0 holds an index and a value port, BAR 1 the picture and BAR 2 a ring of commands. Of these
//! only `UPDATE` is used: it tells which part of the picture is new.

use core::sync::atomic::{AtomicU16, Ordering};

use abi::Rect;
use gfx::Px;

use super::pci;
use crate::arch::x86_64::port;
use crate::boot::Framebuffer;
use crate::mm::kvm;
use crate::wm::display::{Display, LinearFb};

/// Registers.
const ID: u32 = 0;
const ENABLE: u32 = 1;
const WIDTH: u32 = 2;
const HEIGHT: u32 = 3;
const MAX_WIDTH: u32 = 4;
const MAX_HEIGHT: u32 = 5;
const BITS_PER_PIXEL: u32 = 7;
const RED_MASK: u32 = 9;
const GREEN_MASK: u32 = 10;
const BLUE_MASK: u32 = 11;
const BYTES_PER_LINE: u32 = 12;
const FB_OFFSET: u32 = 14;
const MEM_SIZE: u32 = 19;
const CONFIG_DONE: u32 = 20;
const SYNC: u32 = 21;
const BUSY: u32 = 22;
const TRACES: u32 = 45;

/// The interface with ports in BAR 0 and a ring in BAR 2.
const ID_2: u32 = 0x9000_0002;

/// The first words of the ring's memory, all in bytes from its begin.
const MIN: usize = 0;
const MAX: usize = 1;
const NEXT: usize = 2;
const STOP: usize = 3;
/// Newer adapters keep more registers in front of the commands.
const FIRST: u32 = 4096;

const UPDATE: u32 = 1;

/// The size to begin with, if the adapter can: what firmware leaves is smaller than most screens.
const START: (u32, u32) = (1600, 900);

/// Where the adapter in use has its ports.
static PORTS: AtomicU16 = AtomicU16::new(0);

struct Regs(u16);

impl Regs {
    fn read(&self, index: u32) -> u32 {
        unsafe {
            port::outl(self.0, index);
            port::inl(self.0 + 1)
        }
    }
    fn write(&self, index: u32, v: u32) {
        unsafe {
            port::outl(self.0, index);
            port::outl(self.0 + 1, v);
        }
    }
}

struct Ring {
    base: *mut u32,
    size: u32,
}

impl Ring {
    fn get(&self, word: usize) -> u32 {
        unsafe { self.base.add(word).read_volatile() }
    }
    fn set(&self, word: usize, v: u32) {
        unsafe { self.base.add(word).write_volatile(v) }
    }

    fn begin(&self, regs: &Regs) {
        regs.write(CONFIG_DONE, 0);
        self.set(MIN, FIRST);
        self.set(MAX, self.size);
        self.set(NEXT, FIRST);
        self.set(STOP, FIRST);
        regs.write(CONFIG_DONE, 1);
    }

    /// Whether so many words fit.
    fn has_room(&self, words: u32) -> bool {
        let (next, stop) = (self.get(NEXT), self.get(STOP));
        let used = if next >= stop { next - stop } else { next + (self.size - FIRST) - stop };
        // It is never quite full: that would look empty.
        used + words * 4 + 4 <= self.size - FIRST
    }

    fn push(&self, words: &[u32]) {
        let mut next = self.get(NEXT);
        for w in words {
            self.set(next as usize / 4, *w);
            next += 4;
            if next >= self.size {
                next = FIRST;
            }
        }
        core::sync::atomic::fence(Ordering::SeqCst);
        self.set(NEXT, next);
    }
}

pub struct Vmsvga {
    fb: LinearFb,
    regs: Regs,
    ring: Ring,
    /// Virtual address of the picture's memory (write-combining) and its size.
    vram: usize,
    vram_size: usize,
    /// There are commands that the adapter was not told of.
    told: bool,
}

unsafe impl Send for Vmsvga {}

/// The adapter that shows the framebuffer of the firmware, if it is one of these.
pub fn wrap(boot_fb: &Framebuffer) -> Option<Vmsvga> {
    let fb_pa = boot_fb.virt.checked_sub(crate::mm::hhdm())?;
    let d = pci::find(|d| (d.vendor, d.device) == (0x15ad, 0x0405)).into_iter().next()?;
    let (Some((io, _, true)), Some((vram_pa, vram_size, false)), Some((ring_pa, ring_size, false))) = (d.bar(0), d.bar(1), d.bar(2)) else {
        return None;
    };
    if boot_fb.bpp != 32 || !(vram_pa..vram_pa + vram_size).contains(&fb_pa) {
        return None;
    }
    d.enable(false);
    let regs = Regs(io as u16);
    regs.write(ID, ID_2);
    let id = regs.read(ID);
    let used = (regs.read(MEM_SIZE) as usize).min(ring_size) & !3;
    if id != ID_2 || used < FIRST as usize + (16 << 10) {
        klog!("display: VMware SVGA has no usable interface (id {:#x}, ring {} bytes)", id, used);
        return None;
    }
    let ring = Ring { base: kvm::map_mmio(ring_pa, ring_size) as *mut u32, size: used as u32 };
    let vram = kvm::map_wc(vram_pa, vram_size);
    let mut s = Vmsvga {
        fb: LinearFb {
            base: (vram + (fb_pa - vram_pa)) as *mut u32,
            width: boot_fb.width as u32,
            height: boot_fb.height as u32,
            stride: boot_fb.pitch / 4,
            shifts: boot_fb.shifts,
        },
        regs,
        ring,
        vram,
        vram_size,
        told: true,
    };
    klog!("display: VMware SVGA, {} MiB VRAM, up to {}x{}", vram_size >> 20, s.regs.read(MAX_WIDTH), s.regs.read(MAX_HEIGHT));
    // Commands are only read in a mode that was set here.
    let left = (s.fb.width, s.fb.height);
    if !(left.0 < START.0 && s.set_mode(0, START.0, START.1)) && !s.set_mode(0, left.0, left.1) {
        return None;
    }
    PORTS.store(s.regs.0, Ordering::Release);
    Some(s)
}

/// Shows what is written into the picture without being told, for a panic: nobody sends commands then.
pub fn show_writes() {
    let io = PORTS.load(Ordering::Acquire);
    if io != 0 {
        Regs(io).write(TRACES, 1);
    }
}

impl Display for Vmsvga {
    fn size(&self) -> (u32, u32) {
        (self.fb.width, self.fb.height)
    }
    fn present(&mut self, output: u32, back: &[Px], stride: usize, r: Rect) {
        let r = r.intersect(&Rect::new(0, 0, self.fb.width as i32, self.fb.height as i32));
        if r.is_empty() {
            return;
        }
        self.fb.present(output, back, stride, r);
        let update = [UPDATE, r.x as u32, r.y as u32, r.w as u32, r.h as u32];
        if !self.ring.has_room(update.len() as u32) {
            // Writing SYNC and reading BUSY makes the adapter work it off.
            self.regs.write(SYNC, 1);
            let end = crate::hal::now_ns() + 50_000_000;
            while self.regs.read(BUSY) != 0 && crate::hal::now_ns() < end {
                core::hint::spin_loop();
            }
            if !self.ring.has_room(update.len() as u32) {
                return;
            }
        }
        self.ring.push(&update);
        self.told = false;
    }
    fn flush(&mut self) {
        if !self.told {
            self.regs.write(SYNC, 1);
            self.told = true;
        }
    }
    fn set_mode(&mut self, _output: u32, w: u32, h: u32) -> bool {
        let r = &self.regs;
        if w == 0 || h == 0 || w > r.read(MAX_WIDTH) || h > r.read(MAX_HEIGHT) || w as usize * h as usize * 4 > self.vram_size {
            return false;
        }
        let set = |w: u32, h: u32| {
            r.write(ENABLE, 0);
            r.write(WIDTH, w);
            r.write(HEIGHT, h);
            r.write(BITS_PER_PIXEL, 32);
            r.write(ENABLE, 1);
            self.ring.begin(r);
        };
        set(w, h);
        let (line, off) = (r.read(BYTES_PER_LINE) as usize, r.read(FB_OFFSET) as usize);
        let got = (r.read(WIDTH), r.read(HEIGHT));
        if got != (w, h) || line < w as usize * 4 || off + line * h as usize > self.vram_size {
            klog!("display: VMware SVGA refused {}x{} (now {}x{}, {} bytes a line)", w, h, got.0, got.1, line);
            set(self.fb.width, self.fb.height);
            return false;
        }
        let shift = |mask: u32, usual: u8| if mask == 0 { usual } else { mask.trailing_zeros() as u8 };
        let shifts = (shift(r.read(RED_MASK), 16), shift(r.read(GREEN_MASK), 8), shift(r.read(BLUE_MASK), 0));
        self.fb = LinearFb { base: (self.vram + off) as *mut u32, width: w, height: h, stride: line / 4, shifts };
        klog!("display: VMware SVGA {}x{}", w, h);
        true
    }
    fn name(&self) -> &'static str {
        "VMware SVGA"
    }
    fn linear_fb(&self) -> Option<(*mut u32, usize)> {
        self.fb.linear_fb()
    }
}
