//! `less` shows text page by page.

use crate::tool::{Ended, Options, Out, all_lines, run, width_of};
use rt::pty;
use std::io::{Write, stdout};

const HELP: &str = "less [file…]
Shows text page by page, also from a pipe.
  Space, b: a page on, back     arrows, j, k: a line     g, G: beginning, end
  /text Enter: finds text   n, N: the next one, the one before     q: ends";

/// Where keys come from: standard input can be a pipe.
pub const KEYS: usize = 2;

pub fn main() {
    run("less", HELP, "NRSF", less);
}

fn less(o: Options, out: Out) -> Ended {
    let (lines, code) = all_lines("less", &o.rest)?;
    let old = match pty::mode(KEYS) {
        Ok(m) if pty::is_terminal(1) => m,
        // Nobody can turn pages: it is like `cat`.
        _ => {
            for l in lines {
                out.write_all(&l)?;
                out.write_all(b"\n")?;
            }
            return Ok(code);
        }
    };
    let text: Vec<String> = lines.iter().map(|l| clean(&String::from_utf8_lossy(l))).collect();
    let _ = pty::set_mode(KEYS, old & !(pty::ICANON | pty::ECHO | pty::ISIG));
    print(b"\x1b[?1049h\x1b[?25l");
    let r = show(&text);
    print(b"\x1b[?25h\x1b[?1049l");
    let _ = pty::set_mode(KEYS, old);
    r.map(|()| code)
}

pub fn print(b: &[u8]) {
    let mut o = stdout();
    let _ = o.write_all(b).and_then(|()| o.flush());
}

/// Text cannot steer the terminal: it is shown without codes.
pub fn clean(l: &str) -> String {
    let mut new = String::new();
    let mut signs = l.chars().peekable();
    while let Some(c) = signs.next() {
        match c {
            '\x1b' if signs.next_if_eq(&'[').is_some() => while signs.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
            '\t' => new.push_str("    "),
            c if c.is_control() => {}
            c => new.push(c),
        }
    }
    new
}

/// What is shown: the first line, and how far into it.
struct Pages<'a> {
    text: &'a [String],
    rows: Vec<(usize, usize, usize)>,
    width: usize,
    top: usize,
    find: String,
}

impl Pages<'_> {
    /// Breaks the lines for a width, and stays at the same text.
    fn fold(&mut self, width: usize) {
        let place = self.rows.get(self.top).map(|r| (r.0, r.1));
        self.width = width;
        self.rows.clear();
        for (i, l) in self.text.iter().enumerate() {
            let (mut from, mut n) = (0, 0);
            for (at, c) in l.char_indices() {
                let wide = width_of(c);
                if n + wide > width.max(2) {
                    self.rows.push((i, from, at));
                    (from, n) = (at, 0);
                }
                n += wide;
            }
            self.rows.push((i, from, l.len()));
        }
        self.top = place.map_or(0, |p| self.rows.partition_point(|r| (r.0, r.1) <= p).saturating_sub(1));
    }

    fn go(&mut self, by: isize, height: usize) {
        self.top = self.top.saturating_add_signed(by).min(self.rows.len().saturating_sub(height));
    }

    fn next(&mut self, back: bool, height: usize) -> bool {
        let has = |r: &(usize, usize, usize)| self.text[r.0][r.1..r.2].to_lowercase().contains(&self.find);
        let found = if self.find.is_empty() {
            None
        } else if back {
            self.rows[..self.top].iter().rposition(has)
        } else {
            self.rows.iter().skip(self.top + 1).position(has).map(|i| i + self.top + 1)
        };
        if let Some(f) = found {
            self.top = f;
            self.go(0, height);
        }
        found.is_some()
    }
}

/// Columns and lines for the text.
fn room() -> (usize, usize) {
    let (rows, columns) = pty::size(1).unwrap_or((24, 80));
    (usize::from(columns).max(8), usize::from(rows).max(2) - 1)
}

fn show(text: &[String]) -> Result<(), crate::tool::Stop> {
    let mut p = Pages { text, rows: Vec::new(), width: 0, top: 0, find: String::new() };
    let mut typed: Option<String> = None;
    let mut note = "";
    let mut keys = Vec::new();
    loop {
        let (w, h) = room();
        if w != p.width {
            p.fold(w);
        }
        p.go(0, h);
        let mut page = String::from("\x1b[H");
        for i in 0..h {
            match p.rows.get(p.top + i) {
                Some(&(l, a, b)) => page.push_str(&text[l][a..b]),
                None => page.push('~'),
            }
            page.push_str("\x1b[K\r\n");
        }
        let end = (p.top + h).min(p.rows.len());
        let foot = match &typed {
            Some(t) => format!("/{t}"),
            None if !note.is_empty() => note.to_owned(),
            None if end == p.rows.len() => "(end)  q: quit".to_owned(),
            None => format!("{}%  Space: more, q: quit", end * 100 / p.rows.len().max(1)),
        };
        page.push_str(&format!("\x1b[7m{}\x1b[0m\x1b[K", foot.chars().take(w - 1).collect::<String>()));
        print(page.as_bytes());
        note = "";

        let mut buf = [0; 64];
        // A new size of the window is seen while nobody types.
        let mut wait = [abi::PollFd { fd: KEYS as i32, events: abi::poll::IN, revents: 0 }];
        while !matches!(rt::fs::poll(&mut wait, Some(300)), Ok(n) if n > 0) {
            if room() != (w, h) {
                break;
            }
            if wait[0].revents != 0 {
                break;
            }
        }
        if wait[0].revents == 0 {
            continue;
        }
        match rt::fs::read_fd(KEYS, &mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => keys.extend_from_slice(&buf[..n]),
            Err(e) if e == -abi::err::EINTR => continue,
            Err(_) => return Ok(()),
        }
        while !keys.is_empty() {
            let (key, len) = one_key(&keys);
            keys.drain(..len);
            if let Some(t) = &mut typed {
                match key {
                    Key::Sign('\r' | '\n') => {
                        p.find = std::mem::take(t).to_lowercase();
                        typed = None;
                        if !p.next(false, h) {
                            note = "not found";
                        }
                    }
                    Key::Sign('\x7f' | '\x08') => {
                        if t.pop().is_none() {
                            typed = None;
                        }
                    }
                    Key::Sign('\x1b' | '\x03') => typed = None,
                    Key::Sign(c) if !c.is_control() => t.push(c),
                    _ => {}
                }
                continue;
            }
            let page = h as isize;
            match key {
                Key::Sign('q' | 'Q' | '\x03') => return Ok(()),
                Key::Sign(' ' | 'f') | Key::Code('6') => p.go(page, h),
                Key::Sign('b') | Key::Code('5') => p.go(-page, h),
                Key::Sign('j' | '\r' | '\n') | Key::Code('B') => p.go(1, h),
                Key::Sign('k') | Key::Code('A') => p.go(-1, h),
                Key::Sign('d') => p.go(page / 2, h),
                Key::Sign('u') => p.go(-page / 2, h),
                Key::Sign('g') | Key::Code('H' | '1') => p.top = 0,
                Key::Sign('G') | Key::Code('F' | '4') => p.go(isize::MAX, h),
                Key::Sign('/') => typed = Some(String::new()),
                Key::Sign('n') if !p.next(false, h) => note = "not found",
                Key::Sign('N') if !p.next(true, h) => note = "not found",
                _ => {}
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Key {
    Sign(char),
    /// The letter or number of a key like an arrow.
    Code(char),
}

/// The first key of what was read, and its length.
fn one_key(b: &[u8]) -> (Key, usize) {
    if b[0] == 0x1b && b.len() > 2 && matches!(b[1], b'[' | b'O') {
        let end = b[2..].iter().position(|c| (b'@'..=b'~').contains(c)).map_or(b.len(), |i| i + 3);
        let last = b[end - 1];
        return (Key::Code(if last == b'~' { b[2] } else { last } as char), end);
    }
    let len = match b[0] {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0.. => 4,
        _ => 1,
    }
    .min(b.len());
    (Key::Sign(std::str::from_utf8(&b[..len]).ok().and_then(|s| s.chars().next()).unwrap_or('\0')), len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read() {
        assert_eq!(one_key(b"\x1b[Aq"), (Key::Code('A'), 3));
        assert_eq!(one_key(b"\x1b[5~"), (Key::Code('5'), 4));
        assert_eq!(one_key("กx".as_bytes()), (Key::Sign('ก'), 3));
        assert_eq!(one_key(b"\x1b"), (Key::Sign('\x1b'), 1));
        assert_eq!(one_key(&[0xe0]), (Key::Sign('\0'), 1));
    }

    #[test]
    fn pages_are_turned() {
        let text: Vec<String> = ["abcdefghij", "", "น้ำที่นี่", "Last"].map(str::to_owned).to_vec();
        let mut p = Pages { text: &text, rows: Vec::new(), width: 0, top: 0, find: String::new() };
        p.fold(4);
        assert_eq!(p.rows[..4], [(0, 0, 4), (0, 4, 8), (0, 8, 10), (1, 0, 0)]);
        p.go(2, 2);
        p.fold(8);
        assert_eq!(p.rows[p.top].0, 0);
        p.find = "last".into();
        assert!(p.next(false, 1) && p.rows[p.top].0 == 3);
        assert!(!p.next(false, 1));
        p.go(isize::MAX, 100);
        assert_eq!(p.top, 0);
        assert_eq!(clean("\x1b[31mred\x1b[0m\ta\x07"), "red    a");
    }
}
