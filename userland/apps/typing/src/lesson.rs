//! The lines to type, and how well somebody types them.

pub const EN: [&str; 8] = [
    "the quick brown fox jumps over the lazy dog",
    "a journey of a thousand miles begins with one step",
    "practice makes progress, not perfection",
    "pack my box with five dozen liquor jugs",
    "every keyboard has home keys under your fingers",
    "small steps every day add up to big changes",
    "type slowly and accurately before you type fast",
    "how vexingly quick daft zebras jump",
];
pub const TH: [&str; 6] =
    ["ฟหกด่าสว ฟหกด่าสว", "สวัสดีครับ ยินดีต้อนรับ", "ฝึกพิมพ์ทุกวันจะเร็วขึ้น", "ภาษาไทยเป็นภาษาที่สวยงาม", "ค่อย ๆ พิมพ์ให้ถูกก่อนแล้วค่อยเร็ว", "แป้นเหย้าอยู่ใต้นิ้วมือเสมอ"];

/// (words per minute, accuracy in percent) for `typed` against `target` in `ms`.
pub fn score(target: &[char], typed: &[char], errors: usize, ms: u64) -> (u32, u32) {
    let right = typed.iter().zip(target).filter(|(a, b)| a == b).count();
    let wpm = (right as u64 * 60_000 / 5).checked_div(ms).unwrap_or(0) as u32;
    let keys = typed.len() + errors;
    let acc = ((keys - errors.min(keys)) * 100).checked_div(keys).unwrap_or(100) as u32;
    (wpm, acc)
}

/// Thai vowel and tone marks that sit above or below the letter before them.
pub fn is_mark(c: char) -> bool {
    matches!(c, '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}')
}

pub fn run(args: &[String]) -> i32 {
    let (Some("--score"), Some(target), Some(typed), Some(secs)) =
        (args.first().map(|s| s.as_str()), args.get(1), args.get(2), args.get(3).and_then(|s| s.parse::<u64>().ok()))
    else {
        println!("usage: typing --score TARGET TYPED SECONDS");
        return 2;
    };
    let t: Vec<char> = target.chars().collect();
    let y: Vec<char> = typed.chars().collect();
    let errors = y.iter().zip(&t).filter(|(a, b)| a != b).count();
    let (wpm, acc) = score(&t, &y, errors, secs * 1000);
    crate::log(&format!("{wpm} words per minute, {acc}% accurate"));
    0
}

pub struct Lesson {
    pub target: Vec<char>,
    pub typed: Vec<char>,
    pub errors: usize,
    pub first_ms: Option<u64>,
    pub done_ms: Option<u64>,
    pub index: usize,
}

impl Lesson {
    pub fn new(lines: &[&str], index: usize) -> Lesson {
        Lesson { target: lines[index % lines.len()].chars().collect(), typed: Vec::new(), errors: 0, first_ms: None, done_ms: None, index }
    }
    pub fn elapsed(&self) -> u64 {
        match self.first_ms {
            Some(t0) => self.done_ms.unwrap_or_else(rt::time::uptime_ms) - t0,
            None => 0,
        }
    }

    /// Takes a typed character. Returns whether the line is done with it.
    pub fn press(&mut self, c: char, now: u64) -> bool {
        if self.done_ms.is_some() || c.is_control() {
            return false;
        }
        self.first_ms.get_or_insert(now);
        self.errors += usize::from(self.target.get(self.typed.len()) != Some(&c));
        self.typed.push(c);
        let done = self.typed.len() >= self.target.len();
        self.done_ms = done.then_some(now);
        done
    }

    /// The parts that are drawn as one: a letter with its marks.
    pub fn clusters(&self) -> Vec<std::ops::Range<usize>> {
        let starts: Vec<usize> = (0..self.target.len()).filter(|&i| i == 0 || !is_mark(self.target[i])).collect();
        starts.iter().enumerate().map(|(k, &a)| a..starts.get(k + 1).copied().unwrap_or(self.target.len())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_and_accuracy() {
        let t: Vec<char> = "hello world".chars().collect();
        assert_eq!(score(&t[..10], &t[..10], 0, 2000), (60, 100));
        assert_eq!(score(&t, &[], 0, 0), (0, 100));
        assert_eq!(score(&t[..2], &['h', 'x'], 1, 60_000), (0, 66));
    }

    #[test]
    fn a_line_is_done_when_it_is_full() {
        let mut l = Lesson::new(&["ab"], 5);
        assert!(!l.press('x', 100) && l.press('b', 1100) && !l.press('c', 1200));
        assert_eq!((l.errors, l.typed.len(), l.elapsed()), (1, 2, 1000));
    }

    #[test]
    fn thai_marks_stay_on_their_letter() {
        let l = Lesson::new(&["ที่นี่"], 0);
        assert_eq!(l.clusters(), [0..3, 3..6]);
    }
}
