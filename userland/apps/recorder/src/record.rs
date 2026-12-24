//! Takes pictures of the screen at a steady pace and writes them, in a thread of its own.

use std::io::{Seek, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use alovira::tr;

use crate::avi::{LARGEST, Writer};
use crate::jpeg::Encoder;

/// Good enough that small text stays sharp.
const QUALITY: u32 = 88;

/// How to record.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    /// Of the part of the screen.
    pub width: usize,
    pub height: usize,
    /// Pictures in a second.
    pub rate: u32,
    /// Half as wide and half as high.
    pub half: bool,
    pub wait: Duration,
    pub limit: Duration,
}

/// Where the pictures come from.
pub trait Source {
    /// Fills in the pixels of the window server.
    fn take(&mut self, pixels: &mut [u64]) -> Result<(), String>;
    /// Whether the disk has room for more.
    fn has_room(&mut self) -> bool;
}

/// What the window sees and says while it goes on.
#[derive(Default)]
pub struct Shared {
    pub stop: AtomicBool,
    pub paused: AtomicBool,
    /// Milliseconds until it begins.
    pub wait: AtomicU64,
    /// Milliseconds that the film lasts so far.
    pub lasts: AtomicU64,
    /// Bytes so far.
    pub size: AtomicU64,
    pub end: Mutex<Option<Result<Option<Done>, String>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub path: String,
    pub pictures: usize,
    pub size: u64,
    pub lasts: Duration,
    /// Why it ended earlier than the user wanted.
    pub early: Option<String>,
}

/// Half as wide if `half`, and three bytes for each point.
fn points(pixels: &[u64], p: &Plan, out: &mut Vec<u8>) -> (usize, usize) {
    out.clear();
    let bytes = |p: u64| [(p >> 40) as u8, (p >> 24) as u8, (p >> 8) as u8];
    if !p.half || p.width < 2 || p.height < 2 {
        out.extend(pixels.iter().flat_map(|p| bytes(*p)));
        return (p.width, p.height);
    }
    for two in pixels.chunks_exact(2 * p.width) {
        let (a, b) = two.split_at(p.width);
        for (a, b) in a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0) {
            // Two bits of room for the sum of four in each color.
            let sum: u64 = [a[0], a[1], b[0], b[1]].iter().map(|p| p >> 2 & 0x3fff_3fff_3fff_3fff).sum();
            out.extend(bytes(sum));
        }
    }
    (p.width / 2, p.height / 2)
}

/// Records until the user or the plan ends it. A picture that is like the one before takes almost
/// no room, and one that comes too late leaves the one before on the screen. Nothing if the user stops
/// it before it begins.
pub fn record<W: Write + Seek>(out: W, plan: &Plan, source: &mut impl Source, shared: &Shared) -> Result<Option<(Done, W)>, String> {
    let begin = Instant::now();
    while let Some(rest) = plan.wait.checked_sub(begin.elapsed()).filter(|r| !r.is_zero() && !shared.stop.load(Relaxed)) {
        shared.wait.store(rest.as_millis() as u64, Relaxed);
        std::thread::sleep(rest.min(Duration::from_millis(50)));
    }
    shared.wait.store(0, Relaxed);
    if shared.stop.load(Relaxed) {
        return Ok(None);
    }
    let say = |e: std::io::Error| format!("{} ({e})", tr("The recording cannot be written."));
    let (mut encoder, rate) = (Encoder::new(QUALITY), plan.rate.max(1));
    let mut now = vec![0; plan.width * plan.height];
    source.take(&mut now)?;
    let (mut before, mut rgb, mut jpeg) = (Vec::new(), Vec::new(), Vec::new());
    let (width, height) = points(&now, plan, &mut rgb);
    let mut film = Writer::new(out, width as u32, height as u32, rate).map_err(say)?;
    let step = Duration::from_secs(1) / rate;
    let most = (plan.limit.as_secs_f64() * f64::from(rate)).round().max(1.0) as u32;
    let (mut count, mut begin) = (0u32, Instant::now());
    let mut early = None;
    while count < most && !(shared.stop.load(Relaxed) && count > 0) {
        if shared.paused.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(30));
            // The film goes on where it was.
            begin = Instant::now().checked_sub(step * count).unwrap_or(begin);
            continue;
        }
        if count > 0 {
            if let Some(rest) = (step * count).checked_sub(begin.elapsed()).filter(|r| !r.is_zero()) {
                std::thread::sleep(rest.min(Duration::from_millis(50)));
                continue;
            }
            if let Err(e) = source.take(&mut now) {
                early = Some(e);
                break;
            }
        }
        // Time went by for more than one: the picture before stays for the others.
        let due = ((begin.elapsed().as_secs_f64() * f64::from(rate)) as u32).clamp(count, most - 1);
        for _ in count..due {
            film.add(&[]).map_err(say)?;
        }
        jpeg.clear();
        if now != before {
            points(&now, plan, &mut rgb);
            encoder.write(width, height, &rgb, &mut jpeg);
            std::mem::swap(&mut now, &mut before);
            now.resize(before.len(), 0);
        }
        if let Err(e) = film.add(&jpeg) {
            early = Some(say(e));
            break;
        }
        count = due + 1;
        shared.lasts.store((step * count).as_millis() as u64, Relaxed);
        shared.size.store(film.size(), Relaxed);
        if film.size() > LARGEST {
            early = Some(tr("The file has the largest size that it can have.").into());
            break;
        }
        if count % rate == 0 && !source.has_room() {
            early = Some(tr("The disk is almost full.").into());
            break;
        }
    }
    let size = film.size();
    let out = film.finish().map_err(say)?;
    Ok(Some((Done { path: String::new(), pictures: count as usize, size, lasts: step * count, early }, out)))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::avi;

    /// Shows a new color for each picture, or always the same.
    struct Colors {
        taken: u64,
        same: bool,
        fails_at: u64,
        room: bool,
        slow: Duration,
    }

    impl Source for Colors {
        fn take(&mut self, pixels: &mut [u64]) -> Result<(), String> {
            std::thread::sleep(self.slow);
            self.taken += 1;
            if self.taken == self.fails_at {
                return Err("gone".into());
            }
            let v = if self.same { 0x80 } else { self.taken * 20 % 256 };
            pixels.fill(0xffff << 48 | v << 40 | v << 24 | v << 8);
            Ok(())
        }

        fn has_room(&mut self) -> bool {
            self.room
        }
    }

    const PLAN: Plan = Plan { width: 40, height: 30, rate: 20, half: false, wait: Duration::ZERO, limit: Duration::from_millis(500) };

    fn colors() -> Colors {
        Colors { taken: 0, same: false, fails_at: 0, room: true, slow: Duration::ZERO }
    }

    fn run(plan: Plan, mut from: Colors) -> (Done, Vec<u8>, avi::Film) {
        let (done, out) = record(Cursor::new(Vec::new()), &plan, &mut from, &Shared::default()).unwrap().unwrap();
        let film = avi::read(&mut Cursor::new(out.get_ref())).unwrap();
        assert_eq!((done.pictures, done.size), (film.pictures.len(), out.get_ref().len() as u64));
        (done, out.into_inner(), film)
    }

    #[test]
    fn it_ends_at_the_limit_with_every_picture() {
        let (done, out, film) = run(PLAN, colors());
        assert_eq!((done.pictures, done.lasts, done.early), (10, Duration::from_millis(500), None));
        for (at, size) in film.pictures.iter().filter(|p| p.1 > 0) {
            let p = image::decode(&out[*at as usize..][..*size as usize]).unwrap();
            assert_eq!((p.width, p.height), (40, 30));
        }
    }

    #[test]
    fn a_still_screen_takes_no_room() {
        let (_, _, film) = run(PLAN, Colors { same: true, ..colors() });
        assert!(film.pictures[0].1 > 0 && film.pictures[1..].iter().all(|p| p.1 == 0));
    }

    #[test]
    fn a_slow_computer_keeps_the_time() {
        let (done, _, film) = run(PLAN, Colors { slow: Duration::from_millis(120), ..colors() });
        assert_eq!(done.pictures, 10);
        assert!(film.pictures.iter().filter(|p| p.1 == 0).count() >= 3);
    }

    #[test]
    fn what_was_recorded_stays_after_a_failure() {
        let (done, ..) = run(PLAN, Colors { fails_at: 4, ..colors() });
        assert_eq!(done.early.as_deref(), Some("gone"));
        assert!(done.pictures >= 3);
        let (done, ..) = run(Plan { limit: Duration::from_secs(60), ..PLAN }, Colors { room: false, ..colors() });
        assert!(done.early.is_some() && done.pictures >= 20);
        assert_eq!(record(Cursor::new(Vec::new()), &PLAN, &mut Colors { fails_at: 1, ..colors() }, &Shared::default()).unwrap_err(), "gone");
    }

    #[test]
    fn who_stops_it_before_it_begins_gets_no_film() {
        let (shared, plan) = (Shared::default(), Plan { wait: Duration::from_secs(60), ..PLAN });
        shared.stop.store(true, Relaxed);
        assert!(record(Cursor::new(Vec::new()), &plan, &mut colors(), &shared).unwrap().is_none());
    }

    #[test]
    fn the_user_stops_and_pauses() {
        let shared = Shared::default();
        let plan = Plan { limit: Duration::from_secs(60), ..PLAN };
        std::thread::scope(|s| {
            let t = s.spawn(|| record(Cursor::new(Vec::new()), &plan, &mut colors(), &shared).unwrap().unwrap().0);
            let begin = Instant::now();
            std::thread::sleep(Duration::from_millis(200));
            shared.paused.store(true, Relaxed);
            // The picture that it is at comes to its end.
            std::thread::sleep(Duration::from_millis(300));
            let lasts = shared.lasts.load(Relaxed);
            std::thread::sleep(Duration::from_millis(1000));
            let later = shared.lasts.load(Relaxed);
            shared.paused.store(false, Relaxed);
            std::thread::sleep(Duration::from_millis(100));
            shared.stop.store(true, Relaxed);
            let done = t.join().unwrap();
            assert_eq!(lasts, later);
            // Nothing of the pause is in it.
            assert!(done.lasts.as_millis() as u64 >= lasts && done.lasts + Duration::from_millis(1000) <= begin.elapsed(), "{done:?}");
        });
    }

    #[test]
    fn half_the_size_is_the_mean_of_four() {
        let p = |v: u64| 0xffff << 48 | v << 32 | v << 16 | v;
        let pixels = [p(0), p(0x4000), p(9), p(0x4000), p(0x8000), p(9), p(9), p(9), p(9)];
        let mut out = Vec::new();
        assert_eq!(points(&pixels, &Plan { width: 3, height: 3, half: true, ..PLAN }, &mut out), (1, 1));
        assert_eq!(out, [0x40; 3]);
        assert_eq!(points(&pixels, &Plan { width: 3, height: 3, ..PLAN }, &mut out), (3, 3));
        assert_eq!((out.len(), out[3]), (27, 0x40));
        // White stays white.
        points(&[u64::MAX; 4], &Plan { width: 2, height: 2, half: true, ..PLAN }, &mut out);
        assert_eq!(out, [255; 3]);
    }
}
