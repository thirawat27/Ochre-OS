//! Tests with the files in `tests/sounds`: 1.5 seconds of a rising tone at the left and a steady
//! one at the right, made for them with ffmpeg.

use std::path::PathBuf;

use crate::song::{About, Source, open};

/// Name, rate, channels, samples, and whether it has a title.
const SOUNDS: [(&str, u32, usize, usize, bool); 10] = [
    ("aac.m4a", 44_100, 2, 66_150, true),
    ("alac.m4a", 8_000, 1, 12_000, true),
    ("he-aac.m4a", 22_050, 2, 33_075, false),
    ("music.opus", 48_000, 2, 72_000, true),
    ("voice.opus", 48_000, 1, 72_000, true),
    ("six.opus", 48_000, 2, 72_000, true),
    ("opus.webm", 48_000, 2, 72_000, true),
    ("vorbis.webm", 48_000, 2, 72_000, true),
    ("aac.mkv", 44_100, 2, 66_150, true),
    ("aac.aac", 44_100, 2, 66_150, false),
];

fn path(name: &str) -> String {
    format!("{}/tests/sounds/{name}", env!("CARGO_MANIFEST_DIR")).replace('\\', "/")
}

fn rest(source: &mut dyn Source) -> Result<Vec<i16>, String> {
    let (mut all, mut some) = (Vec::new(), Vec::new());
    loop {
        some.clear();
        source.more(&mut some)?;
        if some.is_empty() {
            return Ok(all);
        }
        all.extend_from_slice(&some);
    }
}

fn whole(path: &str) -> Result<(About, Vec<i16>), String> {
    open(path, |about, source| rest(source).map(|s| (about, s)))?
}

/// How alike two sounds are: 1 is the same but for the loudness.
fn alike(a: impl Iterator<Item = f64>, b: impl Iterator<Item = f64>) -> f64 {
    let (mut ab, mut aa, mut bb) = (0.0, 1e-9, 1e-9);
    for (a, b) in a.zip(b) {
        (ab, aa, bb) = (ab + a * b, aa + a * a, bb + b * b);
    }
    ab / f64::sqrt(aa * bb)
}

fn side(sound: &[i16], channels: usize, which: usize) -> impl Iterator<Item = f64> {
    sound.iter().skip(which).step_by(channels).map(|s| f64::from(*s))
}

#[test]
fn every_kind_gives_its_sound() {
    for (name, rate, channels, long, has_title) in SOUNDS {
        let (about, sound) = whole(&path(name)).unwrap();
        assert_eq!((about.rate, about.channels), (rate, channels), "{name}");
        let got = sound.len() / channels;
        // These say nothing of the silence that the coder adds: at most three packets.
        let more = match name {
            "aac.aac" | "he-aac.m4a" | "aac.mkv" | "vorbis.webm" | "opus.webm" => 3 * 2048,
            // MP4 counts in milliseconds.
            _ => rate as usize / 1000,
        };
        assert!(got + rate as usize / 1000 >= long && got <= long + more, "{name}: {got} samples");
        assert!((about.seconds.unwrap() - 1.5).abs() < 0.15, "{name}: {:?}", about.seconds);
        if has_title {
            assert_eq!((about.title.as_deref(), about.artist.as_deref()), (Some("Tone"), Some("Ochre")), "{name}");
        }
        // The coder of the first two adds silence at the start, and does not say so. Matroska
        // counts in milliseconds.
        let late = match name {
            "aac.aac" | "he-aac.m4a" => 0..5000,
            "aac.mkv" | "opus.webm" => -48..48,
            _ => 0..1,
        };
        let time = |i: usize, late: i32| (i as f64 - f64::from(late.min(0))) / f64::from(rate);
        let rising = |t: f64| (std::f64::consts::TAU * (300.0 + 200.0 * t) * t).sin();
        let left = |l: i32, some| alike(side(&sound, channels, 0).skip(l.max(0) as usize), (0..some).map(|i| rising(time(i, l))));
        let late = late.max_by(|a, b| left(*a, 20_000).total_cmp(&left(*b, 20_000))).unwrap();
        let alike_left = left(late, long);
        // Only one channel remains of two in some, and both tones are in it. The coder of the raw
        // AAC file was less exact.
        let least = if channels == 1 {
            0.8
        } else if name == "aac.aac" {
            0.96
        } else {
            0.98
        };
        assert!(alike_left > least, "{name}: {alike_left} at {late}");
        if channels == 2 {
            let steady = |i: usize| (std::f64::consts::TAU * 700.0 * time(i, late)).sin();
            let right = alike(side(&sound, channels, 1).skip(late.max(0) as usize), (0..long).map(steady));
            assert!(right > least, "{name}: right {right}");
        }
    }
}

#[test]
fn a_jump_lands_where_it_says() {
    for (name, rate, channels, ..) in SOUNDS {
        let (_, all) = whole(&path(name)).unwrap();
        open(&path(name), |about, source| {
            for to in [1.0, 0.3, 0.31, 0.0, 1.2, 0.02, 0.7] {
                let went = source.seek(to).unwrap();
                assert!((went - to).abs() < 0.05, "{name}: {went} for {to}");
                let sound = rest(source).unwrap();
                let from = (went * f64::from(rate)).round() as usize * channels;
                assert!(all.len().abs_diff(from + sound.len()) <= rate as usize / 500 * channels, "{name} at {to}: {} and {}", all.len(), from + sound.len());
                // Raw AAC goes to a packet, and the first one after a jump is not whole.
                let skip = if name == "aac.aac" { 1024 * channels } else { 0 };
                // Matroska counts in milliseconds, so that a jump may be a half of one off.
                let off = if ["aac.mkv", "opus.webm", "vorbis.webm"].contains(&name) { rate as usize / 1000 } else { 0 };
                let a = (0..=2 * off)
                    .filter_map(|o| (from + skip + o * channels).checked_sub(off * channels))
                    .map(|at| alike(side(&sound[skip..], channels, 0).take(4000), side(&all[at..], channels, 0)))
                    .fold(-1.0, f64::max);
                assert!(a > 0.98, "{name} at {to}: {a}");
            }
            // To the end, and past it.
            let end = about.seconds.unwrap();
            for to in [end, end + 100.0] {
                if source.seek(to).is_ok() {
                    assert!(rest(source).unwrap().len() < rate as usize * channels / 4, "{name}");
                }
            }
        })
        .unwrap();
    }
}

/// Ogg files may be put one after the other.
#[test]
fn streams_in_a_row_play_on() {
    let file = std::env::temp_dir().join(format!("player-row-{}.opus", std::process::id()));
    let one = std::fs::read(path("music.opus")).unwrap();
    std::fs::write(&file, [one.as_slice(), &one].concat()).unwrap();
    let name = file.to_string_lossy().replace('\\', "/");
    let (_, sound) = whole(&name).unwrap();
    assert_eq!(sound.len(), 2 * 2 * 72_000);
    open(&name, |_, source| {
        rest(source).unwrap();
        // Back from the second one.
        assert_eq!(source.seek(0.5), Ok(0.5));
        let again = rest(source).unwrap();
        assert_eq!(again.len(), 2 * (2 * 72_000 - 24_000));
        assert!(alike(side(&again, 2, 0).take(4000), side(&sound[48_000..], 2, 0)) > 0.98);
    })
    .unwrap();
    std::fs::remove_file(file).unwrap();
}

/// Files that were cut off play as far as they go or are refused, and damaged ones come to an end.
#[test]
fn damaged_files_end() {
    let folder = std::env::temp_dir().join(format!("player-sounds-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut dice = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for (name, _, channels, long, _) in SOUNDS {
        let good = std::fs::read(path(name)).unwrap();
        let file: PathBuf = folder.join(name);
        let try_it = |data: &[u8]| {
            std::fs::write(&file, data).unwrap();
            let path = file.to_string_lossy().replace('\\', "/");
            // Decoders may panic at such files: `deck::survive_panics` is there for that.
            let got = std::panic::catch_unwind(|| {
                open(&path, |_, source| {
                    let mut some = Vec::new();
                    let mut all = 0;
                    loop {
                        some.clear();
                        source.more(&mut some)?;
                        all += some.len();
                        if some.is_empty() || all > 100 * long * channels {
                            _ = source.seek(0.5);
                            return Ok::<usize, String>(all);
                        }
                    }
                })
            });
            assert!(!matches!(got, Ok(Ok(Ok(n))) if n > 100 * long * channels), "{name}");
            got
        };
        for part in [0, 1, 7, 40, good.len() / 10, good.len() / 2, good.len() - 1] {
            assert!(try_it(&good[..part]).is_ok(), "{name}, {part} bytes");
        }
        for _ in 0..rounds() {
            let mut bad = good.clone();
            for _ in 0..=dice(12) {
                bad[dice(good.len())] = dice(256) as u8;
            }
            _ = try_it(&bad);
        }
    }
    std::fs::remove_dir_all(folder).unwrap();
}

/// `PLAYER_ROUNDS` asks for more damaged files than a normal test makes.
fn rounds() -> usize {
    std::env::var("PLAYER_ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(25)
}
