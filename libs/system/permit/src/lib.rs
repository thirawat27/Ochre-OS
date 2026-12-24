//! Whether a program may do something that concerns the whole computer: the rules, and the answers
//! of the user. The kernel asks here (`kernel/src/permission.rs`); nothing here needs a kernel.
//!
//! What runs acts for a chain of programs: a file outside of `/sys`, whoever started that one, and
//! so on. An empty chain is the system itself, or the user in person.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use abi::permission::{ALLOW, ASK, COUNT, REFUSE};

/// A file that was started: where it is, and what was in it (SHA-256).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub path: String,
    pub sum: [u8; 32],
}

/// What the user said about one kind of thing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Nothing yet.
    #[default]
    Ask,
    Allow,
    Refuse,
}

impl State {
    /// From one of [`abi::permission`].
    pub fn from_number(n: usize) -> Option<State> {
        match n {
            ASK => Some(State::Ask),
            ALLOW => Some(State::Allow),
            REFUSE => Some(State::Refuse),
            _ => None,
        }
    }

    pub fn number(self) -> usize {
        match self {
            State::Ask => ASK,
            State::Allow => ALLOW,
            State::Refuse => REFUSE,
        }
    }

    fn sign(self) -> char {
        match self {
            State::Ask => '?',
            State::Allow => '+',
            State::Refuse => '-',
        }
    }
}

struct Entry {
    uid: u32,
    program: Program,
    states: [State; COUNT],
}

/// Most programs that are remembered; the oldest is forgotten first.
pub const MOST: usize = 1000;
const FIRST_LINE: &str = "permissions 1";

/// All answers.
pub struct Book {
    /// Whether the user is asked at all. Otherwise everything is allowed.
    pub asks: bool,
    entries: Vec<Entry>,
}

impl Default for Book {
    fn default() -> Self {
        Self::new()
    }
}

/// A path in one line: `%` and what is no character for a line as `%XX`.
fn escape(path: &str) -> String {
    let mut s = String::new();
    for c in path.chars() {
        if c == '%' || c.is_control() {
            let mut b = [0; 4];
            c.encode_utf8(&mut b).bytes().for_each(|b| _ = write!(s, "%{b:02x}"));
        } else {
            s.push(c);
        }
    }
    s
}

fn unescape(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&b, after)) = rest.split_first() {
        rest = after;
        if b != b'%' {
            bytes.push(b);
            continue;
        }
        let (two, after) = rest.split_at_checked(2)?;
        bytes.push(byte(two)?);
        rest = after;
    }
    String::from_utf8(bytes).ok()
}

/// Two hexadecimal digits.
fn byte(two: &[u8]) -> Option<u8> {
    let digit = |b: u8| (b as char).to_digit(16);
    Some((digit(two[0])? * 16 + digit(two[1])?) as u8)
}

fn signs(states: &[State; COUNT]) -> String {
    states.iter().map(|s| s.sign()).collect()
}

fn read_signs(s: &str) -> Option<[State; COUNT]> {
    let mut states = [State::Ask; COUNT];
    // A kind that is newer than the file has no answer in it.
    if s.is_empty() || s.len() > COUNT {
        return None;
    }
    for (to, c) in states.iter_mut().zip(s.chars()) {
        *to = [State::Ask, State::Allow, State::Refuse].into_iter().find(|s| s.sign() == c)?;
    }
    Some(states)
}

impl Entry {
    /// `SIGNS UID SHA-256 PATH`.
    fn read(line: &str) -> Option<Entry> {
        let mut parts = line.splitn(4, ' ');
        let states = read_signs(parts.next()?)?;
        let uid = parts.next()?.parse().ok()?;
        let digits = parts.next().filter(|d| d.len() == 64)?.as_bytes();
        let mut sum = [0; 32];
        for (to, two) in sum.iter_mut().zip(digits.as_chunks::<2>().0) {
            *to = byte(two)?;
        }
        let path = unescape(parts.next()?).filter(|p| p.starts_with('/'))?;
        Some(Entry { uid, program: Program { path, sum }, states })
    }
}

impl Book {
    pub const fn new() -> Book {
        Book { asks: true, entries: Vec::new() }
    }

    /// Reads what [`Book::text`] wrote. A line that makes no sense is left out: its program is
    /// asked about again.
    pub fn read(text: &str) -> Book {
        let mut lines = text.lines();
        let mut book = Book::new();
        if lines.next() != Some(FIRST_LINE) {
            return book;
        }
        for line in lines {
            if line == "allow everything" {
                book.asks = false;
            } else if let Some(e) = Entry::read(line).filter(|e| book.find(e.uid, &e.program.path).is_none())
                && book.entries.len() < MOST
            {
                book.entries.push(e);
            }
        }
        book
    }

    pub fn text(&self) -> String {
        let mut s = format!("{FIRST_LINE}\n");
        if !self.asks {
            s.push_str("allow everything\n");
        }
        for e in &self.entries {
            _ = write!(s, "{} {} ", signs(&e.states), e.uid);
            e.program.sum.iter().for_each(|b| _ = write!(s, "{b:02x}"));
            _ = writeln!(s, " {}", escape(&e.program.path));
        }
        s
    }

    fn find(&self, uid: u32, path: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.uid == uid && e.program.path == path)
    }

    /// What user `uid` said about `program`. An answer about another file at the same place is none.
    pub fn state(&self, uid: u32, program: &Program, kind: usize) -> State {
        self.find(uid, &program.path).map(|i| &self.entries[i]).filter(|e| e.program.sum == program.sum).map_or(State::Ask, |e| e.states[kind])
    }

    /// Whether there are answers about the program at `path`, this one or an older one.
    pub fn knows(&self, uid: u32, path: &str) -> bool {
        self.find(uid, path).is_some()
    }

    /// Whether the last answers were about another file at this place, such as an older version.
    pub fn has_changed(&self, uid: u32, program: &Program) -> bool {
        self.find(uid, &program.path).is_some_and(|i| self.entries[i].program.sum != program.sum)
    }

    /// Writes an answer down. Those about another file at this place are gone then.
    pub fn answer(&mut self, uid: u32, program: &Program, kind: usize, state: State) {
        let i = self.find(uid, &program.path).unwrap_or_else(|| {
            if self.entries.len() >= MOST {
                self.entries.remove(0);
            }
            self.entries.push(Entry { uid, program: program.clone(), states: Default::default() });
            self.entries.len() - 1
        });
        let e = &mut self.entries[i];
        if e.program.sum != program.sum {
            (e.program.sum, e.states) = (program.sum, Default::default());
        }
        e.states[kind] = state;
        self.entries.retain(|e| e.states != [State::Ask; COUNT]);
    }

    /// Changes what was said about the program at `path`. False if nothing was said about it.
    pub fn change(&mut self, uid: u32, path: &str, kind: usize, state: State) -> bool {
        let Some(program) = self.find(uid, path).map(|i| self.entries[i].program.clone()) else { return false };
        self.answer(uid, &program, kind, state);
        true
    }

    pub fn forget(&mut self, uid: u32, path: &str) -> bool {
        self.find(uid, path).map(|i| self.entries.remove(i)).is_some()
    }

    /// What user `uid` said, for the settings: `ask` or `allow`, then a line `SIGNS PATH` for each
    /// program (see [`read_list`]).
    pub fn list(&self, uid: u32) -> String {
        let mut s = String::from(if self.asks { "ask\n" } else { "allow\n" });
        for e in self.entries.iter().filter(|e| e.uid == uid) {
            _ = writeln!(s, "{} {}", signs(&e.states), escape(&e.program.path));
        }
        s
    }
}

/// Reads [`Book::list`]: whether the user is asked, and the programs with their answers.
pub fn read_list(text: &str) -> (bool, Vec<(String, [State; COUNT])>) {
    let mut lines = text.lines();
    let asks = lines.next() != Some("allow");
    let entry = |l: &str| l.split_once(' ').and_then(|(s, p)| Some((unescape(p)?, read_signs(s)?)));
    (asks, lines.filter_map(entry).collect())
}

/// Where the user is who could be asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Seat {
    /// Nowhere: a service, or something in the background without the desktop.
    #[default]
    Nobody,
    /// At a text console, where they typed what runs now.
    Console,
    /// At the desktop.
    Desktop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// The user said no at some time.
    Refuse,
    /// Nobody said anything and nobody can be asked: that is a no as well.
    Alone,
    /// The user has to be asked about the program at this place in the chain.
    Ask(usize),
}

/// Whether what runs for `chain` (what runs itself first, then whoever started it) may do things of
/// this `kind`. One no is enough, and everybody needs a yes: otherwise a program that was refused
/// would only have to start one that was not.
pub fn decide<'a>(book: &Book, uid: u32, chain: impl Iterator<Item = &'a Program>, kind: usize, seat: Seat) -> Verdict {
    if !book.asks {
        return Verdict::Allow;
    }
    let mut open = None;
    for (i, p) in chain.enumerate() {
        match book.state(uid, p, kind) {
            State::Refuse => return Verdict::Refuse,
            State::Ask => open = open.or(Some(i)),
            State::Allow => {}
        }
    }
    match (open, seat) {
        (None, _) | (_, Seat::Console) => Verdict::Allow,
        (Some(i), Seat::Desktop) => Verdict::Ask(i),
        (Some(_), Seat::Nobody) => Verdict::Alone,
    }
}

/// What the user is asked at the moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: u32,
    pub uid: u32,
    pub program: Program,
    pub kind: usize,
    /// The last answers were about another file at this place.
    pub changed: bool,
}

impl Question {
    /// `ID KIND CHANGED PATH`, for the desktop.
    pub fn text(&self) -> String {
        format!("{} {} {} {}", self.id, self.kind, u8::from(self.changed), escape(&self.program.path))
    }
}

/// What [`Question::text`] says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub id: u32,
    pub kind: usize,
    pub changed: bool,
    pub path: String,
}

impl Asked {
    pub fn read(text: &str) -> Option<Asked> {
        let mut parts = text.splitn(4, ' ');
        let id = parts.next()?.parse().ok()?;
        let kind = parts.next()?.parse().ok().filter(|k| *k < COUNT)?;
        Some(Asked { id, kind, changed: parts.next()? == "1", path: unescape(parts.next()?)? })
    }
}

/// One question at a time.
#[derive(Default)]
pub struct Desk {
    open: Option<Question>,
    last: u32,
}

impl Desk {
    pub const fn new() -> Desk {
        Desk { open: None, last: 0 }
    }

    pub fn open(&self) -> Option<&Question> {
        self.open.as_ref()
    }

    pub fn is_open(&self, id: u32) -> bool {
        self.open.as_ref().is_some_and(|q| q.id == id)
    }

    /// Asks something and gives the number of the question, or nothing while there is another one.
    pub fn ask(&mut self, uid: u32, program: &Program, kind: usize, changed: bool) -> Option<u32> {
        if self.open.is_some() {
            return None;
        }
        // 0 is no question.
        self.last = self.last.wrapping_add(1).max(1);
        self.open = Some(Question { id: self.last, uid, program: program.clone(), kind, changed });
        Some(self.last)
    }

    /// Ends question `id`, whether it was answered or nobody wants to know any more. An answer to
    /// another one does nothing.
    pub fn close(&mut self, id: u32) -> Option<Question> {
        self.open.take_if(|q| q.id == id)
    }
}

#[cfg(test)]
mod tests {
    use abi::permission::{NOTICES, POWER, SCREEN};

    use super::*;

    const ME: u32 = 1000;

    fn program(path: &str, what: u8) -> Program {
        Program { path: path.into(), sum: [what; 32] }
    }

    fn verdict(book: &Book, chain: &[Program], seat: Seat) -> Verdict {
        decide(book, ME, chain.iter(), SCREEN, seat)
    }

    #[test]
    fn the_user_and_the_system_are_not_asked() {
        for seat in [Seat::Nobody, Seat::Console, Seat::Desktop] {
            assert_eq!(verdict(&Book::new(), &[], seat), Verdict::Allow);
        }
    }

    #[test]
    fn without_an_answer_it_depends_on_where_the_user_is() {
        let all = [program("/home/snake", 1)];
        assert_eq!(verdict(&Book::new(), &all, Seat::Desktop), Verdict::Ask(0));
        assert_eq!(verdict(&Book::new(), &all, Seat::Console), Verdict::Allow);
        assert_eq!(verdict(&Book::new(), &all, Seat::Nobody), Verdict::Alone);
    }

    #[test]
    fn an_answer_counts_for_its_user_kind_and_file() {
        let (snake, newer) = (program("/home/snake", 1), program("/home/snake", 2));
        let mut book = Book::new();
        book.answer(ME, &snake, SCREEN, State::Allow);
        assert_eq!(book.state(ME, &snake, SCREEN), State::Allow);
        assert_eq!(book.state(ME, &snake, POWER), State::Ask);
        assert_eq!(book.state(ME + 1, &snake, SCREEN), State::Ask);
        assert_eq!(book.state(ME, &program("/home/snake2", 1), SCREEN), State::Ask);
        assert!(book.knows(ME, &snake.path) && !book.knows(ME + 1, &snake.path));
        assert!(!book.has_changed(ME, &snake) && !book.has_changed(ME + 1, &newer));
        // Another file at that place has to ask, and its answer takes the place of the old ones.
        assert_eq!(book.state(ME, &newer, SCREEN), State::Ask);
        assert!(book.has_changed(ME, &newer));
        book.answer(ME, &newer, POWER, State::Refuse);
        assert!(!book.has_changed(ME, &newer));
        assert_eq!(book.state(ME, &newer, SCREEN), State::Ask);
        assert_eq!(book.state(ME, &snake, SCREEN), State::Ask);
        assert_eq!(book.entries.len(), 1);
    }

    #[test]
    fn everybody_in_the_chain_needs_a_yes() {
        let (snake, helper) = (program("/home/snake", 1), program("/home/helper", 2));
        let chain = [helper.clone(), snake.clone()];
        let mut book = Book::new();
        book.answer(ME, &helper, SCREEN, State::Allow);
        assert_eq!(verdict(&book, &chain, Seat::Desktop), Verdict::Ask(1));
        book.answer(ME, &snake, SCREEN, State::Refuse);
        for seat in [Seat::Nobody, Seat::Console, Seat::Desktop] {
            assert_eq!(verdict(&book, &chain, seat), Verdict::Refuse);
        }
        // A refused one finds no way through a program that nobody has asked about yet.
        assert_eq!(verdict(&book, &[program("/home/copy", 3), snake.clone()], Seat::Desktop), Verdict::Refuse);
        book.answer(ME, &snake, SCREEN, State::Allow);
        assert_eq!(verdict(&book, &chain, Seat::Nobody), Verdict::Allow);
    }

    #[test]
    fn the_switch_allows_everything_and_keeps_the_answers() {
        let snake = program("/home/snake", 1);
        let mut book = Book::new();
        book.answer(ME, &snake, SCREEN, State::Refuse);
        book.asks = false;
        assert_eq!(verdict(&book, std::slice::from_ref(&snake), Seat::Nobody), Verdict::Allow);
        let mut book = Book::read(&book.text());
        assert!(!book.asks);
        book.asks = true;
        assert_eq!(verdict(&book, &[snake], Seat::Desktop), Verdict::Refuse);
    }

    #[test]
    fn the_settings_change_and_forget() {
        let snake = program("/home/snake", 1);
        let mut book = Book::new();
        assert!(!book.change(ME, "/home/snake", SCREEN, State::Allow));
        book.answer(ME, &snake, SCREEN, State::Refuse);
        book.answer(ME, &snake, NOTICES, State::Refuse);
        assert!(!book.change(ME + 1, "/home/snake", SCREEN, State::Allow));
        assert!(book.change(ME, "/home/snake", SCREEN, State::Allow));
        assert_eq!(book.state(ME, &snake, SCREEN), State::Allow);
        assert!(book.forget(ME, "/home/snake"));
        assert!(!book.forget(ME, "/home/snake"));
        assert_eq!(book.state(ME, &snake, NOTICES), State::Ask);
        // One about which nothing is left to say goes from the list.
        book.answer(ME, &snake, SCREEN, State::Refuse);
        book.change(ME, "/home/snake", SCREEN, State::Ask);
        assert_eq!(book.list(ME), "ask\n");
    }

    #[test]
    fn answers_survive_the_file() {
        let mut book = Book::new();
        // A name cannot pretend to be another line.
        let odd = program("/home/ 100% เกม\n+++++ 1000 x\u{7f}", 0xab);
        book.answer(ME, &odd, POWER, State::Allow);
        book.answer(7, &program("/home/snake", 1), SCREEN, State::Refuse);
        let again = Book::read(&book.text());
        assert_eq!(again.text(), book.text());
        assert_eq!(book.text().lines().count(), 3);
        assert_eq!(again.state(ME, &odd, POWER), State::Allow);
        let (asks, list) = read_list(&again.list(ME));
        assert!(asks);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].0.as_str(), list[0].1[POWER]), (odd.path.as_str(), State::Allow));
    }

    #[test]
    fn a_damaged_file_allows_nothing() {
        let sum = "01".repeat(32);
        let good = format!("+???? 1000 {sum} /home/snake");
        assert_eq!(Book::read(&format!("{FIRST_LINE}\n{good}\n")).entries.len(), 1);
        // Without the first line it is no such file.
        assert_eq!(Book::read(&good).entries.len(), 0);
        for bad in [
            "",
            "+",
            "+????",
            &format!("+?????? 1000 {sum} /home/snake"),
            &format!("*???? 1000 {sum} /home/snake"),
            &format!(" 1000 {sum} /home/snake"),
            &format!("+???? -1 {sum} /home/snake"),
            &format!("+???? 1000 {} /home/snake", &sum[1..]),
            &format!("+???? 1000 {}zz /home/snake", &sum[2..]),
            &format!("+???? 1000 {}é /home/snake", &sum[2..]),
            &format!("+???? 1000 {sum} home/snake"),
            &format!("+???? 1000 {sum} /home/%2"),
            &format!("+???? 1000 {sum} /home/%ff"),
            "allow everything ",
        ] {
            let book = Book::read(&format!("{FIRST_LINE}\n{bad}\n"));
            assert!(book.asks && book.entries.is_empty(), "{bad:?}");
        }
        // A file from before there were so many kinds: nothing was said about the new ones.
        let older = Book::read(&format!("{FIRST_LINE}\n-+ 1000 {sum} /home/snake\n"));
        let states = [0, 1, COUNT - 1].map(|k| older.state(ME, &program("/home/snake", 1), k));
        assert_eq!(states, [State::Refuse, State::Allow, State::Ask]);
        // The first of two lines about the same program counts.
        let twice = Book::read(&format!("{FIRST_LINE}\n-???? 1000 {sum} /home/snake\n{good}\n"));
        assert_eq!(twice.state(ME, &program("/home/snake", 1), SCREEN), State::Refuse);
    }

    #[test]
    fn every_change_of_a_byte_is_read_without_trouble() {
        let mut book = Book::new();
        book.answer(ME, &program("/home/a%b", 0x5c), SCREEN, State::Refuse);
        let text = book.text().into_bytes();
        for i in 0..text.len() {
            for b in [0, b'\n', b' ', b'%', b'+', b'9', 0x7f] {
                let mut t = text.clone();
                t[i] = b;
                let read = Book::read(&String::from_utf8(t).unwrap());
                assert!(read.asks && read.entries.len() <= 1);
            }
        }
    }

    #[test]
    fn the_oldest_is_forgotten_when_there_are_too_many() {
        let mut book = Book::new();
        for i in 0..=MOST {
            book.answer(ME, &program(&format!("/home/{i}"), 1), SCREEN, State::Refuse);
        }
        assert_eq!(book.entries.len(), MOST);
        assert_eq!(book.state(ME, &program("/home/0", 1), SCREEN), State::Ask);
        assert_eq!(book.state(ME, &program(&format!("/home/{MOST}"), 1), SCREEN), State::Refuse);
    }

    #[test]
    fn one_question_at_a_time() {
        let (snake, other) = (program("/home/snake", 1), program("/home/o %\n", 2));
        let mut desk = Desk::new();
        let first = desk.ask(ME, &snake, SCREEN, false).unwrap();
        assert_eq!(desk.ask(ME, &other, POWER, false), None);
        assert_eq!(desk.close(first + 1), None);
        assert!(desk.is_open(first));
        assert_eq!(desk.close(first).unwrap().program, snake);
        assert_eq!(desk.close(first), None);
        let second = desk.ask(ME, &other, POWER, true).unwrap();
        // A late answer to the first one is no answer to the second.
        assert_ne!(first, second);
        assert_eq!(desk.close(first), None);
        let told = Asked::read(&desk.open().unwrap().text());
        assert_eq!(told, Some(Asked { id: second, kind: POWER, changed: true, path: other.path }));
        assert_eq!(Asked::read("1 2 0"), None);
        assert_eq!(Asked::read("1 99 0 /home/a"), None);
    }

    #[test]
    fn there_is_no_question_zero() {
        let mut desk = Desk { open: None, last: u32::MAX };
        assert_eq!(desk.ask(ME, &program("/a", 1), SCREEN, false), Some(1));
    }
}
