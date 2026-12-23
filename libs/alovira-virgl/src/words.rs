//! The commands of virgl, as 32 bit words: the first has the command, a kind of object, and how
//! many words follow.

use std::ops::Range;

/// Formats, as the host counts them.
pub const RGB10A2: u32 = 8;
pub const R8: u32 = 64;
pub const RGBA8: u32 = 67;
pub const RGBA16F: u32 = 94;

/// What a resource is used for. A buffer has exactly one use.
pub const BIND_TARGET: u32 = 1 << 1;
pub const BIND_SAMPLED: u32 = 1 << 3;
pub const BIND_VERTEX: u32 = 1 << 4;
pub const BIND_UNIFORM: u32 = 1 << 6;
pub const BIND_STORAGE: u32 = 1 << 14;

/// Kinds of objects.
pub const BLEND: u32 = 1;
pub const RASTERIZER: u32 = 2;
pub const DEPTH: u32 = 3;
pub const SHADER: u32 = 4;
pub const VERTICES: u32 = 5;
pub const VIEW: u32 = 6;
pub const SAMPLER: u32 = 7;
pub const SURFACE: u32 = 8;

/// Kinds of shaders.
pub const VERTEX: u32 = 0;
pub const FRAGMENT: u32 = 1;
pub const COMPUTE: u32 = 5;

const CREATE: u32 = 1;
const BIND: u32 = 2;
const DESTROY: u32 = 3;
const SET_VIEWPORT: u32 = 4;
const SET_FRAMEBUFFER: u32 = 5;
const CLEAR: u32 = 7;
const DRAW: u32 = 8;
const WRITE: u32 = 9;
const SET_VIEWS: u32 = 10;
const SET_CONSTANTS: u32 = 12;
const SET_SCISSOR: u32 = 15;
const COPY: u32 = 17;
const SET_SAMPLERS: u32 = 18;
const SET_UNIFORMS: u32 = 27;
const SET_CONTEXT: u32 = 28;
const CREATE_CONTEXT: u32 = 29;
const BIND_SHADER: u32 = 31;
const SET_STORAGE: u32 = 34;
const BARRIER: u32 = 36;
const DISPATCH: u32 = 37;

/// Most words after the first one of a command.
const MOST: usize = 0xffff;
/// Most bytes of data in one command.
const MOST_DATA: usize = (MOST - 11) * 4;

/// A part of a level of a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub resource: u32,
    pub level: u32,
    pub x: u32,
    pub y: u32,
}

/// Commands that wait for being submitted.
#[derive(Debug, Default)]
pub struct Words(pub Vec<u32>);

impl Words {
    fn put(&mut self, command: u32, kind: u32, data: &[u32]) {
        debug_assert!(data.len() <= MOST);
        self.0.push(command | kind << 8 | (data.len() as u32) << 16);
        self.0.extend_from_slice(data);
    }

    /// Everything else happens in a context of its own.
    pub fn start(&mut self) {
        self.put(CREATE_CONTEXT, 0, &[1]);
        self.put(SET_CONTEXT, 0, &[1]);
    }

    /// `data` begins with the number of the new object.
    pub fn create(&mut self, kind: u32, data: &[u32]) {
        self.put(CREATE, kind, data);
    }

    pub fn bind(&mut self, kind: u32, object: u32) {
        self.put(BIND, kind, &[object]);
    }

    pub fn destroy(&mut self, kind: u32, object: u32) {
        self.put(DESTROY, kind, &[object]);
    }

    pub fn shader(&mut self, object: u32, stage: u32, text: &str) -> Result<(), String> {
        // It ends with a zero.
        let len = text.len() + 1;
        if 5 + len.div_ceil(4) > MOST {
            return Err(format!("a shader of {len} bytes"));
        }
        // The host makes room for this many tokens, and a token has at least one letter.
        self.0.push(CREATE | SHADER << 8 | (5 + len.div_ceil(4) as u32) << 16);
        self.0.extend([object, stage, len as u32, len.max(300) as u32, 0]);
        self.bytes(text.as_bytes());
        if text.len().is_multiple_of(4) {
            self.0.push(0);
        }
        Ok(())
    }

    pub fn bind_shader(&mut self, stage: u32, object: u32) {
        self.put(BIND_SHADER, 0, &[object, stage]);
    }

    /// Draws into this surface from here on. The first row of the picture is the first in memory.
    pub fn target(&mut self, surface: u32, (w, h): (u32, u32)) {
        self.put(SET_FRAMEBUFFER, 0, &[1, 0, surface]);
        let (x, y, z) = (w as f32 / 2.0, h as f32 / 2.0, 0.5_f32);
        self.put(SET_VIEWPORT, 0, &[0, x.to_bits(), (-y).to_bits(), z.to_bits(), x.to_bits(), y.to_bits(), z.to_bits()]);
        self.scissor(0, 0, w, h);
    }

    /// Only this area changes. All sides are at most 16384.
    pub fn scissor(&mut self, x: u32, y: u32, w: u32, h: u32) {
        self.put(SET_SCISSOR, 0, &[0, x | y << 16, (x + w) | (y + h) << 16]);
    }

    pub fn clear(&mut self, color: [f32; 4]) {
        let [r, g, b, a] = color.map(f32::to_bits);
        self.put(CLEAR, 0, &[4, r, g, b, a, 0, 0, 0]);
    }

    pub fn draw(&mut self, mode: u32, vertices: Range<u32>, instances: Range<u32>) {
        let last = vertices.end.saturating_sub(1);
        self.put(DRAW, 0, &[vertices.start, vertices.len() as u32, mode, 0, instances.len() as u32, 0, instances.start, 0, 0, vertices.start, last, 0]);
    }

    /// The numbers that the shaders find in the first constant buffer.
    pub fn constants(&mut self, stage: u32, values: [u32; 4]) {
        let [a, b, c, d] = values;
        self.put(SET_CONSTANTS, 0, &[stage, 0, a, b, c, d]);
    }

    pub fn uniform(&mut self, stage: u32, slot: u32, (resource, offset, len): (u32, u32, u32)) {
        self.put(SET_UNIFORMS, 0, &[stage, slot, offset, len, resource]);
    }

    pub fn storage(&mut self, stage: u32, slot: u32, (resource, offset, len): (u32, u32, u32)) {
        self.put(SET_STORAGE, 0, &[stage, slot, offset, len, resource]);
    }

    pub fn textures(&mut self, stage: u32, views: &[u32], samplers: &[u32]) {
        // The host skips a view that is there already, although another one may have changed the
        // levels of the same texture since.
        self.put(SET_VIEWS, 0, &[&[stage, 0], &*vec![0; views.len()]].concat());
        self.put(SET_VIEWS, 0, &[&[stage, 0], views].concat());
        self.put(SET_SAMPLERS, 0, &[&[stage, 0], samplers].concat());
    }

    /// Runs the compute shader for `groups` groups.
    pub fn dispatch(&mut self, [x, y, z]: [u32; 3]) {
        self.put(DISPATCH, 0, &[1, 1, 1, x, y, z, 0, 0]);
        // Whatever comes next sees what it has written.
        self.put(BARRIER, 0, &[!0]);
    }

    /// Copies bytes between buffers.
    pub fn copy_bytes(&mut self, (from, from_at): (u32, u32), (to, to_at): (u32, u32), len: u32) {
        self.put(COPY, 0, &[to, 0, to_at, 0, 0, from, 0, from_at, 0, 0, len, 1, 1]);
    }

    pub fn copy_pixels(&mut self, from: Part, to: Part, (w, h): (u32, u32)) {
        self.put(COPY, 0, &[to.resource, to.level, to.x, to.y, 0, from.resource, from.level, from.x, from.y, 0, w, h, 1]);
    }

    /// Writes into a buffer.
    pub fn write_bytes(&mut self, resource: u32, at: u32, data: &[u8]) {
        for (i, piece) in data.chunks(MOST_DATA).enumerate() {
            let x = at + (i * MOST_DATA) as u32;
            self.write_head(Part { resource, level: 0, x, y: 0 }, (piece.len() as u32, 1), 0, piece.len());
            self.bytes(piece);
        }
    }

    /// Writes into a texture. A row of `data` has `stride` bytes, of which the first `row` count.
    /// There are enough of them, and no row has more than 128 KiB.
    pub fn write_pixels(&mut self, to: Part, (w, h): (u32, u32), row: usize, stride: usize, data: &[u8]) {
        let packed = row.next_multiple_of(4);
        let most = (MOST_DATA / packed.max(1)).max(1) as u32;
        let mut y = 0;
        while y < h {
            let n = most.min(h - y);
            self.write_head(Part { y: to.y + y, ..to }, (w, n), packed as u32, packed * n as usize);
            if packed == row && stride == row {
                self.bytes(&data[y as usize * stride..][..row * n as usize]);
            } else {
                (y..y + n).for_each(|y| self.bytes(&data[y as usize * stride..][..row]));
            }
            y += n;
        }
    }

    fn write_head(&mut self, to: Part, (w, h): (u32, u32), stride: u32, bytes: usize) {
        self.0.push(WRITE | (11 + bytes.div_ceil(4) as u32) << 16);
        self.0.extend([to.resource, to.level, 0, stride, 0, to.x, to.y, 0, w, h, 1]);
    }

    fn bytes(&mut self, data: &[u8]) {
        let (whole, rest) = data.as_chunks::<4>();
        self.0.extend(whole.iter().map(|b| u32::from_le_bytes(*b)));
        if !rest.is_empty() {
            let mut last = [0; 4];
            last[..rest.len()].copy_from_slice(rest);
            self.0.push(u32::from_le_bytes(last));
        }
    }
}

/// Cuts commands into pieces of at most `most` words, never within a command.
pub fn pieces(words: &[u32], most: usize) -> Vec<&[u32]> {
    let (mut all, mut start, mut at) = (Vec::new(), 0, 0);
    while at < words.len() {
        let next = (at + 1 + (words[at] >> 16) as usize).min(words.len());
        if next - start > most && at > start {
            all.push(&words[start..at]);
            start = at;
        }
        at = next;
    }
    if start < words.len() {
        all.push(&words[start..]);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_end_between_commands() {
        let mut w = Words::default();
        (0..10).for_each(|i| w.bind(BLEND, i));
        w.write_bytes(7, 0, &[1; 40]);
        let all = pieces(&w.0, 7);
        assert_eq!(all.concat(), w.0);
        assert_eq!(all.iter().map(|p| p.len()).collect::<Vec<_>>(), [6, 6, 6, 2, 22]);
        assert!(pieces(&[], 7).is_empty());
    }

    #[test]
    fn rows_are_padded_to_whole_words() {
        let mut w = Words::default();
        let to = Part { resource: 3, level: 1, x: 4, y: 5 };
        w.write_pixels(to, (5, 2), 5, 7, &[1, 2, 3, 4, 5, 0, 0, 6, 7, 8, 9, 10]);
        assert_eq!(w.0, [WRITE | 15 << 16, 3, 1, 0, 8, 0, 4, 5, 0, 5, 2, 1, 0x0403_0201, 5, 0x0908_0706, 10]);
    }

    #[test]
    fn large_data_takes_several_commands() {
        let data: Vec<u8> = (0..1_000_000_u32).map(|i| i as u8).collect();
        let mut w = Words::default();
        w.write_bytes(1, 16, &data);
        w.write_pixels(Part { resource: 2, level: 0, x: 0, y: 0 }, (1000, 250), 4000, 4000, &data);
        let (mut bytes, mut rows, mut next) = (0, 0, 16);
        for c in pieces(&w.0, 1) {
            if c[1] == 1 {
                assert_eq!(c[6], next);
                (bytes, next) = (bytes + c[9], next + c[9]);
            } else {
                assert_eq!((c[7], c[9], c[4]), (rows, 1000, 4000));
                assert_eq!(c.len() - 12, c[10] as usize * 1000);
                rows += c[10];
            }
        }
        assert_eq!((bytes, rows), (1_000_000, 250));
    }

    #[test]
    fn a_shader_ends_with_a_zero() {
        for text in ["VERT", "FRAG\n", ""] {
            let mut w = Words::default();
            w.shader(9, FRAGMENT, text).unwrap();
            assert_eq!(w.0[0] >> 16, w.0.len() as u32 - 1);
            assert_eq!(w.0[3], text.len() as u32 + 1);
            assert_eq!(w.0.last().unwrap() >> 24, 0);
        }
        assert!(Words::default().shader(9, FRAGMENT, &"x".repeat(1 << 18)).is_err());
    }
}
