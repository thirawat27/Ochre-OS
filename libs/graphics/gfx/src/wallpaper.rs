//! The names of the wallpapers, what shows where their files are missing, and the blurred "glass"
//! backdrop. The pictures are drawn by tools/wallpapers/gen.py into /sys/wallpapers.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Px, color};

/// Names of the built-in wallpapers, by `config::WALLPAPER` value.
pub const NAMES: [&str; 6] = ["Strata", "Basalt", "Lagoon", "Chalk", "Agate", "Pigment"];

/// The colors of a wallpaper from top to bottom, for a system without the pictures.
pub fn render(kind: i64, w: i32, h: i32) -> Vec<Px> {
    const COLORS: [(u32, u32); 6] =
        [(0xe39a45, 0x8f3a26), (0x352d3b, 0x17151c), (0x39a69f, 0x08303d), (0xf6f1ea, 0xe1d6c7), (0xd4788f, 0x271a47), (0xf5ede2, 0xeadfd0)];
    let (top, bottom) = COLORS.get(kind as usize).copied().unwrap_or(COLORS[0]);
    let mut buf = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let c = color::mix(color::hex(top), color::hex(bottom), y as u32 * 65535 / (h - 1).max(1) as u32) | color::OPAQUE;
        buf.resize(buf.len() + w as usize, c);
    }
    buf
}

/// Downsample 4x, blur, and upsample: a cheap large-radius blur.
pub fn blurred(src: &[Px], w: i32, h: i32) -> Vec<Px> {
    let (sw, sh) = ((w / 4).max(1) as usize, (h / 4).max(1) as usize);
    let mut small = vec![0u64; sw * sh];
    for y in 0..sh {
        for x in 0..sw {
            let mut acc = [0u64; 4];
            for dy in 0..4 {
                for dx in 0..4 {
                    let p = src[(y * 4 + dy) * w as usize + x * 4 + dx];
                    for (k, a) in acc.iter_mut().enumerate() {
                        *a += (p >> (k * 16)) & 0xffff;
                    }
                }
            }
            small[y * sw + x] = acc.iter().enumerate().fold(0u64, |v, (k, a)| v | ((a / 16) << (k * 16)));
        }
    }
    let mut tmp = vec![0u64; sw * sh];
    crate::blur(&mut small, &mut tmp, sw, sh, 5);
    let mut out = vec![0u64; (w * h) as usize];
    let mut c = crate::Canvas::new(&mut out, w, h, w);
    c.blit_scaled(&small, sw as i32, sh as i32, crate::Rect::new(0, 0, w, h), false);
    out
}
