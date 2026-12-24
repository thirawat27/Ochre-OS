//! Which part of the drawing is in the window.

use alovira::{Rect, Vec2, vec2};

/// How often a unit of the drawing fits into a point of the window.
const SMALLEST: f32 = 0.01;
const LARGEST: f32 = 256.0;

/// `None` shows all of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View(Option<(f32, Vec2)>);

impl View {
    /// The scale at which all of it is seen. Unlike photos, small drawings grow.
    pub fn fit(size: Vec2, room: Rect) -> f32 {
        (room.width() / size.x).min(room.height() / size.y).clamp(0.0001, LARGEST)
    }

    pub fn is_fit(&self) -> bool {
        self.0.is_none()
    }

    pub fn scale(&self, size: Vec2, room: Rect) -> f32 {
        self.0.map_or_else(|| Self::fit(size, room), |v| v.0)
    }

    /// Where all of it lies, in points of the window.
    pub fn place(&self, size: Vec2, room: Rect) -> Rect {
        let moved = self.0.map_or(Vec2::ZERO, |v| v.1);
        Rect::from_center_size(room.center() + moved, size * self.scale(size, room))
    }

    /// Changes the scale, and keeps what is at `at` in its place.
    pub fn zoom_to(&mut self, scale: f32, at: Vec2, size: Vec2, room: Rect) {
        let (old, fit) = (self.scale(size, room), Self::fit(size, room));
        let new = scale.clamp(SMALLEST.min(fit), LARGEST);
        let from = at - room.center();
        let moved = self.0.map_or(Vec2::ZERO, |v| v.1);
        self.0 = Some((new, from - (from - moved) * (new / old)));
        self.hold(size, room);
    }

    pub fn move_by(&mut self, by: Vec2, size: Vec2, room: Rect) {
        let moved = self.0.map_or(Vec2::ZERO, |v| v.1);
        self.0 = Some((self.scale(size, room), moved + by));
        self.hold(size, room);
    }

    /// The drawing cannot be lost outside of the window.
    fn hold(&mut self, size: Vec2, room: Rect) {
        if let Some((scale, moved)) = &mut self.0 {
            let most = vec2(0.5 * (size.x * *scale - room.width()).max(0.0), 0.5 * (size.y * *scale - room.height()).max(0.0));
            *moved = moved.max(-most).min(most);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alovira::rect;

    const ROOM: Rect = rect(0.0, 0.0, 100.0, 100.0);

    #[test]
    fn all_of_it_is_seen_first() {
        assert_eq!(View::default().place(vec2(10.0, 20.0), ROOM), rect(25.0, 0.0, 50.0, 100.0));
        assert_eq!(View::default().place(vec2(400.0, 200.0), ROOM), rect(0.0, 25.0, 100.0, 50.0));
    }

    #[test]
    fn zooming_keeps_the_place_under_the_pointer() {
        let (size, at) = (vec2(100.0, 100.0), vec2(20.0, 70.0));
        let mut v = View::default();
        v.zoom_to(4.0, at, size, ROOM);
        let p = v.place(size, ROOM);
        assert_eq!((at - p.min) * (1.0 / 4.0), vec2(20.0, 70.0));
        v.zoom_to(1e9, at, size, ROOM);
        assert_eq!(v.scale(size, ROOM), LARGEST);
    }

    #[test]
    fn it_cannot_be_moved_out_of_the_window() {
        let size = vec2(100.0, 100.0);
        let mut v = View::default();
        v.zoom_to(2.0, ROOM.center(), size, ROOM);
        v.move_by(vec2(1e6, -1e6), size, ROOM);
        assert_eq!(v.place(size, ROOM), rect(0.0, -100.0, 200.0, 200.0));
    }
}
