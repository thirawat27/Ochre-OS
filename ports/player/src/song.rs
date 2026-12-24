//! Songs: from a file to samples. Symphonia reads recordings, and xmrsplayer the music of trackers.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::common::Limit;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTag, StandardVisualKey};
use symphonia::core::units::{Time, TimeBase};
use xmrs::prelude::Module;
use xmrsplayer::prelude::XmrsPlayer;

use crate::say;

/// Endings of recordings.
pub const RECORDINGS: [&str; 8] = ["mp3", "flac", "ogg", "oga", "wav", "mp2", "aif", "aiff"];
/// Endings of files made with trackers.
pub const TRACKERS: [&str; 4] = ["mod", "xm", "s3m", "it"];
/// These files are read whole. The largest ones known have a few megabytes.
const MOST_BYTES: u64 = 64 << 20;
/// Tracker music has no rate of its own.
const RATE: u32 = 48_000;
/// Largest picture of an album that is looked at.
const MOST_PICTURE: usize = 16 << 20;

/// What a file says about itself.
#[derive(Clone, Debug, Default)]
pub struct About {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The file of a picture.
    pub cover: Option<Vec<u8>>,
    /// Format, rate and channels, for people.
    pub detail: String,
    pub rate: u32,
    /// 1 or 2: what [`Source::more`] gives.
    pub channels: usize,
    pub seconds: Option<f64>,
}

/// Something that gives samples until it ends.
pub trait Source {
    /// Puts the next samples into `out`, the channels in turn. Nothing means the end.
    fn more(&mut self, out: &mut Vec<i16>) -> Result<(), String>;
    /// Goes to a time in seconds. Returns where it really went.
    fn seek(&mut self, seconds: f64) -> Result<f64, String>;
}

fn is_tracker(path: &str) -> bool {
    ending(path).is_some_and(|e| TRACKERS.contains(&e.as_str()))
}

fn ending(path: &str) -> Option<String> {
    Some(path.rsplit('/').next()?.rsplit_once('.')?.1.to_lowercase())
}

pub fn is_song(path: &str) -> bool {
    ending(path).is_some_and(|e| TRACKERS.contains(&e.as_str()) || RECORDINGS.contains(&e.as_str()))
}

/// Opens a file and hands it to `play` with what it says about itself. Tracker music is played out
/// of memory that lives as long as the call.
pub fn open<R>(path: &str, play: impl FnOnce(About, &mut dyn Source) -> R) -> Result<R, String> {
    let cannot = |e: std::io::Error| format!("{}: {e}", say("Cannot open the file", "เปิดไฟล์ไม่ได้"));
    if is_tracker(path) {
        if std::fs::metadata(path).map_err(cannot)?.len() > MOST_BYTES {
            return Err(say("The file is too large.", "ไฟล์ใหญ่เกินไป").into());
        }
        let module = parse(&std::fs::read(path).map_err(cannot)?, path)?;
        let mut player = XmrsPlayer::new(&module, RATE, 0);
        player.set_max_loop_count(1);
        let kind = ending(path).unwrap_or_default().to_uppercase();
        let about = About {
            title: Some(module.name.trim().to_owned()).filter(|n| !n.is_empty()),
            detail: format!("{kind} · {} {}", module.get_num_channels(), say("channels", "ช่องเสียง")),
            rate: RATE,
            channels: 2,
            seconds: Some(player.duration_seconds()),
            ..About::default()
        };
        return Ok(play(about, &mut Tracker(player)));
    }
    let (about, mut recording) = Recording::open(path)?;
    Ok(play(about, &mut recording))
}

fn parse(data: &[u8], path: &str) -> Result<Module, String> {
    // By its ending, because the check of MOD files accepts almost anything.
    let module = match ending(path).as_deref() {
        Some("xm") => Module::load_xm(data),
        Some("s3m") => Module::load_s3m(data),
        Some("it") => Module::load_it(data),
        _ => Module::load_mod(data),
    };
    module.map_err(|e| format!("{} ({e:?})", damaged()))
}

fn damaged() -> &'static str {
    say("The file is damaged, or of a kind that cannot be played.", "ไฟล์เสียหายหรือเป็นชนิดที่เล่นไม่ได้")
}

struct Tracker<'a>(XmrsPlayer<'a>);

impl Source for Tracker<'_> {
    fn more(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
        // 20 ms, both channels.
        out.extend(self.0.by_ref().take(2 * RATE as usize / 50));
        Ok(())
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, String> {
        self.0.seek_seconds(seconds);
        Ok(self.0.position_seconds())
    }
}

struct Recording {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    base: Option<TimeBase>,
    rate: u32,
    samples: Vec<f32>,
}

impl Recording {
    fn open(path: &str) -> Result<(About, Self), String> {
        let wrong = |e: Error| match e {
            Error::IoError(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => format!("{}: {e}", say("Cannot read the file", "อ่านไฟล์ไม่ได้")),
            e => format!("{} ({e})", damaged()),
        };
        let file = File::open(path).map_err(|e| wrong(Error::IoError(e)))?;
        let mut hint = Hint::new();
        if let Some(e) = ending(path) {
            hint.with_extension(&e);
        }
        let tags = MetadataOptions::default().limit_visual_bytes(Limit::Maximum(MOST_PICTURE));
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut format = symphonia::default::get_probe().probe(&hint, stream, FormatOptions::default(), tags).map_err(wrong)?;
        let mut about = About::default();
        while let Some(m) = format.metadata().pop() {
            about.learn(&m);
        }
        if let Some(m) = format.metadata().current() {
            about.learn(m);
        }
        let name = format.format_info().short_name.to_uppercase();
        let track = format.default_track(TrackType::Audio).ok_or_else(|| damaged().to_owned())?;
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| damaged().to_owned())?;
        let decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(wrong)?;
        let (rate, count) = (params.sample_rate.unwrap_or(44_100), params.channels.as_ref().map_or(2, |c| c.count()));
        if !(1_000..=384_000).contains(&rate) || count == 0 {
            return Err(damaged().into());
        }
        let base = track.time_base;
        let long = track.duration.zip(base).and_then(|(d, b)| b.calc_duration(d)).map(|t| t.as_secs_f64());
        let sound = match count {
            1 => say("Mono", "โมโน").to_owned(),
            2 => say("Stereo", "สเตอริโอ").to_owned(),
            n => format!("{n} {}", say("channels", "ช่องเสียง")),
        };
        let coder = decoder.codec_info().short_name.to_uppercase();
        about.detail = if name == coder { format!("{name} · {rate} Hz · {sound}") } else { format!("{name} ({coder}) · {rate} Hz · {sound}") };
        (about.rate, about.channels, about.seconds) = (rate, count.min(2), long.filter(|s| *s > 0.0));
        let track = track.id;
        Ok((about, Self { format, decoder, track, base, rate, samples: Vec::new() }))
    }
}

impl About {
    fn learn(&mut self, m: &MetadataRevision) {
        let clean = |s: &str| Some(s.trim_matches(['\0', ' ', '\n']).to_owned()).filter(|s| !s.is_empty());
        for tag in m.media.tags.iter().filter_map(|t| t.std.as_ref()) {
            match tag {
                StandardTag::TrackTitle(t) => self.title = clean(t).or(self.title.take()),
                StandardTag::Artist(t) => self.artist = clean(t).or(self.artist.take()),
                StandardTag::Album(t) => self.album = clean(t).or(self.album.take()),
                _ => {}
            }
        }
        let front = m.media.visuals.iter().find(|v| v.usage == Some(StandardVisualKey::FrontCover)).or(m.media.visuals.first());
        if let Some(v) = front {
            self.cover = Some(v.data.to_vec());
        }
    }
}

/// Two channels out of any number: those after the first two are heard on both sides.
fn two(frame: &[f32]) -> [f32; 2] {
    let rest: f32 = frame[2..].iter().sum::<f32>() * 0.5;
    [(frame[0] + rest) * 0.7, (frame[1] + rest) * 0.7]
}

impl Source for Recording {
    fn more(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
        // Parts that are damaged are left out, but not for ever.
        let mut bad = 0;
        while out.is_empty() {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(()),
                // A file that was cut off plays as far as it goes.
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(e) => return Err(format!("{} ({e})", damaged())),
            };
            if packet.track_id != self.track {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(sound) => {
                    let (count, rate) = (sound.spec().channels().count(), sound.spec().rate());
                    if rate != self.rate || count == 0 {
                        return Err(damaged().into());
                    }
                    self.samples.resize(sound.samples_interleaved(), f32::MID);
                    sound.copy_to_slice_interleaved(&mut self.samples);
                    let pcm = |v: f32| (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
                    if count > 2 {
                        out.extend(self.samples.chunks_exact(count).flat_map(two).map(pcm));
                    } else {
                        out.extend(self.samples.iter().copied().map(pcm));
                    }
                }
                Err(Error::DecodeError(_)) if bad < 200 => bad += 1,
                Err(e) => return Err(format!("{} ({e})", damaged())),
            }
        }
        Ok(())
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, String> {
        let time = Time::try_from_secs_f64(seconds.max(0.0)).unwrap_or_default();
        let to = SeekTo::Time { time, track_id: Some(self.track) };
        let went = self.format.seek(SeekMode::Coarse, to).map_err(|e| e.to_string())?;
        self.decoder.reset();
        Ok(self.base.and_then(|b| b.calc_time(went.actual_ts)).map_or(seconds, |t| t.as_secs_f64()))
    }
}

/// The name of a file without its ending.
pub fn name_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |n| n.0)
}

/// The songs in a folder, by name.
pub fn songs_in(folder: &Path) -> Vec<String> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let files = files.filter(|e| e.file_type().is_ok_and(|t| !t.is_dir())).filter_map(|e| e.file_name().into_string().ok());
    let mut all: Vec<String> = files.filter(|n| is_song(n) && !n.starts_with('.')).map(|n| format!("{}/{n}", folder.display()).replace("//", "/")).collect();
    all.sort_by_key(|p| p.to_lowercase());
    all
}

/// Writes all of a song into a WAV file. Returns how many samples each channel has, and the
/// loudest one.
pub fn convert(from: &str, to: &str) -> Result<(About, u64, u16), String> {
    use std::io::{BufWriter, Seek, SeekFrom, Write};
    let cannot = |e: std::io::Error| format!("{to}: {e}");
    open(from, |about, source| {
        let mut file = BufWriter::new(File::create(to).map_err(cannot)?);
        let (mut bytes, mut most, mut some) = (0u32, 0u16, Vec::new());
        file.write_all(&head(&about, 0)).map_err(cannot)?;
        loop {
            some.clear();
            source.more(&mut some)?;
            if some.is_empty() {
                break;
            }
            for s in &some {
                most = most.max(s.unsigned_abs());
                file.write_all(&s.to_le_bytes()).map_err(cannot)?;
            }
            bytes = bytes.checked_add(2 * some.len() as u32).filter(|b| *b < u32::MAX - 64).ok_or(say("The song is too long.", "เพลงยาวเกินไป"))?;
        }
        file.seek(SeekFrom::Start(0)).and_then(|_| file.write_all(&head(&about, bytes))).and_then(|()| file.flush()).map_err(cannot)?;
        let frames = u64::from(bytes) / 2 / about.channels as u64;
        Ok((about, frames, most))
    })?
}

/// The head of a WAV file with `bytes` of samples.
fn head(about: &About, bytes: u32) -> Vec<u8> {
    let (channels, rate) = (about.channels as u16, about.rate);
    let mut h = Vec::with_capacity(44);
    h.extend(b"RIFF");
    h.extend((bytes + 36).to_le_bytes());
    h.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    h.extend(channels.to_le_bytes());
    h.extend(rate.to_le_bytes());
    h.extend((rate * u32::from(channels) * 2).to_le_bytes());
    h.extend((channels * 2).to_le_bytes());
    h.extend(b"\x10\0data");
    h.extend(bytes.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_are_known_by_their_ending() {
        assert!(is_song("/a/B.MP3") && is_song("x.xm") && !is_song("mp3") && !is_song("/a.mp3/readme"));
        assert_eq!((name_of("/home/a.b.ogg"), name_of("x")), ("a.b", "x"));
    }

    #[test]
    fn more_channels_become_two() {
        let [l, r] = two(&[1.0, 0.0, 0.2, 0.0]);
        assert!(l > 0.7 && r > 0.0 && r < 0.1);
    }

    /// Files that are no songs are refused, whatever they are called.
    #[test]
    fn other_files_are_refused() {
        let folder = std::env::temp_dir().join(format!("player-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let noise: Vec<u8> = (0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for e in RECORDINGS.iter().chain(&TRACKERS) {
            for (n, data) in [&b""[..], b"RIFF", b"hello, this is a text", &noise].into_iter().enumerate() {
                let file = folder.join(format!("{n}.{e}"));
                std::fs::write(&file, data).unwrap();
                let got = open(&file.to_string_lossy().replace('\\', "/"), |_, s| {
                    let mut out = Vec::new();
                    (0..50).try_for_each(|_| {
                        out.clear();
                        s.more(&mut out)
                    })
                });
                // Noise may look like the start of an MP3 file. It must not crash or hang.
                assert!(got.is_err() || n == 3, "{e} {n}");
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
