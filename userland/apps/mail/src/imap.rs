//! The mail that lies on a server: IMAP4rev1 (RFC 3501), as much of it as a mail program needs.

use zeroize::Zeroizing;

use crate::code::from_folder;
use crate::message::{Head, date, head};
use crate::wire::{Dial, Lines, Result, Safety, Server, Trouble, said};

/// The longest answer that is no message, and the longest message.
const MOST: usize = 2 << 20;
pub const MOST_MESSAGE: usize = 48 << 20;
/// Lists in each other.
const DEEPEST: usize = 40;
const MOST_FOLDERS: usize = 500;
/// How many messages are asked for at once.
pub const PAGE: usize = 50;

/// A piece of an answer. A word and a text in quotes are the same.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Nil,
    Text(Vec<u8>),
    List(Vec<Value>),
}

impl Value {
    fn text(&self) -> &[u8] {
        if let Self::Text(t) = self { t } else { b"" }
    }

    fn list(&self) -> &[Value] {
        if let Self::List(l) = self { l } else { &[] }
    }

    fn is(&self, word: &str) -> bool {
        self.text().eq_ignore_ascii_case(word.as_bytes())
    }

    fn number(&self) -> Option<u32> {
        std::str::from_utf8(self.text()).ok()?.parse().ok()
    }
}

/// The number in `{123}` at the end of a line: so many bytes follow.
fn literal(line: &[u8]) -> Option<usize> {
    let line = line.trim_ascii_end().strip_suffix(b"}")?;
    let digits = &line[line.iter().rposition(|b| *b == b'{')? + 1..];
    let digits = digits.strip_suffix(b"+").unwrap_or(digits);
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// Takes an answer apart. Literals are in it as they were sent.
fn values(raw: &[u8]) -> Result<Vec<Value>> {
    let mut open: Vec<Vec<Value>> = vec![Vec::new()];
    let mut i = 0;
    while i < raw.len() {
        let value = match raw[i] {
            b' ' | b'\r' | b'\n' | b'\t' => {
                i += 1;
                continue;
            }
            b'(' => {
                i += 1;
                if open.len() > DEEPEST {
                    return Err(Trouble::Odd("lists"));
                }
                open.push(Vec::new());
                continue;
            }
            b')' => {
                i += 1;
                let done = if open.len() > 1 { open.pop() } else { None };
                Value::List(done.ok_or(Trouble::Odd("lists"))?)
            }
            b'"' => {
                let mut text = Vec::new();
                i += 1;
                while i < raw.len() && raw[i] != b'"' {
                    i += usize::from(raw[i] == b'\\' && i + 1 < raw.len());
                    text.push(raw[i]);
                    i += 1;
                }
                i += 1;
                Value::Text(text)
            }
            b'{' => {
                let end = raw[i..].iter().position(|b| *b == b'\n').map_or(raw.len(), |n| i + n + 1);
                let count = literal(&raw[i..end]).ok_or(Trouble::Odd("sizes"))?;
                let to = end.saturating_add(count).min(raw.len());
                i = to;
                Value::Text(raw[end..to].to_vec())
            }
            _ => {
                let from = i;
                let mut square = 0;
                while i < raw.len() && !matches!(raw[i], b'\r' | b'\n') && (square > 0 || !matches!(raw[i], b' ' | b'(' | b')')) {
                    match raw[i] {
                        b'[' => square += 1,
                        b']' if square > 0 => square -= 1,
                        _ => {}
                    }
                    i += 1;
                }
                let word = &raw[from..i];
                if word.eq_ignore_ascii_case(b"NIL") { Value::Nil } else { Value::Text(word.to_vec()) }
            }
        };
        if let Some(last) = open.last_mut() {
            last.push(value);
        }
    }
    if open.len() == 1 { Ok(open.pop().unwrap_or_default()) } else { Err(Trouble::Odd("lists")) }
}

/// What a folder is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    Inbox,
    Drafts,
    Sent,
    Archive,
    Junk,
    Trash,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    /// As the server calls it.
    pub raw: String,
    pub name: String,
    pub used: Use,
    pub unread: u32,
}

/// A message in a list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub uid: u32,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub size: u32,
    pub head: Head,
}

fn used(flags: &[Value], name: &str) -> Use {
    let kinds = [(Use::Drafts, "\\Drafts"), (Use::Sent, "\\Sent"), (Use::Archive, "\\Archive"), (Use::Junk, "\\Junk"), (Use::Trash, "\\Trash")];
    if let Some(k) = kinds.iter().find(|k| flags.iter().any(|f| f.is(k.1))) {
        return k.0;
    }
    let low = name.to_lowercase();
    let last = low.rsplit(['/', '.']).next().unwrap_or("");
    match last {
        _ if low == "inbox" => Use::Inbox,
        "drafts" | "draft" | "ร่างจดหมาย" | "ฉบับร่าง" => Use::Drafts,
        "sent" | "sent items" | "sent messages" | "sent mail" | "จดหมายที่ส่งแล้ว" | "ส่งแล้ว" => Use::Sent,
        "archive" | "archives" => Use::Archive,
        "junk" | "spam" | "junk e-mail" | "junk email" | "bulk mail" | "จดหมายขยะ" => Use::Junk,
        "trash" | "deleted items" | "deleted messages" | "bin" | "ถังขยะ" => Use::Trash,
        _ => Use::Other,
    }
}

/// A command in pieces: words, and texts of the user.
enum Say<'a> {
    Word(&'a str),
    Text(&'a [u8]),
}

pub struct Imap {
    lines: Lines,
    count: u32,
    /// What the server can do, in capitals.
    can: Vec<String>,
    /// The folder that is open, and how many messages are in it.
    folder: Option<(String, u32)>,
}

impl Imap {
    pub fn connect(dial: Dial, s: &Server, user: &str, password: &str) -> Result<Self> {
        let mut me = Self { lines: Lines::new(dial(s)?), count: 0, can: Vec::new(), folder: None };
        let hello = values(&me.answer(MOST)?)?;
        let word = |w: &str| hello.get(1).is_some_and(|v| v.is(w));
        // Who is let in without a name before the encryption talks to somebody else.
        if !word("OK") {
            return Err(Trouble::Refused(said(&hello.iter().skip(2).flat_map(|v| [v.text(), b" "].concat()).collect::<Vec<_>>())));
        }
        if s.safety == Safety::StartTls {
            me.ask_abilities()?;
            if !me.has("STARTTLS") {
                return Err(Trouble::Odd("no encryption"));
            }
            me.run(&[Say::Word("STARTTLS")], MOST, |_| {})?;
            me.lines = me.lines.secure(&s.host)?;
        }
        me.ask_abilities()?;
        if me.has("LOGINDISABLED") {
            return Err(Trouble::Odd("no login"));
        }
        me.run(&[Say::Word("LOGIN "), Say::Text(user.as_bytes()), Say::Word(" "), Say::Text(password.as_bytes())], MOST, |_| {}).map_err(|e| match e {
            Trouble::Refused(e) => Trouble::Password(e),
            e => e,
        })?;
        me.ask_abilities()?;
        Ok(me)
    }

    fn has(&self, what: &str) -> bool {
        self.can.iter().any(|c| c == what)
    }

    fn ask_abilities(&mut self) -> Result<()> {
        let mut can = Vec::new();
        self.run(&[Say::Word("CAPABILITY")], MOST, |v| {
            if v.get(1).is_some_and(|v| v.is("CAPABILITY")) {
                can.extend(v[2..].iter().map(|c| String::from_utf8_lossy(c.text()).to_ascii_uppercase()));
            }
        })?;
        self.can = can;
        Ok(())
    }

    /// One answer with the literals in it.
    fn answer(&mut self, most: usize) -> Result<Vec<u8>> {
        let mut raw = Vec::new();
        loop {
            let from = raw.len();
            self.lines.line(&mut raw, most)?;
            let Some(count) = literal(&raw[from..]) else { return Ok(raw) };
            self.lines.bytes(&mut raw, count, most)?;
        }
    }

    /// Sends a command, hands what the server tells to `each`, and waits for its end.
    fn run(&mut self, what: &[Say], most: usize, mut each: impl FnMut(&[Value])) -> Result<()> {
        self.count += 1;
        let tag = format!("a{}", self.count);
        let mut out = Zeroizing::new(format!("{tag} ").into_bytes());
        for w in what {
            match w {
                Say::Word(w) => out.extend(w.bytes()),
                Say::Text(t) if t.len() < 200 && t.iter().all(|b| (b' '..=b'~').contains(b)) => {
                    out.push(b'"');
                    for b in *t {
                        if matches!(b, b'"' | b'\\') {
                            out.push(b'\\');
                        }
                        out.push(*b);
                    }
                    out.push(b'"');
                }
                Say::Text(t) => {
                    out.extend(format!("{{{}}}\r\n", t.len()).bytes());
                    self.lines.send(&out)?;
                    out.clear();
                    // The server says when it is ready for them, or that it is not.
                    loop {
                        let raw = self.answer(most)?;
                        if raw.starts_with(b"+") {
                            break;
                        }
                        if raw.starts_with(format!("{tag} ").as_bytes()) {
                            return Err(Trouble::Refused(said(&raw[tag.len() + 1..])));
                        }
                        self.tell(&values(&raw)?, &mut each);
                    }
                    self.lines.send(t)?;
                }
            }
        }
        out.extend(b"\r\n");
        self.lines.send(&out)?;
        loop {
            let raw = self.answer(most)?;
            if let Some(rest) = raw.strip_prefix(tag.as_bytes()).and_then(|r| r.strip_prefix(b" ")) {
                let word = rest.split(|b| b.is_ascii_whitespace()).next().unwrap_or(b"");
                let why = said(rest.get(word.len()..).unwrap_or(b""));
                return if word.eq_ignore_ascii_case(b"OK") { Ok(()) } else { Err(Trouble::Refused(why)) };
            }
            if raw.starts_with(b"*") {
                // Only the words of an answer that says OK or BAD can be out of order.
                match values(&raw) {
                    Ok(v) => self.tell(&v, &mut each),
                    Err(_) if [&b"* OK"[..], b"* NO", b"* BAD", b"* BYE"].iter().any(|w| raw.to_ascii_uppercase().starts_with(w)) => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }

    fn tell(&mut self, v: &[Value], each: &mut impl FnMut(&[Value])) {
        if let ([_, n, what], Some(f)) = (v, &mut self.folder)
            && let Some(n) = n.number()
        {
            if what.is("EXISTS") {
                f.1 = n;
            } else if what.is("EXPUNGE") {
                f.1 = f.1.saturating_sub(1);
            }
        }
        each(v);
    }

    /// The folders with the number of messages in them that were not read, in a good order.
    pub fn folders(&mut self) -> Result<Vec<Folder>> {
        let mut all: Vec<Folder> = Vec::new();
        self.run(&[Say::Word("LIST \"\" \"*\"")], MOST, |v| {
            // `* LIST (\HasNoChildren) "/" "Work"`
            let [_, what, flags, _, name] = v else { return };
            let closed = flags.list().iter().any(|f| f.is("\\Noselect") || f.is("\\NonExistent"));
            let Ok(raw) = std::str::from_utf8(name.text()) else { return };
            if what.is("LIST") && !closed && !raw.is_empty() && all.len() < MOST_FOLDERS {
                let name = from_folder(raw);
                all.push(Folder { raw: raw.into(), used: used(flags.list(), &name), name, unread: 0 });
            }
        })?;
        // Only one of each kind.
        for i in 0..all.len() {
            if all[i].used != Use::Other && all[..i].iter().any(|f| f.used == all[i].used) {
                all[i].used = Use::Other;
            }
        }
        all.sort_by_key(|f| (f.used, f.name.to_lowercase()));
        for f in all.iter_mut().take(60) {
            f.unread = self.unread(&f.raw)?;
        }
        Ok(all)
    }

    fn unread(&mut self, folder: &str) -> Result<u32> {
        let mut unread = 0;
        let r = self.run(&[Say::Word("STATUS "), Say::Text(folder.as_bytes()), Say::Word(" (UNSEEN)")], MOST, |v| {
            if v.get(1).is_some_and(|w| w.is("STATUS")) {
                unread = v.last().and_then(|l| l.list().get(1)?.number()).unwrap_or(0);
            }
        });
        // Some folders have no such number.
        if let Err(e @ (Trouble::Offline(_) | Trouble::Odd(_))) = r { Err(e) } else { Ok(unread) }
    }

    /// Opens a folder. How many messages are in it.
    pub fn open(&mut self, folder: &str) -> Result<u32> {
        self.folder = Some((folder.into(), 0));
        let r = self.run(&[Say::Word("SELECT "), Say::Text(folder.as_bytes())], MOST, |_| {});
        if r.is_err() {
            self.folder = None;
        }
        r.map(|()| self.folder.as_ref().map_or(0, |f| f.1))
    }

    fn enter(&mut self, folder: &str) -> Result<()> {
        if self.folder.as_ref().is_some_and(|f| f.0 == folder) { Ok(()) } else { self.open(folder).map(|_| ()) }
    }

    /// The newest messages of a folder but for so many, the newest first, and how many there are.
    pub fn list(&mut self, folder: &str, but: usize) -> Result<(Vec<Row>, usize)> {
        let all = self.open(folder)? as usize;
        let last = all.saturating_sub(but);
        if last == 0 {
            return Ok((Vec::new(), all));
        }
        let first = last.saturating_sub(PAGE) + 1;
        Ok((self.rows(&format!("FETCH {first}:{last}"))?, all))
    }

    fn rows(&mut self, command: &str) -> Result<Vec<Row>> {
        let mut all: Vec<Row> = Vec::new();
        let ask = format!("{command} (UID FLAGS RFC822.SIZE INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM TO CC REPLY-TO SUBJECT DATE MESSAGE-ID CONTENT-TYPE)])");
        self.run(&[Say::Word(&ask)], MOST, |v| {
            let [_, _, what, about] = v else { return };
            if !what.is("FETCH") || all.len() >= 4 * PAGE {
                return;
            }
            let mut row = Row::default();
            let mut came = None;
            for pair in about.list().as_chunks::<2>().0 {
                let (key, value) = (&pair[0], &pair[1]);
                if key.is("UID") {
                    row.uid = value.number().unwrap_or(0);
                } else if key.is("RFC822.SIZE") {
                    row.size = value.number().unwrap_or(0);
                } else if key.is("INTERNALDATE") {
                    came = date(&String::from_utf8_lossy(value.text()).replacen('-', " ", 2));
                } else if key.is("FLAGS") {
                    let has = |f: &str| value.list().iter().any(|v| v.is(f));
                    (row.seen, row.flagged, row.answered) = (has("\\Seen"), has("\\Flagged"), has("\\Answered"));
                } else if key.text().to_ascii_uppercase().starts_with(b"BODY[") {
                    row.head = head(value.text());
                }
            }
            row.head.date = row.head.date.or(came);
            if row.uid > 0 && !all.iter().any(|r| r.uid == row.uid) {
                all.push(row);
            }
        })?;
        all.sort_by_key(|r| std::cmp::Reverse(r.uid));
        Ok(all)
    }

    /// The newest messages in which the words are, and how many there are.
    pub fn search(&mut self, folder: &str, words: &str) -> Result<(Vec<Row>, usize)> {
        self.open(folder)?;
        let mut found: Vec<u32> = Vec::new();
        let start = if words.is_ascii() { "UID SEARCH TEXT " } else { "UID SEARCH CHARSET UTF-8 TEXT " };
        self.run(&[Say::Word(start), Say::Text(words.as_bytes())], 8 * MOST, |v| {
            if v.get(1).is_some_and(|w| w.is("SEARCH")) {
                found.extend(v[2..].iter().filter_map(Value::number));
            }
        })?;
        found.sort_unstable();
        found.dedup();
        let newest: Vec<String> = found.iter().rev().take(PAGE).map(u32::to_string).collect();
        if newest.is_empty() {
            return Ok((Vec::new(), 0));
        }
        Ok((self.rows(&format!("UID FETCH {}", newest.join(",")))?, found.len()))
    }

    /// A whole message as it was sent.
    pub fn read(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>> {
        self.enter(folder)?;
        let mut raw = None;
        self.run(&[Say::Word(&format!("UID FETCH {uid} (UID BODY.PEEK[])"))], MOST_MESSAGE, |v| {
            if let [_, _, what, about] = v
                && what.is("FETCH")
            {
                raw = about.list().as_chunks::<2>().0.iter().find(|p| p[0].is("BODY[]")).map(|p| p[1].text().to_vec()).or(raw.take());
            }
        })?;
        raw.ok_or_else(|| Trouble::Refused(alovira::tr("the message is not there any more").into()))
    }

    /// Sets a flag such as `\Seen`, or takes it away.
    pub fn flag(&mut self, folder: &str, uid: u32, flag: &str, on: bool) -> Result<()> {
        self.enter(folder)?;
        self.run(&[Say::Word(&format!("UID STORE {uid} {}FLAGS.SILENT ({flag})", if on { '+' } else { '-' }))], MOST, |_| {})
    }

    /// Moves a message to another folder, or removes it for good without one.
    pub fn put(&mut self, folder: &str, uid: u32, to: Option<&str>) -> Result<()> {
        self.enter(folder)?;
        if let Some(to) = to {
            if self.has("MOVE") {
                return self.run(&[Say::Word(&format!("UID MOVE {uid} ")), Say::Text(to.as_bytes())], MOST, |_| {});
            }
            self.run(&[Say::Word(&format!("UID COPY {uid} ")), Say::Text(to.as_bytes())], MOST, |_| {})?;
        }
        self.flag(folder, uid, "\\Deleted", true)?;
        if self.has("UIDPLUS") {
            return self.run(&[Say::Word(&format!("UID EXPUNGE {uid}"))], MOST, |_| {});
        }
        // Without this, messages would go that another program has only marked. So look first.
        let mut marked = 0;
        self.run(&[Say::Word("UID SEARCH DELETED")], MOST, |v| {
            if v.get(1).is_some_and(|w| w.is("SEARCH")) {
                marked += v.len() - 2;
            }
        })?;
        if marked == 1 { self.run(&[Say::Word("EXPUNGE")], MOST, |_| {}) } else { Ok(()) }
    }

    /// Lays a message into a folder.
    pub fn add(&mut self, folder: &str, raw: &[u8]) -> Result<()> {
        self.run(&[Say::Word("APPEND "), Say::Text(folder.as_bytes()), Say::Word(" (\\Seen) "), Say::Text(raw)], MOST, |_| {})
    }

    /// Says goodbye. Whether the server hears it does not matter.
    pub fn leave(mut self) {
        _ = self.lines.send(b"z LOGOUT\r\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Value {
        Value::Text(s.into())
    }

    #[test]
    fn answers() {
        let v = values(b"* 12 FETCH (UID 5 FLAGS (\\Seen) BODY[HEADER.FIELDS (FROM TO)] {4}\r\na)\r\n X \"q \\\" \" Y NIL)\r\n").unwrap();
        let about = [
            text("UID"),
            text("5"),
            text("FLAGS"),
            Value::List(vec![text("\\Seen")]),
            text("BODY[HEADER.FIELDS (FROM TO)]"),
            text("a)\r\n"),
            text("X"),
            text("q \" "),
            text("Y"),
            Value::Nil,
        ];
        assert_eq!(v, [text("*"), text("12"), text("FETCH"), Value::List(about.into())]);
        assert!(values(b"* )").is_err() && values(b"* (").is_err() && values(b"{x}\r\n").is_err());
        assert!(values(&b"(".repeat(100_000)).is_err());
        assert_eq!(values(b"\"open").unwrap(), [text("open")]);
        assert_eq!(values(b"{99999999999}\r\nab").unwrap(), [text("ab")]);
        assert_eq!(
            (literal(b"x {12}\r\n"), literal(b"x {12+}\r\n"), literal(b"x {}\r\n"), literal(b"{-1}\r\n"), literal(b"12}\r\n")),
            (Some(12), Some(12), None, None, None)
        );
    }

    #[test]
    fn uses_of_folders() {
        assert_eq!(used(&[text("\\sent")], "Whatever"), Use::Sent);
        assert_eq!(used(&[], "inbox"), Use::Inbox);
        assert_eq!(used(&[], "INBOX.Trash"), Use::Trash);
        assert_eq!(used(&[], "[Gmail]/Spam"), Use::Junk);
        assert_eq!(used(&[], "Work/Inbox"), Use::Other);
    }
}
