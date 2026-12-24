//! Pictures: files, and the icons of programs.

use std::cell::RefCell;
use std::collections::HashMap;

use alovira_core::{Color, Context, ImageId, Vec2, vec2};

/// A decoded picture: 8 bit RGBA, not premultiplied.
#[derive(Clone, Debug)]
pub struct Picture {
    /// In pixels.
    pub width: u32,
    /// In pixels.
    pub height: u32,
    /// Row by row.
    pub rgba: Vec<u8>,
}

impl Picture {
    /// Hands it to the renderer of a window.
    pub fn upload(self, ctx: &mut Context) -> Option<ImageId> {
        ctx.add_image(self.width, self.height, self.rgba)
    }

    /// The same picture with sides of at most `side` pixels, each the average of what it stands for.
    pub fn smaller(self, side: u32) -> Self {
        let most = self.width.max(self.height);
        if most <= side || side == 0 {
            return self;
        }
        let to = |v: u32| (v as u64 * side as u64 / most as u64).max(1) as u32;
        let (width, height) = (to(self.width), to(self.height));
        let span = |i: u32, new: u32, old: u32| (i as u64 * old as u64 / new as u64) as usize..((i + 1) as u64 * old as u64).div_ceil(new as u64) as usize;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0u32; 4];
                let mut count = 0;
                for sy in span(y, height, self.height) {
                    for sx in span(x, width, self.width) {
                        let p = &self.rgba[4 * (sy * self.width as usize + sx)..][..4];
                        let a = u32::from(p[3]);
                        (0..3).for_each(|i| sum[i] += u32::from(p[i]) * a);
                        sum[3] += a;
                        count += 1;
                    }
                }
                let a = sum[3].max(1);
                rgba.extend([(sum[0] / a) as u8, (sum[1] / a) as u8, (sum[2] / a) as u8, (sum[3] / count) as u8]);
            }
        }
        Self { width, height, rgba }
    }

    /// Its size in points when a pixel is one.
    pub fn size(&self) -> Vec2 {
        vec2(self.width as f32, self.height as f32)
    }

    /// How bright a part of it is, from 0 to 1. The part is given in shares of the width and height.
    pub fn brightness(&self, part: alovira_core::Rect) -> f32 {
        let side = |v: f32, all: u32| (v * all as f32).clamp(0.0, all as f32) as usize;
        let (x0, x1) = (side(part.min.x, self.width), side(part.max.x, self.width));
        let (y0, y1) = (side(part.min.y, self.height), side(part.max.y, self.height));
        let pixels = (y0..y1).flat_map(|y| (x0..x1).map(move |x| 4 * (y * self.width as usize + x)));
        let (sum, count) = pixels.fold((0u64, 0u64), |(sum, count), i| {
            let light = 2126 * u64::from(self.rgba[i]) + 7152 * u64::from(self.rgba[i + 1]) + 722 * u64::from(self.rgba[i + 2]);
            (sum + light, count + 1)
        });
        if count == 0 { 0.0 } else { (sum as f64 / count as f64 / 2_550_000.0) as f32 }
    }

    /// The color that a picture is remembered by, clear enough for buttons. Nothing for a grey one.
    pub fn accent(&self) -> Option<Color> {
        const HUES: usize = 24;
        let mut sums = [[0.0f32; 4]; HUES];
        for p in self.rgba.as_chunks::<4>().0.iter().step_by((self.rgba.len() / 4 / 20_000).max(1)) {
            let c = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0);
            let (most, least) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
            let range = most - least;
            // Strong colors count, not dark or pale ones.
            let weight = range * range;
            if range < 0.12 {
                continue;
            }
            let hue = if most == c[0] {
                (c[1] - c[2]) / range
            } else if most == c[1] {
                2.0 + (c[2] - c[0]) / range
            } else {
                4.0 + (c[0] - c[1]) / range
            };
            let s = &mut sums[((hue.rem_euclid(6.0) / 6.0 * HUES as f32) as usize).min(HUES - 1)];
            for i in 0..3 {
                s[i] += c[i] * weight;
            }
            s[3] += weight;
        }
        // Neighbors are the same color to the eye.
        let near = |i: usize| sums[(i + HUES - 1) % HUES][3] + 2.0 * sums[i][3] + sums[(i + 1) % HUES][3];
        let s = sums[(0..HUES).max_by(|a, b| near(*a).total_cmp(&near(*b)))?];
        if s[3] <= 0.0 {
            return None;
        }
        let c = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
        let light = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        // White and black text can both be read next to it.
        let wanted = light.clamp(0.28, 0.5);
        let [r, g, b] = if light > wanted { c.map(|v| v * wanted / light) } else { c.map(|v| v + (1.0 - v) * (wanted - light) / (1.0 - light)) };
        Some(Color::rgb(r, g, b))
    }

    /// The pixels of the window server, as [`rt::win::snapshot`] returns them.
    pub fn from_window((width, height, pixels): (u32, u32, Vec<u64>)) -> Self {
        let rgba = pixels.iter().flat_map(|p| [(p >> 40) as u8, (p >> 24) as u8, (p >> 8) as u8, (p >> 56) as u8]).collect();
        Self { width, height, rgba }
    }
}

/// Whether a file can be the icon of an app: a PNG picture with sides of at most 512 pixels. Asked
/// before a file from outside is decoded, which takes as much memory as the picture says.
pub fn is_icon(file: &[u8]) -> bool {
    file.starts_with(b"\x89PNG\r\n\x1a\n") && image::dimensions(file).is_some_and(|(w, h)| w.max(h) <= 512)
}

/// Reads the bytes of a PNG or BMP file.
pub fn decode(file: &[u8]) -> Option<Picture> {
    let i = image::decode(file).ok()?;
    let rgba = i.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
    Some(Picture { width: i.width, height: i.height, rgba })
}

/// Names of the pictures behind the desktop, by the number that the settings keep.
pub const WALLPAPERS: [&str; 6] = ["Strata", "Basalt", "Lagoon", "Chalk", "Agate", "Pigment"];

/// A small picture of the one behind the desktop, or the picture of the user itself.
pub fn wallpaper() -> Option<Picture> {
    use abi::config;
    let number = rt::config_get(config::WALLPAPER);
    if number == config::PLAIN {
        let c = rt::config_get(config::GROUND);
        return Some(Picture { width: 1, height: 1, rgba: vec![(c >> 16) as u8, (c >> 8) as u8, c as u8, 255] });
    }
    match WALLPAPERS.get(number as usize) {
        Some(name) => decode(&std::fs::read(format!("/sys/wallpapers/{}-thumb.png", name.to_lowercase())).ok()?),
        None => ["png", "bmp"].iter().find_map(|end| decode(&std::fs::read(format!("/home/wallpaper.{end}")).ok()?)),
    }
}

/// Icons by window, program and size. An image belongs to the window that uploaded it.
type Icons = HashMap<(String, String, u32), Option<ImageId>>;

thread_local! {
    static ICONS: RefCell<Icons> = RefCell::default();
}

/// The icon in an app file.
fn icon_inside(path: &str) -> Option<Picture> {
    decode(&rt::app::AppFile::open(path).ok()?.icon()?)
}

/// The icon of a program, or another one in `/sys/icons`, for showing it `size` points large. The
/// path of an app file gives the icon in it.
pub fn program_icon(ctx: &mut Context, name: &str, size: f32) -> Option<ImageId> {
    let wanted = (size * ctx.pixels_per_point()).ceil() as u32;
    let size = [16, 20, 24, 32, 40, 48, 64, 96, 128].into_iter().find(|s| *s >= wanted).unwrap_or(128);
    let key = (ctx.window().to_owned(), name.to_owned(), size);
    if let Some(found) = ICONS.with_borrow(|i| i.get(&key).copied()) {
        return found;
    }
    let read = |name: &str| std::fs::read(format!("/sys/icons/{name}-{size}.png")).ok();
    let own = if archive::app::stem(name).is_some() {
        icon_inside(name)
    } else {
        let stored = std::fs::read(format!("/home/apps/.pkg/{name}/icon.png")).ok().or_else(|| read(name));
        stored.and_then(|f| decode(&f)).or_else(|| icon_inside(&format!("/home/apps/{name}.{}", archive::app::ENDING)))
    };
    let picture = own.map(|p| p.smaller(size)).or_else(|| decode(&read("app")?));
    let icon = picture.and_then(|p| p.upload(ctx));
    ICONS.with_borrow_mut(|i| i.insert(key, icon));
    icon
}

/// The icon of a program is another one now.
pub fn forget_icon(ctx: &mut Context, name: &str) {
    let window = ctx.window().to_owned();
    ICONS.with_borrow_mut(|i| i.extract_if(|key, _| key.0 == window && key.1 == name).filter_map(|i| i.1).for_each(|id| ctx.remove_image(id)));
}

/// The window is gone, and its images with it.
pub fn forget(window: &str) {
    ICONS.with_borrow_mut(|i| i.retain(|key, _| key.0 != window));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(colors: &[[u8; 3]]) -> Picture {
        Picture { width: colors.len() as u32, height: 1, rgba: colors.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect() }
    }

    #[test]
    fn a_smaller_picture_keeps_its_colors() {
        // Transparent pixels have no color of their own.
        let p = Picture { width: 4, height: 2, rgba: [[200, 10, 0, 255], [200, 10, 0, 255], [0, 0, 255, 0], [90, 90, 90, 255]].concat().repeat(2) };
        let s = p.clone().smaller(2);
        assert_eq!((s.width, s.height), (2, 1));
        assert_eq!(s.rgba, [200, 10, 0, 255, 90, 90, 90, 127]);
        assert_eq!(p.clone().smaller(64).rgba, p.rgba);
    }

    #[test]
    fn only_small_pictures_are_icons() {
        let png = |w: u32, h: u32| [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec(), w.to_be_bytes().to_vec(), h.to_be_bytes().to_vec()].concat();
        assert!(is_icon(&png(128, 128)) && is_icon(&png(512, 512)));
        assert!(!is_icon(&png(513, 8)) && !is_icon(&png(8, 8000)) && !is_icon(&png(128, 128)[..20]));
        assert!(!is_icon(b"GIF89a\x10\0\x10\0") && !is_icon(b""));
    }

    #[test]
    fn a_picture_is_remembered_by_its_strongest_color() {
        let c = of(&[[20, 20, 22], [230, 120, 20], [225, 125, 25], [20, 60, 90]]).accent().unwrap();
        assert!(c.r > c.g && c.g > c.b, "{c:?}");
        assert_eq!(of(&[[128, 128, 128], [0, 0, 0], [255, 255, 255]]).accent(), None);
        assert_eq!(of(&[]).accent(), None);
        // Something very dark or very bright still makes a button that is seen.
        for c in [[40, 0, 0], [255, 255, 120]] {
            let c = of(&[c]).accent().unwrap();
            let light = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
            assert!((0.27..=0.51).contains(&light), "{light}");
        }
    }
}
