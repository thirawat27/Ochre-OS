//! Wallpapers: procedural ones come from `gfx::wallpaper`; pictures are
//! scaled here.

use alloc::vec;
use alloc::vec::Vec;

use gfx::{Px, color};

pub use gfx::wallpaper::{Backdrop, render};

/// File name of a built-in wallpaper in /sys/wallpapers (None for custom).
pub fn file_for(kind: i64) -> Option<alloc::string::String> {
    gfx::wallpaper::NAMES.get(kind as usize).map(|n| alloc::format!("/sys/wallpapers/{}.png", n.to_ascii_lowercase()))
}

/// Scale 64-bit pixels to cover a w*h screen (centre crop, bilinear).
pub fn cover64(src: &[Px], sw: i32, sh: i32, w: i32, h: i32) -> Vec<Px> {
    let mut out = vec![0u64; (w * h) as usize];
    if sw <= 0 || sh <= 0 {
        return out;
    }
    // scale = max(w/sw, h/sh); visible source window (cx, cy, cw, ch) in 1/256 px
    let (cw, ch) = if (w as i64) * (sh as i64) > (h as i64) * (sw as i64) {
        (sw as i64 * 256, sw as i64 * 256 * h as i64 / w as i64)
    } else {
        (sh as i64 * 256 * w as i64 / h as i64, sh as i64 * 256)
    };
    let cx = (sw as i64 * 256 - cw) / 2;
    let cy = (sh as i64 * 256 - ch) / 2;
    for y in 0..h {
        let fy = (cy + (y as i64 * 2 + 1) * ch / (2 * h as i64) - 128).clamp(0, (sh as i64 - 1) * 256);
        let y0 = (fy >> 8) as i32;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = (fy & 0xff) as u32 * 257;
        for x in 0..w {
            let fx = (cx + (x as i64 * 2 + 1) * cw / (2 * w as i64) - 128).clamp(0, (sw as i64 - 1) * 256);
            let x0 = (fx >> 8) as i32;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = (fx & 0xff) as u32 * 257;
            let top = color::mix(src[(y0 * sw + x0) as usize], src[(y0 * sw + x1) as usize], tx);
            let bot = color::mix(src[(y1 * sw + x0) as usize], src[(y1 * sw + x1) as usize], tx);
            out[(y * w + x) as usize] = color::mix(top, bot, ty) | color::OPAQUE;
        }
    }
    out
}

/// Put a picture on a w*h screen of one color: 0 covers the screen, 1 shows all of the picture, 2
/// leaves its size as it is, and 3 repeats it.
pub fn fitted(src: &[Px], sw: i32, sh: i32, w: i32, h: i32, fit: i64, ground: Px) -> Vec<Px> {
    if fit == 0 || sw <= 0 || sh <= 0 {
        return cover64(src, sw, sh, w, h);
    }
    let mut out = vec![ground; (w * h) as usize];
    if fit == 1 {
        // The largest size with the shape of the picture, which that covers exactly.
        let wide = (sw as i64) * (h as i64) > (sh as i64) * (w as i64);
        let (tw, th) = if wide { (w, (sh as i64 * w as i64 / sw as i64) as i32) } else { ((sw as i64 * h as i64 / sh as i64) as i32, h) };
        let (tw, th) = (tw.max(1), th.max(1));
        let small = cover64(src, sw, sh, tw, th);
        let (x0, y0) = ((w - tw) / 2, (h - th) / 2);
        for y in 0..th {
            let (to, from) = (((y0 + y) * w + x0) as usize, (y * tw) as usize);
            out[to..to + tw as usize].copy_from_slice(&small[from..from + tw as usize]);
        }
        return out;
    }
    let (x0, y0) = ((w - sw) / 2, (h - sh) / 2);
    for y in 0..h {
        for x in 0..w {
            let (px, py) = if fit == 3 { (x % sw, y % sh) } else { (x - x0, y - y0) };
            if (0..sw).contains(&px) && (0..sh).contains(&py) {
                out[(y * w + x) as usize] = src[(py * sw + px) as usize] | color::OPAQUE;
            }
        }
    }
    out
}

/// Scale an 8-bit ARGB image to cover the screen (centre crop).
pub fn from_image(img: &image::Image, w: i32, h: i32) -> Vec<Px> {
    let iw = img.width as i64;
    let ih = img.height as i64;
    let mut out = vec![0u64; (w * h) as usize];
    // cover: scale = max(w/iw, h/ih)
    let (sw, sh) = if (w as i64) * ih > (h as i64) * iw { (w as i64, ih * w as i64 / iw) } else { (iw * h as i64 / ih, h as i64) };
    let ox = (sw - w as i64) / 2;
    let oy = (sh - h as i64) / 2;
    for y in 0..h {
        let sy = ((y as i64 + oy) * ih / sh).clamp(0, ih - 1);
        for x in 0..w {
            let sx = ((x as i64 + ox) * iw / sw).clamp(0, iw - 1);
            out[(y * w + x) as usize] = color::argb8(img.pixels[(sy * iw + sx) as usize]) | color::OPAQUE;
        }
    }
    out
}
