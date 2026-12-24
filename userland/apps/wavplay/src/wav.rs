//! WAV files: PCM with 8, 16, 24 or 32 bits, one or two channels, any rate.

use std::ops::Range;

/// How many bars the picture of a file has.
pub const BARS: usize = 240;

#[derive(Debug, PartialEq, Eq)]
pub struct Wav {
    pub rate: u32,
    pub channels: usize,
    /// Bytes of one sample.
    width: usize,
    file: Vec<u8>,
    data: Range<usize>,
}

/// What a file says about its sound: rate, channels, bytes of a sample, and where the sound is.
type Head = (u32, usize, usize, Range<usize>);

/// Reads the head. The sound may go on behind the end of what is given.
fn head(d: &[u8]) -> Result<Head, &'static str> {
    if d.len() < 12 || &d[..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        return Err("Not a WAV file");
    }
    let (mut at, mut format) = (12, None);
    while let Some((name, len)) = d.get(at..at + 8).and_then(|h| h.split_at_checked(4)) {
        let len = u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize;
        let body = at + 8;
        if name == b"fmt " && len >= 16 {
            let f = d.get(body..body + 16).ok_or("Damaged WAV file")?;
            let two = |i: usize| u16::from_le_bytes([f[i], f[i + 1]]);
            format = Some((two(0), two(2), u32::from_le_bytes([f[4], f[5], f[6], f[7]]), two(14)));
        } else if name == b"data" {
            let (kind, channels, rate, bits) = format.ok_or("Damaged WAV file")?;
            // 0xfffe has a longer head, and nearly always the same samples.
            if kind != 1 && kind != 0xfffe {
                return Err("Only PCM WAV files are supported");
            }
            if !(1..=2).contains(&channels) {
                return Err("Only mono and stereo files are supported");
            }
            if !matches!(bits, 8 | 16 | 24 | 32) {
                return Err("Unsupported sample format");
            }
            if rate == 0 {
                return Err("Damaged WAV file");
            }
            return Ok((rate, channels.into(), usize::from(bits / 8), body..body.saturating_add(len)));
        }
        at = body.saturating_add(len).saturating_add(len & 1);
    }
    Err("Damaged WAV file")
}

/// Seconds that a file of `size` bytes takes, from its first bytes.
pub fn seconds(first: &[u8], size: u64) -> Option<u64> {
    let (rate, channels, width, data) = head(first).ok()?;
    let bytes = size.min(data.end as u64).saturating_sub(data.start as u64);
    Some(bytes / (width * channels) as u64 / u64::from(rate))
}

impl Wav {
    pub fn parse(file: Vec<u8>) -> Result<Self, &'static str> {
        let (rate, channels, width, data) = head(&file)?;
        let end = data.end.min(file.len());
        let whole = (end - data.start) / (width * channels) * (width * channels);
        if whole == 0 {
            return Err("The file has no sound in it");
        }
        Ok(Self { rate, channels, width, data: data.start..data.start + whole, file })
    }

    /// Points in time. Each has a sample for every channel.
    pub fn frames(&self) -> usize {
        self.data.len() / (self.width * self.channels)
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate)
    }

    /// The samples from one frame to another, as strong as `gain` from 0 to 1.
    pub fn samples(&self, frames: Range<usize>, gain: f32) -> Vec<i16> {
        let one = self.width * self.channels;
        let part = &self.file[self.data.clone()][frames.start.min(self.frames()) * one..frames.end.min(self.frames()) * one];
        let sample = |b: &[u8]| match b {
            [b] => (i16::from(*b) - 128) << 8,
            [.., a, b] => i16::from_le_bytes([*a, *b]),
            [] => 0,
        };
        part.chunks_exact(self.width).map(|b| (f32::from(sample(b)) * gain) as i16).collect()
    }

    /// How loud each part of the file gets, from 0 to 1.
    pub fn picture(&self) -> Vec<f32> {
        let all = self.frames();
        let part = |i: usize| i * all / BARS;
        // A long file is not looked at as a whole.
        let step = (all / BARS / 2000).max(1);
        let loudest = |i: usize| {
            let peak = (part(i)..part(i + 1)).step_by(step).flat_map(|f| self.samples(f..f + 1, 1.0)).map(|s| s.unsigned_abs()).max();
            f32::from(peak.unwrap_or(0)) / 32768.0
        };
        (0..BARS).map(loudest).collect()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn file(bits: u16, channels: u16, data: &[u8]) -> Vec<u8> {
        let mut f = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0".to_vec();
        f.extend(channels.to_le_bytes());
        f.extend(100u32.to_le_bytes());
        f.extend([0; 6]);
        f.extend(bits.to_le_bytes());
        f.extend(b"data");
        f.extend((data.len() as u32).to_le_bytes());
        f.extend(data);
        f
    }

    #[test]
    fn every_width_gives_the_same_sound() {
        for (bits, data) in [(8, vec![0xc0u8]), (16, vec![0, 0x40]), (24, vec![9, 0, 0x40]), (32, vec![9, 9, 0, 0x40])] {
            let w = Wav::parse(file(bits, 1, &data)).unwrap();
            assert_eq!((w.frames(), w.samples(0..1, 1.0)), (1, vec![0x4000]), "{bits}");
            assert_eq!(w.samples(0..9, 0.5), [0x2000]);
        }
    }

    #[test]
    fn a_file_that_ends_early_plays_what_is_there() {
        let mut f = file(16, 2, &[1; 400]);
        f.truncate(f.len() - 201);
        let w = Wav::parse(f.clone()).unwrap();
        assert_eq!((w.frames(), w.samples(49..60, 1.0).len()), (49, 0));
        assert_eq!(seconds(&f[..44], 44 + 400), Some(1));
    }

    #[test]
    fn damaged_files_are_refused() {
        let good = file(16, 2, &[1; 8]);
        for n in 0..=44 {
            assert!(Wav::parse(good[..n].to_vec()).is_err(), "{n}");
        }
        for (at, v) in [(20, 3), (22, 6), (34, 12), (24, 0)] {
            let mut f = good.clone();
            f[at] = v;
            assert!(Wav::parse(f).is_err(), "{at}");
        }
        let mut f = good;
        f[16..20].fill(0xff);
        assert!(Wav::parse(f).is_err());
    }

    #[test]
    fn the_picture_shows_where_it_is_loud() {
        let mut data = vec![128u8; 2400];
        data[1200..].fill(255);
        let p = Wav::parse(file(8, 1, &data)).unwrap().picture();
        assert!(p.len() == BARS && p[0] == 0.0 && p[BARS - 1] > 0.9);
        assert_eq!(Wav::parse(file(8, 1, &[1])).unwrap().picture().len(), BARS);
    }
}
