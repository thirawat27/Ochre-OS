//! Matroska and WebM files.

use std::fs::File;
use std::io::BufReader;

use matroska_demuxer::{ContentCompAlgo, ContentEncodingValue, DemuxError, Frame, MatroskaFile, TrackEntry, TrackType};

use super::{Codec, Info, Kind, Piece, Reader, Track, Wrong, name_of};

/// How far before a place the last whole picture is looked for, in seconds.
const BACK: [f64; 6] = [0.5, 3.0, 12.0, 40.0, 120.0, f64::INFINITY];

fn wrong(e: DemuxError) -> Wrong {
    match e {
        DemuxError::IoError(e) => e.into(),
        _ => Wrong::Damaged,
    }
}

/// The three heads of Vorbis lie in one piece here. The decoder wants the first and the third.
fn vorbis_head(all: &[u8]) -> Option<Vec<u8>> {
    let mut rest = all.strip_prefix(&[2])?;
    let mut size = || {
        let mut n = 0;
        loop {
            let (b, more) = rest.split_first()?;
            rest = more;
            n += usize::from(*b);
            if *b != 255 {
                return Some(n);
            }
        }
    };
    let (first, second) = (size()?, size()?);
    let mut head = rest.get(..first)?.to_vec();
    head.extend(rest.get(first.checked_add(second)?..)?);
    Some(head)
}

fn describe(t: &TrackEntry) -> Track {
    let head = t.codec_private().unwrap_or_default();
    let mut d = Track::new(match t.codec_id() {
        "V_MPEG4/ISO/AVC" => Ok(Codec::H264),
        "V_VP8" => Ok(Codec::Vp8),
        "V_VP9" => Ok(Codec::Vp9),
        "V_AV1" => Ok(Codec::Av1),
        "V_MPEG1" => Ok(Codec::Mpeg1),
        "V_MJPEG" => Ok(Codec::Jpeg),
        "V_MPEGH/ISO/HEVC" => Err(name_of(b"HEVC")),
        "V_MPEG2" => Err(name_of(b"MPG2")),
        "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/AP" => Err(name_of(b"XVID")),
        // The kind stands after the size, as in a bitmap.
        "V_MS/VFW/FOURCC" => match head.get(16..20) {
            Some(b"H264" | b"h264" | b"avc1" | b"X264" | b"x264") => Ok(Codec::H264),
            Some(b"MJPG" | b"mjpg") => Ok(Codec::Jpeg),
            n => Err(name_of(n.unwrap_or_default())),
        },
        "A_VORBIS" => Ok(Codec::Vorbis),
        "A_OPUS" => Ok(Codec::Opus),
        "A_FLAC" => Ok(Codec::Flac),
        "A_MPEG/L3" => Ok(Codec::Mp3),
        "A_MPEG/L2" => Ok(Codec::Mp2),
        "A_PCM/INT/LIT" => Ok(Codec::Pcm),
        n if n.starts_with("A_AAC") => Ok(Codec::Aac),
        n if n.starts_with("A_AC3") => Err("AC-3".into()),
        n => Err(n.get(2..).unwrap_or(n).into()),
    });
    d.head = match d.codec {
        Ok(Codec::Vorbis) => vorbis_head(head).unwrap_or_default(),
        // Only the rest is that of the decoder.
        Ok(_) if t.codec_id() == "V_MS/VFW/FOURCC" => head.get(40..).unwrap_or_default().to_vec(),
        _ => head.to_vec(),
    };
    if let Some(v) = t.video() {
        (d.width, d.height) = (v.pixel_width().get().min(1 << 20) as u32, v.pixel_height().get().min(1 << 20) as u32);
    }
    if let Some(a) = t.audio() {
        (d.rate, d.channels) = (a.sampling_frequency() as u32, a.channels().get().min(64) as u32);
        d.bits = a.bit_depth().map_or(16, |b| b.get().min(64) as u32);
    }
    d
}

struct Mkv {
    file: MatroskaFile<BufReader<File>>,
    track: Option<u64>,
    /// These bytes were taken away from the start of every piece.
    stripped: Vec<u8>,
    /// Seconds in a step of the clock of the file.
    step: f64,
    sound: bool,
    /// Pieces before this time are left out.
    from: f64,
}

impl Mkv {
    /// The next piece, without what was taken away.
    fn raw(&mut self) -> Result<Option<Piece>, Wrong> {
        let Some(track) = self.track else { return Ok(None) };
        let mut f = Frame::default();
        while self.file.next_frame(&mut f).map_err(wrong)? {
            if f.track == track {
                let key = self.sound || f.is_keyframe.unwrap_or(false);
                return Ok(Some(Piece { time: f.timestamp as f64 * self.step, key, data: f.data }));
            }
        }
        Ok(None)
    }

    fn go(&mut self, time: f64) -> Result<(), Wrong> {
        self.file.seek((time.max(0.0) / self.step) as u64).map_err(wrong)
    }
}

impl Reader for Mkv {
    fn next(&mut self) -> Result<Option<Piece>, Wrong> {
        while let Some(mut p) = self.raw()? {
            if p.time < self.from {
                continue;
            }
            self.from = f64::NEG_INFINITY;
            if !self.stripped.is_empty() {
                p.data = [&self.stripped, &p.data[..]].concat();
            }
            return Ok(Some(p));
        }
        Ok(None)
    }

    fn seek(&mut self, time: f64) -> Result<(), Wrong> {
        self.from = f64::NEG_INFINITY;
        if self.sound {
            return self.go(time);
        }
        for back in BACK {
            let start = (time - back).max(0.0);
            self.go(start)?;
            let mut last = None;
            while let Some(p) = self.raw()? {
                if p.time > time + 1e-6 {
                    break;
                }
                if p.key {
                    last = Some(p.time);
                }
            }
            if let Some(t) = last {
                self.from = t - 0.5 * self.step;
                return self.go(t);
            }
            if start == 0.0 {
                break;
            }
        }
        self.go(0.0)
    }
}

pub fn open(file: File, kind: Kind) -> Result<(Info, Box<dyn Reader>), Wrong> {
    let file = MatroskaFile::open(BufReader::new(file)).map_err(wrong)?;
    let first = |k: TrackType| {
        let all = || file.tracks().iter().filter(|t| t.track_type() == k);
        all().find(|t| t.flag_default()).or_else(|| all().next())
    };
    let (pictures, sound) = (first(TrackType::Video), first(TrackType::Audio));
    let step = file.info().timestamp_scale().get() as f64 / 1e9;
    let mut info = Info {
        seconds: file.info().duration().filter(|d| d.is_finite()).unwrap_or(0.0).max(0.0) * step,
        pictures: pictures.map(describe),
        sound: sound.map(describe),
    };
    let mut stripped = Vec::new();
    for (entry, track, of) in [(pictures, &mut info.pictures, Kind::Pictures), (sound, &mut info.sound, Kind::Sound)] {
        for e in entry.and_then(|t| t.content_encodings()).unwrap_or_default() {
            match (e.encoding(), &mut *track) {
                (ContentEncodingValue::Compression(c), _) if c.algo() == ContentCompAlgo::Stripping => {
                    if of == kind {
                        stripped = c.settings().unwrap_or_default().to_vec();
                    }
                }
                (_, Some(t)) => t.codec = Err("ContentEncoding".into()),
                _ => {}
            }
        }
    }
    let track = if kind == Kind::Pictures { pictures } else { sound }.map(|t| t.track_number().get());
    let reader = Mkv { file, track, stripped, step, sound: kind == Kind::Sound, from: f64::NEG_INFINITY };
    Ok((info, Box::new(reader)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heads_of_vorbis_are_taken_apart() {
        let mut all = vec![2, 3, 255, 1];
        all.extend([1; 3]);
        all.extend([2; 256]);
        all.extend([3; 4]);
        assert_eq!(vorbis_head(&all), Some(vec![1, 1, 1, 3, 3, 3, 3]));
        for n in 0..all.len() {
            _ = vorbis_head(&all[..n]);
        }
        assert_eq!(vorbis_head(&[2, 200, 200, 1]), None);
    }
}
