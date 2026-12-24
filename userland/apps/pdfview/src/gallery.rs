//! The pictures of pages that are kept, and which ones are wanted next.

use std::collections::HashMap;

use alovira::{Context, ImageId, Picture, Rect, Vec2, rect, vec2};

use crate::document::Part;

/// Most pixels of pages that are kept while nobody sees them, four bytes each.
const KEEP: usize = 8_000_000;
/// Parts of large pages begin and end at a multiple of this, so that not every step asks for a new one.
const GRID: u32 = 256;

struct Held {
    part: Part,
    /// Nothing if it cannot be drawn.
    image: Option<ImageId>,
    /// When it was needed last.
    used: u64,
}

/// A page in the window.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub page: usize,
    /// In points of the document.
    pub size: (f32, f32),
    /// Where it lies, in points of the window.
    pub place: Rect,
}

/// Every page as a whole, which has a limit of pixels, and what is seen of the pages that need
/// more of them than that.
#[derive(Default)]
pub struct Gallery {
    whole: HashMap<usize, Held>,
    close: HashMap<usize, Held>,
    now: u64,
}

/// The pixels of a page that are in the window, when it is drawn `scale` pixels to a point.
fn visible(s: &Seen, view: Rect, dots: f32, scale: f32) -> Option<[u32; 4]> {
    let seen = s.place.intersect(view);
    if seen.is_empty() {
        return None;
    }
    let side = |from: f32, to: f32, start: f32, size: f32| {
        let most = (size * scale).round().max(1.0);
        let (a, b) = (((from - start) * dots).floor().clamp(0.0, most - 1.0), ((to - start) * dots).ceil().clamp(1.0, most));
        (a as u32, b as u32)
    };
    let (x0, x1) = side(seen.min.x, seen.max.x, s.place.min.x, s.size.0);
    let (y0, y1) = side(seen.min.y, seen.max.y, s.place.min.y, s.size.1);
    (x0 < x1 && y0 < y1).then_some([x0, y0, x1, y1])
}

/// What has to be drawn to show these pixels.
fn close_up(s: &Seen, scale: f32, [x0, y0, x1, y1]: [u32; 4]) -> Part {
    let side = |from: u32, to: u32, size: f32| {
        let from = from / GRID * GRID;
        (from, (to.div_ceil(GRID) * GRID).min((size * scale).round() as u32) - from)
    };
    let ((x, width), (y, height)) = (side(x0, x1, s.size.0), side(y0, y1, s.size.1));
    Part { page: s.page, scale, x, y, width, height }
}

fn holds(p: &Part, scale: f32, [x0, y0, x1, y1]: [u32; 4]) -> bool {
    p.scale == scale && p.x <= x0 && p.y <= y0 && p.x + p.width >= x1 && p.y + p.height >= y1
}

impl Gallery {
    /// The parts that are missing for the pages in the window, and then for those next to them.
    /// `scale` is in pixels for a point of the document, `dots` in pixels for a point of the window.
    pub fn missing(&mut self, seen: &[Seen], near: &[Seen], view: Rect, scale: f32, dots: f32) -> Vec<Part> {
        self.now += 1;
        let mut wanted = Vec::new();
        for s in seen.iter().chain(near) {
            let part = Part::whole(s.page, s.size, scale);
            match self.whole.get_mut(&s.page) {
                Some(h) => {
                    h.used = self.now;
                    if h.part != part {
                        wanted.push(part);
                    }
                }
                None => wanted.push(part),
            }
        }
        let mut close = Vec::new();
        for s in seen {
            let Some(pixels) = visible(s, view, dots, scale).filter(|_| Part::whole(s.page, s.size, scale).scale < scale) else { continue };
            if let Some(h) = self.close.get_mut(&s.page) {
                h.used = self.now;
                if holds(&h.part, scale, pixels) {
                    continue;
                }
            }
            close.push(close_up(s, scale, pixels));
        }
        // First something for every page that is seen, then the sharp parts, then the pages around.
        let rest = wanted.iter().position(|p| !seen.iter().any(|s| s.page == p.page)).unwrap_or(wanted.len());
        wanted.splice(rest..rest, close);
        wanted
    }

    pub fn add(&mut self, ctx: &mut Context, part: Part, picture: Option<Picture>, size: (f32, f32)) {
        let image = picture.and_then(|p| p.upload(ctx));
        // Both kinds are asked for with the same scale, unless the page is too large for that.
        let is_whole = part == Part::whole(part.page, size, part.scale);
        let all = if is_whole { &mut self.whole } else { &mut self.close };
        if let Some(old) = all.insert(part.page, Held { part, image, used: self.now }).and_then(|h| h.image) {
            ctx.remove_image(old);
        }
        let mut free = |h: Held| _ = h.image.map(|i| ctx.remove_image(i));
        let now = self.now;
        self.close.extract_if(|_, h| h.used < now).for_each(|(_, h)| free(h));
        for page in too_many(self.whole.iter().map(|(p, h)| (*p, h.used, h.part.pixels())).collect(), now) {
            if let Some(h) = self.whole.remove(&page) {
                free(h);
            }
        }
    }

    /// The pictures for a page and where they lie, the sharper one last. Nothing before the first
    /// one was drawn, and an error when the page cannot be drawn.
    pub fn pictures(&self, s: &Seen, dots: f32) -> Result<Vec<(Rect, ImageId)>, ()> {
        let mut all = Vec::new();
        for h in [self.whole.get(&s.page), self.close.get(&s.page)].into_iter().flatten() {
            let p = h.part;
            let image = h.image.ok_or(())?;
            // How large a pixel of the picture is in the window: a point of the screen, or
            // something near it until the right picture is there.
            let zoom = s.place.width() / s.size.0 / p.scale;
            let zoom = if (zoom * dots - 1.0).abs() < 1e-3 { 1.0 / dots } else { zoom };
            let at = |x: u32, y: u32| vec2(x as f32, y as f32) * zoom;
            let (from, size): (Vec2, Vec2) = (s.place.min + at(p.x, p.y), at(p.width, p.height));
            all.push((rect(from.x, from.y, size.x, size.y), image));
        }
        Ok(all)
    }

    /// Forgets all of them, for another document.
    pub fn clear(&mut self, ctx: &mut Context) {
        for (_, h) in self.whole.drain().chain(self.close.drain()) {
            _ = h.image.map(|i| ctx.remove_image(i));
        }
    }
}

/// Which pages have to go, from their numbers, when they were needed last, and their pixels.
fn too_many(mut all: Vec<(usize, u64, usize)>, now: u64) -> Vec<usize> {
    all.retain(|p| p.1 < now);
    all.sort_by_key(|p| std::cmp::Reverse(p.1));
    let mut sum = 0;
    let fits = all.iter().take_while(|p| {
        sum += p.2;
        sum <= KEEP
    });
    let fits = fits.count();
    all[fits..].iter().map(|p| p.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: (f32, f32) = (600.0, 800.0);
    const VIEW: Rect = rect(0.0, 0.0, 800.0, 600.0);

    fn seen(page: usize, x: f32, y: f32, scale: f32) -> Seen {
        Seen { page, size: A4, place: rect(x, y, A4.0 * scale, A4.1 * scale) }
    }

    fn put(g: &mut Gallery, part: Part) {
        let all = if (part.x, part.y) == (0, 0) { &mut g.whole } else { &mut g.close };
        all.insert(part.page, Held { part, image: None, used: g.now });
    }

    #[test]
    fn whole_pages_come_first_and_are_asked_for_once() {
        let mut g = Gallery::default();
        let (now, next) = ([seen(1, 100.0, 0.0, 1.0)], [seen(2, 100.0, 812.0, 1.0)]);
        let wanted = g.missing(&now, &next, VIEW, 1.0, 1.0);
        assert_eq!(wanted, [Part::whole(1, A4, 1.0), Part::whole(2, A4, 1.0)]);
        put(&mut g, wanted[0]);
        assert_eq!(g.missing(&now, &next, VIEW, 1.0, 1.0), wanted[1..]);
        // Another size: the old picture stays until the new one is there.
        assert_eq!(g.missing(&now, &[], VIEW, 1.5, 1.0), [Part::whole(1, A4, 1.5)]);
        assert!(g.pictures(&next[0], 1.0).unwrap().is_empty());
        assert!(g.pictures(&now[0], 1.0).is_err(), "it cannot be drawn");
    }

    #[test]
    fn of_large_pages_only_the_visible_part_is_sharp() {
        let mut g = Gallery::default();
        let s = [seen(0, -1000.0, -3000.0, 10.0)];
        let wanted = g.missing(&s, &[], VIEW, 10.0, 1.0);
        assert_eq!(wanted.len(), 2);
        assert!(wanted[0].scale < 10.0 && wanted[0].width > 100);
        let p = wanted[1];
        assert_eq!((p.x, p.y, p.width, p.height), (768, 2816, 1280, 1024));
        put(&mut g, wanted[0]);
        put(&mut g, p);
        // A small step stays in the part, a large one does not.
        assert!(g.missing(&[seen(0, -1010.0, -3100.0, 10.0)], &[], VIEW, 10.0, 1.0).is_empty());
        assert_eq!(g.missing(&[seen(0, -1010.0, -3400.0, 10.0)], &[], VIEW, 10.0, 1.0).len(), 1);
        // At the lower right corner nothing beyond the page is asked for.
        let p = g.missing(&[seen(0, -5500.0, -7900.0, 10.0)], &[], VIEW, 10.0, 1.0)[0];
        assert_eq!((p.x + p.width, p.y + p.height), (6000, 8000));
        // Out of the window.
        assert!(g.missing(&[seen(0, 900.0, 0.0, 10.0)], &[], VIEW, 10.0, 1.0).is_empty());
    }

    #[test]
    fn old_pages_are_forgotten() {
        let page = 2_000_000;
        assert_eq!(too_many((0..9).map(|i| (i, i as u64, page)).collect(), 9), [4, 3, 2, 1, 0]);
        assert!(too_many((0..50).map(|i| (i, 9, page)).collect(), 9).is_empty(), "all of them are seen");
    }
}
