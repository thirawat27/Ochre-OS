//! Passwords from the random numbers of the system, never from a weaker source.

pub(crate) const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
pub(crate) const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
pub(crate) const DIGITS: &str = "0123456789";
pub(crate) const SYMBOLS: &str = "!#$%&*+-=?@^_~";
/// Letters and digits that are easy to mix up (0 O o, 1 l I).
pub(crate) const LOOKALIKE: &str = "0Oo1lI";

/// A random index below `n` with no bias.
fn below(n: usize) -> usize {
    debug_assert!(n > 0 && n <= 256);
    let limit = 256 - 256 % n;
    loop {
        let mut b = [0u8; 1];
        rt::random_fill(&mut b);
        if (b[0] as usize) < limit {
            return b[0] as usize % n;
        }
    }
}

pub(crate) fn alphabet(lower: bool, upper: bool, digits: bool, symbols: bool, no_lookalike: bool) -> Vec<char> {
    let mut v: Vec<char> = Vec::new();
    for (on, set) in [(lower, LOWER), (upper, UPPER), (digits, DIGITS), (symbols, SYMBOLS)] {
        if on {
            v.extend(set.chars().filter(|c| !no_lookalike || !LOOKALIKE.contains(*c)));
        }
    }
    v
}

pub(crate) fn make(len: usize, set: &[char]) -> String {
    (0..len).map(|_| set[below(set.len())]).collect()
}

pub(crate) fn bits(len: usize, set: usize) -> f32 {
    if set < 2 {
        return 0.0;
    }
    len as f32 * (set as f32).log2()
}

pub fn run(args: &[String]) -> i32 {
    if args.first().map(|s| s.as_str()) != Some("--make") {
        println!("usage: passgen --make LENGTH [a A 1 #]");
        return 2;
    }
    let Some(len) = args.get(1).and_then(|s| s.parse::<usize>().ok()).filter(|n| (4..=128).contains(n)) else {
        crate::log("refused: the length must be 4 to 128");
        return 1;
    };
    let sets = args.get(2).map(|s| s.as_str()).unwrap_or("aA1");
    let set = alphabet(sets.contains('a'), sets.contains('A'), sets.contains('1'), sets.contains('#'), false);
    if set.is_empty() {
        crate::log("refused: no characters chosen");
        return 1;
    }
    let p = make(len, &set);
    println!("{p}");
    let ok = p.chars().count() == len && p.chars().all(|c| set.contains(&c));
    crate::log(&format!("made {} characters from {} ({:.0} bits), all from the set: {ok}", len, set.len(), bits(len, set.len())));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_hold_only_what_was_chosen() {
        let set = alphabet(true, false, true, false, true);
        let p = make(500, &set);
        assert_eq!(p.chars().count(), 500);
        assert!(p.chars().all(|c| set.contains(&c) && !LOOKALIKE.contains(c) && !c.is_uppercase()));
        assert!(alphabet(false, false, false, false, false).is_empty());
    }

    #[test]
    fn every_character_can_come() {
        let mut seen = [false; 76];
        (0..5000).for_each(|_| seen[below(76)] = true);
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn strength_in_bits() {
        assert!((bits(24, 62) - 142.9).abs() < 0.1);
        assert_eq!((bits(20, 1), bits(20, 0)), (0.0, 0.0));
    }
}
