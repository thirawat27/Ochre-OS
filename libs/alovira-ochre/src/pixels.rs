//! From the picture of the renderer to the memory of a window.

/// The pixel of a window: 16 bits for each of alpha, red, green and blue, from the top. Unlike in
/// the renderer, the colors are not multiplied with the opacity.
#[inline]
pub fn pack(p: u32) -> u64 {
    // Each part gets 16 bits of its own.
    let wide = |p: u64| {
        let p = (p | p << 16) & 0x0000_ffff_0000_ffff;
        (p | p << 8) & 0x00ff_00ff_00ff_00ff
    };
    match p >> 24 {
        255 => wide(p.into()) * 257,
        0 => 0,
        a => {
            let part = |shift: u32| u64::from((p >> shift & 255).min(a) * 65535 / a);
            u64::from(a * 257) << 48 | part(16) << 32 | part(8) << 16 | part(0)
        }
    }
}

pub fn pack_row(from: &[u32], to: &mut [u64]) {
    to.iter_mut().zip(from).for_each(|(to, p)| *to = pack(*p));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_keep_their_color() {
        assert_eq!(pack(0xffff_8000), 0xffff_ffff_8080_0000);
        assert_eq!(pack(0), 0);
        assert_eq!(pack(0x8040_0080), 0x8080_7fff_0000_ffff);
    }

    #[test]
    fn no_part_leaves_its_place() {
        // Such pixels should not exist: their colors are brighter than their opacity allows.
        assert_eq!(pack(0x01ff_00ff), 0x0101_ffff_0000_ffff);
    }
}
