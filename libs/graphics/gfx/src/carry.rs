//! What is dragged from one program to another: what it may be, which window is asked, and what
//! happens when it is let go. The window server carries it; the rules are here so that they can be
//! tested on the host.

use alloc::format;
use alloc::string::String;

use abi::drag;

/// Longest path in a list of files, in bytes.
const LONGEST_PATH: usize = 4096;
/// How many letters the label next to the pointer shows.
const LABEL: usize = 28;

/// Whether this can be dragged: some text, or whole paths, one in a line.
pub fn is_good(kind: u32, data: &str) -> bool {
    let is_path = |p: &str| p.len() > 1 && p.len() <= LONGEST_PATH && p.starts_with('/') && !p.contains(char::is_control);
    match kind {
        _ if data.is_empty() || data.len() > drag::MAX => false,
        drag::TEXT => true,
        // `split` and not `lines`: an empty line at the end is no path either.
        drag::FILES => data.split('\n').count() <= drag::MOST_PATHS && data.split('\n').all(is_path),
        _ => false,
    }
}

/// Something on its way.
pub struct Carry {
    /// The window that it comes from.
    pub from: u32,
    pub kind: u32,
    data: String,
    /// The window under the pointer.
    at: Option<u32>,
    /// What that window would do with it ([`abi::drag`]), once it has said so.
    answer: Option<u32>,
}

/// How it ended.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// In the window that it comes from, which knows what to do.
    Inside,
    /// No window takes it. This one was told that something is over it.
    Nothing(Option<u32>),
    /// This window gets the data. The effect is `None` when it did not say one in time.
    Drop { window: u32, effect: Option<u32>, data: String },
}

impl Carry {
    pub fn new(from: u32, kind: u32, data: String) -> Self {
        Self { from, kind, data, at: Some(from), answer: None }
    }

    /// The other window that knows of it now.
    pub fn over(&self) -> Option<u32> {
        self.at.filter(|w| *w != self.from)
    }

    pub fn is_inside(&self) -> bool {
        self.at == Some(self.from)
    }

    /// The pointer is over this window now. Returns the one that has to hear that it left.
    pub fn go(&mut self, to: Option<u32>) -> Option<u32> {
        if to == self.at {
            return None;
        }
        let left = self.over();
        (self.at, self.answer) = (to, None);
        left
    }

    /// A window says what it would do. Only the one under the pointer is asked. Returns whether
    /// that is news.
    pub fn say(&mut self, window: u32, effect: u32) -> bool {
        if self.at != Some(window) || effect > drag::TAKE || self.answer == Some(effect) {
            return false;
        }
        self.answer = Some(effect);
        true
    }

    /// What would happen here, as far as it is known.
    pub fn effect(&self) -> u32 {
        self.answer.unwrap_or(drag::NOTHING)
    }

    /// The button came up over this window.
    pub fn let_go(self, under: Option<u32>) -> End {
        if under == Some(self.from) && self.is_inside() {
            return End::Inside;
        }
        match self.over() {
            // Another window may have come between since the pointer moved: nobody chose that one.
            Some(window) if under == Some(window) && self.answer != Some(drag::NOTHING) => End::Drop { window, effect: self.answer, data: self.data },
            over => End::Nothing(over),
        }
    }

    /// What the label next to the pointer says.
    pub fn label(&self, thai: bool) -> String {
        let what = match self.kind {
            drag::FILES => match self.data.split('\n').count() {
                1 => short(self.data.rsplit('/').next().unwrap_or_default()),
                n if thai => format!("{n} รายการ"),
                n => format!("{n} items"),
            },
            _ => short(&self.data),
        };
        match (self.effect(), thai) {
            (drag::COPY, false) => format!("Copy {what}"),
            (drag::COPY, true) => format!("คัดลอก {what}"),
            (drag::MOVE, false) => format!("Move {what}"),
            (drag::MOVE, true) => format!("ย้าย {what}"),
            _ => what,
        }
    }
}

/// The beginning of a text in one line.
fn short(text: &str) -> String {
    let mut out = String::new();
    // Enough for the label, however long the text is.
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).take(LABEL) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().take(LABEL + 1));
    }
    match out.char_indices().nth(LABEL) {
        // A Thai vowel or tone mark does not lose its letter: the cut goes before them both.
        Some((mut at, _)) => {
            while out[at..].starts_with(is_mark)
                && let Some(c) = out[..at].chars().next_back()
            {
                at -= c.len_utf8();
            }
            format!("{}…", out[..at].trim_end())
        }
        None => out,
    }
}

/// A sign that stands over or under the letter before it.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}')
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    fn files(paths: &str) -> Carry {
        Carry::new(1, drag::FILES, paths.into())
    }

    #[test]
    fn only_whole_paths_and_some_text() {
        for good in ["/home/a.txt", "/home/a b.txt\n/home/ก", "/a"] {
            assert!(is_good(drag::FILES, good), "{good:?}");
        }
        for bad in ["", "/", "a.txt", "/a\n", "\n/a", "/a\n\n/b", "/a\nb", "/a\tb", "/a\r\n/b", "/a\0"] {
            assert!(!is_good(drag::FILES, bad), "{bad:?}");
        }
        assert!(!is_good(drag::FILES, &format!("/{}", "x".repeat(LONGEST_PATH))));
        assert!(is_good(drag::FILES, &vec!["/a"; drag::MOST_PATHS].join("\n")));
        assert!(!is_good(drag::FILES, &vec!["/a"; drag::MOST_PATHS + 1].join("\n")));
        assert!(is_good(drag::TEXT, "a\nb") && !is_good(drag::TEXT, ""));
        assert!(is_good(drag::TEXT, &"x".repeat(drag::MAX)) && !is_good(drag::TEXT, &"x".repeat(drag::MAX + 1)));
        assert!(!is_good(0, "a") && !is_good(3, "a") && !is_good(u32::MAX, "/a"));
    }

    #[test]
    fn windows_hear_that_it_left() {
        let mut c = files("/a");
        assert!(c.is_inside() && c.over().is_none());
        assert_eq!(c.go(Some(2)), None, "the window that it comes from is not asked");
        assert_eq!((c.over(), c.go(Some(2))), (Some(2), None));
        assert_eq!((c.go(Some(3)), c.go(None), c.go(Some(1))), (Some(2), Some(3), None));
        assert!(c.is_inside());
    }

    #[test]
    fn only_the_window_under_the_pointer_answers() {
        let mut c = files("/a");
        c.go(Some(2));
        assert!(!c.say(3, drag::COPY) && !c.say(1, drag::COPY) && !c.say(2, 4));
        assert!(c.say(2, drag::MOVE) && !c.say(2, drag::MOVE));
        assert_eq!(c.effect(), drag::MOVE);
        c.go(Some(3));
        assert_eq!(c.effect(), drag::NOTHING, "the answer was that of another window");
    }

    #[test]
    fn it_goes_to_who_takes_it() {
        let over = |answer: Option<u32>| {
            let mut c = files("/a");
            c.go(Some(2));
            answer.map(|a| c.say(2, a));
            c
        };
        let to = |effect| End::Drop { window: 2, effect, data: "/a".into() };
        assert_eq!(over(Some(drag::COPY)).let_go(Some(2)), to(Some(drag::COPY)));
        assert_eq!(over(None).let_go(Some(2)), to(None), "who is slow gets it too");
        assert_eq!(over(Some(drag::NOTHING)).let_go(Some(2)), End::Nothing(Some(2)));
        assert_eq!(over(Some(drag::COPY)).let_go(Some(3)), End::Nothing(Some(2)));
        assert_eq!(over(Some(drag::COPY)).let_go(Some(1)), End::Nothing(Some(2)));
        assert_eq!(over(Some(drag::COPY)).let_go(None), End::Nothing(Some(2)));
        assert_eq!(files("/a").let_go(Some(1)), End::Inside);
        assert_eq!(files("/a").let_go(Some(2)), End::Nothing(None), "a window came over the first one");
    }

    #[test]
    fn the_label_is_short() {
        assert_eq!(files("/home/a b.txt").label(false), "a b.txt");
        assert_eq!((files("/a\n/b").label(false), files("/a\n/b").label(true)), ("2 items".into(), "2 รายการ".into()));
        let mut c = files("/home/a");
        c.say(1, drag::COPY);
        assert_eq!((c.label(false), c.label(true)), ("Copy a".into(), "คัดลอก a".into()));
        c.say(1, drag::MOVE);
        assert_eq!((c.label(false), c.label(true)), ("Move a".into(), "ย้าย a".into()));
        c.say(1, drag::TAKE);
        assert_eq!(c.label(false), "a");
        let text = |t: &str| Carry::new(1, drag::TEXT, t.into()).label(false);
        assert_eq!(text(" one\n\t two\u{7}three "), "one two three");
        assert_eq!(text(&"x".repeat(1000)), format!("{}…", "x".repeat(LABEL)));
        assert_eq!(text(&"x ".repeat(1000)).chars().count(), LABEL, "no space before the dots");
        assert_eq!(text(&format!("{}ที่นี่", "x".repeat(LABEL - 1))), format!("{}…", "x".repeat(LABEL - 1)));
        assert_eq!(text(&"\u{e48}".repeat(100)), "…");
        assert_eq!(text("\n \n"), "");
    }
}
