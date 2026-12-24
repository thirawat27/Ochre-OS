//! Makes QR codes after ISO/IEC 18004: all sizes, all strengths, and the three ways of writing that
//! matter here (digits, capital letters, and bytes).

/// How much of a code may be dirty or missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    Low,
    Medium,
    Quarter,
    High,
}

/// Error correction bytes of each block, for the sizes 1 to 40.
const CHECKS: [[u8; 40]; 4] = [
    [
        7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30, 30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
        30, 30,
    ],
    [
        10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
        28, 28,
    ],
    [
        13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30, 30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
        30, 30,
    ],
    [
        17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
        30, 30,
    ],
];

/// Blocks that the bytes are shared out to.
const BLOCKS: [[u8; 40]; 4] = [
    [1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25],
    [1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49],
    [1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29, 34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68],
    [1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35, 37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81],
];

const LETTERS: &[u8; 45] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Digits,
    Letters,
    Bytes,
}

impl Way {
    fn of(text: &str) -> Self {
        if text.bytes().all(|b| b.is_ascii_digit()) {
            Self::Digits
        } else if text.bytes().all(|b| LETTERS.contains(&b)) {
            Self::Letters
        } else {
            Self::Bytes
        }
    }

    /// Its mark, and the bits of the length in small, middle and large codes.
    fn head(self) -> (u32, [usize; 3]) {
        match self {
            Self::Digits => (1, [10, 12, 14]),
            Self::Letters => (2, [9, 11, 13]),
            Self::Bytes => (4, [8, 16, 16]),
        }
    }

    fn bits(self, len: usize) -> usize {
        match self {
            Self::Digits => len / 3 * 10 + [0, 4, 7][len % 3],
            Self::Letters => len / 2 * 11 + len % 2 * 6,
            Self::Bytes => len * 8,
        }
    }
}

#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn push(&mut self, v: u32, n: usize) {
        self.0.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    }

    /// The bits as bytes, with zeros after the last ones.
    fn bytes(&self) -> Vec<u8> {
        self.0.chunks(8).map(|b| b.iter().enumerate().fold(0, |v, (i, b)| v | u8::from(*b) << (7 - i))).collect()
    }
}

/// Places for bits in a code of a size, without the patterns that all codes have.
fn room(version: usize) -> usize {
    let mut n = (16 * version + 128) * version + 64;
    if version >= 2 {
        let marks = version / 7 + 2;
        n -= (25 * marks - 10) * marks - 55;
        if version >= 7 {
            n -= 36;
        }
    }
    n
}

/// Bytes that a code holds for its contents.
fn holds(version: usize, strength: Strength) -> usize {
    let (row, i) = (strength as usize, version - 1);
    room(version) / 8 - usize::from(CHECKS[row][i]) * usize::from(BLOCKS[row][i])
}

/// The product in the field of 256 numbers that the check bytes are counted in.
fn times(a: u8, b: u8) -> u8 {
    let mut z = 0u16;
    for i in (0..8).rev() {
        z = (z << 1) ^ if z & 0x80 != 0 { 0x11d } else { 0 };
        z ^= u16::from(b >> i & 1) * u16::from(a);
    }
    z as u8
}

/// The factors that make `n` check bytes, without the first, which is 1.
fn divisor(n: usize) -> Vec<u8> {
    let mut d = vec![0; n];
    d[n - 1] = 1;
    let mut root = 1;
    for _ in 0..n {
        for i in 0..n {
            d[i] = times(d[i], root) ^ d.get(i + 1).copied().unwrap_or(0);
        }
        root = times(root, 2);
    }
    d
}

fn check_bytes(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut rest = vec![0; divisor.len()];
    for b in data {
        let factor = b ^ rest[0];
        rest.rotate_left(1);
        rest[divisor.len() - 1] = 0;
        rest.iter_mut().zip(divisor).for_each(|(r, d)| *r ^= times(*d, factor));
    }
    rest
}

/// The contents with their check bytes, in the order in which they are drawn.
fn shared_out(data: &[u8], version: usize, strength: Strength) -> Vec<u8> {
    let (row, i) = (strength as usize, version - 1);
    let (blocks, checks) = (usize::from(BLOCKS[row][i]), usize::from(CHECKS[row][i]));
    // The last blocks have a byte more when it does not come out even.
    let (short, long) = (data.len() / blocks, data.len() % blocks);
    let divisor = divisor(checks);
    let mut rest = data;
    let parts: Vec<(&[u8], Vec<u8>)> = (0..blocks)
        .map(|b| {
            let (now, later) = rest.split_at(short + usize::from(b >= blocks - long));
            rest = later;
            (now, check_bytes(now, &divisor))
        })
        .collect();
    let first = (0..=short).flat_map(|i| parts.iter().filter_map(move |p| p.0.get(i)));
    first.chain((0..checks).flat_map(|i| parts.iter().map(move |p| &p.1[i]))).copied().collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    pub version: usize,
    /// Dark or light places in one row.
    pub side: usize,
    dark: Vec<bool>,
    /// Places that belong to the patterns of all codes.
    fixed: Vec<bool>,
}

impl Code {
    /// The smallest code that holds the text, or nothing when it is too long for any.
    pub fn new(text: &str, strength: Strength) -> Option<Self> {
        let way = Way::of(text);
        let (mark, lengths) = way.head();
        let length = |v: usize| lengths[usize::from(v > 9) + usize::from(v > 26)];
        let fits = |v: &usize| text.len() < 1 << length(*v) && 4 + length(*v) + way.bits(text.len()) <= 8 * holds(*v, strength);
        let version = (1..=40).find(fits)?;
        let mut bits = Bits::default();
        bits.push(mark, 4);
        bits.push(text.len() as u32, length(version));
        let bytes = text.as_bytes();
        let sign = |b: &u8| LETTERS.iter().position(|l| l == b).unwrap_or(0) as u32;
        match way {
            Way::Digits => bytes.chunks(3).for_each(|c| bits.push(c.iter().fold(0, |v, b| v * 10 + sign(b)), 3 * c.len() + 1)),
            Way::Letters => bytes.chunks(2).for_each(|c| bits.push(c.iter().fold(0, |v, b| v * 45 + sign(b)), 5 * c.len() + 1)),
            Way::Bytes => bytes.iter().for_each(|b| bits.push((*b).into(), 8)),
        }
        // The end mark, then what fills the code up.
        let most = holds(version, strength);
        bits.push(0, (8 * most - bits.0.len()).min(4));
        let mut data = bits.bytes();
        data.extend([0xec, 0x11].iter().cycle().take(most - data.len()));

        let side = 4 * version + 17;
        let mut code = Self { version, side, dark: vec![false; side * side], fixed: vec![false; side * side] };
        code.draw_patterns();
        code.draw_data(&shared_out(&data, version, strength));
        let masked = |mask: usize| {
            let mut c = code.clone();
            c.mask(mask);
            c.draw_format(strength, mask);
            c
        };
        (0..8).map(masked).min_by_key(Self::badness)
    }

    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.side + x]
    }

    /// The code with its light border as pixels, `scale` for each place.
    pub fn pixels(&self, scale: usize) -> (usize, Vec<bool>) {
        const BORDER: usize = 4;
        let side = (self.side + 2 * BORDER) * scale;
        let inside = |v: usize| (v / scale).checked_sub(BORDER).filter(|v| *v < self.side);
        let dark = |i: usize| inside(i % side).zip(inside(i / side)).is_some_and(|(x, y)| self.is_dark(x, y));
        (side, (0..side * side).map(dark).collect())
    }

    fn set(&mut self, x: usize, y: usize, dark: bool) {
        let i = y * self.side + x;
        (self.dark[i], self.fixed[i]) = (dark, true);
    }

    fn draw_patterns(&mut self) {
        let side = self.side;
        for i in 0..side {
            self.set(6, i, i % 2 == 0);
            self.set(i, 6, i % 2 == 0);
        }
        // The three large squares with their light edge.
        for (cx, cy) in [(3, 3), (side as i32 - 4, 3), (3, side as i32 - 4)] {
            for (dx, dy) in (-4..=4).flat_map(|y| (-4..=4).map(move |x| (x, y))) {
                let (x, y) = (cx + dx, cy + dy);
                if (0..side as i32).contains(&x) && (0..side as i32).contains(&y) {
                    let ring = i32::max(dx.abs(), dy.abs());
                    self.set(x as usize, y as usize, ring != 2 && ring != 4);
                }
            }
        }
        // The small ones, except where the large ones are.
        let places = marks(self.version);
        let last = places.len().saturating_sub(1);
        for (i, x) in places.iter().enumerate() {
            for (j, y) in places.iter().enumerate() {
                if matches!((i, j), (0, 0)) || (i, j) == (0, last) || (i, j) == (last, 0) {
                    continue;
                }
                for (dx, dy) in (0..5usize).flat_map(|y| (0..5usize).map(move |x| (x, y))) {
                    let ring = dx.abs_diff(2).max(dy.abs_diff(2));
                    self.set(x + dx - 2, y + dy - 2, ring != 1);
                }
            }
        }
        // Holds the places of the format until the mask is known.
        self.draw_format(Strength::Low, 0);
        if self.version >= 7 {
            let v = self.version as u32;
            let rest = (0..12).fold(v, |r, _| (r << 1) ^ (r >> 11) * 0x1f25);
            let bits = v << 12 | rest;
            for i in 0..18 {
                let (a, b) = (side - 11 + i % 3, i / 3);
                self.set(a, b, bits >> i & 1 == 1);
                self.set(b, a, bits >> i & 1 == 1);
            }
        }
    }

    fn draw_format(&mut self, strength: Strength, mask: usize) {
        let bits = format(strength, mask);
        let (side, bit) = (self.side, |i: usize| bits >> i & 1 == 1);
        for i in 0..15 {
            // Once around the first square, leaving out the dotted lines.
            let (x, y) = match i {
                0..=5 => (8, i),
                6 | 7 => (8, i + 1),
                8 => (7, 8),
                _ => (14 - i, 8),
            };
            self.set(x, y, bit(i));
            // And once at the two others.
            let (x, y) = if i < 8 { (side - 1 - i, 8) } else { (8, side - 15 + i) };
            self.set(x, y, bit(i));
        }
        self.set(8, side - 8, true);
    }

    /// The free places in the order in which the bits are drawn: up and down in pairs of columns.
    fn way(&self) -> impl Iterator<Item = usize> + use<> {
        let (side, fixed) = (self.side, self.fixed.clone());
        let columns = (0..side / 2).map(move |i| if side - 1 - 2 * i > 6 { side - 1 - 2 * i } else { side - 2 - 2 * i });
        let all = columns.enumerate().flat_map(move |(n, right)| {
            (0..2 * side).map(move |i| {
                let y = if n % 2 == 0 { side - 1 - i / 2 } else { i / 2 };
                y * side + right - i % 2
            })
        });
        all.filter(move |i| !fixed[*i])
    }

    fn draw_data(&mut self, data: &[u8]) {
        let bits = data.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1));
        for (i, bit) in self.way().zip(bits) {
            self.dark[i] = bit;
        }
    }

    fn mask(&mut self, mask: usize) {
        for i in 0..self.dark.len() {
            let (x, y) = (i % self.side, i / self.side);
            let turned = match mask {
                0 => (x + y).is_multiple_of(2),
                1 => y.is_multiple_of(2),
                2 => x.is_multiple_of(3),
                3 => (x + y).is_multiple_of(3),
                4 => (x / 3 + y / 2).is_multiple_of(2),
                5 => x * y % 2 + x * y % 3 == 0,
                6 => (x * y % 2 + x * y % 3).is_multiple_of(2),
                _ => ((x + y) % 2 + x * y % 3).is_multiple_of(2),
            };
            self.dark[i] ^= turned && !self.fixed[i];
        }
    }

    /// How hard a code is to read: long lines, blocks, what looks like the large squares, and too
    /// much of one color.
    fn badness(&self) -> usize {
        let side = self.side;
        let mut sum = 0;
        for turned in [false, true] {
            for a in 0..side {
                let line: Vec<bool> = (0..side).map(|b| if turned { self.is_dark(a, b) } else { self.is_dark(b, a) }).collect();
                sum += line.chunk_by(|a, b| a == b).filter(|run| run.len() >= 5).map(|run| run.len() - 2).sum::<usize>();
                const SQUARE: [bool; 11] = [true, false, true, true, true, false, true, false, false, false, false];
                sum += 40 * line.windows(11).filter(|w| **w == SQUARE || w.iter().rev().eq(&SQUARE)).count();
            }
        }
        for (x, y) in (1..side).flat_map(|y| (1..side).map(move |x| (x, y))) {
            let c = self.is_dark(x, y);
            sum += 3 * usize::from(c == self.is_dark(x - 1, y) && c == self.is_dark(x, y - 1) && c == self.is_dark(x - 1, y - 1));
        }
        let dark = self.dark.iter().filter(|d| **d).count();
        sum + 10 * ((20 * dark).abs_diff(10 * side * side) / (side * side))
    }
}

/// The strength and the mask with their own check bits.
fn format(strength: Strength, mask: usize) -> u32 {
    let data = [1, 0, 3, 2][strength as usize] << 3 | mask as u32;
    let rest = (0..10).fold(data, |r, _| (r << 1) ^ (r >> 9) * 0x537);
    (data << 10 | rest) ^ 0x5412
}

/// Where the middles of the small squares are, in both directions.
fn marks(version: usize) -> Vec<usize> {
    if version == 1 {
        return Vec::new();
    }
    let n = version / 7 + 2;
    let step = if version == 32 { 26 } else { (version * 4 + n * 2 + 1) / (2 * n - 2) * 2 };
    let mut all: Vec<usize> = (0..n - 1).map(|i| 4 * version + 10 - i * step).collect();
    all.push(6);
    all.reverse();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Strength; 4] = [Strength::Low, Strength::Medium, Strength::Quarter, Strength::High];

    /// Reads a code as a camera would, after it has found the places.
    fn read(code: &Code) -> (Strength, String) {
        let bit = |x: usize, y: usize| u32::from(code.is_dark(x, y));
        // Around the first square, and at the other two.
        let near = [(8, 0), (8, 1), (8, 2), (8, 3), (8, 4), (8, 5), (8, 7), (8, 8), (7, 8), (5, 8), (4, 8), (3, 8), (2, 8), (1, 8), (0, 8)];
        let near: u32 = near.iter().enumerate().map(|(i, (x, y))| bit(*x, *y) << i).sum();
        let far: u32 = (0..15).map(|i| if i < 8 { bit(code.side - 1 - i, 8) << i } else { bit(8, code.side - 15 + i) << i }).sum();
        assert_eq!(near, far);
        let (strength, mask) = ALL.iter().flat_map(|s| (0..8).map(move |m| (*s, m))).find(|(s, m)| format(*s, *m) == near).unwrap();
        let mut plain = code.clone();
        plain.mask(mask);
        let bits: Vec<bool> = plain.way().map(|i| plain.dark[i]).collect();
        let bytes = Bits(bits[..bits.len() / 8 * 8].to_vec()).bytes();
        let (row, i) = (strength as usize, code.version - 1);
        let (blocks, checks) = (usize::from(BLOCKS[row][i]), usize::from(CHECKS[row][i]));
        let (contents, control) = bytes.split_at(bytes.len() - blocks * checks);
        let (short, long) = (contents.len() / blocks, contents.len() % blocks);
        let mut data: Vec<u8> = Vec::new();
        for b in 0..blocks {
            let mut block: Vec<u8> = (0..short).map(|i| contents[i * blocks + b]).collect();
            if b >= blocks - long {
                block.push(contents[short * blocks + b - (blocks - long)]);
            }
            data.extend(&block);
            block.extend((0..checks).map(|i| control[i * blocks + b]));
            // A block without mistakes is zero at every root.
            let mut root = 1;
            for _ in 0..checks {
                assert_eq!(block.iter().fold(0, |v, b| times(v, root) ^ b), 0);
                root = times(root, 2);
            }
        }
        let mut bits = data.iter().flat_map(|b| (0..8).rev().map(move |i| u32::from(b >> i & 1)));
        let mut take = |n: usize| (0..n).fold(0, |v, _| v << 1 | bits.next().unwrap());
        let size = usize::from(code.version > 9) + usize::from(code.version > 26);
        let sign = |n: u32| LETTERS[n as usize];
        let text = match take(4) {
            1 => {
                let n = take([10, 12, 14][size]) as usize;
                (0..n.div_ceil(3))
                    .flat_map(|i| {
                        let k = (n - 3 * i).min(3);
                        format!("{:0k$}", take(3 * k + 1)).into_bytes()
                    })
                    .collect()
            }
            2 => {
                let n = take([9, 11, 13][size]) as usize;
                let mut out = Vec::new();
                for i in 0..n / 2 + n % 2 {
                    let v = take(if n - 2 * i > 1 { 11 } else { 6 });
                    if n - 2 * i > 1 {
                        out.push(sign(v / 45));
                    }
                    out.push(sign(v % 45));
                }
                out
            }
            4 => {
                let n = take([8, 16, 16][size]);
                (0..n).map(|_| take(8) as u8).collect()
            }
            w => panic!("{w}"),
        };
        (strength, String::from_utf8(text).unwrap())
    }

    #[test]
    fn the_example_of_the_standard_comes_out() {
        // ISO/IEC 18004, annex I: "01234567" in a code of size 1 with medium strength.
        let data = [0x10, 0x20, 0x0c, 0x56, 0x61, 0x80, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11];
        assert_eq!(check_bytes(&data, &divisor(10)), [0xa5, 0x24, 0xd4, 0xc1, 0xed, 0x36, 0xc7, 0x87, 0x2c, 0x55]);
        assert_eq!(format(Strength::Medium, 5), 0b100_0000_1100_1110);
        let code = Code::new("01234567", Strength::Medium).unwrap();
        assert_eq!((code.version, read(&code)), (1, (Strength::Medium, "01234567".into())));
    }

    #[test]
    fn sizes_hold_what_the_standard_says() {
        let bytes = |v: usize| ALL.map(|s| (8 * holds(v, s) - 4 - if v > 9 { 16 } else { 8 }) / 8);
        for (v, most) in [
            (1, [17, 14, 11, 7]),
            (2, [32, 26, 20, 14]),
            (7, [154, 122, 86, 64]),
            (10, [271, 213, 151, 119]),
            (20, [858, 666, 482, 382]),
            (32, [1952, 1538, 1112, 842]),
            (40, [2953, 2331, 1663, 1273]),
        ] {
            assert_eq!(bytes(v), most, "{v}");
        }
        assert_eq!(
            (marks(2), marks(7), marks(32), marks(40)),
            (vec![6, 18], vec![6, 22, 38], vec![6, 34, 60, 86, 112, 138], vec![6, 30, 58, 86, 114, 142, 170])
        );
    }

    #[test]
    fn all_sizes_and_strengths_can_be_read_again() {
        for strength in ALL {
            for v in 1..=40 {
                let len = (8 * holds(v, strength) - 20) / 8;
                let text: String = (0..len).map(|i| char::from(b'a' + (i * 7 % 26) as u8)).collect();
                let code = Code::new(&text, strength).unwrap();
                assert!(code.version == v || code.version + 1 == v, "{v}");
                assert_eq!(read(&code), (strength, text));
            }
        }
    }

    #[test]
    fn short_ways_are_used_and_read() {
        for text in ["0", "12", "123", "0012345678", "A", "HELLO WORLD", "HTTPS://A.B/C%20", "สวัสดี", "a\nb", ""] {
            assert_eq!(read(&Code::new(text, Strength::High).unwrap()).1, text);
        }
        assert_eq!((Way::of("007"), Way::of("A-1"), Way::of("a")), (Way::Digits, Way::Letters, Way::Bytes));
        assert_eq!(Code::new(&"7".repeat(7089), Strength::Low).map(|c| c.version), Some(40));
        assert_eq!(Code::new(&"A".repeat(4296), Strength::Low).map(|c| c.version), Some(40));
        assert!(Code::new(&"7".repeat(7090), Strength::Low).is_none() && Code::new(&"a".repeat(2954), Strength::Low).is_none());
    }

    #[test]
    fn pictures_have_a_light_border() {
        let code = Code::new("x", Strength::Low).unwrap();
        let (side, dark) = code.pixels(3);
        assert_eq!((side, dark.len()), (29 * 3, 87 * 87));
        assert!(dark[..side * 12].iter().all(|d| !d) && dark[side * 12 + 12] && !dark[side * 12 + 11]);
    }
}
