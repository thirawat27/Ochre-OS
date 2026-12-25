//! Blocks of characters, and which characters the fonts of the system have.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Name, first and last code, and a character that everyone knows it by.
pub const BLOCKS: [(&str, u32, u32, char); 18] = [
    ("Basic Latin", 0x20, 0x7f, 'A'),
    ("Latin-1", 0xa0, 0xff, 'é'),
    ("Latin Extended-A", 0x100, 0x17f, 'ő'),
    ("Greek", 0x370, 0x3ff, 'Ω'),
    ("Cyrillic", 0x400, 0x4ff, 'Ж'),
    ("Thai", 0xe00, 0xe7f, 'ก'),
    ("Vietnamese", 0x1ea0, 0x1eff, 'ợ'),
    ("Punctuation", 0x2000, 0x206f, '†'),
    ("Currency", 0x20a0, 0x20cf, '€'),
    ("Arrows", 0x2190, 0x21ff, '→'),
    ("Math", 0x2200, 0x22ff, '∑'),
    ("Box drawing", 0x2500, 0x257f, '┼'),
    ("Shapes", 0x25a0, 0x25ff, '●'),
    ("CJK symbols", 0x3000, 0x303f, '々'),
    ("Hiragana", 0x3040, 0x309f, 'あ'),
    ("Katakana", 0x30a0, 0x30ff, 'ア'),
    ("Hangul", 0xac00, 0xac00 + 255, '가'),
    ("CJK ideographs", 0x4e00, 0x4e00 + 255, '中'),
];

/// "U+0E01", "0x0e01" or "e01" to a character (not a surrogate, at most U+10FFFF).
pub fn parse_cp(s: &str) -> Option<char> {
    let t = s.trim();
    let hex = t.strip_prefix("U+").or_else(|| t.strip_prefix("u+")).or_else(|| t.strip_prefix("0x")).unwrap_or(t);
    if hex.is_empty() || hex.len() > 6 {
        return None;
    }
    char::from_u32(u32::from_str_radix(hex, 16).ok()?)
}

/// Characters that a font has, as first and last of each run.
pub struct Fonts(Vec<(u32, u32)>);

impl Fonts {
    pub fn load() -> Self {
        let files = std::fs::read_dir("/sys/fonts").into_iter().flatten().flatten();
        Self(files.filter_map(|f| table_of(File::open(f.path()).ok()?)).flat_map(|t| runs(&t).unwrap_or_default()).collect())
    }

    pub fn have(&self, c: char) -> bool {
        self.0.iter().any(|r| (r.0..=r.1).contains(&u32::from(c)))
    }
}

/// Reads the `cmap` table of a font, without the rest, which may be large.
fn table_of(mut f: File) -> Option<Vec<u8>> {
    let mut head = [0; 12];
    f.read_exact(&mut head).ok()?;
    let mut list = vec![0; 16 * usize::from(half(&head, 4)?)];
    f.read_exact(&mut list).ok()?;
    let entry = list.chunks_exact(16).find(|e| e.starts_with(b"cmap"))?;
    let (at, size) = (word(entry, 8)?, word(entry, 12)?);
    if size > 4 << 20 {
        return None;
    }
    f.seek(SeekFrom::Start(at.into())).ok()?;
    let mut t = vec![0; size as usize];
    f.read_exact(&mut t).ok()?;
    Some(t)
}

fn half(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The runs in the best part of a `cmap` table: format 12 has all characters, format 4 those
/// below U+10000.
fn runs(t: &[u8]) -> Option<Vec<(u32, u32)>> {
    let parts = (0..usize::from(half(t, 2)?)).filter_map(|i| word(t, 4 + 8 * i + 4)).map(|at| at as usize);
    let (mut large, mut small) = (None, None);
    for at in parts {
        match half(t, at)? {
            12 => large = Some(at),
            4 => small = Some(at),
            _ => {}
        }
    }
    if let Some(at) = large {
        let count = (word(t, at + 12)? as usize).min(t.len() / 12);
        return (0..count).map(|i| Some((word(t, at + 16 + 12 * i)?, word(t, at + 20 + 12 * i)?))).collect();
    }
    let at = small?;
    let twice = usize::from(half(t, at + 6)?);
    let mut all = Vec::new();
    for i in (0..twice).step_by(2) {
        let last = half(t, at + 14 + i)?;
        let first = half(t, at + 16 + twice + i)?;
        let place = at + 16 + 3 * twice + i;
        let offset = usize::from(half(t, place)?);
        for c in first..=last {
            // Places inside a run can be empty.
            let has = c != 0xffff && (offset == 0 || half(t, place + offset + 2 * usize::from(c - first)).is_some_and(|g| g != 0));
            match all.last_mut() {
                Some((_, end)) if has && *end + 1 == u32::from(c) => *end += 1,
                _ if has => all.push((u32::from(c), u32::from(c))),
                _ => {}
            }
        }
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_as_people_write_them() {
        assert_eq!(["U+0E01", "0x0e01", " e01 "].map(parse_cp), [Some('ก'); 3]);
        assert!(["U+D800", "", "U+110000", "xyz", "1234567"].iter().all(|s| parse_cp(s).is_none()));
    }

    #[test]
    fn a_table_with_few_characters() {
        let halves = |v: &[u16]| v.iter().flat_map(|h| h.to_be_bytes()).collect::<Vec<u8>>();
        // One part of format 4 at byte 12: A to C, where B has no picture, and the end mark.
        let t = halves(&[0, 1, 3, 1, 0, 12, 4, 0, 0, 4, 0, 0, 0, 0x43, 0xffff, 0, 0x41, 0xffff, 0, 1, 4, 0, 7, 0, 9]);
        assert_eq!(runs(&t), Some(vec![(0x41, 0x41), (0x43, 0x43)]));
        for n in 0..t.len() {
            // Half a table is no reason to fall over.
            _ = runs(&t[..n]);
        }
    }
}
