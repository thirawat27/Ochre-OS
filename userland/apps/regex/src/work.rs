//! Looks for a pattern in a text, away from the window: a pattern can be slow, but never endless.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use notepad::buffer::{Pos, pos};

use crate::engine::{Places, Regex};

/// More matches than this are not listed.
pub const MOST: usize = 5000;
/// Older questions that may still be on their way to an end.
const MOST_AT_ONCE: usize = 4;
/// The text after replacing does not get longer than this.
const LONGEST: usize = 1 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    pub pattern: String,
    /// Large and small letters are the same.
    pub any_case: bool,
    /// Every line is a text of its own, as for `grep` and `sed`.
    pub by_line: bool,
    pub text: Arc<str>,
    pub new: String,
}

/// A part of the text: where it is in the lines, and in bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub from: Pos,
    pub to: Pos,
    pub bytes: (usize, usize),
}

#[derive(Debug, Default)]
pub struct Answer {
    /// Every match, and after it its groups. A group that took no part is missing.
    pub found: Vec<Vec<Option<Part>>>,
    /// There are more than [`MOST`].
    pub more: bool,
    pub replaced: String,
    /// The end of the replaced text is missing.
    pub cut: bool,
}

/// Puts the parts of a match in a new text: `&` and `\0` are all of it, `\1` to `\9` its groups.
fn fill(out: &mut String, new: &str, text: &str, places: &Places) {
    let mut signs = new.chars();
    let group = |out: &mut String, n: usize| {
        if let Some((Some(a), Some(b))) = places.get(2 * n).copied().zip(places.get(2 * n + 1).copied()) {
            out.push_str(&text[a..b]);
        }
    };
    while let Some(c) = signs.next() {
        match c {
            '&' => group(out, 0),
            '\\' => match signs.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(d) if d.is_ascii_digit() => group(out, d as usize - '0' as usize),
                Some(c) => out.push(c),
                None => out.push('\\'),
            },
            c => out.push(c),
        }
    }
}

/// Answers a question, or nothing when `old` tells that nobody waits for it.
pub fn answer(q: &Question, old: &dyn Fn() -> bool) -> Option<Result<Answer, String>> {
    let mut a = Answer::default();
    if q.pattern.is_empty() {
        a.replaced = q.text.to_string();
        return Some(Ok(a));
    }
    let regex = match Regex::new(&q.pattern, true, !q.any_case) {
        Ok(r) => r,
        Err(e) => return Some(Err(e)),
    };
    let starts: Vec<usize> = std::iter::once(0).chain(q.text.match_indices('\n').map(|m| m.0 + 1)).collect();
    let place = |at: usize| {
        let line = starts.partition_point(|s| *s <= at) - 1;
        pos(line, at - starts[line])
    };
    let mut from = 0;
    let texts: Vec<&str> = if q.by_line { q.text.split('\n').collect() } else { vec![&q.text] };
    for (i, text) in texts.iter().enumerate() {
        if i > 0 {
            a.replaced.push('\n');
        }
        let mut done = 0;
        if !a.more {
            for m in regex.all(text) {
                if old() {
                    return None;
                }
                if a.found.len() == MOST {
                    a.more = true;
                    break;
                }
                let part = |p: &[Option<usize>]| p[0].zip(p[1]).map(|(b, e)| Part { from: place(from + b), to: place(from + e), bytes: (from + b, from + e) });
                a.found.push(m.chunks(2).map(part).collect());
                if let (Some(b), Some(e)) = (m[0], m[1])
                    && a.replaced.len() < LONGEST
                {
                    a.replaced.push_str(&text[done..b]);
                    fill(&mut a.replaced, &q.new, text, &m);
                    done = e;
                }
            }
        }
        if old() {
            return None;
        }
        a.replaced.push_str(&text[done..]);
        from += text.len() + 1;
    }
    if a.replaced.len() > LONGEST {
        a.cut = true;
        a.replaced.truncate(a.replaced.floor_char_boundary(LONGEST));
    }
    Some(Ok(a))
}

/// Asks in threads, and only the newest question counts.
#[derive(Default)]
pub struct Asker {
    newest: Arc<AtomicU64>,
    running: Arc<()>,
}

impl Asker {
    /// Returns whether there was room for the question. If not, one of the old ones has to end.
    pub fn ask(&self, q: Question, done: impl FnOnce(Option<Result<Answer, String>>) + Send + 'static) -> bool {
        if Arc::strong_count(&self.running) > MOST_AT_ONCE {
            return false;
        }
        let me = self.newest.fetch_add(1, Ordering::Relaxed) + 1;
        let (newest, running) = (self.newest.clone(), self.running.clone());
        std::thread::spawn(move || {
            let a = answer(&q, &|| newest.load(Ordering::Relaxed) != me);
            // It makes room before it tells that it has ended.
            drop(running);
            done(a);
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(pattern: &str, text: &str, new: &str) -> Question {
        Question { pattern: pattern.into(), any_case: false, by_line: true, text: text.into(), new: new.into() }
    }

    fn get(q: &Question) -> Answer {
        answer(q, &|| false).unwrap().unwrap()
    }

    #[test]
    fn matches_know_their_lines_and_groups() {
        let a = get(&ask("(ก|b)(x)?", "ab\nกx b", r"[\1\2]"));
        let first = a.found[1][0].unwrap();
        assert_eq!((a.found.len(), first.from, first.to, first.bytes), (3, pos(1, 0), pos(1, 4), (3, 7)));
        assert!(a.found[0][2].is_none() && a.found[1][2].is_some());
        assert_eq!(a.replaced, "a[b]\n[กx] [b]");
    }

    #[test]
    fn lines_are_texts_of_their_own_or_not() {
        let mut q = ask("^a$", "a\na", "-");
        assert_eq!(get(&q).replaced, "-\n-");
        q.by_line = false;
        assert_eq!(get(&q).replaced, "a\na");
        q.pattern = "a\\na".into();
        assert_eq!(get(&q).replaced, "-");
        (q.pattern, q.any_case) = ("A".into(), true);
        assert_eq!(get(&q).found.len(), 2);
    }

    #[test]
    fn new_texts_take_parts_of_the_old() {
        for (new, out) in [("&&", "abab"), (r"\2\1", "ba"), (r"\0\9", "ab"), (r"\&\\", r"&\"), (r"x\n\t", "x\n\t"), ("\\", "\\"), ("", "")] {
            assert_eq!(get(&ask("(a)(b)", "ab", new)).replaced, out, "{new}");
        }
    }

    #[test]
    fn empty_and_wrong_patterns_do_no_harm() {
        assert_eq!(get(&ask("", "a\n", "x")).replaced, "a\n");
        assert_eq!(get(&ask("x*", "ก\n", "-")).replaced, "-ก-\n-");
        assert!(answer(&ask("(", "a", ""), &|| false).unwrap().is_err());
        assert!(get(&ask("a", "", "")).found.is_empty());
    }

    #[test]
    fn there_are_limits_and_old_questions_end() {
        let q = ask("a", &"a".repeat(MOST + 5), "bb");
        let a = get(&q);
        assert_eq!((a.found.len(), a.more, a.replaced.len()), (MOST, true, 2 * MOST + 5));
        assert!(answer(&q, &|| true).is_none());
        let a = get(&ask("a", &"a\n".repeat(4000), &"x".repeat(1000)));
        assert!(a.cut && a.replaced.len() == LONGEST);
        // This one never ends in engines that try one way after the other.
        assert!(get(&ask("^(a|a)*b$", &"a".repeat(2000), "")).found.is_empty());
    }
}
