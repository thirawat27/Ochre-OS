//! What the window server gets from the kernel ([`windowing::Host`]).

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::{Event, Rect, err};
use gfx::Px;
use windowing::{Host, InputEvent, Shape, shown_pages};

use super::display::{Display, Output};
use crate::mm::paging::flags;
use crate::mm::vmm::VmError;
use crate::mm::{PAGE_SIZE, frame, kvm};
use crate::permission::{self, Who};
use crate::{input, proc, sched};

/// Draw the hardware cursor of the display (virtio-gpu) instead of painting
/// the cursor into the picture: boot option `hwcursor`. Off by default,
/// because whether the host shows a guest's hardware cursor depends on the
/// emulator's display (with some it is never shown) and screenshots never
/// contain it.
pub static HW_CURSOR: AtomicBool = AtomicBool::new(false);

/// The kernel as the window server sees it, with the display.
pub struct Kernel {
    pub display: Box<dyn Display>,
}

/// The memory of a window: shared by its program and the kernel.
pub struct Buffer {
    /// The pages. Those that the window is too small to show are all `spare`.
    frames: Vec<usize>,
    /// Memory for the pages that the window does not need yet (0: it needs all).
    spare: usize,
    /// What a page holds until the program has drawn there.
    plain: Px,
    /// Where the kernel sees it, and where the program does.
    kva: usize,
    pub user_va: usize,
}

impl windowing::Buffer for Buffer {
    fn pixels(&self) -> &[Px] {
        // SAFETY: `frames` stay mapped at `kva` until the buffer is freed.
        unsafe { core::slice::from_raw_parts(self.kva as *const Px, self.frames.len() * PAGE_SIZE / 8) }
    }
}

impl Buffer {
    /// Its size in bytes.
    pub fn size(&self) -> usize {
        self.frames.len() * PAGE_SIZE
    }

    /// A frame full of pixels of one color.
    fn alloc_plain(plain: Px) -> Option<usize> {
        let f = frame::alloc_for_program()?;
        // SAFETY: the frame is nobody else's yet, and the direct map holds all of it.
        unsafe { core::slice::from_raw_parts_mut(crate::mm::p2v(f) as *mut Px, PAGE_SIZE / 8) }.fill(plain);
        Some(f)
    }

    /// The memory of a buffer that no program sees yet.
    fn new(shape: Shape, plain: Px) -> Option<Buffer> {
        let shown = shown_pages(PAGE_SIZE, shape.stride, shape.w, shape.h);
        let pages = ((shape.stride * shape.rows) as usize * 8).div_ceil(PAGE_SIZE).max(1);
        let spare = if (0..pages).all(&shown) { 0 } else { Self::alloc_plain(plain)? };
        let mut frames = Vec::with_capacity(pages);
        for page in 0..pages {
            match if shown(page) { Self::alloc_plain(plain) } else { Some(spare) } {
                Some(f) => frames.push(f),
                None => {
                    Self::free_frames(&frames, spare);
                    return None;
                }
            }
        }
        let Some(kva) = kvm::map_frames(&frames, flags::WRITE) else {
            Self::free_frames(&frames, spare);
            return None;
        };
        Some(Buffer { frames, spare, plain, kva, user_va: 0 })
    }

    fn free_frames(frames: &[usize], spare: usize) {
        frames.iter().filter(|f| **f != spare).for_each(|f| frame::free(*f));
        if spare != 0 {
            frame::free(spare);
        }
    }

    /// Takes it from everybody. Frames that a processor may still use stay as they are.
    fn free(self, pid: u32) {
        let mut unused = true;
        if self.user_va != 0
            && let Some(p) = proc::get(pid)
        {
            unused = p.aspace.lock().unmap(self.user_va, self.size()) != Err(VmError::Busy);
        }
        if kvm::unmap_frames(self.kva, self.frames.len()) && unused {
            Self::free_frames(&self.frames, self.spare);
        }
    }
}

impl Host for Kernel {
    type Buffer = Buffer;

    fn now(&self) -> u64 {
        crate::hal::now_ns()
    }

    fn minute_of_day(&self) -> i64 {
        (crate::time::local_time() / 60 % 1440) as i64
    }

    fn setting(&self, key: usize) -> i64 {
        crate::config::get(key)
    }

    fn log(&self, line: fmt::Arguments) {
        crate::log::log_fmt(line);
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        crate::fs::read_file(path).ok()
    }

    fn has_memory(&self, bytes: usize) -> bool {
        bytes <= frame::free_for_programs() / 2
    }

    fn wake(&self) {
        super::kick();
    }

    fn next_input(&mut self) -> Option<InputEvent> {
        input::pop()
    }

    fn modifiers(&self) -> u16 {
        input::modifiers()
    }

    fn keyboard_layout(&self) -> u32 {
        input::LAYOUT.load(Ordering::Relaxed)
    }

    fn send(&self, pid: u32, e: Event) {
        if let Some(p) = proc::get(pid) {
            p.push_event(e);
        }
    }

    fn send_all(&self, e: Event) {
        for p in proc::all() {
            p.push_event(e);
        }
    }

    fn user_of(&self, pid: u32) -> Option<u32> {
        proc::get(pid).map(|p| p.cred().uid)
    }

    fn start(&self, name: &str) {
        let opts = proc::SpawnOpts { who: Some(Who::at_desktop()), ..Default::default() };
        let _ = proc::spawn_ex(&alloc::format!("/sys/apps/{name}"), &[], 0, opts);
    }

    fn focused(&self, pid: u32) {
        sched::FOCUS_PID.store(pid, Ordering::Relaxed);
    }

    fn is_asking(&self) -> bool {
        permission::is_asking()
    }

    fn is_alone(&self) -> bool {
        crate::recovery::is_alone()
    }

    /// On a thread of its own: reading the account file sleeps, which the window server must not do.
    fn look_for_password(&self, uid: u32) {
        sched::spawn_kernel("lockinfo", move || {
            let has_password = crate::users::has_password(uid);
            if let Some(wm) = super::WM.lock().as_ref() {
                wm.lock_info(has_password);
            }
        });
    }

    /// On a thread of its own: it takes PBKDF2 time, and a second more after a wrong password.
    fn check_password(&self, uid: u32, password: Vec<u8>) {
        sched::spawn_kernel("unlock", move || {
            let right = password.len() <= abi::user::MAX_PASSWORD && crate::users::check_password(uid, &password);
            if let Some(wm) = super::WM.lock().as_mut() {
                wm.password_checked(right);
            }
            super::kick();
        });
    }

    fn new_buffer(&mut self, _window: u32, pid: u32, shape: Shape, plain: Px) -> Result<Buffer, isize> {
        let p = proc::get(pid).ok_or(-err::ESRCH)?;
        let mut b = Buffer::new(shape, plain).ok_or(-err::ENOMEM)?;
        let mapped = p.aspace.lock().map_shared(&b.frames, flags::WRITE);
        match mapped {
            Ok(va) => b.user_va = va,
            Err(_) => {
                b.free(pid);
                return Err(-err::ENOMEM);
            }
        }
        Ok(b)
    }

    fn grow_buffer(&mut self, pid: u32, b: &mut Buffer, shape: Shape) -> Result<(), isize> {
        if b.spare == 0 {
            return Ok(());
        }
        let shown = shown_pages(PAGE_SIZE, shape.stride, shape.w, shape.h);
        let mut new = Vec::new();
        for page in (0..b.frames.len()).filter(|&p| b.frames[p] == b.spare && shown(p)) {
            match Buffer::alloc_plain(b.plain) {
                Some(f) => new.push((page, f)),
                None => {
                    new.iter().for_each(|n| frame::free(n.1));
                    return Err(-err::ENOMEM);
                }
            }
        }
        if new.is_empty() {
            return Ok(());
        }
        new.iter().for_each(|&(page, f)| b.frames[page] = f);
        kvm::change_frames(b.kva, &new, flags::WRITE);
        if let Some(p) = proc::get(pid) {
            p.aspace.lock().change_shared(b.user_va, &new);
        }
        Ok(())
    }

    fn free_buffer(&mut self, pid: u32, b: Buffer) {
        b.free(pid);
    }

    fn outputs(&self) -> Vec<Output> {
        self.display.outputs()
    }

    fn screens_changed(&self) -> bool {
        super::SCREENS_CHANGED.swap(false, Ordering::AcqRel)
    }

    fn look_again(&mut self) -> bool {
        self.display.look_again()
    }

    fn is_fixed(&self) -> bool {
        self.display.is_fixed()
    }

    fn set_mode(&mut self, output: u32, w: u32, h: u32) -> bool {
        self.display.set_mode(output, w, h)
    }

    fn main_screen(&mut self, w: u32, h: u32) {
        super::set_main_screen(self.display.linear_fb(), w, h);
    }

    fn present(&mut self, output: u32, back: &[Px], stride: usize, r: Rect) {
        self.display.present(output, back, stride, r);
    }

    fn flush(&mut self) {
        self.display.flush();
    }

    fn set_cursor(&mut self, img: &[u32], hot: (u32, u32)) -> bool {
        HW_CURSOR.load(Ordering::Relaxed) && self.display.set_cursor(img, hot)
    }

    fn move_cursor(&mut self, output: u32, x: i32, y: i32) {
        self.display.move_cursor(output, x, y);
    }
}
