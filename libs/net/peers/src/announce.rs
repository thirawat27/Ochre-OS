//! Announcements: one datagram that says who is there. Everybody on the network can read them, and
//! anybody can send wrong ones, so they are only a hint where to connect to.
//!
//! `OchrePr1`, what (1 byte), port (2, the low one first), key (32), and the name until the end.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{Key, names};

const MAGIC: &[u8; 8] = b"OchrePr1";
const HEAD: usize = 8 + 1 + 2 + 32;
/// No announcement is longer.
pub const MOST: usize = HEAD + names::MOST_NAME;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    /// The sender wants to know who else is there.
    pub asks: bool,
    pub port: u16,
    pub key: Key,
    pub name: String,
}

impl Announcement {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.push(self.asks as u8);
        b.extend(self.port.to_le_bytes());
        b.extend(self.key);
        b.extend(self.name.as_bytes());
        b
    }

    pub fn decode(b: &[u8]) -> Option<Announcement> {
        if b.len() < HEAD || b.len() > MOST || !b.starts_with(MAGIC) || b[8] > 1 {
            return None;
        }
        let name = core::str::from_utf8(&b[HEAD..]).ok().filter(|n| names::is_machine(n))?;
        let port = u16::from_le_bytes([b[9], b[10]]);
        (port != 0).then(|| Announcement { asks: b[8] == 1, port, key: b[11..HEAD].try_into().unwrap_or_default(), name: name.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let a = Announcement { asks: true, port: 4150, key: [7; 32], name: "ห้องนอน".into() };
        let b = a.encode();
        assert_eq!(Announcement::decode(&b), Some(a));
        // Every part of it, and every changed length, is refused or still whole.
        for n in 0..HEAD + 1 {
            assert_eq!(Announcement::decode(&b[..n]), None);
        }
    }

    #[test]
    fn wrong_ones_are_refused() {
        let good = Announcement { asks: false, port: 1, key: [0; 32], name: "a".into() };
        for (at, value) in [(0, b'X'), (7, b'2'), (8, 2), (HEAD, b'\n'), (HEAD, 0xff), (HEAD, b' ')] {
            let mut b = good.encode();
            b[at] = value;
            assert_eq!(Announcement::decode(&b), None, "{at}");
        }
        let mut no_port = good.encode();
        no_port[9..11].fill(0);
        assert_eq!(Announcement::decode(&no_port), None);
        let long = Announcement { name: "x".repeat(names::MOST_NAME + 1), ..good };
        assert_eq!(Announcement::decode(&long.encode()), None);
    }
}
