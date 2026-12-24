//! Where several screens are on the desktop, and what belongs to which of them. The window server
//! asks; it is here so that it can be tested on the host.
//!
//! The screens stand side by side, their upper edges in one line. The main one is the first of a
//! list and begins at (0, 0), so that a program that knows of one screen only finds it there.
//! Those to the left of it have negative places. Below a low screen beside a high one is nothing.

use alloc::vec::Vec;

use abi::Rect;
use abi::config::MAX_SCREENS;

/// The number of an output of the graphics card, and the place of its screen on the desktop.
pub type Place = (u32, Rect);

/// The outputs from left to right, by [`abi::config::SCREEN_ORDER`]. Those that it does not name
/// come after the others.
pub fn in_order(outputs: &[u32], order: i64) -> Vec<u32> {
    let mut list = Vec::new();
    let named = (0..MAX_SCREENS as i64).map(|i| (order >> (4 * i) & 0xf) - 1);
    for o in named.filter_map(|o| u32::try_from(o).ok()).chain(outputs.iter().copied()) {
        if outputs.contains(&o) && !list.contains(&o) {
            list.push(o);
        }
    }
    list
}

/// The value of [`abi::config::SCREEN_ORDER`] for outputs from left to right.
pub fn order_of(outputs: &[u32]) -> i64 {
    outputs.iter().take(MAX_SCREENS).enumerate().fold(0, |all, (i, o)| all | (*o as i64 + 1) << (4 * i))
}

/// Gives every output with its size a place. The main one is `main`, or the first one if that is
/// not there, and comes first; the others follow from left to right.
pub fn arrange(outputs: &[(u32, (i32, i32))], order: i64, main: i64) -> Vec<Place> {
    let Some(first) = outputs.iter().find(|o| o.0 as i64 == main).or(outputs.first()).map(|o| o.0) else { return Vec::new() };
    let numbers: Vec<u32> = outputs.iter().map(|o| o.0).collect();
    let mut x = 0;
    let mut places = Vec::new();
    for o in in_order(&numbers, order) {
        let Some((_, (w, h))) = outputs.iter().find(|p| p.0 == o) else { continue };
        places.push((o, Rect::new(x, 0, *w, *h)));
        x += w;
    }
    let from = places.iter().find(|p| p.0 == first).map_or(0, |p| p.1.x);
    places.iter_mut().for_each(|p| p.1.x -= from);
    places.sort_by_key(|p| p.0 != first);
    places
}

/// The smallest rectangle around all screens.
pub fn around(screens: &[Rect]) -> Rect {
    screens.iter().fold(Rect::default(), |all, s| all.union(s))
}

/// How far a point is from a rectangle, squared.
fn away(r: &Rect, x: i32, y: i32) -> i64 {
    let (nx, ny) = into(r, x, y);
    let (dx, dy) = ((x - nx) as i64, (y - ny) as i64);
    dx * dx + dy * dy
}

/// The nearest point in a rectangle.
fn into(r: &Rect, x: i32, y: i32) -> (i32, i32) {
    (x.clamp(r.x, r.right() - 1), y.clamp(r.y, r.bottom() - 1))
}

/// The screen at a point, or the nearest one.
pub fn at(screens: &[Rect], x: i32, y: i32) -> usize {
    (0..screens.len()).min_by_key(|i| away(&screens[*i], x, y)).unwrap_or(0)
}

/// The screen that shows the most of a window. One that is out of sight belongs to the nearest.
pub fn of_window(screens: &[Rect], w: &Rect) -> usize {
    let seen = |s: &Rect| {
        let r = s.intersect(w);
        r.w as i64 * r.h as i64
    };
    // The first of two that show the same.
    match (0..screens.len()).rev().max_by_key(|i| seen(&screens[*i])) {
        Some(i) if seen(&screens[i]) > 0 => i,
        _ => at(screens, w.x.saturating_add(w.w / 2), w.y.saturating_add(w.h / 2)),
    }
}

/// Where the pointer comes when a mouse moves it from a place on a screen. It never leaves the
/// screens: at an edge without a neighbor it slides along.
pub fn slide(screens: &[Rect], from: (i32, i32), to: (i32, i32)) -> (i32, i32) {
    let is_on = |p: (i32, i32)| screens.iter().any(|s| s.contains(p.0, p.1));
    if is_on(to) {
        return to;
    }
    let Some(own) = screens.get(at(screens, from.0, from.1)) else { return from };
    let level = (to.0, into(own, to.0, to.1).1);
    if is_on(level) { level } else { into(own, to.0, to.1) }
}

/// Where the pointer comes when a tablet puts it to a place on the desktop: there, or to the
/// nearest place that a screen shows.
pub fn nearest(screens: &[Rect], x: i32, y: i32) -> (i32, i32) {
    screens.get(at(screens, x, y)).map_or((x, y), |s| into(s, x, y))
}

/// Whether nothing is on the other side of the edge of a screen, at this height.
pub fn ends_at(screens: &[Rect], x: i32, y: i32) -> bool {
    !screens.iter().any(|s| s.contains(x, y))
}

/// This much of the width of a title bar stays on the screens, and this much of its height.
const REACH_W: i32 = 60;
const REACH_H: i32 = 12;

/// Where a window may stand that is moved to (x, y): enough of its title bar stays on one of the
/// screens to take hold of it. `rooms` are the screens without the bar of the system.
pub fn within_reach(rooms: &[Rect], w: i32, x: i32, y: i32) -> (i32, i32) {
    let all = around(rooms);
    let x = x.clamp(all.x + REACH_W - w, all.right() - REACH_W);
    let level = |r: &Rect| y.clamp(r.y, r.bottom() - REACH_H);
    let shown = |r: &Rect| (x + w).min(r.right()) - x.max(r.x);
    let best = rooms.iter().filter(|r| shown(r) >= REACH_W.min(w)).min_by_key(|r| (level(r) - y).abs());
    let best = best.or(rooms.iter().max_by_key(|r| shown(r)));
    (x, best.map_or(y, level))
}

/// Where a window goes whose screen `from` is gone or has another size: as far from the upper left
/// corner of `to` as before, and nearer where it would be out of sight. `floor` is the least
/// height at the lower edge that it keeps.
pub fn moved(w: &Rect, from: &Rect, to: &Rect, floor: i32) -> Rect {
    let x = (w.x - from.x).min(to.w - 80).max(0);
    let y = (w.y - from.y).min(to.h - floor).max(0);
    Rect::new(to.x + x, to.y + y, w.w, w.h)
}

/// The part of the room `to` that corresponds to the part `r` of `from`, which goes from the upper
/// to the lower edge. Halves that met meet again.
pub fn stretched(r: &Rect, from: &Rect, to: &Rect) -> Rect {
    let across = |x: i32| to.x + ((x - from.x) as i64 * to.w as i64 / from.w.max(1) as i64) as i32;
    let (left, right) = (across(r.x), across(r.right()));
    Rect::new(left, to.y, right - left, to.h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (i32, i32) = (1600, 900);
    const LOW: (i32, i32) = (1280, 720);
    const HIGH: (i32, i32) = (1024, 1280);

    fn rects(outputs: &[(u32, (i32, i32))], order: i64, main: i64) -> Vec<Rect> {
        arrange(outputs, order, main).iter().map(|p| p.1).collect()
    }

    /// A low screen left of the main one, and a high one right of it.
    fn three() -> Vec<Rect> {
        rects(&[(0, WIDE), (1, LOW), (2, HIGH)], order_of(&[1, 0, 2]), 0)
    }

    #[test]
    fn one_screen_is_where_it_always_was() {
        for (order, main) in [(0, 0), (order_of(&[3, 0]), 7), (-1, -1), (i64::MAX, i64::MIN)] {
            assert_eq!(arrange(&[(0, WIDE)], order, main), [(0, Rect::new(0, 0, 1600, 900))]);
        }
        assert!(arrange(&[], 0, 0).is_empty());
    }

    #[test]
    fn screens_stand_side_by_side_and_the_main_one_at_the_origin() {
        let all = [(0, WIDE), (1, LOW)];
        assert_eq!(arrange(&all, 0, 0), [(0, Rect::new(0, 0, 1600, 900)), (1, Rect::new(1600, 0, 1280, 720))]);
        assert_eq!(arrange(&all, order_of(&[1, 0]), 0), [(0, Rect::new(0, 0, 1600, 900)), (1, Rect::new(-1280, 0, 1280, 720))]);
        assert_eq!(arrange(&all, 0, 1), [(1, Rect::new(0, 0, 1280, 720)), (0, Rect::new(-1600, 0, 1600, 900))]);
        assert_eq!(three(), [Rect::new(0, 0, 1600, 900), Rect::new(-1280, 0, 1280, 720), Rect::new(1600, 0, 1024, 1280)]);
        assert_eq!(around(&three()), Rect::new(-1280, 0, 3904, 1280));
    }

    #[test]
    fn an_order_may_name_outputs_that_are_not_there() {
        assert_eq!(in_order(&[0, 1, 2], 0), [0, 1, 2]);
        assert_eq!(in_order(&[0, 2], order_of(&[2, 1, 0])), [2, 0]);
        assert_eq!(in_order(&[0, 1, 5], order_of(&[1])), [1, 0, 5]);
        // The same one twice, and numbers that no output has.
        assert_eq!(in_order(&[0, 1], 0x2212), [1, 0]);
        assert_eq!(in_order(&[0, 1], -1), [0, 1]);
        // The main one is gone: the first takes its part.
        assert_eq!(arrange(&[(1, LOW)], 0, 0), [(1, Rect::new(0, 0, 1280, 720))]);
    }

    #[test]
    fn a_point_and_a_window_belong_to_a_screen() {
        let s = three();
        assert_eq!([at(&s, 0, 0), at(&s, -1, 0), at(&s, 1599, 899), at(&s, 1600, 0)], [0, 1, 0, 2]);
        // Below the low screen.
        assert_eq!([at(&s, -600, 800), at(&s, -5, 890)], [1, 0]);
        assert_eq!(of_window(&s, &Rect::new(100, 100, 400, 300)), 0);
        assert_eq!(of_window(&s, &Rect::new(1500, 100, 400, 300)), 2);
        assert_eq!(of_window(&s, &Rect::new(1400, 100, 400, 300)), 0, "the main one where both show the same");
        assert_eq!(of_window(&s, &Rect::new(-2000, 100, 400, 300)), 1);
        assert_eq!(of_window(&s, &Rect::new(-600, 800, 200, 50)), 1, "out of sight below the low one");
        assert_eq!(of_window(&s, &Rect::new(i32::MAX - 9, 0, 9, 9)), 2);
    }

    #[test]
    fn the_pointer_never_enters_a_gap() {
        let s = three();
        let on = |p: (i32, i32)| s.iter().any(|r| r.contains(p.0, p.1));
        // Across, also when the hand moves a bit up at the upper edge.
        assert_eq!(slide(&s, (3, 100), (-5, 101)), (-5, 101));
        assert_eq!(slide(&s, (3, 0), (-5, -4)), (-5, 0));
        assert_eq!(slide(&s, (1590, 890), (1610, 905)), (1610, 905));
        // From below the edge of the low screen: along the edge.
        assert_eq!(slide(&s, (3, 800), (-50, 810)), (0, 810));
        assert_eq!(slide(&s, (1700, 1200), (1500, 1210)), (1600, 1210));
        assert_eq!(slide(&s, (-600, 719), (-590, 760)), (-590, 719));
        // The outer edges.
        assert_eq!(slide(&s, (2600, 10), (2700, 10)), (2623, 10));
        for from in [(0, 0), (1599, 899), (-1280, 719), (2623, 1279), (1600, 1000)] {
            for x in (-4000..4000).step_by(37) {
                for y in (-2000..2000).step_by(41) {
                    assert!(on(slide(&s, from, (from.0 + x, from.1 + y))));
                    assert!(on(nearest(&s, x, y)));
                }
            }
        }
        assert_eq!(nearest(&s, -600, 800), (-600, 719));
        assert_eq!(nearest(&s, 1200, 1100), (1200, 899));
    }

    #[test]
    fn one_screen_keeps_the_pointer_and_windows_as_before() {
        let s = [Rect::new(0, 0, 1600, 900)];
        let room = [Rect::new(0, 0, 1600, 844)];
        for x in (-3000..5000).step_by(61) {
            for y in (-3000..5000).step_by(67) {
                assert_eq!(slide(&s, (800, 450), (x, y)), (x.clamp(0, 1599), y.clamp(0, 899)));
                assert_eq!(nearest(&s, x, y), (x.clamp(0, 1599), y.clamp(0, 899)));
                assert_eq!(within_reach(&room, 500, x, y), (x.clamp(60 - 500, 1540), y.clamp(0, 832)));
            }
        }
        assert!(ends_at(&s, -1, 5) && ends_at(&s, 1600, 5) && !ends_at(&s, 0, 5));
    }

    #[test]
    fn a_title_bar_stays_within_reach() {
        let s = three();
        // Free to cross where both screens are.
        assert_eq!(within_reach(&s, 500, -250, 300), (-250, 300));
        // Low on the main screen, it goes up on its way to the low one.
        assert_eq!(within_reach(&s, 500, -300, 850), (-300, 850), "enough of it is on the main screen");
        assert_eq!(within_reach(&s, 500, -480, 850), (-480, 708));
        assert_eq!(within_reach(&s, 500, -5000, 5000), (-1720, 708));
        assert_eq!(within_reach(&s, 500, 5000, 5000), (2564, 1268));
        // A window that is narrower than what has to stay.
        assert_eq!(within_reach(&s, 40, 700, 100), (700, 100));
        for x in (-3000..4000).step_by(23) {
            for y in (-500..2000).step_by(29) {
                let (nx, ny) = within_reach(&s, 300, x, y);
                let title = Rect::new(nx, ny, 300, REACH_H);
                assert!(s.iter().any(|r| r.intersect(&title).w >= REACH_W && r.intersect(&title).h == REACH_H), "{x} {y}");
            }
        }
    }

    #[test]
    fn a_window_comes_back_when_its_screen_goes() {
        let (gone, home) = (Rect::new(1600, 0, 1280, 720), Rect::new(0, 0, 1600, 900));
        assert_eq!(moved(&Rect::new(1700, 60, 500, 400), &gone, &home, 96), Rect::new(100, 60, 500, 400));
        // It hung over the edge between the two.
        assert_eq!(moved(&Rect::new(1500, 60, 500, 400), &gone, &home, 96).x, 0);
        let (high, low) = (Rect::new(-1024, 0, 1024, 1280), Rect::new(0, 0, 640, 480));
        assert_eq!(moved(&Rect::new(-100, 1200, 500, 400), &high, &low, 96), Rect::new(560, 384, 500, 400));
    }

    #[test]
    fn halves_still_meet_in_another_room() {
        let (from, to) = (Rect::new(0, 56, 1600, 844), Rect::new(-1367, 0, 1367, 768));
        let left = stretched(&Rect::new(0, 56, 800, 844), &from, &to);
        let right = stretched(&Rect::new(800, 56, 800, 844), &from, &to);
        assert_eq!((left.x, left.right(), right.right()), (-1367, right.x, 0));
        assert_eq!((left.y, left.h), (0, 768));
        assert_eq!(stretched(&from, &from, &to), to);
        assert_eq!(stretched(&to, &Rect::default(), &from).y, 56, "a room without a size is no reason to stop");
    }
}
