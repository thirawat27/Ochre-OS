//! How much of each pixel a shape covers.
//!
//! A corner follows `(x / r.x)^n + (y / r.y)^n = 1`, see `Corners::curve` of `alovira-core`. Most
//! shapes of a window have the same few corners, so each kind is worked out once.

use std::collections::HashMap;
use std::rc::Rc;

use alovira_core::paint::{Mask, Outline};

use crate::area::Area;

/// How much of a pixel is inside, by the distance of its middle to the edge.
#[inline]
pub fn coverage(distance: f32) -> u8 {
    ((0.5 - distance).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// The curve of a corner, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Curve {
    r: [f32; 2],
    n: f32,
}

impl Curve {
    /// Distance to the curve and the way out, from where its middle is. Only for the quarter in
    /// which both numbers are positive.
    fn edge(&self, q: [f32; 2]) -> (f32, [f32; 2]) {
        let [rx, ry] = self.r;
        if self.n == 2.0 && rx == ry {
            let l = q[0].hypot(q[1]);
            let out = if l > 1e-4 { [q[0] / l, q[1] / l] } else { [0.707, 0.707] };
            return (l - rx, out);
        }
        let (u, v) = (q[0] / rx.max(1e-3), q[1] / ry.max(1e-3));
        let (pu, pv) = (u.powf(self.n - 1.0), v.powf(self.n - 1.0));
        let sum = pu * u + pv * v;
        if sum < 1e-6 {
            return (-rx.min(ry), [0.707, 0.707]);
        }
        // How far it is, to first order: the value over the length of its slope.
        let level = sum.powf(1.0 / self.n);
        let steep = level / sum;
        let slope = [pu * steep / rx.max(1e-3), pv * steep / ry.max(1e-3)];
        let l = slope[0].hypot(slope[1]).max(1e-6);
        ((level - 1.0) / l, [slope[0] / l, slope[1] / l])
    }
}

/// The upper left corner of a shape as pixels. Mirrored, it is every other corner.
pub struct Corner {
    /// For each row: the first pixel that is covered at all, and where its values are.
    rows: Vec<(u16, u32, u16)>,
    values: Vec<u8>,
}

impl Corner {
    /// `off` is how far the shape begins behind the edge of the first pixel.
    fn new(c: Curve, off: [f32; 2]) -> Self {
        let size = [0, 1].map(|i| (c.r[i] + off[i]).ceil().max(1.0) as i32);
        let at = |i: i32, j: i32| {
            let p = [i as f32 + 0.5 - off[0], j as f32 + 0.5 - off[1]];
            let q = [c.r[0] - p[0], c.r[1] - p[1]];
            if c.r[0] > 0.0 && c.r[1] > 0.0 && q[0] > 0.0 && q[1] > 0.0 {
                return coverage(c.edge(q).0);
            }
            let side = |p: f32| (p + 0.5).clamp(0.0, 1.0);
            (side(p[0]) * side(p[1]) * 255.0 + 0.5) as u8
        };
        let (mut rows, mut values) = (Vec::new(), Vec::new());
        // Further down the edge lies further left.
        let mut end = size[0];
        // The last one is for all rows below the corner.
        for j in 0..=size[1] {
            let most = ((j as f32 + 1.0 - off[1]).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            // A row that the shape does not reach says nothing about the next one.
            while end > 0 && most > 0 && at(end - 1, j) >= most {
                end -= 1;
            }
            let mut row: Vec<u8> = Vec::new();
            let mut start = end;
            while start > 0 {
                let v = at(start - 1, j);
                if v == 0 {
                    break;
                }
                row.push(v);
                start -= 1;
            }
            rows.push((start as u16, values.len() as u32, row.len() as u16));
            values.extend(row.iter().rev());
        }
        Self { rows, values }
    }

    /// First pixel and values of a row. After those everything is covered.
    fn row(&self, j: i32) -> (i32, &[u8]) {
        let (start, from, len) = self.rows[(j.max(0) as usize).min(self.rows.len() - 1)];
        (start.into(), &self.values[from as usize..][..len.into()])
    }
}

/// Corners by their radii, exponent and place between the pixels.
#[derive(Default)]
pub struct Corners(HashMap<[u32; 5], Rc<Corner>>);

impl Corners {
    const MOST: usize = 512;

    fn get(&mut self, c: Curve, off: [f32; 2]) -> Rc<Corner> {
        if self.0.len() >= Self::MOST {
            self.0.clear();
        }
        // An exact place between pixels cannot be seen, but would need a corner for each.
        let off = off.map(|v| (v * 16.0).round() / 16.0);
        let key = [c.r[0], c.r[1], c.n, off[0], off[1]].map(|v| (v * 64.0).round() as i32 as u32);
        self.0.entry(key).or_insert_with(|| Rc::new(Corner::new(c, off))).clone()
    }
}

/// How much of the pixels of a row is covered: `left`, then `level`, then `right`, which counts
/// from the end.
pub struct Row<'a> {
    pub x0: i32,
    pub x1: i32,
    left: &'a [u8],
    right: &'a [u8],
    pub level: u8,
}

impl Row<'_> {
    const NONE: Self = Self { x0: 0, x1: 0, left: &[], right: &[], level: 0 };

    /// The part in which every pixel is covered the same.
    pub fn even(&self) -> (i32, i32) {
        let a = self.x0 + self.left.len() as i32;
        (a, (self.x1 - self.right.len() as i32).max(a))
    }

    pub fn at(&self, x: i32) -> u8 {
        if x < self.x0 || x >= self.x1 {
            return 0;
        }
        let side = |s: &[u8], i: i32| s.get(i as usize).copied().unwrap_or(self.level);
        // Narrow shapes have both sides in the same pixels.
        side(self.left, x - self.x0).min(side(self.right, self.x1 - 1 - x))
    }
}

/// An outline in pixels.
#[derive(Clone)]
pub struct Shape {
    center: [f32; 2],
    half: [f32; 2],
    curve: Curve,
    /// Cosine and sine of its angle.
    turn: Option<[f32; 2]>,
    /// Upper left, upper right, lower left and lower right.
    corners: Option<[Rc<Corner>; 4]>,
}

impl Shape {
    pub fn new(o: &Outline, scale: f32) -> Self {
        let (r, n) = o.curve();
        let c = o.rect.center();
        let half = [o.rect.width(), o.rect.height()].map(|v| (v * scale * 0.5).max(0.0));
        let r = [(r.x * scale).clamp(0.0, half[0]), (r.y * scale).clamp(0.0, half[1])];
        let turn = (o.angle.abs() > 1e-4).then(|| [o.angle.cos(), o.angle.sin()]);
        Self { center: [c.x * scale, c.y * scale], half, curve: Curve { r, n }, turn, corners: None }
    }

    /// The same shape, smaller by some pixels on each side.
    pub fn inset(&self, by: f32) -> Self {
        let half = self.half.map(|h| (h - by).max(0.0));
        let r = [0, 1].map(|i| (self.curve.r[i] - by).clamp(0.0, half[i]));
        Self { half, curve: Curve { r, n: self.curve.n }, corners: None, ..self.clone() }
    }

    pub fn moved_down(&self, by: f32) -> Self {
        Self { center: [self.center[0], self.center[1] + by], corners: None, ..self.clone() }
    }

    pub fn is_upright(&self) -> bool {
        self.turn.is_none()
    }

    pub fn is_empty(&self) -> bool {
        !(self.half[0] > 0.0 && self.half[1] > 0.0 && self.center[0].is_finite() && self.center[1].is_finite())
    }

    pub fn radius(&self) -> f32 {
        self.curve.r[0].max(self.curve.r[1])
    }

    /// Left, top, right and bottom without its angle.
    pub fn sides(&self) -> [f32; 4] {
        let ([x, y], [w, h]) = (self.center, self.half);
        [x - w, y - h, x + w, y + h]
    }

    /// Looks up the corners, which [`Shape::row`] needs.
    pub fn prepare(&mut self, all: &mut Corners) {
        if self.turn.is_some() || self.is_empty() {
            return;
        }
        let [l, t, r, b] = self.sides();
        let (l, t, r, b) = (l - l.floor(), t - t.floor(), r.ceil() - r, b.ceil() - b);
        self.corners = Some([[l, t], [r, t], [l, b], [r, b]].map(|off| all.get(self.curve, off)));
    }

    /// Whether every pixel of an area is covered completely.
    pub fn covers(&self, a: &Area) -> bool {
        let [l, t, r, b] = self.sides();
        let [rx, ry] = self.curve.r;
        let inside = |dx: f32, dy: f32| a.x0 as f32 >= l + dx && a.x1 as f32 <= r - dx && a.y0 as f32 >= t + dy && a.y1 as f32 <= b - dy;
        self.turn.is_none() && (inside(rx, 0.0) || inside(0.0, ry))
    }

    /// One row of an upright shape that was prepared.
    pub fn row(&self, y: i32) -> Row<'_> {
        let Some(corners) = &self.corners else { return Row::NONE };
        let [l, t, r, b] = self.sides();
        let (top, bottom) = (y as f32, y as f32 + 1.0);
        let height = bottom.min(b) - top.max(t);
        if height <= 0.0 {
            return Row::NONE;
        }
        let level = (height.min(1.0) * 255.0 + 0.5) as u8;
        let (x0, x1) = (l.floor() as i32, r.ceil() as i32);
        let upper = y as f32 + 0.5 < self.center[1];
        let j = if upper { y - t.floor() as i32 } else { b.ceil() as i32 - 1 - y };
        let (a, c) = if upper { (&corners[0], &corners[1]) } else { (&corners[2], &corners[3]) };
        let ((a, left), (c, right)) = (a.row(j), c.row(j));
        let mid = (x0 + x1) / 2;
        // Each side ends in the middle at the latest.
        let (x0, x1) = ((x0 + a).min(mid), (x1 - c).max(mid));
        let left = &left[..left.len().min((mid - x0) as usize)];
        let right = &right[..right.len().min((x1 - mid) as usize)];
        Row { x0, x1, left, right, level }
    }

    /// Distance to the edge, negative inside, and the way out.
    pub fn edge(&self, p: [f32; 2]) -> (f32, [f32; 2]) {
        let mut v = [p[0] - self.center[0], p[1] - self.center[1]];
        if let Some([c, s]) = self.turn {
            v = [v[0] * c + v[1] * s, v[1] * c - v[0] * s];
        }
        let sign = v.map(|v| if v < 0.0 { -1.0 } else { 1.0 });
        let r = self.curve.r;
        let q = [0, 1].map(|i| v[i].abs() - self.half[i] + r[i]);
        let (d, out) = if q[0] > 0.0 && q[1] > 0.0 {
            if r[0] > 0.0 && r[1] > 0.0 {
                self.curve.edge(q)
            } else {
                let l = q[0].hypot(q[1]).max(1e-6);
                (l, [q[0] / l, q[1] / l])
            }
        } else if q[0] - r[0] > q[1] - r[1] {
            (q[0] - r[0], [1.0, 0.0])
        } else {
            (q[1] - r[1], [0.0, 1.0])
        };
        let out = [out[0] * sign[0], out[1] * sign[1]];
        match self.turn {
            Some([c, s]) => (d, [out[0] * c - out[1] * s, out[1] * c + out[0] * s]),
            None => (d, out),
        }
    }
}

/// A mask in pixels.
#[derive(Clone)]
pub struct Cut {
    shape: Shape,
    /// Left, top, right and bottom.
    feather: [f32; 4],
    outside: bool,
}

impl Cut {
    pub fn new(m: &Mask, scale: f32, corners: &mut Corners) -> Self {
        let mut shape = Shape::new(&m.outline, scale);
        shape.prepare(corners);
        let f = m.feather;
        Self { shape, feather: [f.left, f.top, f.right, f.bottom].map(|v| (v * scale).max(0.0)), outside: m.outside }
    }

    /// The part of a row in which this mask lets everything through or nothing.
    fn even(&self, y: i32) -> Option<(i32, i32, bool)> {
        if !self.shape.is_upright() {
            return None;
        }
        let row = self.shape.row(y);
        if row.x0 >= row.x1 {
            return Some((i32::MIN, i32::MAX, self.outside));
        }
        let [l, t, r, b] = self.shape.sides();
        let p = y as f32 + 0.5;
        if row.level < 255 || p - t < self.feather[1] || b - p < self.feather[3] {
            return None;
        }
        let (a, z) = row.even();
        let a = a.max((l + self.feather[0]).ceil() as i32);
        let z = z.min((r - self.feather[2]).floor() as i32);
        (a < z).then_some((a, z, !self.outside))
    }

    fn at(&self, x: i32, y: i32) -> u32 {
        let p = [x as f32 + 0.5, y as f32 + 0.5];
        let inside = if self.shape.is_upright() { self.shape.row(y).at(x) } else { coverage(self.shape.edge(p).0) };
        let mut v = f32::from(inside);
        if self.feather != [0.0; 4] {
            let [l, t, r, b] = self.shape.sides();
            for (d, f) in [p[0] - l, p[1] - t, r - p[0], b - p[1]].into_iter().zip(self.feather) {
                if f > 0.0 {
                    let t = (d / f).clamp(0.0, 1.0);
                    v *= t * t * (3.0 - 2.0 * t);
                }
            }
        }
        let v = (v + 0.5) as u32;
        if self.outside { 255 - v } else { v }
    }

    /// Multiplies the values of a row with the mask.
    pub fn apply(&self, x: i32, y: i32, values: &mut [u8]) {
        let even = self.even(y);
        let mut i = 0;
        while i < values.len() {
            let at = x + i as i32;
            if let Some((a, z, open)) = even.filter(|(a, z, _)| (*a..*z).contains(&at)) {
                let _ = a;
                let end = values.len().min((z - x) as usize);
                if !open {
                    values[i..end].fill(0);
                }
                i = end;
                continue;
            }
            if values[i] > 0 {
                values[i] = crate::pixel::times(values[i].into(), self.at(at, y)) as u8;
            }
            i += 1;
        }
    }

    /// Whether it changes nothing in an area.
    pub fn is_idle(&self, a: &Area) -> bool {
        if self.outside {
            let [l, t, r, b] = self.shape.sides();
            let beyond = a.x1 as f32 <= l || a.x0 as f32 >= r || a.y1 as f32 <= t || a.y0 as f32 >= b;
            return self.shape.is_empty() || (self.shape.is_upright() && beyond);
        }
        self.feather == [0.0; 4] && self.shape.covers(a)
    }
}

#[cfg(test)]
mod tests {
    use alovira_core::{Corners as Kind, rect, vec2};

    use super::*;

    fn shapes() -> Vec<Outline> {
        let kinds = [Kind::Sharp, Kind::Round(7.0), Kind::Smooth(9.0), Kind::Capsule];
        let places = [
            rect(3.0, 4.0, 60.0, 24.0),
            rect(2.5, 3.25, 21.5, 40.0),
            rect(5.0, 5.0, 9.0, 9.0),
            rect(4.2, 6.0, 30.0, 1.0),
            rect(3.0, 3.98, 60.0, 24.0),
            rect(3.0, 4.0, 60.0, 24.02),
        ];
        let mut all: Vec<_> = kinds.iter().flat_map(|k| places.map(|p| Outline::new(p, *k))).collect();
        all.push(Outline::stretched_capsule(rect(4.0, 4.0, 50.0, 18.0), vec2(40.0, 24.0), 2.2));
        all
    }

    #[test]
    fn rows_agree_with_distances() {
        for o in shapes() {
            let mut s = Shape::new(&o, 1.0);
            s.prepare(&mut Corners::default());
            for y in 0..60 {
                for x in 0..80 {
                    let (row, far) = (s.row(y).at(x), s.edge([x as f32 + 0.5, y as f32 + 0.5]).0);
                    let near = coverage(far);
                    assert!(row.abs_diff(near) <= 70 || o.rect.height() < 2.0, "{o:?} at {x} {y}: {row} and {near}");
                    if far < -1.0 {
                        assert_eq!(row, 255, "{o:?} at {x} {y}");
                    } else if far > 1.0 {
                        assert_eq!(row, 0, "{o:?} at {x} {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_shape_covers_as_many_pixels_as_it_is_large() {
        for o in shapes().into_iter().filter(|o| o.corners == Kind::Sharp) {
            let mut s = Shape::new(&o, 1.0);
            s.prepare(&mut Corners::default());
            let sum: f32 = (0..60).flat_map(|y| (0..80).map(move |x| (x, y))).map(|(x, y)| f32::from(s.row(y).at(x)) / 255.0).sum();
            assert!((sum - o.rect.area()).abs() < 1.5, "{o:?}: {sum}");
        }
    }

    #[test]
    fn shapes_without_a_size_cover_nothing() {
        for r in [rect(5.0, 5.0, 0.0, 9.0), rect(f32::NAN, 0.0, 4.0, 4.0), rect(9.0, 9.0, -4.0, 5.0)] {
            let mut s = Shape::new(&Outline::new(r, Kind::Capsule), 1.0);
            s.prepare(&mut Corners::default());
            assert!((0..20).all(|y| (0..20).all(|x| s.row(y).at(x) == 0)), "{r:?}");
        }
    }

    #[test]
    fn masks_cut_and_dissolve() {
        let mut c = Corners::default();
        let mut m = Mask { outline: Outline::new(rect(10.0, 0.0, 20.0, 10.0), Kind::Sharp), feather: Default::default(), outside: false };
        let row = |m: &Mask, c: &mut Corners| {
            let mut v = [255u8; 40];
            Cut::new(m, 1.0, c).apply(0, 5, &mut v);
            v
        };
        let v = row(&m, &mut c);
        assert!(v[..10].iter().chain(&v[30..]).all(|v| *v == 0) && v[10..30].iter().all(|v| *v == 255));
        m.outside = true;
        assert!(row(&m, &mut c).iter().zip(v).all(|(a, b)| a + b == 255));
        m.outside = false;
        m.feather.left = 8.0;
        let v = row(&m, &mut c);
        assert!(v[10..18].is_sorted() && v[10] < 20 && v[20] == 255);
    }
}
