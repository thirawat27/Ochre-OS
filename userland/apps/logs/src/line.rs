//! Lines of the log: when, who, what, and how bad it is.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// The log has no levels of its own, so they come from the words of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Usual,
    Warning,
    Error,
}

const ERRORS: [&str; 9] = ["panic", "fail", "killed", "error", "crash", "fault", "corrupt", "damaged", "fatal"];
const WARNINGS: [&str; 11] = ["warn", "cannot", "refused", "denied", "timeout", "timed out", "retry", "unsupported", "not shut down", "missing", "lost"];

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// As it was read.
    pub text: String,
    /// Since the start of the computer, in seconds.
    pub time: Option<f64>,
    /// The part of the system, or the program.
    pub source: String,
    /// Where the message begins in the text.
    pub message: usize,
    pub level: Level,
    /// Stays the same when lines before it go away.
    pub key: u64,
}

fn level(text: &str) -> Level {
    let low = format!(" {}", text.to_lowercase());
    // "0 errors" and "no errors" are good news.
    let low = ["no errors", "no error", " 0 errors", " 0 failed", "without error"].iter().fold(low, |t, good| t.replace(good, ""));
    if ERRORS.iter().any(|w| low.contains(w)) {
        Level::Error
    } else if WARNINGS.iter().any(|w| low.contains(w)) {
        Level::Warning
    } else {
        Level::Usual
    }
}

fn split(text: &str) -> (Option<f64>, String, usize) {
    let head = text.strip_prefix('[').and_then(|t| t.split_once("] ")).and_then(|(t, rest)| Some((t.trim().parse::<f64>().ok()?, rest)));
    let (time, rest) = head.map_or((None, text), |(t, rest)| (Some(t), rest));
    // A source is one word before a colon.
    let named = time.and_then(|_| rest.split_once(": ")).filter(|(s, _)| !s.is_empty() && s.len() <= 24 && !s.contains(char::is_whitespace));
    match named {
        Some((source, message)) => (time, source.into(), text.len() - message.len()),
        None => (time, String::new(), text.len() - rest.len()),
    }
}

pub fn read(text: &str) -> Vec<Line> {
    let mut seen: HashMap<u64, u64> = HashMap::new();
    let one = |t: &str| {
        let mut h = DefaultHasher::new();
        t.hash(&mut h);
        let n = seen.entry(h.finish()).or_default();
        *n += 1;
        n.hash(&mut h);
        let (time, source, message) = split(t);
        Line { text: t.into(), time, source, message, level: level(&t[message..]), key: h.finish() }
    };
    text.lines().filter(|l| !l.trim().is_empty()).map(one).collect()
}

/// Which lines are shown.
#[derive(Default)]
pub struct Filter {
    /// All, warnings and errors, or errors only.
    pub least: usize,
    pub source: Option<String>,
    pub search: String,
}

impl Filter {
    /// The places of the lines that fit.
    pub fn of(&self, all: &[Line]) -> Vec<usize> {
        let least = [Level::Usual, Level::Warning, Level::Error][self.least.min(2)];
        let search = self.search.to_lowercase();
        let fits = |l: &Line| {
            l.level >= least && self.source.as_ref().is_none_or(|s| *s == l.source) && (search.is_empty() || l.text.to_lowercase().contains(&search))
        };
        all.iter().enumerate().filter(|(_, l)| fits(l)).map(|(i, _)| i).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "[    0.120000] net: link is up\n[    1.500000] proc: cannot start x\n\n[   12.000001] (files) killed: panic\n[   12.100000] disk: 0 errors, no error found\nplain\n";

    #[test]
    fn a_line_has_a_time_a_source_and_a_message() {
        let all = read(LOG);
        assert_eq!(all.len(), 5);
        assert_eq!((all[0].time, all[0].source.as_str(), &all[0].text[all[0].message..]), (Some(0.12), "net", "link is up"));
        assert_eq!((all[2].source.as_str(), &all[2].text[all[2].message..]), ("", "(files) killed: panic"));
        assert_eq!((all[4].time, all[4].message), (None, 0));
        assert_eq!(all.iter().map(|l| l.level).collect::<Vec<_>>(), [Level::Usual, Level::Warning, Level::Error, Level::Usual, Level::Usual]);
    }

    #[test]
    fn odd_lines_do_no_harm() {
        for t in ["[", "[] ", "[x] a: b", "[1.0] : ", "[1.0] ก: ข", "] [", "[ 1e999] a"] {
            let l = &read(t)[0];
            assert!(l.text.is_char_boundary(l.message));
        }
    }

    #[test]
    fn a_key_stays_when_the_start_of_the_log_is_gone() {
        let (all, rest) = (read(LOG), read(LOG.split_once('\n').unwrap().1));
        assert_eq!(all[1].key, rest[0].key);
        let twice = read("a\na");
        assert_ne!(twice[0].key, twice[1].key);
    }

    #[test]
    fn filters_work_together() {
        let all = read(LOG);
        assert_eq!(Filter::default().of(&all).len(), 5);
        assert_eq!(Filter { least: 1, ..Default::default() }.of(&all), [1, 2]);
        assert_eq!(Filter { least: 2, search: "FILES".into(), ..Default::default() }.of(&all), [2]);
        assert_eq!(Filter { source: Some("net".into()), ..Default::default() }.of(&all), [0]);
    }
}
