//! Songs: from a file to samples. Symphonia reads recordings, and xmrsplayer the music of trackers.

use std::fs::File;
use std::path::Path;
use std::sync::LazyLock;

use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::well_known::{CODEC_ID_AAC, CODEC_ID_OPUS};
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::Limit;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::well_known::{FORMAT_ID_ISOMP4, FORMAT_ID_MKV, FORMAT_ID_OGG};
use symphonia::core::formats::{Attachment, FormatOptions, FormatReader, SeekMode, SeekTo, Track, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTag, StandardVisualKey};
use symphonia::core::packet::Packet;
use symphonia::core::units::{Time, TimeBase, Timestamp};
use xmrs::prelude::Module;
use xmrsplayer::prelude::XmrsPlayer;

use crate::{head, opus, say};

/// Endings of recordings.
pub const RECORDINGS: [&str; 17] = ["mp3", "flac", "ogg", "oga", "wav", "mp2", "aif", "aiff", "m4a", "m4b", "mp4", "aac", "opus", "webm", "weba", "mkv", "mka"];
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

pub fn damaged() -> &'static str {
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

static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut all = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut all);
    all.register_audio_decoder::<opus::Opus>();
    all
});

fn wrong(e: Error) -> String {
    match e {
        Error::IoError(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => format!("{}: {e}", say("Cannot read the file", "อ่านไฟล์ไม่ได้")),
        e => format!("{} ({e})", damaged()),
    }
}

fn read(path: &str) -> Result<Box<dyn FormatReader>, String> {
    let file = File::open(path).map_err(|e| wrong(Error::IoError(e)))?;
    let mut hint = Hint::new();
    if let Some(e) = ending(path) {
        hint.with_extension(&e);
    }
    let tags = MetadataOptions::default().limit_visual_bytes(Limit::Maximum(MOST_PICTURE));
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    symphonia::default::get_probe().probe(&hint, stream, FormatOptions::default(), tags).map_err(wrong)
}

fn sound_of(track: &Track) -> Option<&AudioCodecParameters> {
    track.codec_params.as_ref()?.audio()
}

/// HE-AAC is AAC with half the rate and something that describes the high notes. The decoder does
/// not know that and refuses such a file, so it is told about the first part only.
fn base_of_aac(params: &mut AudioCodecParameters) {
    let Some(data) = params.extra_data.as_deref().filter(|_| params.codec == CODEC_ID_AAC) else { return };
    let mut bits = data.iter().chain(&[0; 16]).take(16).fold(0, |n, b| n << 8 | u128::from(*b));
    let mut take = |n: u32| {
        let v = bits >> (128 - n);
        bits <<= n;
        v
    };
    // The kind of sound: 5 and 29 are the two kinds of HE-AAC, 2 is AAC.
    if !matches!(take(5), 5 | 29) {
        return;
    }
    let (rate, own_rate) = match take(4) {
        15 => (15, Some(take(24))),
        n => (n, None),
    };
    let channels = take(4);
    if take(4) == 15 {
        take(24);
    }
    if take(5) != 2 {
        return;
    }
    let (n, length) = own_rate.map_or((2 << 4 | rate, 9), |own| ((2 << 4 | rate) << 24 | own, 33));
    let n = (n << 4 | channels) << 3 | take(3);
    params.extra_data = Some((n << (128 - length - 7)).to_be_bytes()[..5].into());
}

/// No packet has more samples than this.
const LONGEST: u64 = 65_536;

struct Recording {
    path: String,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    base: Option<TimeBase>,
    rate: u32,
    channels: usize,
    samples: Vec<f32>,
    /// Exact places are found by leaving out samples. Other files go to the next packet.
    exact: bool,
    /// The first packet, in the units of the track.
    first: i64,
    /// Where the sound starts, in the same units.
    start: i64,
    /// So many samples there are, when it does not go on to the end of the file.
    length: Option<u64>,
    seconds: Option<f64>,
    /// The sound that is wanted next, in samples from the start. What comes before is left out.
    wanted: Option<u64>,
    /// Samples that still come, if that is known.
    left: Option<u64>,
    /// It is in a later one of several streams in a row.
    later: bool,
}

impl Recording {
    fn open(path: &str) -> Result<(About, Self), String> {
        let mut format = read(path)?;
        let mut about = About::default();
        let mut note = None;
        while let Some(m) = format.metadata().pop() {
            about.learn(&m);
            note = note.or(apple_note(&m));
        }
        if let Some(m) = format.metadata().current() {
            about.learn(m);
            note = note.or(apple_note(m));
        }
        for a in format.attachments() {
            if let Attachment::File(f) = a
                && f.media_type.as_deref().is_some_and(|t| t.starts_with("image/"))
                && f.data.len() <= MOST_PICTURE
                && about.cover.is_none()
            {
                about.cover = Some(f.data.to_vec());
            }
        }
        let info = *format.format_info();
        let mut file = File::open(path).ok();
        if info.format == FORMAT_ID_MKV && about.title.is_none() {
            about.title = file.as_mut().and_then(head::title).and_then(|t| clean(&t));
        }
        let (track, decoder) = choose(format.as_ref())?;
        let (rate, channels) = kind_of(decoder.as_ref())?;
        let base = track.time_base;
        let params = sound_of(track);
        let first = track.start_ts.get();
        let mut start = first;
        let mut length = None;
        let is_opus = params.is_some_and(|p| p.codec == CODEC_ID_OPUS);
        let skip = params.filter(|_| is_opus).map_or(0, opus::skip);
        match info.format {
            FORMAT_ID_ISOMP4 => {
                let units = base.map_or(rate, |b| (f64::from(b.denom.get()) / f64::from(b.numer.get())) as u32);
                let part = file.as_mut().and_then(|f| head::part(f, track.id)).or_else(|| head::note(&note?, units));
                (start, length) = part.map_or((skip.into(), None), |p| (p.start, p.seconds));
            }
            // Their times count without what is left out.
            FORMAT_ID_MKV => start = 0,
            _ => start += i64::from(skip),
        }
        let time = |ts: i64| base.and_then(|b| b.calc_time(Timestamp::new(ts))).map(|t| t.as_secs_f64());
        let whole = track.duration.and_then(|d| i64::try_from(d.get()).ok());
        let whole = if info.format == FORMAT_ID_MKV {
            let media = format.media_info();
            media.duration.zip(media.time_base).and_then(|(d, b)| b.calc_duration(d)).map(|t| t.as_secs_f64())
        } else {
            whole.and_then(|w| time(w - if is_opus || info.format == FORMAT_ID_ISOMP4 { start } else { 0 }))
        };
        // Lists of edits may promise more than there is.
        let length = length.map(|l: f64| whole.map_or(l, |w| l.min(w)));
        let seconds = length.or(whole).filter(|s| *s > 0.0);
        let sound = match channels {
            1 => say("Mono", "โมโน").to_owned(),
            2 => say("Stereo", "สเตอริโอ").to_owned(),
            n => format!("{n} {}", say("channels", "ช่องเสียง")),
        };
        let name = match info.format {
            FORMAT_ID_ISOMP4 => "MP4".to_owned(),
            FORMAT_ID_MKV => if ending(path).is_some_and(|e| e.starts_with("web")) { "WebM" } else { "Matroska" }.to_owned(),
            _ => info.short_name.to_uppercase(),
        };
        let coder = decoder.codec_info().short_name.to_uppercase();
        about.detail = if name == coder { format!("{name} · {rate} Hz · {sound}") } else { format!("{name} ({coder}) · {rate} Hz · {sound}") };
        (about.rate, about.channels, about.seconds) = (rate, channels.min(2), seconds);
        let exact = base.is_some() && (is_opus || matches!(info.format, FORMAT_ID_ISOMP4 | FORMAT_ID_MKV));
        let length = length.map(|s| (s * f64::from(rate)).round() as u64);
        let track = track.id;
        let new = Self {
            path: path.to_owned(),
            format,
            decoder,
            track,
            base,
            rate,
            channels,
            samples: Vec::new(),
            exact,
            first: if matches!(info.format, FORMAT_ID_ISOMP4 | FORMAT_ID_MKV) { 0 } else { first },
            start,
            length,
            seconds,
            wanted: exact.then_some(0),
            left: length,
            later: false,
        };
        Ok((about, new))
    }

    /// Where a packet starts, in samples from the start of the sound.
    fn place(&self, packet: &Packet) -> i64 {
        let time = |ts| self.base.and_then(|b| b.calc_time(ts)).map_or(0.0, |t: Time| t.as_secs_f64());
        ((time(packet.pts) - time(Timestamp::new(self.start))) * f64::from(self.rate)).round() as i64
    }

    /// Samples that the decoder needs before its sound is right.
    fn early(&self) -> u64 {
        u64::from(if self.decoder.codec_params().codec == CODEC_ID_OPUS { opus::EARLY } else { 2048 })
    }

    /// Several streams may stand in a row in an Ogg file. They play on as long as they are of the
    /// same kind.
    fn next_stream(&mut self) -> Result<(), String> {
        let (track, decoder) = choose(self.format.as_ref())?;
        if kind_of(decoder.as_ref())? != (self.rate, self.channels) {
            return Err(damaged().into());
        }
        let skip = sound_of(track).map_or(0, opus::skip);
        self.first = track.start_ts.get();
        (self.start, self.track, self.base) = (track.start_ts.get() + i64::from(skip), track.id, track.time_base);
        (self.decoder, self.later, self.wanted) = (decoder, true, self.exact.then_some(0));
        Ok(())
    }

    /// Goes to a sample of the sound.
    fn go(&mut self, to: u64) -> Result<(), String> {
        // The decoder needs a little more, also of what is left out at the start.
        let from = Time::try_from_secs_f64((to as f64 - self.early() as f64) / f64::from(self.rate));
        let ts = from.and_then(|t| self.base?.calc_timestamp(t)?.get().checked_add(self.start));
        let ts = ts.ok_or_else(|| damaged().to_owned())?.max(self.first);
        // Several tracks in an Ogg file make Symphonia look for ever.
        let is_safe = self.format.format_info().format != FORMAT_ID_OGG || self.format.tracks().iter().filter(|t| t.codec_params.is_some()).count() == 1;
        let went = if is_safe && !self.later {
            let place = SeekTo::Timestamp { ts: Timestamp::new(ts), track_id: self.track };
            self.format.seek(SeekMode::Coarse, place).ok().filter(|w| w.actual_ts.get() <= ts)
        } else {
            None
        };
        // A Matroska file without a list of places only goes forward: from its start again.
        if went.is_none() {
            self.format = read(&self.path)?;
            let (track, decoder) = choose(self.format.as_ref())?;
            if self.later {
                self.first = track.start_ts.get();
                self.start = self.first + i64::from(sound_of(track).map_or(0, opus::skip));
            }
            (self.track, self.decoder, self.base, self.later) = (track.id, decoder, track.time_base, false);
        }
        self.decoder.reset();
        (self.wanted, self.left) = (Some(to), self.length.map(|l| l.saturating_sub(to)));
        Ok(())
    }
}

/// The track that plays, and what decodes it: the first one that can be decoded.
fn choose(format: &dyn FormatReader) -> Result<(&Track, Box<dyn AudioDecoder>), String> {
    let mut first = None;
    for track in format.default_track(TrackType::Audio).into_iter().chain(format.tracks()) {
        let Some(mut params) = sound_of(track).cloned() else { continue };
        base_of_aac(&mut params);
        match CODECS.make_audio_decoder(&params, &AudioDecoderOptions::default()) {
            Ok(decoder) => return Ok((track, decoder)),
            Err(e) => _ = first.get_or_insert(e),
        }
    }
    Err(first.map_or_else(|| damaged().into(), wrong))
}

/// The rate and the number of channels that a decoder gives.
fn kind_of(decoder: &dyn AudioDecoder) -> Result<(u32, usize), String> {
    let params = decoder.codec_params();
    let (rate, count) = (params.sample_rate.unwrap_or(44_100), params.channels.as_ref().map_or(2, |c| c.count()));
    if (1_000..=384_000).contains(&rate) && count > 0 { Ok((rate, count)) } else { Err(damaged().into()) }
}

fn apple_note(m: &MetadataRevision) -> Option<String> {
    m.media.tags.iter().find(|t| t.raw.key.ends_with("iTunSMPB")).map(|t| t.raw.value.to_string())
}

fn clean(s: &str) -> Option<String> {
    Some(s.trim_matches(['\0', ' ', '\n']).to_owned()).filter(|s| !s.is_empty())
}

impl About {
    fn learn(&mut self, m: &MetadataRevision) {
        let mut album_artist = None;
        for tag in m.media.tags.iter().filter_map(|t| t.std.as_ref()) {
            match tag {
                StandardTag::TrackTitle(t) => self.title = clean(t).or(self.title.take()),
                StandardTag::Artist(t) => self.artist = clean(t).or(self.artist.take()),
                StandardTag::AlbumArtist(t) => album_artist = clean(t),
                StandardTag::Album(t) => self.album = clean(t).or(self.album.take()),
                _ => {}
            }
        }
        // Matroska files often name the artist of the whole file only.
        self.artist = self.artist.take().or(album_artist);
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
        while out.is_empty() && self.left != Some(0) {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(()),
                // A file that was cut off plays as far as it goes.
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(Error::ResetRequired) => {
                    self.next_stream()?;
                    continue;
                }
                Err(e) => return Err(format!("{} ({e})", damaged())),
            };
            if packet.track_id != self.track {
                continue;
            }
            let place = self.place(&packet);
            // Packets do not always say how long they are.
            if self.wanted.is_some_and(|w| place.saturating_add_unsigned(self.early() + LONGEST) < w as i64) {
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
                    let mut some = self.samples.as_slice();
                    if let Some(w) = self.wanted {
                        let gone = usize::try_from(w as i64 - place).unwrap_or(0).saturating_mul(count);
                        some = some.get(gone..).unwrap_or(&[]);
                        if some.is_empty() {
                            continue;
                        }
                        self.wanted = None;
                    }
                    if let Some(left) = &mut self.left {
                        some = &some[..some.len().min(usize::try_from(*left).unwrap_or(usize::MAX).saturating_mul(count))];
                        *left -= (some.len() / count) as u64;
                    }
                    let pcm = |v: f32| (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
                    if count > 2 {
                        out.extend(some.chunks_exact(count).flat_map(two).map(pcm));
                    } else {
                        out.extend(some.iter().copied().map(pcm));
                    }
                }
                Err(Error::DecodeError(_) | Error::IoError(_)) if bad < 200 => bad += 1,
                Err(e) => return Err(format!("{} ({e})", damaged())),
            }
        }
        Ok(())
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, String> {
        if self.exact {
            // At the very end there is nothing to go to.
            let seconds = self.seconds.map_or(seconds, |s| seconds.min(s - 0.05)).max(0.0);
            self.go((seconds * f64::from(self.rate)) as u64)?;
            return Ok(seconds);
        }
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
