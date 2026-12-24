//! Where the pages lie: one below the other, in a sheet that scrolls.

use std::ops::Range;

use alovira::{Rect, Vec2, rect, vec2};

/// Around and between the pages.
pub const GAP: f32 = 12.0;
/// Room below the last page, for the tools.
pub const TOOLS: f32 = 76.0;
/// Points of the window for one of a page in its own size: 96 to an inch against 72.
pub const OWN: f32 = 96.0 / 72.0;
const SMALLEST: f32 = 0.1 * OWN;
const LARGEST: f32 = 16.0 * OWN;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Zoom {
    /// The widest page is as wide as the window.
    #[default]
    Width,
    /// A whole page is seen.
    Page,
    /// So many points of the window for one of a page.
    Own(f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub scale: f32,
    /// Of the window.
    view: Vec2,
    /// Of the sheet. At least as wide as the window.
    pub size: Vec2,
    places: Vec<Rect>,
}

impl Layout {
    pub fn new(pages: &[(f32, f32)], zoom: Zoom, view: Vec2) -> Self {
        let widest = pages.iter().fold(1.0, |m: f32, p| m.max(p.0));
        let highest = pages.iter().fold(1.0, |m: f32, p| m.max(p.1));
        let by_width = (view.x - 2.0 * GAP) / widest;
        let scale = match zoom {
            Zoom::Width => by_width,
            Zoom::Page => by_width.min((view.y - GAP - TOOLS) / highest),
            Zoom::Own(scale) => scale,
        };
        let scale = scale.clamp(SMALLEST, LARGEST);
        let width = view.x.max(widest * scale + 2.0 * GAP);
        let mut y = GAP;
        let places = pages.iter().map(|p| {
            let place = rect(0.5 * (width - p.0 * scale), y, p.0 * scale, p.1 * scale);
            y += p.1 * scale + GAP;
            place
        });
        let places = places.collect();
        Self { scale, view, size: vec2(width, y - GAP + TOOLS), places }
    }

    pub fn place(&self, page: usize) -> Rect {
        self.places.get(page).copied().unwrap_or_default()
    }

    /// How far it can be scrolled.
    pub fn hold(&self, offset: Vec2) -> Vec2 {
        offset.min(self.size - self.view).max(Vec2::ZERO)
    }

    /// The page at this height, or the one below when there is none.
    fn at(&self, y: f32) -> usize {
        self.places.partition_point(|p| p.max.y < y).min(self.places.len().saturating_sub(1))
    }

    /// Pages of which something is in the window.
    pub fn seen(&self, offset: Vec2) -> Range<usize> {
        let end = self.places.partition_point(|p| p.min.y < offset.y + self.view.y);
        self.at(offset.y).min(end)..end
    }

    /// The page that somebody reads: what is a little above the middle of the window.
    pub fn read(&self, offset: Vec2) -> usize {
        self.at(offset.y + 0.4 * self.view.y)
    }

    /// Where to scroll to for the start of a page. Sideways nothing changes.
    pub fn start(&self, page: usize, offset: Vec2) -> Vec2 {
        self.hold(vec2(offset.x, self.place(page).min.y - GAP))
    }

    /// Where to scroll to in `self`, so that what was at `at` in the window before stays there.
    pub fn follow(&self, old: &Self, offset: Vec2, at: Vec2) -> Vec2 {
        if old.places.len() != self.places.len() || old.places.is_empty() {
            return Vec2::ZERO;
        }
        let point = offset + at;
        let page = old.at(point.y);
        let (was, is) = (old.place(page), self.place(page));
        // The spaces between the pages do not grow, so what counts is the place on the page.
        let to = is.min + (point - was.min) * (self.scale / old.scale);
        self.hold(to - at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: (f32, f32) = (600.0, 800.0);
    const VIEW: Vec2 = vec2(624.0, 500.0);

    #[test]
    fn pages_fit_the_window() {
        let l = Layout::new(&[A4, (300.0, 400.0)], Zoom::Width, VIEW);
        assert_eq!(l.scale, 1.0);
        assert_eq!(l.place(0), rect(12.0, 12.0, 600.0, 800.0));
        assert_eq!(l.place(1), rect(162.0, 824.0, 300.0, 400.0), "in the middle");
        assert_eq!(l.size, vec2(624.0, 1224.0 + TOOLS));
        let l = Layout::new(&[A4], Zoom::Page, VIEW);
        assert!(l.place(0).max.y <= VIEW.y - TOOLS + 0.01);
        assert_eq!(l.size.x, VIEW.x);
        // A window that has no room at all.
        assert!(Layout::new(&[A4], Zoom::Page, vec2(5.0, 5.0)).scale > 0.0);
        assert_eq!(Layout::new(&[A4], Zoom::Own(1e9), VIEW).scale, LARGEST);
    }

    #[test]
    fn which_pages_are_seen() {
        let l = Layout::new(&[A4; 5], Zoom::Width, VIEW);
        assert_eq!(l.seen(Vec2::ZERO), 0..1);
        assert_eq!(l.seen(vec2(0.0, 700.0)), 0..2);
        assert_eq!(l.seen(vec2(0.0, 1e6)).end, 5);
        assert_eq!([l.read(Vec2::ZERO), l.read(vec2(0.0, 700.0)), l.read(vec2(0.0, 1e6))], [0, 1, 4]);
        for i in 0..5 {
            assert_eq!(l.read(l.start(i, Vec2::ZERO)), i);
        }
        let none = Layout::new(&[], Zoom::Width, VIEW);
        assert_eq!((none.seen(Vec2::ZERO), none.read(Vec2::ZERO)), (0..0, 0));
    }

    #[test]
    fn what_is_below_the_pointer_stays_there() {
        let (small, large) = (Layout::new(&[A4; 5], Zoom::Width, VIEW), Layout::new(&[A4; 5], Zoom::Own(3.0), VIEW));
        let (offset, at) = (vec2(0.0, 1900.0), vec2(300.0, 200.0));
        let on_page = |l: &Layout, offset: Vec2| (offset + at - l.place(2).min) * (1.0 / l.scale);
        let after = large.follow(&small, offset, at);
        assert!(on_page(&small, offset).distance(on_page(&large, after)) < 0.01);
        let back = small.follow(&large, after, at);
        assert!(back.distance(offset) < 0.01);
        // Another document begins at its start.
        assert_eq!(Layout::new(&[A4], Zoom::Width, VIEW).follow(&small, offset, at), Vec2::ZERO);
    }

    #[test]
    fn it_cannot_be_scrolled_out_of_the_window() {
        let l = Layout::new(&[A4], Zoom::Width, VIEW);
        assert_eq!(l.hold(vec2(-5.0, -5.0)), Vec2::ZERO);
        assert_eq!(l.hold(vec2(99.0, 1e9)), vec2(0.0, l.size.y - VIEW.y));
        assert_eq!(Layout::new(&[(9.0, 9.0)], Zoom::Page, VIEW).hold(vec2(9.0, 9.0)), Vec2::ZERO);
    }

    #[test]
    fn thousands_of_pages() {
        let l = Layout::new(&vec![A4; 20_000], Zoom::Width, VIEW);
        for i in [0, 9_999, 19_999] {
            assert_eq!(l.read(l.start(i, Vec2::ZERO)), i);
        }
    }
}
