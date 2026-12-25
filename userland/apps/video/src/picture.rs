//! A picture as the decoders give it, and the same as pixels in the size of the screen.

/// How the three planes become colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

impl Matrix {
    /// What nearly all files mean that do not say it.
    pub fn usual(height: usize) -> Self {
        if height < 720 { Self::Bt601 } else { Self::Bt709 }
    }

    /// From the number that H.264 and AV1 use.
    pub fn of(number: u8, height: usize) -> Self {
        match number {
            1 => Self::Bt709,
            5..=7 => Self::Bt601,
            9 | 10 => Self::Bt2020,
            _ => Self::usual(height),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Plane {
    pub data: Vec<u8>,
    pub width: usize,
    pub height: usize,
    /// From one line to the next.
    pub stride: usize,
}

impl Plane {
    /// Takes a plane only if all its lines are there.
    pub fn new(data: Vec<u8>, width: usize, height: usize, stride: usize) -> Option<Self> {
        let is_whole = width > 0 && height > 0 && stride >= width && data.len() >= stride.checked_mul(height - 1)?.checked_add(width)?;
        is_whole.then_some(Self { data, width, height, stride })
    }

    /// The same from numbers of more bits.
    pub fn deep(data: &[u16], bits: u32, width: usize, height: usize, stride: usize) -> Option<Self> {
        let down = bits.saturating_sub(8);
        Self::new(data.iter().map(|v| (v >> down).min(255) as u8).collect(), width, height, stride)
    }

    fn line(&self, y: usize) -> &[u8] {
        &self.data[y * self.stride..][..self.width]
    }
}

#[derive(Clone, Debug)]
pub enum Pixels {
    /// Brightness, blue and red.
    Yuv {
        planes: [Plane; 3],
        matrix: Matrix,
        /// All values are used, and not only 16 to 235.
        full: bool,
    },
    Rgba(Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub time: f64,
    pub width: usize,
    pub height: usize,
    pub pixels: Pixels,
}

/// Where the points of one side come from: a place and how much of the next one, up to 128.
fn places(from: usize, to: usize) -> Vec<(u32, u16)> {
    let step = from as f64 / to as f64;
    let one = |i: usize| {
        let at = ((i as f64 + 0.5) * step - 0.5).clamp(0.0, (from - 1) as f64);
        // The last one has no next.
        let place = (at as usize).min(from.saturating_sub(2));
        (place as u32, ((at - place as f64) * 128.0) as u16)
    };
    (0..to).map(one).collect()
}

/// One plane, line by line in another size.
struct Scaler<'a> {
    plane: &'a Plane,
    across: Vec<(u32, u16)>,
    down: Vec<(u32, u16)>,
    /// Two lines of the plane in one.
    mixed: Vec<u8>,
    out: Vec<u8>,
}

impl<'a> Scaler<'a> {
    fn new(plane: &'a Plane, width: usize, height: usize) -> Self {
        Self { plane, across: places(plane.width, width), down: places(plane.height, height), mixed: vec![0; plane.width], out: vec![0; width] }
    }

    fn line(&mut self, y: usize) -> &[u8] {
        let (place, next) = self.down[y];
        let line = if next == 0 {
            self.plane.line(place as usize)
        } else {
            let (a, b) = (self.plane.line(place as usize), self.plane.line((place as usize + 1).min(self.plane.height - 1)));
            for ((m, a), b) in self.mixed.iter_mut().zip(a).zip(b) {
                *m = ((u16::from(*a) * (128 - next) + u16::from(*b) * next + 64) >> 7) as u8;
            }
            &self.mixed
        };
        if self.plane.width == self.out.len() || line.len() < 2 {
            if line.len() == self.out.len() {
                return line;
            }
            self.out.fill(line[0]);
            return &self.out;
        }
        for (o, (place, next)) in self.out.iter_mut().zip(&self.across) {
            let at = *place as usize;
            let (a, b) = (u16::from(line[at]), u16::from(line[at + 1]));
            *o = ((a * (128 - next) + b * next + 64) >> 7) as u8;
        }
        &self.out
    }
}

/// Four factors in steps of 1/64: red from red, green from blue and from red, blue from blue.
fn factors(matrix: Matrix, full: bool) -> [i16; 4] {
    let (kr, kb) = match matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt2020 => (0.2627, 0.0593),
    };
    let kg = 1.0 - kr - kb;
    let range: f64 = if full { 1.0 } else { 255.0 / 224.0 };
    [2.0 * (1.0 - kr), 2.0 * (1.0 - kb) * kb / kg, 2.0 * (1.0 - kr) * kr / kg, 2.0 * (1.0 - kb)].map(|f| (f * range * 64.0).round() as i16)
}

impl Frame {
    /// The picture in another size, as four bytes for each point.
    pub fn draw(&self, width: usize, height: usize) -> Vec<u8> {
        let mut out = vec![255; 4 * width * height];
        if width == 0 || height == 0 {
            return out;
        }
        match &self.pixels {
            Pixels::Yuv { planes, matrix, full } => {
                let [mut y, mut u, mut v] = planes.each_ref().map(|p| Scaler::new(p, width, height));
                let [rv, gu, gv, bu] = factors(*matrix, *full);
                let (dark, light) = if *full { (0, 64) } else { (16, 75) };
                for (n, line) in out.chunks_exact_mut(4 * width).enumerate() {
                    let (y, u, v) = (y.line(n), u.line(n), v.line(n));
                    for (((p, y), u), v) in line.as_chunks_mut::<4>().0.iter_mut().zip(y).zip(u).zip(v) {
                        let y = (i16::from(*y) - dark) * light + 32;
                        let (u, v) = (i16::from(*u) - 128, i16::from(*v) - 128);
                        // More than white or less than black does not wrap around.
                        let c = |x: i16| (y.saturating_add(x) >> 6).clamp(0, 255) as u8;
                        p[0] = c(rv * v);
                        p[1] = c(-gu * u - gv * v);
                        p[2] = c(bu * u);
                    }
                }
            }
            Pixels::Rgba(from) => {
                let (across, down) = (places(self.width, width), places(self.height, height));
                let near = |p: &(u32, u16)| p.0 as usize + usize::from(p.1 >= 64);
                for (line, y) in out.chunks_exact_mut(4 * width).zip(&down) {
                    let source = &from[4 * self.width * near(y).min(self.height - 1)..];
                    for (p, x) in line.as_chunks_mut::<4>().0.iter_mut().zip(&across) {
                        p[..3].copy_from_slice(&source[4 * near(x).min(self.width - 1)..][..3]);
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(y: u8, u: u8, v: u8, matrix: Matrix, full: bool) -> Frame {
        let p = |v: u8, w: usize, h: usize| Plane::new(vec![v; w * h], w, h, w).unwrap();
        Frame { time: 0.0, width: 8, height: 6, pixels: Pixels::Yuv { planes: [p(y, 8, 6), p(u, 4, 3), p(v, 4, 3)], matrix, full } }
    }

    fn is_near(f: &Frame, wanted: [u8; 3]) {
        for (w, h) in [(8, 6), (3, 2), (1, 1), (21, 17)] {
            let d = f.draw(w, h);
            assert_eq!(d.len(), 4 * w * h);
            for p in d.as_chunks::<4>().0 {
                assert!(p[3] == 255 && p.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 3), "{p:?} is not {wanted:?}");
            }
        }
    }

    #[test]
    fn colours_are_right() {
        is_near(&plain(16, 128, 128, Matrix::Bt601, false), [0, 0, 0]);
        is_near(&plain(235, 128, 128, Matrix::Bt709, false), [255, 255, 255]);
        is_near(&plain(255, 128, 128, Matrix::Bt709, true), [255, 255, 255]);
        // Red, as the two standards write it.
        is_near(&plain(81, 90, 240, Matrix::Bt601, false), [255, 0, 0]);
        is_near(&plain(63, 102, 240, Matrix::Bt709, false), [255, 0, 0]);
        // Values that no colour has.
        plain(255, 255, 255, Matrix::Bt2020, false).draw(5, 5);
        plain(0, 0, 0, Matrix::Bt2020, false).draw(5, 5);
    }

    #[test]
    fn a_ramp_stays_a_ramp() {
        let line: Vec<u8> = (0..64).map(|i| 16 + i * 3).collect();
        let grey = Plane::new(vec![128; 32], 32, 1, 32).unwrap();
        let planes = [Plane::new(line, 64, 1, 64).unwrap(), grey.clone(), grey];
        let f = Frame { time: 0.0, width: 64, height: 1, pixels: Pixels::Yuv { planes, matrix: Matrix::Bt601, full: false } };
        for w in [10, 64, 200] {
            let d = f.draw(w, 3);
            let reds: Vec<u8> = d[..4 * w].as_chunks::<4>().0.iter().map(|p| p[0]).collect();
            assert!(reds.is_sorted() && reds[0] < 12 && reds[w - 1] > 200);
        }
    }

    #[test]
    fn a_plane_without_all_its_lines_is_refused() {
        assert!(Plane::new(vec![0; 11], 4, 3, 4).is_none());
        assert!(Plane::new(vec![0; 12], 4, 3, 3).is_none());
        assert!(Plane::new(vec![0; 12], 4, usize::MAX, 4).is_none());
        assert!(Plane::new(vec![0; 14], 4, 3, 5).is_some());
    }

    #[test]
    fn pixels_change_their_size_too() {
        let f = Frame { time: 0.0, width: 2, height: 1, pixels: Pixels::Rgba(vec![9, 9, 9, 255, 200, 200, 200, 255]) };
        let d = f.draw(4, 2);
        assert_eq!(d.as_chunks::<4>().0.iter().map(|p| p[0]).collect::<Vec<_>>(), [9, 9, 200, 200, 9, 9, 200, 200]);
    }
}
