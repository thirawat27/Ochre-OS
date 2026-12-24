//! `sh`: the shell in a terminal that is already there, such as the text mode, a serial port or a
//! connection from another computer. It has the language and the commands of the Terminal.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use abi::{err, sig};

use crate::complete::{self, Choices};
use crate::edit::{Far, Line};
use crate::prompt::{Band, time_taken};
use crate::screen::{Ink, Style, bits, columns, width};
use crate::shell::{self, Runner, START_FILE, Session, Shell, lock, read_history};
use crate::view::menu_rows;

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_interrupt(_: u32) {
    INTERRUPTED.store(true, Relaxed);
}

/// Whether Ctrl+C was typed since the line began.
pub fn interrupted() -> bool {
    INTERRUPTED.load(Relaxed)
}

/// A text with the codes for its style.
pub fn styled(text: &str, s: Style) -> String {
    let mut codes = Vec::new();
    for (bit, code) in [(bits::BOLD, 1), (bits::DIM, 2), (bits::ITALIC, 3), (bits::UNDERLINE, 4), (bits::REVERSE, 7), (bits::STRIKE, 9)] {
        if s.bits & bit != 0 {
            codes.push(code.to_string());
        }
    }
    for (ink, code) in [(s.ink, 38), (s.ground, 48)] {
        match ink {
            Ink::Usual => {}
            Ink::Index(i) => codes.push(format!("{code};5;{i}")),
            Ink::Rgb(r, g, b) => codes.push(format!("{code};2;{r};{g};{b}")),
        }
    }
    if codes.is_empty() {
        return text.into();
    }
    // The end of a line is not colored: some terminals would fill the rest of it.
    let (inside, end) = text.strip_suffix('\n').map_or((text, ""), |t| (t, "\n"));
    format!("\x1b[{}m{inside}\x1b[0m{end}", codes.join(";"))
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = std::env::current_dir().map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned());
    // Programs are started with these three, which whoever started the shell may have closed. What
    // is opened gets the lowest number that is free.
    for fd in 0..3 {
        match rt::fs::dup(fd) {
            Ok(copy) => rt::fs::close_fd(copy),
            Err(_) => _ = rt::fs::File::open("/dev/null", abi::open::READ | abi::open::WRITE).map(std::mem::forget),
        }
    }
    // Ctrl+C is for the line that runs, never for the shell itself.
    let _ = rt::signal::handle(sig::INT, on_interrupt);
    let session = Session::outside(&folder, Arc::new(Mutex::new(Vec::new())));
    let mut shell = lock(&session.shell).clone();
    shell.vars.extend(std::env::vars());
    shell.vars.insert("PWD".into(), folder);
    let mut run = Runner::new(&session);
    match args.first().map(String::as_str) {
        Some("-c") => match args.get(1) {
            Some(line) => run.line(&mut shell, line),
            None => {
                session.print("usage: sh [-c line | file]\n", shell::ERROR);
                shell.status = 2;
            }
        },
        Some(file) if !file.starts_with('-') => {
            let path = shell.path(file);
            run.script(&mut shell, &path);
        }
        Some(_) => {
            session.print("usage: sh [-c line | file]\n", shell::ERROR);
            shell.status = 2;
        }
        None if rt::pty::is_terminal(0) => Typist::new(&session).talk(&mut shell),
        None => {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                run.line(&mut shell, &line);
                if session.exit.load(Relaxed) {
                    break;
                }
            }
        }
    }
    drop(run);
    std::process::exit(shell.status);
}

/// What was typed, from the codes that terminals send.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Text(String),
    Ctrl(u8),
    Enter,
    Tab { back: bool },
    Backspace { word: bool },
    Delete,
    Side { back: bool, word: bool },
    End { back: bool },
    History { back: bool },
    Other,
}

/// Takes the first key from `b`. `None`: its rest did not arrive yet.
fn take_key(b: &mut Vec<u8>) -> Option<Key> {
    let (key, n) = match *b.first()? {
        0x1b => escape(b)?,
        b'\r' | b'\n' => (Key::Enter, 1),
        b'\t' => (Key::Tab { back: false }, 1),
        0x7f => (Key::Backspace { word: false }, 1),
        8 => (Key::Backspace { word: true }, 1),
        c if c < 0x20 => (Key::Ctrl(c + b'a' - 1), 1),
        _ => {
            let n = b.iter().position(|c| *c < 0x20 || *c == 0x7f).unwrap_or(b.len());
            match std::str::from_utf8(&b[..n]) {
                Ok(t) => (Key::Text(t.into()), n),
                Err(e) if e.valid_up_to() > 0 => (Key::Text(String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned()), e.valid_up_to()),
                Err(e) => (Key::Other, e.error_len().or((n < b.len()).then_some(n))?),
            }
        }
    };
    b.drain(..n);
    Some(key)
}

/// A key that begins with `ESC`, and its length.
fn escape(b: &[u8]) -> Option<(Key, usize)> {
    let word = |c: u8| match c {
        b'b' => Key::Side { back: true, word: true },
        b'f' => Key::Side { back: false, word: true },
        0x7f | 8 => Key::Backspace { word: true },
        _ => Key::Other,
    };
    if !matches!(b.get(1)?, b'[' | b'O') {
        return Some((word(b[1]), 2));
    }
    let end = 2 + b[2..].iter().position(|c| (0x40..0x7f).contains(c))?;
    let told: Vec<&[u8]> = b[2..end].split(|c| *c == b';').collect();
    let with = told.get(1).is_some_and(|m| !matches!(*m, b"1" | b"2"));
    let key = match (b[end], told[0]) {
        (b'A', _) => Key::History { back: true },
        (b'B', _) => Key::History { back: false },
        (b'C', _) => Key::Side { back: false, word: with },
        (b'D', _) => Key::Side { back: true, word: with },
        (b'H', _) | (b'~', b"1" | b"7") => Key::End { back: true },
        (b'F', _) | (b'~', b"4" | b"8") => Key::End { back: false },
        (b'~', b"3") => Key::Delete,
        (b'Z', _) => Key::Tab { back: true },
        _ => Key::Other,
    };
    Some((key, end + 1))
}

/// The line that is being typed, and how it was drawn.
struct Typist<'a> {
    session: &'a Arc<Session>,
    line: Line,
    choices: Option<Choices>,
    earlier: Option<(usize, String)>,
    typed: Vec<u8>,
    /// The caret is so many rows below the first one of the line.
    below: usize,
}

/// What became of a line.
enum Typed {
    Line(String),
    Left,
    End,
}

const GOLD: &str = "\x1b[38;2;217;143;58m";

impl<'a> Typist<'a> {
    fn new(session: &'a Arc<Session>) -> Self {
        *lock(&session.history) = read_history();
        Self { session, line: Line::default(), choices: None, earlier: None, typed: Vec::new(), below: 0 }
    }

    fn talk(&mut self, shell: &mut Shell) {
        let me = std::process::id();
        if rt::fs::exists(START_FILE) {
            Runner::new(self.session).script(shell, START_FILE);
            shell.status = 0;
        }
        while !self.session.exit.load(Relaxed) {
            let _ = rt::pty::set_foreground(0, me);
            // Every key comes at once, and Ctrl+C as one of them.
            let _ = rt::pty::set_mode(0, rt::pty::ONLCR);
            self.session.write(band(&Band::of(shell)).as_bytes());
            let typed = self.read(shell);
            let _ = rt::pty::set_mode(0, rt::pty::DEFAULT_MODE);
            INTERRUPTED.store(false, Relaxed);
            match typed {
                Typed::Line(line) if line.trim().is_empty() => {}
                Typed::Line(line) => {
                    if !line.starts_with(' ') {
                        shell::remember(&self.session.history, &line);
                    }
                    let began = rt::time::uptime_ms();
                    Runner::typed(self.session).line(shell, &line);
                    shell.took = rt::time::uptime_ms().saturating_sub(began);
                }
                Typed::Left => shell.status = 128 + sig::INT as i32,
                Typed::End => break,
            }
        }
    }

    fn read(&mut self, shell: &Shell) -> Typed {
        (self.below, self.choices, self.earlier) = (0, None, None);
        loop {
            while let Some(k) = take_key(&mut self.typed) {
                if let Some(end) = self.key(k, shell) {
                    self.choices = None;
                    self.line.caret = self.line.text.len();
                    self.draw();
                    self.session.write(if matches!(end, Typed::Left) { b"^C\n" } else { b"\n" });
                    let line = self.line.take();
                    return if let Typed::Line(_) = end { Typed::Line(line) } else { end };
                }
            }
            self.draw();
            let mut buf = [0; 1024];
            match rt::fs::read_fd(0, &mut buf) {
                Ok(0) => return Typed::End,
                Ok(n) => self.typed.extend_from_slice(&buf[..n]),
                // The size of the terminal changed: it is drawn again.
                Err(e) if e == -err::EINTR => {}
                Err(_) => return Typed::End,
            }
        }
    }

    fn key(&mut self, k: Key, shell: &Shell) -> Option<Typed> {
        if !matches!(k, Key::Tab { .. }) {
            self.choices = None;
        }
        if !matches!(k, Key::History { .. }) {
            self.earlier = None;
        }
        let far = |word: bool| if word { Far::Word } else { Far::Sign };
        match k {
            Key::Text(t) => self.line.insert(&t),
            Key::Enter => return Some(Typed::Line(String::new())),
            Key::Ctrl(b'c') => return Some(Typed::Left),
            Key::Ctrl(b'd') if self.line.text.is_empty() => return Some(Typed::End),
            Key::Ctrl(b'd') | Key::Delete => self.line.delete(false, Far::Sign),
            Key::Backspace { word } => self.line.delete(true, far(word)),
            Key::Ctrl(b'w') => self.line.delete(true, Far::Word),
            Key::Ctrl(b'u') => self.line.delete(true, Far::All),
            Key::Ctrl(b'k') => self.line.delete(false, Far::All),
            Key::Ctrl(b'z') => self.line.undo(true),
            Key::Ctrl(b'a') => self.line.go(true, Far::All, false),
            Key::Ctrl(b'e') => self.line.go(false, Far::All, false),
            Key::End { back } => self.line.go(back, Far::All, false),
            Key::Side { back, word } => self.line.go(back, far(word), false),
            Key::Ctrl(b'l') => {
                self.session.clear();
                self.session.write(band(&Band::of(shell)).as_bytes());
                self.below = 0;
            }
            Key::Tab { back } => match &mut self.choices {
                Some(c) => c.step(&mut self.line, back),
                None => self.choices = complete::complete(&mut self.line, shell),
            },
            Key::History { back } => {
                let all = lock(&self.session.history);
                complete::walk(&mut self.line, &mut self.earlier, &all, back);
            }
            Key::Ctrl(_) | Key::Other => {}
        }
        None
    }

    /// Draws the line, and the list below it, over what was there.
    fn draw(&mut self) {
        let cols = self.session.size().0.max(2);
        let user = &self.session.user;
        let lead = columns(user) + 3;
        let mut out = String::new();
        if self.below > 0 {
            out += &format!("\x1b[{}A", self.below);
        }
        out += &format!("\r\x1b[J{user} {GOLD}\x1b[1m»\x1b[0m {}", self.line.text);
        let (caret, end) = (place(lead, &self.line.text[..self.line.caret], cols), place(lead, &self.line.text, cols));
        if end.1 == 0 {
            // A terminal only goes on to the next row with the next sign.
            out += " \r";
        }
        let mut last = end.0;
        if let Some(c) = &self.choices {
            for row in menu_rows(c, cols) {
                out += "\r\n";
                last += 1;
                let mut x = 0;
                for (at, name, chosen) in row {
                    out += &" ".repeat(at.saturating_sub(x));
                    out += &if chosen { format!("\x1b[7m{name}\x1b[0m") } else { format!("\x1b[2m{name}\x1b[0m") };
                    x = at + columns(&name);
                }
            }
        }
        if last > caret.0 {
            out += &format!("\x1b[{}A", last - caret.0);
        }
        out += "\r";
        if caret.1 > 0 {
            out += &format!("\x1b[{}C", caret.1);
        }
        self.below = caret.0;
        self.session.write(out.as_bytes());
    }
}

/// Row and column after a text that begins in a column.
fn place(from: usize, text: &str, cols: usize) -> (usize, usize) {
    let (mut row, mut x) = (from / cols, from % cols);
    for w in text.chars().map(width) {
        if x + w > cols {
            (row, x) = (row + 1, 0);
        }
        x += w;
    }
    if x >= cols { (row + 1, 0) } else { (row, x) }
}

/// The row above the line: where one is, how long the last line took, the time and what went wrong.
fn band(b: &Band) -> String {
    let folder = match b.folder.strip_prefix("/home") {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => b.folder.clone(),
    };
    let mut parts = vec![((0x6b, 0x41, 0x17), 0xff, "ochre".to_owned()), ((0xd8, 0x7a, 0x2a), 0, folder)];
    if b.took > 0 {
        parts.push(((0xdf, 0xa0, 0x68), 0, time_taken(b.took)));
    }
    parts.push(((0xe4, 0xc0, 0x9c), 0, format!("{:02}:{:02}", b.hour, b.minute)));
    if b.status != 0 {
        parts.push(((0xb0, 0x30, 0x3c), 0xff, format!("error {}", b.status)));
    }
    let shown: String = parts.iter().map(|((r, g, b), ink, text)| format!("\x1b[48;2;{r};{g};{b};38;2;{ink};{ink};{ink}m {text} ")).collect();
    format!("{shown}\x1b[0m\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(b: &[u8]) -> Vec<Key> {
        let mut b = b.to_vec();
        std::iter::from_fn(|| take_key(&mut b)).collect()
    }

    #[test]
    fn keys_are_known_by_their_codes() {
        assert_eq!(keys("lsก\r".as_bytes()), [Key::Text("lsก".into()), Key::Enter]);
        assert_eq!(
            keys(b"\x1b[A\x1bOB\x1b[1;5D\x1b[3~\x1b[Z"),
            [Key::History { back: true }, Key::History { back: false }, Key::Side { back: true, word: true }, Key::Delete, Key::Tab { back: true }]
        );
        assert_eq!(keys(b"\x03\x7f\x1b\x7f"), [Key::Ctrl(b'c'), Key::Backspace { word: false }, Key::Backspace { word: true }]);
    }

    #[test]
    fn half_a_key_waits_for_the_rest() {
        let mut b = vec![0x1b, b'['];
        assert_eq!(take_key(&mut b), None);
        b.push(b'H');
        assert_eq!(take_key(&mut b), Some(Key::End { back: true }));
        // The first two bytes of three.
        b.extend_from_slice(&"ก".as_bytes()[..2]);
        assert_eq!(take_key(&mut b), None);
        b.push("ก".as_bytes()[2]);
        assert_eq!(take_key(&mut b), Some(Key::Text("ก".into())));
        // What is no text does not stay there for ever.
        assert_eq!(keys(&[0xff, b'a']), [Key::Other, Key::Text("a".into())]);
        assert_eq!(keys(&[0xe0, b'\r']), [Key::Other, Key::Enter]);
    }

    #[test]
    fn the_caret_is_found_in_long_lines() {
        assert_eq!(place(7, "abc", 20), (0, 10));
        assert_eq!(place(7, "abc", 10), (1, 0));
        assert_eq!(place(7, "ab中x", 10), (1, 3), "a wide sign does not fit into the last column");
        assert_eq!(place(0, "กี่", 10), (0, 1));
    }

    #[test]
    fn styles_are_codes() {
        assert_eq!(styled("a\n", shell::PLAIN), "a\n");
        assert_eq!(styled("a\n", shell::ERROR), "\x1b[38;5;9ma\x1b[0m\n");
    }
}
