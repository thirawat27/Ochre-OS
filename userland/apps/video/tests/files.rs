//! Reads small files of every kind that Video plays. In each of them the left half gets lighter
//! from picture to picture and the right half is red; a tone of 440 Hz changes to 880 Hz in the
//! middle.

use std::time::{Duration, Instant};

use video::decode::Decoder;
use video::file::{self, Info, Kind, Wrong};
use video::player::{Player, Voice};
use video::{picture::Frame, sound};

fn path(name: &str) -> String {
    format!("{}/tests/media/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// All pictures from a time on, and whether something was damaged.
fn pictures(path: &str, from: Option<f64>) -> Result<(Info, Vec<Frame>, bool), Wrong> {
    let (info, mut r) = file::open(path, Kind::Pictures)?;
    let Some(track) = &info.pictures else { return Err(Wrong::NoPictures) };
    let mut d = Decoder::new(track).ok_or(Wrong::Damaged)?;
    if let Some(t) = from {
        r.seek(t)?;
    }
    let (mut all, mut bad) = (Vec::new(), false);
    while let Some(p) = r.next()? {
        match d.push(&p) {
            Ok(f) => all.extend(f),
            Err(_) => bad = true,
        }
    }
    all.extend(d.finish());
    Ok((info, all, bad))
}

/// The sound from a time on, its rate, and the time of the first piece.
fn heard(path: &str, from: Option<f64>) -> Result<(Vec<f32>, u32, f64), Wrong> {
    let (info, mut r) = file::open(path, Kind::Sound)?;
    let mut d = info.sound.as_ref().and_then(sound::Decoder::new).ok_or(Wrong::Damaged)?;
    if let Some(t) = from {
        r.seek(t)?;
    }
    let (mut all, mut start) = (Vec::new(), None);
    while let Some(p) = r.next()? {
        start.get_or_insert(p.time);
        d.push(&p.data, &mut all);
    }
    Ok((all, d.rate(), start.unwrap_or(0.0)))
}

fn height(sound: &[f32], rate: u32) -> f64 {
    let left: Vec<f32> = sound.iter().step_by(2).copied().collect();
    left.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64 * f64::from(rate) / left.len() as f64
}

/// How light the left half is, as the number that was written.
fn light(f: &Frame) -> f64 {
    let d = f.draw(f.width, f.height);
    let p = &d[4 * (f.width * (f.height / 2) + f.width / 4)..][..3];
    f64::from(p[1]) * 219.0 / 255.0 + 16.0
}

const FILES: [(&str, f64); 8] =
    [("h264.mp4", 0.1), ("h264.avi", 0.1), ("vp8.webm", 0.1), ("vp9.webm", 0.1), ("av1.mp4", 0.1), ("mjpeg.avi", 0.1), ("mpeg1.mpg", 0.04), ("anim.gif", 0.1)];

#[test]
fn every_kind_gives_its_pictures_in_order() {
    for (name, step) in FILES {
        let (info, all, bad) = pictures(&path(name), None).unwrap();
        assert!(!bad, "{name}");
        assert_eq!(all.len(), (3.0 / step) as usize, "{name}");
        // MPEG only says when the last packet starts.
        let least = if name == "mpeg1.mpg" { 2.75 } else { 2.85 };
        assert!((least..3.15).contains(&info.seconds), "{name}: {}", info.seconds);
        let start = all[0].time;
        assert!((0.0..0.25).contains(&start), "{name}: {start}");
        for (i, f) in all.iter().enumerate() {
            assert_eq!((f.width, f.height), (96, 64), "{name}");
            assert!((f.time - start - i as f64 * step).abs() < 0.02, "{name}: picture {i} at {}", f.time);
            let wanted = 40.0 + ((i as f64 + 0.5) * step * 10.0).floor() * 6.0;
            assert!((light(f) - wanted).abs() < 9.0, "{name}: picture {i} is {} and not {wanted}", light(f));
        }
        let d = all[5].draw(96, 64);
        let red = &d[4 * (96 * 32 + 72)..][..3];
        assert!(red[0] > red[1].saturating_add(60) && red[0] > red[2].saturating_add(60), "{name}: {red:?}");
    }
}

#[test]
fn a_jump_lands_on_a_whole_picture_before_the_place() {
    for (name, step) in FILES {
        for to in [0.0, 1.45, 2.95, 1.0] {
            let (_, all, _) = pictures(&path(name), Some(to)).unwrap();
            let first = all.first().map(|f| f.time).unwrap_or(9.0);
            assert!(first <= to + 0.25, "{name}: {first} for {to}");
            // What is shown there looks like the same place without a jump.
            let Some(f) = all.iter().rfind(|f| f.time <= to + 0.001) else { continue };
            let wanted = 40.0 + (f.time * 10.0 + 0.5 * step).floor() * 6.0;
            assert!((light(f) - wanted).abs() < 15.0, "{name} at {to}: {} and not {wanted}", light(f));
        }
    }
}

#[test]
fn every_kind_of_sound_is_heard() {
    for name in ["h264.mp4", "h264.avi", "vp8.webm", "vp9.webm", "av1.mp4", "mjpeg.avi", "mpeg1.mpg"] {
        let (all, rate, start) = heard(&path(name), None).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let long = all.len() as f64 / 2.0 / f64::from(rate);
        assert!((long - 3.0).abs() < 0.15 && start.abs() < 0.3, "{name}: {long} s from {start}");
        let second = 2 * rate as usize;
        let (low, high) = (height(&all[second / 5..second], rate), height(&all[2 * second..second * 14 / 5], rate));
        assert!((low - 440.0).abs() < 8.0 && (high - 880.0).abs() < 12.0, "{name}: {low} {high}");
        // And after a jump.
        let (all, rate, start) = heard(&path(name), Some(2.0)).unwrap();
        // One has large pieces, the other is smaller than the part that is read at once.
        assert!((1.5..=2.05).contains(&start) || matches!(name, "mjpeg.avi" | "mpeg1.mpg"), "{name}: {start}");
        let tail = &all[all.len().saturating_sub(second * 7 / 10)..all.len() - second / 10];
        assert!((height(tail, rate) - 880.0).abs() < 12.0, "{name}");
    }
}

#[test]
fn flac_in_matroska_works() {
    let (_, all, bad) = pictures(&path("h264.mkv"), None).unwrap();
    assert!(all.len() == 10 && !bad);
    let (all, rate, _) = heard(&path("h264.mkv"), None).unwrap();
    assert!((height(&all, rate) - 440.0).abs() < 4.0);
}

#[test]
fn what_cannot_be_played_has_a_name() {
    let of = |n: &str| file::open(&path(n), Kind::Pictures).unwrap().0.pictures.map(|p| p.codec);
    assert_eq!(of("h265.mp4"), Some(Err("H.265 (HEVC)".into())));
    assert_eq!(of("xvid.avi"), Some(Err("MPEG-4 (DivX, Xvid)".into())));
    assert_eq!(of("sound.mp4"), None);
    assert_eq!(Player::open(&path("sound.mp4"), None).err(), Some(Wrong::NoPictures));
    assert_eq!(Player::open(&path("h265.mp4"), None).err(), Some(Wrong::Pictures("H.265 (HEVC)".into())));
    assert_eq!(Player::open(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"), None).err(), Some(Wrong::Unknown));
    assert!(matches!(Player::open(&path("none"), None).err(), Some(Wrong::Io(_))));
}

/// Changes the files at random. Nothing may stop the program, and nothing may take for ever.
#[test]
fn damaged_files_do_no_harm() {
    let rounds: u32 = std::env::var("FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(12);
    let folder = std::env::temp_dir().join(format!("ochre-video-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let names = FILES.iter().map(|f| f.0).chain(["h264.mkv", "sound.mp4", "xvid.avi"]);
    std::thread::scope(|s| {
        for (n, name) in names.enumerate() {
            let file = folder.join(name);
            s.spawn(move || {
                let good = std::fs::read(path(name)).unwrap();
                let mut seed = 0x9e37_79b9_7f4a_7c15u64 ^ n as u64;
                let mut random = |below: usize| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed % below.max(1) as u64) as usize
                };
                for round in 0..rounds {
                    let mut b = good.clone();
                    // Most of what matters is at the start or in the tables at the end.
                    let near = [b.len(), 1200, 200][round as usize % 3];
                    for _ in 0..1 + random(12) {
                        let at = if random(4) == 0 { b.len() - 1 - random(near) } else { random(near) };
                        b[at] = [random(256) as u8, 0, 0xff, b[at] ^ 1 << random(8)][random(4)];
                    }
                    if random(3) == 0 {
                        b.truncate(random(b.len()));
                    }
                    std::fs::write(&file, &b).unwrap();
                    // What broke it can be looked at after a crash.
                    let f = file.to_str().unwrap();
                    let start = Instant::now();
                    if let Ok((_, all, _)) = pictures(f, [None, Some(1.7)][random(2)]) {
                        all.iter().take(3).for_each(|f| assert!(!f.draw(50, 40).is_empty()));
                    }
                    _ = heard(f, [None, Some(1.7)][random(2)]);
                    assert!(start.elapsed() < Duration::from_secs(60), "{name}, round {round}");
                }
            });
        }
    });
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A way out that takes as long as a real one: it has room for a quarter of a second.
fn fake(rate: u32) -> Option<Voice> {
    let mut end = Instant::now();
    Some(Box::new(move |b| {
        let now = Instant::now();
        end = end.max(now) + Duration::from_secs_f64(b.len() as f64 / 2.0 / f64::from(rate));
        std::thread::sleep(end.saturating_duration_since(now).saturating_sub(Duration::from_millis(250)));
        true
    }))
}

/// Waits until something is so.
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn pictures_follow_the_clock() {
    for (name, speaker) in [("h264.mp4", Some(fake as video::player::Speaker)), ("vp8.webm", None), ("vp9.webm", Some(fake)), ("anim.gif", None)] {
        let p = Player::open(&path(name), speaker).unwrap();
        assert_eq!(p.is_heard, speaker.is_some());
        p.room(192, 100);
        // It stands at the first picture.
        let mut last = None;
        until("the first picture", || p.picture().0.is_some_and(|f| last.replace(f).is_none()));
        let f = last.take().unwrap();
        assert_eq!((f.size, f.width, f.height, f.pixels.len()), ((96, 64), 150, 100, 60_000), "{name}");
        assert!(p.time() < 0.3 && !p.has_ended());
        // Speed 2, so this takes a second and a half.
        p.speed(2.0);
        p.play(true);
        let (mut times, start) = (Vec::new(), Instant::now());
        until("the end", || {
            if let Some(f) = p.picture().0 {
                let off = p.time() - f.time;
                times.push((f.time, off));
            }
            p.has_ended()
        });
        let took = start.elapsed().as_secs_f64();
        assert!((1.2..4.0).contains(&took), "{name}: {took}");
        assert!(times.is_sorted_by(|a, b| a.0 < b.0), "{name}: {times:?}");
        assert!(times.len() > 8 && times.last().unwrap().0 > 2.7, "{name}: {times:?}");
        // Back to the middle, and it stands again.
        p.play(false);
        p.seek(1.55);
        until("the place", || p.picture().0.is_some_and(|f| last.replace(f).is_none()));
        let at = last.take().unwrap().time;
        assert!((at - 1.5).abs() < 0.13, "{name}: {at}");
        assert_eq!(p.time(), 1.55);
        std::thread::sleep(Duration::from_millis(120));
        assert!(p.picture().0.is_none() && p.time() == 1.55 && !p.is_playing(), "{name}");
        // Many jumps at once, then the end of the file and further.
        (0..50).for_each(|i| p.seek(f64::from(i) / 20.0));
        p.play(true);
        p.seek(99.0);
        until("the end after a jump too far", || {
            p.picture();
            p.has_ended()
        });
        assert_eq!(p.wrong(), None, "{name}");
    }
}
