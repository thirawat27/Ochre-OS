//! What the desktop does by itself: it becomes dark in the evening, changes the picture, and takes
//! its color from it.

use abi::config;
use alovira::{Color, WALLPAPERS};

#[derive(Default)]
pub struct Clockwork {
    /// Whether it was dark by the clock when it was last looked at.
    dark: Option<bool>,
    /// The minute since the start when the picture was last changed.
    changed: Option<u64>,
    /// The same for whether a day has passed since the last look for a new version.
    looked: Option<u64>,
}

/// Minutes after the start of the computer.
const FIRST_LOOK: u64 = 10;

impl Clockwork {
    /// Once a minute, and when the settings change.
    pub fn minute(&mut self) {
        let times = rt::config_get(config::DARK_TIMES);
        let minute = rt::time::local_secs() as i64 / 60 % 1440;
        let dark = (times != 0).then(|| config::within(times, minute));
        // Only when the time comes: until then the user may choose the other one.
        if dark != self.dark
            && let Some(on) = dark
        {
            let theme = rt::config_get(config::THEME);
            if (theme & 1 == 1) != on {
                _ = rt::config_set(config::THEME, theme & !1 | i64::from(on));
            }
        }
        self.dark = dark;

        // Not while everything else starts.
        let up = rt::time::uptime_ms() / 60_000;
        if up >= FIRST_LOOK && self.looked.is_none_or(|l| up >= l + 60) {
            self.looked = Some(up);
            if installer::update::is_due() {
                crate::apps::launch("/sys/apps/update", &["daily".into()]);
            }
        }

        let every = rt::config_get(config::SLIDES) as u64;
        let now = rt::time::uptime_ms() / 60_000;
        let since = *self.changed.get_or_insert(now);
        if every == 0 {
            self.changed = None;
        } else if now >= since + every {
            self.changed = Some(now);
            let own = std::path::Path::new("/home/wallpaper.png").exists();
            _ = rt::settings::set("wallpaper", next_picture(rt::config_get(config::WALLPAPER), own));
        }
    }
}

/// The picture after this one. That of the user is the last one.
fn next_picture(now: i64, own: bool) -> i64 {
    let last = WALLPAPERS.len() as i64 - 1;
    if now < last {
        now + 1
    } else if now == last && own {
        100
    } else {
        0
    }
}

/// Makes the color of the picture the accent color, where the settings want that.
pub fn take_accent() {
    if rt::config_get(config::ACCENT_FOLLOWS) == 0 {
        return;
    }
    if let Some(Color { r, g, b, .. }) = alovira::wallpaper().and_then(|p| p.accent()) {
        let [r, g, b] = [r, g, b].map(|v| (v * 255.0).round() as i64);
        let color = config::OWN_COLOR | r << 16 | g << 8 | b;
        if color != rt::config_get(config::ACCENT) {
            _ = rt::settings::set("accent", color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_come_around() {
        assert_eq!([0, 4, 5, 100, 99].map(|n| next_picture(n, true)), [1, 5, 100, 0, 0]);
        assert_eq!(next_picture(5, false), 0);
    }
}
