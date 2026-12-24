//! From the pieces of a file to sound, at any speed and always as high as it was.

use opuscule::{Channels, SampleRate};
use symphonia::core::codecs::audio::well_known::{CODEC_ID_AAC, CODEC_ID_FLAC, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_VORBIS};
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::packet::Packet;

use crate::file::{Codec, Track};

/// The most that a packet of Opus holds in one channel: 120 ms.
const OPUS: usize = 5760;

/// A new decoder is also how one begins again.
fn opus(channels: usize) -> Box<opuscule::Decoder> {
    Box::new(opuscule::Decoder::new(SampleRate::Hz48000, if channels == 1 { Channels::Mono } else { Channels::Stereo }))
}

enum Engine {
    /// `true`: the pieces are cut at any place and have to be put together first.
    Packets(Box<dyn AudioDecoder>, bool),
    Opus(Box<opuscule::Decoder>, usize),
    Pcm(u32),
}

pub struct Decoder {
    engine: Engine,
    rate: u32,
    channels: usize,
    /// What is left of the pieces so far.
    rest: Vec<u8>,
    /// Samples before two channels are made of them.
    raw: Vec<f32>,
}

/// How long a frame of MPEG sound is, from its head.
fn frame_size(h: &[u8]) -> Option<usize> {
    if h[0] != 0xff || h[1] & 0xe0 != 0xe0 {
        return None;
    }
    let (version, layer, rate, step) = (h[1] >> 3 & 3, h[1] >> 1 & 3, usize::from(h[2] >> 4), usize::from(h[2] >> 2 & 3));
    if version == 1 || !(1..=2).contains(&layer) || !(1..15).contains(&rate) || step == 3 {
        return None;
    }
    const II: [usize; 15] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384];
    const III: [usize; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const LOW: [usize; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let is_first = version == 3;
    let bits = match (is_first, layer) {
        (true, 2) => II,
        (true, _) => III,
        _ => LOW,
    }[rate];
    let samples = [44_100, 48_000, 32_000][step] >> [2, 0, 1, 0][usize::from(version)];
    let part = if layer == 1 && !is_first { 72 } else { 144 };
    Some(part * bits * 1000 / samples + usize::from(h[2] >> 1 & 1))
}

impl Decoder {
    /// `None` if the track has no sound that can be read.
    pub fn new(t: &Track) -> Option<Self> {
        let codec = *t.codec.as_ref().ok()?;
        let id = match codec {
            Codec::Aac => Some(CODEC_ID_AAC),
            Codec::Mp2 => Some(CODEC_ID_MP2),
            Codec::Mp3 => Some(CODEC_ID_MP3),
            Codec::Flac => Some(CODEC_ID_FLAC),
            Codec::Vorbis => Some(CODEC_ID_VORBIS),
            _ => None,
        };
        let channels = t.channels.clamp(1, 8) as usize;
        let engine = match (codec, id) {
            (_, Some(id)) => {
                let mut p = AudioCodecParameters::new();
                p.for_codec(id).with_sample_rate(t.rate);
                if !t.head.is_empty() {
                    // Before the description itself FLAC may have its name and the head of the block.
                    let head = t.head.strip_prefix(b"fLaC").map_or(&t.head[..], |h| h.get(4..38).unwrap_or(h));
                    p.with_extra_data(head.into());
                }
                let d = symphonia::default::get_codecs().make_audio_decoder(&p, &AudioDecoderOptions::default()).ok()?;
                Engine::Packets(d, matches!(codec, Codec::Mp2 | Codec::Mp3))
            }
            (Codec::Opus, _) if channels <= 2 => Engine::Opus(opus(channels), channels),
            (Codec::Pcm, _) if matches!(t.bits, 8 | 16 | 24 | 32) => Engine::Pcm(t.bits),
            _ => return None,
        };
        let rate = if codec == Codec::Opus { 48_000 } else { t.rate };
        Some(Self { engine, rate, channels, rest: Vec::new(), raw: Vec::new() })
    }

    /// Samples in a second of what came last.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn reset(&mut self) {
        self.rest.clear();
        match &mut self.engine {
            Engine::Packets(d, _) => d.reset(),
            Engine::Opus(d, channels) => *d = opus(*channels),
            Engine::Pcm(_) => {}
        }
    }

    /// Adds the sound of a piece to `out`, left and right in turn. A damaged piece adds nothing.
    pub fn push(&mut self, data: &[u8], out: &mut Vec<f32>) {
        match &mut self.engine {
            Engine::Packets(d, is_loose) => {
                if !*is_loose {
                    (self.rate, self.channels) = packet(&mut **d, data, &mut self.raw).unwrap_or((self.rate, self.channels));
                    return two(&self.raw, self.channels, out);
                }
                self.rest.extend(data);
                let mut at = 0;
                while let Some(h) = self.rest.get(at..at + 4) {
                    let Some(size) = frame_size(h) else {
                        at += 1;
                        continue;
                    };
                    let Some(frame) = self.rest.get(at..at + size) else { break };
                    if let Some(got) = packet(&mut **d, frame, &mut self.raw) {
                        (self.rate, self.channels) = got;
                        two(&self.raw, self.channels, out);
                    }
                    at += size;
                }
                self.rest.drain(..at);
            }
            Engine::Opus(d, channels) => {
                self.raw.resize(OPUS * *channels, 0.0);
                if let (false, Ok(n)) = (data.is_empty(), d.decode(Some(data), &mut self.raw, false)) {
                    two(&self.raw[..n * *channels], *channels, out);
                }
            }
            Engine::Pcm(bits) => {
                let wide = *bits as usize / 8;
                let one = |b: &[u8]| match b {
                    [a] => (f32::from(*a) - 128.0) / 128.0,
                    // The high bytes come last.
                    b => f32::from(i16::from_le_bytes([b[b.len() - 2], b[b.len() - 1]])) / 32_768.0,
                };
                self.raw.clear();
                self.raw.extend(data.chunks_exact(wide).map(one));
                two(&self.raw, self.channels, out);
            }
        }
    }
}

/// Decodes one packet, and returns the rate and the channels.
fn packet(d: &mut dyn AudioDecoder, data: &[u8], raw: &mut Vec<f32>) -> Option<(u32, usize)> {
    raw.clear();
    let got = d.decode(&Packet::new(0, 0.into(), 0u64.into(), data)).ok()?;
    let spec = (got.spec().rate(), got.spec().channels().count());
    got.copy_to_vec_interleaved(raw);
    (spec.0 > 0 && spec.1 > 0).then_some(spec)
}

/// Makes two channels of any number.
fn two(raw: &[f32], channels: usize, out: &mut Vec<f32>) {
    for s in raw.chunks_exact(channels.max(1)) {
        let (left, right) = match s {
            [a] => (*a, *a),
            [a, b] => (*a, *b),
            [a, b, c] => (0.6 * a + 0.4 * c, 0.6 * b + 0.4 * c),
            [a, b, c, d] => (0.6 * a + 0.4 * c, 0.6 * b + 0.4 * d),
            // Front, middle and back. The deep channel is left out.
            [a, b, c, .., y, z] => (0.45 * a + 0.3 * c + 0.3 * y, 0.45 * b + 0.3 * c + 0.3 * z),
            [] => (0.0, 0.0),
        };
        out.extend([left, right]);
    }
}

/// Makes sound faster or slower without making it higher or lower: it takes short parts and lays
/// them over each other where they fit best.
pub struct Stretch {
    rate: u32,
    /// Sound that waits, left and right in turn.
    input: Vec<f32>,
    /// What the last part would go on with.
    tail: Vec<f32>,
}

impl Stretch {
    pub fn new(rate: u32) -> Self {
        Self { rate, input: Vec::new(), tail: Vec::new() }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn input(&mut self) -> &mut Vec<f32> {
        &mut self.input
    }

    /// Samples of each channel in a block, about 20 ms.
    fn block(&self) -> usize {
        (self.rate as usize / 50).max(1)
    }

    /// The next block and how many samples of the input it stands for, if there is enough.
    pub fn take(&mut self, speed: f64) -> Option<(Vec<f32>, usize)> {
        let n = self.block();
        let have = self.input.len() / 2;
        if (speed - 1.0).abs() < 1e-3 {
            if have < n {
                return None;
            }
            let mut out: Vec<f32> = self.input.drain(..2 * n).collect();
            let tail = std::mem::take(&mut self.tail);
            if tail.len() == out.len() {
                fade(&mut out, &tail);
            }
            return Some((out, n));
        }
        let reach = n / 2;
        let step = ((n as f64 * speed) as usize).max(1);
        if have < (2 * n + reach).max(step) {
            return None;
        }
        let at = if self.tail.len() == 2 * n { best(&self.tail, &self.input, reach) } else { 0 };
        let mut out = self.input[2 * at..2 * (at + n)].to_vec();
        if self.tail.len() == 2 * n {
            fade(&mut out, &self.tail);
        }
        self.tail.clear();
        self.tail.extend_from_slice(&self.input[2 * (at + n)..2 * (at + 2 * n)]);
        self.input.drain(..2 * step);
        Some((out, step))
    }

    /// What is left at the end of a file.
    pub fn rest(&mut self) -> Option<(Vec<f32>, usize)> {
        self.tail.clear();
        let out = std::mem::take(&mut self.input);
        let n = out.len() / 2;
        (n > 0).then_some((out, n))
    }
}

/// Goes from `before` over to `out`.
fn fade(out: &mut [f32], before: &[f32]) {
    let n = out.len() as f32;
    for (i, (o, b)) in out.iter_mut().zip(before).enumerate() {
        let part = i as f32 / n;
        *o = *o * part + b * (1.0 - part);
    }
}

/// Where the input goes on most like `tail`. Every fourth sample tells enough.
fn best(tail: &[f32], input: &[f32], reach: usize) -> usize {
    let like = |at: usize| {
        let (mut sum, mut power) = (0.0f32, 1e-6f32);
        for (a, b) in tail.as_chunks::<8>().0.iter().zip(input[2 * at..].as_chunks::<8>().0) {
            let (a, b) = (a[0] + a[1], b[0] + b[1]);
            sum += a * b;
            power += b * b;
        }
        sum / power.sqrt()
    };
    let better = |a: (usize, f32), b: (usize, f32)| if b.1 > a.1 { b } else { a };
    let rough = (0..=reach).step_by(4).map(|i| (i, like(i))).fold((0, f32::MIN), better).0;
    (rough.saturating_sub(3)..=(rough + 3).min(reach)).map(|i| (i, like(i))).fold((0, f32::MIN), better).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_of_mpeg_sound_have_their_size() {
        // 128 kbit/s at 44100 Hz, with and without the byte more; Layer II with 192 kbit/s.
        assert_eq!(frame_size(&[0xff, 0xfb, 0x90, 0]), Some(417));
        assert_eq!(frame_size(&[0xff, 0xfb, 0x92, 0]), Some(418));
        assert_eq!(frame_size(&[0xff, 0xfd, 0xa4, 0]), Some(576));
        // MPEG-2 with 64 kbit/s at 22050 Hz.
        assert_eq!(frame_size(&[0xff, 0xf3, 0x80, 0]), Some(208));
        for bad in [[0xff, 0xfb, 0xf0, 0], [0xff, 0xfb, 0x9c, 0], [0xff, 0xeb, 0x90, 0], [0xff, 0xff, 0x90, 0], [0, 0xfb, 0x90, 0]] {
            assert_eq!(frame_size(&bad), None);
        }
    }

    #[test]
    fn plain_samples_are_read() {
        let mut t = Track { codec: Ok(Codec::Pcm), head: Vec::new(), width: 0, height: 0, rate: 8000, channels: 1, bits: 8 };
        let mut read = |channels: u32, bits: u32, data: &[u8]| {
            (t.channels, t.bits) = (channels, bits);
            let mut out = Vec::new();
            Decoder::new(&t).unwrap().push(data, &mut out);
            out
        };
        assert_eq!(read(1, 8, &[128, 255]), [0.0, 0.0, 127.0 / 128.0, 127.0 / 128.0]);
        assert_eq!(read(2, 16, &[0, 0x40, 0, 0xc0, 1]), [0.5, -0.5]);
        assert_eq!(read(2, 24, &[9, 0, 0x40, 9, 0, 0xc0]), [0.5, -0.5]);
    }

    /// How often a tone goes up through zero in a second.
    fn height(sound: &[f32], rate: u32) -> f64 {
        let left: Vec<f32> = sound.iter().step_by(2).copied().collect();
        let ups = left.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        ups as f64 * f64::from(rate) / left.len() as f64
    }

    #[test]
    fn a_tone_keeps_its_height_at_any_speed() {
        let rate = 48_000;
        let tone = |n: usize| (0..n).flat_map(|i| [(i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5; 2]);
        for speed in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
            let mut s = Stretch::new(rate);
            s.input().extend(tone(rate as usize * 2));
            let (mut out, mut used) = (Vec::new(), 0);
            while let Some((o, n)) = s.take(speed) {
                out.extend(o);
                used += n;
            }
            let long = used as f64 / (out.len() / 2) as f64;
            assert!((long - speed).abs() < 0.01, "{speed}: {long}");
            assert!((height(&out, rate) - 440.0).abs() < 6.0, "{speed}: {}", height(&out, rate));
            // Nothing jumps where two parts meet.
            let most = out.iter().step_by(2).zip(out.iter().skip(2).step_by(2)).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(most < 0.06, "{speed}: {most}");
        }
    }

    #[test]
    fn the_end_is_not_lost() {
        let mut s = Stretch::new(8000);
        s.input().extend([0.1; 20]);
        assert_eq!(s.take(1.0), None);
        assert_eq!(s.rest().map(|r| (r.0.len(), r.1)), Some((20, 10)));
        assert_eq!(s.rest(), None);
    }
}
