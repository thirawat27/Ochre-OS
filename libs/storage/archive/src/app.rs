//! Apps in one file (`.oapp`): everything a program needs, to start with a double click.
//!
//! The file is an ordinary zip archive, so any tool can make or open one:
//! - `PACKAGE`: name, version, titles, summary and category, as in packages (see `libs/system/pkg`);
//! - `bin/x86_64`, `bin/aarch64`: the program, an ELF file for each processor it runs on;
//!   an app in BASIC has `files/app.bas` instead;
//! - `icon.png` (optional);
//! - `files/…` (optional): what the program reads while it runs.
//!
//! The kernel starts these files itself. Such a file is large and only a part of it is needed, so
//! this reader goes to the parts through [`Source`] and never holds the whole file. Files come
//! from anywhere: every offset and size is checked, and so is the checksum of each part.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

use crate::{Error, Result, crc32, le16, le32};

/// The end of the names of such files, without the dot.
pub const ENDING: &str = "oapp";
/// What the file says about itself.
pub const MANIFEST: &str = "PACKAGE";
pub const ICON: &str = "icon.png";
/// Where the programs are: `bin/<processor>`.
pub const PROGRAMS: &str = "bin/";
/// Where the files for the program are.
pub const FILES: &str = "files/";
/// The program of an app in BASIC, among its files. The system has what runs it, on every processor.
pub const BASIC: &str = "app.bas";
/// How a zip archive begins that is not empty.
pub const MAGIC: [u8; 4] = *b"PK\x03\x04";

/// Largest program, unpacked.
pub const MAX_PROGRAM: u64 = 128 << 20;
const MAX_DIRECTORY: u64 = 4 << 20;
const MAX_PARTS: usize = 20_000;

/// The name of an app file without its ending, or nothing for another file.
pub fn stem(name: &str) -> Option<&str> {
    let (stem, ending) = name.rsplit_once('.')?;
    (ending.eq_ignore_ascii_case(ENDING) && !stem.is_empty()).then_some(stem)
}

/// Where the bytes of a file come from.
pub trait Source {
    fn size(&self) -> u64;
    /// Fills `to` from `offset` on, or returns false.
    fn read(&self, offset: u64, to: &mut [u8]) -> bool;
}

impl Source for [u8] {
    fn size(&self) -> u64 {
        self.len() as u64
    }

    fn read(&self, offset: u64, to: &mut [u8]) -> bool {
        let Some(from) = usize::try_from(offset).ok().and_then(|o| self.get(o..o.checked_add(to.len())?)) else { return false };
        to.copy_from_slice(from);
        true
    }
}

/// Bytes of a file. A size that somebody made up ends in an error and not without memory.
fn get(source: &(impl Source + ?Sized), offset: u64, len: u64) -> Result<Vec<u8>> {
    if offset.checked_add(len).is_none_or(|end| end > source.size()) {
        return Err(Error::Truncated);
    }
    let mut to = zeros(len)?;
    if source.read(offset, &mut to) { Ok(to) } else { Err(Error::Truncated) }
}

fn zeros(len: u64) -> Result<Vec<u8>> {
    let len = usize::try_from(len).map_err(|_| Error::TooLarge)?;
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| Error::TooLarge)?;
    v.resize(len, 0);
    Ok(v)
}

/// A part of an app file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    /// In bytes, unpacked.
    pub size: u64,
    header: u64,
    packed: u64,
    deflated: bool,
    crc: u32,
}

/// The parts of an app file.
#[derive(Clone, Debug)]
pub struct App {
    pub parts: Vec<Part>,
}

impl App {
    /// Reads what is in the file.
    pub fn open(source: &(impl Source + ?Sized)) -> Result<App> {
        const END: u64 = 22;
        let size = source.size();
        if size < END {
            return Err(Error::Truncated);
        }
        // The end of the directory stands before a comment of any length.
        let tail_len = size.min(END + 0xffff);
        let tail = get(source, size - tail_len, tail_len)?;
        let at = (0..=tail.len() - END as usize)
            .rev()
            .find(|at| tail[*at..].starts_with(b"PK\x05\x06") && le16(&tail, at + 20).is_ok_and(|c| at + END as usize + c as usize == tail.len()))
            .ok_or(Error::UnknownFormat)?;
        let (count, len, start) = (le16(&tail, at + 10)?, le32(&tail, at + 12)?, le32(&tail, at + 16)?);
        if count == u16::MAX || start == u32::MAX {
            return Err(Error::Unsupported("archives over 4 GiB (zip64)"));
        }
        if count as usize > MAX_PARTS || len as u64 > MAX_DIRECTORY {
            return Err(Error::TooLarge);
        }
        let d = get(source, start as u64, len as u64)?;
        let mut parts: Vec<Part> = Vec::new();
        let mut at = 0;
        for _ in 0..count {
            if d.get(at..at + 4) != Some(b"PK\x01\x02") {
                return Err(Error::Truncated);
            }
            let (flags, method, crc) = (le16(&d, at + 8)?, le16(&d, at + 10)?, le32(&d, at + 16)?);
            let (packed, size) = (le32(&d, at + 20)? as u64, le32(&d, at + 24)? as u64);
            let (name, extra, comment) = (le16(&d, at + 28)? as usize, le16(&d, at + 30)? as usize, le16(&d, at + 32)? as usize);
            let header = le32(&d, at + 42)? as u64;
            let name_bytes = d.get(at + 46..at + 46 + name).ok_or(Error::Truncated)?;
            at += 46 + name + extra + comment;
            // Folders say nothing that the names of the files do not.
            if name_bytes.ends_with(b"/") {
                continue;
            }
            if flags & 1 != 0 {
                return Err(Error::Unsupported("encryption"));
            }
            let deflated = match method {
                0 if packed == size => false,
                8 => true,
                _ => return Err(Error::Unsupported("this kind of compression")),
            };
            let name = crate::safe_path(core::str::from_utf8(name_bytes).map_err(|_| Error::Corrupt)?)?;
            if parts.iter().any(|p| p.name == name) {
                return Err(Error::Corrupt);
            }
            parts.push(Part { name, size, header, packed, deflated, crc });
        }
        Ok(App { parts })
    }

    pub fn part(&self, name: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.name == name)
    }

    /// The processors that it runs on.
    pub fn processors(&self) -> impl Iterator<Item = &str> {
        let every: &[&str] = if self.is_basic() { &["x86_64", "aarch64"] } else { &[] };
        self.parts.iter().filter_map(|p| p.name.strip_prefix(PROGRAMS)).chain(every.iter().copied())
    }

    /// Whether its program is [`BASIC`].
    pub fn is_basic(&self) -> bool {
        let is_program = |p: &Part| p.name.strip_prefix(FILES) == Some(BASIC);
        self.parts.iter().any(is_program) && !self.parts.iter().any(|p| p.name.starts_with(PROGRAMS))
    }

    /// The content of a part, which may not be larger than `limit`, packed or not.
    pub fn read(&self, source: &(impl Source + ?Sized), part: &Part, limit: u64) -> Result<Vec<u8>> {
        if part.size.max(part.packed) > limit {
            return Err(Error::TooLarge);
        }
        let header = get(source, part.header, 30)?;
        if header[..4] != MAGIC {
            return Err(Error::Truncated);
        }
        let start = part.header + 30 + le16(&header, 26)? as u64 + le16(&header, 28)? as u64;
        let packed = get(source, start, part.packed)?;
        let data = if part.deflated { unpack(&packed, part.size)? } else { packed };
        if crc32(&data) == part.crc { Ok(data) } else { Err(Error::Checksum) }
    }
}

/// Unpacks to exactly `size` bytes. The state is on the heap: stacks in the kernel are small.
fn unpack(packed: &[u8], size: u64) -> Result<Vec<u8>> {
    let mut out = zeros(size)?;
    let mut state = Box::<DecompressorOxide>::default();
    let (status, _, written) = decompress(&mut state, packed, &mut out, 0, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
    if status == TINFLStatus::Done && written == out.len() { Ok(out) } else { Err(Error::Corrupt) }
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use alloc::vec;

    use super::*;
    use crate::{NewEntry, write_zip};

    fn file(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let items: Vec<_> = parts.iter().map(|(name, data)| NewEntry { name, data, is_dir: false, mtime: 0, mode: 0 }).collect();
        write_zip(&items).unwrap()
    }

    fn sample() -> Vec<u8> {
        file(&[("PACKAGE", b"name: hi"), ("bin/x86_64", &[7; 5000]), ("bin/aarch64", b"\x7fELF"), ("files/levels/1.txt", b"wall")])
    }

    #[test]
    fn every_part_can_be_read() {
        let f = sample();
        let app = App::open(&f[..]).unwrap();
        assert_eq!(app.processors().collect::<Vec<_>>(), ["x86_64", "aarch64"]);
        let read = |n: &str| app.read(&f[..], app.part(n).unwrap(), 1 << 20).unwrap();
        assert_eq!(read("PACKAGE"), b"name: hi");
        assert_eq!(read("bin/x86_64"), [7; 5000]);
        assert_eq!(read("files/levels/1.txt"), b"wall");
        assert_eq!(app.part("icon.png"), None);
        assert_eq!(app.read(&f[..], app.part("bin/x86_64").unwrap(), 4999), Err(Error::TooLarge));
    }

    #[test]
    fn an_app_in_basic_runs_on_every_processor() {
        let of = |parts: &[(&str, &[u8])]| App::open(&file(parts)[..]).unwrap();
        let app = of(&[("PACKAGE", b"name: hi"), ("files/app.bas", b"PRINT 1")]);
        assert!(app.is_basic());
        assert_eq!(app.processors().collect::<Vec<_>>(), ["x86_64", "aarch64"]);
        // A program of its own goes first; a file with that name is only a file then.
        let app = of(&[("bin/aarch64", b"\x7fELF"), ("files/app.bas", b"PRINT 1")]);
        assert!(!app.is_basic());
        assert_eq!(app.processors().collect::<Vec<_>>(), ["aarch64"]);
        assert!(!of(&[("files/a/app.bas", b"")]).is_basic());
    }

    #[test]
    fn a_comment_at_the_end_does_not_matter() {
        let mut f = sample();
        let n = f.len();
        f[n - 2..].copy_from_slice(&5u16.to_le_bytes());
        f.extend_from_slice(b"hello");
        assert_eq!(App::open(&f[..]).unwrap().parts.len(), 4);
    }

    #[test]
    fn damaged_files_end_in_errors() {
        let f = sample();
        // Cut anywhere, and with any byte changed, nothing panics and nothing wrong comes out.
        for n in 0..f.len() {
            assert!(App::open(&f[..n]).is_err());
        }
        for at in 0..f.len() {
            for bit in [1u8, 0x80] {
                let mut bad = f.clone();
                bad[at] ^= bit;
                let Ok(app) = App::open(&bad[..]) else { continue };
                for p in &app.parts {
                    if let Ok(data) = app.read(&bad[..], p, 1 << 20)
                        && p.name == "bin/x86_64"
                    {
                        assert_eq!(data, [7; 5000]);
                    }
                }
            }
        }
    }

    #[test]
    fn sizes_that_are_made_up_do_not_take_the_memory() {
        let mut f = file(&[("bin/x86_64", &[0; 4096])]);
        let app = App::open(&f[..]).unwrap();
        let part = Part { size: u64::MAX / 4, ..app.part("bin/x86_64").unwrap().clone() };
        assert_eq!(app.read(&f[..], &part, u64::MAX), Err(Error::TooLarge));
        // One that says less than what comes out.
        let part = Part { size: 100, ..part };
        assert_eq!(app.read(&f[..], &part, 1 << 20), Err(Error::Corrupt));
        // One that would have far more read than it can hold.
        let part = Part { size: 4096, packed: (1 << 20) + 1, ..part };
        assert_eq!(app.read(&f[..], &part, 1 << 20), Err(Error::TooLarge));
        f.clear();
        assert_eq!(App::open(&f[..]).err(), Some(Error::Truncated));
    }

    #[test]
    fn names_cannot_leave_the_file() {
        let good = file(&[("files/ab/c", b"x")]);
        let find = |f: &[u8], w: &[u8]| f.windows(w.len()).rposition(|x| x == w).unwrap();
        let mut bad = good.clone();
        let at = find(&bad, b"files/ab/c");
        bad[at..at + 10].copy_from_slice(b"files/../c");
        assert!(matches!(App::open(&bad[..]), Err(Error::UnsafePath(_))));
        let twice = file(&[("files/a", b"x"), ("files/b", b"y")]);
        let mut bad = twice.clone();
        let at = find(&bad, b"files/b");
        bad[at + 6] = b'a';
        assert_eq!(App::open(&bad[..]).err(), Some(Error::Corrupt));
    }

    #[test]
    fn names_of_app_files() {
        assert_eq!(stem("Paint.oapp"), Some("Paint"));
        assert_eq!(stem("my.game.OAPP"), Some("my.game"));
        for no in ["oapp", ".oapp", "a.zip", "a.oapp.txt", ""] {
            assert_eq!(stem(no), None, "{no}");
        }
        let many: Vec<(alloc::string::String, Vec<u8>)> = (0..300).map(|i| (format!("files/{i}"), vec![i as u8; i])).collect();
        let parts: Vec<(&str, &[u8])> = many.iter().map(|(n, d)| (n.as_str(), &d[..])).collect();
        assert_eq!(App::open(&file(&parts)[..]).unwrap().parts.len(), 300);
    }
}
