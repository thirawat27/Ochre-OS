//! The line that is being typed.

use crate::screen::width;

/// Steps that can be undone.
const MAX_UNDO: usize = 200;
/// Nobody types more, and what is pasted beyond it is cut.
const MAX_LINE: usize = 16 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    /// In bytes, always between two signs.
    pub caret: usize,
    /// The other end of what is selected.
    pub anchor: Option<usize>,
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    /// The last change was typing, which is undone together.
    typing: bool,
}

/// How far the caret goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Far {
    Sign,
    Word,
    All,
}

impl Line {
    pub fn set(&mut self, text: &str) {
        self.keep(false);
        self.text = text.chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
        self.cut_long();
        (self.caret, self.anchor) = (self.text.len(), None);
    }

    /// Takes the text away for good.
    pub fn take(&mut self) -> String {
        std::mem::take(self).text
    }

    fn cut_long(&mut self) {
        let mut end = self.text.len().min(MAX_LINE);
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        self.text.truncate(end);
        self.caret = self.caret.min(end);
    }

    /// Remembers how it is now. Typing goes on with the step it began.
    fn keep(&mut self, typing: bool) {
        if !(typing && self.typing) {
            self.undo.push((self.text.clone(), self.caret));
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = typing;
    }

    pub fn undo(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some((text, caret)) = from.pop() {
            to.push((std::mem::replace(&mut self.text, text), self.caret));
            (self.caret, self.anchor, self.typing) = (caret, None, false);
        }
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor.filter(|a| *a != self.caret)?;
        Some((a.min(self.caret), a.max(self.caret)))
    }

    pub fn insert(&mut self, s: &str) {
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return;
        }
        // A blank begins another step.
        let typing = clean.chars().count() == 1 && clean != " " && self.selection().is_none();
        self.keep(typing);
        self.remove_selection();
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
        self.cut_long();
    }

    fn remove_selection(&mut self) -> bool {
        let some = self.selection();
        self.anchor = None;
        if let Some((a, b)) = some {
            self.text.replace_range(a..b, "");
            self.caret = a;
        }
        some.is_some()
    }

    /// Replaces the text from `from` to the caret, for completing.
    pub fn replace_from(&mut self, from: usize, with: &str) {
        self.keep(false);
        self.anchor = None;
        self.text.replace_range(from..self.caret, with);
        self.caret = from + with.len();
        self.cut_long();
    }

    fn target(&self, back: bool, far: Far) -> usize {
        let (before, after) = self.text.split_at(self.caret);
        match (far, back) {
            (Far::All, true) => 0,
            (Far::All, false) => self.text.len(),
            // A sign goes with what stands above and below it.
            (Far::Sign, true) => before.char_indices().rev().find(|(_, c)| width(*c) > 0).map_or(0, |(i, _)| i),
            (Far::Sign, false) => after.char_indices().skip(1).find(|(_, c)| width(*c) > 0).map_or(self.text.len(), |(i, _)| self.caret + i),
            (Far::Word, true) => {
                let is_part = |c: char| c.is_alphanumeric() || c == '_' || width(c) == 0;
                let end = before.trim_end_matches(|c| !is_part(c));
                end.trim_end_matches(is_part).len()
            }
            (Far::Word, false) => {
                let is_part = |c: char| c.is_alphanumeric() || c == '_' || width(c) == 0;
                self.text.len() - after.trim_start_matches(is_part).trim_start_matches(|c| !is_part(c)).len()
            }
        }
    }

    pub fn go(&mut self, back: bool, far: Far, select: bool) {
        if select {
            self.anchor.get_or_insert(self.caret);
        } else if let Some((a, b)) = self.selection().filter(|_| far == Far::Sign) {
            (self.caret, self.anchor) = (if back { a } else { b }, None);
            return;
        } else {
            self.anchor = None;
        }
        self.caret = self.target(back, far);
        self.typing = false;
    }

    /// Puts the caret at a place that was clicked.
    pub fn go_to(&mut self, at: usize, select: bool) {
        if select {
            self.anchor.get_or_insert(self.caret);
        } else {
            self.anchor = None;
        }
        self.caret = at.min(self.text.len());
        self.typing = false;
    }

    pub fn delete(&mut self, back: bool, far: Far) {
        if self.selection().is_some() {
            self.keep(false);
            self.remove_selection();
            return;
        }
        let to = self.target(back, far);
        if to == self.caret {
            return;
        }
        self.keep(false);
        self.anchor = None;
        // Backspace takes one sign after the other, also those above others.
        let to = if back && far == Far::Sign { self.text[..self.caret].char_indices().next_back().map_or(0, |(i, _)| i) } else { to };
        let (a, b) = (to.min(self.caret), to.max(self.caret));
        self.text.replace_range(a..b, "");
        self.caret = a;
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (Some(0), self.text.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &str) -> Line {
        let mut l = Line::default();
        l.set(s);
        l
    }

    #[test]
    fn typing_goes_to_the_caret() {
        let mut l = line("ac");
        l.go(true, Far::Sign, false);
        l.insert("b");
        assert_eq!((l.text.as_str(), l.caret), ("abc", 2));
        l.insert("x\ny\x1b");
        assert_eq!(l.text, "abxyc", "no control signs");
        l.set("a\nb");
        assert_eq!(l.text, "a b");
    }

    #[test]
    fn thai_signs_stay_together() {
        let mut l = line("ที่นี่");
        l.go(true, Far::Sign, false);
        assert_eq!(&l.text[..l.caret], "ที่");
        l.go(true, Far::Sign, false);
        assert_eq!(l.caret, 0);
        l.go(false, Far::Sign, false);
        assert_eq!(&l.text[..l.caret], "ที่");
        l.delete(true, Far::Sign);
        assert_eq!(l.text, "ทีนี่", "Backspace takes the tone first");
        l.go(true, Far::All, false);
        l.delete(false, Far::Sign);
        assert_eq!(l.text, "นี่");
    }

    #[test]
    fn words_are_jumped_over() {
        let mut l = line("cat /home/file.txt");
        l.go(true, Far::Word, false);
        assert_eq!(&l.text[l.caret..], "txt");
        l.go(true, Far::Word, false);
        l.delete(true, Far::Word);
        assert_eq!(l.text, "cat /file.txt");
        l.go(true, Far::All, false);
        l.go(false, Far::Word, false);
        assert_eq!(&l.text[l.caret..], "file.txt");
        l.delete(true, Far::All);
        assert_eq!(l.text, "file.txt");
        l.delete(false, Far::All);
        assert_eq!(l.text, "");
        l.delete(true, Far::Word);
        l.delete(false, Far::Sign);
        l.go(true, Far::Sign, true);
        assert_eq!(l.selection(), None);
    }

    #[test]
    fn a_selection_is_replaced() {
        let mut l = line("one two");
        l.go(true, Far::Word, true);
        assert_eq!(l.selection(), Some((4, 7)));
        l.insert("2");
        assert_eq!(l.text, "one 2");
        l.select_all();
        l.go(true, Far::Sign, false);
        assert_eq!((l.caret, l.selection()), (0, None));
        l.select_all();
        l.delete(true, Far::Sign);
        assert_eq!(l.text, "");
    }

    #[test]
    fn steps_can_be_undone() {
        let mut l = Line::default();
        for c in ["l", "s", " ", "a", "b"] {
            l.insert(c);
        }
        l.undo(true);
        assert_eq!(l.text, "ls ");
        l.undo(true);
        l.undo(true);
        assert_eq!(l.text, "");
        l.undo(true);
        for _ in 0..3 {
            l.undo(false);
        }
        assert_eq!(l.text, "ls ab");
        l.replace_from(3, "/home/");
        assert_eq!((l.text.as_str(), l.caret), ("ls /home/", 9));
        l.undo(true);
        assert_eq!(l.text, "ls ab");
    }

    #[test]
    fn a_line_has_an_end() {
        let mut l = Line::default();
        l.insert(&"ก".repeat(MAX_LINE));
        assert!(l.text.len() <= MAX_LINE && l.caret == l.text.len());
    }
}
