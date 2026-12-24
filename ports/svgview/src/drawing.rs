//! Drawings: from a file to pixels.

use std::io::Read;
use std::path::Path;

use alovira::Picture;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{ImageHrefResolver, Options, Resolvers, Tree};

use crate::fonts::Fonts;
use crate::say;

/// Larger files are not read.
const MOST_BYTES: u64 = 64 << 20;
/// Longest side of a picture that is saved.
pub const MOST_SIDE: u32 = 8192;

pub struct Drawing {
    tree: Tree,
    /// Of the file.
    pub bytes: u64,
}

/// A part of a drawing, in its own units, and how many pixels one of them gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub width: u32,
    pub height: u32,
}

impl Drawing {
    pub fn read(path: &str) -> Result<Self, String> {
        let cannot = |e: std::io::Error| format!("{}: {e}", say("Cannot read the file", "อ่านไฟล์ไม่ได้"));
        let bytes = std::fs::metadata(path).map_err(cannot)?.len();
        if bytes > MOST_BYTES {
            return Err(say("The file is too large.", "ไฟล์ใหญ่เกินไป").into());
        }
        let mut data = std::fs::read(path).map_err(cannot)?;
        if data.starts_with(&[0x1f, 0x8b]) {
            data = unpacked(&data)?;
        }
        Self::parse(&data, Path::new(path).parent()).map(|tree| Self { tree, bytes })
    }

    /// `folder`: where pictures that the drawing names are.
    fn parse(data: &[u8], folder: Option<&Path>) -> Result<Tree, String> {
        let options = Options { resources_dir: folder.map(Path::to_path_buf), font_family: "Noto Sans".into(), ..Options::default() };
        let resolvers = Resolvers { image_href: ImageHrefResolver::default(), font: &Fonts };
        Tree::from_data(data, &options, &resolvers)
            .map_err(|e| format!("{} ({e})", say("This is no SVG drawing, or it is damaged.", "ไฟล์นี้ไม่ใช่ภาพ SVG หรือเสียหาย")))
    }

    /// Width and height in its own units.
    pub fn size(&self) -> (f32, f32) {
        let s = self.tree.size();
        (s.width(), s.height())
    }

    fn pixels(&self, p: Part) -> Option<Pixmap> {
        let mut map = Pixmap::new(p.width, p.height)?;
        resvg::render(&self.tree, Transform::from_row(p.scale, 0.0, 0.0, p.scale, -p.x * p.scale, -p.y * p.scale), &mut map.as_mut());
        Some(map)
    }

    /// A part of it for the window.
    pub fn draw(&self, part: Part) -> Option<Picture> {
        let map = self.pixels(part)?;
        let rgba = map.pixels().iter().map(|p| p.demultiply()).flat_map(|c| [c.red(), c.green(), c.blue(), c.alpha()]).collect();
        Some(Picture { width: part.width, height: part.height, rgba })
    }

    /// Width and height of a picture of all of it, `width` pixels wide.
    pub fn picture_size(&self, width: u32) -> (u32, u32) {
        let (w, h) = self.size();
        let height = (f64::from(width) * f64::from(h) / f64::from(w)).round();
        (width, height.clamp(1.0, f64::from(u32::MAX)) as u32)
    }

    /// The width that it is saved in unless one asks for another.
    pub fn usual_width(&self) -> u32 {
        let (w, h) = self.size();
        // Small ones are icons, which look bad when somebody makes them larger later.
        let scale = (1024.0 / w.max(h)).max(1.0).min(MOST_SIDE as f32 / w.max(h));
        ((w * scale).round() as u32).clamp(1, MOST_SIDE)
    }

    /// Writes a PNG file. Returns the size of the picture.
    pub fn save(&self, path: &str, width: u32) -> Result<(u32, u32), String> {
        let (width, height) = self.picture_size(width);
        if width == 0 || width.max(height) > MOST_SIDE {
            return Err(format!("{} ({width} × {height})", say("A picture of this size cannot be made.", "สร้างภาพขนาดนี้ไม่ได้")));
        }
        let cannot = |e: &dyn std::fmt::Display| format!("{}: {e}", say("Cannot save the picture", "บันทึกภาพไม่ได้"));
        let part = Part { x: 0.0, y: 0.0, scale: width as f32 / self.size().0, width, height };
        let png = self.pixels(part).ok_or_else(|| cannot(&"out of memory"))?.encode_png().map_err(|e| cannot(&e))?;
        std::fs::write(path, png).map_err(|e| cannot(&e))?;
        Ok((width, height))
    }
}

/// What is in an SVGZ file. usvg would do that as well, but without a limit.
fn unpacked(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let done = flate2::read::GzDecoder::new(data).take(MOST_BYTES + 1).read_to_end(&mut out);
    done.map_err(|e| format!("{} ({e})", say("The file is damaged.", "ไฟล์เสียหาย")))?;
    if out.len() as u64 > MOST_BYTES {
        return Err(say("The file is too large.", "ไฟล์ใหญ่เกินไป").into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Drawing {
        Drawing { tree: Drawing::parse(text.as_bytes(), None).unwrap(), bytes: 0 }
    }

    const FLAG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"><rect width="2" height="2" fill="#ff0000"/><rect x="2" width="2" height="2" fill="#0000ff" fill-opacity="0.5"/></svg>"##;

    #[test]
    fn a_part_is_drawn_at_any_scale() {
        let d = of(FLAG);
        assert_eq!(d.size(), (4.0, 2.0));
        let p = d.draw(Part { x: 1.0, y: 0.0, scale: 10.0, width: 20, height: 20 }).unwrap();
        assert_eq!((p.width, p.height, p.rgba.len()), (20, 20, 1600));
        assert_eq!(p.rgba[..4], [255, 0, 0, 255]);
        let last = &p.rgba[1596..];
        assert_eq!((last[0], last[1], last[2]), (0, 0, 255), "colors are not multiplied with the opacity");
        assert!((127..=128).contains(&last[3]));
    }

    #[test]
    fn sizes_of_pictures_keep_the_shape() {
        let d = of(FLAG);
        assert_eq!(d.picture_size(100), (100, 50));
        assert_eq!(d.usual_width(), 1024);
        assert!(d.save("/never", 0).is_err() && d.save("/never", MOST_SIDE + 1).is_err());
        let tall = of(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="100000"/>"#);
        assert!(tall.usual_width() >= 1);
        assert!(tall.save("/never", 100).is_err());
    }

    #[test]
    fn what_is_no_drawing_is_refused() {
        for bad in [&b""[..], b"hello", b"<svg", b"<html></html>", b"\x1f\x8b\x00", b"\xff\xfe<svg/>"] {
            assert!(Drawing::parse(bad, None).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn packed_drawings_have_a_limit() {
        use std::io::Write;
        let pack = |data: &mut dyn Read| {
            let mut w = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            std::io::copy(data, &mut w).unwrap();
            w.flush().unwrap();
            w.finish().unwrap()
        };
        assert_eq!(unpacked(&pack(&mut FLAG.as_bytes())).unwrap(), FLAG.as_bytes());
        assert!(unpacked(&pack(&mut std::io::repeat(b' ').take(MOST_BYTES + 9))).is_err());
        assert!(unpacked(b"\x1f\x8b\x08").is_err());
    }

    #[test]
    fn deep_and_endless_drawings_come_to_an_end() {
        let deep = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{}{}</svg>"#, "<g>".repeat(5000), "</g>".repeat(5000));
        _ = std::thread::Builder::new().stack_size(crate::STACK).spawn(move || Drawing::parse(deep.as_bytes(), None).is_ok()).unwrap().join().unwrap();
        let ring = r##"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g></svg>"##;
        // A drawing or an error, but an answer.
        if let Err(e) = Drawing::parse(ring.as_bytes(), None) {
            println!("{e}");
        }
    }
}
