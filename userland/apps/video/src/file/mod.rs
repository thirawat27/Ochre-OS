//! Files with moving pictures: what is in them, and their tracks piece by piece.
//!
//! Every reader has the file for itself and gives the pieces of one track, so the pictures and the
//! sound never wait for each other.

mod avi;
mod gifs;
mod mkv;
mod mp4;
mod mpeg;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// No piece of a file that can be played is larger.
const MOST_BYTES: u64 = 64 << 20;

/// Why a file cannot be played.
#[derive(Clone, Debug, PartialEq)]
pub enum Wrong {
    Io(String),
    /// Not a film, or none that is known.
    Unknown,
    Damaged,
    /// There is sound at most.
    NoPictures,
    /// Pictures of a kind that cannot be read, with its name.
    Pictures(String),
    TooLarge,
}

impl From<std::io::Error> for Wrong {
    fn from(e: std::io::Error) -> Self {
        // A file that ends too early is damaged, the disk is not.
        if e.kind() == std::io::ErrorKind::UnexpectedEof { Self::Damaged } else { Self::Io(e.to_string()) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// With the size of the numbers before the parts of a picture, or start codes if there is none.
    H264,
    Vp8,
    Vp9,
    Av1,
    Mpeg1,
    Jpeg,
    /// Pixels as they are.
    Rgba,
    Aac,
    Mp3,
    Mp2,
    Vorbis,
    Opus,
    Flac,
    /// Whole numbers, the low byte first.
    Pcm,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// The name of the kind if it is none of the above.
    pub codec: Result<Codec, String>,
    /// What the decoder has to know before the first piece.
    pub head: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
}

impl Track {
    fn new(codec: Result<Codec, String>) -> Self {
        Self { codec, head: Vec::new(), width: 0, height: 0, rate: 0, channels: 0, bits: 0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// 0 if the file does not say.
    pub seconds: f64,
    pub pictures: Option<Track>,
    pub sound: Option<Track>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pictures,
    Sound,
}

/// A piece of a track: one picture, or a bit of sound.
#[derive(Debug, PartialEq)]
pub struct Piece {
    /// When it is shown or heard, in seconds.
    pub time: f64,
    /// It needs none of those before it.
    pub key: bool,
    pub data: Vec<u8>,
}

pub trait Reader: Send {
    /// The next piece, or nothing at the end.
    fn next(&mut self) -> Result<Option<Piece>, Wrong>;
    /// Goes to the last piece at or before a time that needs none of those before it.
    fn seek(&mut self, time: f64) -> Result<(), Wrong>;
}

/// Opens a file for one of its tracks. If there is no such track, the reader gives nothing.
pub fn open(path: &str, kind: Kind) -> Result<(Info, Box<dyn Reader>), Wrong> {
    let mut f = File::open(path)?;
    let mut first = [0; 16];
    let n = f.read(&mut first)?;
    f.seek(SeekFrom::Start(0))?;
    let size = f.metadata()?.len();
    let first = &first[..n];
    if first.starts_with(b"RIFF") && first.get(8..12) == Some(b"AVI ") {
        return avi::open(f, kind);
    }
    if first.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return mkv::open(f, kind);
    }
    if first.starts_with(b"GIF8") {
        return gifs::open(f, kind);
    }
    if first.starts_with(&[0, 0, 1, 0xba]) || first.starts_with(&[0, 0, 1, 0xb3]) {
        return mpeg::open(f, size, kind);
    }
    if first.get(4..8).is_some_and(|b| matches!(b, b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip")) {
        return mp4::open(f, size, kind);
    }
    Err(Wrong::Unknown)
}

/// Reads a part of a file, however large it says that it is.
fn part(f: &mut (impl Read + Seek), at: u64, size: u64) -> Result<Vec<u8>, Wrong> {
    if size > MOST_BYTES {
        return Err(Wrong::Damaged);
    }
    f.seek(SeekFrom::Start(at))?;
    let mut data = Vec::new();
    // The room grows with what is there.
    f.take(size).read_to_end(&mut data)?;
    if data.len() as u64 == size { Ok(data) } else { Err(Wrong::Damaged) }
}

/// A piece in the list of a file that has one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Entry {
    time: f64,
    at: u64,
    size: u64,
    key: bool,
}

/// Reads the pieces of a list in its order.
struct Listed<F> {
    file: F,
    all: Vec<Entry>,
    next: usize,
}

impl<F: Read + Seek + Send> Reader for Listed<F> {
    fn next(&mut self) -> Result<Option<Piece>, Wrong> {
        let Some(e) = self.all.get(self.next).copied() else { return Ok(None) };
        self.next += 1;
        let data = part(&mut self.file, e.at, e.size)?;
        Ok(Some(Piece { time: e.time, key: e.key, data }))
    }

    fn seek(&mut self, time: f64) -> Result<(), Wrong> {
        self.next = self.all.iter().rposition(|e| e.key && e.time <= time + 1e-6).unwrap_or(0);
        Ok(())
    }
}

/// The name of a kind from the four letters in a file.
fn name_of(letters: &[u8]) -> String {
    match letters.to_ascii_uppercase().as_slice() {
        b"HEVC" | b"HVC1" | b"HEV1" | b"H265" => "H.265 (HEVC)".into(),
        b"DIVX" | b"DX50" | b"XVID" | b"FMP4" | b"MP4V" | b"DIV3" | b"MP42" | b"MP43" => "MPEG-4 (DivX, Xvid)".into(),
        b"MPG2" | b"MPEG" => "MPEG-2".into(),
        b"WMV1" | b"WMV2" | b"WMV3" | b"WVC1" => "Windows Media".into(),
        other => String::from_utf8_lossy(other).chars().map(|c| if c.is_ascii_graphic() { c } else { '?' }).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_goes_back_to_a_whole_picture() {
        let all = (0..10u8).map(|i| Entry { time: f64::from(i), at: i.into(), size: 1, key: i % 4 == 0 }).collect();
        let mut l = Listed { file: std::io::Cursor::new((0..9u8).collect::<Vec<_>>()), all, next: 0 };
        let mut after = |t: f64| {
            l.seek(t).unwrap();
            l.next().unwrap().unwrap().data[0]
        };
        assert_eq!([after(7.9), after(8.0), after(3.0), after(-1.0), after(99.0)], [4, 8, 0, 0, 8]);
        // The file ends before the last one.
        assert_eq!(l.next(), Err(Wrong::Damaged));
        assert_eq!(l.next(), Ok(None));
    }

    #[test]
    fn a_huge_size_takes_no_memory() {
        let mut f = std::io::Cursor::new(vec![0; 10]);
        assert_eq!(part(&mut f, 0, u64::MAX), Err(Wrong::Damaged));
        assert_eq!(part(&mut f, 0, MOST_BYTES), Err(Wrong::Damaged));
        assert_eq!(part(&mut f, 4, 6), Ok(vec![0; 6]));
    }
}
