//! Cuts what is under the pointer out of the picture of the screen, and enlarges it.

/// How many times larger things get.
pub const ZOOMS: [usize; 5] = [2, 4, 8, 16, 32];

/// A picture of the whole screen, 16 bits for each color with blue in the lowest ones.
pub struct Screen {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u64>,
}

impl Screen {
    /// The color at a place in 8 bits each, or nothing beside the screen.
    pub fn at(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        let p = *self.pixels.get(y * self.width + x).filter(|_| x < self.width && y < self.height)?;
        Some([(p >> 40) as u8, (p >> 24) as u8, (p >> 8) as u8])
    }

    /// `width` by `height` pixels in RGBA in which everything is `zoom` times larger, with the
    /// place in the middle. What is beside the screen is gray.
    pub fn enlarged(&self, place: (i32, i32), width: usize, height: usize, zoom: usize) -> Vec<u8> {
        // From the middle of the pixel at the place, so that it is in the middle of the picture.
        let from = |i: usize, size: usize| (i as i32 - size as i32 / 2 + zoom as i32 / 2).div_euclid(zoom as i32);
        let mut out = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            // The same line comes `zoom` times.
            if y > 0 && from(y, height) == from(y - 1, height) {
                out.extend_from_within(out.len() - width * 4..);
                continue;
            }
            for x in 0..width {
                let [r, g, b] = self.at(place.0 + from(x, width), place.1 + from(y, height)).unwrap_or([0x80; 3]);
                out.extend([r, g, b, 255]);
            }
        }
        out
    }
}

/// A color as in style sheets.
pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red tells the column, green the row.
    fn screen() -> Screen {
        let pixels = (0..20 * 10).map(|i| ((i % 20) << 8) << 32 | ((i / 20) << 8) << 16 | 0xffff).collect();
        Screen { width: 20, height: 10, pixels }
    }

    #[test]
    fn colors_are_read_at_their_place() {
        let s = screen();
        assert_eq!((s.at(3, 2), s.at(19, 9)), (Some([3, 2, 255]), Some([19, 9, 255])));
        assert_eq!((s.at(20, 0), s.at(0, 10), s.at(-1, 0)), (None, None, None));
        assert_eq!(hex([3, 0x2a, 255]), "#032aff");
    }

    #[test]
    fn the_place_is_in_the_middle_at_every_size() {
        let s = screen();
        for zoom in ZOOMS {
            for (w, h) in [(101, 77), (64, 64), (1, 1)] {
                let p = s.enlarged((7, 5), w, h, zoom);
                assert_eq!(p.len(), w * h * 4);
                let i = (h / 2 * w + w / 2) * 4;
                assert_eq!(p[i..i + 3], [7, 5, 255], "{zoom} {w}");
                let row = &p[h / 2 * w * 4..][..w * 4];
                let same = row.chunks(4).filter(|c| c[0] == 7 && c[2] == 255).count();
                assert_eq!(same, zoom.min(w), "one pixel is as wide as the zoom");
            }
        }
    }

    #[test]
    fn beside_the_screen_it_is_gray() {
        let p = screen().enlarged((0, 0), 8, 8, 2);
        assert_eq!((p[0], p[4 * 63]), (0x80, 2));
    }
}
