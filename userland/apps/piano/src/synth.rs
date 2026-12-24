//! Makes the sound: up to sixteen notes at a time, each from a few sine waves that fade.

use std::f32::consts::TAU;

pub const RATE: u32 = 48_000;
/// The lowest and the highest note, C2 and C7, in the numbers of MIDI.
pub const LOWEST: u8 = 36;
pub const HIGHEST: u8 = 96;
const MOST_NOTES: usize = 16;
const WAVES: usize = 7;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sound {
    #[default]
    Piano,
    Organ,
    Bells,
}

pub const SOUNDS: [(&str, Sound); 3] = [("Piano", Sound::Piano), ("Organ", Sound::Organ), ("Bells", Sound::Bells)];

impl Sound {
    /// Each wave: how many times as high as the note, how loud, and how much of it is left after a
    /// second.
    fn waves(self, note: u8) -> [(f32, f32, f32); WAVES] {
        // High strings stop sooner.
        let high = f32::from(note - LOWEST) / f32::from(HIGHEST - LOWEST);
        match self {
            Self::Piano => std::array::from_fn(|i| {
                let n = i as f32 + 1.0;
                let loud = [1.0, 0.62, 0.36, 0.22, 0.12, 0.08, 0.04][i] * (1.0 - 0.7 * high * (n - 1.0) / 6.0);
                // Strings are stiff, so their upper waves are a little too high.
                (n * (1.0 + 0.0004 * n * n).sqrt(), loud, (0.5 - 0.35 * high) / n.powf(1.3))
            }),
            Self::Organ => [(0.5, 0.4, 1.0), (1.0, 1.0, 1.0), (1.5, 0.35, 1.0), (2.0, 0.6, 1.0), (3.0, 0.3, 1.0), (4.0, 0.3, 1.0), (6.0, 0.12, 1.0)],
            Self::Bells => [(1.0, 1.0, 0.35), (2.76, 0.5, 0.12), (5.4, 0.25, 0.03), (8.93, 0.1, 0.005), (0.5, 0.2, 0.4), (2.0, 0.1, 0.2), (4.2, 0.08, 0.05)],
        }
    }

    /// Seconds until a note that was let go is silent.
    fn end(self) -> f32 {
        match self {
            Self::Piano => 0.18,
            Self::Organ => 0.06,
            Self::Bells => 1.2,
        }
    }
}

struct Note {
    note: u8,
    held: bool,
    /// Phase, its step, loudness, and what it loses with each sample.
    waves: [[f32; 4]; WAVES],
    /// Rises at the start and falls at the end, so that nothing clicks.
    level: f32,
    fall: f32,
}

/// All notes that can be heard.
#[derive(Default)]
pub struct Synth {
    notes: Vec<Note>,
    pub sound: Sound,
}

impl Synth {
    pub fn press(&mut self, note: u8) {
        let note = note.clamp(LOWEST, HIGHEST);
        self.release(note);
        if self.notes.len() >= MOST_NOTES {
            // The oldest makes room, one that was let go before one that is held.
            let old = self.notes.iter().position(|n| !n.held).unwrap_or(0);
            self.notes.remove(old);
        }
        let rate = RATE as f32;
        let pitch = 440.0 * 2f32.powf((f32::from(note) - 69.0) / 12.0);
        let waves = self.sound.waves(note).map(|(times, loud, left)| {
            let step = pitch * times / rate;
            // What is too high for the rate would come out as another tone.
            [0.0, step, if step < 0.45 { loud } else { 0.0 }, left.powf(1.0 / rate)]
        });
        self.notes.push(Note { note, held: true, waves, level: 0.0, fall: 1.0 / (self.sound.end() * rate) });
    }

    pub fn release(&mut self, note: u8) {
        self.notes.iter_mut().filter(|n| n.note == note).for_each(|n| n.held = false);
    }

    pub fn release_all(&mut self) {
        self.notes.iter_mut().for_each(|n| n.held = false);
    }

    pub fn is_silent(&self) -> bool {
        self.notes.is_empty()
    }

    /// One bit for each note that is held, from [`LOWEST`].
    pub fn held(&self) -> u64 {
        self.notes.iter().filter(|n| n.held).fold(0, |v, n| v | 1 << (n.note - LOWEST))
    }

    /// The next samples.
    pub fn play(&mut self, out: &mut [i16], volume: f32) {
        const RISE: f32 = 1.0 / (0.004 * RATE as f32);
        for o in out {
            let mut sum = 0.0;
            for n in &mut self.notes {
                n.level = if n.held { (n.level + RISE).min(1.0) } else { n.level - n.fall };
                let mut one = 0.0;
                for [phase, step, loud, left] in &mut n.waves {
                    one += (*phase * TAU).sin() * *loud;
                    *phase = (*phase + *step).fract();
                    *loud *= *left;
                }
                sum += one * n.level.max(0.0);
            }
            // Many notes together get no louder than there is room for.
            *o = ((sum * 0.22 * volume).tanh() * 32_000.0) as i16;
        }
        self.notes.retain(|n| n.level > 0.0 && n.waves.iter().any(|w| w[2] > 0.0005));
    }
}

/// Something that happened to a key, and how many milliseconds after the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub at: u32,
    pub note: u8,
    pub down: bool,
}

/// Goes through a recording while time passes.
pub struct Playing {
    pub events: std::sync::Arc<[Event]>,
    next: usize,
    /// Samples since the start.
    done: u64,
}

impl Playing {
    pub fn new(events: std::sync::Arc<[Event]>) -> Self {
        Self { events, next: 0, done: 0 }
    }

    /// Plays on. Returns `false` when nothing is left, although the last notes may still be heard.
    pub fn step(&mut self, synth: &mut Synth, samples: usize) -> bool {
        let now = self.done * 1000 / u64::from(RATE);
        while let Some(e) = self.events.get(self.next).filter(|e| u64::from(e.at) <= now) {
            if e.down {
                synth.press(e.note)
            } else {
                synth.release(e.note)
            }
            self.next += 1;
        }
        self.done += samples as u64;
        self.next < self.events.len()
    }
}

/// A recording as a sound file (WAV, one channel).
pub fn wav(events: std::sync::Arc<[Event]>, sound: Sound) -> Vec<u8> {
    let (mut synth, mut playing) = (Synth { sound, ..Synth::default() }, Playing::new(events));
    let mut samples = Vec::new();
    let mut part = [0; 240];
    loop {
        let more = playing.step(&mut synth, part.len());
        if !more {
            // Whatever is still held ends with the recording.
            synth.release_all();
            if synth.is_silent() {
                break;
            }
        }
        synth.play(&mut part, 1.0);
        samples.extend(part.iter().flat_map(|s| s.to_le_bytes()));
    }
    let size = samples.len() as u32;
    let mut out = Vec::with_capacity(samples.len() + 44);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 1].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([RATE, RATE * 2].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([2u16, 16].iter().flat_map(|v| v.to_le_bytes()));
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(samples);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn second(s: &mut Synth) -> Vec<i16> {
        let mut out = vec![0; RATE as usize];
        s.play(&mut out, 1.0);
        out
    }

    /// How strong a frequency is in a sound.
    fn strength(samples: &[i16], pitch: f32) -> f32 {
        let (mut a, mut b) = (0.0, 0.0);
        for (i, s) in samples.iter().enumerate() {
            let w = TAU * (pitch * i as f32 / RATE as f32).fract();
            a += f32::from(*s) * w.cos();
            b += f32::from(*s) * w.sin();
        }
        a.hypot(b)
    }

    #[test]
    fn notes_have_the_right_pitch() {
        for sound in [Sound::Piano, Sound::Organ, Sound::Bells] {
            let mut s = Synth { sound, ..Synth::default() };
            s.press(69);
            let out = second(&mut s);
            assert!(strength(&out, 440.0) > 20.0 * strength(&out, 466.16).max(strength(&out, 415.3)), "{sound:?}");
        }
    }

    #[test]
    fn several_notes_sound_together_and_end() {
        let mut s = Synth::default();
        [60, 64, 67].iter().for_each(|n| s.press(*n));
        assert_eq!(s.held(), 1 << 24 | 1 << 28 | 1 << 31);
        let out = second(&mut s);
        assert!([261.63, 329.63, 392.0].iter().all(|p| strength(&out, *p) > 5.0 * strength(&out, 300.0)));
        s.release_all();
        assert_eq!(s.held(), 0);
        second(&mut s);
        assert!(s.is_silent());
    }

    #[test]
    fn every_key_at_once_does_not_overflow_or_click() {
        let mut s = Synth { sound: Sound::Organ, ..Synth::default() };
        (0..=127).for_each(|n| s.press(n));
        assert_eq!(s.notes.len(), MOST_NOTES);
        second(&mut s);
        let mut s = Synth::default();
        s.press(36);
        let mut out = [0; 32];
        s.play(&mut out, 1.0);
        assert!(out[0].abs() < 50 && out.windows(2).all(|w| w[0].abs_diff(w[1]) < 1500));
    }

    #[test]
    fn recordings_become_sound_files() {
        let events = [Event { at: 0, note: 69, down: true }, Event { at: 500, note: 69, down: false }, Event { at: 1000, note: 81, down: true }];
        let file = wav(events.into(), Sound::Piano);
        let size = u32::from_le_bytes(file[40..44].try_into().unwrap()) as usize;
        assert_eq!((&file[..4], &file[8..16], size + 44), (&b"RIFF"[..], &b"WAVEfmt "[..], file.len()));
        let samples: Vec<i16> = file[44..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let first = &samples[..RATE as usize / 2];
        assert!(strength(first, 440.0) > 10.0 * strength(first, 600.0));
        assert!((1.0..1.6).contains(&(samples.len() as f32 / RATE as f32)));
        assert_eq!(wav([].into(), Sound::Bells).len(), 44);
    }
}
