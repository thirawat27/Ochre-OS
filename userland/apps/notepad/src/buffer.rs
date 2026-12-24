//! A text with a caret, a selection and a history. It keeps lines, so that a long file is as quick
//! to write in as a short one. Knows nothing about drawing.

use std::ops::Range;

use crate::words::{self, Dictionary};

/// A place in the text: a line and a byte in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: usize,
    pub at: usize,
}

/// Where a text ends that begins at a place.
fn after(from: Pos, text: &str) -> Pos {
    match text.rsplit_once('\n') {
        Some((lines, last)) => pos(from.line + 1 + lines.matches('\n').count(), last.len()),
        None => pos(from.line, from.at + text.len()),
    }
}

pub fn pos(line: usize, at: usize) -> Pos {
    Pos { line, at }
}

/// How far a key moves the caret.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Letter,
    Word,
    Line,
}

/// Something that was put in the place of something else.
#[derive(Clone, Debug)]
struct Edit {
    at: Pos,
    old: String,
    new: String,
    /// Caret and other end of the selection, before and after.
    before: (Pos, Pos),
    after: (Pos, Pos),
    /// What the text is called after it, to know which one was saved.
    state: u64,
}

/// What was done last, to undo typing in words rather than letters.
#[derive(Clone, Copy, PartialEq)]
enum Doing {
    Nothing,
    Typing,
    Deleting,
}

pub struct Buffer {
    /// Never empty.
    lines: Vec<String>,
    pub caret: Pos,
    /// The other end of the selection.
    pub anchor: Pos,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    doing: (Doing, u64),
    state: u64,
    states: u64,
    saved: u64,
    /// The state before the oldest step.
    first: u64,
    /// Changes with every change of the text.
    version: u64,
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new("")
    }
}

impl Buffer {
    /// Steps that can be undone, and how many bytes they may hold.
    const HISTORY: (usize, usize) = (2000, 64 << 20);
    /// Milliseconds after which typing is a new step.
    const PAUSE: u64 = 1200;

    /// A text whose lines end with `\n`.
    pub fn new(text: &str) -> Self {
        let lines = text.split('\n').map(str::to_owned).collect();
        let zero = Pos::default();
        Self {
            lines,
            caret: zero,
            anchor: zero,
            undo: Vec::new(),
            redo: Vec::new(),
            doing: (Doing::Nothing, 0),
            state: 0,
            states: 0,
            saved: 0,
            first: 0,
            version: 0,
        }
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn line(&self, i: usize) -> &str {
        &self.lines[i]
    }

    /// The whole text, with this at the end of every line but the last.
    pub fn text(&self, line_end: &str) -> String {
        self.lines.join(line_end)
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    pub fn end(&self) -> Pos {
        let last = self.lines.len() - 1;
        pos(last, self.lines[last].len())
    }

    /// Tells whether what depends on the text has to be made again.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_modified(&self) -> bool {
        self.state != self.saved
    }

    /// The text is on the disk like this.
    pub fn mark_saved(&mut self) {
        self.saved = self.state;
        self.doing.0 = Doing::Nothing;
    }

    /// The text differs from the one on the disk, such as when that went away.
    pub fn mark_unsaved(&mut self) {
        self.saved = u64::MAX;
    }

    pub fn selection(&self) -> (Pos, Pos) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn between(&self, from: Pos, to: Pos) -> String {
        if from.line == to.line {
            return self.lines[from.line][from.at..to.at].to_owned();
        }
        let mut text = self.lines[from.line][from.at..].to_owned();
        for line in &self.lines[from.line + 1..to.line] {
            text.push('\n');
            text.push_str(line);
        }
        text.push('\n');
        text.push_str(&self.lines[to.line][..to.at]);
        text
    }

    pub fn selected(&self) -> String {
        let (from, to) = self.selection();
        self.between(from, to)
    }

    /// The closest place that there is.
    pub fn fit(&self, p: Pos) -> Pos {
        if p.line >= self.lines.len() {
            return self.end();
        }
        let line = &self.lines[p.line];
        let mut at = p.at.min(line.len());
        while !line.is_char_boundary(at) {
            at -= 1;
        }
        pos(p.line, at)
    }

    /// Moves the caret, and selects up to there when `extend` is set.
    pub fn go(&mut self, to: Pos, extend: bool) {
        self.caret = self.fit(to);
        self.doing.0 = Doing::Nothing;
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn select(&mut self, from: Pos, to: Pos) {
        self.go(from, false);
        self.go(to, true);
    }

    pub fn select_all(&mut self) {
        self.select(Pos::default(), self.end());
    }

    pub fn select_word(&mut self, at: Pos, words: &Dictionary) {
        let (from, to) = words::around(&self.lines[at.line], at.at, words);
        self.select(pos(at.line, from), pos(at.line, to));
    }

    /// The whole line, with its end.
    pub fn line_range(&self, line: usize) -> (Pos, Pos) {
        let end = if line + 1 < self.lines.len() { pos(line + 1, 0) } else { pos(line, self.lines[line].len()) };
        (pos(line, 0), end)
    }

    pub fn before(&self, p: Pos, step: Step, words: &Dictionary) -> Pos {
        let line = &self.lines[p.line];
        match step {
            Step::Line => pos(p.line, 0),
            _ if p.at == 0 && p.line > 0 => pos(p.line - 1, self.lines[p.line - 1].len()),
            Step::Letter => pos(p.line, words::before(line, p.at)),
            Step::Word => pos(p.line, words::last_word(line, p.at, words)),
        }
    }

    pub fn after(&self, p: Pos, step: Step, words: &Dictionary) -> Pos {
        let line = &self.lines[p.line];
        match step {
            Step::Line => pos(p.line, line.len()),
            _ if p.at == line.len() && p.line + 1 < self.lines.len() => pos(p.line + 1, 0),
            Step::Letter => pos(p.line, words::after(line, p.at)),
            Step::Word => pos(p.line, words::next_word(line, p.at, words)),
        }
    }

    /// Changes the lines, and returns where the new text ends.
    fn splice(&mut self, from: Pos, to: Pos, new: &str) -> Pos {
        self.version += 1;
        if from.line == to.line && !new.contains('\n') {
            self.lines[from.line].replace_range(from.at..to.at, new);
            return pos(from.line, from.at + new.len());
        }
        let tail = self.lines[to.line][to.at..].to_owned();
        let mut parts = new.split('\n');
        let first = parts.next().unwrap_or_default();
        self.lines[from.line].truncate(from.at);
        self.lines[from.line].push_str(first);
        let more: Vec<String> = parts.map(str::to_owned).collect();
        let last = from.line + more.len();
        self.lines.splice(from.line + 1..=to.line, more);
        let end = pos(last, self.lines[last].len());
        self.lines[last].push_str(&tail);
        end
    }

    fn next_state(&mut self) -> u64 {
        self.states += 1;
        self.state = self.states;
        self.state
    }

    /// Puts something in the place of a part of the text. The caret goes to its end.
    pub fn replace(&mut self, from: Pos, to: Pos, new: &str) {
        self.doing.0 = Doing::Nothing;
        self.change(from, to, new);
    }

    fn change(&mut self, from: Pos, to: Pos, new: &str) {
        let before = (self.caret, self.anchor);
        let old = self.between(from, to);
        if old == new {
            return;
        }
        let end = self.splice(from, to, new);
        (self.caret, self.anchor) = (end, end);
        self.redo.clear();
        let state = self.next_state();
        self.undo.push(Edit { at: from, old, new: new.to_owned(), before, after: (end, end), state });
        let mut held: usize = self.undo.iter().map(|e| e.old.len() + e.new.len()).sum();
        while self.undo.len() > Self::HISTORY.0 || (held > Self::HISTORY.1 && self.undo.len() > 1) {
            let gone = self.undo.remove(0);
            held -= gone.old.len() + gone.new.len();
            self.first = gone.state;
        }
    }

    /// Replaces the selection with what was typed at a time in milliseconds.
    pub fn typed(&mut self, new: &str, now: u64) {
        let (from, to) = self.selection();
        let goes_on = self.doing.0 == Doing::Typing && now.saturating_sub(self.doing.1) < Self::PAUSE && from == to;
        let begins_word = new.starts_with(char::is_whitespace) || new.contains('\n');
        if goes_on && !begins_word && self.redo.is_empty() && self.undo.last().is_some_and(|e| e.after.0 == from) {
            let end = self.splice(from, from, new);
            (self.caret, self.anchor) = (end, end);
            let state = self.next_state();
            if let Some(e) = self.undo.last_mut() {
                e.new.push_str(new);
                (e.after, e.state) = ((end, end), state);
            }
        } else {
            self.change(from, to, new);
        }
        self.doing = (Doing::Typing, now);
    }

    /// Replaces the selection as one step.
    pub fn insert(&mut self, new: &str) {
        let (from, to) = self.selection();
        self.replace(from, to, new);
    }

    /// Deletes the selection, or what lies before or after the caret.
    /// Puts a text at a place and selects it.
    pub fn insert_at(&mut self, at: Pos, new: &str) {
        let at = self.fit(at);
        self.replace(at, at, new);
        self.select(at, after(at, new));
    }

    /// Moves what is selected to another place, as one step.
    pub fn move_selected(&mut self, to: Pos) {
        let ((from, end), to) = (self.selection(), self.fit(to));
        let text = self.between(from, end);
        if to < from {
            let passed = self.between(to, from);
            self.replace(to, end, &(text.clone() + &passed));
            self.select(to, after(to, &text));
        } else if to > end {
            let passed = self.between(end, to);
            self.replace(from, to, &(passed.clone() + &text));
            let start = after(from, &passed);
            self.select(start, after(start, &text));
        }
    }

    pub fn delete(&mut self, forward: bool, step: Step, words: &Dictionary, now: u64) {
        let (mut from, mut to) = self.selection();
        let alone = from == to;
        if alone {
            if forward {
                to = self.after(to, step, words);
            } else {
                from = self.before(from, step, words);
            }
        }
        if from == to {
            return;
        }
        let goes_on = alone && self.doing.0 == Doing::Deleting && now.saturating_sub(self.doing.1) < Self::PAUSE && self.redo.is_empty();
        let joins = |e: &Edit| e.new.is_empty() && if forward { e.at == from } else { e.at == to };
        if goes_on && self.undo.last().is_some_and(joins) {
            let old = self.between(from, to);
            self.splice(from, to, "");
            (self.caret, self.anchor) = (from, from);
            let state = self.next_state();
            if let Some(e) = self.undo.last_mut() {
                e.old = if forward { format!("{}{old}", e.old) } else { format!("{old}{}", e.old) };
                (e.at, e.after, e.state) = (from, (from, from), state);
            }
        } else {
            self.change(from, to, "");
        }
        self.doing = (Doing::Deleting, now);
    }

    /// Whether the user is writing at this moment, in milliseconds.
    pub fn is_typing(&self, now: u64) -> bool {
        self.doing.0 != Doing::Nothing && now.saturating_sub(self.doing.1) < Self::PAUSE
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The end of a text that begins at `from`.
    fn end_of(from: Pos, text: &str) -> Pos {
        match text.rsplit_once('\n') {
            Some((head, last)) => pos(from.line + head.matches('\n').count() + 1, last.len()),
            None => pos(from.line, from.at + text.len()),
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(e) = self.undo.pop() else { return false };
        self.splice(e.at, Self::end_of(e.at, &e.new), &e.old);
        (self.caret, self.anchor) = e.before;
        self.state = self.undo.last().map_or(self.first, |e| e.state);
        self.redo.push(e);
        self.doing.0 = Doing::Nothing;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(e) = self.redo.pop() else { return false };
        self.splice(e.at, Self::end_of(e.at, &e.old), &e.new);
        (self.caret, self.anchor) = e.after;
        self.state = e.state;
        self.undo.push(e);
        self.doing.0 = Doing::Nothing;
        true
    }

    /// Moves the selected lines to the right, or back to the left.
    pub fn indent(&mut self, back: bool) {
        let (from, to) = self.selection();
        let last = if to.at == 0 && to.line > from.line { to.line - 1 } else { to.line };
        let new: Vec<String> = self.lines[from.line..=last]
            .iter()
            .map(|l| match back {
                true => outdented(l).to_owned(),
                false if l.is_empty() => String::new(),
                false => format!("\t{l}"),
            })
            .collect();
        self.replace(pos(from.line, 0), pos(last, self.lines[last].len()), &new.join("\n"));
        if from != to {
            let end = self.caret;
            self.select(pos(from.line, 0), end);
        }
    }

    /// Where a text is, from the start to the end.
    pub fn find_all(&self, what: &Wanted, most: usize) -> Vec<(Pos, Pos)> {
        let mut found = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            let mut from = 0;
            while let Some(r) = what.find(line, from) {
                if found.len() == most {
                    return found;
                }
                found.push((pos(i, r.start), pos(i, r.end)));
                from = r.end;
            }
        }
        found
    }

    /// Replaces a text everywhere as one step. Returns how often.
    pub fn replace_all(&mut self, what: &Wanted, new: &str) -> usize {
        let (mut count, mut changed) = (0, None);
        let mut lines = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            let (mut from, mut out) = (0, String::new());
            while let Some(r) = what.find(line, from) {
                out.push_str(&line[from..r.start]);
                out.push_str(new);
                from = r.end;
                count += 1;
            }
            let first = *match (from, changed) {
                (0, None) => continue,
                _ => changed.get_or_insert(i),
            };
            out.push_str(&line[from..]);
            debug_assert_eq!(first + lines.len(), i);
            lines.push(out);
        }
        if let Some(first) = changed {
            let last = self.lines.len() - 1;
            let caret = self.caret;
            self.replace(pos(first, 0), pos(last, self.lines[last].len()), &lines.join("\n"));
            self.go(caret, false);
        }
        count
    }
}

/// A line with one step less in front of it.
fn outdented(line: &str) -> &str {
    line.strip_prefix('\t').unwrap_or_else(|| {
        let spaces = line.len() - line.trim_start_matches(' ').len();
        &line[spaces.min(4)..]
    })
}

/// A text to look for in a line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    letters: Vec<char>,
    text: String,
    exact: bool,
    whole_words: bool,
}

/// One small letter for each letter, so that places stay the same.
fn small(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
}

impl Wanted {
    pub fn new(text: &str, exact: bool, whole_words: bool) -> Self {
        let letters = text.chars().map(|c| if exact { c } else { small(c) }).collect();
        Self { letters, text: text.to_owned(), exact, whole_words }
    }

    pub fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    /// The first one in a line that begins at `from` or later.
    pub fn find(&self, line: &str, from: usize) -> Option<Range<usize>> {
        let first = *self.letters.first()?;
        let mut from = from;
        loop {
            let found = if self.exact {
                line[from..].find(&self.text).map(|i| from + i..from + i + self.text.len())
            } else {
                line[from..]
                    .char_indices()
                    .filter(|(_, c)| small(*c) == first)
                    .find_map(|(i, _)| self.fits(&line[from + i..]).map(|len| from + i..from + i + len))
            }?;
            if !self.whole_words || Self::is_word(line, &found) {
                return Some(found);
            }
            from = found.start + line[found.start..].chars().next().map_or(1, char::len_utf8);
        }
    }

    /// The bytes of the text when the line begins with it.
    fn fits(&self, line: &str) -> Option<usize> {
        let mut rest = line.chars();
        self.letters.iter().all(|w| rest.next().is_some_and(|c| small(c) == *w)).then(|| line.len() - rest.as_str().len())
    }

    fn is_word(line: &str, r: &Range<usize>) -> bool {
        let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || words::is_mark(c));
        !part(line[..r.start].chars().next_back()) && !part(line[r.end..].chars().next())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::tests::some;

    fn typed(b: &mut Buffer, text: &str, from: u64) {
        for (i, c) in text.chars().enumerate() {
            b.typed(c.encode_utf8(&mut [0; 4]), from + i as u64 * 50);
        }
    }

    #[test]
    fn typing_is_undone_by_words() {
        let mut b = Buffer::new("");
        typed(&mut b, "one two\nthree", 0);
        assert_eq!((b.text("\n").as_str(), b.caret), ("one two\nthree", pos(1, 5)));
        let mut seen = Vec::new();
        while b.undo() {
            seen.push(b.text("\n"));
        }
        assert_eq!(seen, ["one two", "one", ""]);
        while b.redo() {}
        assert_eq!((b.text("\r\n").as_str(), b.caret), ("one two\r\nthree", pos(1, 5)));
    }

    #[test]
    fn a_pause_or_a_click_begins_a_new_step() {
        let mut b = Buffer::new("");
        typed(&mut b, "ab", 0);
        typed(&mut b, "c", 9000);
        b.undo();
        assert_eq!(b.text("\n"), "ab");
        b.go(pos(0, 1), false);
        typed(&mut b, "x", 9100);
        assert_eq!((b.text("\n").as_str(), b.can_redo()), ("axb", false));
        b.undo();
        assert_eq!((b.text("\n").as_str(), b.caret), ("ab", pos(0, 1)));
    }

    #[test]
    fn selections_over_lines_go_and_come_back() {
        let mut b = Buffer::new("alpha\nbeta\ngamma");
        b.select(pos(2, 2), pos(0, 3));
        assert_eq!(b.selected(), "ha\nbeta\nga");
        b.insert("X\nY");
        assert_eq!((b.text("\n").as_str(), b.caret), ("alpX\nYmma", pos(1, 1)));
        b.undo();
        assert_eq!((b.text("\n").as_str(), b.selected().as_str()), ("alpha\nbeta\ngamma", "ha\nbeta\nga"));
        b.redo();
        assert_eq!(b.text("\n"), "alpX\nYmma");
    }

    #[test]
    fn deleting_joins_lines_and_keeps_marks_whole() {
        let d = some();
        let mut b = Buffer::new("ที่\nx");
        b.go(pos(1, 0), false);
        b.delete(false, Step::Letter, &d, 0);
        assert_eq!(b.text("\n"), "ที่x");
        b.delete(false, Step::Letter, &d, 10);
        assert_eq!(b.text("\n"), "x", "a letter goes with its marks");
        b.undo();
        assert_eq!(b.text("\n"), "ที่\nx", "both were one step");
        b.go(pos(0, 0), false);
        b.delete(true, Step::Letter, &d, 20);
        b.delete(true, Step::Letter, &d, 30);
        b.delete(true, Step::Letter, &d, 40);
        b.delete(true, Step::Letter, &d, 50);
        assert!(b.is_empty());
        b.undo();
        assert_eq!(b.text("\n"), "ที่\nx");
    }

    #[test]
    fn it_knows_whether_it_is_saved() {
        let mut b = Buffer::new("a");
        assert!(!b.is_modified());
        b.go(b.end(), false);
        typed(&mut b, "b", 0);
        b.mark_saved();
        typed(&mut b, "c", 10);
        assert!(b.is_modified());
        b.undo();
        assert!(!b.is_modified(), "back at what was saved");
        b.undo();
        assert!(b.is_modified());
        b.redo();
        assert!(!b.is_modified());
        b.insert("");
        assert!(!b.is_modified(), "nothing changed");
    }

    #[test]
    fn finds_whatever_the_case() {
        let b = Buffer::new("Alpha alphabet ALPHA\nภาษา ALPHA_x");
        let all = |exact, words| b.find_all(&Wanted::new("alpha", exact, words), 100).len();
        assert_eq!((all(false, false), all(true, false), all(false, true)), (4, 1, 2));
        assert_eq!(b.find_all(&Wanted::new("alpha", false, false), 2).len(), 2);
        assert_eq!(b.find_all(&Wanted::new("ษา", false, false), 9), [(pos(1, 6), pos(1, 12))]);
        assert!(b.find_all(&Wanted::new("", false, false), 9).is_empty());
        // A letter whose small form is longer does not move what comes after it.
        assert_eq!(Wanted::new("x", false, false).find("İİx", 0), Some(4..5));
    }

    #[test]
    fn replaces_everything_in_one_step() {
        let mut b = Buffer::new("a b\nno\na a");
        b.go(pos(2, 3), false);
        assert_eq!(b.replace_all(&Wanted::new("a", false, false), "xaa"), 3);
        assert_eq!(b.text("\n"), "xaa b\nno\nxaa xaa");
        b.undo();
        assert_eq!(b.text("\n"), "a b\nno\na a");
        assert_eq!(b.replace_all(&Wanted::new("zz", false, false), ""), 0);
        assert_eq!(b.replace_all(&Wanted::new("no", false, false), ""), 1);
        assert_eq!(b.text("\n"), "a b\n\na a");
    }

    #[test]
    fn indents_the_selected_lines() {
        let mut b = Buffer::new("a\n\n  b\nc");
        b.select(pos(0, 0), pos(3, 0));
        b.indent(false);
        assert_eq!(b.text("\n"), "\ta\n\n\t  b\nc");
        b.indent(true);
        b.indent(true);
        assert_eq!(b.text("\n"), "a\n\nb\nc");
    }

    #[test]
    fn selected_text_moves_in_one_step() {
        let moved = |from, to, at| {
            let mut b = Buffer::new("one two\nthree");
            b.select(from, to);
            b.move_selected(at);
            let (text, selected) = (b.text("\n"), b.selected());
            b.undo();
            assert_eq!(b.text("\n"), "one two\nthree");
            (text, selected)
        };
        let is = |text: &str, selected: &str| (text.to_owned(), selected.to_owned());
        assert_eq!(moved(pos(0, 0), pos(0, 4), pos(1, 5)), is("two\nthreeone ", "one "));
        assert_eq!(moved(pos(1, 0), pos(1, 5), pos(0, 4)), is("one threetwo\n", "three"));
        assert_eq!(moved(pos(0, 4), pos(1, 2), pos(0, 0)), is("two\nthone ree", "two\nth"));
        assert_eq!(moved(pos(0, 4), pos(1, 2), pos(9, 9)), is("one reetwo\nth", "two\nth"));
        // Onto itself.
        for at in [pos(0, 0), pos(0, 2), pos(0, 4)] {
            assert_eq!(moved(pos(0, 0), pos(0, 4), at), is("one two\nthree", "one "));
        }
        let mut b = Buffer::new("ab");
        b.insert_at(pos(0, 1), "x\nyz");
        assert_eq!((b.text("\n"), b.selected(), b.caret), ("ax\nyzb".into(), "x\nyz".into(), pos(1, 2)));
    }

    #[test]
    fn places_outside_of_the_text_are_moved_into_it() {
        let mut b = Buffer::new("ก\nab");
        b.go(pos(0, 1), false);
        assert_eq!(b.caret, pos(0, 0));
        b.go(pos(9, 9), false);
        assert_eq!(b.caret, pos(1, 2));
        assert_eq!(b.line_range(0), (pos(0, 0), pos(1, 0)));
    }
}
