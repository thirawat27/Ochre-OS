//! Colors of 8 bits per part, multiplied with their opacity: `0xAARRGGBB`.

use alovira_core::Color;

/// Two parts at a time, which leaves room for their products.
const PAIR: u32 = 0x00ff_00ff;

pub fn color(c: Color, opacity: f32) -> u32 {
    let a = (c.a * opacity).clamp(0.0, 1.0);
    let part = |v: f32| (v.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
    ((a * 255.0 + 0.5) as u32) << 24 | part(c.r) << 16 | part(c.g) << 8 | part(c.b)
}

/// A color without transparency.
pub fn solid(c: [f32; 3]) -> u32 {
    let part = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    0xff00_0000 | part(c[0]) << 16 | part(c[1]) << 8 | part(c[2])
}

pub fn parts(p: u32) -> [f32; 3] {
    [p >> 16 & 255, p >> 8 & 255, p & 255].map(|v| v as f32 / 255.0)
}

/// `v * a / 255`, rounded.
#[inline]
pub const fn times(v: u32, a: u32) -> u32 {
    let v = v * a + 128;
    (v + (v >> 8)) >> 8
}

/// Makes a pixel more transparent. `a` is 0 to 255.
#[inline]
pub const fn scale(p: u32, a: u32) -> u32 {
    let half = 0x0080_0080;
    let low = (p & PAIR) * a + half;
    let high = (p >> 8 & PAIR) * a + half;
    ((low + (low >> 8 & PAIR)) >> 8 & PAIR) | ((high + (high >> 8 & PAIR)) & !PAIR)
}

/// Lays a pixel over another.
#[inline]
pub const fn over(below: u32, p: u32) -> u32 {
    match p >> 24 {
        255 => p,
        0 => below,
        a => p.wrapping_add(scale(below, 255 - a)),
    }
}

/// Between two pixels. `t` is 0 to 256.
#[inline]
pub const fn mix(a: u32, b: u32, t: u32) -> u32 {
    let low = (a & PAIR) * (256 - t) + (b & PAIR) * t;
    let high = (a >> 8 & PAIR) * (256 - t) + (b >> 8 & PAIR) * t;
    (low >> 8 & PAIR) | (high & !PAIR)
}

/// Brightness as the eye sees it, 0 to 255.
#[inline]
pub const fn brightness(p: u32) -> u32 {
    ((p >> 16 & 255) * 54 + (p >> 8 & 255) * 183 + (p & 255) * 19) >> 8
}

/// Multiplies a pixel with a color, part by part.
#[inline]
pub const fn tint(p: u32, by: u32) -> u32 {
    times(p >> 24, by >> 24) << 24 | times(p >> 16 & 255, by >> 16 & 255) << 16 | times(p >> 8 & 255, by >> 8 & 255) << 8 | times(p & 255, by & 255)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_do_not_disturb_each_other() {
        for a in 0..=255 {
            assert_eq!(scale(0xffff_ffff, a), a * 0x0101_0101);
            assert_eq!(scale(0xff00_ff00, a), a * 0x0100_0100);
            assert_eq!(times(255, a), a);
        }
        assert_eq!(over(0xff10_2030, 0xffaa_bbcc), 0xffaa_bbcc);
        assert_eq!(over(0xffff_ffff, 0x8000_0000), 0xff7f_7f7f);
        assert_eq!((mix(0xff00_ff00, 0x00ff_00ff, 0), mix(0xff00_ff00, 0x00ff_00ff, 256)), (0xff00_ff00, 0x00ff_00ff));
    }

    #[test]
    fn an_opaque_ground_stays_opaque() {
        for a in 0..=255u32 {
            let p = scale(0xffc8_6414, a);
            assert_eq!(over(0xff33_66ff, p) >> 24, 255, "{a}");
        }
    }
}
