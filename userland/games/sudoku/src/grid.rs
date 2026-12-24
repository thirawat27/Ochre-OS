//! The rules of sudoku: a solver, and a generator that uses it so that each puzzle has exactly one
//! solution.

use crate::table::Rng;

pub type Grid = [u8; 81];

pub fn box_of(i: usize) -> usize {
    (i / 27) * 3 + (i % 9) / 3
}

/// Candidate masks (bit d for digit d) per row, column and box; None if
/// the givens already break a rule.
fn masks(g: &Grid) -> Option<([u16; 9], [u16; 9], [u16; 9])> {
    let (mut r, mut c, mut b) = ([0u16; 9], [0u16; 9], [0u16; 9]);
    for (i, &d) in g.iter().enumerate() {
        if d == 0 {
            continue;
        }
        let bit = 1 << d;
        if r[i / 9] & bit != 0 || c[i % 9] & bit != 0 || b[box_of(i)] & bit != 0 {
            return None;
        }
        r[i / 9] |= bit;
        c[i % 9] |= bit;
        b[box_of(i)] |= bit;
    }
    Some((r, c, b))
}

/// Count solutions up to `limit`, keeping the first in `out`. Depth-first,
/// always on the empty cell with the fewest candidates; `budget` bounds the
/// work so a pathological grid cannot hang the program.
fn count(g: &mut Grid, rows: &mut [u16; 9], cols: &mut [u16; 9], boxes: &mut [u16; 9], limit: u32, out: &mut Option<Grid>, budget: &mut u32) -> u32 {
    if *budget == 0 {
        return limit; // treat as "too many to tell"
    }
    *budget -= 1;
    let mut best = None;
    let mut best_n = 10;
    for i in 0..81 {
        if g[i] == 0 {
            let free = !(rows[i / 9] | cols[i % 9] | boxes[box_of(i)]) & 0x3fe;
            let n = free.count_ones();
            if n < best_n {
                best_n = n;
                best = Some((i, free));
                if n <= 1 {
                    break;
                }
            }
        }
    }
    let Some((i, free)) = best else {
        if out.is_none() {
            *out = Some(*g);
        }
        return 1;
    };
    let mut found = 0;
    for d in 1..=9u8 {
        let bit = 1u16 << d;
        if free & bit == 0 {
            continue;
        }
        g[i] = d;
        rows[i / 9] |= bit;
        cols[i % 9] |= bit;
        boxes[box_of(i)] |= bit;
        found += count(g, rows, cols, boxes, limit - found, out, budget);
        rows[i / 9] &= !bit;
        cols[i % 9] &= !bit;
        boxes[box_of(i)] &= !bit;
        g[i] = 0;
        if found >= limit {
            break;
        }
    }
    found
}

#[derive(Debug, PartialEq, Eq)]
pub enum Solved {
    One(Grid),
    Many(Grid),
    None,
    /// The givens break a rule.
    Contradiction,
}

pub fn solve(g: &Grid) -> Solved {
    let Some((mut r, mut c, mut b)) = masks(g) else { return Solved::Contradiction };
    let mut g2 = *g;
    let mut out = None;
    let mut budget = 2_000_000;
    match count(&mut g2, &mut r, &mut c, &mut b, 2, &mut out, &mut budget) {
        0 => Solved::None,
        1 => Solved::One(out.unwrap_or(*g)),
        _ => Solved::Many(out.unwrap_or(*g)),
    }
}

pub fn parse(s: &str) -> Result<Grid, String> {
    let cells: Vec<char> = s.chars().filter(|c| !c.is_whitespace() && *c != '|' && *c != '-' && *c != '+').collect();
    if cells.len() != 81 {
        return Err(format!("a grid has 81 cells, not {}", cells.len()));
    }
    let mut g = [0u8; 81];
    for (i, ch) in cells.iter().enumerate() {
        g[i] = match ch {
            '.' | '0' => 0,
            '1'..='9' => *ch as u8 - b'0',
            _ => return Err(format!("\"{ch}\" is not a digit")),
        };
    }
    Ok(g)
}

pub fn text(g: &Grid) -> String {
    g.iter().map(|&d| if d == 0 { '.' } else { (b'0' + d) as char }).collect()
}

/// Cells left given for each level.
pub const LEVELS: [(&str, usize); 3] = [("easy", 40), ("medium", 32), ("hard", 26)];

/// A puzzle with one solution and about `givens` cells filled.
pub fn generate(seed: u64, givens: usize) -> (Grid, Grid) {
    let mut rng = Rng(seed | 1);
    // A full grid: a known pattern, then rows within bands, bands, columns
    // within stacks, stacks and digits shuffled (all keep it valid).
    let mut digits = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    rng.shuffle(&mut digits);
    let order = |rng: &mut Rng| {
        let mut bands = [0usize, 1, 2];
        rng.shuffle(&mut bands);
        let mut v = Vec::new();
        for b in bands {
            let mut inner = [0usize, 1, 2];
            rng.shuffle(&mut inner);
            v.extend(inner.iter().map(|i| b * 3 + i));
        }
        v
    };
    let rows = order(&mut rng);
    let cols = order(&mut rng);
    let mut full = [0u8; 81];
    for (r, &rr) in rows.iter().enumerate() {
        for (c, &cc) in cols.iter().enumerate() {
            full[r * 9 + c] = digits[(rr * 3 + rr / 3 + cc) % 9];
        }
    }
    // Remove cells in random order while the solution stays unique.
    let mut puzzle = full;
    let mut cells: Vec<usize> = (0..81).collect();
    rng.shuffle(&mut cells);
    let mut filled = 81;
    for i in cells {
        if filled <= givens {
            break;
        }
        let keep = puzzle[i];
        puzzle[i] = 0;
        if matches!(solve(&puzzle), Solved::One(_)) {
            filled -= 1;
        } else {
            puzzle[i] = keep;
        }
    }
    (puzzle, full)
}

/// Digits that stand twice in a row, a column or a box.
pub fn is_conflict(g: &Grid, i: usize) -> bool {
    g[i] != 0 && (0..81).any(|j| j != i && g[j] == g[i] && sees(i, j))
}

/// Whether two cells share a row, a column or a box.
pub fn sees(i: usize, j: usize) -> bool {
    i / 9 == j / 9 || i % 9 == j % 9 || box_of(i) == box_of(j)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EASY: &str = "53..7....6..195....98....6.8...6...34..8.3..17...2...6.6....28....419..5....8..79";

    #[test]
    fn a_puzzle_is_solved() {
        let g = parse(EASY).expect("a grid");
        let Solved::One(s) = solve(&g) else { panic!("one solution") };
        assert_eq!(text(&s), "534678912672195348198342567859761423426853791713924856961537284287419635345286179");
        assert!((0..81).all(|i| !is_conflict(&s, i)));
    }

    #[test]
    fn grids_without_one_solution_are_told_apart() {
        assert_eq!(solve(&parse(&EASY.replacen('3', "5", 1)).expect("a grid")), Solved::Contradiction);
        assert!(matches!(solve(&[0; 81]), Solved::Many(_)));
        // The last cell of the first row can only be 9, which its column has.
        let g = parse(&format!("12345678.{}........9", ".".repeat(63))).expect("a grid");
        assert_eq!(solve(&g), Solved::None);
        assert_eq!(parse("12").unwrap_err(), "a grid has 81 cells, not 2");
        assert_eq!(parse(&"x".repeat(81)).unwrap_err(), "\"x\" is not a digit");
    }

    #[test]
    fn every_puzzle_has_one_solution() {
        for (seed, (name, givens)) in (1..).zip(LEVELS.into_iter().cycle().take(9)) {
            let (p, full) = generate(seed, givens);
            assert_eq!(solve(&p), Solved::One(full), "{name} {seed}");
            let n = p.iter().filter(|&&d| d != 0).count();
            assert!((givens..givens + 6).contains(&n), "{name} {seed}: {n} givens");
        }
    }

    #[test]
    fn conflicts_are_seen_in_rows_columns_and_boxes() {
        let mut g = [0; 81];
        (g[0], g[8], g[72], g[10], g[40]) = (5, 5, 6, 5, 5);
        assert!([0, 8, 10].iter().all(|&i| is_conflict(&g, i)));
        assert!([72, 40, 1].iter().all(|&i| !is_conflict(&g, i)));
    }
}
