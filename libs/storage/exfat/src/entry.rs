//! Directory entries: a file is a set of them (section 7.4 of the
//! specification), one `File`, one `Stream Extension` and up to 17 `File
//! Name`, and perhaps some of other systems.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{Error, Meta, checksum16, rd16, rd32, rd64};

/// Size of an entry.
pub const SIZE: usize = 32;
/// Set in the type of every entry in use.
pub const IN_USE: u8 = 0x80;
/// Types of entries, with `IN_USE`.
pub const BITMAP: u8 = 0x81;
pub const UPCASE: u8 = 0x82;
pub const LABEL: u8 = 0x83;
pub const FILE: u8 = 0x85;
pub const STREAM: u8 = 0xC0;
pub const NAME: u8 = 0xC1;
/// Set in the types of entries that belong to the one before.
const SECONDARY: u8 = 0x40;
/// Set in the types of entries that may be ignored when they are not known.
const BENIGN: u8 = 0x20;

const ATTR_READ_ONLY: u16 = 0x01;
const ATTR_DIR: u16 = 0x10;
const ATTR_ARCHIVE: u16 = 0x20;

/// UTF-16 units in a name entry, and in the longest name.
const NAME_UNITS: usize = 15;
const MAX_NAME: usize = 255;

/// Flags of a stream: it may have clusters, and they are in one piece without
/// a chain in the FAT.
const ALLOCATION: u8 = 1;
const NO_CHAIN: u8 = 2;

/// Where the contents of a file or directory are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stream {
    /// First cluster, 0 if there is none.
    pub first: u32,
    /// The clusters follow each other and have no chain in the FAT.
    pub contiguous: bool,
    /// Size in bytes. The clusters for it are all there.
    pub len: u64,
    /// Up to here something was written; the rest reads as zeros.
    pub valid: u64,
}

impl Stream {
    /// From a stream entry, or another secondary one with clusters.
    fn of(e: &[u8]) -> Stream {
        let len = rd64(e, 24);
        Stream { first: rd32(e, 20), contiguous: e[1] & NO_CHAIN != 0, len, valid: if e[0] == STREAM { rd64(e, 8).min(len) } else { len } }
    }
}

/// The entries of one file or directory.
#[derive(Clone)]
pub struct Set(pub Vec<u8>);

impl Set {
    /// A new file or directory.
    pub fn new(name: &[u16], hash: u16, dir: bool, stream: Stream, (date, tenth): (u32, u8)) -> Set {
        let mut set = Set(alloc::vec![0; 2 * SIZE]);
        set.0[0] = FILE;
        set.0[4..6].copy_from_slice(&if dir { ATTR_DIR } else { ATTR_ARCHIVE }.to_le_bytes());
        for at in [8, 12, 16] {
            set.0[at..at + 4].copy_from_slice(&date.to_le_bytes());
        }
        set.0[20] = tenth;
        set.0[21] = tenth;
        // The times are in UTC, and say so.
        set.0[22..25].fill(0x80);
        set.0[SIZE] = STREAM;
        set.set_stream(stream);
        set.set_name(name, hash);
        set
    }

    pub fn entries(&self) -> u32 {
        (self.0.len() / SIZE) as u32
    }

    pub fn sum(&self) -> u16 {
        checksum16(self.0.iter().enumerate().filter(|(i, _)| !(2..4).contains(i)).map(|(_, b)| *b))
    }

    /// Writes the number of entries and the checksum after a change.
    pub fn seal(&mut self) {
        self.0[1] = (self.entries() - 1) as u8;
        let sum = self.sum();
        self.0[2..4].copy_from_slice(&sum.to_le_bytes());
    }

    fn name_entries(&self) -> usize {
        usize::from(self.0[SIZE + 3]).div_ceil(NAME_UNITS)
    }

    /// Whether these entries, whose checksum is right, make a file that this
    /// library knows all critical entries of.
    pub fn is_file(&self) -> bool {
        let names = if self.0.len() >= 3 * SIZE { self.name_entries() } else { 0 };
        names > 0
            && self.0[SIZE] == STREAM
            && self.0.as_chunks::<SIZE>().0.iter().skip(2).enumerate().all(|(i, e)| if i < names { e[0] == NAME } else { e[0] & BENIGN != 0 })
            && self.0.len() >= (2 + names) * SIZE
    }

    pub fn is_dir(&self) -> bool {
        rd16(&self.0, 4) & ATTR_DIR != 0
    }

    pub fn stream(&self) -> Stream {
        Stream::of(&self.0[SIZE..2 * SIZE])
    }

    pub fn set_stream(&mut self, s: Stream) {
        let e = &mut self.0[SIZE..2 * SIZE];
        e[1] = ALLOCATION | if s.contiguous && s.first != 0 { NO_CHAIN } else { 0 };
        e[8..16].copy_from_slice(&s.valid.to_le_bytes());
        e[20..24].copy_from_slice(&s.first.to_le_bytes());
        e[24..32].copy_from_slice(&s.len.to_le_bytes());
    }

    /// The clusters of entries of other systems.
    pub fn others(&self) -> impl Iterator<Item = Stream> + '_ {
        others(self.0.get((2 + self.name_entries()) * SIZE..).unwrap_or_default())
    }

    pub fn hash(&self) -> u16 {
        rd16(&self.0, SIZE + 4)
    }

    pub fn units(&self) -> impl Iterator<Item = u16> + '_ {
        let all = self.0.as_chunks::<SIZE>().0.iter().skip(2).flat_map(|e| (0..NAME_UNITS).map(move |i| rd16(e, 2 + 2 * i)));
        all.take(self.0[SIZE + 3].into())
    }

    pub fn name(&self) -> String {
        char::decode_utf16(self.units()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
    }

    /// Gives it another name; entries of other systems stay.
    pub fn set_name(&mut self, name: &[u16], hash: u16) {
        let others = self.0.get((2 + self.name_entries()) * SIZE..).unwrap_or_default().to_vec();
        self.0.truncate(2 * SIZE);
        self.0[SIZE + 3] = name.len() as u8;
        self.0[SIZE + 4..SIZE + 6].copy_from_slice(&hash.to_le_bytes());
        for part in name.chunks(NAME_UNITS) {
            let mut e = [0; SIZE];
            e[0] = NAME;
            for (to, u) in e[2..].as_chunks_mut::<2>().0.iter_mut().zip(part) {
                to.copy_from_slice(&u.to_le_bytes());
            }
            self.0.extend_from_slice(&e);
        }
        self.0.extend_from_slice(&others);
    }

    pub fn meta(&self) -> Meta {
        let time = rd32(&self.0, 12);
        let local = fat::time::from_fat((time >> 16) as u16, time as u16) as i64;
        // Quarters of an hour between UTC and the time in the entry, 7 bits with a sign.
        let zone = self.0[23];
        let ahead = if zone & 0x80 != 0 { i64::from((zone << 1) as i8 >> 1) * 900 } else { 0 };
        let is_dir = self.is_dir();
        Meta {
            size: if is_dir { 0 } else { self.stream().len },
            is_dir,
            mtime: if local == 0 { 0 } else { (local - ahead).max(0) as u64 },
            read_only: rd16(&self.0, 4) & ATTR_READ_ONLY != 0,
        }
    }

    /// The time of the last change, which is one of access too.
    pub fn set_modified(&mut self, (date, tenth): (u32, u8)) {
        for at in [12, 16] {
            self.0[at..at + 4].copy_from_slice(&date.to_le_bytes());
        }
        self.0[21] = tenth;
        self.0[23..25].fill(0x80);
    }

    pub fn set_archive(&mut self) {
        self.0[4] |= ATTR_ARCHIVE as u8;
    }
}

/// The clusters that entries this library does not know may have.
pub fn others(entries: &[u8]) -> impl Iterator<Item = Stream> + '_ {
    entries
        .as_chunks::<SIZE>()
        .0
        .iter()
        .filter(|e| e[0] & SECONDARY != 0 && e[1] & ALLOCATION != 0)
        .map(|e| Stream::of(&e[..]))
        .filter(|s| s.first != 0 && s.len != 0)
}

/// Entries that are no longer in use.
pub fn unused(entries: &[u8]) -> Vec<u8> {
    let mut gone = entries.to_vec();
    gone.iter_mut().step_by(SIZE).for_each(|kind| *kind &= !IN_USE);
    gone
}

pub fn is_secondary(kind: u8) -> bool {
    kind & (IN_USE | SECONDARY) == IN_USE | SECONDARY
}

pub fn is_benign(kind: u8) -> bool {
    kind & BENIGN != 0
}

/// Date and time as in an entry, and hundredths of a second.
pub fn time(unix: u64) -> (u32, u8) {
    let t = fat::time::to_fat(unix);
    (u32::from(t.date) << 16 | u32::from(t.time), t.tenth)
}

/// A name for the volume, or an error if exFAT cannot keep it.
pub fn units(name: &str) -> Result<Vec<u16>, Error> {
    let bad = |c: char| c < ' ' || "\"*/:<>?\\|".contains(c);
    let units: Vec<u16> = name.encode_utf16().collect();
    if units.is_empty() || units.len() > MAX_NAME || matches!(name, "." | "..") || name.chars().any(bad) {
        return Err(Error::InvalidName);
    }
    Ok(units)
}
