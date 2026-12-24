//! From the picture of the renderer to the memory of a window.

use alovira_soft::Area;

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

/// The same from red, green, blue and alpha, a byte each.
pub fn pack_row_rgba(from: &[u8], to: &mut [u64]) {
    to.iter_mut().zip(from.as_chunks::<4>().0).for_each(|(to, [r, g, b, a])| *to = pack(u32::from_be_bytes([*a, *r, *g, *b])));
}

/// Finds what differs from the last picture, which is the new one afterwards. A picture of another
/// size differs everywhere. There are `width` pixels of four bytes in a row.
#[cfg_attr(not(target_os = "ochre"), allow(dead_code))]
pub fn changed(new: &[u8], last: &mut Vec<u8>, width: usize) -> Option<Area> {
    let row = width * 4;
    if row == 0 || new.len() < row {
        return None;
    }
    if last.len() != new.len() {
        last.clear();
        last.extend_from_slice(new);
        return Some(Area::new(0, 0, width as i32, (new.len() / row) as i32));
    }
    let mut all: Option<Area> = None;
    for ((y, new), last) in (0..).zip(new.chunks_exact(row)).zip(last.chunks_exact_mut(row)) {
        if new == last {
            continue;
        }
        let pixels = || new.as_chunks::<4>().0.iter().zip(last.as_chunks::<4>().0);
        let first = pixels().position(|(a, b)| a != b).unwrap_or(0) as i32;
        let end = pixels().rposition(|(a, b)| a != b).map_or(width, |x| x + 1) as i32;
        last.copy_from_slice(new);
        all = Some(all.map_or(Area::new(first, y, end, y + 1), |a| Area::new(a.x0.min(first), a.y0, a.x1.max(end), y + 1)));
    }
    all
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

    #[test]
    fn bytes_give_the_same_pixels() {
        let mut to = [1; 3];
        pack_row_rgba(&[255, 128, 0, 255, 0, 0, 0, 0, 0x40, 0, 0x80, 0x80], &mut to);
        assert_eq!(to, [pack(0xffff_8000), 0, pack(0x8040_0080)]);
    }

    #[test]
    fn only_what_differs_is_found() {
        let (mut last, mut new) = (Vec::new(), vec![0; 5 * 4 * 4]);
        assert_eq!(changed(&new, &mut last, 5), Some(Area::new(0, 0, 5, 4)));
        assert_eq!(changed(&new, &mut last, 5), None);
        for (x, y) in [(3, 1), (1, 2)] {
            new[(y * 5 + x) * 4 + 2] = 9;
        }
        assert_eq!(changed(&new, &mut last, 5), Some(Area::new(1, 1, 4, 3)));
        assert_eq!(last, new);
        assert_eq!(changed(&[], &mut last, 0), None);
    }
}
