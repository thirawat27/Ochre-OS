//! Glass and what else surfaces are made of, after what the settings of `Material` and `Finish`
//! say they do. A processor has to look at each pixel by itself, so the wide middle of a surface
//! is worked out with whole numbers, and only its edge bends light.
//!
//! Color fringes are left out.

use alovira_core::backdrop::Measurement;
use alovira_core::context::Look;
use alovira_core::paint::Glass;
use alovira_core::{Color, Material};

use crate::area::Area;
use crate::blur::{self, Soft};
use crate::canvas::{Canvas, Cover, Limits, Source};
use crate::pixel::{self, brightness, mix, parts, solid, times};
use crate::shadow;
use crate::shape::{Corners, Cut, Shape, coverage};

fn blend(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn blend3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| blend(a[i], b[i], t))
}

/// 0 to 256, for [`mix`].
fn whole(t: f32) -> u32 {
    (t.clamp(0.0, 1.0) * 256.0 + 0.5) as u32
}

/// Lengths of the material in pixels.
fn in_pixels(g: &Glass, k: f32) -> Material {
    let m = g.material.scaled(k);
    Material { blur: m.blur * k, rim_width: g.material.rim_width * k, ..m }
}

/// How far around a pixel the glass looks.
fn sight(m: &Material) -> i32 {
    if m.finish.is_opaque() {
        return 0;
    }
    let bend = m.refraction.abs() + m.outer_refraction.abs() + m.pinch.abs() + if m.light_spill > 0.0 { m.depth } else { 0.0 };
    blur::sight(m.blur) + bend.min(400.0).ceil() as i32 + 1
}

/// The pixels that have to be right before the glass is painted in an area.
pub fn reads(g: &Glass, a: &Area, k: f32) -> Area {
    let m = in_pixels(g, k);
    let body = a.intersect(&Area::around(g.body(), k).grow(1));
    if body.is_empty() { body } else { body.grow(sight(&m)) }
}

/// How bright it is behind the glass, for the text on it.
pub fn measure(c: &Canvas, a: &Area) -> Option<Measurement> {
    let a = a.intersect(&c.area);
    if a.is_empty() {
        return None;
    }
    // A few hundred places are enough.
    let step = |n: usize| (n / 20).max(1);
    let (mut n, mut sum, mut squares) = (0.0, 0.0, 0.0);
    for y in (a.y0..a.y1).step_by(step(a.height())) {
        for x in (a.x0..a.x1).step_by(step(a.width())) {
            let v = brightness(c.pixel(x, y)) as f32 / 255.0;
            (n, sum, squares) = (n + 1.0, sum + v, squares + v * v);
        }
    }
    let mean = sum / n;
    Some(Measurement { mean, deviation: (squares / n - mean * mean).max(0.0).sqrt() })
}

/// What the stuff does to a color, in whole numbers.
struct Tone {
    /// Of 256.
    saturation: i32,
    low: i32,
    range: i32,
    light: i32,
    /// Color of dense glass, and how dense it is.
    ground: (u32, u32),
    tint: Option<(u32, u32)>,
    follow: i32,
}

impl Tone {
    fn new(m: &Material, g: &Glass, look: &Look) -> Self {
        let dark = g.darkness.clamp(0.0, 1.0);
        let (low, high) = (blend(m.light_range.0, m.dark_range.0, dark), blend(m.light_range.1, m.dark_range.1, dark));
        let gray = blend(0.97, 0.13, dark);
        let dense = if look.reduce_transparency { 0.94 } else { 0.55 * look.glass_tint.clamp(0.0, 1.0) };
        let part = |v: f32| (v * 256.0) as i32;
        Self {
            saturation: part(m.saturation),
            low: part(low) * 255,
            range: part(high - low),
            light: part(g.brightness) * 255,
            ground: (solid([gray; 3]), whole(dense * m.responds_to_theme)),
            tint: None,
            follow: part(m.tint_follow.clamp(0.0, 1.0)),
        }
    }

    fn tinted(&self, c: Color) -> Self {
        let tint = (c.a > 0.0).then(|| (pixel::color(c.alpha(1.0), 1.0), whole(c.a)));
        Self { tint, ..*self }
    }

    fn of(&self, p: u32) -> u32 {
        let l = brightness(p) as i32;
        let part = |shift: u32| {
            let c = (p >> shift & 255) as i32;
            let c = (l + (((c - l) * self.saturation) >> 8)).clamp(0, 255);
            (((self.low + c * self.range + self.light) >> 8).clamp(0, 255) as u32) << shift
        };
        let c = 0xff00_0000 | part(16) | part(8) | part(0);
        let c = mix(c, self.ground.0, self.ground.1);
        let Some((tint, strength)) = self.tint else { return c };
        // Up to a quarter darker or brighter, as what is behind.
        let k = 256 + (((brightness(c) as i32 - 128) * self.follow) >> 9);
        let part = |shift: u32| (((((tint >> shift) & 255) as i32 * k) >> 8).min(255) as u32) << shift;
        mix(c, 0xff00_0000 | part(16) | part(8) | part(0), strength)
    }
}

/// Everything about one piece of glass, in pixels.
struct Pane<'a> {
    g: &'a Glass,
    m: Material,
    shapes: Vec<(Shape, Color)>,
    fuse: f32,
    tone: Tone,
    soft: Option<Soft>,
    /// Color of the finish, without its patterns.
    cover: (u32, u32),
    body: [f32; 4],
    /// Where the light comes from.
    light: [f32; 2],
    glow: Option<([f32; 2], f32, f32)>,
    contrast: bool,
}

impl Pane<'_> {
    /// Distance to the edge of all shapes together, the way out, and the tint there.
    fn edge(&self, p: [f32; 2]) -> (f32, [f32; 2], Color) {
        let of = |(s, c): &(Shape, Color)| {
            let (d, out) = s.edge(p);
            (d, out, *c)
        };
        let mut all = self.shapes.iter().map(of);
        let Some(first) = all.next() else { return (1e6, [0.0, 1.0], Color::TRANSPARENT) };
        all.fold(first, |a, b| {
            // A round valley between both, as wide as they reach for each other.
            let near = ((self.fuse - (a.0 - b.0).abs()) / self.fuse).max(0.0);
            let d = a.0.min(b.0) - near * near * self.fuse * 0.25;
            let t = (0.5 + (a.0 - b.0) / (2.0 * self.fuse)).clamp(0.0, 1.0);
            let out = [blend(a.1[0], b.1[0], t), blend(a.1[1], b.1[1], t)];
            let l = out[0].hypot(out[1]).max(1e-3);
            (d, [out[0] / l, out[1] / l], a.2.lerp(b.2, t))
        })
    }

    /// Color of the finish without its patterns.
    fn stuff(&self, tint: Color) -> u32 {
        let tint = if tint.a > 0.0 { tint } else { self.m.tint };
        mix(self.cover.0, pixel::color(tint.alpha(1.0), 1.0), whole(tint.a))
    }

    /// Color of the finish at a pixel. `c` is the one without patterns.
    fn finish(&self, c: u32, x: i32, y: i32) -> u32 {
        let f = &self.m.finish;
        let mut c = c;
        if f.rainbow > 0.0 {
            let turn = (x + y * 2) as f32 * 0.0035 + self.light[0] * 0.2;
            let hue = Color::from_hsv(turn.rem_euclid(1.0), 0.45, blend(1.0, 0.55, self.g.darkness));
            c = mix(c, pixel::color(hue, 1.0), whole(blend(0.4, 0.16, self.g.darkness) * f.rainbow));
        }
        if f.weave > 0.0 {
            let size = (f.weave_size.max(1.0)) as i32;
            let up = (x.div_euclid(size) + y.div_euclid(size)) & 1 == 0;
            let thread = if up { 0xffff_ffff } else { 0xff00_0000 };
            c = mix(c, thread, whole(f.weave * 0.35));
        }
        if f.gloss > 0.0 {
            // The sky, in the upper half of a smooth coat.
            let t = (y as f32 + 0.5 - self.body[1]) / (self.body[3] - self.body[1]).max(1.0);
            let sky = (1.0 - t * 2.0).clamp(0.0, 1.0);
            c = mix(c, 0xffff_ffff, whole(f.gloss * blend(0.35, 0.14, self.g.darkness) * sky));
        }
        c
    }

    fn has_pattern(&self) -> bool {
        let f = &self.m.finish;
        self.cover.1 > 0 && (f.rainbow > 0.0 || f.weave > 0.0 || f.gloss > 0.0)
    }

    fn glowing(&self, x: i32, y: i32, c: u32) -> u32 {
        let Some((at, strength, far)) = self.glow else { return c };
        let d = (x as f32 + 0.5 - at[0]).hypot(y as f32 + 0.5 - at[1]) / far;
        let t = (1.0 - d).max(0.0);
        mix(c, 0xffff_ffff, whole(strength * t * t * 0.5))
    }

    /// Colors of the wide middle, from `x` on.
    fn middle(&self, tone: &Tone, stuff: u32, x: i32, y: i32, to: &mut [u32]) {
        if let Some(soft) = &self.soft {
            soft.row(x, y, to);
            // Neighbors mostly look the same.
            let (mut was, mut is) = (to[0], tone.of(to[0]));
            for p in &mut *to {
                if *p != was {
                    (was, is) = (*p, tone.of(*p));
                }
                *p = is;
            }
        }
        match (self.has_pattern(), self.cover) {
            (_, (_, 0)) => {}
            (false, (_, 256)) => to.fill(stuff),
            (false, (_, k)) => to.iter_mut().for_each(|p| *p = mix(*p, stuff, k)),
            (true, (_, k)) => to.iter_mut().zip(x..).for_each(|(p, x)| *p = mix(*p, self.finish(stuff, x, y), k)),
        }
        if self.glow.is_some() {
            to.iter_mut().zip(x..).for_each(|(p, x)| *p = self.glowing(x, y, *p));
        }
    }

    /// How far inside the edge still changes the color.
    fn margin(&self) -> f32 {
        let m = &self.m;
        let mut most = m.rim_width.max(1.0) * 2.0;
        if self.soft.is_some() {
            most = most.max(m.depth).max(m.outer_depth);
            if m.pinch != 0.0 {
                most = most.max(m.depth + m.pinch_width);
            }
        }
        if m.finish.bevel > 0.0 {
            most = most.max(m.finish.bevel_width);
        }
        most + 1.0
    }

    /// Color of a pixel near the edge.
    fn rim(&self, x: i32, y: i32, (d, out, tint): (f32, [f32; 2], Color)) -> u32 {
        let m = &self.m;
        let p = [x as f32 + 0.5, y as f32 + 0.5];
        let deep = (-d).max(0.0);
        let near = |width: f32| (1.0 - deep / width.max(0.01)).clamp(0.0, 1.0);
        let facing = out[0] * self.light[0] + out[1] * self.light[1];
        let clear = 1.0 - self.cover.1 as f32 / 256.0;
        let mut c = [0.0; 3];
        if let Some(soft) = &self.soft {
            let (bent, ring) = (near(m.depth), near(m.outer_depth));
            let mut by = m.outer_refraction * ring * ring - m.refraction * bent * bent;
            if m.pinch != 0.0 {
                let zone = 1.0 - ((deep - m.depth) / m.pinch_width.max(0.01)).abs().min(1.0);
                by += m.pinch * zone * zone;
            }
            let level = blend(1.0, 0.25, m.sideways * out[1].abs());
            let at = |by: f32| soft.at([p[0] + out[0] * by * level, p[1] + out[1] * by * level]);
            let tone = self.tone.tinted(if tint.a > 0.0 { tint } else { m.tint });
            c = parts(tone.of(at(by)));
            if m.light_spill > 0.0 && bent > 0.0 {
                let light = parts(at(m.depth));
                c = [0, 1, 2].map(|i| (c[i] + light[i] * light[i] * m.light_spill * bent * bent * 0.5).min(1.0));
            }
            let away = m.inner_glow * (-facing).max(0.0) * bent;
            let toward = 1.0 - m.inner_shadow * facing.max(0.0) * bent;
            c = c.map(|v| blend(v, 1.0, away) * toward);
        }
        if self.cover.1 > 0 {
            c = blend3(c, parts(self.finish(self.stuff(tint), x, y)), 1.0 - clear);
            let raised = m.finish.bevel * near(m.finish.bevel_width) * facing;
            c = c.map(|v| if raised > 0.0 { blend(v, 1.0, raised * 0.6) } else { v * (1.0 + raised * 0.45) });
        }
        // A bright line, strongest where the light comes from and where it leaves.
        let line = near(m.rim_width.max(1.0) * 1.6);
        let lit = m.rim_base + (1.0 - m.rim_base) * facing * facing * if facing > 0.0 { 1.0 } else { 0.6 };
        let dark = near(m.rim_width.max(1.0) * 3.0) - line;
        c = c.map(|v| v * (1.0 - m.dark_edge * 0.35 * dark.max(0.0) * clear));
        c = c.map(|v| blend(v, 1.0, m.rim * lit * line * blend(0.25, 0.8, clear)));
        if self.contrast {
            let ink = if self.g.darkness > 0.5 { 1.0 } else { 0.0 };
            c = c.map(|v| blend(v, ink, 0.55 * near(1.5)));
        }
        self.glowing(x, y, solid(c))
    }
}

/// Paints glass over what is already there.
pub fn paint(c: &mut Canvas, g: &Glass, l: &Limits, look: &Look, k: f32, corners: &mut Corners) {
    let presence = g.presence.clamp(0.0, 1.0);
    let fade = times(l.fade, (presence * 255.0 + 0.5) as u32);
    let m = in_pixels(g, k);
    let mut shapes: Vec<_> = g.shapes.iter().map(|(o, c)| (Shape::new(o, k), *c)).filter(|(s, _)| !s.is_empty()).collect();
    if fade == 0 || shapes.is_empty() {
        return;
    }
    shapes.iter_mut().for_each(|(s, _)| s.prepare(corners));
    let body = g.body();
    let area = Area::around(body, k).grow(if shapes.len() > 1 { (0.3 * g.fuse * k) as i32 + 1 } else { 0 });
    let clip = l.clip.intersect(&area);
    let f = &m.finish;
    let soft = (!f.is_opaque() && !clip.is_empty()).then(|| Soft::new(c, &clip.grow(sight(&m) - blur::sight(m.blur)), m.blur));
    let angle = look.light_angle + g.highlight_angle;
    let pane = Pane {
        g,
        fuse: (g.fuse * k).max(0.01),
        tone: Tone::new(&m, g, look),
        soft,
        cover: (pixel::color(f.color(g.darkness).alpha(1.0), 1.0), whole(if f.is_opaque() { 1.0 } else { f.cover })),
        body: [body.min.x, body.min.y, body.max.x, body.max.y].map(|v| v * k),
        light: [angle.sin(), -angle.cos()],
        glow: g.glow.filter(|(_, s)| *s > 0.0).map(|(at, s)| ([at.x * k, at.y * k], s, (body.width().max(body.height()) * 0.75).clamp(30.0, 160.0) * k)),
        contrast: look.increase_contrast,
        shapes,
        m,
    };
    let m = &pane.m;
    if m.shadow > 0.0 {
        // Below glass there is none: what is behind it would look dirty.
        let holes = g.shapes.iter().map(|(o, _)| Cut::new(&alovira_core::paint::Mask { outline: *o, feather: Default::default(), outside: true }, k, corners));
        let holes: Vec<Cut> = l.cuts.iter().cloned().chain(holes).collect();
        let strength = m.shadow * (1.0 + 0.6 * g.shadow_boost) * fade as f32 / 255.0;
        for (s, tint) in &pane.shapes {
            let own = if tint.a > 0.0 { *tint } else { m.tint };
            let ink = Color::BLACK.lerp(own.alpha(1.0), 0.4 * m.shadow_tint * own.a);
            let limits = Limits { clip: l.clip, cuts: &holes, fade: 255 };
            shadow::paint(c, &limits, &s.moved_down(m.shadow_offset), m.shadow_radius * 0.5, ink.alpha(strength.min(1.0)), Some(s));
        }
    }
    if clip.is_empty() {
        return;
    }
    let limits = Limits { clip, cuts: l.cuts, fade };
    let mut colors = vec![0u32; clip.width()];
    let margin = pane.margin();
    if let [(shape, tint)] = &pane.shapes[..]
        && shape.is_upright()
    {
        let tone = pane.tone.tinted(if tint.a > 0.0 { *tint } else { m.tint });
        let stuff = pane.stuff(*tint);
        let mut inner = shape.inset(margin);
        inner.prepare(corners);
        let mut covers = vec![0u8; clip.width()];
        for y in clip.y0..clip.y1 {
            let row = shape.row(y);
            let (x0, x1) = (row.x0.max(clip.x0), row.x1.min(clip.x1));
            if x0 >= x1 {
                continue;
            }
            let flat = inner.row(y);
            let (a, b) = if flat.level == 255 { flat.even() } else { (x1, x1) };
            let (a, b) = (a.clamp(x0, x1), b.clamp(x0, x1));
            for x in (x0..a).chain(b.max(a)..x1) {
                let i = (x - clip.x0) as usize;
                covers[i] = row.at(x);
                if covers[i] > 0 {
                    let (d, out) = shape.edge([x as f32 + 0.5, y as f32 + 0.5]);
                    colors[i] = pane.rim(x, y, (d, out, *tint));
                }
            }
            let at = |x: i32| (x - clip.x0) as usize;
            if a < b {
                pane.middle(&tone, stuff, a, y, &mut colors[at(a)..at(b)]);
                covers[at(a)..at(b)].fill(255);
            }
            c.put(&limits, y, (x0, x1), Cover::Each(&covers[at(x0)..at(x1)]), Source::Row(&colors[at(x0)..at(x1)]));
        }
        return;
    }
    let mut covers = vec![0u8; clip.width()];
    for y in clip.y0..clip.y1 {
        covers.fill(0);
        let mut x = clip.x0;
        while x < clip.x1 {
            let e = pane.edge([x as f32 + 0.5, y as f32 + 0.5]);
            if e.0 > 1.5 {
                x += ((e.0 * 0.5) as i32).max(1);
                continue;
            }
            let i = (x - clip.x0) as usize;
            covers[i] = coverage(e.0);
            colors[i] = if covers[i] == 0 { 0 } else { pane.rim(x, y, e) };
            x += 1;
        }
        c.put(&limits, y, (clip.x0, clip.x1), Cover::Each(&covers), Source::Row(&colors));
    }
}

/// Softens what was painted before inside of a shape.
pub fn soften(c: &mut Canvas, l: &Limits, s: &Shape, sigma: f32, amount: f32) {
    let soft = Soft::new(c, &l.clip, sigma);
    let mut colors = vec![0; l.clip.width()];
    let limits = Limits { fade: times(l.fade, (amount.clamp(0.0, 1.0) * 255.0 + 0.5) as u32), ..*l };
    let mut covers = vec![0u8; l.clip.width()];
    for y in l.clip.y0..l.clip.y1 {
        let row = s.row(y);
        for (x, v) in (l.clip.x0..).zip(&mut covers) {
            *v = if s.is_upright() { row.at(x) } else { coverage(s.edge([x as f32 + 0.5, y as f32 + 0.5]).0) };
        }
        soft.row(l.clip.x0, y, &mut colors);
        c.put(&limits, y, (l.clip.x0, l.clip.x1), Cover::Each(&covers), Source::Row(&colors));
    }
}
