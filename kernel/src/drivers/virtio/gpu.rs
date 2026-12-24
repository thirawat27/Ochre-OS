//! virtio-gpu display driver. What programs draw in 3D goes through the same queue, see `gpu3d`.
//!
//! The device is driven through two virtqueues: the control queue (resource
//! management, transfers, scan-out) and the cursor queue (hardware cursor).
//!
//! When a monitor is plugged in or pulled out, or the host's window gets another size, the device
//! changes its configuration and interrupts. The window server then has [`Display::look_again`]
//! ask which outputs are in use.
//!
//! # Scan-out strategy
//!
//! Every output with a monitor has a host resource (B8G8R8X8, 32 bpp) bound to
//! its scan-out. The guest backing is a set of individually allocated 4 KiB frames mapped contiguously
//! in kernel virtual memory and handed to the device as a scatter-gather list
//! (adjacent frames are coalesced). Each frame of the window server:
//!
//! 1. `present()` dithers every damaged rectangle from the 64-bit back buffer
//!    into the backing and queues a `TRANSFER_TO_HOST_2D` for it (no wait);
//! 2. `flush()` queues one `RESOURCE_FLUSH` for the union of the frame's
//!    rectangles of each output, kicks the queue once and sleeps on the interrupt until every
//!    command of the batch has completed.
//!
//! We do not page-flip between two resources: with a 2D device the host only
//! shows a resource's content on `RESOURCE_FLUSH`, which is processed after the
//! transfers of the same batch, so a frame never appears half-updated. Two
//! resources would double the memory and require copying the damage of the
//! previous frame into the other buffer, for no visible gain under QEMU.
//!
//! The hardware cursor is a 64x64 B8G8R8A8 resource updated with
//! `UPDATE_CURSOR` and positioned with `MOVE_CURSOR` (fire-and-forget).
//!
//! Errors never panic: a failed probe leaves the firmware framebuffer in use,
//! and a device that stops answering at runtime is marked broken and ignored.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::{DmaBuf, IrqSignal, Transport, Virtqueue, dma_barrier, gpu3d};
use crate::drivers::pci::PciDevice;
use crate::mm::paging::flags;
use crate::mm::{PAGE_SIZE, frame, kvm};
use crate::sched::Mutex;
use crate::wm::display::{Display, Output, convert_row};
use abi::Rect;
use abi::config::MAX_SCREENS;
use gfx::Px;

// Commands and responses (virtio spec 5.7.6).
const CMD_GET_DISPLAY_INFO: u32 = 0x0100;
const CMD_RESOURCE_CREATE_2D: u32 = 0x0101;
pub(super) const CMD_RESOURCE_UNREF: u32 = 0x0102;
const CMD_SET_SCANOUT: u32 = 0x0103;
const CMD_RESOURCE_FLUSH: u32 = 0x0104;
const CMD_TRANSFER_TO_HOST_2D: u32 = 0x0105;
const CMD_RESOURCE_ATTACH_BACKING: u32 = 0x0106;
pub(super) const CMD_RESOURCE_DETACH_BACKING: u32 = 0x0107;
const CMD_UPDATE_CURSOR: u32 = 0x0300;
const CMD_MOVE_CURSOR: u32 = 0x0301;
pub(super) const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;

const FORMAT_B8G8R8A8: u32 = 1;
const FORMAT_B8G8R8X8: u32 = 2;

/// The host carries out virgl commands (`VIRTIO_GPU_F_VIRGL`).
const F_VIRGL: u64 = 1;
/// How a virgl host is told what a resource is for (`VIRGL_BIND_*`), and that its first row is the
/// upper one, as with `CMD_RESOURCE_CREATE_2D`.
const BIND_RENDER_TARGET: u32 = 1 << 1;
const BIND_SCANOUT: u32 = 1 << 18;
const FLAG_Y_0_TOP: u32 = 1;

const EVENT_DISPLAY: u32 = 1;
const MAX_SCANOUTS: usize = 16;

/// Size of the control header (`struct virtio_gpu_ctrl_hdr`).
pub(super) const HDR: usize = 24;
/// Command slots for batched per-frame commands: request at 0, response at `RESP_OFF`.
const SLOT: usize = 128;
const RESP_OFF: usize = 96;
const MAX_SLOTS: usize = 32;
const CURSOR_SLOTS: usize = 16;
const CURSOR_SLOT: usize = 64;
const CURSOR_DIM: u32 = 64;

/// 16:9, and small enough for a QEMU window on a 1080p host.
const DEFAULT_MODE: (u32, u32) = (1600, 900);
/// Modes accepted from the host (same limits as `wm::set_resolution`).
const W_RANGE: core::ops::RangeInclusive<u32> = 640..=2560;
const H_RANGE: core::ops::RangeInclusive<u32> = 480..=1600;

/// The device, shared by the window server and the programs that draw in 3D.
pub(super) static GPU: Mutex<Option<Box<VirtioGpu>>> = Mutex::new(None);

/// The probed virtio-gpu (if any) as the window server's display.
pub fn take_display() -> Option<Box<dyn Display>> {
    GPU.lock().is_some().then(|| Box::new(Screen) as Box<dyn Display>)
}

/// The display of the window server.
struct Screen;

impl Screen {
    fn with<R: Default>(f: impl FnOnce(&mut VirtioGpu) -> R) -> R {
        GPU.lock().as_mut().map(|g| f(g)).unwrap_or_default()
    }
}

impl Display for Screen {
    fn size(&self) -> (u32, u32) {
        Self::with(|g| g.size())
    }
    fn outputs(&self) -> Vec<Output> {
        // A broken device keeps its heads, so that there is always one.
        Self::with(|g| g.heads.iter().map(|h| (h.output, (h.fb.w, h.fb.h))).collect())
    }
    fn look_again(&mut self) -> bool {
        Self::with(|g| g.look_again())
    }
    fn present(&mut self, output: u32, back: &[Px], stride: usize, r: Rect) {
        Self::with(|g| g.present(output, back, stride, r));
    }
    fn flush(&mut self) {
        Self::with(|g| g.flush());
    }
    fn set_cursor(&mut self, img: &[u32], hot: (u32, u32)) -> bool {
        Self::with(|g| g.set_cursor(img, hot))
    }
    fn move_cursor(&mut self, output: u32, x: i32, y: i32) {
        Self::with(|g| g.move_cursor(output, x, y));
    }
    fn set_mode(&mut self, output: u32, w: u32, h: u32) -> bool {
        Self::with(|g| g.set_mode(output, w, h))
    }
    fn name(&self) -> &'static str {
        "virtio-gpu"
    }
}

/// Control header: type, flags, fence id (2 words), ctx id, ring idx + padding.
pub(super) fn hdr(ty: u32) -> [u32; 6] {
    [ty, 0, 0, 0, 0, 0]
}

/// Guest memory backing a resource: frames mapped contiguously in kernel space.
struct Backing {
    frames: Vec<usize>,
    va: usize,
}

impl Backing {
    fn new(bytes: usize) -> Option<Backing> {
        let n = bytes.div_ceil(PAGE_SIZE).max(1);
        let mut frames = Vec::new();
        if frames.try_reserve_exact(n).is_err() {
            return None;
        }
        for _ in 0..n {
            match frame::alloc_zeroed() {
                Some(f) => frames.push(f),
                None => {
                    frames.into_iter().for_each(frame::free);
                    return None;
                }
            }
        }
        match kvm::map_frames(&frames, flags::WRITE) {
            Some(va) => Some(Backing { frames, va }),
            None => {
                frames.into_iter().for_each(frame::free);
                None
            }
        }
    }
}

/// Scatter-gather list (physical address, length) with adjacent frames merged.
fn merged(frames: &[usize]) -> Vec<(usize, usize)> {
    let mut v: Vec<(usize, usize)> = Vec::new();
    for &f in frames {
        match v.last_mut() {
            Some((pa, len)) if *pa + *len == f => *len += PAGE_SIZE,
            _ => v.push((f, PAGE_SIZE)),
        }
    }
    v
}

impl Drop for Backing {
    fn drop(&mut self) {
        if kvm::unmap_frames(self.va, self.frames.len()) {
            self.frames.iter().for_each(|&f| frame::free(f));
        }
    }
}

/// A 2D host resource with its guest backing.
struct Surface {
    id: u32,
    w: u32,
    h: u32,
    mem: Backing,
}

/// An output with a monitor.
struct Head {
    /// Number of the scan-out.
    output: u32,
    fb: Surface,
    /// Union of the rectangles presented in the current frame.
    damage: Option<Rect>,
}

/// The size that the monitor of each output wants, if there is one.
type Monitors = [Option<(u32, u32)>; MAX_SCREENS];

/// Where the device's configuration is, for the interrupt handler.
static CONFIG: AtomicUsize = AtomicUsize::new(0);

/// The device has finished commands, or its configuration is another one.
fn interrupt(ctx: usize) {
    IrqSignal::handler(ctx);
    look_for_events();
}

/// Tells the window server when the host says that its monitors are other ones.
fn look_for_events() {
    let config = CONFIG.load(Ordering::Relaxed);
    if config != 0 && unsafe { (config as *const u32).read_volatile() } & EVENT_DISPLAY != 0 {
        unsafe { ((config + 4) as *mut u32).write_volatile(EVENT_DISPLAY) };
        crate::wm::screens_changed();
    }
}

fn usable((w, h): (u32, u32)) -> bool {
    W_RANGE.contains(&w) && H_RANGE.contains(&h)
}

pub struct VirtioGpu {
    t: Transport,
    ctrlq: Virtqueue,
    cursorq: Option<Virtqueue>,
    sig: &'static IrqSignal,
    has_irq: bool,
    /// Slots for batched control commands.
    slots: DmaBuf,
    nslots: usize,
    /// Slots filled (and queued) since the last wait.
    queued: usize,
    /// Control commands submitted but not yet completed.
    inflight: usize,
    /// By their numbers, at least one after `probe`.
    heads: Vec<Head>,
    monitors: Monitors,
    next_id: u32,
    cursor: Option<Surface>,
    /// The output that shows the cursor.
    cursor_on: u32,
    cslots: DmaBuf,
    cnext: usize,
    cinflight: usize,
    hot: (u32, u32),
    broken: bool,
    errors: u32,
    /// How long the device may take for a command. The host compiles shaders while it answers.
    patience_ms: u64,
    virgl: bool,
    /// What the 3D part can do, in the words of the host; empty without one.
    pub(super) caps: Vec<u32>,
}

// The device is owned by the window server; the interrupt handler only
// touches the shared `IrqSignal`.
unsafe impl Send for VirtioGpu {}

impl VirtioGpu {
    // ---- control queue plumbing --------------------------------------------------

    /// Wait until every submitted control command has completed and check
    /// the responses of the batched slots.
    fn wait_ctrl(&mut self) -> bool {
        if self.broken {
            return false;
        }
        while self.inflight > 0 {
            let q = &self.ctrlq;
            if !self.sig.wait(self.has_irq, self.patience_ms, || q.has_used()) {
                klog!("gpu: virtio-gpu stopped responding, display disabled");
                self.broken = true;
                return false;
            }
            while self.ctrlq.pop_used().is_some() {
                self.inflight -= 1;
            }
        }
        for i in 0..self.queued {
            let (req, resp) = unsafe { (self.slots.ptr::<u32>(i * SLOT).read_volatile(), self.slots.ptr::<u32>(i * SLOT + RESP_OFF).read_volatile()) };
            if resp != RESP_OK_NODATA {
                self.error(req, resp);
            }
        }
        self.queued = 0;
        true
    }

    fn error(&mut self, req: u32, resp: u32) {
        self.errors += 1;
        if self.errors <= 8 {
            klog!("gpu: command {:#x} failed with {:#x}", req, resp);
        }
    }

    /// Queue a small command (at most `RESP_OFF` bytes) without waiting.
    /// The queue is kicked only when it must be drained or by `submit`.
    fn queue(&mut self, words: &[u32]) -> bool {
        if self.broken {
            return false;
        }
        if self.queued == self.nslots {
            self.ctrlq.kick();
            if !self.wait_ctrl() {
                return false;
            }
        }
        let off = self.queued * SLOT;
        unsafe {
            let p = self.slots.ptr::<u32>(off);
            for (i, &w) in words.iter().enumerate() {
                p.add(i).write_volatile(w);
            }
            self.slots.ptr::<u32>(off + RESP_OFF).write_volatile(0);
        }
        let pa = self.slots.pa + off;
        if self.ctrlq.add(&[(pa, words.len() * 4, false), (pa + RESP_OFF, HDR, true)]).is_none() {
            klog!("gpu: control queue full");
            self.broken = true;
            return false;
        }
        self.queued += 1;
        self.inflight += 1;
        true
    }

    /// Kick the control queue and wait for everything queued so far.
    fn submit(&mut self) -> bool {
        if self.inflight > 0 {
            self.ctrlq.kick();
        }
        self.wait_ctrl()
    }

    /// Run one command synchronously, with request and response in a
    /// dedicated buffer (for large requests or responses). Returns the
    /// response as little-endian words.
    pub(super) fn exec(&mut self, words: &[u32], extra: &[u32], resp_len: usize) -> Option<Vec<u32>> {
        if !self.submit() {
            return None;
        }
        let req_len = (words.len() + extra.len()) * 4;
        let resp_off = req_len.next_multiple_of(64);
        let buf = DmaBuf::new(resp_off + resp_len)?;
        unsafe {
            let p = buf.ptr::<u32>(0);
            for (i, &w) in words.iter().chain(extra).enumerate() {
                p.add(i).write_volatile(w);
            }
        }
        self.ctrlq.add(&[(buf.pa, req_len, false), (buf.pa + resp_off, resp_len, true)])?;
        self.inflight += 1;
        self.ctrlq.kick();
        if !self.wait_ctrl() {
            // The device may still own the buffer: leak it rather than reuse it.
            core::mem::forget(buf);
            return None;
        }
        Some((0..resp_len / 4).map(|i| unsafe { buf.ptr::<u32>(resp_off + i * 4).read_volatile() }).collect())
    }

    /// Run a command whose only answer is OK_NODATA.
    pub(super) fn exec_ok(&mut self, words: &[u32], extra: &[u32]) -> bool {
        let Some(r) = self.exec(words, extra, HDR) else { return false };
        if r[0] != RESP_OK_NODATA {
            self.error(words[0], r[0]);
            return false;
        }
        true
    }

    /// Hands a chain of buffers to the device and waits until it is done with it.
    pub(super) fn run_chain(&mut self, chain: &[(usize, usize, bool)]) -> bool {
        if !self.submit() || self.ctrlq.add(chain).is_none() {
            return false;
        }
        self.inflight += 1;
        self.ctrlq.kick();
        self.wait_ctrl()
    }

    pub(super) fn is_broken(&self) -> bool {
        self.broken
    }

    // ---- resources ---------------------------------------------------------------

    /// How many sets of capabilities the device has.
    pub(super) fn capsets(&self) -> u32 {
        self.t.cfg32(12)
    }

    pub(super) fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    /// Puts memory behind a resource.
    pub(super) fn attach_frames(&mut self, id: u32, frames: &[usize]) -> bool {
        let ents = merged(frames);
        let mut attach = [0u32; 8];
        attach[..6].copy_from_slice(&hdr(CMD_RESOURCE_ATTACH_BACKING));
        attach[6..].copy_from_slice(&[id, ents.len() as u32]);
        let list: Vec<u32> = ents.iter().flat_map(|&(pa, len)| [pa as u32, (pa as u64 >> 32) as u32, len as u32, 0]).collect();
        self.exec_ok(&attach, &list)
    }

    /// What GET_DISPLAY_INFO tells of the monitors.
    fn display_info(&mut self) -> Option<Monitors> {
        let r = self.exec(&hdr(CMD_GET_DISPLAY_INFO), &[], HDR + MAX_SCANOUTS * 24)?;
        let w = |i: usize| r[i];
        if w(0) != RESP_OK_DISPLAY_INFO {
            self.error(CMD_GET_DISPLAY_INFO, w(0));
            return None;
        }
        // Each is { rect { x, y, width, height }, enabled, flags }, after the header.
        Some(core::array::from_fn(|i| {
            let base = HDR / 4 + i * 6;
            (w(base + 4) != 0).then_some((w(base + 2), w(base + 3)))
        }))
    }

    /// Shows a picture on every output with a monitor, and on no other one. An output that has one
    /// already keeps its size until the monitor wants another one. Whether something changed.
    fn look_again(&mut self) -> bool {
        let Some(now) = self.display_info() else { return false };
        let before = core::mem::replace(&mut self.monitors, now);
        // Without any monitor the last ones stay: there is always a screen.
        let gone = |i: usize| now[i].is_none() && now.iter().any(|m| m.is_some());
        let mut changed = false;
        for i in 0..MAX_SCREENS {
            let output = i as u32;
            let head = self.heads.iter().find(|h| h.output == output).map(|h| (h.fb.w, h.fb.h));
            match (now[i], head) {
                (Some(size), None) => {
                    let (w, h) = if usable(size) { size } else { DEFAULT_MODE };
                    klog!("gpu: output {} plugged in, {}x{}", output, w, h);
                    changed |= self.switch_mode(output, w, h);
                }
                (Some(size), Some(shown)) if before[i] != now[i] && usable(size) && shown != size => {
                    klog!("gpu: host display {} changed to {}x{}", output, size.0, size.1);
                    changed |= self.switch_mode(output, size.0, size.1);
                }
                (None, Some(_)) if gone(i) => {
                    klog!("gpu: output {} unplugged", output);
                    self.set_scanout(output, 0, 0, 0);
                    if let Some(at) = self.heads.iter().position(|h| h.output == output) {
                        let old = self.heads.remove(at);
                        self.destroy_surface(old.fb, true);
                    }
                    changed = true;
                }
                _ => {}
            }
        }
        changed
    }

    /// Create a 2D resource with fresh backing attached.
    fn create_surface(&mut self, w: u32, h: u32, format: u32) -> Option<Surface> {
        let id = self.new_id();
        let mem = Backing::new(w as usize * h as usize * 4)?;
        // QEMU on Windows shows only resources that were made for scan-out, which the 2D command cannot say.
        let made = if self.virgl {
            let rest = [id, 2, format, BIND_RENDER_TARGET | BIND_SCANOUT, w, h, 1, 1, 0, 0, FLAG_Y_0_TOP, 0];
            self.exec_ok(&hdr(gpu3d::CMD_RESOURCE_CREATE_3D), &rest)
        } else {
            self.exec_ok(&hdr(CMD_RESOURCE_CREATE_2D), &[id, format, w, h])
        };
        if !made {
            return None;
        }
        let surf = Surface { id, w, h, mem };
        if !self.attach_frames(id, &surf.mem.frames) {
            self.destroy_surface(surf, false);
            return None;
        }
        Some(surf)
    }

    /// Detach the backing, release the host resource and free the frames.
    fn destroy_surface(&mut self, s: Surface, attached: bool) {
        if attached {
            let mut detach = [0u32; 8];
            detach[..6].copy_from_slice(&hdr(CMD_RESOURCE_DETACH_BACKING));
            detach[6] = s.id;
            self.exec_ok(&detach, &[]);
        }
        let mut unref = [0u32; 8];
        unref[..6].copy_from_slice(&hdr(CMD_RESOURCE_UNREF));
        unref[6] = s.id;
        self.exec_ok(&unref, &[]);
        if self.broken {
            // The device may still DMA into the backing: never reuse it.
            core::mem::forget(s.mem);
        }
    }

    /// Shows a resource on an output; none with the number 0.
    fn set_scanout(&mut self, output: u32, id: u32, w: u32, h: u32) -> bool {
        let mut c = [0u32; 12];
        c[..6].copy_from_slice(&hdr(CMD_SET_SCANOUT));
        c[6..].copy_from_slice(&[0, 0, w, h, output, id]);
        self.exec_ok(&c, &[])
    }

    fn transfer_cmd(id: u32, stride: u32, r: Rect) -> [u32; 14] {
        let off = r.y as u64 * stride as u64 + r.x as u64 * 4;
        let mut c = [0u32; 14];
        c[..6].copy_from_slice(&hdr(CMD_TRANSFER_TO_HOST_2D));
        c[6..].copy_from_slice(&[r.x as u32, r.y as u32, r.w as u32, r.h as u32, off as u32, (off >> 32) as u32, id, 0]);
        c
    }

    fn flush_cmd(id: u32, r: Rect) -> [u32; 12] {
        let mut c = [0u32; 12];
        c[..6].copy_from_slice(&hdr(CMD_RESOURCE_FLUSH));
        c[6..].copy_from_slice(&[r.x as u32, r.y as u32, r.w as u32, r.h as u32, id, 0]);
        c
    }

    /// Create a scan-out surface of `w`x`h`, show it on an output and drop the old one.
    fn switch_mode(&mut self, output: u32, w: u32, h: u32) -> bool {
        let Some(s) = self.create_surface(w, h, FORMAT_B8G8R8X8) else {
            klog!("gpu: cannot create a {}x{} surface", w, h);
            return false;
        };
        if !self.set_scanout(output, s.id, w, h) {
            self.destroy_surface(s, true);
            return false;
        }
        // Show the (black) new surface right away; the compositor repaints it.
        self.queue(&Self::flush_cmd(s.id, Rect::new(0, 0, w as i32, h as i32)));
        self.submit();
        let head = Head { output, fb: s, damage: None };
        match self.heads.binary_search_by_key(&output, |h| h.output) {
            Ok(i) => {
                let old = core::mem::replace(&mut self.heads[i], head);
                self.destroy_surface(old.fb, true);
            }
            Err(i) => self.heads.insert(i, head),
        }
        true
    }

    // ---- cursor queue ------------------------------------------------------------

    /// Send a cursor command (fire-and-forget; slots are recycled in order).
    fn cursor_cmd(&mut self, ty: u32, output: u32, x: i32, y: i32, id: u32) {
        let Some(q) = self.cursorq.as_mut() else { return };
        while q.pop_used().is_some() {
            self.cinflight -= 1;
        }
        if self.cinflight == CURSOR_SLOTS {
            let q2 = &*q;
            if !self.sig.wait(self.has_irq, 100, || q2.has_used()) {
                return; // drop this update; the next one will catch up
            }
            while q.pop_used().is_some() {
                self.cinflight -= 1;
            }
        }
        let mut c = [0u32; 14];
        c[..6].copy_from_slice(&hdr(ty));
        c[6..].copy_from_slice(&[output, x.max(0) as u32, y.max(0) as u32, 0, id, self.hot.0, self.hot.1, 0]);
        let off = (self.cnext % CURSOR_SLOTS) * CURSOR_SLOT;
        unsafe {
            let p = self.cslots.ptr::<u32>(off);
            for (i, &w) in c.iter().enumerate() {
                p.add(i).write_volatile(w);
            }
        }
        if q.add(&[(self.cslots.pa + off, c.len() * 4, false)]).is_some() {
            self.cnext += 1;
            self.cinflight += 1;
            q.kick();
        }
    }
}

impl Drop for VirtioGpu {
    /// Reset the device first so it stops using the queues and backings
    /// that are freed with the rest of the fields.
    fn drop(&mut self) {
        CONFIG.store(0, Ordering::Relaxed);
        self.t.set_status(0);
    }
}

impl VirtioGpu {
    fn size(&self) -> (u32, u32) {
        self.heads.first().map_or(DEFAULT_MODE, |h| (h.fb.w, h.fb.h))
    }

    fn present(&mut self, output: u32, back: &[Px], stride: usize, r: Rect) {
        if self.broken {
            return;
        }
        let Some(head) = self.heads.iter_mut().find(|h| h.output == output) else { return };
        let s = &head.fb;
        let (id, w, h, va) = (s.id, s.w, s.h, s.mem.va);
        let r = r.intersect(&Rect::new(0, 0, w as i32, h as i32));
        if r.is_empty() || back.len() < r.bottom() as usize * stride {
            return;
        }
        let dst = va as *mut u32;
        for y in r.y as usize..r.bottom() as usize {
            let src = &back[y * stride + r.x as usize..y * stride + r.right() as usize];
            convert_row(src, unsafe { dst.add(y * w as usize + r.x as usize) }, r.x as usize, y, (16, 8, 0));
        }
        dma_barrier();
        head.damage = Some(head.damage.map_or(r, |d| d.union(&r)));
        self.queue(&Self::transfer_cmd(id, w * 4, r));
    }

    fn flush(&mut self) {
        if self.broken {
            return;
        }
        for i in 0..self.heads.len() {
            if let Some(d) = self.heads[i].damage.take() {
                self.queue(&Self::flush_cmd(self.heads[i].fb.id, d));
            }
        }
        self.submit();
        if !self.has_irq {
            look_for_events();
        }
    }

    fn set_cursor(&mut self, img: &[u32], hot: (u32, u32)) -> bool {
        if self.broken || self.cursorq.is_none() || img.len() < 32 * 32 {
            return false;
        }
        if self.cursor.is_none() {
            self.cursor = self.create_surface(CURSOR_DIM, CURSOR_DIM, FORMAT_B8G8R8A8);
        }
        let Some(c) = self.cursor.as_ref() else { return false };
        let (id, va) = (c.id, c.mem.va);
        // B8G8R8A8 in memory is 0xAARRGGBB as a little-endian word, the same as `img`.
        let dst = va as *mut u32;
        for y in 0..CURSOR_DIM as usize {
            for x in 0..CURSOR_DIM as usize {
                let v = if x < 32 && y < 32 { img[y * 32 + x] } else { 0 };
                unsafe { dst.add(y * CURSOR_DIM as usize + x).write_volatile(v) };
            }
        }
        dma_barrier();
        let full = Rect::new(0, 0, CURSOR_DIM as i32, CURSOR_DIM as i32);
        if !self.exec_ok(&Self::transfer_cmd(id, CURSOR_DIM * 4, full), &[]) {
            return false;
        }
        self.hot = (hot.0.min(CURSOR_DIM - 1), hot.1.min(CURSOR_DIM - 1));
        self.cursor_cmd(CMD_UPDATE_CURSOR, self.cursor_on, 0, 0, id);
        true
    }

    fn move_cursor(&mut self, output: u32, x: i32, y: i32) {
        if self.broken {
            return;
        }
        if output == self.cursor_on {
            self.cursor_cmd(CMD_MOVE_CURSOR, output, x, y, 0);
            return;
        }
        // Without a picture it is gone from the other screen.
        self.cursor_cmd(CMD_UPDATE_CURSOR, self.cursor_on, 0, 0, 0);
        self.cursor_on = output;
        let id = self.cursor.as_ref().map_or(0, |c| c.id);
        self.cursor_cmd(CMD_UPDATE_CURSOR, output, x, y, id);
    }

    fn set_mode(&mut self, output: u32, w: u32, h: u32) -> bool {
        let Some(shown) = self.heads.iter().find(|h| h.output == output).map(|h| (h.fb.w, h.fb.h)) else { return false };
        if self.broken || !usable((w, h)) {
            return false;
        }
        if shown == (w, h) {
            return true;
        }
        let ok = self.switch_mode(output, w, h);
        if ok && output == 0 {
            klog!("gpu: virtio-gpu {}x{}", w, h);
        } else if ok {
            klog!("gpu: output {} {}x{}", output, w, h);
        }
        ok
    }
}

/// Initialise the device; on success it is kept for the window server
/// (see `take_display`). On any failure the firmware framebuffer stays.
pub fn probe(pci: PciDevice) {
    let Some(mut t) = Transport::new(pci) else { return };
    let Some(features) = t.begin_init(F_VIRGL) else { return };
    let sig = IrqSignal::new();
    sig.isr.store(t.isr, Ordering::Relaxed);
    let has_irq = t.setup_irq(interrupt, sig.ctx());
    let Some(ctrlq) = t.setup_queue(0, 64) else {
        klog!("gpu: virtio-gpu has no control queue");
        return;
    };
    let cursorq = t.setup_queue(1, CURSOR_SLOTS as u16);
    let (Some(slots), Some(cslots)) = (DmaBuf::new(MAX_SLOTS * SLOT), DmaBuf::new(CURSOR_SLOTS * CURSOR_SLOT)) else { return };
    t.finish_init();
    let nslots = MAX_SLOTS.min(ctrlq.size as usize / 2);
    let mut g = Box::new(VirtioGpu {
        t,
        ctrlq,
        cursorq,
        sig,
        has_irq,
        slots,
        nslots,
        queued: 0,
        inflight: 0,
        heads: Vec::new(),
        monitors: [None; MAX_SCREENS],
        next_id: 1,
        cursor: None,
        cursor_on: 0,
        cslots,
        cnext: 0,
        cinflight: 0,
        hot: (0, 0),
        broken: false,
        errors: 0,
        patience_ms: 2000,
        virgl: features & F_VIRGL != 0,
        caps: Vec::new(),
    });
    g.look_again();
    if g.heads.is_empty() && !g.switch_mode(0, DEFAULT_MODE.0, DEFAULT_MODE.1) {
        klog!("gpu: virtio-gpu initialisation failed, keeping the firmware framebuffer");
        return; // dropping `g` resets the device
    }
    let (w, h) = g.size();
    klog!("gpu: virtio-gpu {}x{} ({}, cursor {})", w, h, if has_irq { "irq" } else { "polled" }, if g.cursorq.is_some() { "hw" } else { "sw" });
    if features & F_VIRGL != 0 {
        g.patience_ms = 30_000;
        g.caps = g.read_caps();
        klog!("gpu: 3D {}", if g.caps.is_empty() { "of a kind we do not know" } else { "by virgl" });
    }
    CONFIG.store(g.t.device_cfg, Ordering::Relaxed);
    *GPU.lock() = Some(g);
}
