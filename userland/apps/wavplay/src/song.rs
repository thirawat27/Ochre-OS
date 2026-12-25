//! Songs, from a file to samples: MP3, FLAC, Ogg (Vorbis and Opus), M4A (AAC) and WAV.

use std::fs::File;

use opuscule::{Channels, Decoder, SampleRate};
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTag, StandardVisualKey};
use symphonia::core::units::{Time, TimeBase, Timestamp};

/// Endings of the files that it plays.
pub const ENDINGS: [&str; 7] = ["wav", "mp3", "flac", "ogg", "oga", "opus", "m4a"];
/// How many bars the picture of a file has.
pub const BARS: usize = 240;
/// So many damaged pieces in a row are left out before it gives up.
const MOST_BAD: u32 = 200;
/// The most that a packet of Opus holds in one channel: 120 ms.
const OPUS: usize = 5760;

const DAMAGED: &str = "The file is damaged, or of a kind that cannot be played.";

enum Engine {
    Symphonia(Box<dyn AudioDecoder>),
    Opus(Box<Decoder>),
}

/// What a file says about itself. A text is empty when it does not say it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// The file of the picture on the cover.
    pub cover: Option<Vec<u8>>,
}

/// A file that is open and gives its sound piece by piece.
pub struct Song {
    path: String,
    format: Box<dyn FormatReader>,
    engine: Engine,
    track: u32,
    base: Option<TimeBase>,
    /// The time of the first sample that is heard, in the units of the track.
    start: i64,
    pub rate: u32,
    /// 1 or 2: what [`Song::more`] gives.
    pub channels: usize,
    /// Points in time, if the file tells how many there are.
    pub frames: Option<u64>,
    raw: Vec<f32>,
    /// The next frame that is wanted, after going to it. What comes before is left out.
    wanted: Option<u64>,
    /// There was nothing more to read.
    ended: bool,
}

fn read(path: &str) -> Result<Box<dyn FormatReader>, &'static str> {
    let file = File::open(path).map_err(|_| "Cannot open the file")?;
    let mut hint = Hint::new();
    if let Some((_, e)) = path.rsplit_once('.') {
        hint.with_extension(&e.to_lowercase());
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    symphonia::default::get_probe().probe(&hint, stream, FormatOptions::default(), MetadataOptions::default()).map_err(|_| DAMAGED)
}

/// A new decoder is also how one begins again.
fn opus(channels: usize) -> Box<Decoder> {
    Box::new(Decoder::new(SampleRate::Hz48000, if channels == 1 { Channels::Mono } else { Channels::Stereo }))
}

/// Opus has its own head in front: the samples to leave out are in it.
fn opus_skip(p: &AudioCodecParameters) -> i64 {
    p.extra_data.as_deref().and_then(|d| d.get(10..12)).map_or(0, |b| i64::from(u16::from_le_bytes([b[0], b[1]])))
}

/// The first track that can be played, what decodes it, its rate and its channels.
fn choose(format: &dyn FormatReader) -> Result<(&Track, Engine, u32, usize), &'static str> {
    for t in format.default_track(TrackType::Audio).into_iter().chain(format.tracks()) {
        let Some(p) = t.codec_params.as_ref().and_then(|p| p.audio()) else { continue };
        let channels = p.channels.as_ref().map_or(2, |c| c.count());
        if p.codec == CODEC_ID_OPUS {
            if let 1..=2 = channels {
                return Ok((t, Engine::Opus(opus(channels)), 48_000, channels));
            }
        } else if let Ok(d) = symphonia::default::get_codecs().make_audio_decoder(p, &AudioDecoderOptions::default()) {
            let rate = p.sample_rate.unwrap_or(44_100);
            if (1_000..=384_000).contains(&rate) && channels > 0 {
                return Ok((t, Engine::Symphonia(d), rate, channels.min(2)));
            }
        }
    }
    Err(DAMAGED)
}

impl Song {
    /// Opens a file. The error is a text in English.
    pub fn open(path: &str) -> Result<Self, &'static str> {
        let format = read(path)?;
        let (t, engine, rate, channels) = choose(format.as_ref())?;
        let skip = t.codec_params.as_ref().and_then(|p| p.audio()).filter(|_| matches!(engine, Engine::Opus(_))).map_or(0, opus_skip);
        // What comes before 0 is not part of the sound, and Symphonia cuts it off.
        let (track, base, start) = (t.id, t.time_base, if skip > 0 { t.start_ts.get().saturating_add(skip) } else { t.start_ts.get().max(0) });
        let long = t.duration.and_then(|d| base?.calc_duration(d)).map(|d| (d.as_secs_f64() * f64::from(rate)) as u64);
        let frames = t.num_frames.or(long).filter(|n| *n > 0);
        Ok(Self {
            path: path.to_owned(),
            format,
            engine,
            track,
            base,
            start,
            rate,
            channels,
            frames,
            raw: Vec::new(),
            wanted: (skip > 0).then_some(0),
            ended: false,
        })
    }

    pub fn seconds(&self) -> Option<f64> {
        self.frames.map(|f| f as f64 / f64::from(self.rate))
    }

    pub fn about(&mut self) -> About {
        // Files come from anywhere: one line each, and not too long.
        let line = |s: &str| s.chars().filter(|c| !c.is_control()).take(200).collect::<String>().trim().to_owned();
        let mut a = About::default();
        let (mut band, mut front) = (String::new(), false);
        let mut all = self.format.metadata();
        while let Some(now) = all.current() {
            let track = now.per_track.iter().map(|t| &t.metadata);
            for part in std::iter::once(&now.media).chain(track) {
                for tag in part.tags.iter().filter_map(|t| t.std.as_ref()) {
                    let (to, text) = match tag {
                        StandardTag::TrackTitle(t) => (&mut a.title, t),
                        StandardTag::Artist(t) => (&mut a.artist, t),
                        StandardTag::AlbumArtist(t) => (&mut band, t),
                        StandardTag::Album(t) => (&mut a.album, t),
                        _ => continue,
                    };
                    if to.is_empty() {
                        *to = line(text);
                    }
                }
                for v in &part.visuals {
                    let is_front = v.usage == Some(StandardVisualKey::FrontCover);
                    if a.cover.is_none() || (is_front && !front) {
                        (a.cover, front) = (Some(v.data.to_vec()), is_front);
                    }
                }
            }
            if all.pop().is_none() {
                break;
            }
        }
        if a.artist.is_empty() {
            a.artist = band;
        }
        a
    }

    /// The frame at a time of the track.
    fn frame_at(&self, ts: Timestamp) -> i64 {
        let time = |ts| self.base.and_then(|b| b.calc_time(ts)).map_or(0.0, |t: Time| t.as_secs_f64());
        ((time(ts) - time(Timestamp::new(self.start))) * f64::from(self.rate)).round() as i64
    }

    /// Adds the next samples to `out`, the channels in turn. `false`: that was all.
    pub fn more(&mut self, out: &mut Vec<i16>) -> bool {
        let mut bad = 0;
        while bad < MOST_BAD {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                // A file that was cut off plays as far as it goes.
                _ => {
                    self.ended = true;
                    return false;
                }
            };
            if packet.track_id != self.track {
                continue;
            }
            let count = match &mut self.engine {
                Engine::Symphonia(d) => match d.decode(&packet) {
                    Ok(s) => {
                        let count = s.spec().channels().count();
                        self.raw.clear();
                        s.copy_to_vec_interleaved(&mut self.raw);
                        if s.spec().rate() == self.rate { count } else { 0 }
                    }
                    Err(Error::DecodeError(_) | Error::IoError(_)) => 0,
                    Err(_) => return false,
                },
                Engine::Opus(d) => {
                    self.raw.resize(OPUS * self.channels, 0.0);
                    let n = if packet.data.is_empty() { 0 } else { d.decode(Some(&packet.data), &mut self.raw, false).unwrap_or(0) };
                    self.raw.truncate(n * self.channels);
                    self.channels
                }
            };
            if count == 0 || self.raw.is_empty() {
                bad += 1;
                continue;
            }
            let mut some = &self.raw[..];
            if let Some(w) = self.wanted {
                // Symphonia has cut off what is not part of the sound.
                let cut = if matches!(self.engine, Engine::Opus(_)) { 0 } else { packet.trim_start.get() as i64 };
                let from = self.frame_at(Timestamp::new(packet.pts.get().saturating_add(cut)));
                let gone = usize::try_from(w as i64 - from).unwrap_or(0).saturating_mul(count);
                some = some.get(gone..).unwrap_or(&[]);
                if some.is_empty() {
                    continue;
                }
                self.wanted = None;
            }
            let pcm = |v: f32| (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
            if count > 2 {
                // Those after the first two are heard on both sides.
                out.extend(some.chunks_exact(count).flat_map(|f| {
                    let rest = f[2..].iter().sum::<f32>() * 0.5;
                    [(f[0] + rest) * 0.7, (f[1] + rest) * 0.7].map(pcm)
                }));
            } else if count == self.channels {
                out.extend(some.iter().copied().map(pcm));
            } else {
                // The head of the file told another number.
                out.extend(some.chunks_exact(count).flat_map(|f| [f[0], f[count - 1]].into_iter().take(self.channels)).map(pcm));
            }
            return true;
        }
        false
    }

    /// Goes to a frame. `false`: the file cannot be read any more.
    pub fn seek(&mut self, frame: u64) -> bool {
        // Symphonia reads nothing more from an M4A file that it has come to the end of.
        if self.ended {
            let Ok(new) = Self::open(&self.path) else { return false };
            *self = new;
        }
        // Opus and MP3 need a little of what comes before.
        let from = frame.saturating_sub(u64::from(self.rate) / 12);
        let time = Time::try_from_secs_f64(from as f64 / f64::from(self.rate));
        let ts = time.and_then(|t| self.base?.calc_timestamp(t)).and_then(|t| t.get().checked_add(self.start));
        // Several tracks in an Ogg file make Symphonia look for ever.
        let can = self.format.tracks().len() == 1;
        let went =
            ts.filter(|_| can).and_then(|ts| self.format.seek(SeekMode::Coarse, SeekTo::Timestamp { ts: Timestamp::new(ts), track_id: self.track }).ok());
        if went.is_none_or(|w| self.frame_at(w.actual_ts) > frame as i64) {
            // From the start again, and on to that place.
            let Ok(new) = Self::open(&self.path) else { return false };
            *self = new;
        }
        match &mut self.engine {
            Engine::Symphonia(d) => d.reset(),
            Engine::Opus(d) => *d = opus(self.channels),
        }
        self.wanted = Some(frame);
        true
    }
}

/// Goes through a whole file and tells how loud each part gets, from 0 to 1. `seen` gets what is
/// known so far, now and then, and returns whether it goes on.
pub fn picture(path: &str, mut seen: impl FnMut(&[f32]) -> bool) {
    let Ok(mut song) = Song::open(path) else { return };
    let Some(frames) = song.frames else { return };
    let (mut bars, mut at, mut some, mut told) = (vec![0.0f32; BARS], 0u64, Vec::new(), 0);
    loop {
        some.clear();
        let goes_on = song.more(&mut some);
        for part in some.chunks(song.channels * 256) {
            let bar = ((u128::from(at) * BARS as u128 / u128::from(frames)) as usize).min(BARS - 1);
            let loud = part.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            bars[bar] = bars[bar].max(f32::from(loud) / 32768.0);
            at += (part.len() / song.channels) as u64;
            if bar >= told + BARS / 10 {
                told = bar;
                if !seen(&bars) {
                    return;
                }
            }
        }
        if !goes_on {
            seen(&bars);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(name: &str) -> String {
        format!("{}/tests/media/{name}", env!("CARGO_MANIFEST_DIR"))
    }

    fn all(s: &mut Song) -> Vec<i16> {
        let mut out = Vec::new();
        while s.more(&mut out) {}
        out
    }

    /// Writes a file that only this test uses, and opens it.
    fn open(name: &str, data: &[u8]) -> Result<Song, &'static str> {
        let p = std::env::temp_dir().join(format!("ochre-music-{}-{name}", std::process::id()));
        std::fs::write(&p, data).unwrap();
        let s = Song::open(p.to_str().unwrap());
        // It stays readable while it is open, or the system keeps it.
        _ = std::fs::remove_file(&p);
        s
    }

    fn wav(bits: u16, channels: u16, data: &[u8]) -> Vec<u8> {
        let one = channels * bits / 8;
        let mut f = b"RIFF".to_vec();
        f.extend((36 + data.len() as u32).to_le_bytes());
        f.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        f.extend(channels.to_le_bytes());
        f.extend(8000u32.to_le_bytes());
        f.extend((8000 * u32::from(one)).to_le_bytes());
        f.extend(one.to_le_bytes());
        f.extend(bits.to_le_bytes());
        f.extend(b"data");
        f.extend((data.len() as u32).to_le_bytes());
        f.extend(data);
        f
    }

    /// The last page of an Ogg file, and the table of an M4A file, have to be there.
    const NEED_THEIR_END: [&str; 3] = ["tone.ogg", "tone.opus", "tone.m4a"];

    /// Two seconds of 440 Hz each, left louder than right.
    const FILES: [&str; 6] = ["tone.mp3", "tone.flac", "tone.ogg", "tone.opus", "tone.m4a", "tone.wav"];

    /// How often the sound goes up through zero in a second, on the left.
    fn height(s: &Song, sound: &[i16]) -> f64 {
        let left: Vec<i16> = sound.iter().step_by(s.channels).copied().collect();
        let ups = left.windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count();
        ups as f64 * f64::from(s.rate) / left.len() as f64
    }

    #[test]
    fn every_kind_sounds_right() {
        for f in FILES {
            let mut s = Song::open(&at(f)).unwrap();
            assert_eq!(s.channels, 2, "{f}");
            let told = s.seconds().unwrap();
            assert!((told - 2.0).abs() < 0.1, "{f}: {told}");
            let began = std::time::Instant::now();
            let sound = all(&mut s);
            // A slower computer has to keep up as well, and to do other things meanwhile.
            assert!(began.elapsed().as_secs_f64() < 0.5, "{f}: {:?}", began.elapsed());
            let long = sound.len() as f64 / 2.0 / f64::from(s.rate);
            assert!((long - 2.0).abs() < 0.1, "{f}: {long}");
            assert!((height(&s, &sound) - 440.0).abs() < 5.0, "{f}: {}", height(&s, &sound));
            let loud = |c: usize| sound.iter().skip(c).step_by(2).skip(4000).map(|s| f64::from(*s).powi(2)).sum::<f64>().sqrt();
            assert!(loud(0) > 1.5 * loud(1) && loud(1) > 0.0, "{f}");
        }
    }

    #[test]
    fn going_to_a_place_gives_the_same_sound() {
        for f in FILES {
            let mut s = Song::open(&at(f)).unwrap();
            let whole = all(&mut s);
            for part in [0.6, 0.002, 0.0, 1.2] {
                let frame = (part * f64::from(s.rate)) as u64;
                assert!(s.seek(frame), "{f}");
                let mut some = Vec::new();
                while some.len() < 8000 && s.more(&mut some) {}
                assert!(some.len() >= 8000, "{f} at {frame}: {} samples", some.len());
                let same = &whole[frame as usize * 2..][..8000];
                // Opus goes over to the right sound within a few hundredths of a second.
                let far =
                    some.iter().zip(same).skip(if f == "tone.opus" { 4000 } else { 0 }).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap();
                assert!(far < 700, "{f} at {frame}: {far}");
            }
        }
    }

    #[test]
    fn every_width_of_wav_gives_the_same_sound() {
        for (bits, data) in [(8, vec![0xc0u8]), (16, vec![0, 0x40]), (24, vec![0, 0, 0x40]), (32, vec![0, 0, 0, 0x40])] {
            let mut s = open("width.wav", &wav(bits, 1, &data.repeat(500))).unwrap();
            assert_eq!((s.frames, all(&mut s)), (Some(500), vec![0x4000; 500]), "{bits}");
        }
    }

    #[test]
    fn a_file_tells_its_title() {
        let mut tag = Vec::new();
        for (name, text) in [("TIT2", "Low\u{7} tide"), ("TPE1", "ลมหนาว"), ("TALB", "Harbour")] {
            tag.extend(name.bytes());
            tag.extend((text.len() as u32 + 1).to_be_bytes());
            tag.extend([0, 0, 3]);
            tag.extend(text.bytes());
        }
        let mut d = b"ID3\x03\0\0\0\0\0".to_vec();
        d.push(tag.len() as u8);
        d.extend(tag);
        d.extend(std::fs::read(at("tone.mp3")).unwrap());
        let a = open("title.mp3", &d).unwrap().about();
        assert_eq!(a, About { title: "Low tide".into(), artist: "ลมหนาว".into(), album: "Harbour".into(), cover: None });
        assert_eq!(open("none.wav", &wav(8, 1, &[128; 500])).unwrap().about(), About::default());
    }

    #[test]
    fn a_file_that_ends_early_plays_what_is_there() {
        for f in FILES {
            let data = std::fs::read(at(f)).unwrap();
            if let Ok(mut s) = open(&format!("early-{f}"), &data[..data.len() / 2]) {
                let part = all(&mut s).len() as f64 / 2.0 / f64::from(s.rate);
                assert!((0.5..1.5).contains(&part), "{f}: {part}");
            } else {
                assert!(NEED_THEIR_END.contains(&f), "{f}");
            }
        }
    }

    #[test]
    fn damaged_files_do_no_harm() {
        let (mut n, rounds) = (99u32, std::env::var("FUZZ").ok().and_then(|f| f.parse().ok()).unwrap_or(40));
        let mut next = |most: usize| {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (n >> 8) as usize % most
        };
        for f in FILES {
            let good = std::fs::read(at(f)).unwrap();
            for round in 0..rounds {
                let mut d = good.clone();
                // The heads are in front, and there the most can go wrong.
                let part = if round % 2 == 0 { d.len().min(400) } else { d.len() };
                for _ in 0..1 + next(12) {
                    d[next(part)] = next(256) as u8;
                }
                if let Ok(mut s) = open(&format!("bad-{f}"), &d) {
                    let mut out = Vec::new();
                    while out.len() < 1 << 22 && s.more(&mut out) {}
                    s.seek(20_000);
                    s.more(&mut out);
                }
            }
        }
        for d in [&b""[..], b"RIFF", b"ID3", b"OggS", b"fLaC", &[0xff; 5000]] {
            assert!(open("not.mp3", d).is_err());
        }
    }

    #[test]
    fn the_picture_shows_where_it_is_loud() {
        let p = std::env::temp_dir().join(format!("ochre-music-{}-picture.wav", std::process::id()));
        let mut data = vec![128u8; 480_000];
        data[240_000..].fill(255);
        std::fs::write(&p, wav(8, 1, &data)).unwrap();
        let (mut last, mut times) = (Vec::new(), 0);
        picture(p.to_str().unwrap(), |b| {
            (last, times) = (b.to_vec(), times + 1);
            true
        });
        std::fs::remove_file(&p).unwrap();
        assert!(last.len() == BARS && last[0] == 0.0 && last[BARS - 1] > 0.9 && times > 5);
    }
}
