//! The rules of falling blocks.

use crate::table::Rng;

pub const W: usize = 10;
pub const H: usize = 20;

/// The seven pieces as four cells each in a 4×4 box (rotation 0).
pub const SHAPES: [[(i32, i32); 4]; 7] = [
    [(0, 1), (1, 1), (2, 1), (3, 1)], // I
    [(1, 0), (2, 0), (1, 1), (2, 1)], // O
    [(1, 0), (0, 1), (1, 1), (2, 1)], // T
    [(1, 0), (2, 0), (0, 1), (1, 1)], // S
    [(0, 0), (1, 0), (1, 1), (2, 1)], // Z
    [(0, 0), (0, 1), (1, 1), (2, 1)], // J
    [(2, 0), (0, 1), (1, 1), (2, 1)], // L
];

#[derive(Clone, Copy)]
pub struct Piece {
    pub kind: usize,
    rot: u8,
    x: i32,
    y: i32,
}

impl Piece {
    pub fn new(kind: usize) -> Piece {
        Piece { kind, rot: 0, x: 3, y: -1 }
    }
    /// Cells in the well (row may be negative above the top).
    pub fn cells(&self) -> [(i32, i32); 4] {
        // The I turns in a 4×4 box, the others in 3×3; the O does not turn.
        let size = if self.kind == 0 { 4 } else { 3 };
        let turns = if self.kind == 1 { 0 } else { self.rot };
        SHAPES[self.kind].map(|(mut cx, mut cy)| {
            for _ in 0..turns {
                (cx, cy) = (size - 1 - cy, cx);
            }
            (self.x + cx, self.y + cy)
        })
    }
}

pub struct Game {
    pub well: [[u8; W]; H],
    pub cur: Piece,
    pub next: Vec<usize>,
    pub hold: Option<usize>,
    held_this_turn: bool,
    rng: Rng,
    pub lines: u32,
    pub score: u32,
    pub over: bool,
}

impl Game {
    pub fn new(seed: u64) -> Game {
        let mut g = Game {
            well: [[0; W]; H],
            cur: Piece::new(0),
            next: Vec::new(),
            hold: None,
            held_this_turn: false,
            rng: Rng(seed | 1),
            lines: 0,
            score: 0,
            over: false,
        };
        let k = g.take();
        g.cur = Piece::new(k);
        g
    }

    pub fn level(&self) -> u32 {
        self.lines / 10 + 1
    }

    /// Milliseconds between steps down at this level.
    pub fn interval(&self) -> u64 {
        (800u64 * 4 / (3 + self.level() as u64)).max(80)
    }

    /// Next piece from the bag (refilled with all seven, shuffled).
    pub fn take(&mut self) -> usize {
        if self.next.len() < 7 {
            let mut bag = [0usize, 1, 2, 3, 4, 5, 6];
            self.rng.shuffle(&mut bag);
            self.next.extend_from_slice(&bag);
        }
        self.next.remove(0)
    }

    pub fn fits(&self, p: &Piece) -> bool {
        p.cells().iter().all(|&(x, y)| (0..W as i32).contains(&x) && y < H as i32 && (y < 0 || self.well[y as usize][x as usize] == 0))
    }

    pub fn shift(&mut self, dx: i32) -> bool {
        let mut p = self.cur;
        p.x += dx;
        if self.fits(&p) {
            self.cur = p;
            return true;
        }
        false
    }

    /// Turn clockwise, nudging sideways (or up) when the wall is in the way.
    pub fn turn(&mut self) {
        let mut p = self.cur;
        p.rot = (p.rot + 1) % 4;
        for (dx, dy) in [(0, 0), (-1, 0), (1, 0), (-2, 0), (2, 0), (0, -1)] {
            let q = Piece { x: p.x + dx, y: p.y + dy, ..p };
            if self.fits(&q) {
                self.cur = q;
                return;
            }
        }
    }

    pub fn landing(&self) -> Piece {
        let mut p = self.cur;
        loop {
            let q = Piece { y: p.y + 1, ..p };
            if !self.fits(&q) {
                return p;
            }
            p = q;
        }
    }

    /// One step down; locks the piece when it cannot go further.
    pub fn fall(&mut self) {
        let q = Piece { y: self.cur.y + 1, ..self.cur };
        if self.fits(&q) {
            self.cur = q;
        } else {
            self.lock();
        }
    }

    pub fn drop_now(&mut self) {
        let l = self.landing();
        self.score += (l.y - self.cur.y).max(0) as u32 * 2;
        self.cur = l;
        self.lock();
    }

    pub fn hold(&mut self) {
        if self.held_this_turn {
            return;
        }
        let k = self.cur.kind;
        let next = match self.hold.replace(k) {
            Some(h) => h,
            None => self.take(),
        };
        self.cur = Piece::new(next);
        self.held_this_turn = true;
    }

    pub fn lock(&mut self) {
        for (x, y) in self.cur.cells() {
            if y < 0 {
                self.over = true;
                continue;
            }
            self.well[y as usize][x as usize] = self.cur.kind as u8 + 1;
        }
        let full: Vec<usize> = (0..H).filter(|&r| self.well[r].iter().all(|&c| c != 0)).collect();
        if !full.is_empty() {
            let mut rows: Vec<[u8; W]> = (0..H).filter(|r| !full.contains(r)).map(|r| self.well[r]).collect();
            while rows.len() < H {
                rows.insert(0, [0; W]);
            }
            for (r, row) in rows.into_iter().enumerate() {
                self.well[r] = row;
            }
            let n = full.len() as u32;
            self.score += [0, 100, 300, 500, 800][n as usize] * self.level();
            self.lines += n;
            crate::log(&format!("{} rows, {} in all, level {}", n, self.lines, self.level()));
        }
        let k = self.take();
        self.cur = Piece::new(k);
        self.held_this_turn = false;
        if !self.fits(&self.cur) {
            self.over = true;
        }
        if self.over {
            crate::log(&format!("game over: {} rows, score {}", self.lines, self.score));
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    if args.first().map(|s| s.as_str()) != Some("--play") || args.len() < 2 {
        println!("usage: blocks --play MOVES(l r t d h) [SEED]");
        return 2;
    }
    let seed = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(7);
    let mut g = Game::new(seed);
    for ch in args[1].chars() {
        if g.over {
            break;
        }
        match ch {
            'l' => {
                g.shift(-1);
            }
            'r' => {
                g.shift(1);
            }
            't' => g.turn(),
            'd' => g.drop_now(),
            'h' => g.hold(),
            other => {
                crate::log(&format!("refused move \"{other}\""));
                return 1;
            }
        }
    }
    for row in &g.well {
        let s: String = row.iter().map(|&c| if c == 0 { '.' } else { '#' }).collect();
        println!("{s}");
    }
    crate::log(&format!("played: {} rows, score {}, over {}", g.lines, g.score, g.over));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bag_has_all_seven() {
        let mut g = Game::new(3);
        g.next.clear();
        let mut bag: Vec<usize> = (0..7).map(|_| g.take()).collect();
        bag.sort_unstable();
        assert_eq!(bag, [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_full_row_goes_away() {
        let mut g = Game::new(1);
        g.well[H - 1] = [1; W];
        g.well[H - 1][0..4].fill(0);
        g.well[H - 2][9] = 5;
        g.cur = Piece { x: 0, ..Piece::new(0) };
        g.drop_now();
        assert_eq!((g.lines, g.well[H - 1][9], g.well[H - 2]), (1, 5, [0; W]));
        assert!(g.score >= 100);
    }

    #[test]
    fn pieces_stay_inside_and_turn_at_the_wall() {
        let mut g = Game::new(1);
        for kind in 0..7 {
            g.cur = Piece::new(kind);
            g.fall();
            g.turn();
            while g.shift(-1) {}
            g.turn();
            assert!(g.fits(&g.cur) && g.cur.cells().iter().all(|c| c.0 >= 0), "{kind}");
        }
    }

    #[test]
    fn hold_works_once_per_piece_and_the_game_ends() {
        let mut g = Game::new(1);
        let first = g.cur.kind;
        g.hold();
        g.hold();
        assert_eq!(g.hold, Some(first));
        (0..60).for_each(|_| {
            if !g.over {
                g.drop_now()
            }
        });
        assert!(g.over);
    }
}
