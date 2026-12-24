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

/// The wallpaper with a large blur, for what is seen through glass. It has no fine detail, so a
/// quarter of the width and the height is kept, and what is between is worked out when it is drawn.
#[derive(Default)]
pub struct Backdrop {
    small: Vec<Px>,
    width: usize,
    height: usize,
    /// Size of the screen.
    screen: (usize, usize),
    /// For each column of the screen, the one left of it here and how far it is on the way to the
    /// next, in parts of 256.
    columns: Vec<(u32, u32)>,
}

/// Where the middle of pixel `i` of `n` lies among `s` pixels.
fn place(i: usize, n: usize, s: usize) -> (usize, u64) {
    let f = ((i as i64 * 2 + 1) * s as i64 * 128 / n as i64 - 128).clamp(0, (s as i64 - 1) * 256);
    ((f >> 8) as usize, (f & 0xff) as u64)
}

impl Backdrop {
    pub fn new(src: &[Px], w: i32, h: i32) -> Self {
        let (width, height) = ((w / 4).max(1) as usize, (h / 4).max(1) as usize);
        let mut small = vec![0u64; width * height];
        for y in 0..height {
            for x in 0..width {
                let mut acc = [0u64; 4];
                for dy in 0..4 {
                    for dx in 0..4 {
                        let p = src[(y * 4 + dy) * w as usize + x * 4 + dx];
                        for (k, a) in acc.iter_mut().enumerate() {
                            *a += (p >> (k * 16)) & 0xffff;
                        }
                    }
                }
                small[y * width + x] = acc.iter().enumerate().fold(0u64, |v, (k, a)| v | ((a / 16) << (k * 16)));
            }
        }
        let mut tmp = vec![0u64; width * height];
        crate::blur(&mut small, &mut tmp, width, height, 5);
        let columns = (0..w as usize).map(|x| place(x, w as usize, width)).map(|(c, t)| (c as u32, t as u32)).collect();
        Self { small, width, height, screen: (w as usize, h as usize), columns }
    }

    /// The pixels of the screen from (`x`, `y`) on to the right. What is outside of it stays.
    pub fn row(&self, x: usize, y: usize, to: &mut [Px]) {
        if y >= self.screen.1 || x >= self.screen.0 {
            return;
        }
        let (above, t) = place(y, self.screen.1, self.height);
        let below = (above + 1).min(self.height - 1);
        // The row of that height, a few columns at a time.
        const AT_ONCE: usize = 64;
        let mut part = [0u64; AT_ONCE + 2];
        for (to, columns) in to.chunks_mut(AT_ONCE).zip(self.columns[x..].chunks(AT_ONCE)) {
            let first = columns[0].0 as usize;
            let last = (columns[columns.len() - 1].0 as usize + 1).min(self.width - 1);
            for (p, c) in part.iter_mut().zip(first..=last) {
                *p = crate::lerp8(self.small[above * self.width + c], self.small[below * self.width + c], t);
            }
            for (d, &(c, t)) in to.iter_mut().zip(columns) {
                let c = c as usize;
                *d = crate::lerp8(part[c - first], part[(c + 1).min(last) - first], t as u64) | color::OPAQUE;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_is_the_small_picture_scaled_up() {
        for (w, h) in [(160, 90), (163, 91), (4, 4), (5, 7)] {
            let picture: Vec<Px> = (0..w * h).map(|i| color::hex((i as u32).wrapping_mul(0x9e_3779) & 0xff_ffff) | color::OPAQUE).collect();
            let b = Backdrop::new(&picture, w, h);
            let mut whole = vec![0; (w * h) as usize];
            crate::Canvas::new(&mut whole, w, h, w).blit_scaled(&b.small, b.width as i32, b.height as i32, crate::Rect::new(0, 0, w, h), false);
            for (x, y) in [(0, 0), (1, 2), (3, h as usize - 1)] {
                let mut row = vec![0; w as usize - x];
                b.row(x, y, &mut row);
                for (a, b) in row.iter().zip(&whole[y * w as usize + x..]) {
                    // The two ways round differently, by less than a color of the screen has steps.
                    let apart = |k: u32| (a >> k & 0xffff).abs_diff(b >> k & 0xffff);
                    assert!([0, 16, 32, 48].into_iter().all(|k| apart(k) <= 2), "{w}x{h}, {x} {y}: {a:x} {b:x}");
                }
            }
            let mut out = [7; 4];
            b.row(0, h as usize, &mut out);
            b.row(w as usize, 0, &mut out);
            assert_eq!(out, [7; 4]);
        }
        Backdrop::default().row(0, 0, &mut [0; 4]);
    }
}
