//! The settings of the system, as a theme of Alovira.

use abi::config;
use alovira_core::{CalendarNames, Color, Finish, Theme, Words};

/// Accent colors to choose from, by the number that the settings keep.
pub const ACCENTS: [(&str, u32); 6] =
    [("Ochre", 0xd9822b), ("Lagoon", 0x0f9d9a), ("Indigo", 0x5b5bd6), ("Rose", 0xd6457a), ("Moss", 0x5b9a3c), ("Graphite", 0x6b7280)];

/// Thai words with years of the Common Era.
static THAI_CE: Words = Words { calendar: CalendarNames { year_offset: 0, ..CalendarNames::THAI }, ..Words::THAI };

/// The theme for the settings of the system, which `setting` looks up ([`abi::config`]).
pub fn theme_of(setting: impl Fn(usize) -> i64) -> Theme {
    let look = setting(config::THEME);
    let thai = setting(config::LANGUAGE) == 1;
    let own = setting(config::ACCENT);
    let accent = if own & config::OWN_COLOR != 0 { (own & 0xff_ffff) as u32 } else { ACCENTS.get(((look >> 4) & 0xf) as usize).unwrap_or(&ACCENTS[0]).1 };
    let percent = |key, from: f32, to: f32| (setting(key) as f32 / 100.0).clamp(from, to);
    let size = percent(config::TEXT_SIZE, 0.8, 1.6);
    let finish = Finish::ALL.get(setting(config::MATERIAL) as usize).unwrap_or(&Finish::ALL[0]).1;
    let calm = setting(config::EFFECTS) != 1;
    Theme {
        dark: look & 1 != 0,
        accent: Color::hex(accent),
        words: match (thai, setting(config::ERA_CE) == 1) {
            (false, _) => &Words::ENGLISH,
            (true, false) => &Words::THAI,
            (true, true) => &THAI_CE,
        },
        font: Some(if setting(config::FONT) == 1 { "Noto Sans Mono" } else { "Noto Sans" }.into()),
        mono_font: Some("Noto Sans Mono".into()),
        reduce_motion: calm,
        reduce_transparency: calm,
        increase_contrast: setting(config::CONTRAST) == 1,
        glass_tint: percent(config::GLASS_TINT, 0.0, 1.0),
        roundness: percent(config::ROUNDNESS, 0.0, 1.5),
        motion_speed: percent(config::MOTION_SPEED, 0.5, 3.0),
        motion_bounce: percent(config::BOUNCE, 0.0, 2.0),
        control_height: (32.0 * size).round(),
        spacing: 8.0,
        body_size: 13.0 * size,
        caption_size: 11.5 * size,
        title_size: 21.0 * size,
        ..Theme::default()
    }
    .made_of(finish)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(key: usize, value: i64) -> Theme {
        theme_of(|k| if k == key { value } else { config::usual(k) })
    }

    #[test]
    fn every_wish_changes_the_theme() {
        assert_eq!(only(config::ACCENT, config::OWN_COLOR | 0x12_3456).accent, Color::hex(0x123456));
        assert_eq!(only(config::ACCENT, config::OWN_COLOR).accent, Color::hex(0), "black is a color as well");
        assert_eq!(only(config::MATERIAL, 5).regular.finish, Finish::CERAMIC);
        assert_eq!(only(config::MATERIAL, 99).regular.finish, Finish::GLASS, "an unknown material");
        assert_eq!(only(config::ROUNDNESS, 0).roundness, 0.0);
        let large = only(config::TEXT_SIZE, 150);
        assert_eq!((large.body_size, large.control_height), (19.5, 48.0));
        assert_eq!(only(config::TEXT_SIZE, 0).body_size, 13.0 * 0.8, "text never goes away");
        assert_eq!(only(config::MOTION_SPEED, 200).motion_speed, 2.0);
        assert_eq!(only(config::BOUNCE, 0).motion_bounce, 0.0);
        assert_eq!(only(config::FONT, 1).font.as_deref(), Some("Noto Sans Mono"));
        assert!(only(config::CONTRAST, 1).increase_contrast);
        assert_eq!(only(config::GLASS_TINT, 100).glass_tint, 1.0);
    }

    fn with(theme: i64, thai: i64, common: i64, effects: i64) -> Theme {
        theme_of(|k| match k {
            config::THEME => theme,
            config::LANGUAGE => thai,
            config::ERA_CE => common,
            config::EFFECTS => effects,
            _ => config::usual(k),
        })
    }

    #[test]
    fn settings_become_a_theme() {
        let t = with(0x21, 0, 0, 1);
        assert!(t.dark && !t.reduce_motion);
        assert_eq!(t.accent, Color::hex(0x5b5bd6));
        assert!(with(0, 0, 0, 0).reduce_motion, "without effects nothing moves");
        assert_eq!(with(0xf0, 0, 0, 1).accent, Color::hex(ACCENTS[0].1), "an unknown accent");
    }

    #[test]
    fn years_follow_the_language_and_the_era() {
        let year = |t: Theme| t.words.calendar.year_offset;
        assert_eq!([with(0, 0, 0, 1), with(0, 1, 0, 1), with(0, 1, 1, 1)].map(year), [0, 543, 0]);
    }
}
