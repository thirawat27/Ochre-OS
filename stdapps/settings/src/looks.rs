//! Looks: many settings under one name. Those of the user are files with lines like in
//! `settings.ini`, so that they can be given to somebody else.

use std::path::PathBuf;

use abi::config;
use rt::settings::key_of;

use crate::{get, set};

const FOLDER: &str = "/home/Looks";

/// The settings that make a look.
const PARTS: [&str; 22] = [
    "theme",
    "accent",
    "accent_follows",
    "material",
    "roundness",
    "glass_tint",
    "font",
    "text_size",
    "contrast",
    "effects",
    "motion_speed",
    "bounce",
    "bar_top",
    "bar_size",
    "bar_centered",
    "bar_follows",
    "bar_shows",
    "buttons_left",
    "shadows",
    "window_glass",
    "desk_clock",
    "ground",
];

/// Looks that come with the system: what is different from the first one.
pub const MADE: [(&str, &[(&str, i64)]); 8] = [
    ("Ochre", &[("theme", 0), ("material", 0), ("bar_top", 0)]),
    ("Night glass", &[("theme", 0x21), ("glass_tint", 15), ("roundness", 130), ("bar_centered", 1), ("window_glass", 1), ("desk_clock", 2)]),
    ("Paper", &[("theme", 0x50), ("material", 1), ("roundness", 60), ("bar_follows", 1), ("shadows", 50), ("bounce", 40)]),
    ("Studio", &[("theme", 0x51), ("bar_top", 1), ("bar_size", 0), ("buttons_left", 1), ("roundness", 90), ("desk_clock", 0)]),
    ("Ceramic", &[("theme", 0x10), ("material", 5), ("roundness", 120), ("bar_centered", 1), ("bar_follows", 1), ("bar_size", 2), ("bounce", 150)]),
    ("Terminal", &[("theme", 0x41), ("material", 2), ("roundness", 0), ("font", 1), ("shadows", 0), ("bar_size", 0), ("motion_speed", 200), ("bounce", 0)]),
    ("Hologram", &[("theme", 0x31), ("material", 4), ("roundness", 140), ("bar_centered", 1), ("bounce", 160)]),
    ("Easy to read", &[("theme", 0x20), ("text_size", 130), ("contrast", 1), ("bar_size", 2), ("glass_tint", 100), ("bar_shows", 0b101_1111), ("bounce", 0)]),
];

/// A look that the user kept.
pub struct Kept {
    pub name: String,
    pub values: Vec<(String, i64)>,
}

/// Whether everything is like this now.
pub fn is_now<'a>(values: impl Iterator<Item = (&'a str, i64)>) -> bool {
    let own: Vec<_> = values.collect();
    // The accent color does not count while it comes from the picture.
    let follows = get(config::ACCENT_FOLLOWS) == 1;
    PARTS.iter().filter(|p| !follows || **p != "accent").all(|p| {
        let key = key_of(p).unwrap_or(0);
        get(key) == own.iter().find(|v| v.0 == *p).map_or(config::usual(key), |v| v.1)
    })
}

/// Everything as it was at first.
pub fn first() {
    for p in PARTS {
        let usual = config::usual(key_of(p).unwrap_or(0));
        if key_of(p).is_some_and(|k| get(k) != usual) {
            set(p, usual);
        }
    }
}

pub fn is_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\n'])
}

fn file(name: &str) -> PathBuf {
    PathBuf::from(FOLDER).join(format!("{}.look", name.trim()))
}

pub fn keep(name: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(FOLDER)?;
    let lines: String = PARTS.iter().filter_map(|p| Some(format!("{p}={}\n", get(key_of(p)?)))).collect();
    std::fs::write(file(name), lines)
}

pub fn forget(name: &str) {
    if let Err(e) = std::fs::remove_file(file(name)) {
        rt::println!("settings: cannot remove the look {name}: {e}");
    }
}

pub fn read() -> Vec<Kept> {
    let mut all: Vec<Kept> = std::fs::read_dir(FOLDER)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.strip_suffix(".look")?.to_owned();
            Some(Kept { name, values: parse(&std::fs::read_to_string(e.path()).ok()?) })
        })
        .collect();
    all.sort_by_key(|k| k.name.to_lowercase());
    all
}

/// The lines of a look. Somebody else may have written the file: only what belongs to a look and
/// can be set counts.
fn parse(text: &str) -> Vec<(String, i64)> {
    let one = |l: &str| {
        let (name, value) = l.split_once('=')?;
        let (name, value) = (name.trim(), value.trim().parse().ok()?);
        let (least, most) = config::allowed(PARTS.contains(&name).then(|| key_of(name))??);
        (least <= value && value <= most).then(|| (name.to_owned(), value))
    };
    text.lines().filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_only_hold_what_can_be_set() {
        for (name, values) in MADE {
            for (part, v) in values {
                assert!(PARTS.contains(part), "{name}: {part}");
                let (least, most) = config::allowed(key_of(part).unwrap());
                assert!((least..=most).contains(v), "{name}: {part}={v}");
            }
        }
        assert!(PARTS.iter().all(|p| key_of(p).is_some()));
    }

    #[test]
    fn a_file_from_somebody_else_cannot_set_other_things() {
        let v = parse("theme=33\n roundness = 50 \nvolume=0\ntext_size=9000\nnonsense\nbounce=x\nlanguage=1");
        assert_eq!(v, [("theme".to_owned(), 33), ("roundness".to_owned(), 50)]);
    }

    #[test]
    fn names_stay_in_their_folder() {
        assert!(is_name("ของฉัน") && is_name(" My look "));
        assert!(!["", "  ", "../x", "a/b", ".hidden", "a\\b", "a\nb"].iter().any(|n| is_name(n)));
    }
}
