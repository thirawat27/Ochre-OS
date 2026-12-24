//! Opus for Symphonia, which reads the files that hold it but does not decode it. The sound comes
//! from `opuscule`; the head of the stream (RFC 7845), the order of the channels and the gain are
//! done here.

use opuscule::{Decoder, MsDecoder, SampleRate};
use symphonia::core::audio::{AsGenericAudioBufferRef, AudioBuffer, AudioMut, AudioSpec, Channels, GenericAudioBufferRef};
use symphonia::core::codecs::CodecInfo;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions, FinalizeResult};
use symphonia::core::codecs::registry::{RegisterableAudioDecoder, SupportedAudioCodec};
use symphonia::core::errors::{Result, decode_error, unsupported_error};
use symphonia::core::packet::PacketRef;

/// Opus has no other one.
pub const RATE: u32 = 48_000;
/// After a jump the decoder needs 80 ms before it sounds right.
pub const EARLY: u32 = RATE / 25 * 2;
/// 120 ms, the longest packet.
const MOST: usize = 5760;

static CODEC: [SupportedAudioCodec; 1] = [SupportedAudioCodec { id: CODEC_ID_OPUS, info: CodecInfo { short_name: "opus", long_name: "Opus", profiles: &[] } }];

/// What stands before the sound.
#[derive(Debug, PartialEq)]
struct Head {
    channels: usize,
    /// Samples at the start that are not part of the sound.
    skip: u16,
    /// How much louder, in 1/256 dB.
    gain: i16,
    streams: usize,
    /// So many streams, the first ones, have two channels.
    pairs: usize,
    /// Which decoded channel is heard in each channel.
    map: Vec<u8>,
}

impl Head {
    fn read(data: &[u8]) -> Option<Self> {
        let data = data.strip_prefix(b"OpusHead")?;
        let (fixed, rest) = data.split_first_chunk::<11>()?;
        // MP4 has the same fields as version 0, with the high byte first.
        let number = |at: usize| if fixed[0] == 0 { u16::from_be_bytes([fixed[at], fixed[at + 1]]) } else { u16::from_le_bytes([fixed[at], fixed[at + 1]]) };
        let channels = usize::from(fixed[1]);
        let (streams, pairs, map) = match (fixed[10], channels) {
            (0, 1 | 2) => (1, channels - 1, vec![0, 1][..channels].to_vec()),
            (1, 1..=8) => (usize::from(*rest.first()?), usize::from(*rest.get(1)?), rest.get(2..2 + channels)?.to_vec()),
            _ => return None,
        };
        let is_right = (1..=8).contains(&streams) && pairs <= streams && map.iter().all(|m| *m == 255 || usize::from(*m) < streams + pairs);
        is_right.then(|| Self { channels, skip: number(2), gain: number(8) as i16, streams, pairs, map })
    }
}

/// Samples at the start of a stream that are not part of the sound.
pub fn skip(params: &AudioCodecParameters) -> u32 {
    params.extra_data.as_deref().and_then(Head::read).map_or(0, |h| h.skip.into())
}

/// The decoders of the streams, as they are before the first packet.
fn fresh(all: &MsDecoder) -> Vec<Decoder> {
    (0..all.nb_streams()).map(|i| Decoder::new(SampleRate::Hz48000, all.stream_channels(i))).collect()
}

pub struct Opus {
    params: AudioCodecParameters,
    head: Head,
    trims: bool,
    all: MsDecoder,
    streams: Vec<Decoder>,
    /// The channels as the file has them, side by side.
    sound: Vec<f32>,
    buf: AudioBuffer<f32>,
}

impl Opus {
    fn new(params: &AudioCodecParameters, options: &AudioDecoderOptions) -> Result<Self> {
        let Some(head) = params.extra_data.as_deref().and_then(Head::read) else {
            return unsupported_error("opus: head of the stream");
        };
        let Ok(all) = MsDecoder::new(head.channels, head.streams, head.pairs, &head.map) else {
            return unsupported_error("opus: channels");
        };
        let channels = Channels::Discrete(head.channels as u16);
        let mut params = params.clone();
        params.with_sample_rate(RATE).with_channels(channels.clone());
        let buf = AudioBuffer::new(AudioSpec::new(RATE, channels), MOST);
        let sound = vec![0.0; MOST * head.channels];
        Ok(Self { params, head, trims: options.gapless, streams: fresh(&all), all, sound, buf })
    }

    fn sound(&mut self, packet: &[u8]) -> Option<()> {
        // Nothing at all would mean to the decoder that a packet was lost.
        let packet = Some(packet).filter(|p| !p.is_empty())?;
        let count = self.all.decode(&mut self.streams, Some(packet), &mut self.sound, false).ok()?;
        self.buf.render_uninit(Some(count));
        let gain = 10f32.powf(f32::from(self.head.gain) / (20.0 * 256.0));
        for i in 0..self.head.channels {
            // The order is left, middle, right with these numbers of channels. Here left and right
            // come first.
            let place = match (self.head.channels, i) {
                (3 | 5.., 1) => 2,
                (3 | 5.., 2) => 1,
                _ => i,
            };
            for (out, frame) in self.buf.plane_mut(place)?.iter_mut().zip(self.sound.chunks_exact(self.head.channels)) {
                *out = frame[i] * gain;
            }
        }
        Some(())
    }
}

impl AudioDecoder for Opus {
    fn reset(&mut self) {
        self.streams = fresh(&self.all);
    }

    fn codec_info(&self) -> &CodecInfo {
        &CODEC[0].info
    }

    fn codec_params(&self) -> &AudioCodecParameters {
        &self.params
    }

    fn decode_ref(&mut self, packet: &PacketRef<'_>) -> Result<GenericAudioBufferRef<'_>> {
        self.buf.clear();
        if self.sound(packet.data).is_none() {
            self.buf.clear();
            return decode_error("opus: invalid packet");
        }
        if self.trims {
            self.buf.trim(packet.trim_start.get() as usize, packet.trim_end.get() as usize);
        }
        Ok(self.buf.as_generic_audio_buffer_ref())
    }

    fn finalize(&mut self) -> FinalizeResult {
        FinalizeResult::default()
    }

    fn last_decoded(&self) -> GenericAudioBufferRef<'_> {
        self.buf.as_generic_audio_buffer_ref()
    }
}

impl RegisterableAudioDecoder for Opus {
    fn try_registry_new(params: &AudioCodecParameters, options: &AudioDecoderOptions) -> Result<Box<dyn AudioDecoder>> {
        Ok(Box::new(Self::new(params, options)?))
    }

    fn supported_codecs() -> &'static [SupportedAudioCodec] {
        &CODEC
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_are_checked() {
        let stereo = b"OpusHead\x01\x02\x38\x01\x80\xbb\0\0\x00\xff\0";
        let head = Head::read(stereo).unwrap();
        assert_eq!((head.channels, head.skip, head.gain, head.streams, head.pairs), (2, 312, -256, 1, 1));
        // From MP4.
        assert_eq!(Head::read(b"OpusHead\0\x01\x01\x38\0\0\xbb\x80\0\0\0").unwrap().skip, 312);
        let six = b"OpusHead\x01\x06\x38\x01\x80\xbb\0\0\0\0\x01\x04\x02\0\x04\x01\x02\x03\x05";
        assert_eq!(Head::read(six).unwrap().map, [0, 4, 1, 2, 3, 5]);
        // Cut off, a channel that is not there, no channels, ambisonics.
        let mut wrong = six.to_vec();
        wrong[21] = 9;
        for bad in [&six[..24], &wrong, b"OpusHead\x01\0\0\0\0\0\0\0\0\0\0", b"OpusHead\x01\x04\0\0\0\0\0\0\0\0\x02\x04\0\0\x01\x02\x03"] {
            assert_eq!(Head::read(bad), None);
        }
    }
}
