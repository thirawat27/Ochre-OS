//! MP4 and MOV files.

use std::fs::File;
use std::io::BufReader;

use re_mp4::{Mp4, StsdBoxContent, TrackKind};

use super::{Codec, Entry, Info, Kind, Listed, Reader, Track, Wrong, name_of};

/// The list of the pieces is in memory: nobody has films of days.
const MOST_PIECES: usize = 10_000_000;

fn wrong(e: re_mp4::Error) -> Wrong {
    match e {
        re_mp4::Error::Io(e) => e.into(),
        _ => Wrong::Damaged,
    }
}

/// The two bytes that tell a decoder of AAC what comes.
fn aac_head(profile: u8, rate: u8, channels: u8) -> Vec<u8> {
    vec![profile << 3 | rate >> 1 & 7, rate << 7 | (channels & 15) << 3]
}

fn describe(t: &re_mp4::Track, file: &Mp4) -> Track {
    let known = match &t.trak(file).mdia.minf.stbl.stsd.contents {
        StsdBoxContent::Avc1(_) => Ok(Codec::H264),
        StsdBoxContent::Av01(_) => Ok(Codec::Av1),
        StsdBoxContent::Vp08(_) => Ok(Codec::Vp8),
        StsdBoxContent::Vp09(_) => Ok(Codec::Vp9),
        StsdBoxContent::Hvc1(_) | StsdBoxContent::Hev1(_) => Err(name_of(b"hvc1")),
        StsdBoxContent::Mp4a(a) => {
            let mut s = Track::new(Ok(Codec::Aac));
            (s.rate, s.channels) = (a.samplerate.value().into(), a.channelcount.into());
            match a.esds.as_ref().map(|e| &e.es_desc.dec_config) {
                Some(c) if matches!(c.object_type_indication, 0x69 | 0x6b) => s.codec = Ok(Codec::Mp3),
                Some(c) => {
                    let d = &c.dec_specific;
                    s.head = aac_head(d.profile, d.freq_index, d.chan_conf);
                }
                None => s.codec = Err("AAC".into()),
            }
            return s;
        }
        StsdBoxContent::Tx3g(_) => Err("text".into()),
        // The library does not read its head, so the usual number of channels it is.
        StsdBoxContent::Unknown(name) if &name.value == b"Opus" => {
            let mut s = Track::new(Ok(Codec::Opus));
            (s.rate, s.channels) = (48_000, 2);
            return s;
        }
        StsdBoxContent::Unknown(name) => Err(name_of(&name.value)),
    };
    let mut p = Track::new(known);
    (p.width, p.height) = (t.width.into(), t.height.into());
    p.head = t.raw_codec_config(file).unwrap_or_default();
    p
}

pub fn open(file: File, size: u64, kind: Kind) -> Result<(Info, Box<dyn Reader>), Wrong> {
    let mut file = BufReader::new(file);
    let all = Mp4::read(&mut file, size).map_err(wrong)?;
    // The library does not know what Opus is.
    let is_opus = |t: &re_mp4::Track| matches!(&t.trak(&all).mdia.minf.stbl.stsd.contents, StsdBoxContent::Unknown(n) if &n.value == b"Opus");
    let is_of = |t: &re_mp4::Track, k: TrackKind| t.kind == Some(k) || k == TrackKind::Audio && is_opus(t);
    let first = |k: TrackKind| all.tracks().values().find(|t| is_of(t, k) && !t.samples.is_empty());
    let (pictures, sound) = (first(TrackKind::Video), first(TrackKind::Audio));
    let seconds =
        |t: &re_mp4::Track| t.samples.iter().map(|s| (s.composition_timestamp as f64 + s.duration as f64) / s.timescale.max(1) as f64).fold(0.0, f64::max);
    let info = Info {
        seconds: pictures.map_or(0.0, seconds).max(sound.map_or(0.0, seconds)),
        pictures: pictures.map(|t| describe(t, &all)),
        sound: sound.map(|t| describe(t, &all)),
    };
    let track = if kind == Kind::Pictures { pictures } else { sound };
    let samples = track.map_or(&[][..], |t| &t.samples);
    if samples.len() > MOST_PIECES {
        return Err(Wrong::TooLarge);
    }
    let entry = |s: &re_mp4::Sample| Entry {
        time: s.composition_timestamp as f64 / s.timescale.max(1) as f64,
        at: s.offset,
        size: s.size,
        // Each piece of sound is for itself, whatever the file says.
        key: s.is_sync || kind == Kind::Sound,
    };
    let list = samples.iter().map(entry).collect();
    Ok((info, Box::new(Listed { file, all: list, next: 0 })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_of_aac_is_as_the_standard_says() {
        // AAC-LC, 48000 Hz, two channels; and 44100 Hz.
        assert_eq!(aac_head(2, 3, 2), [0x11, 0x90]);
        assert_eq!(aac_head(2, 4, 2), [0x12, 0x10]);
    }
}
