//! MPEG-1 files: packs of pictures and sound, or only pictures.

use std::fs::File;
use std::io::{BufReader, ErrorKind, Read, Seek, SeekFrom};

use super::{Codec, Info, Kind, Piece, Reader, Track, Wrong};

const SEQUENCE: u8 = 0xb3;
const GROUP: u8 = 0xb8;
/// So much is read at once if there are only pictures.
const BLOCK: usize = 64 << 10;
/// So much of the end is looked at for the last time.
const TAIL: u64 = 1 << 20;
/// Whole pictures are not further apart than this, in seconds.
const BACK: f64 = 1.5;

struct Packet {
    stream: u8,
    time: Option<f64>,
    data: Vec<u8>,
}

struct Packs {
    file: BufReader<File>,
    /// There are only pictures, without packs.
    plain: bool,
}

/// The time in the five bytes of a packet.
fn stamp(b: &[u8]) -> f64 {
    let n = u64::from(b[0] >> 1 & 7) << 30 | u64::from(b[1]) << 22 | u64::from(b[2] >> 1) << 15 | u64::from(b[3]) << 7 | u64::from(b[4] >> 1);
    n as f64 / 90_000.0
}

/// Takes the head from what is in a packet.
fn open_packet(stream: u8, data: Vec<u8>) -> Option<Packet> {
    let mut at = data.iter().position(|b| *b != 0xff)?;
    let first = data[at];
    if first & 0xc0 == 0x80 {
        // That of MPEG-2 says how long it is.
        let long = usize::from(*data.get(at + 2)?);
        let time = (data.get(at + 1)? & 0x80 != 0).then(|| data.get(at + 3..at + 8).map(stamp)).flatten();
        return Some(Packet { stream, time, data: data.get(at + 3 + long..)?.to_vec() });
    }
    if first & 0xc0 == 0x40 {
        at += 2;
    }
    let (time, long) = match data.get(at)? >> 4 {
        2 => (data.get(at..at + 5).map(stamp), 5),
        3 => (data.get(at..at + 5).map(stamp), 10),
        _ => (None, 1),
    };
    Some(Packet { stream, time, data: data.get(at + long..)?.to_vec() })
}

impl Packs {
    /// The next packet of pictures or sound.
    fn next(&mut self) -> Result<Option<Packet>, Wrong> {
        if self.plain {
            let mut data = Vec::new();
            (&mut self.file).take(BLOCK as u64).read_to_end(&mut data)?;
            return Ok((!data.is_empty()).then_some(Packet { stream: 0xe0, time: None, data }));
        }
        let mut last = [0xff; 4];
        loop {
            let mut b = [0];
            match self.file.read_exact(&mut b) {
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok(None),
                r => r?,
            }
            last = [last[1], last[2], last[3], b[0]];
            if last[..3] != [0, 0, 1] || !matches!(last[3], 0xbb..=0xef) {
                continue;
            }
            let mut size = [0; 2];
            if self.file.read_exact(&mut size).is_err() {
                return Ok(None);
            }
            let size = u16::from_be_bytes(size);
            let mut data = Vec::new();
            (&mut self.file).take(size.into()).read_to_end(&mut data)?;
            if matches!(last[3], 0xc0..=0xef)
                && let Some(p) = open_packet(last[3], data)
            {
                return Ok(Some(p));
            }
            last = [0xff; 4];
        }
    }

    fn go(&mut self, at: u64) -> Result<(), Wrong> {
        self.file.seek(SeekFrom::Start(at))?;
        Ok(())
    }

    /// The first time of a stream from here on.
    fn time(&mut self, stream: u8) -> Result<Option<f64>, Wrong> {
        while let Some(p) = self.next()? {
            if p.stream == stream && p.time.is_some() {
                return Ok(p.time);
            }
        }
        Ok(None)
    }
}

/// Where a start code is.
fn code(data: &[u8], wanted: &[u8]) -> Option<usize> {
    data.windows(4).position(|w| w[..3] == [0, 0, 1] && wanted.contains(&w[3]))
}

struct Mpeg {
    packs: Packs,
    size: u64,
    stream: Option<u8>,
    /// The time of the first picture.
    start: f64,
    /// Seconds in the whole file.
    long: f64,
    /// The description of the pictures. It may be there only once.
    head: Vec<u8>,
    /// After a jump nothing is of use until a group of pictures starts.
    lost: bool,
    time: f64,
}

impl Reader for Mpeg {
    fn next(&mut self) -> Result<Option<Piece>, Wrong> {
        let Some(stream) = self.stream else { return Ok(None) };
        // The end of the last packet, in case a start code lies across.
        let mut before: Vec<u8> = Vec::new();
        while let Some(p) = self.packs.next()? {
            if p.stream != stream {
                continue;
            }
            if let Some(t) = p.time {
                self.time = t - self.start;
            }
            let mut data = p.data;
            if self.lost {
                data = [before, data].concat();
                let Some(at) = code(&data, &[SEQUENCE, GROUP]) else {
                    before = data.split_off(data.len().saturating_sub(3));
                    continue;
                };
                data = [&self.head, &data[at..]].concat();
                self.lost = false;
                return Ok(Some(Piece { time: self.time, key: true, data }));
            }
            return Ok(Some(Piece { time: self.time, key: stream < 0xe0, data }));
        }
        Ok(None)
    }

    fn seek(&mut self, time: f64) -> Result<(), Wrong> {
        self.lost = self.stream.is_some_and(|s| s >= 0xe0);
        if self.packs.plain {
            // Nothing in such a file says when, so its parts are taken for equally long.
            let part = if self.long > 0.0 { ((time - BACK) / self.long).clamp(0.0, 1.0) } else { 0.0 };
            self.time = part * self.long;
            return self.packs.go((part * self.size as f64) as u64);
        }
        let Some(stream) = self.stream else { return Ok(()) };
        let wanted = time + self.start - if self.lost { BACK } else { 0.0 };
        let (mut low, mut high) = (0, self.size);
        while high - low > BLOCK as u64 {
            let middle = low + (high - low) / 2;
            self.packs.go(middle)?;
            if self.packs.time(stream)?.is_some_and(|t| t <= wanted) { low = middle } else { high = middle }
        }
        self.packs.go(low)
    }
}

/// What the head of a sound packet says: the kind, the rate and the channels.
fn sound(data: &[u8]) -> Option<Track> {
    let h = data.windows(4).find(|h| h[0] == 0xff && h[1] & 0xe0 == 0xe0 && h[1] & 6 != 0 && h[2] >> 2 & 3 != 3)?;
    let mut t = Track::new(match h[1] >> 1 & 3 {
        1 => Ok(Codec::Mp3),
        2 => Ok(Codec::Mp2),
        _ => Err("MP1".into()),
    });
    t.rate = [44100, 48000, 32000][usize::from(h[2] >> 2 & 3)] >> u32::from(h[1] & 8 == 0);
    t.channels = if h[3] >> 6 == 3 { 1 } else { 2 };
    Some(t)
}

pub fn open(file: File, size: u64, kind: Kind) -> Result<(Info, Box<dyn Reader>), Wrong> {
    let mut packs = Packs { file: BufReader::with_capacity(BLOCK, file), plain: false };
    let mut first = [0; 4];
    packs.file.read_exact(&mut first)?;
    packs.plain = first[3] == SEQUENCE;
    packs.go(0)?;
    let (mut pictures, mut heard) = (None, None);
    let mut start = None;
    let mut head = Vec::new();
    let mut seen: Vec<u8> = Vec::new();
    // Both kinds are at the start of a file, if they are there.
    for _ in 0..400 {
        let Some(p) = packs.next()? else { break };
        if p.stream >= 0xe0 && pictures.is_none_or(|s| s == p.stream) {
            pictures = Some(p.stream);
            start = start.or(p.time);
            if head.is_empty() {
                seen.extend(&p.data);
                if let Some(at) = code(&seen, &[SEQUENCE])
                    && let Some(long) = code(&seen[at + 4..], &[0, 0xb2, 0xb5, GROUP])
                {
                    head = seen[at..at + 4 + long].to_vec();
                    // Only MPEG-2 has something else after it.
                    if seen.get(at + 4 + long + 3) == Some(&0xb5) {
                        return Err(Wrong::Pictures("MPEG-2".into()));
                    }
                }
            }
        } else if p.stream < 0xe0 && heard.is_none() {
            heard = sound(&p.data).map(|t| (p.stream, t));
        }
        if !head.is_empty() && heard.is_some() {
            break;
        }
    }
    if pictures.is_some() && head.len() < 12 {
        return Err(Wrong::Damaged);
    }
    let start = start.unwrap_or(0.0);
    let mut long = 0.0;
    if packs.plain {
        // The rate in the head, in steps of 400 bits a second. All ones: it is not known.
        let rate = u32::from_be_bytes([0, head[8], head[9], head[10]]) >> 6;
        if rate != 0x3ffff {
            long = size as f64 * 8.0 / (f64::from(rate.max(1)) * 400.0);
        }
    } else {
        packs.go(size.saturating_sub(TAIL))?;
        while let Some(p) = packs.next()? {
            long = f64::max(long, p.time.unwrap_or(start) - start);
        }
    }
    packs.go(0)?;
    let picture = pictures.map(|_| {
        let mut t = Track::new(Ok(Codec::Mpeg1));
        (t.width, t.height) = (u32::from(head[4]) << 4 | u32::from(head[5]) >> 4, u32::from(head[5] & 15) << 8 | u32::from(head[6]));
        t
    });
    let info = Info { seconds: long, pictures: picture, sound: heard.as_ref().map(|h| h.1.clone()) };
    let stream = if kind == Kind::Pictures { pictures } else { heard.map(|h| h.0) };
    Ok((info, Box::new(Mpeg { packs, size, stream, start, long, head, lost: false, time: 0.0 })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_of_both_kinds_are_opened() {
        // 90000 steps are a second.
        let time = [0x21, 0, 0x05, 0xbf, 0x21];
        assert_eq!(stamp(&time), 1.0);
        let old = [&[0xff, 0xff, 0x60, 0x20][..], &time, &[7, 8]].concat();
        let p = open_packet(0xe0, old).unwrap();
        assert_eq!((p.time, p.data), (Some(1.0), vec![7, 8]));
        let new = [&[0x80, 0x80, 7][..], &time, &[0xff, 0xff, 9]].concat();
        let p = open_packet(0xe0, new).unwrap();
        assert_eq!((p.time, p.data), (Some(1.0), vec![9]));
        let none = open_packet(0xc0, vec![0x0f, 5]).unwrap();
        assert_eq!((none.time, none.data), (None, vec![5]));
        assert!(open_packet(0xc0, vec![0x80, 0x80, 200, 1]).is_none());
    }
}
