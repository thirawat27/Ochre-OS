//! The machines that were heard of lately. Announcements can be forged, so one machine can have
//! several addresses here, and a flood of them does not push out those that matter.

use alloc::string::String;
use alloc::vec::Vec;
use core::net::SocketAddr;

use crate::Key;
use crate::announce::Announcement;

/// How long a machine counts as there after it was heard (ms). It speaks every minute.
pub const FRESH: u64 = 150_000;
/// Machines that are not paired; those that are always have a place.
const MOST: usize = 64;
/// Addresses of one machine: IPv4, IPv6, and what others claim.
const MOST_ADDRESSES: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub key: Key,
    pub name: String,
    /// The one that was heard last comes first.
    pub addresses: Vec<(SocketAddr, u64)>,
}

#[derive(Default)]
pub struct Around(Vec<Seen>);

impl Around {
    /// Takes what `from` announced at `now`. `known`: this key is paired.
    pub fn heard(&mut self, a: &Announcement, from: SocketAddr, known: bool, now: u64) {
        self.forget(now);
        let address = SocketAddr::new(from.ip(), a.port);
        let i = match self.0.iter().position(|s| s.key == a.key) {
            Some(i) => i,
            None if known || self.0.len() < MOST => {
                self.0.push(Seen { key: a.key, name: String::new(), addresses: Vec::new() });
                self.0.len() - 1
            }
            None => return,
        };
        let s = &mut self.0[i];
        s.name.clone_from(&a.name);
        s.addresses.retain(|x| x.0 != address);
        s.addresses.insert(0, (address, now));
        s.addresses.truncate(MOST_ADDRESSES);
    }

    fn forget(&mut self, now: u64) {
        for s in &mut self.0 {
            s.addresses.retain(|a| now.saturating_sub(a.1) < FRESH);
        }
        self.0.retain(|s| !s.addresses.is_empty());
    }

    pub fn list(&mut self, now: u64) -> &[Seen] {
        self.forget(now);
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(n: u16, name: &str) -> Announcement {
        let mut key = [0; 32];
        key[..2].copy_from_slice(&n.to_le_bytes());
        Announcement { asks: false, port: 5, key, name: name.into() }
    }

    fn at(last: u8) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, last], 999))
    }

    #[test]
    fn machines_come_and_go() {
        let mut a = Around::default();
        a.heard(&one(1, "a"), at(1), false, 0);
        a.heard(&one(1, "b"), at(2), false, 1000);
        a.heard(&one(1, "b"), at(1), false, 2000);
        let s = &a.list(3000)[0];
        assert_eq!(s.name, "b");
        // The port is the one that was announced.
        assert_eq!(s.addresses.iter().map(|x| x.0).collect::<Vec<_>>(), [SocketAddr::from(([10, 0, 0, 1], 5)), SocketAddr::from(([10, 0, 0, 2], 5))]);
        assert_eq!(a.list(1000 + FRESH)[0].addresses.len(), 1);
        assert!(a.list(2000 + FRESH).is_empty());
    }

    #[test]
    fn a_flood_takes_no_memory() {
        let mut a = Around::default();
        for n in 0..5000 {
            a.heard(&one(n, "x"), at(1), false, 0);
        }
        assert_eq!(a.list(0).len(), MOST);
        // A paired one has a place all the same, and a stranger that is there keeps its place.
        a.heard(&one(9000, "friend"), at(3), true, 0);
        assert_eq!(a.list(0).last().unwrap().name, "friend");
        for n in 0..200 {
            a.heard(&one(9000, "friend"), at(n), true, 1);
        }
        assert_eq!(a.list(1).last().unwrap().addresses.len(), MOST_ADDRESSES);
    }
}
