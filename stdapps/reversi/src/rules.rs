//! The rules of reversi, and a computer that plays it.

pub const EMPTY: u8 = 0;
pub const BLACK: u8 = 1;
pub const WHITE: u8 = 2;

pub fn other(p: u8) -> u8 {
    3 - p
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Discs(pub [u8; 64]);

pub const DIRS: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, -1), (0, 1), (1, -1), (1, 0), (1, 1)];

impl Discs {
    pub fn start() -> Discs {
        let mut b = [EMPTY; 64];
        b[27] = WHITE;
        b[36] = WHITE;
        b[28] = BLACK;
        b[35] = BLACK;
        Discs(b)
    }

    /// Discs `p` would flip by playing at `i` (empty if the move is illegal).
    pub fn flips(&self, i: usize, p: u8) -> Vec<usize> {
        let mut out = Vec::new();
        if self.0[i] != EMPTY {
            return out;
        }
        let (r0, c0) = ((i / 8) as i32, (i % 8) as i32);
        for (dr, dc) in DIRS {
            let mut line = Vec::new();
            let (mut r, mut c) = (r0 + dr, c0 + dc);
            while (0..8).contains(&r) && (0..8).contains(&c) && self.0[(r * 8 + c) as usize] == other(p) {
                line.push((r * 8 + c) as usize);
                r += dr;
                c += dc;
            }
            if !line.is_empty() && (0..8).contains(&r) && (0..8).contains(&c) && self.0[(r * 8 + c) as usize] == p {
                out.extend(line);
            }
        }
        out
    }

    pub fn moves(&self, p: u8) -> Vec<usize> {
        (0..64).filter(|&i| !self.flips(i, p).is_empty()).collect()
    }

    pub fn play(&mut self, i: usize, p: u8) -> bool {
        let f = self.flips(i, p);
        if f.is_empty() {
            return false;
        }
        self.0[i] = p;
        for j in f {
            self.0[j] = p;
        }
        true
    }

    pub fn count(&self, p: u8) -> i32 {
        self.0.iter().filter(|&&c| c == p).count() as i32
    }
}

/// Square weights: corners are worth most, the squares next to them hurt.
pub const WEIGHTS: [i32; 64] = [
    100, -20, 10, 5, 5, 10, -20, 100, //
    -20, -50, -2, -2, -2, -2, -50, -20, //
    10, -2, 1, 1, 1, 1, -2, 10, //
    5, -2, 1, 0, 0, 1, -2, 5, //
    5, -2, 1, 0, 0, 1, -2, 5, //
    10, -2, 1, 1, 1, 1, -2, 10, //
    -20, -50, -2, -2, -2, -2, -50, -20, //
    100, -20, 10, 5, 5, 10, -20, 100,
];

pub fn evaluate(b: &Discs, p: u8) -> i32 {
    let empty = b.count(EMPTY);
    if empty == 0 {
        return (b.count(p) - b.count(other(p))) * 1000;
    }
    let pos: i32 = (0..64)
        .map(|i| {
            if b.0[i] == p {
                WEIGHTS[i]
            } else if b.0[i] == other(p) {
                -WEIGHTS[i]
            } else {
                0
            }
        })
        .sum();
    let mobility = b.moves(p).len() as i32 - b.moves(other(p)).len() as i32;
    pos + mobility * 8
}

pub fn search(b: &Discs, p: u8, depth: u32, mut alpha: i32, beta: i32, nodes: &mut u32) -> i32 {
    *nodes += 1;
    let moves = b.moves(p);
    if depth == 0 || *nodes > 200_000 {
        return evaluate(b, p);
    }
    if moves.is_empty() {
        if b.moves(other(p)).is_empty() {
            return (b.count(p) - b.count(other(p))) * 1000;
        }
        return -search(b, other(p), depth - 1, -beta, -alpha, nodes);
    }
    for m in moves {
        let mut nb = *b;
        nb.play(m, p);
        let v = -search(&nb, other(p), depth - 1, -beta, -alpha, nodes);
        if v > alpha {
            alpha = v;
            if alpha >= beta {
                break;
            }
        }
    }
    alpha
}

/// The computer's move for `p` at `level` (0 easy .. 2 hard).
pub fn best_move(b: &Discs, p: u8, level: usize, rng: &mut u64) -> Option<usize> {
    let moves = b.moves(p);
    if moves.is_empty() {
        return None;
    }
    let depth = [1, 3, 5][level.min(2)];
    let mut nodes = 0;
    let mut scored: Vec<(i32, usize)> = moves
        .iter()
        .map(|&m| {
            let mut nb = *b;
            nb.play(m, p);
            (-search(&nb, other(p), depth - 1, -1_000_000, 1_000_000, &mut nodes), m)
        })
        .collect();
    scored.sort_by_key(|s| -s.0);
    // Easy picks among the better half at random.
    let pick = if level == 0 {
        *rng ^= *rng << 13;
        *rng ^= *rng >> 7;
        *rng ^= *rng << 17;
        (*rng as usize) % scored.len().div_ceil(2)
    } else {
        0
    };
    Some(scored[pick].1)
}

pub fn name(i: usize) -> String {
    format!("{}{}", (b'a' + (i % 8) as u8) as char, i / 8 + 1)
}

pub fn parse_square(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() != 2 || !(b'a'..=b'h').contains(&b[0]) || !(b'1'..=b'8').contains(&b[1]) {
        return None;
    }
    Some((b[1] - b'1') as usize * 8 + (b[0] - b'a') as usize)
}

fn print_board(b: &Discs) {
    for r in 0..8 {
        let s: String = (0..8).map(|c| ['.', 'x', 'o'][b.0[r * 8 + c] as usize]).collect();
        println!("{s}");
    }
}

pub fn run(args: &[String]) -> i32 {
    match args.first().map(|s| s.as_str()) {
        Some("--play") if args.len() == 2 => {
            let mut b = Discs::start();
            let mut p = BLACK;
            let s = &args[1];
            for k in (0..s.len()).step_by(2) {
                let Some(i) = s.get(k..k + 2).and_then(parse_square) else {
                    crate::log(&format!("refused: \"{}\" is not a square", s.get(k..).unwrap_or("")));
                    return 1;
                };
                if b.moves(p).is_empty() {
                    p = other(p);
                }
                if !b.play(i, p) {
                    crate::log(&format!("refused: {} is not a legal move", name(i)));
                    return 1;
                }
                p = other(p);
            }
            print_board(&b);
            crate::log(&format!("black {} white {}", b.count(BLACK), b.count(WHITE)));
            0
        }
        Some("--duel") => {
            let level = args.get(1).and_then(|s| s.parse::<usize>().ok()).unwrap_or(1).min(2);
            let mut b = Discs::start();
            let mut p = BLACK;
            let mut rng = 0x9e37_79b9_7f4a_7c15u64;
            let mut turns = 0;
            loop {
                match best_move(&b, p, level, &mut rng) {
                    Some(m) => {
                        b.play(m, p);
                        turns += 1;
                    }
                    None if b.moves(other(p)).is_empty() => break,
                    None => {}
                }
                p = other(p);
            }
            print_board(&b);
            crate::log(&format!("duel at level {level}: {turns} moves, black {} white {}", b.count(BLACK), b.count(WHITE)));
            0
        }
        _ => {
            println!("usage: reversi --play MOVES | --duel LEVEL(0-2)");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_moves() {
        let mut b = Discs::start();
        assert_eq!(b.moves(BLACK).into_iter().map(name).collect::<Vec<_>>(), ["d3", "c4", "f5", "e6"]);
        assert!(!b.play(0, BLACK) && b.play(19, BLACK));
        assert_eq!((b.count(BLACK), b.count(WHITE)), (4, 1));
    }

    #[test]
    fn squares_by_name() {
        assert_eq!((parse_square("a1"), parse_square("h8"), parse_square("i1"), parse_square("กa")), (Some(0), Some(63), None, None));
    }

    #[test]
    fn a_stronger_computer_wins() {
        let (mut b, mut p, mut rng) = (Discs::start(), BLACK, 5);
        while !(b.moves(BLACK).is_empty() && b.moves(WHITE).is_empty()) {
            if let Some(m) = best_move(&b, p, if p == BLACK { 1 } else { 0 }, &mut rng) {
                assert!(b.play(m, p));
            }
            p = other(p);
        }
        assert!(b.count(BLACK) > b.count(WHITE));
    }
}
