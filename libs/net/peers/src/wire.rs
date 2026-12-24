//! Messages inside the encrypted connection. Each has one byte that says which one it is, the length
//! of the rest (4 bytes, the low one first), and the rest: numbers with the low byte first, texts as
//! UTF-8 after their length (2 bytes). Nothing may be left over.

use alloc::string::String;
use alloc::vec::Vec;

use crate::names;

/// The longest rest. Whoever announces more is not listened to any longer.
pub const MOST: usize = 32 * 1024;
const HEAD: usize = 5;
/// Of a command, and of a name and a password together.
pub const MOST_COMMAND: usize = 8 * 1024;
const MOST_LOGIN: usize = 512;

/// Why something is not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The machines are not paired.
    Stranger = 1,
    /// The user said no.
    No,
    /// Nobody answered.
    Silence,
    /// Too often, or too much at once.
    Busy,
    /// The name or the password is wrong, or the account has none.
    Login,
    NotThere,
    NoSpace,
    /// The request is not understood or not allowed.
    Odd,
    Failed,
}

impl Why {
    const ALL: [Why; 9] = [Why::Stranger, Why::No, Why::Silence, Why::Busy, Why::Login, Why::NotThere, Why::NoSpace, Why::Odd, Why::Failed];

    /// For people, in English; the translations have it as a key.
    pub fn text(self) -> &'static str {
        match self {
            Why::Stranger => "the machines are not paired",
            Why::No => "the user there said no",
            Why::Silence => "nobody answered there",
            Why::Busy => "too much at once or too often; try again later",
            Why::Login => "the name or the password is wrong, or the account has no password",
            Why::NotThere => "there is nothing with this name",
            Why::NoSpace => "there is not enough room on the disk",
            Why::Odd => "the other machine does not take this",
            Why::Failed => "it did not work there",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    // Pairing.
    Pair {
        name: String,
    },
    Commit {
        name: String,
        commitment: [u8; 32],
    },
    Nonce([u8; 32]),
    /// The user has seen the same code.
    Same,
    // Files.
    Send {
        name: String,
        folder: bool,
        files: u32,
        bytes: u64,
    },
    Entry {
        path: String,
        folder: bool,
        size: u64,
    },
    /// So much of it is there already, with this SHA-256.
    Have {
        offset: u64,
        hash: [u8; 32],
    },
    Start {
        offset: u64,
        size: u64,
    },
    Data(Vec<u8>),
    /// The folder that is shared, or one in it (empty: the shared one itself).
    List {
        path: String,
    },
    Item {
        name: String,
        folder: bool,
        size: u64,
    },
    /// Something in the shared folder. The answer is `Send`, as if it were offered.
    Get {
        path: String,
    },
    // Commands.
    Run {
        user: String,
        password: String,
        command: String,
        terminal: bool,
        rows: u16,
        columns: u16,
    },
    Size {
        rows: u16,
        columns: u16,
    },
    /// What a command writes about errors.
    Errors(Vec<u8>),
    /// Nothing more to read for the command.
    End,
    Exit(i32),
    // Answers.
    Go,
    Done {
        name: String,
    },
    Refuse(Why),
    /// Only says that this side is still there.
    Alive,
}

impl core::fmt::Debug for Message {
    /// Without what is inside: a password must not get into a log by accident.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "message {}", self.kind())
    }
}

/// What came is no message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bad;

/// Writes the parts of a message.
struct Pen(Vec<u8>);

impl Pen {
    fn text(&mut self, s: &str) -> &mut Pen {
        // Longer ones do not get here: `MOST` is less than 65536, and `encode` checks it.
        self.0.extend((s.len() as u16).to_le_bytes());
        self.0.extend(s.as_bytes());
        self
    }
    fn put(&mut self, b: &[u8]) -> &mut Pen {
        self.0.extend(b);
        self
    }
}

/// Reads them.
struct Eye<'a>(&'a [u8]);

impl Eye<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], Bad> {
        let (a, rest) = self.0.split_first_chunk::<N>().ok_or(Bad)?;
        self.0 = rest;
        Ok(*a)
    }
    fn text(&mut self) -> Result<String, Bad> {
        let n = self.short()? as usize;
        let (a, rest) = self.0.split_at_checked(n).ok_or(Bad)?;
        self.0 = rest;
        core::str::from_utf8(a).map(Into::into).map_err(|_| Bad)
    }
    fn short(&mut self) -> Result<u16, Bad> {
        Ok(u16::from_le_bytes(self.take()?))
    }
    fn long(&mut self) -> Result<u64, Bad> {
        Ok(u64::from_le_bytes(self.take()?))
    }
    fn yes(&mut self) -> Result<bool, Bad> {
        match self.take::<1>()? {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err(Bad),
        }
    }
    fn bytes(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.0).to_vec()
    }
}

fn must(ok: bool) -> Result<(), Bad> {
    if ok { Ok(()) } else { Err(Bad) }
}

impl Message {
    fn kind(&self) -> u8 {
        match self {
            Message::Pair { .. } => 1,
            Message::Commit { .. } => 2,
            Message::Nonce(_) => 3,
            Message::Same => 4,
            Message::Send { .. } => 5,
            Message::Entry { .. } => 6,
            Message::Have { .. } => 7,
            Message::Start { .. } => 8,
            Message::Data(_) => 9,
            Message::List { .. } => 10,
            Message::Item { .. } => 11,
            Message::Get { .. } => 12,
            Message::Run { .. } => 13,
            Message::Size { .. } => 14,
            Message::Errors(_) => 15,
            Message::End => 16,
            Message::Exit(_) => 17,
            Message::Go => 18,
            Message::Done { .. } => 19,
            Message::Refuse(_) => 20,
            Message::Alive => 21,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut p = Pen(alloc::vec![self.kind(), 0, 0, 0, 0]);
        match self {
            Message::Pair { name } | Message::Done { name } => p.text(name),
            Message::Commit { name, commitment } => p.text(name).put(commitment),
            Message::Nonce(n) => p.put(n),
            Message::Send { name, folder, files, bytes } => p.text(name).put(&[*folder as u8]).put(&files.to_le_bytes()).put(&bytes.to_le_bytes()),
            Message::Entry { path, folder, size } | Message::Item { name: path, folder, size } => p.text(path).put(&[*folder as u8]).put(&size.to_le_bytes()),
            Message::Have { offset, hash } => p.put(&offset.to_le_bytes()).put(hash),
            Message::Start { offset, size } => p.put(&offset.to_le_bytes()).put(&size.to_le_bytes()),
            Message::Data(d) | Message::Errors(d) => p.put(d),
            Message::List { path } | Message::Get { path } => p.text(path),
            Message::Run { user, password, command, terminal, rows, columns } => {
                p.text(user).text(password).text(command).put(&[*terminal as u8]).put(&rows.to_le_bytes()).put(&columns.to_le_bytes())
            }
            Message::Size { rows, columns } => p.put(&rows.to_le_bytes()).put(&columns.to_le_bytes()),
            Message::Exit(code) => p.put(&code.to_le_bytes()),
            Message::Refuse(why) => p.put(&[*why as u8]),
            Message::Same | Message::End | Message::Go | Message::Alive => &mut p,
        };
        let n = p.0.len() - HEAD;
        debug_assert!(n <= MOST);
        p.0[1..HEAD].copy_from_slice(&(n as u32).to_le_bytes());
        p.0
    }

    /// The first message in `b` and how long it is; `None` if not all of it is there. Names and
    /// paths that come out of here are checked.
    pub fn decode(b: &[u8]) -> Result<Option<(Message, usize)>, Bad> {
        let Some((head, rest)) = b.split_first_chunk::<HEAD>() else { return Ok(None) };
        let n = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
        // Before anybody waits for so much or keeps it.
        must(n <= MOST && (1..=21).contains(&head[0]))?;
        let Some(rest) = rest.get(..n) else { return Ok(None) };
        let mut e = Eye(rest);
        let m = match head[0] {
            1 => Message::Pair { name: e.text()? },
            2 => Message::Commit { name: e.text()?, commitment: e.take()? },
            3 => Message::Nonce(e.take()?),
            4 => Message::Same,
            5 => Message::Send { name: e.text()?, folder: e.yes()?, files: u32::from_le_bytes(e.take()?), bytes: e.long()? },
            6 => Message::Entry { path: e.text()?, folder: e.yes()?, size: e.long()? },
            7 => Message::Have { offset: e.long()?, hash: e.take()? },
            8 => Message::Start { offset: e.long()?, size: e.long()? },
            9 => Message::Data(e.bytes()),
            10 => Message::List { path: e.text()? },
            11 => Message::Item { name: e.text()?, folder: e.yes()?, size: e.long()? },
            12 => Message::Get { path: e.text()? },
            13 => Message::Run { user: e.text()?, password: e.text()?, command: e.text()?, terminal: e.yes()?, rows: e.short()?, columns: e.short()? },
            14 => Message::Size { rows: e.short()?, columns: e.short()? },
            15 => Message::Errors(e.bytes()),
            16 => Message::End,
            17 => Message::Exit(i32::from_le_bytes(e.take()?)),
            18 => Message::Go,
            19 => Message::Done { name: e.text()? },
            21 => Message::Alive,
            _ => {
                let [n] = e.take()?;
                Message::Refuse(Why::ALL.into_iter().find(|w| *w as u8 == n).ok_or(Bad)?)
            }
        };
        must(e.0.is_empty())?;
        must(match &m {
            Message::Pair { name } | Message::Commit { name, .. } => names::is_machine(name),
            // The first part stands next to other files, and what is hidden there is not for others.
            Message::Send { name, .. } => names::is_file(name) && !name.starts_with('.'),
            Message::Item { name, .. } => names::is_file(name),
            Message::Entry { path, .. } => names::is_path(path),
            Message::List { path } => path.is_empty() || names::is_open_path(path),
            Message::Get { path } => names::is_open_path(path),
            Message::Done { name } => name.is_empty() || names::is_file(name),
            Message::Run { user, password, command, .. } => {
                user.len() + password.len() <= MOST_LOGIN && command.len() <= MOST_COMMAND && ![user, password, command].iter().any(|t| t.contains('\0'))
            }
            _ => true,
        })?;
        Ok(Some((m, HEAD + n)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn all() -> Vec<Message> {
        let hash = [9; 32];
        vec![
            Message::Pair { name: "ก ข".into() },
            Message::Commit { name: "b".into(), commitment: hash },
            Message::Nonce(hash),
            Message::Same,
            Message::Send { name: "a.txt".into(), folder: true, files: 7, bytes: u64::MAX },
            Message::Entry { path: "a/.b".into(), folder: false, size: 5 },
            Message::Have { offset: 1, hash },
            Message::Start { offset: 2, size: 3 },
            Message::Data(vec![0; MOST]),
            Message::List { path: String::new() },
            Message::Item { name: "x".into(), folder: true, size: 0 },
            Message::Get { path: "a/b".into() },
            Message::Run { user: "user".into(), password: "ลับ".into(), command: "ls".into(), terminal: true, rows: 24, columns: 80 },
            Message::Size { rows: 1, columns: 2 },
            Message::Errors(vec![1]),
            Message::End,
            Message::Exit(-9),
            Message::Go,
            Message::Done { name: "a (2).txt".into() },
            Message::Refuse(Why::Login),
            Message::Alive,
        ]
    }

    #[test]
    fn there_and_back() {
        for m in all() {
            let mut b = m.encode();
            let n = b.len();
            // One that is not whole yet, however little is missing, is waited for.
            for cut in (0..n.min(200)).chain([n - 1]) {
                assert!(matches!(Message::decode(&b[..cut]), Ok(None)), "{m:?} {cut}");
            }
            b.extend(b"next");
            assert!(Message::decode(&b) == Ok(Some((m, n))));
        }
        for w in Why::ALL {
            assert!(Message::decode(&Message::Refuse(w).encode()).unwrap().unwrap().0 == Message::Refuse(w) && !w.text().is_empty());
        }
    }

    #[test]
    fn lengths_are_checked_first() {
        // Told before a single byte of the rest is there.
        assert_eq!(Message::decode(&[9, 1, 0x80, 0, 0]), Err(Bad));
        assert_eq!(Message::decode(&[9, 0xff, 0xff, 0xff, 0xff]), Err(Bad));
        assert_eq!(Message::decode(&[0, 0, 0, 0, 0]), Err(Bad));
        assert_eq!(Message::decode(&[22, 0, 0, 0, 0]), Err(Bad));
        // A text that is longer than its message, and something left over.
        assert_eq!(Message::decode(&[1, 3, 0, 0, 0, 9, 0, b'a']), Err(Bad));
        assert_eq!(Message::decode(&[18, 1, 0, 0, 0, 0]), Err(Bad));
        assert_eq!(Message::decode(&[1, 3, 0, 0, 0, 1, 0, 0xff]), Err(Bad));
    }

    #[test]
    fn hostile_names_do_not_come_through() {
        let refused = |m: Message| assert_eq!(Message::decode(&m.encode()), Err(Bad));
        for name in ["", "..", "/etc", "a/b", "a\nb", ".ssh", "\u{202e}x"] {
            refused(Message::Send { name: name.into(), folder: false, files: 1, bytes: 1 });
        }
        for path in ["", "..", "../x", "/x", "a/../../x", "a//b", "a\0"] {
            refused(Message::Entry { path: path.into(), folder: false, size: 0 });
            refused(Message::Get { path: path.into() });
        }
        refused(Message::Get { path: "a/.hidden".into() });
        refused(Message::List { path: ".".into() });
        refused(Message::Item { name: "../x".into(), folder: false, size: 0 });
        refused(Message::Pair { name: "a\u{1b}[2J".into() });
        refused(Message::Done { name: "../x".into() });
        let run = |user: &str, command: &str| Message::Run {
            user: user.into(),
            password: String::new(),
            command: command.into(),
            terminal: false,
            rows: 0,
            columns: 0,
        };
        refused(run(&"u".repeat(513), ""));
        refused(run("u", &"c".repeat(MOST_COMMAND + 1)));
        refused(run("u", "a\0b"));
    }

    #[test]
    fn noise_does_no_harm() {
        // Every byte of every message changed to some others, and bytes without any sense.
        let mut x = 1u32;
        let mut noise = || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        };
        for m in all() {
            let whole = m.encode();
            for i in 0..whole.len().min(300) {
                let mut b = whole.clone();
                b[i] = noise();
                let _ = Message::decode(&b);
            }
        }
        for _ in 0..20_000 {
            let mut b: Vec<u8> = (0..60).map(|_| noise()).collect();
            (b[0], b[1], b[2], b[3], b[4]) = (b[0] % 22, b[1] % 56, 0, 0, 0);
            if let Ok(Some((_, n))) = Message::decode(&b) {
                assert!(n <= b.len());
            }
        }
    }

    #[test]
    fn a_password_is_not_printed() {
        let m = Message::Run { user: "u".into(), password: "geheim".into(), command: String::new(), terminal: true, rows: 0, columns: 0 };
        assert!(!alloc::format!("{m:?}").contains("geheim"));
    }
}
