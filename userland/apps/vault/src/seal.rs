//! How the file of the vault is locked: a key from the master password (PBKDF2 with HMAC-SHA-256
//! and a random salt), and XChaCha20-Poly1305 with a new random nonce every time it is written.
//! The nonce has 192 bits, so random ones never meet. The head of the file is not secret, but it
//! is authenticated with the rest.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"OCHREVT1";
const SALT: usize = 16;
const NONCE: usize = 24;
const HEAD: usize = MAGIC.len() + 4 + SALT + NONCE;

/// Rounds for a new password. They take a good part of a second.
pub const ROUNDS: u32 = 600_000;
/// A file with fewer rounds is not one of this program, and more would never end.
const SANE: std::ops::RangeInclusive<u32> = 100_000..=10_000_000;

/// What the key is made with besides the password.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    rounds: u32,
    salt: [u8; SALT],
}

impl Recipe {
    pub fn new() -> Self {
        let mut salt = [0; SALT];
        rt::random_fill(&mut salt);
        Self { rounds: ROUNDS, salt }
    }

    /// The one of a file, if its head is whole.
    pub fn of(file: &[u8]) -> Option<Self> {
        let rest = file.get(..HEAD)?.strip_prefix(MAGIC)?;
        let (rounds, rest) = rest.split_first_chunk::<4>()?;
        let rounds = u32::from_le_bytes(*rounds);
        SANE.contains(&rounds).then_some(Self { rounds, salt: *rest.first_chunk()? })
    }

    /// Makes the key. This is slow on purpose, so do it in a thread.
    pub fn key(self, password: &str) -> Key {
        let mut key = Zeroizing::new([0; 32]);
        sha256::pbkdf2(password.as_bytes(), &self.salt, self.rounds, &mut *key);
        Key { recipe: self, key }
    }
}

pub struct Key {
    recipe: Recipe,
    key: Zeroizing<[u8; 32]>,
}

impl Key {
    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.key).into())
    }

    /// The whole file for a text. `None` only if the text is much too long.
    pub fn seal(&self, text: &[u8]) -> Option<Vec<u8>> {
        let mut nonce = [0; NONCE];
        rt::random_fill(&mut nonce);
        let mut file = MAGIC.to_vec();
        file.extend(self.recipe.rounds.to_le_bytes());
        file.extend(self.recipe.salt);
        file.extend(nonce);
        let locked = self.cipher().encrypt(&XNonce::from(nonce), Payload { msg: text, aad: &file }).ok()?;
        file.extend(locked);
        Some(file)
    }

    /// The text of a file, or nothing if the password was another one or a single bit was changed.
    pub fn open(&self, file: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let (head, locked) = file.split_at_checked(HEAD)?;
        let nonce: [u8; NONCE] = head[HEAD - NONCE..].try_into().ok()?;
        self.cipher().decrypt(&XNonce::from(nonce), Payload { msg: locked, aad: head }).ok().map(Zeroizing::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With few rounds, to be quick.
    fn key(password: &str, salt: u8) -> Key {
        Recipe { rounds: 1000, salt: [salt; SALT] }.key(password)
    }

    #[test]
    fn only_the_right_password_opens() {
        let text = "ความลับ secret".as_bytes();
        let file = key("correct horse", 1).seal(text).unwrap();
        assert_eq!(key("correct horse", 1).open(&file).unwrap().as_slice(), text);
        assert!(key("correct horsf", 1).open(&file).is_none() && key("correct horse", 2).open(&file).is_none());
        assert!(!file.windows(6).any(|w| w == b"secret"));
    }

    #[test]
    fn every_change_is_noticed() {
        let k = key("p", 1);
        let file = k.seal(b"text").unwrap();
        assert_eq!(file.len(), HEAD + 4 + 16);
        for i in 0..file.len() {
            let mut wrong = file.clone();
            wrong[i] ^= 1;
            assert!(k.open(&wrong).is_none(), "byte {i}");
            assert!(k.open(&file[..i]).is_none(), "cut off at {i}");
        }
    }

    #[test]
    fn every_file_has_its_own_nonce() {
        let k = key("p", 1);
        let (a, b) = (k.seal(b"text").unwrap(), k.seal(b"text").unwrap());
        assert_ne!(a[HEAD - NONCE..HEAD], b[HEAD - NONCE..HEAD]);
        assert_ne!(a[HEAD..], b[HEAD..]);
        assert_ne!(Recipe::new().salt, Recipe::new().salt);
    }

    #[test]
    fn the_head_is_checked() {
        let r = Recipe::new();
        let file = Key { recipe: r, key: Zeroizing::new([7; 32]) }.seal(b"").unwrap();
        assert_eq!(Recipe::of(&file), Some(r));
        let with = |rounds: u32| {
            let mut f = file.clone();
            f[8..12].copy_from_slice(&rounds.to_le_bytes());
            Recipe::of(&f)
        };
        assert!(with(1).is_none() && with(u32::MAX).is_none() && with(200_000).is_some());
        assert!(Recipe::of(&file[..HEAD - 1]).is_none() && Recipe::of(b"").is_none() && Recipe::of(&[0; 100]).is_none());
    }

    /// The first vector of the draft of XChaCha20-Poly1305 (draft-irtf-cfrg-xchacha, A.3.1).
    #[test]
    fn the_cipher_is_the_known_one() {
        let key: [u8; 32] = std::array::from_fn(|i| 0x80 + i as u8);
        let nonce: [u8; 24] = std::array::from_fn(|i| 0x40 + i as u8);
        let aad = [0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7];
        let text = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let out = XChaCha20Poly1305::new((&key).into()).encrypt(&XNonce::from(nonce), Payload { msg: text, aad: &aad }).unwrap();
        assert_eq!(out[..8], [0xbd, 0x6d, 0x17, 0x9d, 0x3e, 0x83, 0xd4, 0x3b]);
        assert_eq!(out[text.len()..], [0xc0, 0x87, 0x59, 0x24, 0xc1, 0xc7, 0x98, 0x79, 0x47, 0xde, 0xaf, 0xd8, 0x78, 0x0a, 0xcf, 0x49]);
    }
}
