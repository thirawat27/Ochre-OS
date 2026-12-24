//! Talking to the service on this machine: what the commands, the windows and Settings use. One line
//! goes there, the answer is a line `ok` or `error` and then text.

use abi::err;
use peers::book::Paired;
use peers::{Key, hex, names, unhex};
use rt::fs::File;
use rt::local;

/// Where the monitor listens: names, trust, questions.
pub const CONTROL: &str = "ochre.peer";
/// Where the process at the network listens: who is around, and connections to them.
pub const NET: &str = "ochre.peer.net";
/// No request is longer.
pub const MOST_LINE: usize = 1500;
/// Files from others come here.
pub const RECEIVED: &str = "/home/Received";
/// So long a question waits for its answer.
pub const ANSWER_SECS: u64 = 120;

fn connect(name: &str, line: &str) -> Result<File, String> {
    let fd = local::connect(name, 0).map_err(|e| match -e {
        err::ECONNREFUSED => "the service is off; 'peer on' starts it".to_owned(),
        _ => crate::why(e),
    })?;
    let f = File::from_fd(fd);
    f.write_all(format!("{line}\n").as_bytes()).map_err(crate::why)?;
    Ok(f)
}

/// The text of the answer.
pub fn ask(name: &str, line: &str) -> Result<String, String> {
    let all = connect(name, line)?.read_to_end().map_err(crate::why)?;
    let all = String::from_utf8_lossy(&all);
    match all.split_once('\n') {
        Some(("ok", text)) => Ok(text.to_owned()),
        Some((_, text)) => Err(text.trim_end().to_owned()),
        None => Err("the service gave no answer".into()),
    }
}

/// Asks for a connection to another machine. The first line of the answer, and then the connection.
pub fn open(line: &str) -> Result<(String, File), String> {
    let f = connect(NET, line)?;
    let mut first = Vec::new();
    let mut one = [0];
    // Byte by byte: what follows belongs to the connection.
    while first.len() < MOST_LINE && f.read(&mut one).map_err(crate::why)? == 1 && one[0] != b'\n' {
        first.push(one[0]);
    }
    let first = String::from_utf8_lossy(&first).into_owned();
    match first.split_once(' ') {
        Some(("ok", rest)) => Ok((rest.into(), f)),
        Some((_, why)) => Err(why.into()),
        None => Err("the service gave no answer".into()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// Another machine wants to be trusted; both show this code.
    Pair { key: Key, code: String, name: String },
    /// A paired machine wants to send something.
    File { from: Key, files: u32, bytes: u64, folder: bool, name: String },
}

/// Something the user has to decide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: u32,
    pub what: What,
}

impl Question {
    pub fn line(&self) -> String {
        match &self.what {
            What::Pair { key, code, name } => format!("{} pair {} {} {name}", self.id, hex(key), code.replace(' ', "")),
            What::File { from, files, bytes, folder, name } => {
                format!("{} file {} {files} {bytes} {} {name}", self.id, hex(from), if *folder { "folder" } else { "file" })
            }
        }
    }

    pub fn parse(s: &str) -> Option<Question> {
        let mut parts = s.splitn(3, ' ');
        let id = parts.next()?.parse().ok()?;
        let what = match (parts.next()?, parts.next()?) {
            ("pair", rest) => {
                let mut p = rest.splitn(3, ' ');
                let (key, code, name) = (unhex(p.next()?)?, p.next()?, p.next()?.to_owned());
                if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) || !names::is_machine(&name) {
                    return None;
                }
                What::Pair { key, code: format!("{} {}", &code[..3], &code[3..]), name }
            }
            ("file", rest) => {
                let mut p = rest.splitn(5, ' ');
                let (from, files, bytes) = (unhex(p.next()?)?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
                let folder = match p.next()? {
                    "folder" => true,
                    "file" => false,
                    _ => return None,
                };
                let name = p.next().filter(|n| names::is_file(n))?.to_owned();
                What::File { from, files, bytes, folder, name }
            }
            _ => return None,
        };
        Some(Question { id, what })
    }
}

/// Everything the monitor knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub name: String,
    pub key: Key,
    pub share: Option<String>,
    pub paired: Vec<Paired>,
    pub questions: Vec<Question>,
}

impl State {
    pub fn get() -> Result<State, String> {
        ask(CONTROL, "state").map(|t| State::parse(&t))
    }

    pub fn text(&self) -> String {
        let mut s = format!("name {}\nkey {}\n", self.name, hex(&self.key));
        if let Some(f) = &self.share {
            s += &format!("share {f}\n");
        }
        for l in peers::book::write(&self.paired).lines() {
            s += &format!("paired {l}\n");
        }
        for q in &self.questions {
            s += &format!("question {}\n", q.line());
        }
        s
    }

    fn parse(text: &str) -> State {
        let mut s = State::default();
        for (word, rest) in text.lines().filter_map(|l| l.split_once(' ')) {
            match word {
                "name" => s.name = rest.into(),
                "key" => s.key = unhex(rest).unwrap_or_default(),
                "share" => s.share = Some(rest.into()),
                "paired" => s.paired.extend(peers::book::read(rest)),
                "question" => s.questions.extend(Question::parse(rest)),
                _ => {}
            }
        }
        s
    }

    /// The name of a paired machine.
    pub fn name_of(&self, key: &Key) -> Option<&str> {
        self.paired.iter().find(|p| p.key == *key).map(|p| p.name.as_str())
    }

    /// The paired machine that is meant by a name or by the first digits of a key.
    pub fn find(&self, name: &str) -> Result<&Paired, String> {
        one(name, self.paired.iter().map(|p| (p, p.name.as_str(), p.key))).map_err(|n| match n {
            0 => format!("there is no paired machine '{name}'; 'peer list' shows them, 'peer pair' adds one"),
            _ => format!("{n} paired machines are called '{name}'; use the first digits of the key"),
        })
    }
}

/// A machine that is on the network now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Near {
    pub key: Key,
    pub address: String,
    pub name: String,
}

/// The machines that were heard lately. It also asks the network for more: they are in the next answer.
pub fn around() -> Result<Vec<Near>, String> {
    let line = |l: &str| {
        let mut p = l.splitn(3, ' ');
        Some(Near { key: unhex(p.next()?)?, address: p.next()?.into(), name: p.next()?.into() })
    };
    Ok(ask(NET, "around")?.lines().filter_map(line).collect())
}

/// Finds exactly one by its name or the first digits (eight or more) of its key; otherwise how many.
pub fn one<T>(wanted: &str, all: impl Iterator<Item = (T, impl AsRef<str>, Key)>) -> Result<T, usize> {
    let digits = wanted.len() >= 8 && wanted.bytes().all(|b| b.is_ascii_hexdigit());
    let fits = |name: &str, key: &Key| name.to_lowercase() == wanted.to_lowercase() || digits && hex(key).starts_with(&wanted.to_ascii_lowercase());
    let mut found: Vec<T> = all.filter(|(_, n, k)| fits(n.as_ref(), k)).map(|f| f.0).collect();
    match found.len() {
        1 => Ok(found.remove(0)),
        n => Err(n),
    }
}

/// Splits `HOST:PORT`, `HOST`, `[ADDRESS]:PORT` or an address of IPv6.
pub fn host_port(s: &str) -> Option<(&str, u16)> {
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        let (host, rest) = rest.split_once(']')?;
        (host, rest.strip_prefix(':').or(rest.is_empty().then_some("")))
    } else {
        match s.split_once(':') {
            Some((h, p)) if !p.contains(':') => (h, Some(p)),
            _ => (s, Some("")),
        }
    };
    let port = match port? {
        "" => peers::PORT,
        p => p.parse().ok().filter(|p| *p != 0)?,
    };
    (!host.is_empty() && host.len() <= 253 && !host.contains(|c: char| c.is_whitespace() || c.is_control())).then_some((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_as_text() {
        let s = State {
            name: "ห้อง นอน".into(),
            key: [1; 32],
            share: Some("/home/For all".into()),
            paired: vec![Paired { key: [2; 32], name: "a b".into(), address: Some("h:1".into()) }, Paired { key: [3; 32], name: "c".into(), address: None }],
            questions: vec![
                Question { id: 4, what: What::Pair { key: [5; 32], code: "012 345".into(), name: "x y".into() } },
                Question { id: 5, what: What::File { from: [2; 32], files: 3, bytes: 99, folder: true, name: "my  files".into() } },
            ],
        };
        assert_eq!(State::parse(&s.text()), s);
        assert_eq!(s.find("A B").unwrap().key, [2; 32]);
        assert_eq!(s.find("03030303").unwrap().name, "c");
        assert!(s.find("0303").is_err() && s.find("").is_err());
    }

    #[test]
    fn wrong_questions_are_dropped() {
        let key = hex(&[1; 32]);
        for bad in [
            "",
            "1",
            "1 pair",
            &format!("1 pair {key} 12345 a"),
            &format!("1 pair {key} 12345x a"),
            &format!("1 pair {key} 123456 a\u{1b}[2J"),
            &format!("x pair {key} 123456 a"),
            &format!("1 file {key} 1 1 file ../x"),
            &format!("1 file {key} 1 1 link x"),
            &format!("1 file {key} -1 1 file x"),
        ] {
            assert_eq!(Question::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn two_with_one_name() {
        let all = [("a", [1; 32]), ("A", [2; 32]), ("b", [3; 32])];
        let find = |w: &str| one(w, all.iter().map(|a| (a.1[0], a.0, a.1)));
        assert_eq!((find("a"), find("b"), find("c"), find("0202020202")), (Err(2), Ok(3), Err(0), Ok(2)));
    }

    #[test]
    fn addresses() {
        let port = peers::PORT;
        assert_eq!(host_port("example.org"), Some(("example.org", port)));
        assert_eq!(host_port("10.0.0.1:99"), Some(("10.0.0.1", 99)));
        assert_eq!(host_port("fe80::1"), Some(("fe80::1", port)));
        assert_eq!(host_port("[fe80::1]:99"), Some(("fe80::1", 99)));
        assert_eq!(host_port("[fe80::1]"), Some(("fe80::1", port)));
        for bad in ["", ":5", "a:0", "a:x", "a:70000", "[a", "[a]x", "a b", "a\nb"] {
            assert_eq!(host_port(bad), None, "{bad:?}");
        }
    }
}
