//! Persistent settings: `/home/settings.ini` holds `name=value` lines that
//! the desktop applies at login (see userland/desktop/desktop).

use alloc::string::String;

use crate::fs;

pub const PATH: &str = "/home/settings.ini";

/// Config key for a settings.ini name.
pub fn key_of(name: &str) -> Option<usize> {
    use abi::config::*;
    // The value tells which output it is for.
    if name.strip_prefix("screen_size_").is_some_and(|n| n.parse::<usize>().is_ok_and(|n| n < MAX_SCREENS)) {
        return Some(SCREEN_SIZE);
    }
    Some(match name {
        "language" => LANGUAGE,
        "theme" => THEME,
        "timezone" => TZ_OFFSET,
        "wallpaper" => WALLPAPER,
        // From before there were several screens: of the first output, whichever is the main one.
        "resolution" => SCREEN_SIZE,
        "volume" => VOLUME,
        "mouse_speed" => MOUSE_SPEED,
        "effects" => EFFECTS,
        "clock_12h" => CLOCK_12H,
        "era_ce" => ERA_CE,
        "dnd" => DND,
        "accent" => ACCENT,
        "material" => MATERIAL,
        "roundness" => ROUNDNESS,
        "text_size" => TEXT_SIZE,
        "motion_speed" => MOTION_SPEED,
        "contrast" => CONTRAST,
        "glass_tint" => GLASS_TINT,
        "bar_size" => BAR_SIZE,
        "bar_centered" => BAR_CENTERED,
        "bar_follows" => BAR_FOLLOWS,
        "lock_after" => LOCK_AFTER,
        "sounds" => SOUNDS,
        "startup_sound" => STARTUP_SOUND,
        "bar_top" => BAR_TOP,
        "bar_hides" => BAR_HIDES,
        "bar_shows" => BAR_SHOWS,
        "dark_times" => DARK_TIMES,
        "accent_follows" => ACCENT_FOLLOWS,
        "font" => FONT,
        "bounce" => BOUNCE,
        "desk_icons" => DESK_ICONS,
        "desk_clock" => DESK_CLOCK,
        "picture_fit" => PICTURE_FIT,
        "ground" => GROUND,
        "slides" => SLIDES,
        "picture_dim" => PICTURE_DIM,
        "buttons_left" => BUTTONS_LEFT,
        "shadows" => SHADOWS,
        "night_light" => NIGHT_LIGHT,
        "night_times" => NIGHT_TIMES,
        "brightness" => BRIGHTNESS,
        "cursor_size" => CURSOR_SIZE,
        "left_handed" => LEFT_HANDED,
        "scroll_speed" => SCROLL_SPEED,
        "scroll_natural" => SCROLL_NATURAL,
        "key_delay" => KEY_DELAY,
        "key_rate" => KEY_RATE,
        "keyboard" => KBD_LAYOUT,
        "lock_look" => LOCK_LOOK,
        "sound_events" => SOUND_EVENTS,
        "notify_sound" => NOTIFY_SOUND,
        "toast_time" => TOAST_TIME,
        "toast_place" => TOAST_PLACE,
        "corners" => CORNERS,
        "snap" => SNAP,
        "focus_follows" => FOCUS_FOLLOWS,
        "window_glass" => WINDOW_GLASS,
        "draw_on_card" => DRAW_ON_CARD,
        "screen_main" => SCREEN_MAIN,
        "screen_order" => SCREEN_ORDER,
        "clip_history" => CLIP_HISTORY,
        "keyboards" => KEYBOARDS,
        "updates" => UPDATES,
        _ => return None,
    })
}

/// A text setting (`name=value` in settings.ini), e.g. a default app.
pub fn get_str(name: &str) -> Option<String> {
    let s = fs::read_to_string(PATH).ok()?;
    s.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == name).then(|| String::from(v.trim()))
    })
}

/// Write a text setting. Names and values are single words (letters,
/// digits, `_`, `-`, `.`): anything else is refused with `EINVAL`.
pub fn store_str(name: &str, v: &str) -> Result<(), isize> {
    let word = |s: &str| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.');
    if !word(name) || !word(v) {
        return Err(-abi::err::EINVAL);
    }
    write_line(name, v);
    Ok(())
}

/// Write `name=value` to settings.ini (replacing an existing line).
pub fn store(name: &str, v: i64) {
    write_line(name, &alloc::format!("{}", v));
}

fn write_line(name: &str, v: &str) {
    let old = fs::read_to_string(PATH).unwrap_or_default();
    let mut out = String::new();
    let mut found = false;
    for l in old.lines() {
        if l.split('=').next().map(|x| x.trim()) == Some(name) {
            out.push_str(&alloc::format!("{}={}\n", name, v));
            found = true;
        } else if !l.trim().is_empty() {
            out.push_str(l);
            out.push('\n');
        }
    }
    if !found {
        out.push_str(&alloc::format!("{}={}\n", name, v));
    }
    let _ = fs::write(PATH, out.as_bytes());
}

/// Apply a setting now and persist it.
pub fn set(name: &str, v: i64) -> Result<(), isize> {
    if let Some(k) = key_of(name) {
        crate::config_set(k, v)?;
    }
    store(name, v);
    Ok(())
}

/// Apply every setting from settings.ini (at login).
pub fn apply_all() {
    let Ok(s) = fs::read_to_string(PATH) else { return };
    for line in s.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let Ok(v) = v.trim().parse::<i64>() else { continue };
        if let Some(key) = key_of(k.trim()) {
            let _ = crate::config_set(key, v);
        }
    }
}
