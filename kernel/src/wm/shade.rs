//! What the settings do to the finished picture: how bright it is, and warmer colors at night.

use abi::config;
use gfx::Px;

/// Shares of blue, green and red that stay, of 256.
pub type Shade = [u32; 3];

pub const NONE: Shade = [256; 3];

/// The shade for the settings and the minute of the day.
pub fn now(setting: impl Fn(usize) -> i64, minute: i64) -> Shade {
    let bright = setting(config::BRIGHTNESS).clamp(30, 100) as u32;
    let times = setting(config::NIGHT_TIMES);
    let warm = if times == 0 || config::within(times, minute) { setting(config::NIGHT_LIGHT).clamp(0, 100) as u32 } else { 0 };
    // The warmest is the light of a bulb, about 2700 K.
    [152, 80, 0].map(|less| (256 - less * warm / 100) * bright / 100)
}

/// A pixel in the shade.
pub fn shaded(p: Px, s: &Shade) -> Px {
    let one = |i: usize| ((((p >> (16 * i)) & 0xffff) * s[i] as u64) >> 8) << (16 * i);
    p & (0xffff << 48) | one(2) | one(1) | one(0)
}
