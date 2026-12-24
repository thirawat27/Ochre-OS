//! The rules of 2048.

use crate::table::Rng;

pub const N: usize = 4;
pub type Board = [[u32; N]; N];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Where each tile of a move came from, for the glide animation:
/// (from row, from col, to row, to col, value before the move).
pub type Moves = Vec<(usize, usize, usize, usize, u32)>;

/// Slide one line towards index 0. Returns the new line, the points won,
/// and for each source index where it went.
pub fn slide_line(line: [u32; N]) -> ([u32; N], u32, [Option<usize>; N]) {
    let mut out = [0u32; N];
    let mut dest = [None; N];
    let mut points = 0;
    let mut k = 0;
    let mut last_merged = false;
    for (i, &v) in line.iter().enumerate() {
        if v == 0 {
            continue;
        }
        if k > 0 && out[k - 1] == v && !last_merged {
            out[k - 1] = v * 2;
            points += v * 2;
            dest[i] = Some(k - 1);
            last_merged = true;
        } else {
            out[k] = v;
            dest[i] = Some(k);
            k += 1;
            last_merged = false;
        }
    }
    (out, points, dest)
}

/// The board after a move in `d`, the points, and the tile moves.
pub fn slide(b: &Board, d: Dir) -> (Board, u32, Moves) {
    let mut nb = [[0u32; N]; N];
    let mut points = 0;
    let mut moves = Vec::new();
    for lane in 0..N {
        // Cells of this lane, in the order they slide (index 0 is the wall).
        let cells: [(usize, usize); N] = std::array::from_fn(|i| match d {
            Dir::Left => (lane, i),
            Dir::Right => (lane, N - 1 - i),
            Dir::Up => (i, lane),
            Dir::Down => (N - 1 - i, lane),
        });
        let line: [u32; N] = std::array::from_fn(|i| b[cells[i].0][cells[i].1]);
        let (out, p, dest) = slide_line(line);
        points += p;
        for i in 0..N {
            nb[cells[i].0][cells[i].1] = out[i];
            if let Some(t) = dest[i] {
                moves.push((cells[i].0, cells[i].1, cells[t].0, cells[t].1, line[i]));
            }
        }
    }
    (nb, points, moves)
}

pub fn add_tile(b: &mut Board, rng: &mut Rng) -> Option<(usize, usize)> {
    let free: Vec<(usize, usize)> = (0..N * N).map(|i| (i / N, i % N)).filter(|&(r, c)| b[r][c] == 0).collect();
    if free.is_empty() {
        return None;
    }
    let (r, c) = free[rng.below(free.len())];
    b[r][c] = if rng.below(10) == 0 { 4 } else { 2 };
    Some((r, c))
}

pub fn can_move(b: &Board) -> bool {
    [Dir::Left, Dir::Right, Dir::Up, Dir::Down].iter().any(|&d| slide(b, d).0 != *b)
}

pub const BEST: &str = "/home/.merge";

pub fn load_best() -> u32 {
    std::fs::read_to_string(BEST).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

pub struct Game {
    pub board: Board,
    pub score: u32,
    pub best: u32,
    pub undo: Option<(Board, u32)>,
    rng: Rng,
    pub won_shown: bool,
    /// The last move, the tile that appeared, and how many moves there were: for the movement.
    pub moves: Moves,
    pub born: Option<(usize, usize)>,
    pub step: u64,
}

impl Game {
    pub fn new(seed: u64) -> Game {
        let mut g =
            Game { board: [[0; N]; N], score: 0, best: load_best(), undo: None, rng: Rng(seed | 1), won_shown: false, moves: Vec::new(), born: None, step: 0 };
        add_tile(&mut g.board, &mut g.rng);
        add_tile(&mut g.board, &mut g.rng);
        g
    }

    pub fn restart(&mut self) {
        let seed = self.rng.next();
        let best = self.best;
        *self = Game { step: self.step + 1, ..Game::new(seed) };
        self.best = best;
        crate::log("new game");
    }

    /// Play one move; false if nothing moved.
    pub fn play(&mut self, d: Dir) -> bool {
        let (nb, p, moves) = slide(&self.board, d);
        if nb == self.board {
            return false;
        }
        self.undo = Some((self.board, self.score));
        self.board = nb;
        self.score += p;
        self.born = add_tile(&mut self.board, &mut self.rng);
        self.moves = moves;
        self.step += 1;
        if self.score > self.best {
            self.best = self.score;
            _ = std::fs::write(BEST, format!("{}\n", self.best));
        }
        if !self.won_shown && self.board.iter().flatten().any(|&v| v >= 2048) {
            self.won_shown = true;
            crate::log(&format!("reached 2048 with score {}", self.score));
        }
        if !can_move(&self.board) {
            crate::log(&format!("game over, score {}", self.score));
        }
        true
    }
}

pub fn run(args: &[String]) -> i32 {
    if args.first().map(|s| s.as_str()) != Some("--play") || args.len() < 2 {
        println!("usage: merge --play MOVES(L R U D) [SEED]");
        return 2;
    }
    let seed = match args.get(2).map(|s| s.parse::<u64>()) {
        None => 1,
        Some(Ok(v)) => v,
        Some(Err(_)) => {
            crate::log("refused: the seed is not a number");
            return 1;
        }
    };
    let mut g = Game::new(seed);
    g.best = 0;
    let mut moved = 0;
    for ch in args[1].chars() {
        let d = match ch.to_ascii_uppercase() {
            'L' => Dir::Left,
            'R' => Dir::Right,
            'U' => Dir::Up,
            'D' => Dir::Down,
            other => {
                crate::log(&format!("refused move \"{other}\""));
                return 1;
            }
        };
        // Keep the board of a test independent of the saved best score.
        let (nb, p, _) = slide(&g.board, d);
        if nb != g.board {
            g.board = nb;
            g.score += p;
            add_tile(&mut g.board, &mut g.rng);
            moved += 1;
        }
    }
    for row in &g.board {
        let cells: Vec<String> = row.iter().map(|v| format!("{v:>5}")).collect();
        println!("{}", cells.join(""));
    }
    crate::log(&format!("{} of {} moves changed the board, score {}", moved, args[1].len(), g.score));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_tiles_merge_once() {
        assert_eq!(slide_line([2, 2, 4, 0]).0, [4, 4, 0, 0]);
        assert_eq!(slide_line([2, 2, 2, 2]).0, [4, 4, 0, 0]);
        assert_eq!(slide_line([0, 4, 0, 4]), ([8, 0, 0, 0], 8, [None, Some(0), None, Some(0)]));
    }

    #[test]
    fn a_board_slides_to_each_side() {
        let mut b = [[0; N]; N];
        (b[0][0], b[3][0]) = (2, 2);
        assert_eq!(slide(&b, Dir::Up).0[0][0], 4);
        assert_eq!(slide(&b, Dir::Down).0[3][0], 4);
        assert_eq!(slide(&b, Dir::Right).0[0][3], 2);
        assert!(can_move(&b));
        let full = std::array::from_fn(|r| std::array::from_fn(|c| if (r + c) % 2 == 0 { 2 } else { 4 }));
        assert!(!can_move(&full));
    }
}
