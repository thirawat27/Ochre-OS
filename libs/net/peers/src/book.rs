//! What is kept on the disk: the machines that are paired, and what the user chose.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{Key, hex, names, unhex};

pub const MOST_PAIRED: usize = 64;

/// A machine that this one trusts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    pub key: Key,
    pub name: String,
    /// Where the user said it is, if it was paired by its address: `HOST:PORT`.
    pub address: Option<String>,
}

/// Lines of `KEY ADDRESS NAME`; `-` stands for no address. Wrong lines are left out.
pub fn read(text: &str) -> Vec<Paired> {
    let line = |l: &str| {
        let mut parts = l.splitn(3, ' ');
        let (key, address, name) = (unhex(parts.next()?)?, parts.next()?, parts.next()?);
        names::is_machine(name).then(|| Paired { key, name: name.into(), address: (address != "-").then(|| address.into()) })
    };
    let mut all: Vec<Paired> = Vec::new();
    for p in text.lines().filter_map(line) {
        if all.len() < MOST_PAIRED && all.iter().all(|a| a.key != p.key) {
            all.push(p);
        }
    }
    all
}

pub fn write(all: &[Paired]) -> String {
    all.iter().map(|p| format!("{} {} {}\n", hex(&p.key), p.address.as_deref().unwrap_or("-"), p.name)).collect()
}

/// What the user chose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// The name of this machine, if it has one.
    pub name: Option<String>,
    /// The folder that paired machines may read.
    pub share: Option<String>,
}

impl Choice {
    /// Lines of `name = …` and `share = …`. What does not fit counts as not chosen.
    pub fn read(text: &str) -> Choice {
        let value = |key: &str| text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim());
        Choice {
            name: value("name").filter(|n| names::is_machine(n)).map(Into::into),
            share: value("share").filter(|s| is_folder(s)).map(Into::into),
        }
    }

    pub fn write(&self) -> String {
        let line = |key: &str, v: &Option<String>| v.as_ref().map(|v| format!("{key} = {v}\n")).unwrap_or_default();
        line("name", &self.name) + &line("share", &self.share)
    }
}

/// A whole path of a folder that may be shared: below `/home` or `/usb`, and not hidden, so that
/// nobody gives away settings and passwords by one wrong word.
pub fn is_folder(s: &str) -> bool {
    s.strip_prefix('/').is_some_and(|rest| names::is_open_path(rest) && (rest.starts_with("home/") || rest == "usb" || rest.starts_with("usb/")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn paired_machines_are_kept() {
        let all = vec![
            Paired { key: [1; 32], name: "ห้อง นอน".into(), address: None },
            Paired { key: [2; 32], name: "b".into(), address: Some("example.org:4150".into()) },
        ];
        assert_eq!(read(&write(&all)), all);
        // Twice the same key, and lines that are nothing.
        assert_eq!(read(&(write(&all) + &write(&all) + "x - y\n\n" + &hex(&[3; 32]) + " -\n")), all);
        let many: String = (0..200u8).map(|i| format!("{} - n\n", hex(&[i; 32]))).collect();
        assert_eq!(read(&many).len(), MOST_PAIRED);
    }

    #[test]
    fn choices() {
        let c = Choice { name: Some("My machine".into()), share: Some("/home/For all".into()) };
        assert_eq!(Choice::read(&c.write()), c);
        assert_eq!(Choice::read("name = \nshare=/\n"), Choice::default());
        assert_eq!(Choice::read(""), Choice::default());
    }

    #[test]
    fn folders_that_may_be_shared() {
        assert!(is_folder("/home/Music") && is_folder("/usb/a") && is_folder("/usb"));
        for bad in ["/", "/home", "/home/", "/home/.ochre", "/home/a/.b", "/home/../sys", "/sys", "/tmp/x", "home/a", "/proc/1", "/homes/a", "/home/a\nr /"] {
            assert!(!is_folder(bad), "{bad}");
        }
    }
}
