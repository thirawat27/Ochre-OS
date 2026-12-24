//! What says that a new version of the system may be installed: a short text beside its files in a
//! release, with its signature in the last line, so that nobody can get the one without the other.
//!
//! ```text
//! ochre-update 1
//! version: 0.2.0
//! arch: x86_64
//! minimum: 0.1.0
//! kernel: 1234567 <SHA-256> 456789 <SHA-256 of the packed file>
//! desktop: 98765432 <SHA-256> 45678901 <SHA-256 of the packed file>
//! text: 23456789 <SHA-256> 9876543 <SHA-256 of the packed file>
//! note: What is new, one line each.
//! note.th: มีอะไรใหม่ บรรทัดละเรื่อง
//! signature: <Ed25519 of everything above>
//! ```
//!
//! A system believes only the keys that it has itself, and never goes to an older version, so an old
//! release cannot be offered again.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt;

use crate::{ARCHES, Error, Result, numbered, parse_hex, sign_index, verify};

const MAGIC: &str = "ochre-update 1";
const SIGNATURE: &str = "signature: ";
/// Largest description, most notes in one language, and the longest one.
pub const MAX_TEXT: usize = 32 << 10;
pub const MAX_NOTES: usize = 40;
pub const MAX_NOTE: usize = 300;
/// Largest part, packed or not.
pub const MAX_PART: u64 = crate::desktop::MAX_IMAGE;

/// The name of the description for a processor. It is the same in every release, so that the newest
/// one has a fixed address.
pub fn description(arch: &str) -> String {
    format!("update-{arch}.txt")
}

/// A version as in semver.org: three numbers, and the names of an early version behind a `-`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    numbers: [u32; 3],
    early: Vec<String>,
}

impl Release {
    pub fn parse(s: &str) -> Result<Self> {
        let bad = || Error::BadVersion(s.to_string());
        let number = |p: &str| {
            let is_one = !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0'));
            if is_one { p.parse().ok() } else { None }
        };
        if s.len() > 64 {
            return Err(bad());
        }
        let (main, early) = s.split_once('-').map_or((s, None), |(m, e)| (m, Some(e)));
        let mut parts = main.split('.');
        let mut numbers = [0; 3];
        for n in &mut numbers {
            *n = parts.next().and_then(number).ok_or_else(bad)?;
        }
        let word = |w: &str| {
            let is_number = !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit());
            let is_one = !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
            is_one && (!is_number || number(w).is_some())
        };
        let early: Vec<String> = early.map(|e| e.split('.').map(String::from).collect()).unwrap_or_default();
        if parts.next().is_some() || !early.iter().all(|w| word(w)) {
            return Err(bad());
        }
        Ok(Self { numbers, early })
    }

    /// The one of the running system, from `abi::VERSION`.
    pub fn of_system(version: &str) -> Result<Self> {
        Self::parse(version.trim_start_matches("Ochre "))
    }

    /// Not finished: it is never offered.
    pub fn is_early(&self) -> bool {
        !self.early.is_empty()
    }
}

impl Ord for Release {
    fn cmp(&self, o: &Self) -> Ordering {
        let word = |a: &String, b: &String| match (a.parse::<u32>(), b.parse::<u32>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), _) => Ordering::Less,
            (_, Ok(_)) => Ordering::Greater,
            _ => a.cmp(b),
        };
        let early = || match (self.is_early(), o.is_early()) {
            (false, false) => Ordering::Equal,
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            _ => self.early.iter().zip(&o.early).map(|(a, b)| word(a, b)).find(|c| c.is_ne()).unwrap_or(self.early.len().cmp(&o.early.len())),
        };
        self.numbers.cmp(&o.numbers).then_with(early)
    }
}

impl PartialOrd for Release {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl fmt::Display for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c] = self.numbers;
        write!(f, "{a}.{b}.{c}")?;
        if self.is_early() { write!(f, "-{}", self.early.join(".")) } else { Ok(()) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Kernel,
    /// The image with the desktop.
    Desktop,
    /// The one without.
    Text,
}

impl Part {
    pub const ALL: [Self; 3] = [Self::Kernel, Self::Desktop, Self::Text];

    pub fn name(self) -> &'static str {
        match self {
            Self::Kernel => "kernel",
            Self::Desktop => "desktop",
            Self::Text => "text",
        }
    }

    pub fn file(self, arch: &str) -> String {
        format!("{}-{arch}.gz", self.name())
    }
}

/// A part of the system, and the file that it comes in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sums {
    pub size: u64,
    pub sha256: [u8; 32],
    pub packed: u64,
    pub packed_sha256: [u8; 32],
}

impl Sums {
    pub fn of(contents: &[u8], packed: &[u8]) -> Self {
        Self { size: contents.len() as u64, sha256: sha256::digest(contents), packed: packed.len() as u64, packed_sha256: sha256::digest(packed) }
    }

    fn parse(s: &str) -> Option<Self> {
        let [bytes, sha256, packed, packed_sha256] = s.split(' ').collect::<Vec<_>>()[..] else { return None };
        let size = |s: &str| s.parse().ok().filter(|n| (1..=MAX_PART).contains(n));
        Some(Self { size: size(bytes)?, sha256: parse_hex(sha256)?, packed: size(packed)?, packed_sha256: parse_hex(packed_sha256)? })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: Release,
    pub arch: String,
    /// The oldest version that it can be installed over.
    pub minimum: Release,
    pub kernel: Sums,
    pub desktop: Sums,
    pub text: Sums,
    pub notes: Vec<String>,
    pub notes_th: Vec<String>,
}

/// What a description means for a system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    New,
    /// It is the version that runs, an older one, or not a finished one.
    Nothing,
    /// Another version has to come first: the oldest one that it can be installed over.
    TooFar(Release),
}

impl Update {
    pub fn part(&self, part: Part) -> &Sums {
        match part {
            Part::Kernel => &self.kernel,
            Part::Desktop => &self.desktop,
            Part::Text => &self.text,
        }
    }

    /// The whole file, signed with `seed`.
    pub fn signed(&self, seed: &[u8; 32]) -> String {
        let mut s = format!("{MAGIC}\nversion: {}\narch: {}\nminimum: {}\n", self.version, self.arch, self.minimum);
        for part in Part::ALL {
            let p = self.part(part);
            s += &format!("{}: {} {} {} {}\n", part.name(), p.size, &*sha256::hex(&p.sha256), p.packed, &*sha256::hex(&p.packed_sha256));
        }
        for (name, notes) in [("note", &self.notes), ("note.th", &self.notes_th)] {
            s.extend(notes.iter().map(|n| format!("{name}: {n}\n")));
        }
        let signature = sign_index(seed, s.as_bytes());
        s + SIGNATURE + &signature
    }

    /// Reads a description that one of `keys` has signed.
    pub fn verified(file: &[u8], keys: &[[u8; 32]]) -> Result<Self> {
        if file.len() > MAX_TEXT {
            return Err(Error::TooLarge("description"));
        }
        let file = core::str::from_utf8(file).map_err(|_| Error::BadSignature)?;
        let (text, signature) = file.rsplit_once(SIGNATURE).filter(|(t, _)| t.ends_with('\n')).ok_or(Error::BadSignature)?;
        verify(text.as_bytes(), signature.as_bytes(), keys)?;
        Self::parse(text)
    }

    fn parse(text: &str) -> Result<Self> {
        let mut lines = numbered(text);
        if lines.next().map(|l| l.1) != Some(MAGIC) {
            return Err(Error::BadLine(1));
        }
        let mut all: Vec<(&str, &str)> = Vec::new();
        for (n, line) in lines {
            let (key, value) = line.split_once(": ").ok_or(Error::BadLine(n))?;
            let is_note = key.starts_with("note");
            if !is_note && all.iter().any(|a| a.0 == key) {
                return Err(Error::BadField(format!("{key} (twice)")));
            }
            if value.chars().count() > MAX_NOTE || value.chars().any(char::is_control) {
                return Err(Error::BadField(key.into()));
            }
            all.push((key, value));
        }
        let get = |key: &'static str| all.iter().find(|a| a.0 == key).map(|a| a.1).ok_or(Error::Missing(key));
        let sums = |part: Part| Sums::parse(get(part.name())?).ok_or(Error::BadField(part.name().into()));
        let notes = |key: &str| all.iter().filter(|a| a.0 == key).map(|a| a.1.to_string()).collect::<Vec<_>>();
        let arch = get("arch")?;
        if !ARCHES.contains(&arch) {
            return Err(Error::BadField("arch".into()));
        }
        let u = Self {
            version: Release::parse(get("version")?)?,
            arch: arch.into(),
            minimum: Release::parse(get("minimum")?)?,
            kernel: sums(Part::Kernel)?,
            desktop: sums(Part::Desktop)?,
            text: sums(Part::Text)?,
            notes: notes("note"),
            notes_th: notes("note.th"),
        };
        if u.notes.len().max(u.notes_th.len()) > MAX_NOTES { Err(Error::TooLarge("notes")) } else { Ok(u) }
    }

    /// Whether a system of the version `now` and this processor may install it.
    pub fn offer(&self, arch: &str, now: &Release) -> Result<Offer> {
        if self.arch != arch {
            return Err(Error::WrongArch(self.arch.clone()));
        }
        Ok(if self.version <= *now || self.version.is_early() {
            Offer::Nothing
        } else if *now < self.minimum {
            Offer::TooFar(self.minimum.clone())
        } else {
            Offer::New
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::public_key;

    const SEED: [u8; 32] = [7; 32];

    fn v(s: &str) -> Release {
        Release::parse(s).unwrap()
    }

    fn sample() -> Update {
        let sums = |n: u8| Sums { size: 100 + u64::from(n), sha256: [n; 32], packed: 50, packed_sha256: [n + 1; 32] };
        Update {
            version: v("0.2.0"),
            arch: "x86_64".into(),
            minimum: v("0.1.0"),
            kernel: sums(1),
            desktop: sums(3),
            text: sums(5),
            notes: ["Faster.", "signature: is only a word here"].map(String::from).to_vec(),
            notes_th: ["เร็วขึ้น"].map(String::from).to_vec(),
        }
    }

    fn read(file: &str) -> Result<Update> {
        Update::verified(file.as_bytes(), &[public_key(&SEED)])
    }

    /// A description with another text, signed all the same.
    fn changed(from: &str, to: &str) -> Result<Update> {
        let file = sample().signed(&SEED);
        let text = file.rsplit_once(SIGNATURE).unwrap().0;
        assert!(text.contains(from), "{from}");
        let text = text.replacen(from, to, 1);
        read(&format!("{text}{SIGNATURE}{}", sign_index(&SEED, text.as_bytes())))
    }

    #[test]
    fn versions_are_ordered_as_in_the_standard() {
        let order = [
            "0.1.0",
            "0.1.1-1",
            "0.1.1-2",
            "0.1.1-10",
            "0.1.1-alpha",
            "0.1.1-alpha.1",
            "0.1.1-alpha.beta",
            "0.1.1-rc.2",
            "0.1.1",
            "0.1.2",
            "0.1.10",
            "0.2.0",
            "1.0.0-rc.1",
            "1.0.0",
            "10.0.0",
        ];
        for (i, a) in order.iter().enumerate() {
            assert_eq!(v(a).to_string(), *a);
            for (j, b) in order.iter().enumerate() {
                assert_eq!(v(a).cmp(&v(b)), i.cmp(&j), "{a} {b}");
            }
        }
        for bad in
            ["", "1", "1.2", "1.2.3.4", "01.2.3", "1.2.3-", "1.2.3-a..b", "1.2.3-01", "1.2.x", "v1.2.3", "1.2.3+4", "-1.2.3", "1.2.123456", " 1.2.3", "1.2.3-é"]
        {
            assert!(Release::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Release::of_system("Ochre 0.1.0"), Ok(v("0.1.0")));
    }

    #[test]
    fn only_a_signed_description_counts() {
        let file = sample().signed(&SEED);
        assert_eq!(read(&file), Ok(sample()));
        assert_eq!(Update::verified(file.as_bytes(), &[[9; 32], public_key(&[8; 32])]), Err(Error::BadSignature));
        assert_eq!(Update::verified(file.as_bytes(), &[]), Err(Error::BadSignature));
        // Every byte counts, and so does every byte that is missing.
        for i in 0..file.len() {
            let mut bad = file.clone().into_bytes();
            bad[i] ^= 1;
            // The case of the hex digits and the end of the last line do not matter.
            if i < file.len() - 129 {
                assert_eq!(Update::verified(&bad, &[public_key(&SEED)]), Err(Error::BadSignature), "{i}");
            }
            assert!(i == file.len() - 1 || Update::verified(&file.as_bytes()[..i], &[public_key(&SEED)]).is_err(), "{i}");
        }
        assert_eq!(read(&(file.clone() + "note: more\n")), Err(Error::BadSignature));
        assert_eq!(read(&format!("note: more\n{file}")), Err(Error::BadSignature));
        assert_eq!(read(&" ".repeat(MAX_TEXT + 1)), Err(Error::TooLarge("description")));
        assert_eq!(read("<html>Not found</html>"), Err(Error::BadSignature));
    }

    #[test]
    fn a_signed_description_must_make_sense() {
        // Another file that the same key has signed.
        assert_eq!(changed(MAGIC, "ochre-desktop 1"), Err(Error::BadLine(1)));
        assert_eq!(changed("arch: x86_64", "arch: z80"), Err(Error::BadField("arch".into())));
        assert_eq!(changed("arch: x86_64\n", ""), Err(Error::Missing("arch")));
        assert_eq!(changed("arch: ", "version: 1.0.0\narch: "), Err(Error::BadField("version (twice)".into())));
        assert_eq!(changed("kernel: 101 ", "kernel: 0 "), Err(Error::BadField("kernel".into())));
        assert_eq!(changed("kernel: 101 ", "kernel: 99999999999 "), Err(Error::BadField("kernel".into())));
        assert_eq!(changed("desktop: 103 03", "desktop: 103 "), Err(Error::BadField("desktop".into())));
        assert_eq!(changed("note: Faster.", "note: \u{1b}[2J"), Err(Error::BadField("note".into())));
        assert_eq!(changed("note: Faster.\n", &"note: a\n".repeat(MAX_NOTES)), Err(Error::TooLarge("notes")));
        // One of a later version, which this one does not know.
        assert_eq!(changed("arch: ", "size: 5\narch: "), Ok(sample()));
    }

    #[test]
    fn only_a_newer_finished_version_for_this_processor_is_offered() {
        let u = sample();
        assert_eq!(u.offer("x86_64", &v("0.1.0")), Ok(Offer::New));
        assert_eq!(u.offer("x86_64", &v("0.2.0-rc.1")), Ok(Offer::New));
        for now in ["0.2.0", "0.2.1", "1.0.0", "0.3.0-rc.1"] {
            assert_eq!(u.offer("x86_64", &v(now)), Ok(Offer::Nothing), "{now}");
        }
        assert_eq!(u.offer("x86_64", &v("0.0.9")), Ok(Offer::TooFar(v("0.1.0"))));
        assert_eq!(u.offer("aarch64", &v("0.1.0")), Err(Error::WrongArch("x86_64".into())));
        assert_eq!(Update { version: v("0.2.0-rc.1"), ..u }.offer("x86_64", &v("0.1.0")), Ok(Offer::Nothing));
    }
}
