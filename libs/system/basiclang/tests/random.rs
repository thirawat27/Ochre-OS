//! Scripts that nobody wrote: whatever they are, there is an answer and no panic.

mod common;

use basiclang::words;
use common::{Fake, play};

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn run(source: &str) {
    let mut f = Fake::typing(&["1", "a, b", "", "-5"]);
    f.patience = Some(40);
    f.put("/home/a", "1, 2\nx\n");
    _ = play(source, &["r.bas", "a"], &mut f);
}

const EXAMPLES: [&str; 4] = [
    include_str!("../../../../assets/basic/backup.bas"),
    include_str!("../../../../assets/basic/number.bas"),
    include_str!("../../../../assets/basic/words.bas"),
    include_str!("../../../../assets/basic/guess.bas"),
];

#[test]
fn random_words() {
    let mut bits: Vec<String> = words::groups().into_iter().flat_map(|g| g.1).map(str::to_owned).collect();
    let signs = "\n \n \n : ( ( ) ) , , ; = = + - * / \\ ^ & < > <> += #1 # a a$ b b$ a( a$( a(1) a$(1) f f( s \"\" \"a\" \"ก\" 0 1 2 -1 9 1E9 1E300 0.5 &H ' _ THEN ELSE ELSEIF \
                 TO STEP NEXT WEND LOOP UNTIL CASE IS CATCH OR XOR NOT PRESERVE FOR IF THEN\n END\u{20}IF END\u{20}SUB END\u{20}SELECT AS INPUT x: 10 GOTO\u{20}x";
    bits.extend(signs.split(' ').map(str::to_owned));
    bits.extend(
        ["SUB s(a)\n", "END SUB\n", "FUNCTION f(a)\n", "END FUNCTION\n", "TRY\n", "END TRY\n", "DIM a(3), a$(3)\n", "FOR i = 1 TO 3\n", "\nx:\n"]
            .map(str::to_owned),
    );
    let mut d = Dice(0x1234_5678_9abc_def1);
    for _ in 0..60_000 {
        let n = d.roll(14) + 1;
        let s: Vec<&str> = (0..n).map(|_| bits[d.roll(bits.len())].as_str()).collect();
        run(&s.join(" "));
    }
}

/// Real scripts with parts missing, twice or in another place get further than random ones.
#[test]
fn broken_scripts() {
    let mut d = Dice(99);
    let more = "SUB s(n)\nIF n > 0 THEN s n - 1\nEND SUB\ns 5\nDIM a(5)\nOPEN \"a\" FOR INPUT AS #1\nWHILE NOT EOF(1)\nINPUT #1, x$\nPRINT x$, TAB(5); 1\nWEND\nCLOSE\nTRY\nPRINT a(9)\nCATCH\nPRINT ERR$\nEND TRY\nGOSUB q\nREAD z\nEND\nq: RETURN\nDATA 4\n";
    for i in 0..30_000 {
        let source = if i % 5 == 4 { more } else { EXAMPLES[i % 5] };
        let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
        for _ in 0..d.roll(4) + 1 {
            let (a, b) = (d.roll(lines.len()), d.roll(lines.len()));
            match d.roll(5) {
                0 => _ = lines.remove(a),
                1 => lines.swap(a, b),
                2 => {
                    let l = lines[a].clone();
                    lines.insert(b, l);
                }
                _ => {
                    let mut w: Vec<&str> = lines[a].split(' ').collect();
                    let (x, y) = (d.roll(w.len()), d.roll(w.len()));
                    if d.roll(2) == 0 {
                        w.swap(x, y)
                    } else {
                        _ = w.remove(x)
                    }
                    lines[a] = w.join(" ");
                }
            }
            if lines.is_empty() {
                break;
            }
        }
        run(&lines.join("\n"));
    }
}

#[test]
fn random_characters() {
    let all: Vec<char> = "aZ$%\"'&HB_:.,;()#=<>+-*/\\^ \n\t0919eE\u{e34}ก€😀\u{0}\u{feff}@[".chars().collect();
    let mut d = Dice(7);
    for _ in 0..60_000 {
        let n = d.roll(30);
        run(&(0..n).map(|_| all[d.roll(all.len())]).collect::<String>());
    }
}
