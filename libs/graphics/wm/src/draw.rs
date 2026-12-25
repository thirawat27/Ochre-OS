//! Where the buttons of a title bar are, and drawing of the cursor.

use abi::config;
use gfx::{Canvas, icons};

use super::*;

/// Hot spot of the arrow image `/sys/icons/cursor-32.png` (its tip).
const CURSOR_HOT: (i32, i32) = (5, 3);

impl<H: Host> Wm<H> {
    /// Caption buttons: [close, maximize, minimize] (None when not shown). They
    /// are where `libs/graphics/alovira-ochre/src/frame.rs` draws them.
    pub(crate) fn caption_buttons(&self, r: Rect, flags: u32) -> [Option<Rect>; 3] {
        const APART: i32 = 32;
        let left = self.host.setting(config::BUTTONS_LEFT) == 1;
        let at = |i: i32| {
            let middle = TITLE_H / 2 + i * APART;
            Rect::new(if left { r.x + middle } else { r.right() - middle } - APART / 2, r.y, APART, TITLE_H)
        };
        if flags & win::RESIZABLE != 0 { [Some(at(0)), Some(at(1)), Some(at(2))] } else { [Some(at(0)), None, Some(at(1))] }
    }

    /// How many times as large as usual the pointer is.
    pub(crate) fn pointer_scale(&self) -> i32 {
        1 + self.host.setting(config::CURSOR_SIZE) as i32
    }
}

/// The pictures of the pointer.
#[derive(Default)]
pub struct Pointers {
    /// The arrow, stored as an icon: /sys/icons/cursor-32.png, and twice as large. The outer
    /// `Option` tells whether the file was looked for.
    arrow: Option<Option<icons::Bitmap>>,
    large_arrow: Option<Option<icons::Bitmap>>,
}

impl Pointers {
    /// Reads the arrow, and the large one if that is shown.
    pub fn load<H: Host>(&mut self, host: &H, large: bool) {
        let read = |path| host.read_file(path).and_then(|d| image::decode(&d).ok()).map(|im| icons::bitmap_from_argb8(im.width, im.height, &im.pixels));
        self.arrow.get_or_insert_with(|| read("/sys/icons/cursor-32.png"));
        if large {
            self.large_arrow.get_or_insert_with(|| read("/sys/icons/cursor-64.png"));
        }
    }

    fn arrow(&self, large: bool) -> Option<&icons::Bitmap> {
        if large { self.large_arrow.as_ref() } else { self.arrow.as_ref() }?.as_ref()
    }

    /// Hot spot of a pointer shape as drawn by [`Pointers::draw`].
    pub fn hot(&self, shape: u32) -> (i32, i32) {
        if shape == abi::cursor::ARROW && self.arrow(false).is_some() { CURSOR_HOT } else { gfx::pointer::shape_art(shape).1 }
    }

    /// Draw the pointer `shape`, `times` as large as usual, with its hot spot at (x, y).
    pub fn draw(&self, c: &mut Canvas, x: i32, y: i32, shape: u32, times: i32) {
        if shape == abi::cursor::ARROW
            && let Some(b) = self.arrow(times > 1)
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
    /// at [`Pointers::hot`].
    pub fn image(&self, shape: u32) -> Vec<u32> {
        if shape == abi::cursor::ARROW
            && let Some(b) = self.arrow(false)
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
}
