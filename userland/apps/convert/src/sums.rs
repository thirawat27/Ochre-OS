//! Check sums. SHA-256 comes from the library of the system, the two old ones are here.

use sha256::Sha256;

use crate::code::hex;

pub const NAMES: [&str; 3] = ["MD5", "SHA-1", "SHA-256"];

/// Takes bytes in pieces of 64, as MD5 and SHA-1 both do.
struct Blocks<const N: usize> {
    state: [u32; N],
    rest: Vec<u8>,
    len: u64,
    block: fn(&mut [u32; N], &[u8]),
}

impl<const N: usize> Blocks<N> {
    fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        if !self.rest.is_empty() {
            let more = (64 - self.rest.len()).min(data.len());
            self.rest.extend_from_slice(&data[..more]);
            data = &data[more..];
            if self.rest.len() < 64 {
                return;
            }
            (self.block)(&mut self.state, &self.rest);
            self.rest.clear();
        }
        let whole = data.chunks_exact(64);
        self.rest.extend_from_slice(whole.remainder());
        whole.for_each(|b| (self.block)(&mut self.state, b));
    }

    fn finish(mut self, bits: [u8; 8]) -> [u32; N] {
        self.rest.push(0x80);
        self.rest.resize((self.rest.len() + 8).next_multiple_of(64) - 8, 0);
        self.rest.extend(bits);
        self.rest.chunks_exact(64).for_each(|b| (self.block)(&mut self.state, b));
        self.state
    }
}

/// All sums of the same bytes.
pub struct Sums {
    md5: Blocks<4>,
    sha1: Blocks<5>,
    sha256: Sha256,
}

impl Sums {
    pub fn new() -> Self {
        let state = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];
        Self {
            md5: Blocks { state: [state[0], state[1], state[2], state[3]], rest: Vec::new(), len: 0, block: md5 },
            sha1: Blocks { state, rest: Vec::new(), len: 0, block: sha1 },
            sha256: Sha256::new(),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.md5.update(data);
        self.sha1.update(data);
        self.sha256.update(data);
    }

    /// The sums in the order of [`NAMES`].
    pub fn finish(self) -> [String; 3] {
        let bits = self.md5.len.wrapping_mul(8);
        let md5: Vec<u8> = self.md5.finish(bits.to_le_bytes()).iter().flat_map(|w| w.to_le_bytes()).collect();
        let sha1: Vec<u8> = self.sha1.finish(bits.to_be_bytes()).iter().flat_map(|w| w.to_be_bytes()).collect();
        [hex(&md5), hex(&sha1), hex(&self.sha256.finish())]
    }
}

/// RFC 1321.
fn md5(s: &mut [u32; 4], block: &[u8]) {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    static ADDED: std::sync::LazyLock<[u32; 64]> =
        std::sync::LazyLock::new(|| std::array::from_fn(|i| (((i + 1) as f64).sin().abs() * 4_294_967_296.0) as u32));
    let word = |i: usize| u32::from_le_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
    let [mut a, mut b, mut c, mut d] = *s;
    for (i, added) in ADDED.iter().enumerate() {
        let (f, g) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), 7 * i % 16),
        };
        let t = a.wrapping_add(f).wrapping_add(*added).wrapping_add(word(g));
        (a, d, c, b) = (d, c, b, b.wrapping_add(t.rotate_left(TURNS[i / 16][i % 4])));
    }
    for (s, v) in s.iter_mut().zip([a, b, c, d]) {
        *s = s.wrapping_add(v);
    }
}

/// RFC 3174.
fn sha1(s: &mut [u32; 5], block: &[u8]) {
    let mut w = [0u32; 80];
    for (w, b) in w.iter_mut().zip(block.chunks_exact(4)) {
        *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *s;
    for (i, w) in w.iter().enumerate() {
        let (f, k) = match i / 20 {
            0 => ((b & c) | (!b & d), 0x5a82_7999),
            1 => (b ^ c ^ d, 0x6ed9_eba1),
            2 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
            _ => (b ^ c ^ d, 0xca62_c1d6u32),
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
        (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
    }
    for (s, v) in s.iter_mut().zip([a, b, c, d, e]) {
        *s = s.wrapping_add(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(t: &str, piece: usize) -> [String; 3] {
        let mut s = Sums::new();
        t.as_bytes().chunks(piece).for_each(|p| s.update(p));
        s.finish()
    }

    #[test]
    fn sums_are_the_published_ones() {
        let empty = [
            "d41d8cd98f00b204e9800998ecf8427e",
            "da39a3ee5e6b4b0d3255bfef95601890afd80709",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ];
        assert_eq!(of("", 1), empty);
        let abc = [
            "900150983cd24fb0d6963f7d28e17f72",
            "a9993e364706816aba3e25717850c26c9cd0d89d",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ];
        assert_eq!(of("abc", 9), abc);
        assert_eq!(of("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq", 99)[1], "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        assert_eq!(of(&"1234567890".repeat(8), 99)[0], "57edf4a22be3c955ac49da2e2107b67a");
    }

    #[test]
    fn pieces_make_no_difference() {
        for len in [55, 56, 63, 64, 65, 128, 200] {
            let t = "x".repeat(len);
            let whole = of(&t, len);
            assert!([1, 7, 63, 64, 65].iter().all(|p| of(&t, *p) == whole), "{len}");
        }
    }
}
