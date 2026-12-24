//! Chess in the Terminal, as the tests use it:
//!
//! - `chess --play makruk|chess MOVE...` plays moves from the start and prints the position (an
//!   illegal move is refused);
//! - `chess --fen makruk|chess FEN` checks a position;
//! - `chess --best makruk|chess LEVEL FEN` prints the move of the computer;
//! - `chess --aivsai makruk|chess LEVEL MAXPLIES SEED` lets it play itself and prints how it ended;
//! - `chess --perft makruk|chess DEPTH` counts positions.

use chess_rules::search::{self, Level};
use chess_rules::{Game, Position, Variant};

use crate::table::now;

const USAGE: &str = "usage: chess [--play|--fen|--best|--aivsai|--perft] makruk|chess ...";

/// What a command prints, and what it writes to the log.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Done { out: String, log: String },
    Refused(String),
    Usage,
}

pub fn run(args: &[String]) -> i32 {
    match answer(args) {
        Answer::Done { out, log } => {
            if !out.is_empty() {
                println!("{out}");
            }
            crate::log(&log);
            0
        }
        Answer::Refused(why) => {
            println!("chess: {why}");
            crate::log(&format!("refused: {why}"));
            1
        }
        Answer::Usage => {
            println!("{USAGE}");
            2
        }
    }
}

pub fn answer(args: &[String]) -> Answer {
    let arg = |i: usize| args.get(i).map(String::as_str);
    let v = match arg(1) {
        Some("makruk" | "thai") => Variant::Makruk,
        Some("chess" | "international") => Variant::Chess,
        Some(other) => return Answer::Refused(format!("unknown game \"{other}\" (makruk or chess)")),
        None => return Answer::Usage,
    };
    let done = match arg(0) {
        Some("--play") => play(v, &args[2..]),
        Some("--fen") => position(&args[2..], v).map(|p| (String::new(), format!("{} position ok, {} legal moves", crate::name_of(v), p.legal_moves().len()))),
        Some("--best") => level(arg(2)).and_then(|level| best(level, position(&args[3..], v)?)),
        Some("--aivsai") => level(arg(2)).and_then(|level| duel(v, level, arg(3), arg(4))),
        Some("--perft") => perft(v, arg(2)),
        _ => return Answer::Usage,
    };
    match done {
        Ok((out, log)) => Answer::Done { out, log },
        Err(why) => Answer::Refused(why),
    }
}

type Done = Result<(String, String), String>;

fn level(name: Option<&str>) -> Result<Level, String> {
    name.and_then(search::level).ok_or_else(|| "the levels are easy, medium and hard".into())
}

fn position(words: &[String], v: Variant) -> Result<Position, String> {
    let fen = words.join(" ");
    Position::from_fen(&fen, v).map_err(|e| format!("position \"{fen}\": {e}"))
}

fn play(v: Variant, moves: &[String]) -> Done {
    let mut g = Game::new(v);
    for (i, m) in moves.iter().enumerate() {
        let Some(mv) = g.pos.parse_move(m) else {
            return Err(format!("move {} \"{m}\" is not legal in {}", i + 1, g.pos.fen()));
        };
        g.play(mv);
    }
    let end = g.outcome().map_or("game goes on", |o| o.text());
    Ok((format!("{}\n{end}", g.pos.fen()), format!("{} after {}: {} ({end})", crate::name_of(v), g.notation.join(" "), g.pos.fen())))
}

fn best(level: Level, p: Position) -> Done {
    let g = Game::from_position(p);
    let f = search::best_move(&g, level, Some(&now), now()).ok_or("the game is over: no move")?;
    let san = g.pos.san(f.mv);
    let log = format!("best move {san} (score {}, depth {}, {} nodes)", f.score, f.depth, f.nodes);
    Ok((san, log))
}

fn duel(v: Variant, level: Level, most: Option<&str>, seed: Option<&str>) -> Done {
    let most: usize = most.and_then(|s| s.parse().ok()).filter(|n| (1..=1000).contains(n)).ok_or("the move limit must be 1 to 1000")?;
    let seed: u64 = seed.and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut g = Game::new(v);
    let from = now();
    while g.outcome().is_none() && g.moves.len() < most {
        let Some(f) = search::best_move(&g, level, Some(&now), seed.wrapping_add(g.moves.len() as u64)) else { break };
        if !g.play(f.mv) {
            return Err(format!("the engine chose an illegal move {}", f.mv.uci()));
        }
    }
    let end = g.outcome().map_or("stopped at the move limit", |o| o.text());
    Ok((end.into(), format!("ai-vs-ai {}: {} plies in {} ms, {end}", crate::name_of(v), g.moves.len(), now() - from)))
}

fn perft(v: Variant, depth: Option<&str>) -> Done {
    let depth: u32 = depth.and_then(|s| s.parse().ok()).filter(|d| (1..=4).contains(d)).ok_or("perft depth must be 1 to 4")?;
    let n = chess_rules::perft(&Position::start(v), depth);
    Ok((n.to_string(), format!("perft {} {depth} = {n}", crate::name_of(v))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(line: &str) -> Answer {
        answer(&line.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    fn log(line: &str) -> String {
        match ask(line) {
            Answer::Done { log, .. } => log,
            Answer::Refused(why) => format!("refused: {why}"),
            Answer::Usage => "usage".into(),
        }
    }

    #[test]
    fn the_lines_that_the_tests_of_the_system_wait_for() {
        assert_eq!(log("--perft makruk 3"), "perft makruk 3 = 12012");
        assert_eq!(log("--perft chess 3"), "perft chess 3 = 8902");
        assert!(log("--play chess f3 e5 g4 Qh4").ends_with("(checkmate, black wins)"));
        assert!(log("--play chess e4 e5 Ke3").starts_with("refused: move 3 \"Ke3\" is not legal"));
        assert!(log("--play makruk e4 d5 exd5").starts_with("makruk after e4 d5 exd5:"));
        assert!(log("--play makruk e3e5").starts_with("refused: move 1 \"e3e5\" is not legal"));
        assert!(log("--fen chess 8/8/8/8/8/8/8/8 w - - 0 1").contains("each side needs exactly one king"));
        assert!(log("--fen makruk r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1").contains("bad castling rights"));
        assert!(log("--best chess medium 6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1").starts_with("best move Ra8#"));
        assert!(log("--best makruk medium 4k3/8/8/3r4/8/2N5/8/4K3 w - - 0 1").starts_with("best move Nxd5"));
        assert_eq!(log("--aivsai chess silly 10 1"), "refused: the levels are easy, medium and hard");
        assert_eq!(log("--aivsai chess easy 0 1"), "refused: the move limit must be 1 to 1000");
        assert!(log("--aivsai xiangqi easy 10 1").starts_with("refused: unknown game \"xiangqi\""));
        assert!(log("--aivsai makruk easy 6 7").starts_with("ai-vs-ai makruk: 6 plies in "));
    }

    #[test]
    fn nonsense_is_refused() {
        for line in ["", "--play", "--what chess", "--fen"] {
            assert_eq!(ask(line), Answer::Usage, "{line}");
        }
        for line in ["--best chess easy", "--perft chess 9", "--perft chess", "--best chess"] {
            assert!(matches!(ask(line), Answer::Refused(_)), "{line}");
        }
    }
}
