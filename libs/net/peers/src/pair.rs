//! The code that two people compare when they pair their machines.
//!
//! Six digits are few. If they were made from the two keys alone, somebody between the machines
//! could try keys until both sides show the same digits. So this is the numeric comparison of
//! Bluetooth's Secure Simple Pairing (Core Specification, Volume 2, Part H, 7.2.1, and 7.7 for the
//! functions f1 and g): the side that was asked first commits to a random number, and shows it only
//! when it has that of the other side. Whoever is between them has one guess in a million.
//!
//! The keys are those that both sides have proved to have in the TLS handshake.

use alloc::format;
use alloc::string::String;

use crate::Key;

/// 32 random bytes, new for each pairing.
pub type Nonce = [u8; 32];

/// The side that connected and the side that was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keys {
    pub asking: Key,
    pub asked: Key,
}

/// What the side that was asked sends first (f1).
pub fn commitment(keys: &Keys, asked: &Nonce) -> [u8; 32] {
    let mut text = [0; 65];
    text[..32].copy_from_slice(&keys.asked);
    text[32..64].copy_from_slice(&keys.asking);
    sha256::Hmac::new(asked).mac(&text)
}

/// Whether the number that came later is the one that was committed to.
pub fn fits(keys: &Keys, asked: &Nonce, commitment: &[u8; 32]) -> bool {
    sha256::ct_eq(&self::commitment(keys, asked), commitment)
}

/// What both people see (g).
pub fn code(keys: &Keys, asking: &Nonce, asked: &Nonce) -> String {
    let mut text = [0; 128];
    for (to, part) in text.chunks_mut(32).zip([&keys.asking, &keys.asked, asking, asked]) {
        to.copy_from_slice(part);
    }
    let d = sha256::digest(&text);
    let n = u32::from_be_bytes([d[28], d[29], d[30], d[31]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYS: Keys = Keys { asking: [1; 32], asked: [2; 32] };

    #[test]
    fn both_sides_see_the_same() {
        // Each side puts them together from what it has: its own and what came from the other one.
        let (na, nb) = ([3; 32], [4; 32]);
        let commitment = commitment(&KEYS, &nb);
        let here = Keys { asking: [1; 32], asked: [2; 32] };
        assert!(fits(&here, &nb, &commitment));
        let code = code(&KEYS, &na, &nb);
        assert_eq!(code, super::code(&here, &na, &nb));
        assert!(code.len() == 7 && code.chars().filter(char::is_ascii_digit).count() == 6 && code.as_bytes()[3] == b' ');
    }

    #[test]
    fn everything_counts() {
        let (na, nb) = ([3; 32], [4; 32]);
        let c = commitment(&KEYS, &nb);
        assert!(!fits(&KEYS, &[5; 32], &c));
        assert!(!fits(&Keys { asking: [9; 32], ..KEYS }, &nb, &c) && !fits(&Keys { asked: [9; 32], ..KEYS }, &nb, &c));
        // The roles are not the same, so a commitment cannot be sent back.
        assert!(!fits(&Keys { asking: KEYS.asked, asked: KEYS.asking }, &nb, &c));
        let right = code(&KEYS, &na, &nb);
        assert_ne!(right, code(&Keys { asked: [9; 32], ..KEYS }, &na, &nb));
        assert_ne!(right, code(&KEYS, &nb, &na));
    }

    #[test]
    fn somebody_between_them_sees_other_codes() {
        // One who answers as `asked` and goes on as `asking` with a key of his own. The numbers are
        // fixed by the commitments before he knows both codes; so they agree by chance only.
        let mut same = 0;
        for n in 0..2000u32 {
            let nonce = |salt: u8| {
                let mut b = [salt; 32];
                b[..4].copy_from_slice(&n.to_le_bytes());
                sha256::digest(&b)
            };
            let (a, b, m1, m2) = (nonce(1), nonce(2), nonce(3), nonce(4));
            let left = code(&Keys { asking: [1; 32], asked: [66; 32] }, &a, &m1);
            let right = code(&Keys { asking: [66; 32], asked: [2; 32] }, &m2, &b);
            same += (left == right) as u32;
        }
        assert!(same <= 1);
    }
}
