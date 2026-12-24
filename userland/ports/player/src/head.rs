//! What Symphonia reads over in the heads of files: where the sound of an MP4 file starts and
//! ends, and the title of a Matroska file.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;

/// More parts than this in one place are not looked at.
const MOST_PARTS: usize = 4096;

fn read(file: &mut File, at: u64, most: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    file.seek(SeekFrom::Start(at)).ok()?;
    file.take(most as u64).read_to_end(&mut data).ok()?;
    Some(data)
}

fn number(data: &[u8], at: usize, bytes: usize) -> Option<u64> {
    Some(data.get(at..at + bytes)?.iter().fold(0, |n, b| n << 8 | u64::from(*b)))
}

/// The atoms in a part of an MP4 file.
fn atoms(file: &mut File, place: Range<u64>) -> Vec<([u8; 4], Range<u64>)> {
    let (mut all, mut at) = (Vec::new(), place.start);
    while all.len() < MOST_PARTS {
        let Some(head) = read(file, at, 16) else { break };
        let (Some(short), Some(name)) = (number(&head, 0, 4), head.get(4..8)) else { break };
        let (size, start) = match short {
            0 => (place.end - at, 8),
            1 => (number(&head, 8, 8).unwrap_or(0), 16),
            n => (n, 8),
        };
        let Some(end) = at.checked_add(size).filter(|e| size >= start && *e <= place.end) else { break };
        all.push(([name[0], name[1], name[2], name[3]], at + start..end));
        at = end;
    }
    all
}

fn atom(file: &mut File, place: Range<u64>, name: &[u8; 4]) -> Option<Range<u64>> {
    atoms(file, place).into_iter().find(|a| a.0 == *name).map(|a| a.1)
}

/// The part of a track that is heard: where it starts, in the units of the track, and how many
/// seconds it has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub start: i64,
    pub seconds: Option<f64>,
}

/// From the list of edits of an MP4 file.
pub fn part(file: &mut File, track: u32) -> Option<Part> {
    let all = file.metadata().ok()?.len();
    let movie = atom(file, 0..all, b"moov")?;
    // The number after two dates: the units of the movie, or the name of a track.
    let third = |file: &mut File, place: Range<u64>| {
        let data = read(file, place.start, 24)?;
        number(&data, if data.first()? == &1 { 20 } else { 12 }, 4)
    };
    let header = atom(file, movie.clone(), b"mvhd")?;
    let units = third(file, header)?;
    for (_, place) in atoms(file, movie).into_iter().filter(|a| a.0 == *b"trak") {
        let header = atom(file, place.clone(), b"tkhd")?;
        if third(file, header)? != u64::from(track) {
            continue;
        }
        let edits = atom(file, place, b"edts")?;
        let list = atom(file, edits, b"elst")?;
        let data = read(file, list.start, 1024.min(list.end - list.start) as usize)?;
        let wide = if data.first()? == &1 { 8 } else { 4 };
        let count = number(&data, 4, 4)?;
        let edits = (0..count as usize).map_while(|i| {
            let at = 8 + i * (2 * wide + 4);
            let start = number(&data, at + wide, wide)?;
            Some((number(&data, at, wide)?, if wide == 8 { start as i64 } else { i64::from(start as u32 as i32) }))
        });
        // An edit without a start is a pause. When there are more parts than one, only the start
        // of the first counts.
        let mut edits = edits.filter(|e| e.1 >= 0);
        let (long, start) = edits.next()?;
        let is_only = edits.next().is_none();
        return Some(Part { start, seconds: (is_only && long > 0 && units > 0).then(|| long as f64 / units as f64) });
    }
    None
}

/// From the note that Apple's programs leave: two numbers of samples to leave out, at the start
/// and at the end, and how many are left.
pub fn note(text: &str, rate: u32) -> Option<Part> {
    let mut numbers = text.split_whitespace().skip(1).map(|n| u64::from_str_radix(n, 16));
    let (start, _, long) = (numbers.next()?.ok()?, numbers.next()?.ok()?, numbers.next()?.ok()?);
    (start < 1 << 16 && long > 0).then(|| Part { start: start as i64, seconds: Some(long as f64 / f64::from(rate)) })
}

/// A name or a size in a Matroska file, and how many bytes it takes. Sizes are given without the
/// bit that marks their length; all bits set means that the size is not known.
fn vint(data: &[u8], is_size: bool) -> Option<(u64, usize)> {
    let bytes = *data.first()?;
    let count = bytes.leading_zeros() as usize + 1;
    let n = number(data, 0, Some(count).filter(|c| *c <= 8)?)?;
    let low = (1u64 << (7 * count)) - 1;
    Some((
        if !is_size {
            n
        } else if n & low == low {
            u64::MAX
        } else {
            n & low
        },
        count,
    ))
}

/// The parts of a Matroska file from one place on, until `see` has seen enough.
fn elements<T>(file: &mut File, place: Range<u64>, mut see: impl FnMut(&mut File, u64, Range<u64>) -> Option<T>) -> Option<T> {
    let mut at = place.start;
    for _ in 0..MOST_PARTS {
        let head = read(file, at, 12)?;
        let (name, a) = vint(&head, false)?;
        let (size, b) = vint(head.get(a..)?, true)?;
        let start = at + (a + b) as u64;
        let end = start.saturating_add(size).min(place.end);
        if start >= place.end {
            break;
        }
        if let Some(found) = see(file, name, start..end) {
            return Some(found);
        }
        at = end;
    }
    None
}

/// The title that a Matroska file has besides its tags.
pub fn title(file: &mut File) -> Option<String> {
    const SEGMENT: u64 = 0x1853_8067;
    const INFO: u64 = 0x1549_A966;
    const TITLE: u64 = 0x7BA9;
    const CLUSTER: u64 = 0x1F43_B675;
    let all = file.metadata().ok()?.len();
    let segment = elements(file, 0..all, |_, name, place| (name == SEGMENT).then_some(place))?;
    let info = elements(file, segment, |_, name, place| matches!(name, INFO | CLUSTER).then_some((name, place)))?;
    let place = Some(info).filter(|i| i.0 == INFO)?.1;
    let data = elements(file, place, |file, name, p| (name == TITLE).then(|| read(file, p.start, (p.end - p.start).min(1024) as usize)))??;
    Some(String::from_utf8_lossy(&data).into_owned())
}
