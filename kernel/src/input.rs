//! Input subsystem: what the keys type (the layouts are in the crate `keymap`), and a queue of raw
//! input events consumed by the window server.
//!
//! Drivers (PS/2, virtio-input, USB HID) report keys as USB HID usage codes.

use alloc::collections::VecDeque;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::sync::SpinLock;
use keymap::Keyboard;
pub use windowing::InputEvent;

static QUEUE: SpinLock<VecDeque<InputEvent>> = SpinLock::named("input", VecDeque::new());
/// All keyboards together, wherever they are connected.
static KEYBOARD: SpinLock<Keyboard> = SpinLock::named("keyboard", Keyboard::new());
static BUTTONS: AtomicU32 = AtomicU32::new(0);
pub static HAVE_INPUT: AtomicBool = AtomicBool::new(false);

fn push(e: InputEvent) {
    {
        let mut q = QUEUE.lock();
        if q.len() > 1024 {
            q.pop_front();
        }
        q.push_back(e);
    }
    if crate::textmode::active() {
        crate::textmode::input_ready();
    } else {
        crate::wm::input_ready();
    }
}

pub fn pop() -> Option<InputEvent> {
    QUEUE.lock().pop_front()
}

pub fn modifiers() -> u16 {
    KEYBOARD.lock().mods()
}

/// Number of the layout in use, in [`keymap::LAYOUTS`].
pub fn layout() -> u32 {
    KEYBOARD.lock().layout() as u32
}

pub fn set_layout(l: u32) {
    KEYBOARD.lock().set_layout(l as usize);
    crate::wm::layout_changed();
}

/// The layouts to change between, a bit for each.
pub fn choose_layouts(l: u32) {
    KEYBOARD.lock().choose(l);
    crate::wm::layout_changed();
}

/// Report a key press/release (HID usage code).
pub fn key_event(code: u32, pressed: bool) {
    HAVE_INPUT.store(true, Ordering::Relaxed);
    let (strokes, changed) = {
        let mut k = KEYBOARD.lock();
        let before = k.layout();
        (k.key(code, pressed), k.layout() != before)
    };
    if changed {
        crate::wm::layout_changed();
    }
    for s in strokes.into_iter().flatten() {
        push(InputEvent::Key { code: s.code, pressed: s.pressed, mods: s.mods, ch: s.ch });
    }
}

/// `wheel`: steps, positive towards the user (scroll down), as `ev::WHEEL`
/// reports them. Drivers convert: HID and evdev events count the other way.
pub fn mouse_rel(dx: i32, dy: i32, wheel: i32) {
    HAVE_INPUT.store(true, Ordering::Relaxed);
    push(InputEvent::MouseRel { dx, dy, wheel });
}

pub fn mouse_abs(x: u32, y: u32, wheel: i32) {
    HAVE_INPUT.store(true, Ordering::Relaxed);
    push(InputEvent::MouseAbs { x, y, wheel });
}

pub fn hwheel(d: i32) {
    if d != 0 {
        HAVE_INPUT.store(true, Ordering::Relaxed);
        push(InputEvent::HWheel { d });
    }
}

pub fn buttons(b: u32) {
    if BUTTONS.swap(b, Ordering::Relaxed) != b {
        push(InputEvent::Buttons { buttons: b });
    }
}

pub fn button(bit: u32, pressed: bool) {
    let cur = BUTTONS.load(Ordering::Relaxed);
    let new = if pressed { cur | bit } else { cur & !bit };
    buttons(new);
}
