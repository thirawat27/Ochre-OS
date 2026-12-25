//! AVI files, also those of more than one part.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};

use super::{Codec, Entry, Info, Kind, Listed, Reader, Track, Wrong, name_of, part};

/// No list with descriptions is larger.
const MOST_HEAD: u64 = 1 << 20;

fn u16_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]).into())
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The chunks in a list, each with its name.
fn chunks(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let (head, rest) = b.split_at_checked(8)?;
        let size = (u32_at(head, 4) as usize).min(rest.len());
        b = rest.get(size + size % 2..).unwrap_or_default();
        Some((&head[..4], &rest[..size]))
    })
}

struct Stream {
    track: Track,
    is_sound: bool,
    /// Seconds in a step of its clock.
    step: f64,
    /// Bytes in a step, or 0 if every chunk is one.
    size: u32,
}

fn stream(list: &[u8]) -> Option<Stream> {
    let find = |n: &[u8]| chunks(list).find(|c| c.0 == n).map(|c| c.1);
    let (head, form) = (find(b"strh")?, find(b"strf")?);
    let step = f64::from(u32_at(head, 20)) / f64::from(u32_at(head, 24).max(1));
    match head.get(..4)? {
        b"vids" => {
            let name = form.get(16..20)?;
            let known = match name.to_ascii_uppercase().as_slice() {
                b"MJPG" | b"JPEG" | b"AVRN" => Ok(Codec::Jpeg),
                b"H264" | b"AVC1" | b"X264" => Ok(Codec::H264),
                b"VP80" => Ok(Codec::Vp8),
                b"VP90" => Ok(Codec::Vp9),
                b"AV01" => Ok(Codec::Av1),
                b"MPG1" => Ok(Codec::Mpeg1),
                _ => Err(name_of(name)),
            };
            let mut t = Track::new(known);
            (t.width, t.height) = (u32_at(form, 4), (u32_at(form, 8) as i32).unsigned_abs());
            // H.264 has start codes here, so its own head is of no use.
            Some(Stream { track: t, is_sound: false, step: if step > 0.0 { step } else { 1.0 / 25.0 }, size: 0 })
        }
        b"auds" => {
            let mut t = Track::new(match u16_at(form, 0) {
                // The second is that with the longer description.
                1 | 0xfffe if u16_at(form, 14) <= 32 => Ok(Codec::Pcm),
                0x50 => Ok(Codec::Mp2),
                0x55 => Ok(Codec::Mp3),
                0xff | 0x1600 => Ok(Codec::Aac),
                0x2000 => Err("AC-3".into()),
                0x2001 => Err("DTS".into()),
                n => Err(format!("0x{n:x}")),
            });
            (t.channels, t.rate, t.bits) = (u16_at(form, 2), u32_at(form, 4), u16_at(form, 14));
            t.head = form.get(18..).unwrap_or_default().to_vec();
            let bytes = f64::from(u32_at(form, 8).max(1));
            let size = u32_at(head, 44);
            // A stream of bytes goes by their number in a second.
            Some(if size > 0 { Stream { track: t, is_sound: true, step: 1.0 / bytes, size: 1 } } else { Stream { track: t, is_sound: true, step, size } })
        }
        _ => None,
    }
}

/// Where the pieces of one stream are.
struct Walk {
    name: [u8; 2],
    step: f64,
    size: u32,
    /// Steps so far.
    steps: u64,
    all_are_keys: bool,
    found: Vec<Entry>,
}

impl Walk {
    fn add(&mut self, id: &[u8], at: u64, size: u64, key: Option<bool>) {
        // `00db`, `00dc` and `01wb`; `00pc` is a change of colours.
        if id[..2] != self.name || !matches!(&id[2..4], b"db" | b"dc" | b"wb") {
            return;
        }
        let key = self.all_are_keys || key.unwrap_or(self.found.is_empty());
        let time = self.steps as f64 * self.step;
        self.steps += if self.size == 0 { 1 } else { size };
        // An empty one: the picture before it stays.
        if size > 0 {
            self.found.push(Entry { time, at, size, key });
        }
    }

    /// Goes through the chunks between two places.
    fn walk(&mut self, f: &mut BufReader<File>, mut at: u64, end: u64) -> Result<(), Wrong> {
        while at + 8 <= end {
            let from = f.stream_position()?;
            f.seek_relative(at as i64 - from as i64)?;
            let mut head = [0; 12];
            if f.read_exact(&mut head[..8]).is_err() {
                break;
            }
            let size = u64::from(u32_at(&head, 4));
            // Some have lists of chunks that belong together.
            if &head[..4] == b"LIST" {
                at += 12;
                continue;
            }
            self.add(&head[..4], at + 8, size, None);
            at += 8 + size + size % 2;
        }
        Ok(())
    }
}

pub fn open(file: File, kind: Kind) -> Result<(Info, Box<dyn Reader>), Wrong> {
    let end = file.metadata()?.len();
    let mut f = BufReader::new(file);
    let mut streams: Vec<Option<Stream>> = Vec::new();
    let mut movies = Vec::new();
    let mut index = Vec::new();
    let mut at = 0;
    // The parts of the file, one after the other.
    while at + 12 <= end {
        let head = part(&mut f, at, 12)?;
        let size = u64::from(u32_at(&head, 4));
        match (&head[..4], &head[8..12]) {
            // Its chunks are looked at next.
            (b"RIFF", _) => {
                at += 12;
                continue;
            }
            (b"LIST", b"hdrl") => {
                let all = part(&mut f, at + 12, size.saturating_sub(4).min(MOST_HEAD).min(end - at - 12))?;
                let lists = chunks(&all).filter(|c| c.0 == b"LIST");
                streams = lists.filter_map(|c| c.1.strip_prefix(b"strl")).map(stream).collect();
            }
            // A file that was not closed says 0.
            (b"LIST", b"movi") => movies.push((at + 8, if size == 0 { end } else { (at + 8 + size).min(end) })),
            (b"idx1", _) if index.is_empty() => index = part(&mut f, at + 8, size.min(end - at - 8))?,
            _ => {}
        }
        at = if &head[..4] == b"LIST" && &head[8..12] == b"movi" && size == 0 { end } else { at + 8 + size + size % 2 };
    }
    let first = |sound: bool| streams.iter().enumerate().find_map(|(i, s)| s.as_ref().filter(|s| s.is_sound == sound).map(|s| (i, s)));
    let mut long = 0.0f64;
    let mut list = Vec::new();
    for (sound, of) in [(false, Kind::Pictures), (true, Kind::Sound)] {
        let Some((i, s)) = first(sound) else { continue };
        let name = [b'0' + (i / 10 % 10) as u8, b'0' + (i % 10) as u8];
        let all_are_keys = sound || s.track.codec == Ok(Codec::Jpeg);
        let mut w = Walk { name, step: s.step, size: s.size, steps: 0, all_are_keys, found: Vec::new() };
        let mut rest = &movies[..];
        if let (false, Some((movie, more))) = (index.is_empty(), movies.split_first()) {
            // Places count from the list, or from the start of the file.
            let base = if u64::from(u32_at(&index, 8)) >= movie.0 { 0 } else { movie.0 };
            for e in index.as_chunks::<16>().0 {
                w.add(&e[..4], base + u64::from(u32_at(e, 8)) + 8, u32_at(e, 12).into(), Some(u32_at(e, 4) & 0x10 != 0));
            }
            rest = more;
        }
        for (a, b) in rest {
            w.walk(&mut f, a + 4, *b)?;
        }
        long = long.max(w.steps as f64 * s.step);
        if of == kind {
            list = w.found;
        }
    }
    let info = Info { seconds: long, pictures: first(false).map(|s| s.1.track.clone()), sound: first(true).map(|s| s.1.track.clone()) };
    f.seek(SeekFrom::Start(0))?;
    Ok((info, Box::new(Listed { file: f, all: list, next: 0 })))
}
