//! Where words begin and end, and where a line may wrap. Thai is written without spaces between
//! words, so a dictionary finds them: as few words as possible, and unknown letters cost extra.

use std::sync::LazyLock;

const LIST: &str = "/sys/dict/thai-words.txt";

/// A list of Thai words.
pub struct Dictionary {
    words: Vec<&'static str>,
    /// Letters of the longest one.
    longest: usize,
}

impl Dictionary {
    /// From a text with one word in a line.
    pub fn new(list: &'static str) -> Self {
        let mut words: Vec<&str> = list.lines().map(str::trim).filter(|w| !w.is_empty()).collect();
        words.sort_unstable();
        let longest = words.iter().map(|w| w.chars().count()).max().unwrap_or(1);
        Self { words, longest }
    }

    /// The one of the system. It is only read when some Thai has to be parted.
    pub fn system() -> &'static Self {
        static WORDS: LazyLock<Dictionary> = LazyLock::new(|| Dictionary::new(std::fs::read_to_string(LIST).unwrap_or_default().leak()));
        &WORDS
    }

    /// Where the words after the first one begin in a text that is all Thai.
    fn cuts(&self, run: &str) -> Vec<usize> {
        /// What a word costs, and a letter that is in no word.
        const COST: (u32, u32) = (10, 25);
        if self.words.is_empty() {
            return Vec::new();
        }
        let ends: Vec<usize> = run.char_indices().map(|(i, _)| i).chain([run.len()]).collect();
        let letters: Vec<char> = run.chars().collect();
        let n = letters.len();
        // The cheapest way to each letter: what it costs, and where its last word begins.
        let mut best = vec![(u32::MAX, 0); n + 1];
        best[0].0 = 0;
        for i in 0..n {
            let (cost, _) = best[i];
            if cost == u32::MAX {
                continue;
            }
            let mut reach = |to: usize, cost: u32| {
                if cost < best[to].0 {
                    best[to] = (cost, i);
                }
            };
            for to in (i + 1..=n.min(i + self.longest)).filter(|to| may_part(&letters, *to)) {
                if self.words.binary_search(&&run[ends[i]..ends[to]]).is_ok() {
                    reach(to, cost + COST.0);
                }
            }
            let next = (i + 1..=n).find(|to| may_part(&letters, *to)).unwrap_or(n);
            reach(next, cost + COST.1);
        }
        let mut cuts = Vec::new();
        let mut at = n;
        while at > 0 {
            at = best[at].1;
            cuts.push(ends[at]);
        }
        cuts.pop();
        cuts.reverse();
        cuts
    }
}

pub fn is_thai(c: char) -> bool {
    ('\u{0e01}'..='\u{0e5b}').contains(&c)
}

/// Whether it stands above, below or around the letter before it.
pub fn is_mark(c: char) -> bool {
    matches!(c, '\u{0e31}' | '\u{0e34}'..='\u{0e3a}' | '\u{0e47}'..='\u{0e4e}' | '\u{0300}'..='\u{036f}' | '\u{0eb1}' | '\u{0eb4}'..='\u{0ebc}'
        | '\u{0ec8}'..='\u{0ecd}' | '\u{200d}' | '\u{20d0}'..='\u{20ff}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
}

/// Whether a word may begin at a letter: not at a sign that belongs to the one before.
fn may_part(letters: &[char], at: usize) -> bool {
    let (Some(before), Some(c)) = (at.checked_sub(1).map(|i| letters[i]), letters.get(at)) else { return true };
    let trails = is_mark(*c) || matches!(c, '\u{0e30}' | '\u{0e32}' | '\u{0e33}' | '\u{0e45}' | '\u{0e46}' | '\u{0e2f}');
    !trails && !('\u{0e40}'..='\u{0e44}').contains(&before)
}

/// Where a line may wrap inside of Thai text. Everywhere else the shaper knows it.
pub fn breaks(text: &str, words: &Dictionary) -> Vec<usize> {
    let mut all = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find(is_thai).map(|i| from + i) {
        let end = text[start..].find(|c| !is_thai(c)).map_or(text.len(), |i| start + i);
        // After a bracket or a quote the first word stays where it is.
        if text[..start].chars().next_back().is_some_and(char::is_alphanumeric) {
            all.push(start);
        }
        all.extend(words.cuts(&text[start..end]).into_iter().map(|i| start + i));
        from = end;
    }
    all
}

/// The text with a sign that takes no room wherever Thai may wrap, for widgets that do not know
/// where Thai words end.
pub fn spaced(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains(is_thai) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() * 5 / 4);
    let mut from = 0;
    for at in breaks(text, Dictionary::system()) {
        out.push_str(&text[from..at]);
        out.push('\u{200b}');
        from = at;
    }
    out.push_str(&text[from..]);
    out.into()
}

/// The start of the letter after this place, with its marks.
pub fn after(text: &str, at: usize) -> usize {
    let mut rest = text[at..].char_indices().skip(1);
    let mut joined = false;
    let end = rest.find(|(_, c)| !std::mem::replace(&mut joined, *c == '\u{200d}') && !is_mark(*c));
    end.map_or(text.len(), |(i, _)| at + i)
}

/// The start of the letter before this place.
pub fn before(text: &str, at: usize) -> usize {
    let mut from = at;
    while let Some(c) = text[..from].chars().next_back() {
        from -= c.len_utf8();
        if !is_mark(c) && !text[..from].ends_with('\u{200d}') {
            break;
        }
    }
    from
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Word,
    Thai,
    Space,
    Other,
}

fn kind(c: char) -> Kind {
    match c {
        _ if is_thai(c) => Kind::Thai,
        '_' => Kind::Word,
        _ if c.is_alphanumeric() || is_mark(c) => Kind::Word,
        _ if c.is_whitespace() => Kind::Space,
        _ => Kind::Other,
    }
}

/// The word around a place, which a double click selects. Right after a word it is that one.
pub fn around(text: &str, at: usize, words: &Dictionary) -> (usize, usize) {
    let (mut at, next) = (at, text[at..].chars().next().map(kind));
    if let Some(c) = text[..at].chars().next_back()
        && (next.is_none() || (next != Some(kind(c)) && matches!(kind(c), Kind::Word | Kind::Thai)))
    {
        at -= c.len_utf8();
    }
    let Some(c) = text[at..].chars().next() else { return (at, at) };
    let k = kind(c);
    if k == Kind::Other {
        return (at, after(text, at));
    }
    let start = text[..at].char_indices().rev().take_while(|(_, c)| kind(*c) == k).last().map_or(at, |(i, _)| i);
    let end = text[at..].find(|c| kind(c) != k).map_or(text.len(), |i| at + i);
    if k != Kind::Thai {
        return (start, end);
    }
    let cuts = words.cuts(&text[start..end]);
    let from = cuts.iter().rev().map(|i| start + i).find(|i| *i <= at).unwrap_or(start);
    let to = cuts.iter().map(|i| start + i).find(|i| *i > at).unwrap_or(end);
    (from, to)
}

/// Where Ctrl and the right arrow go: the start of the next word.
pub fn next_word(text: &str, at: usize, words: &Dictionary) -> usize {
    let Some(c) = text[at..].chars().next() else { return at };
    let end = if kind(c) == Kind::Thai {
        // The word that begins here, also when the caret is right after another one.
        let end = text[at..].find(|c| !is_thai(c)).map_or(text.len(), |i| at + i);
        words.cuts(&text[at..end]).first().map_or(end, |i| at + i)
    } else {
        text[at..].find(|x| kind(x) != kind(c)).map_or(text.len(), |i| at + i)
    };
    text[end..].find(|c| kind(c) != Kind::Space).map_or(text.len(), |i| end + i)
}

/// Where Ctrl and the left arrow go: the start of this word or the one before.
pub fn last_word(text: &str, at: usize, words: &Dictionary) -> usize {
    let end = text[..at].trim_end().len();
    if end == 0 { 0 } else { around(text, before(text, end), words).0 }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn some() -> Dictionary {
        Dictionary::new("ฉัน\nกิน\nข้าว\nแมว\nนอน\nบน\nโต๊ะ\nภาษา\nไทย\nสวัสดี")
    }

    fn parts(text: &str) -> Vec<&str> {
        let mut from = 0;
        let ends = breaks(text, &some()).into_iter().chain([text.len()]);
        ends.map(|i| &text[std::mem::replace(&mut from, i)..i]).collect()
    }

    #[test]
    fn thai_wraps_between_words() {
        assert_eq!(parts("ฉันกินข้าว"), ["ฉัน", "กิน", "ข้าว"]);
        assert_eq!(parts("แมวนอนบนโต๊ะ"), ["แมว", "นอน", "บน", "โต๊ะ"]);
        // A name that is in no dictionary does not hide the words around it.
        assert_eq!(parts("ฉันฮุฮุกิน").first(), Some(&"ฉัน"));
        assert_eq!(parts("(ภาษาไทย) ok"), ["(ภาษา", "ไทย) ok"]);
        assert_eq!(parts("no thai"), ["no thai"]);
        assert!(breaks("ฉันกิน", &Dictionary::new("")).is_empty());
    }

    #[test]
    fn letters_keep_their_marks() {
        let text = "ที่นี่e\u{301}x";
        let mut stops = vec![0];
        while stops[stops.len() - 1] < text.len() {
            stops.push(after(text, stops[stops.len() - 1]));
        }
        let back: Vec<usize> = std::iter::successors(Some(text.len()), |i| (*i > 0).then(|| before(text, *i))).collect();
        assert_eq!(stops.len(), 5);
        assert_eq!(back.into_iter().rev().collect::<Vec<_>>(), stops);
        // A family is one picture of several people.
        let family = "👨\u{200d}👩\u{200d}👧!";
        assert_eq!((after(family, 0), before(family, family.len() - 1)), (family.len() - 1, 0));
    }

    #[test]
    fn a_double_click_selects_a_word() {
        let d = some();
        let word = |text: &'static str, at: usize| {
            let (a, b) = around(text, at, &d);
            &text[a..b]
        };
        assert_eq!(word("alpha beta_2 x", 8), "beta_2");
        assert_eq!(word("alpha beta", 5), "alpha", "right after a word");
        assert_eq!(word("alpha beta", 10), "beta", "at the end");
        assert_eq!(word("a + b", 2), "+");
        assert_eq!(word("แมวกินข้าว", "แมวก".len()), "กิน");
        assert_eq!(word("", 0), "");
    }

    #[test]
    fn the_caret_goes_by_words() {
        let d = some();
        let text = "one  two, แมวกิน";
        let mut at = 0;
        let mut stops = Vec::new();
        while at < text.len() {
            at = next_word(text, at, &d);
            stops.push(at);
        }
        assert_eq!(stops, [5, 8, 10, 10 + "แมว".len(), text.len()]);
        assert_eq!(last_word(text, text.len(), &d), 10 + "แมว".len());
        assert_eq!((last_word(text, 7, &d), last_word(text, 5, &d), last_word("  x", 2, &d)), (5, 0, 0));
    }
}
