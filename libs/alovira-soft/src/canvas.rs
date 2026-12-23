//! Memory to paint into, and how rows of color get there.

use std::f32::consts::TAU;

use alovira_core::Paint;
use alovira_core::paint::Outline;

use crate::area::Area;
use crate::pixel::{color, mix, over, scale, times};
use crate::shape::{Cut, Shape, coverage};

/// Pixels of a part of the window, `stride` in each row.
pub struct Canvas<'a> {
    pub data: &'a mut [u32],
    pub stride: usize,
    pub area: Area,
    /// Values of a row while masks cut them.
    pub covers: Vec<u8>,
}

/// What limits a drawing.
pub struct Limits<'a> {
    pub clip: Area,
    pub cuts: &'a [Cut],
    /// Opacity of colors that come as rows, 0 to 255.
    pub fade: u32,
}

/// How much of each pixel of a row is painted.
#[derive(Clone, Copy)]
pub enum Cover<'a> {
    Even(u8),
    Each(&'a [u8]),
}

/// The colors of a row.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Flat(u32),
    Ramp(&'a Ramp),
    /// One for each pixel.
    Row(&'a [u32]),
}

/// A blend of two colors along a line.
pub struct Ramp {
    colors: Vec<u32>,
    /// Place on the line at the first pixel, and how it changes with x and y.
    at: [f32; 3],
}

impl Ramp {
    pub fn new(p: &Paint, o: &Outline, k: f32, opacity: f32) -> Option<Self> {
        let Paint::Linear { from, to, start, end } = p else { return None };
        let (size, c) = (o.rect.size() * k, o.rect.center() * k);
        let (cos, sin) = (o.angle.cos(), o.angle.sin());
        let place = |f: alovira_core::Vec2| {
            let v = [(f.x - 0.5) * size.x, (f.y - 0.5) * size.y];
            [c.x + v[0] * cos - v[1] * sin, c.y + v[1] * cos + v[0] * sin]
        };
        let (a, b) = (place(*start), place(*end));
        let way = [b[0] - a[0], b[1] - a[1]];
        let long = (way[0] * way[0] + way[1] * way[1]).max(1e-6);
        let step = way.map(|v| v / long);
        let colors = (0..256).map(|i| color(from.lerp(*to, i as f32 / 255.0), opacity)).collect();
        Some(Self { colors, at: [(0.5 - a[0]) * step[0] + (0.5 - a[1]) * step[1], step[0], step[1]] })
    }

    /// Place at a pixel and the step to the next, in parts of 65536 of a color.
    fn along(&self, x: i32, y: i32) -> (i64, i64) {
        let k = 255.0 * 65536.0;
        let t = self.at[0] + self.at[1] * x as f32 + self.at[2] * y as f32;
        ((t * k) as i64 + 0x8000, (self.at[1] * k) as i64)
    }

    fn color(&self, at: i64) -> u32 {
        self.colors[(at >> 16).clamp(0, 255) as usize]
    }
}

impl Canvas<'_> {
    fn row(&mut self, x0: i32, x1: i32, y: i32) -> &mut [u32] {
        let start = (y - self.area.y0) as usize * self.stride;
        &mut self.data[start + (x0 - self.area.x0) as usize..start + (x1 - self.area.x0) as usize]
    }

    pub fn pixel(&self, x: i32, y: i32) -> u32 {
        self.data[(y - self.area.y0) as usize * self.stride + (x - self.area.x0) as usize]
    }

    pub fn fill(&mut self, a: &Area, p: u32) {
        let a = a.intersect(&self.area);
        if !a.is_empty() {
            (a.y0..a.y1).for_each(|y| self.row(a.x0, a.x1, y).fill(p));
        }
    }

    /// Paints the pixels from `x0` to `x1` of a row.
    pub fn put(&mut self, l: &Limits, y: i32, (x0, x1): (i32, i32), cover: Cover, from: Source) {
        let (a, b) = (x0.max(l.clip.x0), x1.min(l.clip.x1));
        if a >= b || y < l.clip.y0 || y >= l.clip.y1 {
            return;
        }
        let skip = (a - x0) as usize;
        let n = (b - a) as usize;
        let cover = match cover {
            Cover::Even(v) => Cover::Even(v),
            Cover::Each(v) => Cover::Each(&v[skip..skip + n]),
        };
        let from = match from {
            Source::Row(c) => Source::Row(&c[skip..skip + n]),
            other => other,
        };
        let faded = l.fade < 255 && matches!(from, Source::Row(_));
        if l.cuts.is_empty() && !faded {
            return self.blend(y, a, b, cover, from);
        }
        let mut v = std::mem::take(&mut self.covers);
        v.clear();
        match cover {
            Cover::Even(c) => v.resize(n, c),
            Cover::Each(c) => v.extend_from_slice(c),
        }
        l.cuts.iter().for_each(|c| c.apply(a, y, &mut v));
        if faded {
            v.iter_mut().for_each(|c| *c = times((*c).into(), l.fade) as u8);
        }
        self.blend(y, a, b, Cover::Each(&v), from);
        self.covers = v;
    }

    fn blend(&mut self, y: i32, a: i32, b: i32, cover: Cover, from: Source) {
        let to = self.row(a, b, y);
        match (cover, from) {
            (Cover::Even(0), _) => {}
            (Cover::Even(c), Source::Flat(p)) => {
                let p = scale(p, c.into());
                match p >> 24 {
                    0 => {}
                    255 => to.fill(p),
                    _ => to.iter_mut().for_each(|t| *t = over(*t, p)),
                }
            }
            (Cover::Each(c), Source::Flat(p)) => {
                for (t, c) in to.iter_mut().zip(c).filter(|(_, c)| **c > 0) {
                    *t = over(*t, if *c == 255 { p } else { scale(p, (*c).into()) });
                }
            }
            (Cover::Even(c), Source::Ramp(r)) => {
                let (mut at, step) = r.along(a, y);
                for t in to {
                    *t = over(*t, scale(r.color(at), c.into()));
                    at += step;
                }
            }
            (Cover::Each(c), Source::Ramp(r)) => {
                let (mut at, step) = r.along(a, y);
                for (t, c) in to.iter_mut().zip(c) {
                    *t = over(*t, scale(r.color(at), (*c).into()));
                    at += step;
                }
            }
            (Cover::Even(255), Source::Row(p)) => to.iter_mut().zip(p).for_each(|(t, p)| *t = over(*t, *p)),
            (Cover::Even(c), Source::Row(p)) => to.iter_mut().zip(p).for_each(|(t, p)| *t = over(*t, scale(*p, c.into()))),
            (Cover::Each(c), Source::Row(p)) => {
                for ((t, p), c) in to.iter_mut().zip(p).zip(c).filter(|(_, c)| **c > 0) {
                    *t = over(*t, scale(*p, (*c).into()));
                }
            }
        }
    }

    /// Paints a shape. Upright ones have to be prepared. The colors of a row are asked for with
    /// its number and ends, and may come from memory of the caller.
    pub fn shape<'c>(&mut self, l: &Limits, s: &Shape, mut colors: impl FnMut(i32, i32, i32) -> Source<'c>) {
        if s.is_empty() || l.clip.is_empty() {
            return;
        }
        if !s.is_upright() {
            return self.field(l, |p| s.edge(p).0, &mut colors);
        }
        let mut side = Vec::new();
        for y in l.clip.y0..l.clip.y1 {
            let row = s.row(y);
            let (x0, x1) = (row.x0.max(l.clip.x0), row.x1.min(l.clip.x1));
            if x0 >= x1 {
                continue;
            }
            let from = colors(y, x0, x1);
            let (a, b) = row.even();
            let (a, b) = (a.clamp(x0, x1), b.clamp(x0, x1));
            for (from_x, to_x) in [(x0, a), (b.max(a), x1)] {
                if from_x < to_x {
                    side.clear();
                    side.extend((from_x..to_x).map(|x| row.at(x)));
                    self.put(l, y, (from_x, to_x), Cover::Each(&side), part(from, x0, from_x, to_x));
                }
            }
            if a < b {
                self.put(l, y, (a, b), Cover::Even(row.level), part(from, x0, a, b));
            }
        }
    }

    /// Paints everything whose distance, as `f` tells it, is negative.
    pub fn field<'c>(&mut self, l: &Limits, f: impl Fn([f32; 2]) -> f32, colors: &mut impl FnMut(i32, i32, i32) -> Source<'c>) {
        let (x0, x1) = (l.clip.x0, l.clip.x1);
        let mut v = Vec::new();
        for y in l.clip.y0..l.clip.y1 {
            v.clear();
            v.resize(l.clip.width(), 0u8);
            let mut x = x0;
            while x < x1 {
                let d = f([x as f32 + 0.5, y as f32 + 0.5]);
                // Nothing changes before the edge comes close.
                let same = ((d.abs() * 0.6) as i32).clamp(1, x1 - x);
                let i = (x - x0) as usize;
                v[i..i + same as usize].fill(coverage(d));
                x += same;
            }
            if v.iter().any(|v| *v > 0) {
                let from = colors(y, x0, x1);
                self.put(l, y, (x0, x1), Cover::Each(&v), from);
            }
        }
    }

    /// The line along the inside of an edge.
    pub fn stroke(&mut self, l: &Limits, outer: &Shape, inner: &Shape, from: Source) {
        if outer.is_empty() {
            return;
        }
        if !outer.is_upright() {
            let hole = |p| if inner.is_empty() { 1e3 } else { inner.edge(p).0 };
            return self.field(l, |p| outer.edge(p).0.max(-hole(p)), &mut |_, _, _| from);
        }
        let mut side = Vec::new();
        for y in l.clip.y0..l.clip.y1 {
            let (o, i) = (outer.row(y), inner.row(y));
            // Between the sides both rows are even.
            let (a, b) = if i.x0 < i.x1 {
                let (a, b) = i.even();
                (a.max(o.even().0), b.min(o.even().1))
            } else {
                o.even()
            };
            let b = b.max(a);
            let (x0, x1) = (o.x0.max(l.clip.x0), o.x1.min(l.clip.x1));
            for (from_x, to_x) in [(x0, a.min(x1)), (b.max(x0), x1)] {
                if from_x < to_x {
                    side.clear();
                    side.extend((from_x..to_x).map(|x| o.at(x).saturating_sub(i.at(x))));
                    self.put(l, y, (from_x, to_x), Cover::Each(&side), from);
                }
            }
            let level = if i.x0 < i.x1 { o.level.saturating_sub(i.level) } else { o.level };
            if a < b && level > 0 {
                self.put(l, y, (a, b), Cover::Even(level), from);
            }
        }
    }
}

/// The colors for a part of a row that began at `x0`.
fn part(from: Source<'_>, x0: i32, a: i32, b: i32) -> Source<'_> {
    match from {
        Source::Row(c) => Source::Row(&c[(a - x0) as usize..(b - x0) as usize]),
        other => other,
    }
}

/// Part of a ring with round ends.
pub struct Ring {
    pub center: [f32; 2],
    pub radius: f32,
    pub width: f32,
    start: f32,
    sweep: f32,
    ends: [[f32; 2]; 2],
    colors: [u32; 2],
}

impl Ring {
    pub fn new(center: [f32; 2], radius: f32, width: f32, start: f32, sweep: f32, colors: [u32; 2]) -> Self {
        let (start, sweep, colors) = if sweep < 0.0 { (start + sweep, -sweep, [colors[1], colors[0]]) } else { (start, sweep, colors) };
        let end = |a: f32| [center[0] + radius * a.sin(), center[1] - radius * a.cos()];
        Self { center, radius, width, start, sweep, ends: [end(start), end(start + sweep)], colors }
    }

    /// How far around the pixel is, 0 to 1.
    fn turn(&self, p: [f32; 2]) -> f32 {
        let a = (p[0] - self.center[0]).atan2(self.center[1] - p[1]);
        (a - self.start).rem_euclid(TAU) / self.sweep.max(1e-4)
    }

    fn distance(&self, p: [f32; 2]) -> f32 {
        let far = |c: [f32; 2]| (p[0] - c[0]).hypot(p[1] - c[1]);
        let ring = (far(self.center) - self.radius).abs() - self.width * 0.5;
        if ring > 1.0 || self.sweep >= TAU || self.turn(p) <= 1.0 {
            return ring;
        }
        far(self.ends[0]).min(far(self.ends[1])) - self.width * 0.5
    }

    pub fn paint(&self, c: &mut Canvas, l: &Limits) {
        if self.width <= 0.0 || self.sweep == 0.0 || !(self.radius + self.sweep + self.start).is_finite() {
            return;
        }
        if self.colors[0] == self.colors[1] {
            return c.field(l, |p| self.distance(p), &mut |_, _, _| Source::Flat(self.colors[0]));
        }
        let mut colors = vec![0; l.clip.width()];
        for y in l.clip.y0..l.clip.y1 {
            for (x, to) in (l.clip.x0..).zip(&mut colors) {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                if self.distance(p) < 0.5 {
                    let t = self.turn(p);
                    // Before the start is after the end.
                    let t = if t <= 1.0 {
                        t
                    } else if t * self.sweep > (TAU + self.sweep) * 0.5 {
                        0.0
                    } else {
                        1.0
                    };
                    *to = mix(self.colors[0], self.colors[1], (t * 256.0) as u32);
                }
            }
            let line = Limits { clip: Area::new(l.clip.x0, y, l.clip.x1, y + 1), ..*l };
            c.field(&line, |p| self.distance(p), &mut |_, _, _| Source::Row(&colors));
        }
    }
}
