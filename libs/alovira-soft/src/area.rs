//! Whole-pixel rectangles.

use alovira_core::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub const EMPTY: Self = Self::new(0, 0, 0, 0);

    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// All pixels a rectangle in points touches.
    pub fn around(r: Rect, scale: f32) -> Self {
        // Numbers that are not finite become 0 or the end of the range, which later cuts handle.
        let far = |v: f32| v.clamp(-1e6, 1e6);
        Self::new(
            far(r.min.x * scale).floor() as i32,
            far(r.min.y * scale).floor() as i32,
            far(r.max.x * scale).ceil() as i32,
            far(r.max.y * scale).ceil() as i32,
        )
    }

    /// The pixels whose middle is in a rectangle in points.
    pub fn within(r: Rect, scale: f32) -> Self {
        let near = |v: f32| (v * scale).clamp(-1e6, 1e6).round() as i32;
        Self::new(near(r.min.x), near(r.min.y), near(r.max.x), near(r.max.y))
    }

    pub const fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    pub const fn width(&self) -> usize {
        if self.x1 > self.x0 { (self.x1 - self.x0) as usize } else { 0 }
    }

    pub const fn height(&self) -> usize {
        if self.y1 > self.y0 { (self.y1 - self.y0) as usize } else { 0 }
    }

    const fn pixels(&self) -> usize {
        self.width() * self.height()
    }

    pub fn intersect(&self, o: &Self) -> Self {
        Self::new(self.x0.max(o.x0), self.y0.max(o.y0), self.x1.min(o.x1), self.y1.min(o.y1))
    }

    pub fn union(&self, o: &Self) -> Self {
        match (self.is_empty(), o.is_empty()) {
            (true, _) => *o,
            (_, true) => *self,
            _ => Self::new(self.x0.min(o.x0), self.y0.min(o.y0), self.x1.max(o.x1), self.y1.max(o.y1)),
        }
    }

    pub const fn grow(&self, by: i32) -> Self {
        Self::new(self.x0 - by, self.y0 - by, self.x1 + by, self.y1 + by)
    }

    pub fn touches(&self, o: &Self) -> bool {
        !self.intersect(o).is_empty()
    }

    pub fn contains(&self, o: &Self) -> bool {
        o.is_empty() || (self.x0 <= o.x0 && self.y0 <= o.y0 && self.x1 >= o.x1 && self.y1 >= o.y1)
    }
}

/// A few rectangles that together cover what has to be painted.
#[derive(Default)]
pub struct Areas(pub Vec<Area>);

impl Areas {
    const MOST: usize = 8;

    pub fn add(&mut self, a: Area) {
        if a.is_empty() {
            return;
        }
        let mut a = a;
        // What overlaps or lies close by is painted at once, which may bring it close to more.
        while let Some(i) = self.0.iter().position(|b| {
            let both = a.union(b).pixels();
            both <= (a.pixels() + b.pixels()) * 5 / 4 || a.touches(b)
        }) {
            a = a.union(&self.0.swap_remove(i));
        }
        self.0.push(a);
        if self.0.len() > Self::MOST {
            let all = self.0.drain(..).fold(Area::EMPTY, |all, a| all.union(&a));
            self.0.push(all);
        }
    }

    pub fn touch(&self, a: &Area) -> bool {
        self.0.iter().any(|b| b.touches(a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbors_become_one_and_distant_ones_stay_apart() {
        let mut all = Areas::default();
        all.add(Area::new(0, 0, 10, 10));
        all.add(Area::new(10, 0, 20, 10));
        all.add(Area::new(500, 500, 510, 510));
        all.add(Area::EMPTY);
        assert_eq!(all.0, [Area::new(0, 0, 20, 10), Area::new(500, 500, 510, 510)]);
        all.add(Area::new(5, 5, 505, 505));
        assert_eq!(all.0, [Area::new(0, 0, 510, 510)]);
    }

    #[test]
    fn odd_rectangles_are_no_problem() {
        let odd = Rect { min: alovira_core::vec2(f32::NAN, -1e30), max: alovira_core::vec2(f32::INFINITY, 1.0) };
        assert_eq!(Area::around(odd, 1.0), Area::new(0, -1_000_000, 1_000_000, 1));
        assert_eq!(Area::new(5, 0, 1, 9).width(), 0);
    }
}
