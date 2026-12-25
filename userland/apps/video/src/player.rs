//! Plays a file: one thread for the pictures, one for the sound, and the clock between them.
//!
//! The sound leads: what is heard says what time it is, and the pictures follow. Without sound the
//! clock of the system does it. A jump to another place gives everything a new number, so what is
//! on its way for the old place is thrown away.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use alovira::waker;

use crate::decode::{Decoder, Fault};
use crate::file::{self, Info, Kind, Piece, Reader, Wrong};
use crate::picture::Frame;
use crate::sound::{self, Stretch};

/// So many pictures are ready before their time.
const READY: usize = 4;
/// So much sound is with the system before it is heard, in seconds.
const AHEAD: f64 = 0.12;
/// The system keeps no more than this.
const KEPT: f64 = 0.25;
/// Pictures that are later than this are not drawn, if there was one a moment ago.
const LATE: f64 = 0.12;
/// If the pictures are so late, they go on at the next whole one.
const LOST: f64 = 2.0;
/// Only if whole pictures are closer together than this.
const NEAR: f64 = 12.0;
/// A file with so many damaged pieces and no picture so far has none.
const TRIES: usize = 60;

/// Takes samples, and waits while the system has enough. `false`: there is no sound any more.
pub type Voice = Box<dyn FnMut(&[i16]) -> bool>;
/// Opens a way out for sound of a rate, with two channels.
pub type Speaker = fn(u32) -> Option<Voice>;

pub fn speaker(rate: u32) -> Option<Voice> {
    let s = rt::audio::Stream::open(rate, 2).ok()?;
    Some(Box::new(move |b| s.write_all(b).is_ok()))
}

/// A picture that is drawn already.
pub struct Shown {
    pub time: f64,
    /// The size of the picture in the file.
    pub size: (usize, usize),
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

struct Clock {
    base: f64,
    /// When it was `base`. It stands still without this.
    since: Option<Instant>,
    speed: f64,
    /// It waits here for more sound.
    end: f64,
}

impl Clock {
    fn at(&self, now: Instant) -> f64 {
        self.since.map_or(self.base, |s| (self.base + now.saturating_duration_since(s).as_secs_f64() * self.speed).min(self.end.max(self.base)))
    }

    fn set(&mut self, base: f64, runs: bool, end: f64) {
        (self.base, self.since, self.end) = (base, runs.then(Instant::now), end);
    }
}

struct State {
    quit: bool,
    playing: bool,
    /// Counts the jumps.
    round: u64,
    target: f64,
    volume: f32,
    clock: Clock,
    /// The largest size that the pictures are drawn in.
    room: (usize, usize),
    ready: VecDeque<Shown>,
    /// The rounds for which there is a picture, and for which the threads came to the end.
    first: u64,
    pictures_end: u64,
    sound_end: u64,
    /// There is sound to be heard, so it leads.
    sound_leads: bool,
    wrong: Option<Wrong>,
}

impl State {
    /// Whether sound says what time it is.
    fn led(&self) -> bool {
        self.sound_leads && self.sound_end != self.round
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, s: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(s).unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Player {
    shared: Arc<Shared>,
    pub info: Info,
    /// The file has sound that can be heard.
    pub is_heard: bool,
}

impl Player {
    /// Opens a file. It stands at its first picture. This reads from the disk.
    pub fn open(path: &str, speaker: Option<Speaker>) -> Result<Self, Wrong> {
        let (info, pictures) = file::open(path, Kind::Pictures)?;
        let track = info.pictures.clone().ok_or(Wrong::NoPictures)?;
        if let Err(name) = &track.codec {
            return Err(Wrong::Pictures(name.clone()));
        }
        let make = move || Decoder::new(&track);
        make().ok_or(Wrong::Damaged)?;
        let voice = info.sound.as_ref().and_then(sound::Decoder::new).zip(speaker);
        let sound = match voice {
            Some((d, s)) => Some((file::open(path, Kind::Sound)?.1, d, s)),
            None => None,
        };
        let state = State {
            quit: false,
            playing: false,
            round: 1,
            target: 0.0,
            volume: 1.0,
            clock: Clock { base: 0.0, since: None, speed: 1.0, end: 0.0 },
            room: (0, 0),
            ready: VecDeque::new(),
            first: 0,
            pictures_end: 0,
            sound_end: 0,
            sound_leads: sound.is_some(),
            wrong: None,
        };
        let shared = Arc::new(Shared { state: Mutex::new(state), changed: Condvar::new() });
        let own = shared.clone();
        thread::spawn(move || Pictures { shared: own, reader: pictures, make: Box::new(make), drawn: None, keys: (f64::NAN, f64::INFINITY) }.run());
        let is_heard = sound.is_some();
        if let Some((reader, decoder, speaker)) = sound {
            let own = shared.clone();
            thread::spawn(move || Sound { shared: own, reader, decoder, speaker, voice: None, filled: Instant::now() }.run());
        }
        Ok(Self { shared, info, is_heard })
    }

    pub fn time(&self) -> f64 {
        self.shared.lock().clock.at(Instant::now())
    }

    pub fn is_playing(&self) -> bool {
        self.shared.lock().playing
    }

    pub fn play(&self, on: bool) {
        let mut s = self.shared.lock();
        if s.playing == on {
            return;
        }
        s.playing = on;
        let now = s.clock.at(Instant::now());
        // Sound starts the clock itself, and so does the first picture.
        let runs = on && !s.led() && s.first == s.round;
        s.clock.set(now, runs, f64::INFINITY);
        self.shared.changed.notify_all();
    }

    pub fn seek(&self, time: f64) {
        let mut s = self.shared.lock();
        let time = time.max(0.0);
        s.round += 1;
        s.target = time;
        s.clock.set(time, false, time);
        s.ready.clear();
        self.shared.changed.notify_all();
    }

    pub fn volume(&self, v: f32) {
        self.shared.lock().volume = v;
    }

    pub fn speed(&self, speed: f64) {
        let mut s = self.shared.lock();
        let (now, runs, end) = (s.clock.at(Instant::now()), s.clock.since.is_some(), s.clock.end);
        s.clock.set(now, runs, end);
        s.clock.speed = speed;
        self.shared.changed.notify_all();
    }

    /// The largest size that pictures are drawn in. One that stands is drawn again.
    pub fn room(&self, width: usize, height: usize) {
        let mut s = self.shared.lock();
        if s.room == (width, height) {
            return;
        }
        let is_new = s.room == (0, 0);
        s.room = (width, height);
        let (stands, now) = (!s.playing, s.clock.at(Instant::now()));
        self.shared.changed.notify_all();
        drop(s);
        if stands && !is_new {
            self.seek(now);
        }
    }

    /// The picture that is due, if it is another one than before, and how long until the next.
    pub fn picture(&self) -> (Option<Shown>, Option<Duration>) {
        let mut s = self.shared.lock();
        let now = s.clock.at(Instant::now());
        let mut due = None;
        // The first one of a round is shown at once.
        while s.ready.front().is_some_and(|f| f.time <= now + 0.002 || f.time <= s.target + 0.002) {
            due = s.ready.pop_front();
        }
        if due.is_some() {
            self.shared.changed.notify_all();
        }
        let speed = s.clock.speed;
        let next = s.ready.front().filter(|_| s.playing).map(|f| Duration::from_secs_f64(((f.time - now) / speed).clamp(0.002, 0.1)));
        (due, next)
    }

    /// Everything was shown and heard.
    pub fn has_ended(&self) -> bool {
        let s = self.shared.lock();
        let sound_is_over = !s.sound_leads || s.sound_end == s.round;
        s.playing && s.pictures_end == s.round && s.ready.is_empty() && sound_is_over
    }

    pub fn wrong(&self) -> Option<Wrong> {
        self.shared.lock().wrong.clone()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.lock().quit = true;
        self.shared.changed.notify_all();
    }
}

struct Pictures {
    shared: Arc<Shared>,
    reader: Box<dyn Reader>,
    make: Box<dyn Fn() -> Option<Decoder> + Send>,
    /// When the last picture was drawn.
    drawn: Option<Instant>,
    /// The time of the last whole picture, and the longest way from one to the next so far.
    keys: (f64, f64),
}

/// What the thread does with a picture.
enum Next {
    Go,
    /// There was a jump, or the end of all.
    Leave,
    /// The pictures are far too late.
    Lost,
}

impl Pictures {
    fn run(mut self) {
        let mut round = 0;
        loop {
            let mut s = self.shared.lock();
            while !s.quit && (s.round == round || s.room == (0, 0)) {
                s = self.shared.wait(s);
            }
            if s.quit {
                return;
            }
            round = s.round;
            let target = s.target;
            drop(s);
            let end = self.round(round, target);
            let mut s = self.shared.lock();
            if s.round == round {
                match end {
                    Ok(()) => {
                        s.pictures_end = round;
                        // There may be sound after the last picture, or no picture at all from here on.
                        self.begin(&mut s);
                    }
                    Err(e) => s.wrong = Some(e),
                }
                self.shared.changed.notify_all();
                waker().wake();
            }
        }
    }

    /// The sound, or the clock, may start.
    fn begin(&self, s: &mut State) {
        if s.first != s.round {
            s.first = s.round;
            if s.playing && !s.led() {
                let base = s.clock.base;
                s.clock.set(base, true, f64::INFINITY);
            }
        }
    }

    /// Plays from one place until the end, or until there is a new one.
    fn round(&mut self, round: u64, target: f64) -> Result<(), Wrong> {
        self.reader.seek(target)?;
        let mut decoder = (self.make)().ok_or(Wrong::Damaged)?;
        // The last one before the place is the one that is seen there.
        let mut before: Option<Frame> = None;
        let mut is_first = true;
        let mut bad = 0;
        let mut skips = false;
        self.keys.0 = f64::NAN;
        loop {
            if self.is_over(round) {
                return Ok(());
            }
            let piece = match self.reader.next() {
                Ok(p) => p,
                // What was read so far can be seen.
                Err(Wrong::Damaged) if !is_first => None,
                Err(e) => return Err(e),
            };
            if let Some(p) = &piece {
                self.count(p);
                if skips && !p.key {
                    continue;
                }
                if std::mem::take(&mut skips) {
                    decoder = (self.make)().ok_or(Wrong::Damaged)?;
                }
            }
            let got = match &piece {
                Some(p) => decoder.push(p),
                None => Ok(decoder.finish()),
            };
            let got = got.unwrap_or_else(|f| {
                bad += 1;
                if f == Fault::Unsupported {
                    bad += TRIES / 4;
                }
                Vec::new()
            });
            if bad > TRIES && is_first && before.is_none() {
                return Err(Wrong::Damaged);
            }
            for f in got {
                if is_first && f.time <= target + 1e-3 {
                    before = Some(f);
                    continue;
                }
                for f in before.take().into_iter().chain([f]) {
                    match self.show(&f, round, is_first) {
                        Next::Go => is_first = false,
                        Next::Leave => return Ok(()),
                        Next::Lost => skips = true,
                    }
                }
            }
            if piece.is_none() {
                if let Some(f) = before {
                    self.show(&f, round, true);
                } else if is_first && target == 0.0 {
                    return Err(Wrong::Damaged);
                }
                return Ok(());
            }
        }
    }

    fn is_over(&self, round: u64) -> bool {
        let s = self.shared.lock();
        s.quit || s.round != round
    }

    fn count(&mut self, p: &Piece) {
        if p.key {
            let way = p.time - self.keys.0;
            if way > 0.0 {
                self.keys.1 = if self.keys.1.is_finite() { self.keys.1.max(way) } else { way };
            }
            self.keys.0 = p.time;
        }
    }

    /// Draws a picture as soon as there is room for it.
    fn show(&mut self, f: &Frame, round: u64, is_first: bool) -> Next {
        let mut s = self.shared.lock();
        while !s.quit && s.round == round && s.ready.len() >= READY {
            s = self.shared.wait(s);
        }
        if s.quit || s.round != round {
            return Next::Leave;
        }
        let late = s.clock.at(Instant::now()) - f.time;
        let (room, runs) = (s.room, s.clock.since.is_some());
        drop(s);
        if runs && !is_first && late > LATE {
            // Something has to move, however slow the computer is.
            if self.drawn.is_some_and(|d| d.elapsed() < Duration::from_millis(300)) {
                return Next::Go;
            }
            if late > LOST && self.keys.1 < NEAR {
                return Next::Lost;
            }
        }
        let (width, height) = fit((f.width, f.height), room);
        let shown = Shown { time: f.time, size: (f.width, f.height), width, height, pixels: f.draw(width, height) };
        self.drawn = Some(Instant::now());
        let mut s = self.shared.lock();
        if s.quit || s.round != round {
            return Next::Leave;
        }
        s.ready.push_back(shown);
        self.begin(&mut s);
        self.shared.changed.notify_all();
        drop(s);
        waker().wake();
        Next::Go
    }
}

/// The largest size with the same shape that has room.
pub fn fit(size: (usize, usize), room: (usize, usize)) -> (usize, usize) {
    let part = (room.0 as f64 / size.0 as f64).min(room.1 as f64 / size.1 as f64);
    let side = |s: usize, most: usize| ((s as f64 * part).round() as usize).clamp(1, most.max(1));
    (side(size.0, room.0), side(size.1, room.1))
}

struct Sound {
    shared: Arc<Shared>,
    reader: Box<dyn Reader>,
    decoder: sound::Decoder,
    speaker: Speaker,
    voice: Option<(u32, Voice)>,
    /// When the system has played all that it got.
    filled: Instant,
}

impl Sound {
    fn run(mut self) {
        let mut round = 0;
        loop {
            let mut s = self.shared.lock();
            while !s.quit && s.round == round {
                s = self.shared.wait(s);
            }
            if s.quit {
                return;
            }
            round = s.round;
            let target = s.target;
            drop(s);
            let ended = self.round(round, target);
            let mut s = self.shared.lock();
            if s.round == round {
                // From here on the clock goes by itself.
                let now = s.clock.at(Instant::now());
                s.sound_end = round;
                // Without a way out there is no sound for the rest of the file either.
                s.sound_leads &= ended;
                let runs = s.playing && s.first == round;
                s.clock.set(now, runs, f64::INFINITY);
                self.shared.changed.notify_all();
                waker().wake();
            }
        }
    }

    /// Plays from one place until the end, or until there is a new one. `false`: nothing can be heard.
    fn round(&mut self, round: u64, target: f64) -> bool {
        if self.reader.seek(target).is_err() {
            return true;
        }
        self.decoder.reset();
        let mut stretch = Stretch::new(self.decoder.rate());
        // What is not wanted yet, or what is missing, in samples. Only the first piece says it.
        let mut skip = None;
        let mut heard = target;
        let mut is_end = false;
        loop {
            let mut s = self.shared.lock();
            loop {
                if s.quit || s.round != round {
                    return true;
                }
                let more = self.filled.saturating_duration_since(Instant::now()).as_secs_f64();
                if s.playing && s.first == round && more <= AHEAD {
                    break;
                }
                let wait = if s.playing && s.first == round { Duration::from_secs_f64(more - AHEAD) } else { Duration::from_secs(1) };
                s = self.shared.changed.wait_timeout(s, wait).unwrap_or_else(PoisonError::into_inner).0;
            }
            let (speed, volume) = (s.clock.speed, s.volume);
            drop(s);
            let block = loop {
                if let Some(b) = stretch.take(speed) {
                    break Some(b);
                }
                if is_end {
                    break stretch.rest();
                }
                match self.reader.next() {
                    Ok(Some(p)) => {
                        self.decoder.push(&p.data, stretch.input());
                        if self.decoder.rate() != stretch.rate() {
                            // Only now it is known.
                            let mut new = Stretch::new(self.decoder.rate());
                            new.input().append(stretch.input());
                            stretch = new;
                        }
                        let rate = f64::from(stretch.rate());
                        let left = skip.get_or_insert(((target - p.time) * rate) as i64);
                        let input = stretch.input();
                        if *left < 0 {
                            // No more than a minute of silence, whatever the file says.
                            let quiet = (-*left).min(60 * rate as i64) as usize;
                            input.splice(..0, std::iter::repeat_n(0.0, 2 * quiet));
                            *left = 0;
                        }
                        let drop = (*left as usize).min(input.len() / 2);
                        input.drain(..2 * drop);
                        *left -= drop as i64;
                    }
                    _ => is_end = true,
                }
                if self.is_over(round) {
                    return true;
                }
            };
            let Some((samples, used)) = block else { return self.drain(round) };
            if !self.say(stretch.rate(), &samples, volume) {
                return false;
            }
            let rate = f64::from(stretch.rate().max(1));
            let now = Instant::now();
            let long = Duration::from_secs_f64((samples.len() / 2) as f64 / rate);
            self.filled = (self.filled.max(now) + long).min(now + Duration::from_secs_f64(KEPT));
            heard += used as f64 / rate;
            let mut s = self.shared.lock();
            if s.round == round && s.playing {
                let base = heard - (self.filled - now).as_secs_f64() * speed;
                s.clock.set(base.max(target), true, heard);
            }
        }
    }

    fn is_over(&self, round: u64) -> bool {
        let s = self.shared.lock();
        s.quit || s.round != round
    }

    /// Waits until the rest was heard.
    fn drain(&self, round: u64) -> bool {
        let mut s = self.shared.lock();
        while !s.quit && s.round == round {
            let more = self.filled.saturating_duration_since(Instant::now());
            if more.is_zero() {
                break;
            }
            s = self.shared.changed.wait_timeout(s, more).unwrap_or_else(PoisonError::into_inner).0;
        }
        true
    }

    fn say(&mut self, rate: u32, samples: &[f32], volume: f32) -> bool {
        if self.voice.as_ref().is_none_or(|v| v.0 != rate) {
            self.voice = (self.speaker)(rate).map(|v| (rate, v));
        }
        // Louder is not twice as loud when the number is.
        let gain = volume * volume * 32_767.0;
        let out: Vec<i16> = samples.iter().map(|s| (s * gain) as i16).collect();
        self.voice.as_mut().is_some_and(|v| (v.1)(&out))
    }
}
