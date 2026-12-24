//! What to take a picture of: the arguments, and parts of the screen.

use abi::Rect;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Screen,
    /// The user picks a window in the picture.
    Window,
    /// The user drags over a part of the picture.
    Area,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wish {
    pub part: Part,
    /// Seconds to wait.
    pub delay: u64,
    /// First shows a window with all of this.
    pub asks: bool,
}

/// The longest wait, in seconds.
const LONGEST: u64 = 3600;

pub fn parse(args: &[String]) -> Wish {
    let mut w = Wish::default();
    for (i, a) in args.iter().enumerate() {
        match a.as_str() {
            "--delay" => w.delay = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(3).min(LONGEST),
            "--window" => w.part = Part::Window,
            "--area" => w.part = Part::Area,
            "--choose" => w.asks = true,
            _ => {}
        }
    }
    w
}

/// The part between two points, inside of a screen of this size.
pub fn between(a: (i32, i32), b: (i32, i32), size: (i32, i32)) -> Rect {
    let side = |v: i32, most: i32| v.clamp(0, most);
    let (x0, x1) = (side(a.0.min(b.0), size.0), side(a.0.max(b.0), size.0));
    let (y0, y1) = (side(a.1.min(b.1), size.1), side(a.1.max(b.1), size.1));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Pixels of a part of a picture that is `width` wide. The part lies inside of it.
pub fn cut(pixels: &[u64], width: usize, r: Rect) -> Vec<u64> {
    let (x, w) = (r.x as usize, r.w as usize);
    pixels.chunks_exact(width).skip(r.y as usize).take(r.h as usize).flat_map(|row| &row[x..x + w]).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(args: &str) -> Wish {
        parse(&args.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn arguments_tell_what_to_do() {
        assert_eq!(of(""), Wish::default());
        assert_eq!(of("--delay 5 --area"), Wish { part: Part::Area, delay: 5, asks: false });
        assert_eq!([of("--delay").delay, of("--delay x").delay, of("--delay 999999999").delay], [3, 3, LONGEST]);
        assert!(of("--choose").asks && of("--window").part == Part::Window);
    }

    #[test]
    fn a_part_never_leaves_the_screen() {
        assert_eq!(between((50, 40), (10, 90), (100, 80)), Rect::new(10, 40, 40, 40));
        assert_eq!(between((-9, -9), (900, 900), (100, 80)), Rect::new(0, 0, 100, 80));
        assert_eq!(between((200, 0), (300, 9), (100, 80)).w, 0);
    }

    #[test]
    fn a_part_is_cut_out() {
        let all: Vec<u64> = (0..12).collect();
        assert_eq!(cut(&all, 4, Rect::new(1, 1, 2, 2)), [5, 6, 9, 10]);
        assert_eq!(cut(&all, 4, Rect::new(0, 0, 4, 3)), all);
    }
}
