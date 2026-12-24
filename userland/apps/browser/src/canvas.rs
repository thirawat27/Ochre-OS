//! What scripts draw on `<canvas>`: `libs/web/web` says what, and vello_cpu draws it. Nothing is
//! drawn before somebody looks, and then all of it at once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;

use anyrender::{AntiAliasing, Glyph, GlyphPixelSnap, ImageRenderer, Paint as Brush, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::node::RasterImageData;
use kurbo::{Affine, BezPath, Cap, Join, PathEl, Point, Rect, Shape, Stroke, StrokeOpts};
use parley::fontique::Blob;
use parley::{FontContext, FontFamily, FontStyle, FontWeight, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
use peniko::color::{AlphaColor, DynamicColor, Srgb, parse_color};
use peniko::{
    BlendMode, ColorStop, Compose, Extend, Fill, Gradient, ImageAlphaType, ImageBrush, ImageData, ImageFormat, ImageQuality, ImageSampler, Mix, StyleRef,
};
use web::script::canvas::{Canvas, Draw, Line, Matrix, Paint, Path, Sheet, Stop, Text};

/// Most pixels of all canvases of a page. Larger ones stay empty.
const MAX_PIXELS: usize = 1 << 24;
/// The longest side: vello_cpu counts in 16 bits.
const MAX_SIDE: u32 = 16_384;
/// So much waits to be drawn, in numbers of the paths.
const MAX_WAITING: usize = 1 << 18;
/// Nothing is seen that is farther away.
const FAR: f64 = 1e6;
/// A line with more dashes has none.
const MAX_DASHES: f64 = 50_000.0;

/// A picture of the page, and whether it is from another site.
pub struct Picture {
    pub image: RasterImageData,
    pub foreign: bool,
}

struct Drawing {
    size: (u32, u32),
    /// The colours are multiplied by the alpha.
    pixels: Blob<u8>,
    waiting: Vec<(Draw, Option<Brush>)>,
    numbers: usize,
    /// It shows something of another site.
    foreign: bool,
    /// The window does not show what is drawn now.
    changed: bool,
}

#[derive(Default)]
pub struct Canvases {
    all: HashMap<usize, Drawing>,
    pub pictures: HashMap<usize, Picture>,
    fonts: Option<(FontContext, LayoutContext<()>)>,
}

/// The canvases of a page, which its scripts and its window share.
#[derive(Clone, Default)]
pub struct Shared(pub Rc<RefCell<Canvases>>);

fn finite(v: f64) -> f64 {
    if v.is_finite() { v.clamp(-FAR, FAR) } else { 0.0 }
}

fn affine(m: Matrix) -> Affine {
    Affine::new(m.map(finite))
}

fn bez(path: &[f64]) -> BezPath {
    let mut out = BezPath::new();
    let mut i = 0;
    while i < path.len() {
        let p = |n: usize| {
            let at = |k| finite(path.get(i + k).copied().unwrap_or(0.0));
            Point::new(at(1 + 2 * n), at(2 + 2 * n))
        };
        let op = path[i] as u32;
        // Every part begins somewhere.
        if op != 0 && out.elements().is_empty() {
            out.move_to(if op == 4 { Point::ZERO } else { p(0) });
        }
        i += match op {
            0 => {
                out.move_to(p(0));
                3
            }
            1 => {
                out.line_to(p(0));
                3
            }
            2 => {
                out.quad_to(p(0), p(1));
                5
            }
            3 => {
                out.curve_to(p(0), p(1), p(2));
                7
            }
            _ => {
                out.close_path();
                1
            }
        };
    }
    out
}

fn numbers(path: &BezPath) -> Path {
    let mut out = Vec::new();
    for e in path.elements() {
        let (op, points): (f64, &[Point]) = match e {
            PathEl::MoveTo(a) => (0.0, &[*a]),
            PathEl::LineTo(a) => (1.0, &[*a]),
            PathEl::QuadTo(a, b) => (2.0, &[*a, *b]),
            PathEl::CurveTo(a, b, c) => (3.0, &[*a, *b, *c]),
            PathEl::ClosePath => (4.0, &[]),
        };
        out.push(op);
        out.extend(points.iter().flat_map(|p| [p.x, p.y]));
    }
    out
}

/// How a line is drawn along `path`.
fn stroke(l: &Line, path: &BezPath) -> Stroke {
    let cap = match l.cap.as_str() {
        "round" => Cap::Round,
        "square" => Cap::Square,
        _ => Cap::Butt,
    };
    let join = match l.join.as_str() {
        "round" => Join::Round,
        "bevel" => Join::Bevel,
        _ => Join::Miter,
    };
    let s = Stroke::new(finite(l.width)).with_caps(cap).with_join(join).with_miter_limit(finite(l.miter));
    let round: f64 = l.dash.iter().sum();
    let mut long = 0.0;
    let mut last = Point::ZERO;
    for e in path.elements() {
        let Some(to) = e.end_point() else { continue };
        if !matches!(e, PathEl::MoveTo(_)) {
            long += (to - last).hypot();
        }
        last = to;
    }
    // Curves are longer than the way between their ends, but not without a bound.
    if round > 0.0 && long * 4.0 / round * (l.dash.len() as f64) < MAX_DASHES {
        return s.with_dashes(finite(l.offset).rem_euclid(round), l.dash.iter().copied());
    }
    s
}

fn color(c: [u8; 4], alpha: f64) -> AlphaColor<Srgb> {
    AlphaColor::from_rgba8(c[0], c[1], c[2], c[3]).multiply_alpha(alpha as f32)
}

fn blend(how: &str) -> BlendMode {
    let mix = match how {
        "multiply" => Mix::Multiply,
        "screen" => Mix::Screen,
        "overlay" => Mix::Overlay,
        "darken" => Mix::Darken,
        "lighten" => Mix::Lighten,
        "color-dodge" => Mix::ColorDodge,
        "color-burn" => Mix::ColorBurn,
        "hard-light" => Mix::HardLight,
        "soft-light" => Mix::SoftLight,
        "difference" => Mix::Difference,
        "exclusion" => Mix::Exclusion,
        "hue" => Mix::Hue,
        "saturation" => Mix::Saturation,
        "color" => Mix::Color,
        "luminosity" => Mix::Luminosity,
        _ => Mix::Normal,
    };
    let compose = match how {
        "source-in" => Compose::SrcIn,
        "source-out" => Compose::SrcOut,
        "source-atop" => Compose::SrcAtop,
        "destination-over" => Compose::DestOver,
        "destination-in" => Compose::DestIn,
        "destination-out" => Compose::DestOut,
        "destination-atop" => Compose::DestAtop,
        "lighter" => Compose::Plus,
        "copy" => Compose::Copy,
        "xor" => Compose::Xor,
        _ => Compose::SrcOver,
    };
    BlendMode::new(mix, compose)
}

fn stops(g: Gradient, all: &[Stop], alpha: f64) -> Option<Brush> {
    let all: Vec<ColorStop> = all.iter().map(|(at, c)| ColorStop { offset: *at as f32, color: DynamicColor::from_alpha_color(color(*c, alpha)) }).collect();
    (!all.is_empty()).then(|| Brush::Gradient(g.with_stops(&all[..])))
}

fn image(data: Blob<u8>, (width, height): (u32, u32), alpha_type: ImageAlphaType, sampler: ImageSampler) -> Brush {
    Brush::Image(ImageBrush { image: ImageData { data, format: ImageFormat::Rgba8, alpha_type, width, height }, sampler })
}

/// The colours without the alpha in them.
fn straight(pixels: &[u8]) -> Vec<u8> {
    let mut out = pixels.to_vec();
    for p in out.chunks_exact_mut(4).filter(|p| p[3] != 255 && p[3] != 0) {
        let a = u32::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
        }
    }
    out
}

fn area((w, h): (u32, u32)) -> usize {
    w as usize * h as usize
}

fn paint_one(scene: &mut impl PaintScene, d: &Draw, brush: &Brush, whole: &Rect, text: Option<&(Layout<()>, Affine)>) {
    for (path, even_odd) in &d.clips {
        scene.push_clip_layer(if *even_odd { Fill::EvenOdd } else { Fill::NonZero }, Affine::IDENTITY, &bez(path));
    }
    let how = blend(&d.how);
    let plain = how == BlendMode::default();
    if !plain {
        scene.push_layer(Fill::NonZero, how, 1.0, Affine::IDENTITY, whole, None, None);
    }
    let path = bez(&d.path);
    let (m, of_paint) = (affine(d.matrix), affine(d.paint_matrix));
    if let Some((layout, place)) = text {
        let line = d.line.as_ref().map(|l| stroke(&Line { dash: Vec::new(), ..l.clone() }, &path));
        let style: StyleRef = line.as_ref().map_or(Fill::NonZero.into(), |l| l.into());
        for run in runs(layout) {
            let skew = run.run().synthesis().skew().map(|a| Affine::skew(-f64::from(a.to_radians().tan()), 0.0));
            let glyphs = run.positioned_glyphs().map(|g| Glyph { id: g.id, x: g.x, y: g.y });
            let coords: Vec<i16> = run.run().normalized_coords().iter().map(|c| c.to_bits()).collect();
            scene.draw_glyphs(
                run.run().font(),
                run.run().font_size(),
                GlyphPixelSnap::None,
                &coords,
                kurbo::Vec2::ZERO,
                style,
                brush,
                1.0,
                m * *place,
                skew,
                glyphs,
                AntiAliasing::Enabled,
            );
        }
    } else if let Some(l) = &d.line {
        // The line is as wide as the matrix makes it, and the path is where it is already.
        let own = m.inverse() * path;
        scene.stroke(&stroke(l, &own), m, brush, None, &own, AntiAliasing::Enabled);
    } else {
        let rule = if d.even_odd { Fill::EvenOdd } else { Fill::NonZero };
        scene.fill(rule, Affine::IDENTITY, brush, Some(of_paint), &path, AntiAliasing::Enabled);
    }
    if !plain {
        scene.pop_layer();
    }
    d.clips.iter().for_each(|_| scene.pop_layer());
}

fn runs(layout: &Layout<()>) -> impl Iterator<Item = parley::GlyphRun<'_, ()>> {
    layout.lines().flat_map(|l| {
        l.items()
            .filter_map(|i| match i {
                PositionedLayoutItem::GlyphRun(g) => Some(g),
                PositionedLayoutItem::InlineBox(_) => None,
            })
            .collect::<Vec<_>>()
    })
}

impl Canvases {
    /// The canvas of a size, empty if it is new. `None` if it is too large to be drawn on.
    fn get(&mut self, s: Sheet) -> Option<&mut Drawing> {
        if self.all.get(&s.node).is_some_and(|d| d.size != s.size) {
            self.all.remove(&s.node);
        }
        let used: usize = self.all.values().map(|d| area(d.size)).sum();
        if !self.all.contains_key(&s.node) {
            if s.size.0.min(s.size.1) == 0 || s.size.0.max(s.size.1) > MAX_SIDE || used + area(s.size) > MAX_PIXELS {
                return None;
            }
            let pixels = Blob::new(Arc::new(vec![0u8; area(s.size) * 4]));
            self.all.insert(s.node, Drawing { size: s.size, pixels, waiting: Vec::new(), numbers: 0, foreign: false, changed: true });
        }
        self.all.get_mut(&s.node)
    }

    fn layout(&mut self, t: &Text) -> (Layout<()>, Affine) {
        let (fonts, cx) = self.fonts.get_or_insert_with(|| (crate::page::fonts(), LayoutContext::new()));
        let mut b = cx.ranged_builder(fonts, &t.text, 1.0, false);
        b.push_default(StyleProperty::FontFamily(FontFamily::Source(t.family.as_str().into())));
        b.push_default(StyleProperty::FontSize(t.size as f32));
        b.push_default(StyleProperty::FontWeight(FontWeight::new(t.weight as f32)));
        b.push_default(StyleProperty::FontStyle(if t.slanted { FontStyle::Italic } else { FontStyle::Normal }));
        b.push_default(StyleProperty::LetterSpacing(finite(t.spacing) as f32));
        let mut l = b.build(&t.text);
        l.break_all_lines(None);
        let (up, down) = heights(&l, t.size);
        let rise = match t.baseline.as_str() {
            "top" => up,
            "hanging" => up * 0.8,
            "middle" => (up - down) / 2.0,
            "bottom" | "ideographic" => -down,
            _ => 0.0,
        };
        let wide = f64::from(l.full_width());
        let narrow = if t.most > 0.0 && wide > t.most { t.most / wide } else { 1.0 };
        let base = f64::from(l.first_baseline().unwrap_or(0.0));
        let place = Affine::translate((finite(t.x) - wide * narrow * t.align, finite(t.y) + rise))
            * Affine::scale_non_uniform(narrow, 1.0)
            * Affine::translate((0.0, -base));
        (l, place)
    }

    /// Draws what waits.
    fn settle(&mut self, node: usize) {
        let Some(d) = self.all.get_mut(&node).filter(|d| !d.waiting.is_empty()) else { return };
        let waiting = std::mem::take(&mut d.waiting);
        (d.numbers, d.changed) = (0, true);
        let (size, old) = (d.size, d.pixels.clone());
        let texts: Vec<_> = waiting.iter().map(|(w, _)| w.text.as_ref().map(|t| self.layout(t))).collect();
        let whole = Rect::new(0.0, 0.0, f64::from(size.0), f64::from(size.1));
        let mut out = vec![0; area(size) * 4];
        VelloCpuImageRenderer::new(size.0, size.1).render(
            |scene| {
                let plain = ImageSampler::new().with_quality(ImageQuality::Low);
                scene.fill(Fill::NonZero, Affine::IDENTITY, &image(old, size, ImageAlphaType::AlphaPremultiplied, plain), None, &whole, AntiAliasing::Enabled);
                for ((d, brush), text) in waiting.iter().zip(&texts) {
                    if let Some(brush) = brush {
                        paint_one(scene, d, brush, &whole, text.as_ref());
                    }
                }
            },
            &mut out,
        );
        if let Some(d) = self.all.get_mut(&node) {
            d.pixels = Blob::new(Arc::new(out));
        }
    }

    /// What the paint of `d` is, and whether it is from another site.
    fn brush(&mut self, d: &Draw) -> (Option<Brush>, bool) {
        let brush = match &d.paint {
            Paint::Colour(c) => Some(Brush::Solid(color(*c, d.alpha))),
            Paint::Linear(p, s) => {
                let p = p.map(finite);
                // Without a way there is no colour.
                if p[0] == p[2] && p[1] == p[3] { None } else { stops(Gradient::new_linear((p[0], p[1]), (p[2], p[3])), s, d.alpha) }
            }
            Paint::Radial(p, s) => {
                let p = p.map(finite);
                let same = p[0] == p[3] && p[1] == p[4] && p[2] == p[5];
                if same { None } else { stops(Gradient::new_two_point_radial((p[0], p[1]), p[2] as f32, (p[3], p[4]), p[5] as f32), s, d.alpha) }
            }
            Paint::Conic(p, s) => {
                let p = p.map(finite);
                let from = p[0].rem_euclid(std::f64::consts::TAU) as f32;
                stops(Gradient::new_sweep((p[1], p[2]), from, from + std::f32::consts::TAU), s, d.alpha)
            }
            Paint::Picture { node, repeat, smooth } => {
                let extend = |on: bool| if on { Extend::Repeat } else { Extend::Pad };
                let quality = if *smooth { ImageQuality::Medium } else { ImageQuality::Low };
                let sampler =
                    ImageSampler::new().with_x_extend(extend(repeat[0])).with_y_extend(extend(repeat[1])).with_quality(quality).with_alpha(d.alpha as f32);
                self.settle(*node);
                if let Some(c) = self.all.get(node) {
                    return (Some(image(c.pixels.clone(), c.size, ImageAlphaType::AlphaPremultiplied, sampler)), c.foreign);
                }
                let Some(p) = self.pictures.get(node) else { return (None, false) };
                return (Some(image(p.image.data.clone(), (p.image.width, p.image.height), ImageAlphaType::Alpha, sampler)), p.foreign);
            }
        };
        (brush, false)
    }

    /// The canvases that look different now, each with its size and its pixels.
    pub fn take_changed(&mut self, is_shown: impl Fn(usize) -> bool) -> Vec<(usize, RasterImageData)> {
        let all: Vec<usize> = self.all.iter().filter(|(n, d)| (d.changed || !d.waiting.is_empty()) && is_shown(**n)).map(|(n, _)| *n).collect();
        let mut out = Vec::new();
        for n in all {
            self.settle(n);
            if let Some(d) = self.all.get_mut(&n) {
                d.changed = false;
                out.push((n, RasterImageData::new(d.size.0, d.size.1, Arc::new(straight(d.pixels.data())))));
            }
        }
        out
    }

    /// Those that the window has no picture of are shown once more.
    pub fn show_again(&mut self, is_blank: impl Fn(usize) -> bool) {
        self.all.iter_mut().for_each(|(n, d)| d.changed |= is_blank(*n));
    }
}

/// How far the letters go up and down from their line.
fn heights(l: &Layout<()>, size: f64) -> (f64, f64) {
    match runs(l).next() {
        Some(r) => (f64::from(r.run().font_metrics().ascent), f64::from(r.run().font_metrics().descent)),
        None => (size * 0.9, size * 0.2),
    }
}

impl Canvas for Shared {
    fn colour(&self, css: &str) -> Option<[u8; 4]> {
        Some(parse_color(css.trim()).ok()?.to_alpha_color::<Srgb>().to_rgba8().to_u8_array())
    }

    fn svg_path(&self, d: &str) -> Path {
        BezPath::from_svg(d).map(|p| numbers(&p)).unwrap_or_default()
    }

    fn contains(&self, path: &[f64], even_odd: bool, line: Option<&Line>, matrix: Matrix, at: (f64, f64)) -> bool {
        let (path, at) = (bez(path), Point::new(finite(at.0), finite(at.1)));
        let Some(l) = line else {
            let n = path.winding(at);
            return if even_odd { n % 2 != 0 } else { n != 0 };
        };
        let back = affine(matrix).inverse();
        if !back.is_finite() {
            return false;
        }
        let own = back * path;
        kurbo::stroke(own.iter(), &stroke(l, &own), &StrokeOpts::default(), 0.1).winding(back * at) != 0
    }

    fn measure(&mut self, t: &Text) -> [f64; 7] {
        let mut all = self.0.borrow_mut();
        let (l, _) = all.layout(&Text { x: 0.0, y: 0.0, most: 0.0, ..t.clone() });
        let wide = f64::from(l.full_width());
        let (up, down) = heights(&l, t.size);
        [wide, wide * t.align, wide * (1.0 - t.align), up, down, up, down]
    }

    fn picture_size(&self, node: usize) -> Option<(u32, u32)> {
        self.0.borrow().pictures.get(&node).map(|p| (p.image.width, p.image.height))
    }

    fn draw(&mut self, to: Sheet, what: Draw) {
        let mut all = self.0.borrow_mut();
        let (brush, foreign) = all.brush(&what);
        let Some(d) = all.get(to) else { return };
        d.foreign |= foreign;
        d.numbers += 100 + what.path.len() + what.clips.iter().map(|c| c.0.len()).sum::<usize>() + what.text.as_ref().map_or(0, |t| 100 * t.text.len());
        d.waiting.push((what, brush));
        if d.numbers > MAX_WAITING {
            all.settle(to.node);
        }
    }

    fn clear(&mut self, node: usize) {
        if let Some(d) = self.0.borrow_mut().all.get_mut(&node) {
            d.waiting.clear();
            d.pixels = Blob::new(Arc::new(vec![0u8; area(d.size) * 4]));
            (d.numbers, d.foreign, d.changed) = (0, false, true);
        }
    }

    fn pixels(&mut self, of: Sheet, [x, y, w, h]: [i32; 4]) -> Option<Vec<u8>> {
        let mut all = self.0.borrow_mut();
        let mut out = vec![0; area((w.max(0) as u32, h.max(0) as u32)) * 4];
        if all.get(of).is_none() {
            return Some(out);
        }
        all.settle(of.node);
        let d = all.all.get(&of.node).filter(|d| !d.foreign)?;
        let (wide, high) = (i64::from(d.size.0), i64::from(d.size.1));
        let (from, to) = (i64::from(x).max(0), (i64::from(x) + i64::from(w)).min(wide));
        for row in 0..i64::from(h) {
            let line = i64::from(y) + row;
            if from >= to || !(0..high).contains(&line) {
                continue;
            }
            let at = ((row * i64::from(w) + from - i64::from(x)) * 4) as usize;
            let part = straight(&d.pixels.data()[((line * wide + from) * 4) as usize..((line * wide + to) * 4) as usize]);
            out[at..at + part.len()].copy_from_slice(&part);
        }
        Some(out)
    }

    fn put(&mut self, to: Sheet, pixels: &[u8], width: u32, at: (i32, i32), [left, top, right, bottom]: [u32; 4]) {
        let mut all = self.0.borrow_mut();
        if all.get(to).is_none() {
            return;
        }
        all.settle(to.node);
        let Some(d) = all.all.get_mut(&to.node) else { return };
        let mut own = d.pixels.data().to_vec();
        for y in top..bottom {
            for x in left..right {
                let (i, j) = (i64::from(at.0) + i64::from(x), i64::from(at.1) + i64::from(y));
                if !(0..i64::from(d.size.0)).contains(&i) || !(0..i64::from(d.size.1)).contains(&j) {
                    continue;
                }
                let from = (y as usize * width as usize + x as usize) * 4;
                let Some(&[r, g, b, a]) = pixels.get(from..from + 4).and_then(|p| p.first_chunk::<4>()) else { continue };
                let by = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
                let i = (j as usize * d.size.0 as usize + i as usize) * 4;
                own[i..i + 4].copy_from_slice(&[by(r), by(g), by(b), a]);
            }
        }
        d.pixels = Blob::new(Arc::new(own));
        d.changed = true;
    }

    fn encode(&mut self, of: Sheet, kind: &str) -> Option<Vec<u8>> {
        let mut all = self.0.borrow_mut();
        if all.get(of).is_none() {
            return Some(Vec::new());
        }
        all.settle(of.node);
        let d = all.all.get(&of.node).filter(|d| !d.foreign)?;
        let mut out = Cursor::new(Vec::new());
        let done = if kind == "image/jpeg" {
            // What is transparent is black.
            let rgb: Vec<u8> = d.pixels.data().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            pictures::RgbImage::from_raw(d.size.0, d.size.1, rgb).and_then(|i| i.write_to(&mut out, pictures::ImageFormat::Jpeg).ok())
        } else {
            pictures::RgbaImage::from_raw(d.size.0, d.size.1, straight(d.pixels.data())).and_then(|i| i.write_to(&mut out, pictures::ImageFormat::Png).ok())
        };
        Some(done.map(|()| out.into_inner()).unwrap_or_default())
    }
}
