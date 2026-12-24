//! The bytes of a file, read in pieces, and what can be told and found in them.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};

const PIECE: u64 = 64 * 1024;
/// How many pieces stay in memory. More than any window shows.
const KEPT: usize = 8;
/// Bytes that a search reads at once.
const STRIDE: usize = 1 << 20;

pub struct Source {
    file: File,
    pub size: u64,
    /// Pieces with their numbers, the last one used at the end.
    pieces: Vec<(u64, Vec<u8>)>,
}

impl Source {
    pub fn open(path: &str) -> io::Result<Self> {
        let mut file = File::open(path)?;
        if file.metadata()?.is_dir() {
            return Err(io::ErrorKind::IsADirectory.into());
        }
        let size = file.seek(SeekFrom::End(0))?;
        Ok(Self { file, size, pieces: Vec::new() })
    }

    fn piece(&mut self, n: u64) -> io::Result<&[u8]> {
        if let Some(i) = self.pieces.iter().position(|p| p.0 == n) {
            let p = self.pieces.remove(i);
            self.pieces.push(p);
        } else {
            let mut data = Vec::new();
            self.file.seek(SeekFrom::Start(n * PIECE))?;
            (&mut self.file).take(PIECE).read_to_end(&mut data)?;
            if self.pieces.len() == KEPT {
                self.pieces.remove(0);
            }
            self.pieces.push((n, data));
        }
        Ok(self.pieces.last().map_or(&[], |p| &p.1))
    }

    /// Up to `len` bytes from `at`, fewer at the end of the file.
    pub fn read(&mut self, at: u64, len: usize) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        // Places behind the end may be too far away even to ask for.
        while out.len() < len && at.saturating_add(out.len() as u64) < self.size {
            let now = at + out.len() as u64;
            let piece = self.piece(now / PIECE)?;
            let from = (now % PIECE) as usize;
            if from >= piece.len() {
                break;
            }
            out.extend_from_slice(&piece[from..piece.len().min(from + len - out.len())]);
        }
        Ok(out)
    }
}

pub fn printable(b: u8) -> char {
    if (0x20..0x7f).contains(&b) { b as char } else { '.' }
}

/// The hex column of a row that has room for `columns` bytes, with a gap after every eighth.
pub fn hex(bytes: &[u8], columns: usize) -> String {
    let mut s = String::with_capacity(columns * 3 + 2);
    for i in 0..columns {
        match bytes.get(i) {
            Some(b) => s.push_str(&format!("{b:02x} ")),
            None => s.push_str("   "),
        }
        if i % 8 == 7 && i + 1 < columns {
            s.push(' ');
        }
    }
    s
}

pub fn text(bytes: &[u8]) -> String {
    bytes.iter().map(|b| printable(*b)).collect()
}

/// A row as `--dump` prints it.
pub fn row(at: u64, bytes: &[u8]) -> String {
    format!("{at:08x}  {} {}", hex(bytes, 16), text(bytes))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Bytes(Vec<u8>),
    Offset(u64),
}

/// Text, "0x" with bytes, or "@" with an offset in hex.
pub fn query(s: &str) -> Option<Query> {
    let digits = |s: &str| -> Option<String> {
        let d: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        (!d.is_empty() && d.bytes().all(|b| b.is_ascii_hexdigit())).then_some(d)
    };
    let t = s.trim();
    if let Some(at) = t.strip_prefix('@') {
        let at = at.trim();
        return u64::from_str_radix(&digits(at.strip_prefix("0x").unwrap_or(at))?, 16).ok().map(Query::Offset);
    }
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        let d = digits(h).filter(|d| d.len() % 2 == 0)?;
        return (0..d.len()).step_by(2).map(|i| u8::from_str_radix(&d[i..i + 2], 16).ok()).collect::<Option<_>>().map(Query::Bytes);
    }
    (!s.is_empty()).then(|| Query::Bytes(s.as_bytes().to_vec()))
}

/// Where `what` begins the next time at or after `from`, or the last time before `from` when
/// `back` is set. Goes on at the other end of the file.
pub fn find(src: &mut (impl Read + Seek), size: u64, what: &[u8], from: u64, back: bool, stop: &AtomicBool) -> io::Result<Option<u64>> {
    let n = what.len() as u64;
    if n == 0 || n > size {
        return Ok(None);
    }
    // Places where a match can begin.
    let (last, from) = (size - n + 1, from.min(size - n + 1));
    if back {
        Ok(span(src, what, 0, from, true, stop)?.or(span(src, what, from, last, true, stop)?))
    } else {
        Ok(span(src, what, from, last, false, stop)?.or(span(src, what, 0, from, false, stop)?))
    }
}

/// A match that begins in `lo..hi`.
fn span(src: &mut (impl Read + Seek), what: &[u8], mut lo: u64, mut hi: u64, back: bool, stop: &AtomicBool) -> io::Result<Option<u64>> {
    let mut data = Vec::new();
    while lo < hi && !stop.load(Ordering::Relaxed) {
        let count = (hi - lo).min(STRIDE as u64);
        let at = if back { hi - count } else { lo };
        data.clear();
        src.seek(SeekFrom::Start(at))?;
        // A match may reach over the end of the part.
        src.take(count + what.len() as u64 - 1).read_to_end(&mut data)?;
        let first = what[0];
        let hit = |i: &usize| data[*i] == first && data[*i..].starts_with(what);
        let found = if back { (0..data.len()).rev().find(hit) } else { (0..data.len()).find(hit) };
        if let Some(i) = found {
            return Ok(Some(at + i as u64));
        }
        if back { hi = at } else { lo = at + count }
    }
    Ok(None)
}

/// What the bytes at the caret can mean: names and values. A value needs all of its bytes.
pub fn values(b: &[u8], big: bool) -> Vec<(&'static str, String)> {
    fn take<const N: usize>(b: &[u8], big: bool) -> Option<[u8; N]> {
        let mut a: [u8; N] = b.get(..N)?.try_into().ok()?;
        if big {
            a.reverse();
        }
        Some(a)
    }
    let mut out = Vec::new();
    let Some(&first) = b.first() else { return out };
    out.push(("Binary", format!("{first:08b}")));
    let mut add = |name, v: Option<String>| out.push((name, v.unwrap_or_else(|| "–".into())));
    add("Integer, 8 bits", Some(both(i128::from(first as i8), i128::from(first))));
    add("Integer, 16 bits", take(b, big).map(|a| both(i16::from_le_bytes(a).into(), u16::from_le_bytes(a).into())));
    add("Integer, 32 bits", take(b, big).map(|a| both(i32::from_le_bytes(a).into(), u32::from_le_bytes(a).into())));
    add("Integer, 64 bits", take(b, big).map(|a| both(i64::from_le_bytes(a).into(), u64::from_le_bytes(a).into())));
    add("Decimal, 32 bits", take(b, big).map(|a| format!("{:?}", f32::from_le_bytes(a))));
    add("Decimal, 64 bits", take(b, big).map(|a| format!("{:?}", f64::from_le_bytes(a))));
    let letter = (1..=b.len().min(4)).find_map(|n| std::str::from_utf8(&b[..n]).ok()).and_then(|s| s.chars().next());
    add("Letter (UTF-8)", letter.map(|c| if c.is_control() { format!("U+{:04X}", c as u32) } else { format!("{c}  U+{:04X}", c as u32) }));
    out
}

/// A number with and without its sign, where that differs.
fn both(signed: i128, unsigned: i128) -> String {
    if signed == unsigned { unsigned.to_string() } else { format!("{unsigned} / {signed}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rows() {
        assert_eq!(row(0x10, b"Ochre\0\xffhi"), "00000010  4f 63 68 72 65 00 ff 68  69                       Ochre..hi");
        assert_eq!(hex(&[1; 16], 16).len(), 49);
        assert_eq!(hex(&[1; 8], 8), "01 01 01 01 01 01 01 01 ");
    }

    #[test]
    fn queries() {
        assert_eq!(query("0x4f 63"), Some(Query::Bytes(vec![0x4f, 0x63])));
        assert_eq!(query("@1F0"), Some(Query::Offset(0x1f0)));
        assert_eq!(query("@0x10"), Some(Query::Offset(16)));
        assert_eq!(query("ไทย"), Some(Query::Bytes("ไทย".as_bytes().to_vec())));
        for bad in ["", "0x", "0x4", "0xzz", "@", "@g", "@11112222333344445", "0xกข", "@+1"] {
            assert_eq!(query(bad), None, "{bad}");
        }
    }

    #[test]
    fn finds_over_the_ends_of_parts_and_of_the_file() {
        let mut data = vec![0u8; STRIDE * 2 + 100];
        let places = [3, STRIDE - 2, STRIDE * 2 + 95];
        for p in places {
            data[p..p + 5].copy_from_slice(b"ochre");
        }
        let size = data.len() as u64;
        let mut src = Cursor::new(data);
        let mut go = |from: usize, back| find(&mut src, size, b"ochre", from as u64, back, &AtomicBool::new(false)).unwrap().map(|p| p as usize);
        assert_eq!(
            (go(0, false), go(4, false), go(STRIDE, false), go(places[2] + 1, false)),
            (Some(places[0]), Some(places[1]), Some(places[2]), Some(places[0]))
        );
        assert_eq!((go(places[2], true), go(places[1], true), go(places[0], true)), (Some(places[1]), Some(places[0]), Some(places[2])));
        assert_eq!(find(&mut src, size, b"none", 9, false, &AtomicBool::new(false)).unwrap(), None);
        assert_eq!(find(&mut Cursor::new(b"ab"), 2, b"abc", 0, false, &AtomicBool::new(false)).unwrap(), None);
    }

    #[test]
    fn values_of_bytes() {
        let get = |b: &[u8], big, name| values(b, big).into_iter().find(|v| v.0 == name).unwrap().1;
        assert_eq!(get(&[0xff, 0x01], false, "Integer, 16 bits"), "511");
        assert_eq!(get(&[0xff, 0x01], true, "Integer, 16 bits"), "65281 / -255");
        assert_eq!(get(&[0, 0, 0x80, 0x3f], false, "Decimal, 32 bits"), "1.0");
        assert_eq!(get(&[1], false, "Integer, 32 bits"), "–");
        assert_eq!(get("ก".as_bytes(), false, "Letter (UTF-8)"), "ก  U+0E01");
        assert_eq!(get(&[0xff; 8], false, "Letter (UTF-8)"), "–");
        assert!(values(&[], false).is_empty());
    }

    #[test]
    fn reads_over_pieces() {
        let path = std::env::temp_dir().join(format!("ochre-hexview-{}", std::process::id()));
        let data: Vec<u8> = (0..PIECE * 10 + 7).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let mut s = Source::open(path.to_str().unwrap()).unwrap();
        for at in [0, PIECE - 3, PIECE * 9 + 1, 5] {
            assert_eq!(s.read(at, 16).unwrap(), &data[at as usize..at as usize + 16]);
        }
        assert_eq!(s.read(s.size - 3, 16).unwrap().len(), 3);
        assert!(s.read(s.size + 99, 16).unwrap().is_empty());
        assert!(s.read(u64::MAX, 16).unwrap().is_empty());
        drop(s);
        std::fs::remove_file(&path).unwrap();
    }
}
