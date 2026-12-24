//! Reads and writes the files of Notepad.

use std::time::SystemTime;

use alovira::tr;

use crate::buffer::Buffer;
use crate::format::{self, Encoding, LineEnd};

/// Larger files are not for a text editor.
pub const MOST: u64 = 128 << 20;

/// What tells whether a file was written again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp(u64, Option<SystemTime>);

impl Stamp {
    pub fn of(path: &str) -> Option<Self> {
        std::fs::metadata(path).ok().map(|m| Self(m.len(), m.modified().ok()))
    }
}

pub struct File {
    pub buffer: Buffer,
    pub encoding: Encoding,
    pub end: LineEnd,
    pub stamp: Option<Stamp>,
}

impl File {
    /// Reads a file, or tells why that does not work.
    pub fn read(path: &str) -> Result<Self, String> {
        let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
        if m.is_dir() {
            return Err(tr("This is a folder.").into());
        }
        if m.len() > MOST {
            return Err(format!("{} {}. {}", tr("The file is larger than"), crate::limit(), tr("Hex Viewer can show it.")));
        }
        let stamp = Stamp::of(path);
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let (text, encoding, end) = format::read(&bytes);
        Ok(Self { buffer: Buffer::new(&text), encoding, end, stamp })
    }
}

/// Why a file was not written.
pub enum Wrong {
    /// The encoding does not have this letter.
    Letter(char),
    Disk(String),
}

pub fn write(path: &str, b: &Buffer, encoding: Encoding, end: LineEnd) -> Result<Option<Stamp>, Wrong> {
    let bytes = format::write(&b.text("\n"), encoding, end).map_err(Wrong::Letter)?;
    std::fs::write(path, bytes).map_err(|e| Wrong::Disk(e.to_string()))?;
    Ok(Stamp::of(path))
}
