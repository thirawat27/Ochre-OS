//! Images with transparency at any size, such as the mouse pointer.

use alloc::vec::Vec;

use crate::color;
use crate::{Canvas, Px, Rect, blend_px};

/// A decoded image (straight alpha).
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub px: Vec<Px>,
}

/// Blit a bitmap into a `size` square: a straight copy at its native size,
/// otherwise bilinear resampling.
pub fn blit(c: &mut Canvas, b: &Bitmap, x: i32, y: i32, size: i32) {
    let dst = Rect::new(x, y, size, size);
    let vis = dst.intersect(&c.clip());
    if vis.is_empty() || b.w <= 0 || b.h <= 0 {
        return;
    }
    let stride = c.stride;
    if b.w == size && b.h == size {
        for yy in vis.y..vis.bottom() {
            let so = ((yy - y) * b.w) as usize;
            let row = (yy * stride) as usize;
            for xx in vis.x..vis.right() {
                let p = b.px[so + (xx - x) as usize];
                if color::a(p) == 0 {
                    continue;
                }
                let d = &mut c.buf[row + xx as usize];
                *d = blend_px(*d, p);
            }
        }
        return;
    }
    // Bilinear sampling with premultiplied accumulation (no dark fringes).
    let (sw, sh) = (b.w, b.h);
    for yy in vis.y..vis.bottom() {
        let fy = (((yy - y) as i64 * 2 + 1) * sh as i64 * 128 / size as i64 - 128).clamp(0, (sh as i64 - 1) * 256);
        let y0 = (fy >> 8) as i32;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = (fy & 0xff) as u64;
        let row = (yy * stride) as usize;
        for xx in vis.x..vis.right() {
            let fx = (((xx - x) as i64 * 2 + 1) * sw as i64 * 128 / size as i64 - 128).clamp(0, (sw as i64 - 1) * 256);
            let x0 = (fx >> 8) as i32;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = (fx & 0xff) as u64;
            let taps = [
                (b.px[(y0 * sw + x0) as usize], (256 - tx) * (256 - ty)),
                (b.px[(y0 * sw + x1) as usize], tx * (256 - ty)),
                (b.px[(y1 * sw + x0) as usize], (256 - tx) * ty),
                (b.px[(y1 * sw + x1) as usize], tx * ty),
            ];
            let (mut a, mut r, mut g, mut bl) = (0u64, 0u64, 0u64, 0u64);
            for (p, wgt) in taps {
                let pa = color::a(p) as u64 * wgt;
                a += pa;
                r += (color::r(p) as u64 * pa) >> 16;
                g += (color::g(p) as u64 * pa) >> 16;
                bl += (color::b(p) as u64 * pa) >> 16;
            }
            if a == 0 {
                continue;
            }
            let a16 = (a >> 16) as u16;
            let p = if a16 == 0 {
                continue;
            } else {
                let k = |v: u64| ((v << 16) / a).min(65535);
                color::rgba16(k(r) as u16, k(g) as u16, k(bl) as u16, a16)
            };
            let d = &mut c.buf[row + xx as usize];
            *d = blend_px(*d, p);
        }
    }
}

/// Convert decoded 8-bit ARGB pixels into a Bitmap.
pub fn bitmap_from_argb8(w: u32, h: u32, argb: &[u32]) -> Bitmap {
    Bitmap { w: w as i32, h: h as i32, px: argb.iter().map(|&p| color::argb8(p)).collect() }
}
