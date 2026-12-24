//! `ochre.h`: windows, text and sound for programs in C.
//!
//! A program has its picture in memory of its own, 0xRRGGBB for each pixel,
//! and shows it in the window. The title bar is drawn here, where the window
//! server expects its buttons (`libs/graphics/wm/src/draw.rs`).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_float, c_int, c_uint};
use core::ptr::null_mut;

use abi::win::{RESIZABLE, TITLE_H};
use abi::{Rect, config, ev, win};
use gfx::{Canvas, Px, color};
use rt::win::RawWindow;
use text::{FontData, FontSet, Style};

use crate::thread::LIB;
use crate::{EINVAL, Global, cstr, set_errno, sysret};

/// Between two buttons of the title bar.
const APART: i32 = 32;
/// Largest side of a window or of a picture.
const MAX_SIDE: c_int = 16384;

pub struct Window {
    raw: RawWindow,
    title: String,
    w: i32,
    h: i32,
    resizable: bool,
    focused: bool,
    /// The button under the pointer, from the end.
    under: Option<i32>,
}

/// An event as C gets it. The place is in the picture; `code` is the key, the
/// button or the steps of the wheel.
#[repr(C)]
pub struct ochre_event {
    kind: c_int,
    window: *mut Window,
    x: c_int,
    y: c_int,
    code: c_int,
    character: c_uint,
    mods: c_uint,
}

static WINDOWS: Global<Vec<*mut Window>> = Global::new(Vec::new());

fn title_of(p: *const c_char) -> String {
    String::from_utf8_lossy(unsafe { cstr(p) }).into_owned()
}

/// A window pointer from C, if it is open.
fn window<'a>(p: *mut Window) -> Option<&'a mut Window> {
    if WINDOWS.get().contains(&p) {
        return Some(unsafe { &mut *p });
    }
    set_errno(EINVAL);
    None
}

impl Window {
    fn canvas(&mut self) -> Canvas<'_> {
        let (stride, rows) = (self.raw.stride as i32, self.h + TITLE_H);
        let px = unsafe { core::slice::from_raw_parts_mut(self.raw.buf, stride as usize * rows as usize) };
        Canvas::new(px, self.w, rows, stride)
    }

    fn buttons(&self) -> i32 {
        if self.resizable { 3 } else { 2 }
    }

    /// Where the middle of button `i` is, counted from the end of the bar.
    fn middle(&self, i: i32) -> i32 {
        let away = TITLE_H / 2 + i * APART;
        if rt::config_get(config::BUTTONS_LEFT) == 1 { away } else { self.w - away }
    }

    fn draw_bar(&mut self) {
        let theme = gfx::theme_from_config(rt::config_get(config::THEME));
        let left = rt::config_get(config::BUTTONS_LEFT) == 1;
        let ink = if self.focused { theme.text } else { theme.text2 };
        let (w, count, under) = (self.w, self.buttons(), self.under);
        let middles: Vec<i32> = (0..count).map(|i| self.middle(i)).collect();
        let resizable = self.resizable;
        let title = self.title.clone();
        let mut c = self.canvas();
        c.set_rect(Rect::new(0, 0, w, TITLE_H), theme.bg);
        let y = TITLE_H / 2;
        for (i, &x) in middles.iter().enumerate() {
            // Close, maximize if there is one, minimize.
            let kind = if resizable || i == 0 { i } else { 2 };
            let on = under == Some(i as i32);
            let ink = if on && kind == 0 { color::hex(0xffffff) } else { ink };
            if on {
                c.round_rect(Rect::new(x - 14, y - 14, 28, 28), 8, if kind == 0 { color::hex(0xc42b1c) } else { theme.surface_hover });
            }
            match kind {
                0 => {
                    c.line(x - 5, y - 5, x + 5, y + 5, ink, 1);
                    c.line(x - 5, y + 5, x + 5, y - 5, ink, 1);
                }
                1 => c.round_rect_outline(Rect::new(x - 5, y - 5, 11, 11), 2, ink),
                _ => c.hline(x - 5, y, 11, ink),
            }
        }
        let taken = TITLE_H / 2 + count * APART;
        let (from, end) = if left { (taken, w - 14) } else { (14, w - taken) };
        c.set_clip(Rect::new(from, 0, (end - from).max(0), TITLE_H));
        let f = fonts();
        let (_, _, high) = f.line_metrics(13.0);
        f.draw(&mut c, from, (TITLE_H - high) / 2, &title, 13.0, Style::Bold, ink);
        rt::win::present(self.raw.id, Rect::new(0, 0, w, TITLE_H));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_window_open(title: *const c_char, w: c_int, h: c_int, flags: c_int) -> *mut Window {
    if !(32..=MAX_SIDE).contains(&w) || !(16..=MAX_SIDE).contains(&h) || flags & !1 != 0 {
        set_errno(EINVAL);
        return null_mut();
    }
    let _g = LIB.hold();
    let title = title_of(title);
    let resizable = flags & 1 != 0;
    let raw = match rt::win::create(&title, 0, 0, w as u32, h as u32, win::CENTER | if resizable { RESIZABLE } else { 0 }) {
        Ok(r) => r,
        Err(e) => {
            sysret(e);
            return null_mut();
        }
    };
    let mut new = Box::new(Window { raw, title, w, h, resizable, focused: true, under: None });
    let bg = gfx::theme_from_config(rt::config_get(config::THEME)).bg;
    new.canvas().clear(bg);
    new.draw_bar();
    rt::win::present(new.raw.id, Rect::new(0, 0, w, h + TITLE_H));
    let p = Box::into_raw(new);
    WINDOWS.get().push(p);
    p
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_window_close(p: *mut Window) {
    let _g = LIB.hold();
    if let Some(w) = window(p) {
        rt::win::destroy(w.raw.id);
        WINDOWS.get().retain(|&x| x != p);
        drop(unsafe { Box::from_raw(p) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_window_title(p: *mut Window, title: *const c_char) -> c_int {
    let _g = LIB.hold();
    let Some(w) = window(p) else { return -1 };
    w.title = title_of(title);
    rt::win::set_title(w.raw.id, &w.title);
    w.draw_bar();
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_window_width(p: *mut Window) -> c_int {
    let _g = LIB.hold();
    window(p).map_or(-1, |w| w.w)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_window_height(p: *mut Window) -> c_int {
    let _g = LIB.hold();
    window(p).map_or(-1, |w| w.h)
}

/// Another size than the window's is stretched to it, pixel by pixel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_window_show(p: *mut Window, pixels: *const u32, pw: c_int, ph: c_int) -> c_int {
    let _g = LIB.hold();
    let Some(w) = window(p) else { return -1 };
    if pixels.is_null() || !(1..=MAX_SIDE).contains(&pw) || !(1..=MAX_SIDE).contains(&ph) {
        set_errno(EINVAL);
        return -1;
    }
    let (stride, width, height) = (w.raw.stride as usize, w.w as usize, w.h as usize);
    let (pw, ph) = (pw as usize, ph as usize);
    let src = unsafe { core::slice::from_raw_parts(pixels, pw * ph) };
    let dst = unsafe { core::slice::from_raw_parts_mut(w.raw.buf.add(stride * TITLE_H as usize), stride * height) };
    for (y, row) in dst.chunks_exact_mut(stride).enumerate() {
        let from = &src[y * ph / height * pw..][..pw];
        if pw == width {
            row.iter_mut().zip(from).for_each(|(d, &s)| *d = color::hex(s));
        } else {
            row[..width].iter_mut().enumerate().for_each(|(x, d)| *d = color::hex(from[x * pw / width]));
        }
    }
    rt::win::present(w.raw.id, Rect::new(0, TITLE_H, w.w, w.h));
    0
}

/// 1 and the next event, or 0 when none came in `ms` milliseconds (below 0: wait for one).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_event_wait(out: *mut ochre_event, ms: c_int) -> c_int {
    let start = rt::time::uptime_ms();
    loop {
        let left = (ms >= 0).then(|| (ms as u64).saturating_sub(rt::time::uptime_ms() - start));
        let Some(e) = rt::win::event_wait(left) else { return 0 };
        let _g = LIB.hold();
        let place = WINDOWS.get().iter().copied().find(|&w| unsafe { (*w).raw.id } == e.window);
        if e.kind == ev::SETTINGS_CHANGED {
            WINDOWS.get().iter().for_each(|&w| unsafe { &mut *w }.draw_bar());
        }
        let Some(p) = place else { continue };
        let w = unsafe { &mut *p };
        match e.kind {
            ev::FOCUS | ev::BLUR => {
                w.focused = e.kind == ev::FOCUS;
                w.draw_bar();
            }
            ev::RESIZE => {
                (w.w, w.h) = (e.x, e.y);
                w.draw_bar();
            }
            ev::MOUSE_MOVE | ev::MOUSE_LEAVE => {
                let in_bar = e.kind == ev::MOUSE_MOVE && e.y < 0;
                let under = (0..w.buttons()).find(|&i| in_bar && (e.x - w.middle(i)).abs() < APART / 2);
                if core::mem::replace(&mut w.under, under) != under {
                    w.draw_bar();
                }
                // Over the title bar the pointer is not in the picture.
                if in_bar {
                    continue;
                }
            }
            ev::MOUSE_DOWN if e.y < 0 => continue,
            ev::KEY_DOWN | ev::KEY_UP | ev::MOUSE_DOWN | ev::MOUSE_UP | ev::WHEEL | ev::HWHEEL | ev::CLOSE => {}
            _ => continue,
        }
        let out = unsafe { &mut *out };
        *out = ochre_event { kind: e.kind as c_int, window: p, x: e.x, y: e.y, code: e.code as c_int, character: e.ch, mods: e.mods as c_uint };
        return 1;
    }
}

// ---- text ------------------------------------------------------------------------------------

/// The font files, read when text is first drawn.
fn fonts() -> &'static mut FontSet {
    static FONTS: Global<Option<FontSet>> = Global::new(None);
    fn file(name: &str) -> &'static [u8] {
        rt::shm::file(&alloc::format!("/sys/fonts/{name}")).unwrap_or_default()
    }
    FONTS.get().get_or_insert_with(|| {
        FontSet::new(&FontData {
            regular: file("NotoSans-Regular.ttf"),
            bold: file("NotoSans-Bold.ttf"),
            mono: file("NotoSansMono-Regular.ttf"),
            thai: file("NotoSansThai-Regular.ttf"),
            thai_bold: file("NotoSansThai-Bold.ttf"),
            cjk: Some(|| file("NotoSansCJK-Regular.otf")),
        })
    })
}

fn style(n: c_int) -> Style {
    match n {
        1 => Style::Bold,
        2 => Style::Mono,
        _ => Style::Regular,
    }
}

fn size(px: c_float) -> f32 {
    if px.is_finite() { px.clamp(4.0, 400.0) } else { 13.0 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_text_width(s: *const c_char, px: c_float, look: c_int) -> c_int {
    let _g = LIB.hold();
    fonts().measure(&title_of(s), size(px), style(look))
}

/// Draw a line of UTF-8 into a picture, its top left at x, y; returns its width.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ochre_text(pixels: *mut u32, w: c_int, h: c_int, x: c_int, y: c_int, s: *const c_char, px: c_float, look: c_int, ink: u32) -> c_int {
    if pixels.is_null() || !(1..=MAX_SIDE).contains(&w) || !(1..=MAX_SIDE).contains(&h) {
        set_errno(EINVAL);
        return -1;
    }
    let _g = LIB.hold();
    let (f, s, px, look) = (fonts(), title_of(s), size(px), style(look));
    let (_, _, high) = f.line_metrics(px);
    let wide = f.measure(&s, px, look);
    // Marks and slanted letters reach a little out of their line.
    let edge = high / 2;
    let (x0, y0) = ((x.saturating_sub(edge)).clamp(0, w), (y.saturating_sub(edge)).clamp(0, h));
    let (x1, y1) = (x.saturating_add(wide + edge).clamp(x0, w), y.saturating_add(high + edge).clamp(y0, h));
    let (cw, ch) = ((x1 - x0) as usize, (y1 - y0) as usize);
    if cw == 0 || ch == 0 {
        return wide;
    }
    let all = unsafe { core::slice::from_raw_parts_mut(pixels, w as usize * h as usize) };
    let row = |r: usize| (y0 as usize + r) * w as usize + x0 as usize;
    let mut part: Vec<Px> = Vec::with_capacity(cw * ch);
    (0..ch).for_each(|r| part.extend(all[row(r)..][..cw].iter().map(|&p| color::hex(p))));
    f.draw(&mut Canvas::new(&mut part, cw as i32, ch as i32, cw as i32), x - x0, y - y0, &s, px, look, color::hex(ink));
    for r in 0..ch {
        for (d, &p) in all[row(r)..][..cw].iter_mut().zip(&part[r * cw..]) {
            *d = (color::r(p) >> 8) << 16 | (color::g(p) >> 8) << 8 | color::b(p) >> 8;
        }
    }
    wide
}

// ---- sound -------------------------------------------------------------------------------------

/// A descriptor that plays the 16-bit samples written to it.
#[unsafe(no_mangle)]
pub extern "C" fn ochre_sound_open(rate: c_int, channels: c_int) -> c_int {
    sysret(rt::sys::call2(rt::sys::AUDIO_OPEN, rate.max(0) as usize, channels.max(0) as usize)) as c_int
}
