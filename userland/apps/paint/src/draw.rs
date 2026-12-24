//! The picture, and everything that changes its pixels.

/// Largest side of a picture.
pub const MOST: i32 = 4096;

/// A part of the picture, from the first to behind the last pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Part {
    /// Between two points, with both.
    pub fn around(a: (i32, i32), b: (i32, i32)) -> Self {
        Self { x0: a.0.min(b.0), y0: a.1.min(b.1), x1: a.0.max(b.0) + 1, y1: a.1.max(b.1) + 1 }
    }

    pub fn width(&self) -> i32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> i32 {
        self.y1 - self.y0
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    pub fn grow(self, by: i32) -> Self {
        Self { x0: self.x0 - by, y0: self.y0 - by, x1: self.x1 + by, y1: self.y1 + by }
    }

    pub fn and(self, o: Self) -> Self {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return self;
        }
        Self { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x0..self.x1).contains(&x) && (self.y0..self.y1).contains(&y)
    }
}

/// Opaque pixels, `0xRRGGBB`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

/// `over` on top of `under`, as strong as `k` from 0 to 1.
pub fn mix(under: u32, over: u32, k: f32) -> u32 {
    let k = (k.clamp(0.0, 1.0) * 256.0) as u32;
    let part = |shift: u32| (((under >> shift & 255) * (256 - k) + (over >> shift & 255) * k) >> 8) << shift;
    part(16) | part(8) | part(0)
}

impl Image {
    pub fn new(w: i32, h: i32, color: u32) -> Self {
        let (w, h) = (w.clamp(1, MOST), h.clamp(1, MOST));
        Self { w, h, px: vec![color; (w * h) as usize] }
    }

    pub fn all(&self) -> Part {
        Part { x0: 0, y0: 0, x1: self.w, y1: self.h }
    }

    /// The part of a part that is inside of the picture.
    pub fn inside(&self, p: Part) -> Part {
        Part { x0: p.x0.clamp(0, self.w), y0: p.y0.clamp(0, self.h), x1: p.x1.clamp(0, self.w), y1: p.y1.clamp(0, self.h) }
    }

    pub fn at(&self, x: i32, y: i32) -> Option<u32> {
        self.all().contains(x, y).then(|| self.px[(y * self.w + x) as usize])
    }

    /// Runs over a part, and tells which part changed.
    fn change(&mut self, p: Part, mut f: impl FnMut(i32, i32, usize, u32) -> u32) -> Part {
        let p = self.inside(p);
        for y in p.y0..p.y1 {
            for x in p.x0..p.x1 {
                let i = (y * self.w + x) as usize;
                self.px[i] = f(x, y, i, self.px[i]);
            }
        }
        p
    }

    pub fn fill(&mut self, p: Part, color: u32) -> Part {
        self.change(p, |_, _, _, _| color)
    }

    /// A copy of a part. What is outside of the picture has the color.
    pub fn cut(&self, p: Part, color: u32) -> Self {
        let mut out = Self::new(p.width(), p.height(), color);
        out.put(self, -p.x0, -p.y0);
        out
    }

    pub fn put(&mut self, from: &Self, x0: i32, y0: i32) -> Part {
        let place = Part { x0, y0, x1: x0 + from.w, y1: y0 + from.h };
        self.change(place, |x, y, _, _| from.px[((y - y0) * from.w + x - x0) as usize])
    }

    /// Takes a part of another picture of the same size.
    pub fn restore(&mut self, from: &Self, p: Part) -> Part {
        self.change(p, |_, _, i, _| from.px[i])
    }

    /// Fills everything of one color that hangs together.
    pub fn flood(&mut self, x: i32, y: i32, color: u32) -> Part {
        let Some(old) = self.at(x, y).filter(|c| *c != color) else { return Part::default() };
        let mut touched = Part::default();
        let mut filled = vec![false; self.px.len()];
        let mut todo = vec![(x, y)];
        while let Some((x, y)) = todo.pop() {
            if self.at(x, y) != Some(old) {
                continue;
            }
            let row = (y * self.w) as usize;
            let (mut a, mut b) = (x, x);
            while a > 0 && self.px[row + a as usize - 1] == old {
                a -= 1;
            }
            while b + 1 < self.w && self.px[row + b as usize + 1] == old {
                b += 1;
            }
            self.px[row + a as usize..=row + b as usize].fill(color);
            filled[row + a as usize..=row + b as usize].fill(true);
            touched = touched.and(Part::around((a, y), (b, y)));
            for next in [y - 1, y + 1] {
                // One start for each piece of the next line.
                let mut before = false;
                for x in a..=b {
                    let here = self.at(x, next) == Some(old);
                    if here && !before {
                        todo.push((x, next));
                    }
                    before = here;
                }
            }
        }
        self.soften(&filled, touched, old, color)
    }

    /// Soft edges around what was filled still have a part of the old color, which would be seen
    /// as a bright or dark line. It becomes the new color.
    fn soften(&mut self, filled: &[bool], area: Part, old: u32, color: u32) -> Part {
        let area = self.inside(area.grow(1));
        const AROUND: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];
        let mut edges = Vec::new();
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                let i = (y * self.w + x) as usize;
                let near = |dx: i32, dy: i32| self.at(x + dx, y + dy).is_some() && filled[((y + dy) * self.w + x + dx) as usize];
                let Some((dx, dy)) = AROUND.into_iter().find(|d| !filled[i] && near(d.0, d.1)) else { continue };
                // What the edge belongs to is on the other side.
                let other = [1, 2].into_iter().filter_map(|n| self.at(x - n * dx, y - n * dy)).max_by_key(|c| apart(*c, old));
                if let Some(k) = other.and_then(|o| share(old, o, self.px[i])) {
                    edges.push((i, mix(color, other.unwrap_or(old), k)));
                }
            }
        }
        for (i, c) in edges {
            self.px[i] = c;
        }
        area
    }
}

fn parts(c: u32) -> [i32; 3] {
    [16, 8, 0].map(|s| (c >> s & 255) as i32)
}

fn apart(a: u32, b: u32) -> i32 {
    parts(a).iter().zip(parts(b)).map(|(a, b)| (a - b) * (a - b)).sum()
}

/// How much of `b` is in `c`, if that is a mix of `a` and `b`.
fn share(a: u32, b: u32, c: u32) -> Option<f32> {
    let all = apart(a, b);
    if all == 0 {
        return None;
    }
    let (a3, b3, c3) = (parts(a), parts(b), parts(c));
    let k = (0..3).map(|i| (b3[i] - a3[i]) * (c3[i] - a3[i])).sum::<i32>() as f32 / all as f32;
    ((0.0..1.0).contains(&k) && apart(mix(a, b, k), c) < 100).then_some(k)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tip {
    /// Hard edges.
    Pencil,
    /// Soft edges.
    Brush,
    /// A square.
    Eraser,
}

/// A line drawn by hand. It covers each pixel once, so that it does not get darker where its
/// pieces meet.
pub struct Stroke {
    cover: Vec<u8>,
    tip: Tip,
    size: i32,
    color: u32,
}

impl Stroke {
    pub fn new(on: &Image, tip: Tip, size: i32, color: u32) -> Self {
        Self { cover: vec![0; on.px.len()], tip, size, color }
    }

    /// Goes on from `a` to `b`. `before` is the picture without the stroke.
    pub fn line(&mut self, to: &mut Image, before: &Image, a: (i32, i32), b: (i32, i32)) -> Part {
        let half = match self.tip {
            Tip::Pencil => 0.5 * (self.size / 3).max(1) as f32,
            Tip::Brush => 0.5 * self.size as f32,
            Tip::Eraser => self.size as f32,
        };
        let place = Part::around(a, b).grow(half as i32 + 2);
        let (tip, color, cover) = (self.tip, self.color, &mut self.cover);
        to.change(place, |x, y, i, _| {
            let k = match tip {
                Tip::Eraser => f32::from(square(a, b, (x, y), half)),
                _ => half + 0.5 - distance(a, b, (x, y)),
            };
            let k = if tip == Tip::Pencil { f32::from(k >= 0.5) } else { k.clamp(0.0, 1.0) };
            cover[i] = cover[i].max((k * 255.0) as u8);
            mix(before.px[i], color, f32::from(cover[i]) / 255.0)
        })
    }
}

/// How far a point is from a piece of a line.
fn distance(a: (i32, i32), b: (i32, i32), p: (i32, i32)) -> f32 {
    let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
    let (px, py) = ((p.0 - a.0) as f32, (p.1 - a.1) as f32);
    let t = ((px * dx + py * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (px - t * dx).hypot(py - t * dy)
}

/// Whether a square that moves from `a` to `b` touches a point.
fn square(a: (i32, i32), b: (i32, i32), p: (i32, i32), half: f32) -> bool {
    // The times at which the point is inside, for each axis.
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for (a, b, p) in [(a.0, b.0, p.0), (a.1, b.1, p.1)] {
        let (d, p) = ((b - a) as f32, (p - a) as f32 + 0.5);
        if d == 0.0 {
            if p.abs() > half {
                return false;
            }
            continue;
        }
        let (t0, t1) = ((p - half) / d, (p + half) / d);
        from = from.max(t0.min(t1));
        to = to.min(t0.max(t1));
    }
    from <= to
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Line,
    Rectangle,
    Ellipse,
}

/// Where a shape ends when it has to be a square, a circle, or a line in one of eight directions.
pub fn even(shape: Shape, a: (i32, i32), b: (i32, i32)) -> (i32, i32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let d = dx.abs().max(dy.abs());
    if shape == Shape::Line && dx.abs() < dy.abs() / 2 {
        (a.0, b.1)
    } else if shape == Shape::Line && dy.abs() < dx.abs() / 2 {
        (b.0, a.1)
    } else {
        (a.0 + d * dx.signum(), a.1 + d * dy.signum())
    }
}

/// How much of a pixel an ellipse in a part covers.
fn round(p: Part, by: f32, x: i32, y: i32) -> f32 {
    let (rx, ry) = (0.5 * p.width() as f32 - by, 0.5 * p.height() as f32 - by);
    if rx <= 0.0 || ry <= 0.0 {
        return 0.0;
    }
    let dx = x as f32 + 0.5 - 0.5 * (p.x0 + p.x1) as f32;
    let dy = y as f32 + 0.5 - 0.5 * (p.y0 + p.y1) as f32;
    let f = (dx / rx).hypot(dy / ry);
    let slope = (dx / (rx * rx)).hypot(dy / (ry * ry));
    if slope == 0.0 { 1.0 } else { (0.5 - f * (f - 1.0) / slope).clamp(0.0, 1.0) }
}

pub fn shape(to: &mut Image, shape: Shape, a: (i32, i32), b: (i32, i32), size: i32, color: u32, filled: bool) -> Part {
    let p = Part::around(a, b);
    match shape {
        Shape::Line => to.change(p.grow(size / 2 + 2), |x, y, _, old| mix(old, color, 0.5 * size as f32 + 0.5 - distance(a, b, (x, y)))),
        Shape::Rectangle => {
            let hole = if filled { Part::default() } else { p.grow(-size) };
            to.change(p, |x, y, _, old| if hole.contains(x, y) { old } else { color })
        }
        Shape::Ellipse => to.change(p, |x, y, _, old| {
            let hole = if filled { 0.0 } else { round(p, size as f32, x, y) };
            mix(old, color, round(p, 0.0, x, y) - hole)
        }),
    }
}

/// What the user can go back to.
#[derive(Clone)]
pub struct State {
    pub image: Image,
    /// Tells states apart, so that the saved one is known.
    pub number: u64,
}

/// Memory for states, in pixels.
const ROOM: usize = 48 << 20;
const STATES: usize = 60;

#[derive(Default)]
pub struct History {
    back: Vec<State>,
    ahead: Vec<State>,
}

impl History {
    pub fn keep(&mut self, now: State) {
        self.ahead.clear();
        self.back.push(now);
        let size = |s: &[State]| s.iter().map(|s| s.image.px.len()).sum::<usize>();
        while self.back.len() > STATES || (self.back.len() > 1 && size(&self.back) > ROOM) {
            self.back.remove(0);
        }
    }

    /// The state before the change that goes on.
    pub fn last(&self) -> Option<&State> {
        self.back.last()
    }

    pub fn can(&self) -> (bool, bool) {
        (!self.back.is_empty(), !self.ahead.is_empty())
    }

    pub fn go(&mut self, now: &mut State, back: bool) -> bool {
        let (from, to) = if back { (&mut self.back, &mut self.ahead) } else { (&mut self.ahead, &mut self.back) };
        let Some(s) = from.pop() else { return false };
        to.push(std::mem::replace(now, s));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(i: &Image, color: u32) -> usize {
        i.px.iter().filter(|p| **p == color).count()
    }

    #[test]
    fn a_fill_stops_at_a_line_of_another_color() {
        let mut i = Image::new(10, 10, 0xffffff);
        i.fill(Part { x0: 4, y0: 0, x1: 5, y1: 10 }, 0);
        assert_eq!(i.flood(1, 1, 0xff0000), Part { x0: 0, y0: 0, x1: 5, y1: 10 });
        assert_eq!((count(&i, 0xff0000), count(&i, 0xffffff)), (40, 50));
        assert!(i.flood(1, 1, 0xff0000).is_empty() && i.flood(-1, 3, 1).is_empty());
    }

    #[test]
    fn a_fill_goes_around_corners() {
        // A snake through walls with a gap at each end in turn.
        let mut i = Image::new(9, 9, 1);
        for (n, y) in [1, 3, 5, 7].into_iter().enumerate() {
            let x0 = (n % 2) as i32;
            i.fill(Part { x0, y0: y, x1: x0 + 8, y1: y + 1 }, 0);
        }
        i.flood(0, 0, 2);
        assert_eq!(count(&i, 1), 0);
    }

    #[test]
    fn a_filled_circle_has_no_bright_line_inside() {
        let mut i = Image::new(60, 60, 0xffffff);
        shape(&mut i, Shape::Ellipse, (5, 5), (54, 54), 4, 0, false);
        i.flood(30, 30, 0);
        let brightest = (15..45).flat_map(|y| (12..47).map(move |x| (x, y))).filter_map(|(x, y)| i.at(x, y)).map(|c| c & 255).max();
        assert!(brightest < Some(60), "{brightest:?}");
    }

    #[test]
    fn strokes_do_not_get_darker_where_they_meet() {
        let before = Image::new(40, 20, 0xffffff);
        let (mut one, mut two) = (before.clone(), before.clone());
        Stroke::new(&before, Tip::Brush, 6, 0).line(&mut one, &before, (5, 10), (30, 10));
        let mut s = Stroke::new(&before, Tip::Brush, 6, 0);
        for x in 5..30 {
            s.line(&mut two, &before, (x, 10), (x + 1, 10));
        }
        assert_eq!(one, two);
    }

    #[test]
    fn an_eraser_is_a_square_and_a_pencil_has_hard_edges() {
        let before = Image::new(40, 40, 0);
        let mut i = before.clone();
        Stroke::new(&before, Tip::Eraser, 5, 9).line(&mut i, &before, (20, 20), (20, 20));
        assert_eq!(count(&i, 9), 100);
        let mut i = before.clone();
        Stroke::new(&before, Tip::Pencil, 2, 9).line(&mut i, &before, (3, 3), (12, 3));
        assert_eq!((count(&i, 9), count(&i, 0)), (10, 1590));
    }

    #[test]
    fn shapes_are_as_large_as_asked_for() {
        let mut i = Image::new(20, 20, 0);
        shape(&mut i, Shape::Rectangle, (15, 12), (6, 3), 1, 5, false);
        assert_eq!(count(&i, 5), 2 * 10 + 2 * 8);
        shape(&mut i, Shape::Rectangle, (6, 3), (15, 12), 1, 5, true);
        assert_eq!(count(&i, 5), 100);
        let mut i = Image::new(100, 100, 0);
        shape(&mut i, Shape::Ellipse, (10, 10), (89, 89), 4, 5, true);
        let circle = std::f32::consts::PI * 40.0 * 40.0;
        assert!((count(&i, 5) as f32 / circle - 1.0).abs() < 0.06);
        // Far outside of the picture nothing happens.
        shape(&mut i, Shape::Ellipse, (-900, -900), (-800, -800), 64, 5, false);
        shape(&mut i, Shape::Line, (-900, 50), (900, 50), 64, 5, false);
    }

    #[test]
    fn shift_makes_shapes_even() {
        assert_eq!(even(Shape::Rectangle, (0, 0), (10, -4)), (10, -10));
        assert_eq!([even(Shape::Line, (0, 0), (20, 3)), even(Shape::Line, (0, 0), (3, 20)), even(Shape::Line, (0, 0), (20, 16))], [(20, 0), (0, 20), (20, 20)]);
    }

    #[test]
    fn parts_are_cut_and_put() {
        let mut i = Image::new(4, 4, 0);
        i.fill(Part { x0: 1, y0: 1, x1: 3, y1: 3 }, 7);
        let c = i.cut(Part { x0: 2, y0: 2, x1: 6, y1: 6 }, 1);
        assert_eq!((c.w, c.h, count(&c, 7), count(&c, 1)), (4, 4, 1, 12));
        assert_eq!(i.put(&c, 3, 3), Part { x0: 3, y0: 3, x1: 4, y1: 4 });
        assert_eq!(count(&i, 7), 5);
    }

    #[test]
    fn one_can_go_back_and_ahead() {
        let mut h = History::default();
        let mut now = State { image: Image::new(1, 1, 0), number: 0 };
        for n in 1..=100 {
            h.keep(now.clone());
            now.number = n;
        }
        assert!(h.go(&mut now, true) && h.go(&mut now, true));
        assert_eq!((now.number, h.can()), (98, (true, true)));
        assert!(h.go(&mut now, false));
        assert_eq!(now.number, 99);
        h.keep(now.clone());
        assert_eq!(h.can(), (true, false));
        while h.go(&mut now, true) {}
        assert!(now.number > 30, "old states are dropped");
    }
}
