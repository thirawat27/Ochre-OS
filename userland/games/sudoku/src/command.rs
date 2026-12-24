//! Sudoku in the Terminal: `sudoku --solve GRID` (81 characters, digits and `.` or `0` for blanks)
//! prints the solution or says why there is none; `sudoku --new easy|medium|hard [SEED]` prints a
//! new puzzle.

use crate::grid::{LEVELS, Solved, generate, parse, solve, text};
use crate::log;

pub fn run(args: &[String]) -> i32 {
    match args.first().map(|s| s.as_str()) {
        Some("--solve") => {
            let Some(s) = args.get(1) else { return usage() };
            match parse(s).map(|g| solve(&g)) {
                Ok(Solved::One(g)) => {
                    println!("{}", text(&g));
                    log("solved: one solution");
                    0
                }
                Ok(Solved::Many(g)) => {
                    println!("{}", text(&g));
                    log("refused: more than one solution (one of them printed)");
                    1
                }
                Ok(Solved::None) => {
                    log("refused: no solution");
                    println!("sudoku: no solution");
                    1
                }
                Ok(Solved::Contradiction) => {
                    log("refused: the givens break a rule");
                    println!("sudoku: a digit appears twice in a row, column or box");
                    1
                }
                Err(e) => {
                    log(&format!("refused: {e}"));
                    println!("sudoku: {e}");
                    1
                }
            }
        }
        Some("--new") => {
            let level = args.get(1).map(|s| s.as_str()).unwrap_or("medium");
            let Some(&(_, givens)) = LEVELS.iter().find(|(n, _)| *n == level) else {
                log(&format!("refused level \"{level}\""));
                println!("sudoku: the levels are easy, medium and hard");
                return 1;
            };
            let seed = match args.get(2) {
                Some(s) => match s.parse::<u64>() {
                    Ok(v) => v,
                    Err(_) => {
                        log("refused: the seed is not a number");
                        println!("sudoku: the seed must be a number");
                        return 1;
                    }
                },
                None => rt::time::uptime_ns(),
            };
            let (p, _) = generate(seed, givens);
            let n = p.iter().filter(|&&d| d != 0).count();
            let unique = matches!(solve(&p), Solved::One(_));
            println!("{}", text(&p));
            log(&format!("new {level} puzzle: {n} givens, unique solution: {unique}"));
            0
        }
        _ => usage(),
    }
}

fn usage() -> i32 {
    println!("usage: sudoku [--solve GRID81 | --new easy|medium|hard [SEED]]");
    2
}
