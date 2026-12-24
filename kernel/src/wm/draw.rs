//! Where the buttons of a title bar are, and drawing of the cursor.

use alloc::vec::Vec;

use abi::win::TITLE_H;
use abi::{Rect, config, win};
use gfx::icons;
use gfx::{Canvas, color};

/// Caption buttons: [close, maximize, minimize] (None when not shown). They
/// are where `libs/graphics/alovira-ochre/src/frame.rs` draws them.
pub fn caption_buttons(r: Rect, flags: u32) -> [Option<Rect>; 3] {
    const APART: i32 = 32;
    let left = crate::config::get(config::BUTTONS_LEFT) == 1;
    let at = |i: i32| {
        let middle = TITLE_H / 2 + i * APART;
        Rect::new(if left { r.x + middle } else { r.right() - middle } - APART / 2, r.y, APART, TITLE_H)
    };
    if flags & win::RESIZABLE != 0 { [Some(at(0)), Some(at(1)), Some(at(2))] } else { [Some(at(0)), None, Some(at(1))] }
}

// ---- cursor ------------------------------------------------------------------------------

/// Hot spot of the arrow image `/sys/icons/cursor-32.png` (its tip).
pub const CURSOR_HOT: (i32, i32) = (5, 3);

/// How many times as large as usual the pointer is.
pub fn cursor_scale() -> i32 {
    1 + crate::config::get(config::CURSOR_SIZE) as i32
}

/// The arrow, stored as an icon: /sys/icons/cursor-32.png, or twice as large.
fn cursor_bitmap(large: bool) -> Option<&'static icons::Bitmap> {
    static BOTH: [crate::sync::SpinLock<Option<usize>>; 2] = [const { crate::sync::SpinLock::new(None) }; 2];
    let cache = &BOTH[large as usize];
    let mut g = cache.lock();
    if let Some(p) = *g {
        return if p == 0 { None } else { Some(unsafe { &*(p as *const icons::Bitmap) }) };
    }
    let b = crate::fs::read_file(if large { "/sys/icons/cursor-64.png" } else { "/sys/icons/cursor-32.png" })
        .ok()
        .and_then(|d| image::decode(&d).ok())
        .map(|im| &*alloc::boxed::Box::leak(alloc::boxed::Box::new(icons::bitmap_from_argb8(im.width, im.height, &im.pixels))));
    *g = Some(b.map(|b| b as *const _ as usize).unwrap_or(0));
    b
}

/// Hot spot of a pointer shape as drawn by [`cursor`].
pub fn cursor_hot(shape: u32) -> (i32, i32) {
    if shape == abi::cursor::ARROW && cursor_bitmap(false).is_some() { CURSOR_HOT } else { gfx::pointer::shape_art(shape).1 }
}

/// Draw the pointer `shape` with its hot spot at (x, y).
pub fn cursor(c: &mut Canvas, x: i32, y: i32, shape: u32) {
    let times = cursor_scale();
    if shape == abi::cursor::ARROW
        && let Some(b) = cursor_bitmap(times > 1)
    {
        icons::blit(c, b, x - CURSOR_HOT.0 * times, y - CURSOR_HOT.1 * times, 32 * times);
        return;
    }
    let (art, hot) = gfx::pointer::shape_art(shape);
    for (dy, row) in art.iter().enumerate() {
        for (dx, ch) in row.bytes().enumerate() {
            let ink = match ch {
                b'1' => color::hex(0x1a1a1a),
                b'2' => color::WHITE,
                _ => continue,
            };
            for i in 0..times * times {
                c.set(x + (dx as i32 - hot.0) * times + i % times, y + (dy as i32 - hot.1) * times + i / times, ink);
            }
        }
    }
}

/// 32x32 ARGB8 image of the pointer `shape` for hardware cursors, hot spot
/// at [`cursor_hot`].
pub fn cursor_image(shape: u32) -> Vec<u32> {
    if shape == abi::cursor::ARROW
        && let Some(b) = cursor_bitmap(false)
    {
        return b.px.iter().map(|&p| color::to_argb8(p)).collect();
    }
    let (art, _) = gfx::pointer::shape_art(shape);
    let mut v = alloc::vec![0u32; 32 * 32];
    let at = |dx: usize, dy: usize| (dx < 32 && dy < 32).then_some(dy * 32 + dx);
    // A soft shadow one pixel right and two down, under the shape.
    for (dy, row) in art.iter().enumerate() {
        for (dx, ch) in row.bytes().enumerate() {
            if ch != b' '
                && let Some(i) = at(dx + 1, dy + 2)
                && v[i] == 0
            {
                v[i] = 0x3c000000;
            }
        }
    }
    for (dy, row) in art.iter().enumerate() {
        for (dx, ch) in row.bytes().enumerate() {
            if let Some(i) = at(dx, dy) {
                match ch {
                    b'1' => v[i] = 0xff1a1a1a,
                    b'2' => v[i] = 0xffffffff,
                    _ => {}
                }
            }
        }
    }
    v
}
