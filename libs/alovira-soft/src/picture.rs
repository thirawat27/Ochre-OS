//! Images, icons and letters: everything that is looked up pixel by pixel.

use std::collections::HashMap;
use std::rc::Rc;

use alovira_core::paint::Outline;
use alovira_core::text::{GlyphImage, GlyphKey};
use alovira_core::{Color, Icon, Rect, TextEngine, TextLayout, Vec2};

use crate::area::Area;
use crate::canvas::{Canvas, Cover, Limits, Source};
use crate::pixel::{color, mix, tint};
use crate::shape::Shape;

struct Level {
    width: usize,
    height: usize,
    data: Vec<u32>,
}

/// An uploaded image and smaller copies of it, each half as large as the one before.
pub struct Picture {
    levels: Vec<Level>,
    pub is_opaque: bool,
}

impl Picture {
    pub fn new(width: u32, height: u32, rgba: &[u8]) -> Self {
        let (width, height) = (width as usize, height as usize);
        let mut data: Vec<u32> = rgba.chunks_exact(4).map(|p| premultiplied([p[0], p[1], p[2], p[3]])).collect();
        data.resize(width * height, 0);
        let is_opaque = data.iter().all(|p| p >> 24 == 255);
        Self { levels: vec![Level { width, height, data }], is_opaque }
    }

    /// The copy that has at most about two pixels for each one that is painted.
    fn level(&mut self, step: f32) -> usize {
        let mut i = 0;
        let mut step = step;
        while step > 1.5 {
            let last = &self.levels[i];
            if last.width < 2 || last.height < 2 {
                break;
            }
            if i + 1 == self.levels.len() {
                let next = last.half();
                self.levels.push(next);
            }
            (i, step) = (i + 1, step * 0.5);
        }
        i
    }
}

fn premultiplied(p: [u8; 4]) -> u32 {
    let a = u32::from(p[3]);
    let part = |v: u8| crate::pixel::times(v.into(), a);
    a << 24 | part(p[0]) << 16 | part(p[1]) << 8 | part(p[2])
}

impl Level {
    fn half(&self) -> Self {
        let (width, height) = (self.width / 2, self.height / 2);
        let at = |x: usize, y: usize| self.data[y * self.width + x];
        let mean = |x: usize, y: usize| {
            let (x, y) = (2 * x, 2 * y);
            mix(mix(at(x, y), at(x + 1, y), 128), mix(at(x, y + 1), at(x + 1, y + 1), 128), 128)
        };
        let data = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| mean(x, y)).collect();
        Self { width, height, data }
    }

    /// Color at a place in parts of 65536 of a pixel.
    fn at(&self, u: i64, v: i64) -> u32 {
        let near = |i: i64, most: usize| i.clamp(0, most as i64 - 1) as usize;
        let (i, j) = (u >> 16, v >> 16);
        let (fu, fv) = ((u >> 8 & 255) as u32, (v >> 8 & 255) as u32);
        let (i0, i1) = (near(i, self.width), near(i + 1, self.width));
        let (j0, j1) = (near(j, self.height) * self.width, near(j + 1, self.height) * self.width);
        if fu | fv == 0 {
            return self.data[j0 + i0];
        }
        mix(mix(self.data[j0 + i0], self.data[j0 + i1], fu), mix(self.data[j1 + i0], self.data[j1 + i1], fu), fv)
    }
}

pub fn image(c: &mut Canvas, l: &Limits, p: &mut Picture, o: &Outline, s: &Shape, part: Rect, by: Color, opacity: f32, k: f32) {
    let size = o.rect.size() * k;
    if s.is_empty() || p.levels[0].data.is_empty() {
        return;
    }
    let whole = [p.levels[0].width as f32 * part.width(), p.levels[0].height as f32 * part.height()];
    let step = (whole[0].abs() / size.x).max(whole[1].abs() / size.y);
    let i = p.level(step);
    let level = &p.levels[i];
    let (w, h) = (level.width as f32, level.height as f32);
    // From the middle of a pixel to a place in the image.
    let middle = o.rect.center() * k;
    let (cos, sin) = (o.angle.cos(), o.angle.sin());
    let grow = [part.width() * w / size.x, part.height() * h / size.y];
    let start = [(part.min.x + part.width() * 0.5) * w - 0.5, (part.min.y + part.height() * 0.5) * h - 0.5];
    let one = 65536.0;
    let place = |x: i32, y: i32| {
        let v = [x as f32 + 0.5 - middle.x, y as f32 + 0.5 - middle.y];
        let v = [v[0] * cos + v[1] * sin, v[1] * cos - v[0] * sin];
        [0, 1].map(|i| f64::from(start[i] + v[i] * grow[i]))
    };
    let across = [cos * grow[0], -sin * grow[1]].map(|v| (f64::from(v) * one).round() as i64);
    let by = color(by, opacity);
    let mut colors = vec![0u32; l.clip.width()];
    let base = l.clip.x0;
    // The memory is read again only after this has filled it for the next row.
    let rows = |y: i32, a: i32, b: i32, to: &mut [u32]| {
        let at = place(a, y).map(|v| (v * one).round() as i64);
        for (n, to) in to[(a - base) as usize..(b - base) as usize].iter_mut().enumerate() {
            let n = n as i64;
            let p = level.at(at[0] + n * across[0], at[1] + n * across[1]);
            *to = if by == u32::MAX { p } else { tint(p, by) };
        }
    };
    for y in l.clip.y0..l.clip.y1 {
        let line = Limits { clip: Area::new(l.clip.x0, y, l.clip.x1, y + 1), ..*l };
        let (a, b) = if s.is_upright() {
            let row = s.row(y);
            (row.x0.max(l.clip.x0), row.x1.min(l.clip.x1))
        } else {
            (l.clip.x0, l.clip.x1)
        };
        if a < b {
            rows(y, a, b, &mut colors);
            c.shape(&line, s, |_, a, b| Source::Row(&colors[(a - base) as usize..(b - base) as usize]));
        }
    }
}

/// Letters and icons that were turned into pixels before.
#[derive(Default)]
pub struct Stamps {
    glyphs: HashMap<GlyphKey, Option<Rc<GlyphImage>>>,
    icons: HashMap<(Icon, u32), Rc<Vec<u8>>>,
}

/// A small picture of one color, or with its own.
struct Stamp<'a> {
    width: i32,
    height: i32,
    data: &'a [u8],
    colored: bool,
}

impl Stamp<'_> {
    fn paint(&self, c: &mut Canvas, l: &Limits, x: i32, y: i32, ink: u32) {
        let clip = l.clip.intersect(&Area::new(x, y, x + self.width, y + self.height));
        if clip.is_empty() {
            return;
        }
        let mut own = Vec::new();
        for py in clip.y0..clip.y1 {
            let start = ((py - y) * self.width) as usize;
            let (a, b) = (start + (clip.x0 - x) as usize, start + (clip.x1 - x) as usize);
            if self.colored {
                own.clear();
                let (pixels, _) = self.data[a * 4..b * 4].as_chunks::<4>();
                own.extend(pixels.iter().map(|p| crate::pixel::scale(premultiplied(*p), ink >> 24)));
                c.put(l, py, (clip.x0, clip.x1), Cover::Even(255), Source::Row(&own));
            } else {
                c.put(l, py, (clip.x0, clip.x1), Cover::Each(&self.data[a..b]), Source::Flat(ink));
            }
        }
    }

    /// Turned around `pivot`, where the upper left corner is `from` away from it.
    fn paint_turned(&self, c: &mut Canvas, l: &Limits, pivot: [f32; 2], from: [f32; 2], angle: f32, ink: u32) {
        let (cos, sin) = (angle.cos(), angle.sin());
        let (w, h) = (self.width as f32, self.height as f32);
        let ends = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]].map(|e| {
            let v = [from[0] + e[0], from[1] + e[1]];
            [pivot[0] + v[0] * cos - v[1] * sin, pivot[1] + v[1] * cos + v[0] * sin]
        });
        let least = |i: usize| ends.iter().map(|e| e[i]).fold(f32::MAX, f32::min) as i32 - 1;
        let most = |i: usize| ends.iter().map(|e| e[i]).fold(f32::MIN, f32::max) as i32 + 2;
        let clip = l.clip.intersect(&Area::new(least(0), least(1), most(0), most(1)));
        let at = |i: i32, j: i32| {
            let inside = (0..self.width).contains(&i) && (0..self.height).contains(&j);
            if inside { f32::from(self.data[(j * self.width + i) as usize]) } else { 0.0 }
        };
        let mut row = vec![0u8; clip.width()];
        for y in clip.y0..clip.y1 {
            for (x, to) in (clip.x0..).zip(&mut row) {
                let v = [x as f32 + 0.5 - pivot[0], y as f32 + 0.5 - pivot[1]];
                let u = [v[0] * cos + v[1] * sin - from[0] - 0.5, v[1] * cos - v[0] * sin - from[1] - 0.5];
                let (i, j) = (u[0].floor(), u[1].floor());
                let (fu, fv) = (u[0] - i, u[1] - j);
                let (i, j) = (i as i32, j as i32);
                let upper = at(i, j) * (1.0 - fu) + at(i + 1, j) * fu;
                let lower = at(i, j + 1) * (1.0 - fu) + at(i + 1, j + 1) * fu;
                *to = (upper * (1.0 - fv) + lower * fv + 0.5) as u8;
            }
            c.put(l, y, (clip.x0, clip.x1), Cover::Each(&row), Source::Flat(ink));
        }
    }
}

impl Stamps {
    const MOST: usize = 4096;
    const MOST_ICONS: usize = 256;

    pub fn text(&mut self, c: &mut Canvas, l: &Limits, fonts: &mut TextEngine, t: &TextLayout, origin: Vec2, scale: f32, angle: f32, ink: Color, opacity: f32) {
        if !(origin.is_finite() && scale > 0.0 && scale.is_finite()) {
            return;
        }
        let turned = angle.abs() > 1e-4;
        let plain = color(ink, opacity);
        for g in &t.glyphs {
            let high = g.size * scale * 2.0;
            let base = origin.y + g.position.y * scale;
            // Rows that are scrolled out of sight are most of a long text.
            if !turned && (base + high < l.clip.y0 as f32 || base - high > l.clip.y1 as f32) {
                continue;
            }
            let (key, [x, y]) = g.place(if turned { Vec2::ZERO } else { origin }, scale);
            if self.glyphs.len() >= Self::MOST {
                self.glyphs.clear();
            }
            let Some(p) = self.glyphs.entry(key).or_insert_with(|| fonts.rasterize(key).map(Rc::new)).clone() else { continue };
            let stamp = Stamp { width: p.width as i32, height: p.height as i32, data: &p.data, colored: p.colored };
            let ink = g.color.map_or(plain, |own| color(own, ink.a * opacity));
            let (x, y) = (x + p.left, y - p.top);
            if !turned {
                stamp.paint(c, l, x, y, ink);
            } else if !p.colored {
                stamp.paint_turned(c, l, [origin.x, origin.y], [x as f32, y as f32], angle, ink);
            }
        }
    }

    pub fn icon(&mut self, c: &mut Canvas, l: &Limits, icon: Icon, r: Rect, angle: f32, ink: Color, opacity: f32, k: f32) {
        let side = (r.width().min(r.height()) * k).round();
        if !(1.0..=1024.0).contains(&side) {
            return;
        }
        if self.icons.len() >= Self::MOST_ICONS {
            self.icons.clear();
        }
        let data = self.icons.entry((icon, side as u32)).or_insert_with(|| Rc::new(icon.rasterize(side as u32))).clone();
        let stamp = Stamp { width: side as i32, height: side as i32, data: &data, colored: false };
        let middle = r.center() * k;
        let ink = color(ink, opacity);
        let from = side * -0.5;
        if angle.abs() > 1e-4 {
            stamp.paint_turned(c, l, [middle.x, middle.y], [from, from], angle, ink);
        } else {
            stamp.paint(c, l, (middle.x + from).round() as i32, (middle.y + from).round() as i32, ink);
        }
    }
}
