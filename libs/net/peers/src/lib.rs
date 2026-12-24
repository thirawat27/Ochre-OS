//! What machines with Ochre say to each other: the format, the limits, and the checks of everything
//! that arrives. No sockets and no files here, so all of it is tried on the host. The whole is
//! described in docs/PEERS.md.
#![no_std]

extern crate alloc;

pub mod announce;
pub mod around;
pub mod book;
pub mod limit;
pub mod names;
pub mod pair;
pub mod wire;

use alloc::string::String;

/// The protocol inside the encrypted connection (ALPN).
pub const PROTOCOL: &[u8] = b"ochre-peer/1";
/// Where the service listens (TCP) and hears announcements (UDP).
pub const PORT: u16 = 4150;

/// The public key of a machine: what it is known by.
pub type Key = [u8; 32];

/// A key as 64 hexadecimal digits.
pub fn hex(key: &Key) -> String {
    use core::fmt::Write;
    let mut s = String::with_capacity(64);
    for b in key {
        let _ = write!(s, "{b:02x}");
    }
    s
}

pub fn unhex(s: &str) -> Option<Key> {
    let s = s.as_bytes();
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut key = [0; 32];
    if s.len() != 64 {
        return None;
    }
    for (k, pair) in key.iter_mut().zip(s.chunks(2)) {
        *k = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_as_text() {
        let key: Key = core::array::from_fn(|i| (i * 9) as u8);
        assert_eq!(unhex(&hex(&key)), Some(key));
        for bad in ["", "00", &"g".repeat(64), &"0".repeat(63), &"0".repeat(65), &"+0".repeat(32), &"ก".repeat(22)] {
            assert_eq!(unhex(bad), None);
        }
    }
}
