//! Softened copies of what was painted, at a fraction of its size.

use crate::area::Area;
use crate::canvas::Canvas;
use crate::pixel::mix;

/// Gives each part 16 bits, so that sums have room.
fn spread(p: u32) -> u64 {
    let p = u64::from(p);
    let p = (p | p << 16) & 0x0000_ffff_0000_ffff;
    (p | p << 8) & 0x00ff_00ff_00ff_00ff
}

/// How a blur is worked out: size of a cell as a power of two, and how far each of three passes
/// reaches.
#[derive(Clone, Copy)]
struct Plan {
    shift: u32,
    radius: usize,
}

impl Plan {
    const PASSES: usize = 3;

    fn new(sigma: f32) -> Self {
        let sigma = if sigma.is_finite() { sigma.clamp(0.0, 80.0) } else { 0.0 };
        let shift = match sigma {
            ..2.0 => 0,
            ..5.0 => 1,
            ..12.0 => 2,
            _ => 3,
        };
        let s = sigma / (1 << shift) as f32;
        // Three boxes of this width spread as far as the wanted bell.
        let radius = (((4.0 * s * s + 1.0).sqrt() - 1.0) * 0.5).round() as usize;
        Self { shift, radius: radius.min(100) }
    }

    fn sight(self) -> i32 {
        ((Self::PASSES * self.radius + 2) as i32) << self.shift
    }
}

/// How far around a pixel its softened color depends on others.
pub fn sight(sigma: f32) -> i32 {
    Plan::new(sigma).sight()
}

pub struct Soft {
    shift: u32,
    /// First cell.
    x: i32,
    y: i32,
    width: usize,
    height: usize,
    cells: Vec<u32>,
}

impl Soft {
    /// Softens what is needed for the pixels of `a`.
    pub fn new(c: &Canvas, a: &Area, sigma: f32) -> Self {
        let plan = Plan::new(sigma);
        let from = a.grow(plan.sight()).intersect(&c.area);
        let s = plan.shift;
        let (x, y) = (from.x0 >> s, from.y0 >> s);
        let last = |v: i32| (v + (1 << s) - 1) >> s;
        let (width, height) = ((last(from.x1) - x).max(1) as usize, (last(from.y1) - y).max(1) as usize);
        let mut cells = vec![0; width * height];
        if !from.is_empty() {
            let mut sums = vec![0u64; width];
            for (j, row) in cells.chunks_exact_mut(width).enumerate() {
                let top = (y + j as i32) << s;
                let (y0, y1) = (top.max(from.y0), (top + (1 << s)).min(from.y1));
                sums.fill(0);
                for py in y0..y1 {
                    for px in from.x0..from.x1 {
                        sums[((px >> s) - x) as usize] += spread(c.pixel(px, py));
                    }
                }
                for (i, (to, sum)) in row.iter_mut().zip(&sums).enumerate() {
                    let left = (x + i as i32) << s;
                    let across = (left + (1 << s)).min(from.x1) - left.max(from.x0);
                    *to = share(*sum, reciprocal((across * (y1 - y0)) as usize));
                }
            }
        }
        let mut soft = Self { shift: s, x, y, width, height, cells };
        if plan.radius > 0 {
            let mut other = vec![0; soft.cells.len()];
            for _ in 0..Plan::PASSES {
                soft.across(&mut other, plan.radius);
                soft.down(&other, plan.radius);
            }
        }
        soft
    }

    fn across(&self, to: &mut [u32], r: usize) {
        let k = reciprocal(2 * r + 1);
        let last = self.width - 1;
        for (row, to) in self.cells.chunks_exact(self.width).zip(to.chunks_exact_mut(self.width)) {
            let mut sum = spread(row[0]) * r as u64 + (0..=r).map(|i| spread(row[i.min(last)])).sum::<u64>();
            for (i, to) in to.iter_mut().enumerate() {
                *to = share(sum, k);
                sum = sum + spread(row[(i + r + 1).min(last)]) - spread(row[i.saturating_sub(r)]);
            }
        }
    }

    fn down(&mut self, from: &[u32], r: usize) {
        let k = reciprocal(2 * r + 1);
        let (w, last) = (self.width, self.height - 1);
        let row = |j: usize| &from[j * w..(j + 1) * w];
        let mut sums: Vec<u64> = row(0).iter().map(|p| spread(*p) * r as u64).collect();
        for j in 0..=r {
            sums.iter_mut().zip(row(j.min(last))).for_each(|(s, p)| *s += spread(*p));
        }
        for (j, to) in self.cells.chunks_exact_mut(w).enumerate() {
            let (next, gone) = (row((j + r + 1).min(last)), row(j.saturating_sub(r)));
            for (((to, sum), next), gone) in to.iter_mut().zip(&mut sums).zip(next).zip(gone) {
                *to = share(*sum, k);
                *sum = *sum + spread(*next) - spread(*gone);
            }
        }
    }

    /// Color at a place between pixels.
    pub fn at(&self, p: [f32; 2]) -> u32 {
        let k = 256.0 / (1 << self.shift) as f32;
        self.cell((p[0] * k) as i32 - 128, (p[1] * k) as i32 - 128)
    }

    /// Color at a place in parts of 256 of a cell.
    fn cell(&self, u: i32, v: i32) -> u32 {
        let (u, v) = (u - (self.x << 8), v - (self.y << 8));
        let (i, j) = (u >> 8, v >> 8);
        let (fu, fv) = ((u & 255) as u32, (v & 255) as u32);
        let near = |i: i32, most: usize| i.clamp(0, most as i32 - 1) as usize;
        let (i0, i1) = (near(i, self.width), near(i + 1, self.width));
        let (j0, j1) = (near(j, self.height) * self.width, near(j + 1, self.height) * self.width);
        let upper = mix(self.cells[j0 + i0], self.cells[j0 + i1], fu);
        let lower = mix(self.cells[j1 + i0], self.cells[j1 + i1], fu);
        mix(upper, lower, fv)
    }

    /// Colors of the pixels of a row, from `x` on.
    pub fn row(&self, x: i32, y: i32, to: &mut [u32]) {
        let place = |v: i32| ((v * 512 + 256) >> (self.shift + 1)) - 128;
        let v = place(y);
        to.iter_mut().zip(x..).for_each(|(to, x)| *to = self.cell(place(x), v));
    }
}

fn reciprocal(n: usize) -> u64 {
    (65536 / n.max(1)) as u64 + u64::from(!65536usize.is_multiple_of(n.max(1)))
}

/// A sum of pixels divided by their number.
fn share(sum: u64, k: u64) -> u32 {
    let wide = 0x0000_ffff_0000_ffff;
    let low = (((sum & wide) * k) >> 16) & wide;
    let high = ((((sum >> 16) & wide) * k) >> 16) & wide;
    let part = |v: u64| v.min(255) as u32;
    part(high >> 32) << 24 | part(low >> 32) << 16 | part(high & 0xffff) << 8 | part(low & 0xffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(data: &mut [u32], w: i32, h: i32) -> Canvas<'_> {
        Canvas { data, stride: w as usize, area: Area::new(0, 0, w, h), covers: Vec::new() }
    }

    #[test]
    fn one_color_stays_what_it_is() {
        for sigma in [0.0, 0.7, 3.0, 9.0, 30.0] {
            let mut data = vec![0xffff_8001; 50 * 40];
            let c = canvas(&mut data, 50, 40);
            let s = Soft::new(&c, &c.area, sigma);
            for (x, y) in [(0, 0), (49, 39), (25, 20)] {
                let mut row = [0];
                s.row(x, y, &mut row);
                assert_eq!(row[0], 0xffff_8001, "{sigma}");
            }
        }
    }

    #[test]
    fn no_blur_changes_nothing() {
        let mut data: Vec<u32> = (0..400).map(|i| 0xff00_0000 | (i * 7919)).collect();
        let copy = data.clone();
        let c = canvas(&mut data, 20, 20);
        let s = Soft::new(&c, &Area::new(3, 3, 9, 9), 0.0);
        let mut row = [0; 6];
        s.row(3, 5, &mut row);
        assert_eq!(row, copy[103..109]);
    }

    #[test]
    fn a_part_looks_like_the_whole() {
        let mut data: Vec<u32> = (0u32..200 * 160).map(|i| 0xff00_0000 | i.wrapping_mul(2_654_435_761) >> 8).collect();
        for sigma in [1.0, 4.0, 8.0, 14.0] {
            let c = canvas(&mut data, 200, 160);
            let (all, some) = (Soft::new(&c, &c.area, sigma), Soft::new(&c, &Area::new(90, 80, 110, 90), sigma));
            let (mut a, mut b) = ([0; 20], [0; 20]);
            for y in 80..90 {
                all.row(90, y, &mut a);
                some.row(90, y, &mut b);
                assert_eq!(a, b, "{sigma}");
            }
        }
    }
}
