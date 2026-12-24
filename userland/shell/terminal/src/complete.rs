//! What a word that was begun could become.

use crate::builtins::NAMES;
use crate::edit::Line;
use crate::lang::{self, World, quote};
use crate::shell::{Shell, programs};
use crate::words;

/// More would not help to find one.
const MOST: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// What goes into the line, in quotes if it needs them.
    pub text: String,
    /// What the list shows.
    pub shown: String,
}

/// The list below the line while one chooses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    /// Where the word begins.
    pub start: usize,
    pub all: Vec<Candidate>,
    pub at: Option<usize>,
}

/// Completes the word before the caret as far as it is clear. What is left to choose is returned.
pub fn complete(line: &mut Line, shell: &Shell) -> Option<Choices> {
    let before = &line.text[..line.caret];
    let typed = lang::typed(before, shell);
    let all = if typed.command && !typed.word.contains('/') { commands(&typed.word, shell) } else { files(&typed.word, shell) };
    match all.as_slice() {
        [] => None,
        [one] => {
            // A folder is seldom all that one wants.
            let end = if typed.command && !one.text.ends_with('/') { " " } else { "" };
            line.replace_from(typed.start, &format!("{}{end}", one.text));
            None
        }
        _ => {
            let same = common(&all);
            if same.len() > before.len() - typed.start {
                line.replace_from(typed.start, &same);
            }
            Some(Choices { start: typed.start, all, at: None })
        }
    }
}

impl Choices {
    /// Puts the next one into the line.
    pub fn step(&mut self, line: &mut Line, back: bool) {
        let n = self.all.len();
        let at = match (self.at, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.at = Some(at);
        line.replace_from(self.start.min(line.caret), &self.all[at].text);
    }
}

/// What all begin with.
fn common(all: &[Candidate]) -> String {
    let mut same = all[0].text.as_str();
    for c in &all[1..] {
        let n = same.char_indices().zip(c.text.chars()).find(|((_, a), b)| a != b).map_or(same.len().min(c.text.len()), |((i, _), _)| i);
        same = &same[..n];
    }
    // Half of `\ ` would mean something else.
    same.strip_suffix('\\').filter(|s| !s.ends_with('\\')).unwrap_or(same).to_owned()
}

fn commands(word: &str, shell: &Shell) -> Vec<Candidate> {
    let mut names: Vec<String> = NAMES.iter().filter(|n| n.len() > 1).map(|n| (*n).to_owned()).chain(shell.aliases.keys().cloned()).collect();
    names.extend(programs(shell));
    // Those in Thai only where one is begun: nobody could type them otherwise.
    names.extend(words::all().flat_map(|w| w.names.iter().chain(if word.is_empty() { &[] } else { w.thai })).map(|n| (*n).to_owned()));
    for folder in ["", basic::FOLDER] {
        names.extend(shell.list(folder).into_iter().filter(|(n, is_folder)| !is_folder && basic::is_script(n)).map(|(n, _)| n));
    }
    names.retain(|n| n.starts_with(word));
    names.sort();
    names.dedup();
    names.truncate(MOST);
    names.into_iter().map(|n| Candidate { text: quote(&n), shown: n }).collect()
}

fn files(word: &str, shell: &Shell) -> Vec<Candidate> {
    let (folder, begun) = word.rfind('/').map_or(("", word), |i| word.split_at(i + 1));
    let mut names = shell.list(folder);
    names.retain(|(n, _)| n.starts_with(begun) && (begun.starts_with('.') || !n.starts_with('.')));
    names.sort();
    names.truncate(MOST);
    let end = |is_folder: bool| if is_folder { "/" } else { "" };
    names.into_iter().map(|(n, d)| Candidate { text: format!("{}{}", quote(&format!("{folder}{n}")), end(d)), shown: format!("{n}{}", end(d)) }).collect()
}

/// Puts a line typed before, or after it, into the line. `at` has where that was, and what was typed.
pub fn walk(line: &mut Line, at: &mut Option<(usize, String)>, all: &[String], back: bool) {
    let (from, begun) = at.clone().unwrap_or_else(|| (all.len(), line.text.clone()));
    match earlier(all, from, &begun, back) {
        Some(i) => {
            line.set(&all[i]);
            *at = Some((i, begun));
        }
        None if !back && at.is_some() => {
            line.set(&begun);
            *at = None;
        }
        None => {}
    }
}

/// The last line typed before that begins like this one, for the arrow keys.
pub fn earlier(all: &[String], from: usize, begins: &str, back: bool) -> Option<usize> {
    let fits = |i: &usize| all[*i].starts_with(begins) && all.get(from).is_none_or(|now| now != &all[*i]);
    if back { (0..from.min(all.len())).rev().find(fits) } else { (from + 1..all.len()).find(fits) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(s: &str) -> Candidate {
        Candidate { text: s.into(), shown: s.into() }
    }

    fn line(s: &str) -> Line {
        let mut l = Line::default();
        l.set(s);
        l
    }

    #[test]
    fn what_all_begin_with() {
        let same = |all: &[&str]| common(&all.iter().map(|s| candidate(s)).collect::<Vec<_>>());
        assert_eq!(same(&["shutdown", "shot"]), "sh");
        assert_eq!(same(&["a", "b"]), "");
        assert_eq!(same(&["ab", "ab"]), "ab");
        assert_eq!(same(&["กา", "กิ"]), "ก");
        assert_eq!(same(&["a\\ b", "a\\$"]), "a");
    }

    #[test]
    fn commands_are_completed() {
        let shell = Shell::new("/nowhere", "me");
        let mut l = line("shut");
        assert_eq!(complete(&mut l, &shell), None);
        assert_eq!(l.text, "shutdown ");
        let mut l = line("hi");
        assert_eq!(complete(&mut l, &shell), None);
        assert_eq!(l.text, "history ");
        let mut l = line("ls | re");
        let c = complete(&mut l, &shell).unwrap();
        assert_eq!((l.text.as_str(), c.start), ("ls | re", 5));
        assert!(c.all.iter().any(|c| c.text == "readlink"));
        let mut l = line("zzz");
        assert_eq!(complete(&mut l, &shell), None);
        assert_eq!(l.text, "zzz");
    }

    #[test]
    fn choices_go_round() {
        let mut l = line("cat ");
        let mut c = Choices { start: 4, all: vec![candidate("one"), candidate("two")], at: None };
        for want in ["cat one", "cat two", "cat one"] {
            c.step(&mut l, false);
            assert_eq!(l.text, want);
        }
        c.step(&mut l, true);
        assert_eq!(l.text, "cat two");
    }

    #[test]
    fn earlier_lines_begin_the_same() {
        let all: Vec<String> = ["ls", "cd /", "ls -l", "ls -l"].map(Into::into).into();
        assert_eq!(earlier(&all, 4, "", true), Some(3));
        assert_eq!(earlier(&all, 3, "", true), Some(1), "the same line twice is one");
        assert_eq!(earlier(&all, 4, "cd", true), Some(1));
        assert_eq!(earlier(&all, 1, "", false), Some(2));
        assert_eq!(earlier(&all, 0, "", true), None);
        assert_eq!(earlier(&all, 3, "", false), None);
        assert_eq!(earlier(&[], 0, "", true), None);
    }
}
