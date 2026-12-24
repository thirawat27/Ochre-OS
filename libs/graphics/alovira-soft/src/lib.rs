//! Shows [Alovira](https://crates.io/crates/alovira) on systems without a driver for their graphics
//! card. `alovira-core` hands out each frame as a list of things to draw, made to be drawn by
//! others than its own renderer, and this crate paints that list into memory.
//!
//! Only what changed since the last frame is painted. Emulated machines count slowly with
//! fractions, so everything that is done for each pixel uses whole numbers where it can.

#![allow(clippy::too_many_arguments, reason = "what is drawn has a place, a color, an opacity and more")]

mod area;
mod blur;
mod canvas;
mod glass;
mod picture;
pub mod pixel;
mod shadow;
mod shape;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use alovira_core::backdrop::Measurement;
use alovira_core::context::{Command, FrameOutput, Look, Viewport};
use alovira_core::paint::{Draw, DrawList, Mask, Op, Outline};
use alovira_core::{Context, Corners as Kind, Id, Paint, Rect, TextEngine, Vec2};

pub use crate::area::Area;
use crate::area::Areas;
use crate::canvas::{Canvas, Limits, Ramp, Ring, Source};
use crate::picture::{Picture, Stamps};
use crate::pixel::color;
use crate::shape::{Corners, Cut, Shape};

/// What is on the screen, as `0xAARRGGBB` with colors multiplied with their opacity.
#[derive(Default)]
pub struct Surface {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u32>,
}

impl Surface {
    fn area(&self) -> Area {
        Area::new(0, 0, self.width as i32, self.height as i32)
    }
}

/// What is kept to paint faster.
#[derive(Default)]
struct Kit {
    corners: Corners,
    stamps: Stamps,
    images: HashMap<u64, Picture>,
}

/// The frame that is in the surface.
struct Shown {
    draws: DrawList,
    look: Look,
    scale: f32,
}

#[derive(Default)]
pub struct Renderer {
    surface: Surface,
    last: Option<Shown>,
    kit: Kit,
    /// Images that look different now.
    renewed: HashSet<u64>,
    measured: Vec<(Id, Measurement)>,
    /// Memory for parts of which more is painted than shown.
    spare: Vec<u32>,
}

impl Renderer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// Takes images. Returns whether the command was for the renderer.
    pub fn apply(&mut self, c: &Command) -> bool {
        match c {
            Command::UploadImage { id, width, height, rgba } => {
                self.kit.images.insert(id.value(), Picture::new(*width, *height, rgba));
                self.renewed.insert(id.value());
            }
            Command::RemoveImage(id) => {
                self.kit.images.remove(&id.value());
                self.renewed.insert(id.value());
            }
            _ => return false,
        }
        true
    }

    /// Tells the context what lies behind its glass. Returns whether that asks for another frame.
    pub fn hand_measurements(&mut self, ctx: &mut Context) -> bool {
        self.measured.drain(..).fold(false, |changed, (id, m)| ctx.set_measurement(id, m) | changed)
    }

    /// Paints everything the next time.
    pub fn forget(&mut self) {
        self.last = None;
    }

    /// Paints a frame. Returns the parts of the surface that may have changed.
    pub fn render(&mut self, view: Viewport, out: &FrameOutput, text: &mut TextEngine) -> Vec<Area> {
        let k = view.pixels_per_point;
        let side = |v: f32| (v * k).round().clamp(0.0, 16384.0) as usize;
        let (width, height) = (side(view.size.x), side(view.size.y));
        if (width, height) != (self.surface.width, self.surface.height) {
            self.surface = Surface { width, height, data: vec![0; width * height] };
            self.last = None;
        }
        let whole = self.surface.area();
        if whole.is_empty() {
            return Vec::new();
        }
        let mut changed = Areas::default();
        let last = self.last.take().filter(|l| l.look == out.look && l.scale == k);
        match &last {
            None => changed.add(whole),
            Some(l) => compare(&l.draws, &out.draws, &self.renewed, k, &mut changed),
        }
        self.renewed.clear();
        changed.0.iter_mut().for_each(|a| *a = a.intersect(&whole));
        changed.0.retain(|a| !a.is_empty());
        let mut changed = self.look_behind(&out.draws, changed, &whole, k);
        changed.0.iter_mut().for_each(|a| *a = a.intersect(&whole));
        for a in &changed.0 {
            self.paint(out, a, &whole, k, text);
        }
        let draws = match last {
            Some(l) if changed.0.is_empty() => l.draws,
            _ => out.draws.clone(),
        };
        self.last = Some(Shown { draws, look: out.look, scale: k });
        changed.0
    }

    /// Glass looks different when something behind it does. Adds what that changes.
    fn look_behind(&self, list: &DrawList, changed: Areas, whole: &Area, k: f32) -> Areas {
        if changed.0.is_empty() || changed.0.iter().any(|a| a == whole) {
            return changed;
        }
        let mut all = changed;
        for d in list.draws.iter().filter(|d| d.op.reads_backdrop()) {
            let own = reach(d, k).intersect(whole);
            let reads = reads(&d.op, &own, k);
            if !all.touch(&reads) {
                continue;
            }
            // Only a pixel that can see the change has to be painted, unless all of it is measured.
            let far = reads.x1 - own.x1.min(reads.x1);
            let far = far.max(own.x0 - reads.x0).max(own.y0 - reads.y0).max(reads.y1 - own.y1).max(0);
            let more: Vec<Area> = match &d.op {
                Op::Glass(g) if g.measure.is_some() => vec![own],
                Op::Glass(g) if g.shapes.len() == 1 && !g.material.finish.is_opaque() => {
                    let sight = far.max(glass_sight(g, k));
                    all.0.iter().map(|a| a.grow(sight).intersect(&own)).collect()
                }
                _ => vec![own],
            };
            more.into_iter().for_each(|a| all.add(a));
        }
        all
    }

    /// Paints everything in an area.
    fn paint(&mut self, out: &FrameOutput, a: &Area, whole: &Area, k: f32, text: &mut TextEngine) {
        // From the front to the back: what glass reads has to be right as well.
        let mut need = *a;
        for d in out.draws.draws.iter().rev().filter(|d| d.op.reads_backdrop()) {
            let own = reach(d, k).intersect(&need);
            need = need.union(&reads(&d.op, &own, k).intersect(whole));
        }
        let stride = self.surface.width;
        if need == *a {
            let at = a.y0 as usize * stride + a.x0 as usize;
            let mut c = Canvas { data: &mut self.surface.data[at..], stride, area: *a, covers: Vec::new() };
            draw(&mut c, out, k, &mut self.kit, text, &mut self.measured);
            return;
        }
        let mut spare = std::mem::take(&mut self.spare);
        spare.clear();
        spare.resize(need.width() * need.height(), 0);
        let mut c = Canvas { data: &mut spare, stride: need.width(), area: need, covers: Vec::new() };
        draw(&mut c, out, k, &mut self.kit, text, &mut self.measured);
        for y in a.y0..a.y1 {
            let from = (y - need.y0) as usize * need.width() + (a.x0 - need.x0) as usize;
            let to = y as usize * stride + a.x0 as usize;
            self.surface.data[to..to + a.width()].copy_from_slice(&spare[from..from + a.width()]);
        }
        // A window at rest does not need it.
        if spare.capacity() <= 256 * 256 {
            self.spare = spare;
        }
    }
}

/// The pixels a drawing can change.
fn reach(d: &Draw, k: f32) -> Area {
    Area::around(d.op.reach(), k).grow(1).intersect(&Area::within(d.clip, k))
}

fn glass_sight(g: &alovira_core::paint::Glass, k: f32) -> i32 {
    let body = Area::around(g.body(), k).grow(1);
    let r = glass::reads(g, &body, k);
    body.x0 - r.x0
}

/// The pixels a drawing looks at to paint an area.
fn reads(op: &Op, a: &Area, k: f32) -> Area {
    match op {
        Op::Glass(g) => glass::reads(g, a, k),
        Op::Blur { radius, .. } if !a.is_empty() => a.grow(blur::sight(radius * k)),
        _ => Area::EMPTY,
    }
}

fn masks<'a>(l: &'a DrawList, d: &Draw) -> &'a [Mask] {
    l.masks.get(d.masks.0 as usize..d.masks.1 as usize).unwrap_or(&[])
}

/// Finds out where two frames differ.
fn compare(old: &DrawList, new: &DrawList, renewed: &HashSet<u64>, k: f32, changed: &mut Areas) {
    /// How far ahead the same drawing is looked for.
    const AHEAD: usize = 48;
    let same = |a: &Draw, b: &Draw| {
        let op = match (&a.op, &b.op) {
            // Comparing pointers is enough for nearly all texts.
            (Op::Text { origin, layout, color, scale, angle }, Op::Text { origin: o, layout: l, color: c, scale: s, angle: n }) => {
                (origin, color, scale, angle) == (o, c, s, n) && (Arc::ptr_eq(layout, l) || layout == l)
            }
            (Op::Image { image, .. }, _) if renewed.contains(&image.value()) => false,
            (a, b) => a == b,
        };
        op && a.clip == b.clip && a.opacity == b.opacity && masks(old, a) == masks(new, b)
    };
    let (mut i, mut j) = (0, 0);
    let (a, b) = (&old.draws, &new.draws);
    while i < a.len() || j < b.len() {
        if let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
            if same(x, y) {
                (i, j) = (i + 1, j + 1);
                continue;
            }
            // Something new in between, or something that is gone.
            let come = b[j + 1..].iter().take(AHEAD).position(|y| same(x, y));
            let gone = a[i + 1..].iter().take(AHEAD).position(|x| same(x, y));
            let (skip_a, skip_b) = match (come, gone) {
                (Some(c), Some(g)) if g < c => (g + 1, 0),
                (Some(c), _) => (0, c + 1),
                (None, Some(g)) => (g + 1, 0),
                (None, None) => (1, 1),
            };
            a[i..i + skip_a].iter().chain(&b[j..j + skip_b]).for_each(|d| changed.add(reach(d, k)));
            (i, j) = (i + skip_a, j + skip_b);
        } else {
            a[i..].iter().chain(&b[j..]).for_each(|d| changed.add(reach(d, k)));
            return;
        }
    }
}

/// Whether a drawing hides everything below it in an area.
fn hides(d: &Draw, a: &Area, k: f32, images: &HashMap<u64, Picture>) -> bool {
    if d.masks.0 != d.masks.1 || d.opacity < 1.0 || !Area::within(d.clip, k).contains(a) {
        return false;
    }
    match &d.op {
        Op::Fill { outline, paint } => {
            let solid = match paint {
                Paint::Solid(c) => c.a >= 1.0,
                Paint::Linear { from, to, .. } => from.a >= 1.0 && to.a >= 1.0,
            };
            solid && Shape::new(outline, k).covers(a)
        }
        Op::Image { outline, image, tint, .. } => tint.a >= 1.0 && images.get(&image.value()).is_some_and(|p| p.is_opaque) && Shape::new(outline, k).covers(a),
        _ => false,
    }
}

fn draw(c: &mut Canvas, out: &FrameOutput, k: f32, kit: &mut Kit, text: &mut TextEngine, measured: &mut Vec<(Id, Measurement)>) {
    let list = &out.draws;
    let first = list.draws.iter().rposition(|d| hides(d, &c.area, k, &kit.images));
    if first.is_none() {
        let ground = c.area;
        c.fill(&ground, color(out.look.clear, 1.0));
    }
    // Neighbors mostly have the same masks.
    let mut cuts: ((u32, u32), Vec<Cut>) = ((0, 0), Vec::new());
    for d in &list.draws[first.unwrap_or(0)..] {
        let clip = reach(d, k).intersect(&c.area);
        if clip.is_empty() || d.opacity <= 0.0 {
            continue;
        }
        if cuts.0 != d.masks {
            cuts = (d.masks, masks(list, d).iter().map(|m| Cut::new(m, k, &mut kit.corners)).collect());
        }
        let used: Vec<Cut> = cuts.1.iter().filter(|m| !m.is_idle(&clip)).cloned().collect();
        let l = Limits { clip, cuts: &used, fade: (d.opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u32 };
        operate(c, &d.op, &l, d.opacity, &out.look, k, kit, text, measured);
    }
}

fn operate(
    c: &mut Canvas,
    op: &Op,
    l: &Limits,
    opacity: f32,
    look: &Look,
    k: f32,
    kit: &mut Kit,
    text: &mut TextEngine,
    measured: &mut Vec<(Id, Measurement)>,
) {
    let corners = &mut kit.corners;
    let mut shape = |o: &Outline| {
        let mut s = Shape::new(o, k);
        s.prepare(corners);
        s
    };
    // Rows get their opacity from `l`, single colors have it already.
    let flat = Limits { fade: 255, ..*l };
    let source = |p: &Paint, ramp: &Option<Ramp>| match p {
        Paint::Solid(p) => ramp.is_none().then_some(Source::Flat(color(*p, opacity))),
        Paint::Linear { .. } => None,
    };
    match op {
        Op::Fill { outline, paint } => {
            let ramp = Ramp::new(paint, outline, k, opacity);
            let s = shape(outline);
            match (&ramp, source(paint, &ramp)) {
                (Some(r), _) => c.shape(&flat, &s, |_, _, _| Source::Ramp(r)),
                (_, Some(from)) => c.shape(&flat, &s, |_, _, _| from),
                _ => {}
            }
        }
        Op::Stroke { outline, width, paint } => {
            let ramp = Ramp::new(paint, outline, k, opacity);
            let s = shape(outline);
            let mut inner = s.inset((width * k).max(0.0));
            inner.prepare(corners);
            match (&ramp, source(paint, &ramp)) {
                (Some(r), _) => c.stroke(&flat, &s, &inner, Source::Ramp(r)),
                (_, Some(from)) => c.stroke(&flat, &s, &inner, from),
                _ => {}
            }
        }
        Op::Shadow { outline, radius, color } => {
            shadow::paint(c, &flat, &shape(outline), radius * k * 0.5, color.fade(opacity), None);
        }
        Op::Line { from, to, width, color: ink } => {
            let ink = color(*ink, opacity);
            let half = Vec2::splat(width * 0.5);
            if from.x == to.x || from.y == to.y {
                let r = Rect::from_min_max(from.min(*to) - half, from.max(*to) + half);
                return c.shape(&flat, &shape(&Outline::new(r, Kind::Round(width * 0.5))), |_, _, _| Source::Flat(ink));
            }
            let (a, b, w) = (*from * k, *to * k, width * k * 0.5);
            let way = b - a;
            let long = (way.x * way.x + way.y * way.y).max(1e-6);
            let far = |p: [f32; 2]| {
                let (x, y) = (p[0] - a.x, p[1] - a.y);
                let t = ((x * way.x + y * way.y) / long).clamp(0.0, 1.0);
                (x - way.x * t).hypot(y - way.y * t) - w
            };
            c.field(&flat, far, &mut |_, _, _| Source::Flat(ink));
        }
        Op::Arc { center, radius, width, start, sweep, colors } => {
            let at = *center * k;
            Ring::new([at.x, at.y], radius * k, width * k, *start, *sweep, colors.map(|p| color(p, opacity))).paint(c, &flat);
        }
        Op::Image { outline, image, part, tint } => {
            let s = shape(outline);
            if let Some(p) = kit.images.get_mut(&image.value()) {
                picture::image(c, &flat, p, outline, &s, *part, *tint, opacity, k);
            }
        }
        Op::Icon { rect, icon, color, angle } => kit.stamps.icon(c, &flat, *icon, *rect, *angle, *color, opacity, k),
        Op::Text { origin, layout, color, scale, angle } => {
            kit.stamps.text(c, &flat, text, layout, *origin * k, scale * k, *angle, *color, opacity);
        }
        Op::Glass(g) => {
            if let Some(id) = g.measure {
                let body = Area::around(g.body(), k).intersect(&l.clip);
                measured.extend(glass::measure(c, &body).map(|m| (id, m)));
            }
            glass::paint(c, g, l, look, k, corners);
        }
        Op::Blur { outline, radius, amount } => glass::soften(c, l, &shape(outline), radius * k, *amount),
    }
}
