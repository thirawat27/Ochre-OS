//! Writes pictures as JPEG: baseline, with the colors at half the size (4:2:0) and the usual
//! tables of the standard (ITU-T T.81, annex K). Every strip of 16 rows can be read without the ones
//! before it, so a strip that has not changed since the last picture is not made again.

/// Places in a block, in the order in which they are written.
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29,
    22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Steps of brightness and of color at quality 50, row by row.
const STEPS: [[u8; 64]; 2] = [
    [
        16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68,
        109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
    ],
    [
        17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
        99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    ],
];

/// How many codes there are of each length, and what they stand for: first of the brightness, then of the colors.
type Codes = ([u8; 16], &'static [u8]);

const LEVEL: [Codes; 2] = [
    ([0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    ([0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
];

const DETAIL: [Codes; 2] = [
    (
        [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d],
        &[
            0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08,
            0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
            0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59,
            0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
            0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6,
            0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
            0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
        ],
    ),
    (
        [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77],
        &[
            0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91,
            0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
            0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58,
            0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
            0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4,
            0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
            0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
        ],
    ),
];

/// The code of each value and its length in bits.
type Words = [(u16, u8); 256];

fn words((counts, values): &Codes) -> Words {
    let mut all = [(0, 0); 256];
    let (mut code, mut values) = (0u16, values.iter());
    for (n, length) in counts.iter().zip(1u8..) {
        for v in values.by_ref().take(usize::from(*n)) {
            all[usize::from(*v)] = (code, length);
            code += 1;
        }
        code <<= 1;
    }
    all
}

/// Collects bits.
struct Bits<'a> {
    out: &'a mut Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    fn put(&mut self, code: u32, length: u32) {
        self.held = self.held << length | u64::from(code);
        self.count += length;
        while self.count >= 8 {
            self.count -= 8;
            let byte = (self.held >> self.count) as u8;
            self.out.push(byte);
            // An 0xff in the picture is no marker.
            if byte == 0xff {
                self.out.push(0);
            }
        }
    }

    /// Fills the last byte.
    fn end(mut self) {
        self.put(0x7f, 7);
    }
}

/// Eight steps of the transform, `apart` from each other. Its results are too large by [`GAIN`].
fn turn(b: &mut [f32; 64], from: usize, apart: usize) {
    let at = |i: usize| from + i * apart;
    let (s, d): ([f32; 4], [f32; 4]) = (std::array::from_fn(|i| b[at(i)] + b[at(7 - i)]), std::array::from_fn(|i| b[at(i)] - b[at(7 - i)]));
    let (a, c) = (s[0] + s[3], s[1] + s[2]);
    let (e, f) = (s[0] - s[3], s[1] - s[2]);
    b[at(0)] = a + c;
    b[at(4)] = a - c;
    let g = (f + e) * 0.707_106_77;
    b[at(2)] = e + g;
    b[at(6)] = e - g;
    let (h, i, j) = (d[3] + d[2], d[2] + d[1], d[1] + d[0]);
    let k = (h - j) * 0.382_683_43;
    let l = h * 0.541_196_1 + k;
    let m = j * 1.306_563 + k;
    let n = i * 0.707_106_77;
    let (o, p) = (d[0] + n, d[0] - n);
    b[at(5)] = p + l;
    b[at(3)] = p - l;
    b[at(1)] = o + m;
    b[at(7)] = o - m;
}

/// What [`turn`] leaves to the steps: the cosines of the eight waves.
const GAIN: [f32; 8] = [1.0, 1.387_039_8, 1.306_563, 1.175_875_6, 1.0, 0.785_694_96, 0.541_196_1, 0.275_899_38];

/// Rows in a strip.
const STRIP: usize = 16;

/// Writes pictures with the same quality.
pub struct Encoder {
    /// The size and the points of the last picture, and its strips.
    last: (usize, usize, Vec<u8>),
    strips: Vec<Vec<u8>>,
    /// In the order of [`ZIGZAG`].
    steps: [[u8; 64]; 2],
    /// What a value is multiplied with, row by row.
    parts: [[f32; 64]; 2],
    level: [Words; 2],
    detail: [Words; 2],
}

impl Encoder {
    /// `quality` is from 1 to 100.
    pub fn new(quality: u32) -> Self {
        let q = quality.clamp(1, 100);
        let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
        let steps = STEPS.map(|s| s.map(|v| ((u32::from(v) * scale + 50) / 100).clamp(1, 255) as u8));
        Self {
            last: (0, 0, Vec::new()),
            strips: Vec::new(),
            parts: steps.map(|s| std::array::from_fn(|i| 1.0 / (f32::from(s[i]) * GAIN[i / 8] * GAIN[i % 8] * 8.0))),
            steps: steps.map(|s| ZIGZAG.map(|i| s[usize::from(i)])),
            level: [words(&LEVEL[0]), words(&LEVEL[1])],
            detail: [words(&DETAIL[0]), words(&DETAIL[1])],
        }
    }

    fn head(&self, width: u16, height: u16, out: &mut Vec<u8>) {
        out.extend(b"\xff\xd8\xff\xe0\x00\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        for (i, s) in (0u8..).zip(&self.steps) {
            out.extend([0xff, 0xdb, 0, 67, i]);
            out.extend(s);
        }
        let ([h, i], [w, x]) = (height.to_be_bytes(), width.to_be_bytes());
        out.extend([0xff, 0xc0, 0, 17, 8, h, i, w, x, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        for (kind, codes) in [(0u8, &LEVEL), (0x10, &DETAIL)] {
            for (i, (counts, values)) in (0u8..).zip(codes) {
                out.extend([0xff, 0xc4, 0, 19 + values.len() as u8, kind | i]);
                out.extend(counts);
                out.extend(*values);
            }
        }
        // After how many squares it begins anew.
        let [n, m] = width.div_ceil(16).to_be_bytes();
        out.extend([0xff, 0xdd, 0, 4, n, m]);
        out.extend([0xff, 0xda, 0, 12, 3, 1, 0, 2, 0x11, 3, 0x11, 0, 63, 0]);
    }

    fn block(&self, mut b: [f32; 64], kind: usize, last: &mut i32, bits: &mut Bits) {
        (0..8).for_each(|i| turn(&mut b, i * 8, 1));
        (0..8).for_each(|i| turn(&mut b, i, 8));
        for (v, part) in b.iter_mut().zip(&self.parts[kind]) {
            *v *= part;
        }
        // The nearest number, without a call for each, and none that has no code.
        let whole = |v: f32| ((v + 16384.5) as i32 - 16384).clamp(-1023, 1023);
        // How many bits a number has, and those bits: a negative one is written one less.
        let number = |v: i32| {
            let size = 32 - v.unsigned_abs().leading_zeros();
            (size, (if v < 0 { v - 1 } else { v }) as u32 & ((1 << size) - 1))
        };
        let level = whole(b[0]);
        let (size, value) = number(level - *last);
        *last = level;
        let (code, length) = self.level[kind][size as usize];
        bits.put(u32::from(code) << size | value, u32::from(length) + size);
        let detail = &self.detail[kind];
        let mut zeros = 0;
        for i in &ZIGZAG[1..] {
            let v = whole(b[usize::from(*i)]);
            if v == 0 {
                zeros += 1;
                continue;
            }
            while zeros > 15 {
                bits.put(detail[0xf0].0.into(), detail[0xf0].1.into());
                zeros -= 16;
            }
            let (size, value) = number(v);
            let (code, length) = detail[zeros << 4 | size as usize];
            bits.put(u32::from(code) << size | value, u32::from(length) + size);
            zeros = 0;
        }
        if zeros > 0 {
            bits.put(detail[0].0.into(), detail[0].1.into());
        }
    }

    /// Up to 16 rows of a picture that is `width` wide.
    fn strip(&self, width: usize, rgb: &[u8], out: &mut Vec<u8>) {
        out.clear();
        let rows = rgb.len() / (3 * width);
        let mut bits = Bits { out, held: 0, count: 0 };
        let mut last = [0; 3];
        for x in (0..width).step_by(16) {
            let mut light = [[0.0f32; 64]; 4];
            let mut color = [[0.0f32; 64]; 2];
            for i in 0..16 {
                // The last ones are repeated beyond the edge.
                let row = &rgb[i.min(rows - 1) * width * 3..][..width * 3];
                for j in 0..16 {
                    let at = (x + j).min(width - 1) * 3;
                    let [r, g, b] = [row[at], row[at + 1], row[at + 2]].map(f32::from);
                    light[i / 8 * 2 + j / 8][i % 8 * 8 + j % 8] = 0.299 * r + 0.587 * g + 0.114 * b - 128.0;
                    let place = i / 2 * 8 + j / 2;
                    color[0][place] += 0.25 * (-0.168_736 * r - 0.331_264 * g + 0.5 * b);
                    color[1][place] += 0.25 * (0.5 * r - 0.418_688 * g - 0.081_312 * b);
                }
            }
            for l in light {
                self.block(l, 0, &mut last[0], &mut bits);
            }
            for (c, last) in color.into_iter().zip(&mut last[1..]) {
                self.block(c, 1, last, &mut bits);
            }
        }
        bits.end();
    }

    /// Puts a picture behind `out`. `rgb` has three bytes for each point, row by row.
    pub fn write(&mut self, width: usize, height: usize, rgb: &[u8], out: &mut Vec<u8>) {
        assert!((1..=65535).contains(&width) && (1..=65535).contains(&height) && rgb.len() == width * height * 3);
        let size = STRIP * width * 3;
        let mut strips = std::mem::take(&mut self.strips);
        let known = self.last.0 == width && self.last.1 == height;
        strips.resize_with(height.div_ceil(STRIP), Vec::new);
        let old = self.last.2.chunks(size).map(Some).chain(std::iter::repeat(None));
        for ((now, out), old) in rgb.chunks(size).zip(&mut strips).zip(old) {
            if !known || Some(now) != old {
                self.strip(width, now, out);
            }
        }
        self.head(width as u16, height as u16, out);
        for (i, strip) in strips.iter().enumerate() {
            if i > 0 {
                out.extend([0xff, 0xd0 + ((i - 1) % 8) as u8]);
            }
            out.extend(strip);
        }
        out.extend([0xff, 0xd9]);
        self.strips = strips;
        self.last.2.clear();
        self.last.2.extend(rgb);
        (self.last.0, self.last.1) = (width, height);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mean of the squared differences after writing and reading.
    fn wrong(width: usize, height: usize, quality: u32, point: impl Fn(usize, usize) -> [u8; 3]) -> f64 {
        let rgb: Vec<u8> = (0..width * height).flat_map(|i| point(i % width, i / width)).collect();
        let mut out = Vec::new();
        Encoder::new(quality).write(width, height, &rgb, &mut out);
        let back = image::decode(&out).unwrap();
        assert_eq!((back.width as usize, back.height as usize), (width, height));
        let far = |(p, c): (&u32, &[u8])| (0..3).map(|i| (f64::from((p >> (16 - 8 * i)) as u8) - f64::from(c[i])).powi(2)).sum::<f64>();
        back.pixels.iter().zip(rgb.chunks(3)).map(far).sum::<f64>() / rgb.len() as f64
    }

    #[test]
    fn the_tables_are_whole() {
        for (counts, values) in LEVEL.iter().chain(&DETAIL) {
            assert_eq!(counts.iter().map(|c| usize::from(*c)).sum::<usize>(), values.len());
            let mut all = values.to_vec();
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), values.len());
        }
        let mut all = ZIGZAG;
        all.sort_unstable();
        assert!((0..64).eq(all));
    }

    #[test]
    fn a_picture_comes_back_as_it_was() {
        assert!(wrong(160, 96, 90, |x, y| [x as u8, (y * 2) as u8, (x + y) as u8 / 2]) < 4.0);
        // Black on white, as text is.
        assert!(wrong(64, 64, 90, |x, y| [if (x / 3 + y / 5) % 2 == 0 { 0 } else { 255 }; 3]) < 12.0);
        for c in [[0; 3], [255; 3], [255, 0, 0], [0, 255, 0], [0, 0, 255], [217, 130, 43]] {
            assert!(wrong(16, 16, 90, |_, _| c) < 6.0, "{c:?}");
        }
    }

    #[test]
    fn all_sizes_and_qualities_can_be_read() {
        for (w, h) in [(1, 1), (1, 40), (17, 9), (15, 16), (33, 1), (16, 17)] {
            assert!(wrong(w, h, 85, |x, y| [100 + x as u8, 100 + y as u8, 90]) < 12.0, "{w} x {h}");
        }
        for quality in [0, 1, 10, 50, 100, 1000] {
            // Noise has the largest numbers.
            let mut n = 7u32;
            let noise: Vec<u8> = (0..48 * 48 * 3)
                .map(|_| {
                    n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    if n >> 31 == 0 { 0 } else { 255 }
                })
                .collect();
            wrong(48, 48, quality, |x, y| noise[(y * 48 + x) * 3..][..3].try_into().unwrap());
        }
    }

    #[test]
    fn what_has_not_changed_is_as_if_it_were_new() {
        let picture = |c: u8, h: usize| -> Vec<u8> { (0..50 * h).flat_map(|i| if i / 50 == 40 { [c; 3] } else { [i as u8, (i / 50) as u8, 9] }).collect() };
        let mut e = Encoder::new(80);
        for (c, h) in [(0, 70), (0, 70), (200, 70), (200, 33), (7, 70), (0, 70)] {
            let (mut a, mut b) = (Vec::new(), Vec::new());
            e.write(50, h, &picture(c, h), &mut a);
            Encoder::new(80).write(50, h, &picture(c, h), &mut b);
            assert!(a == b, "{c} {h}");
        }
    }
}
