//! Colors as numbers: hue, saturation and lightness, and how well text can be read on them.

/// HSL (h 0-360, s and l 0-1) to 8-bit RGB.
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f32| ((v + m) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    (to(r), to(g), to(b))
}

pub fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    ((h + 360.0) % 360.0, s, l)
}

/// sRGB channel to linear light (WCAG relative luminance).
pub fn linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn luminance(r: u8, g: u8, b: u8) -> f32 {
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

pub fn contrast(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn parse_hex(s: &str) -> Option<(u8, u8, u8)> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub fn describe(r: u8, g: u8, b: u8) -> [String; 3] {
    let (h, s, l) = rgb_to_hsl(r, g, b);
    [format!("#{r:02X}{g:02X}{b:02X}"), format!("rgb({r}, {g}, {b})"), format!("hsl({:.0}, {:.0}%, {:.0}%)", h, s * 100.0, l * 100.0)]
}

pub fn run(args: &[String]) -> i32 {
    let Some(("--info", v)) = args.first().map(|s| s.as_str()).zip(args.get(1)) else {
        println!("usage: colors --info #RRGGBB");
        return 2;
    };
    let Some((r, g, b)) = parse_hex(v) else {
        crate::log(&format!("refused \"{v}\": not #RRGGBB"));
        return 1;
    };
    let d = describe(r, g, b);
    let y = luminance(r, g, b);
    crate::log(&format!("{} {} {} contrast with black {:.2}, with white {:.2}", d[0], d[1], d[2], contrast(y, 0.0), contrast(y, 1.0)));
    0
}

/// Colors that go well with one: its shades, its neighbours, and those across the circle of hues.
pub fn palettes(h: f32, s: f32, l: f32) -> [(&'static str, Vec<(u8, u8, u8)>); 3] {
    let turn = |d: f32| hsl_to_rgb((h + d).rem_euclid(360.0), s, l);
    [
        ("Shades", (1..=7).map(|i| hsl_to_rgb(h, s, i as f32 / 8.0)).collect()),
        ("Neighbours", [-60.0, -40.0, -20.0, 0.0, 20.0, 40.0, 60.0].map(turn).to_vec()),
        ("Opposites", [0.0, 60.0, 120.0, 150.0, 180.0, 210.0, 240.0].map(turn).to_vec()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for c in [(0, 0, 0), (255, 255, 255), (12, 200, 99), (255, 0, 128), (90, 90, 91)] {
            let (h, s, l) = rgb_to_hsl(c.0, c.1, c.2);
            assert_eq!(hsl_to_rgb(h, s, l), c);
        }
    }

    #[test]
    fn contrast_is_that_of_the_standard() {
        assert!((contrast(luminance(255, 255, 255), 0.0) - 21.0).abs() < 0.001);
        // The lightest gray that is dark enough for text on white.
        let gray = contrast(luminance(0x76, 0x76, 0x76), 1.0);
        assert!((4.5..4.6).contains(&gray), "{gray}");
    }

    #[test]
    fn only_six_digits_are_a_color() {
        assert_eq!(parse_hex(" #1f5FE0 "), Some((0x1f, 0x5f, 0xe0)));
        assert!(["blue", "#12345", "#1234567", "ก", ""].iter().all(|s| parse_hex(s).is_none()));
        assert_eq!(describe(255, 255, 255)[2], "hsl(0, 0%, 100%)");
    }
}
