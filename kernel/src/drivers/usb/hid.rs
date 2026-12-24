//! USB HID: boot-protocol keyboards and mice, plus absolute pointers
//! (tablets such as QEMU's `usb-tablet`, touch screens) and report-protocol
//! mice described by their report descriptor (`libs/system/usbhid`).
//!
//! Every device keeps one interrupt-IN transfer queued; each report is
//! translated into input events on the xHCI event thread. Key codes are
//! HID usage IDs already, which is what the input layer expects. USB
//! keyboards do not repeat keys themselves, so a small thread does that.

use alloc::boxed::Box;
use alloc::sync::Arc;

use usbhid::{Field, PointerLayout, parse_report_desc};

use super::xhci::{ClassDriver, Device};
use super::{DESC_REPORT, InterfaceDesc, KIND_INTERRUPT, REQ_GET_DESCRIPTOR, RT_CLASS_IFACE_OUT, RT_IFACE_IN};
use crate::sync::SpinLock;

const REQ_SET_IDLE: u8 = 0x0a;
const REQ_SET_PROTOCOL: u8 = 0x0b;
const PROTOCOL_BOOT: u16 = 0;

pub fn matches(i: &InterfaceDesc) -> bool {
    i.class == 3 && i.find_ep(KIND_INTERRUPT, true).is_some()
}

// ---- devices ----------------------------------------------------------------

enum Kind {
    BootKeyboard,
    BootMouse,
    Pointer(PointerLayout),
}

struct Hid {
    kind: Kind,
    /// Previous keyboard report (modifiers + 6 keys).
    prev: SpinLock<[u8; 8]>,
    buttons: SpinLock<u32>,
}

impl Hid {
    fn report(&self, r: &[u8]) {
        match &self.kind {
            Kind::BootKeyboard => self.keyboard(r),
            Kind::BootMouse => {
                if r.len() < 3 {
                    return;
                }
                // Move first so a click lands where the pointer went.
                let (dx, dy) = (r[1] as i8 as i32, r[2] as i8 as i32);
                // HID counts a turn away from the user as positive.
                let wheel = -r.get(3).map_or(0, |&w| w as i8 as i32);
                if dx != 0 || dy != 0 || wheel != 0 {
                    crate::input::mouse_rel(dx, dy, wheel);
                }
                self.set_buttons(r[0] as u32 & 7);
            }
            Kind::Pointer(l) => self.pointer(l, r),
        }
    }

    fn set_buttons(&self, b: u32) {
        let mut cur = self.buttons.lock();
        if *cur != b {
            *cur = b;
            crate::input::buttons(b);
        }
    }

    fn keyboard(&self, r: &[u8]) {
        if r.len() < 3 {
            return;
        }
        let mut new = [0u8; 8];
        let n = r.len().min(8);
        new[..n].copy_from_slice(&r[..n]);
        // ErrorRollOver (too many keys): keep the previous key state.
        if new[2..].contains(&1) {
            return;
        }
        let old = core::mem::replace(&mut *self.prev.lock(), new);
        let changed = old[0] ^ new[0];
        for bit in 0..8 {
            if changed & (1 << bit) != 0 {
                crate::input::key_event(0xe0 + bit, new[0] & (1 << bit) != 0);
            }
        }
        for &k in &old[2..] {
            if k > 3 && !new[2..].contains(&k) {
                crate::input::key_event(k as u32, false);
                repeat::release(k as u32);
            }
        }
        for &k in &new[2..] {
            if k > 3 && !old[2..].contains(&k) {
                crate::input::key_event(k as u32, true);
                repeat::press(k as u32);
            }
        }
    }

    fn pointer(&self, l: &PointerLayout, r: &[u8]) {
        let data = if l.uses_ids {
            match r.split_first() {
                Some((&id, rest)) if id == l.report_id => rest,
                _ => return,
            }
        } else {
            r
        };
        let mut b = 0;
        for f in &l.buttons {
            if f.extract(data).unwrap_or(0) != 0 {
                b |= match f.usage & 0xffff {
                    1 => abi::button::LEFT,
                    2 => abi::button::RIGHT,
                    3 => abi::button::MIDDLE,
                    _ => 0,
                };
            }
        }
        let (Some(x), Some(y)) = (l.x.extract(data), l.y.extract(data)) else {
            self.set_buttons(b);
            return;
        };
        // HID counts a turn away from the user as positive.
        let wheel = l.wheel.and_then(|w| w.extract(data)).unwrap_or(0).wrapping_neg();
        if l.x.relative {
            if x != 0 || y != 0 || wheel != 0 {
                crate::input::mouse_rel(x, y, wheel);
            }
        } else {
            let scale = |v: i32, f: &Field| {
                let span = (f.max as i64 - f.min as i64).max(1);
                ((v as i64 - f.min as i64).clamp(0, span) * 32767 / span) as u32
            };
            crate::input::mouse_abs(scale(x, &l.x), scale(y, &l.y), wheel);
        }
        crate::input::hwheel(l.pan.and_then(|p| p.extract(data)).unwrap_or(0));
        // Move first so a click lands where the pointer went.
        self.set_buttons(b);
    }
}

struct HidDriver(Arc<Hid>);

impl ClassDriver for HidDriver {
    fn detach(&self) {
        // Release whatever was held so nothing stays stuck down.
        let hid = &self.0;
        if let Kind::BootKeyboard = hid.kind {
            hid.keyboard(&[0; 8]);
        }
        hid.set_buttons(0);
    }
}

pub fn attach(dev: &Arc<Device>, i: &InterfaceDesc) -> Option<Box<dyn ClassDriver>> {
    let ep = i.find_ep(KIND_INTERRUPT, true)?;
    let d = dev.descriptor();
    let iface = i.number as u16;
    let kind = match (i.subclass, i.protocol) {
        (1, 1) => Kind::BootKeyboard,
        (1, 2) => Kind::BootMouse,
        _ => {
            let len = if i.hid_report_len > 0 { i.hid_report_len as usize } else { 512 };
            let mut desc = alloc::vec![0u8; len.min(4096)];
            let layout = match dev.control_in(RT_IFACE_IN, REQ_GET_DESCRIPTOR, (DESC_REPORT as u16) << 8, iface, &mut desc) {
                Ok(n) => {
                    let (fields, ids) = parse_report_desc(&desc[..n]);
                    PointerLayout::from_fields(&fields, ids)
                }
                Err(e) => {
                    klog!("usb-hid: slot {}: report descriptor unavailable ({:?})", dev.slot, e);
                    None
                }
            };
            match layout {
                Some(l) => Kind::Pointer(l),
                None if (d.vendor, d.product) == (0x0627, 0x0001) => Kind::Pointer(PointerLayout::qemu_tablet()),
                None => {
                    klog!("usb-hid: slot {} interface {}: unsupported report layout", dev.slot, i.number);
                    return None;
                }
            }
        }
    };
    if matches!(kind, Kind::BootKeyboard | Kind::BootMouse)
        && let Err(e) = dev.control_out(RT_CLASS_IFACE_OUT, REQ_SET_PROTOCOL, PROTOCOL_BOOT, iface, &[])
    {
        klog!("usb-hid: slot {}: SET_PROTOCOL failed ({:?})", dev.slot, e);
    }
    // Report only on change; a STALL here is allowed (mice often refuse).
    let _ = dev.control_out(RT_CLASS_IFACE_OUT, REQ_SET_IDLE, 0, iface, &[]);
    let what = match &kind {
        Kind::BootKeyboard => "keyboard (boot protocol)",
        Kind::BootMouse => "mouse (boot protocol)",
        Kind::Pointer(l) if l.x.relative => "mouse (report protocol)",
        Kind::Pointer(_) => "absolute pointer",
    };
    if matches!(kind, Kind::BootKeyboard) {
        repeat::start();
    }
    let hid = Arc::new(Hid { kind, prev: SpinLock::named("hid-prev", [0; 8]), buttons: SpinLock::named("hid-btn", 0) });
    let h = hid.clone();
    let len = (ep.max_packet & 0x7ff).clamp(8, 64) as usize;
    if !dev.start_interrupt_in(ep.address, len, Arc::new(move |r: &[u8]| h.report(r))) {
        klog!("usb-hid: slot {}: could not start the interrupt pipe", dev.slot);
        return None;
    }
    klog!("usb-hid: slot {} interface {}: {} {:04x}:{:04x}, endpoint {:#x}", dev.slot, i.number, what, d.vendor, d.product, ep.address);
    Some(Box::new(HidDriver(hid)))
}

/// Software key repeat for USB keyboards, as the settings want it.
mod repeat {
    use crate::hal::now_ns;
    use crate::sched::{self, WaitQueue};
    use crate::sync::SpinLock;
    use core::sync::atomic::{AtomicBool, Ordering};

    fn delay_ns() -> u64 {
        crate::config::get(abi::config::KEY_DELAY).max(1) as u64 * 1_000_000
    }
    fn rate_ns() -> u64 {
        1_000_000_000 / crate::config::get(abi::config::KEY_RATE).max(1) as u64
    }

    /// Key being repeated and when it repeats next.
    static HELD: SpinLock<Option<(u32, u64)>> = SpinLock::named("hid-repeat", None);
    static WQ: WaitQueue = WaitQueue::new();
    static STARTED: AtomicBool = AtomicBool::new(false);

    pub fn start() {
        if !STARTED.swap(true, Ordering::Relaxed) {
            sched::spawn_kernel("usb-kbd-repeat", run);
        }
    }

    pub fn press(code: u32) {
        // Modifiers and lock keys don't repeat.
        if code >= 0xe0 || code == 0x39 || code == 0x53 || code == 0x47 {
            return;
        }
        *HELD.lock() = Some((code, now_ns() + delay_ns()));
        WQ.wake_all();
    }

    pub fn release(code: u32) {
        let mut h = HELD.lock();
        if h.is_some_and(|(c, _)| c == code) {
            *h = None;
        }
    }

    fn run() {
        loop {
            WQ.wait_until(|| HELD.lock().is_some());
            let Some((code, next)) = *HELD.lock() else {
                continue;
            };
            if now_ns() >= next {
                let mut h = HELD.lock();
                if *h == Some((code, next)) {
                    *h = Some((code, now_ns() + rate_ns()));
                    drop(h);
                    crate::input::key_event(code, true);
                }
            } else {
                sched::sleep_until(next);
            }
        }
    }
}
