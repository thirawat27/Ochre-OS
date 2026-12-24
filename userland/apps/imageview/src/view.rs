//! Where the picture lies in the window.

use alovira::{Rect, Vec2, vec2};

/// Sizes that the picture can be shown in, as parts of its own.
const SMALLEST: f32 = 0.05;
const LARGEST: f32 = 16.0;

/// How large the picture is shown, and how far it was moved from the middle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    /// `None` shows all of it.
    zoom: Option<f32>,
    moved: Vec2,
}

impl View {
    /// The size at which all of a picture is seen. Small ones do not grow.
    pub fn fit(size: Vec2, area: Rect) -> f32 {
        (area.width() / size.x.max(1.0)).min(area.height() / size.y.max(1.0)).clamp(0.001, 1.0)
    }

    pub fn is_fit(&self) -> bool {
        self.zoom.is_none()
    }

    pub fn scale(&self, size: Vec2, area: Rect) -> f32 {
        self.zoom.unwrap_or_else(|| Self::fit(size, area))
    }

    pub fn place(&self, size: Vec2, area: Rect) -> Rect {
        Rect::from_center_size(area.center() + self.moved, (size * self.scale(size, area)).max(Vec2::splat(1.0)))
    }

    /// Changes the size, and keeps what is at `at` in its place.
    pub fn zoom_to(&mut self, scale: f32, at: Vec2, size: Vec2, area: Rect) {
        let (old, fit) = (self.scale(size, area), Self::fit(size, area));
        // The whole of a very large picture is smaller than the usual limit.
        let new = scale.clamp(SMALLEST.min(fit), LARGEST);
        if (new / fit - 1.0).abs() < 0.01 {
            *self = Self::default();
            return;
        }
        let from = at - area.center();
        self.moved = from - (from - self.moved) * (new / old);
        self.zoom = Some(new);
        self.hold(size, area);
    }

    pub fn move_by(&mut self, by: Vec2, size: Vec2, area: Rect) {
        self.moved += by;
        self.hold(size, area);
    }

    /// The picture cannot be lost outside of the window.
    fn hold(&mut self, size: Vec2, area: Rect) {
        let shown = size * self.scale(size, area);
        let most = vec2(0.5 * (shown.x - area.width()).max(0.0), 0.5 * (shown.y - area.height()).max(0.0));
        self.moved = self.moved.max(-most).min(most);
    }
}

/// Four bytes a pixel, turned clockwise.
pub fn turned(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut out = Vec::with_capacity(rgba.len());
    for x in 0..w {
        for y in (0..h).rev() {
            out.extend_from_slice(&rgba[4 * (y * w + x)..][..4]);
        }
    }
    out
}

/// The place `by` steps on in a list that has no end.
pub fn step(now: usize, by: isize, len: usize) -> usize {
    if len == 0 { 0 } else { (now as isize + by).rem_euclid(len as isize) as usize }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alovira::rect;

    const AREA: Rect = rect(0.0, 0.0, 100.0, 100.0);

    #[test]
    fn small_pictures_do_not_grow_and_large_ones_fit() {
        assert_eq!(View::default().place(vec2(10.0, 20.0), AREA), rect(45.0, 40.0, 10.0, 20.0));
        assert_eq!(View::default().place(vec2(400.0, 200.0), AREA), rect(0.0, 25.0, 100.0, 50.0));
    }

    #[test]
    fn what_is_below_the_pointer_stays_there() {
        let (size, at) = (vec2(400.0, 400.0), vec2(20.0, 70.0));
        let mut v = View::default();
        let part = |v: &View| (at - v.place(size, AREA).min) / v.scale(size, AREA);
        let before = part(&v);
        v.zoom_to(2.0, at, size, AREA);
        assert!(part(&v).distance(before) < 0.01);
        v.zoom_to(0.25, at, size, AREA);
        assert!(v.is_fit(), "back at the whole picture");
    }

    #[test]
    fn a_picture_stays_in_sight() {
        let mut v = View::default();
        v.zoom_to(1.0, AREA.center(), vec2(200.0, 50.0), AREA);
        v.move_by(vec2(-900.0, 900.0), vec2(200.0, 50.0), AREA);
        assert_eq!(v.place(vec2(200.0, 50.0), AREA), rect(-100.0, 25.0, 200.0, 50.0));
        v.zoom_to(1e9, AREA.center(), vec2(200.0, 50.0), AREA);
        assert_eq!(v.scale(vec2(200.0, 50.0), AREA), LARGEST);
    }

    #[test]
    fn turning_four_times_changes_nothing() {
        let one: Vec<u8> = (0..24).collect();
        let t = turned(3, 2, &one);
        assert_eq!(t[..8], [12, 13, 14, 15, 0, 1, 2, 3], "the lower left corner comes first");
        let back = turned(2, 3, &turned(3, 2, &turned(2, 3, &t)));
        assert_eq!(back, one);
    }

    #[test]
    fn the_list_has_no_end() {
        assert_eq!([step(0, -1, 3), step(2, 1, 3), step(5, 1, 0)], [2, 0, 0]);
    }
}
