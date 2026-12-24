//! What says that a system image with the desktop may be installed: a short text beside it on the
//! install medium (or on a web server), signed like the index of a repository.
//!
//! ```text
//! ochre-desktop 1
//! version: Ochre 0.1.0 (x86_64)
//! kernel: <SHA-256 of the kernel that it was built with>
//! size: 98765432
//! sha256: <SHA-256 of the image>
//! ```
//!
//! The programs of an image only work with the kernel of the same build, so the image is bound to
//! that kernel, and with it to the processor.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{Error, Result, fields, get, numbered, parse_hex, verify};

/// The names of the three files.
pub const IMAGE: &str = "initrd.tar";
pub const TEXT: &str = "desktop.txt";
pub const SIGNATURE: &str = "desktop.sig";
const MAGIC: &str = "ochre-desktop 1";
/// Largest description, and largest image: more does not fit on a boot partition.
pub const MAX_TEXT: usize = 4096;
pub const MAX_IMAGE: u64 = 256 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desktop {
    pub version: String,
    pub kernel: [u8; 32],
    pub size: u64,
    pub sha256: [u8; 32],
}

impl Desktop {
    pub fn to_text(&self) -> String {
        let (kernel, image) = (sha256::hex(&self.kernel), sha256::hex(&self.sha256));
        format!("{MAGIC}\nversion: {}\nkernel: {}\nsize: {}\nsha256: {}\n", self.version, &*kernel, self.size, &*image)
    }

    /// Reads a description that one of `keys` has signed.
    pub fn verified(text: &[u8], signature: &[u8], keys: &[[u8; 32]]) -> Result<Self> {
        if text.len() > MAX_TEXT {
            return Err(Error::TooLarge("description"));
        }
        verify(text, signature, keys)?;
        let mut lines = numbered(core::str::from_utf8(text).map_err(|_| Error::BadLine(1))?);
        if lines.next().map(|l| l.1) != Some(MAGIC) {
            return Err(Error::BadLine(1));
        }
        let f = fields(&lines.collect::<Vec<_>>())?;
        let sum = |k| parse_hex::<32>(get(&f, k)?).ok_or(Error::BadField(k.into()));
        let size = get(&f, "size")?.parse().ok().filter(|s| (1..=MAX_IMAGE).contains(s)).ok_or(Error::BadField("size".into()))?;
        Ok(Self { version: get(&f, "version")?.into(), kernel: sum("kernel")?, size, sha256: sum("sha256")? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{public_key, sign_index};

    fn sample() -> Desktop {
        Desktop { version: "Ochre 0.1.0 (x86_64)".into(), kernel: [1; 32], size: 77, sha256: [2; 32] }
    }

    #[test]
    fn only_a_signed_description_counts() {
        let (seed, text) = ([5; 32], sample().to_text());
        let (sig, keys) = (sign_index(&seed, text.as_bytes()), [public_key(&seed)]);
        assert_eq!(Desktop::verified(text.as_bytes(), sig.as_bytes(), &keys), Ok(sample()));
        let changed = text.replace("size: 77", "size: 78");
        assert_eq!(Desktop::verified(changed.as_bytes(), sig.as_bytes(), &keys), Err(Error::BadSignature));
        assert_eq!(Desktop::verified(text.as_bytes(), sig.as_bytes(), &[public_key(&[6; 32])]), Err(Error::BadSignature));
        assert_eq!(Desktop::verified(text.as_bytes(), b"", &keys), Err(Error::BadSignature));
        assert_eq!(Desktop::verified(text.as_bytes(), sig.as_bytes(), &[]), Err(Error::BadSignature));
    }

    #[test]
    fn a_signed_description_must_make_sense() {
        let seed = [5; 32];
        let read = |text: &str| Desktop::verified(text.as_bytes(), sign_index(&seed, text.as_bytes()).as_bytes(), &[public_key(&seed)]);
        let good = sample().to_text();
        // Another file that the same key has signed.
        assert_eq!(read("ochre-index 1\norigin: x\n"), Err(Error::BadLine(1)));
        assert_eq!(read(&good.replace("size: 77", "size: 0")), Err(Error::BadField("size".into())));
        assert_eq!(read(&good.replace("size: 77", "size: 99999999999")), Err(Error::BadField("size".into())));
        assert_eq!(read(&good.replace("kernel: 01", "kernel: ")), Err(Error::BadField("kernel".into())));
        assert_eq!(read(&good.replace("sha256: ", "sum: ")), Err(Error::Missing("sha256")));
        assert_eq!(read(&format!("{good}note: {}\n", "x".repeat(5000))), Err(Error::TooLarge("description")));
    }
}
