//! Pages as pictures (PWG Raster, PWG 5102.4), for printers that do not read PDF. All that follow
//! IPP Everywhere take these.

use alovira::tr;
use pdfview::document::{Document, Part};

/// Points in an inch, as every printer has them.
pub const DOTS: u32 = 300;
/// The number of the shades of grey in the head.
const GREY: u32 = 18;

/// One page: its size in dots, and a byte for each, 255 for white.
struct Picture {
    width: usize,
    height: usize,
    dots: Vec<u8>,
}

fn head(p: &Picture, name: &str, size: (f32, f32), pages: usize) -> Vec<u8> {
    let mut h = vec![0; 1796];
    let mut text = |at: usize, t: &str| h[at..at + t.len()].copy_from_slice(t.as_bytes());
    text(0, "PwgRaster");
    text(1732, name);
    let numbers = [
        (276, DOTS),
        (280, DOTS),
        (340, 1),
        (352, size.0.round() as u32),
        (356, size.1.round() as u32),
        (372, p.width as u32),
        (376, p.height as u32),
        // Bits of a colour and of a dot, and bytes of a line.
        (384, 8),
        (388, 8),
        (392, p.width as u32),
        (400, GREY),
        (420, 1),
        (452, pages as u32),
        // Neither side is turned.
        (456, 1),
        (460, 1),
    ];
    for (at, n) in numbers {
        h[at..at + 4].copy_from_slice(&n.to_be_bytes());
    }
    h
}

/// A line: bytes that are the same many times, and those that are not.
fn pack(line: &[u8], out: &mut Vec<u8>) {
    let mut rest = line;
    while let Some(first) = rest.first() {
        let same = rest.iter().take(128).take_while(|b| *b == first).count();
        if same > 1 || rest.len() == 1 {
            out.extend([(same - 1) as u8, *first]);
            rest = &rest[same..];
            continue;
        }
        let other = rest.windows(2).take(127).take_while(|w| w[0] != w[1]).count().max(1);
        // One alone is written like many.
        out.push(if other == 1 { 0 } else { (257 - other) as u8 });
        out.extend(&rest[..other]);
        rest = &rest[other..];
    }
}

fn write(p: &Picture, out: &mut Vec<u8>) {
    let lines: Vec<&[u8]> = p.dots.chunks_exact(p.width).collect();
    let mut at = 0;
    while at < lines.len() {
        let same = lines[at..].iter().take(256).take_while(|l| **l == lines[at]).count();
        out.push((same - 1) as u8);
        pack(lines[at], out);
        at += same;
    }
}

/// Draws the pages of a PDF file.
pub fn from_pdf(pdf: Vec<u8>, media: &str) -> Result<Vec<u8>, String> {
    let bad = || tr("The document cannot be drawn.").to_owned();
    let document = Document::parse(pdf, "").map_err(|_| bad())?;
    let sizes = document.facts().pages;
    let cache = Default::default();
    let mut out = b"RaS2".to_vec();
    for (page, size) in sizes.iter().enumerate() {
        let scale = DOTS as f32 / 72.0;
        let (width, height) = ((size.0 * scale).round() as u32, (size.1 * scale).round() as u32);
        let (map, _) = document.draw(&cache, Part { page, scale, x: 0, y: 0, width, height }).ok_or_else(bad)?;
        let grey = |p: &[u8; 4]| ((u32::from(p[0]) * 77 + u32::from(p[1]) * 151 + u32::from(p[2]) * 28) >> 8) as u8;
        let dots = map.data_as_u8_slice().as_chunks::<4>().0.iter().map(grey).collect();
        let p = Picture { width: width as usize, height: height as usize, dots };
        out.extend(head(&p, media, *size, sizes.len()));
        write(&p, &mut out);
    }
    Ok(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Reads the lines again.
    fn unpack(mut data: &[u8], width: usize, height: usize) -> (Vec<u8>, usize) {
        let whole = data.len();
        let mut out = Vec::new();
        while out.len() < width * height {
            let (times, mut line) = (usize::from(data[0]) + 1, Vec::new());
            data = &data[1..];
            while line.len() < width {
                let n = usize::from(data[0]);
                if n < 128 {
                    line.extend(std::iter::repeat_n(data[1], n + 1));
                    data = &data[2..];
                } else {
                    line.extend(&data[1..=257 - n]);
                    data = &data[258 - n..];
                }
            }
            assert_eq!(line.len(), width);
            out.extend(line.repeat(times));
        }
        (out, whole - data.len())
    }

    /// The pages of a file: width, height and dots.
    pub fn read(data: &[u8]) -> Vec<(usize, usize, Vec<u8>)> {
        assert_eq!(&data[..4], b"RaS2");
        let (mut at, mut out) = (4, Vec::new());
        while at < data.len() {
            let h = &data[at..at + 1796];
            assert!(h.starts_with(b"PwgRaster\0"));
            let n = |i: usize| u32::from_be_bytes(h[i..i + 4].try_into().unwrap()) as usize;
            assert_eq!((n(276), n(384), n(388), n(392), n(400), n(420)), (300, 8, 8, n(372), 18, 1));
            let (dots, used) = unpack(&data[at + 1796..], n(372), n(376));
            out.push((n(372), n(376), dots));
            at += 1796 + used;
        }
        out
    }

    #[test]
    fn lines_come_back_as_they_were() {
        let mut dots = vec![255u8; 300 * 600];
        (0..300).for_each(|i| dots[i] = (i * 7) as u8);
        (0..150).for_each(|i| dots[300 * 5 + 2 * i] = 0);
        dots[300 * 9 + 299] = 1;
        dots[300 * 599] = 3;
        let p = Picture { width: 300, height: 600, dots };
        let mut out = Vec::new();
        write(&p, &mut out);
        assert_eq!(unpack(&out, 300, 600), (p.dots, out.len()));
        assert!(out.len() < 1500);
    }

    #[test]
    fn a_page_has_ink_where_the_text_is() {
        let pdf = super::super::pdf::tests::sample("# ที่นี่\n\nHello");
        let r = from_pdf(pdf, "iso_a4_210x297mm").unwrap();
        let all = read(&r);
        let (w, h, dots) = &all[0];
        assert_eq!((all.len(), *w, *h), (1, 2480, 3508));
        let dark = |from: usize, to: usize| dots[from * w..to * w].iter().filter(|d| **d < 100).count();
        assert!(dark(200, 700) > 1000 && dark(1000, 3000) == 0);
        assert!(from_pdf(b"no".to_vec(), "").is_err());
    }
}
