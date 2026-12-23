//! Sums whose answers are whole and never below zero.

#[derive(Clone, Copy)]
pub struct Question {
    a: i64,
    b: i64,
    op: char,
}

impl Question {
    pub fn answer(&self) -> i64 {
        match self.op {
            '+' => self.a + self.b,
            '−' => self.a - self.b,
            '×' => self.a * self.b,
            _ => self.a / self.b,
        }
    }
    pub fn text(&self) -> String {
        format!("{} {} {} =", self.a, self.op, self.b)
    }
}

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo + 1) as u64) as i64
    }
}

/// A question of `kind` (0 add, 1 subtract, 2 multiply, 3 divide, 4 mix) at
/// `level` (0..2). Subtraction never goes below zero; division is exact.
pub fn question(kind: usize, level: usize, rng: &mut Rng) -> Question {
    let kind = if kind == 4 { (rng.next() % 4) as usize } else { kind };
    let max = [10, 50, 500][level.min(2)];
    let table = [5, 10, 12][level.min(2)];
    match kind {
        0 => Question { a: rng.range(0, max), b: rng.range(0, max), op: '+' },
        1 => {
            let a = rng.range(0, max);
            Question { a, b: rng.range(0, a), op: '−' }
        }
        2 => Question { a: rng.range(1, table), b: rng.range(1, table), op: '×' },
        _ => {
            let b = rng.range(1, table);
            Question { a: b * rng.range(0, table), b, op: '÷' }
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    let nums: Vec<Option<u64>> = args.iter().skip(1).map(|s| s.parse().ok()).collect();
    let (Some("--round"), [Some(kind), Some(level), Some(seed)]) = (args.first().map(|s| s.as_str()), nums.as_slice()) else {
        println!("usage: mathquiz --round KIND(0-4) LEVEL(0-2) SEED");
        return 2;
    };
    if *kind > 4 || *level > 2 {
        crate::log("refused: the kind is 0-4 and the level 0-2");
        return 1;
    }
    let mut rng = Rng(seed | 1);
    let mut ok = true;
    for _ in 0..10 {
        let q = question(*kind as usize, *level as usize, &mut rng);
        let a = q.answer();
        ok &= a >= 0 && (q.op != '÷' || a * q.b == q.a);
        println!("{} {}", q.text(), a);
    }
    crate::log(&format!("round of 10, answers whole and not negative: {ok}"));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_whole_and_never_below_zero() {
        let mut rng = Rng(5);
        for i in 0..3000 {
            let q = question(i % 5, i % 3, &mut rng);
            assert!(q.answer() >= 0 && (q.op != '÷' || q.answer() * q.b == q.a), "{}", q.text());
        }
    }
}
