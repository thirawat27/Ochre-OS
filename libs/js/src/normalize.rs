//! Unicode normalisation (NFC and NFD; the compatibility forms are treated
//! as these).

use alloc::vec::Vec;

use crate::unidata::{CLASSES, DECOMPOSED};
use crate::value::{Flat, JsStr, StrBuf};

const S: u32 = 0xac00;

fn split(c: u32) -> Option<(u32, u32)> {
    let i = DECOMPOSED.binary_search_by_key(&c, |d| d.0).ok()?;
    Some((DECOMPOSED[i].1, DECOMPOSED[i].2))
}

fn class(c: u32) -> u8 {
    let i = CLASSES.partition_point(|r| r.1 < c);
    CLASSES.get(i).filter(|r| r.0 <= c).map_or(0, |r| r.2)
}

fn join(a: u32, b: u32) -> Option<u32> {
    // Hangul syllables are computed.
    if (0x1100..0x1113).contains(&a) && (0x1161..0x1176).contains(&b) {
        return Some(S + ((a - 0x1100) * 21 + b - 0x1161) * 28);
    }
    if (S..0xd7a4).contains(&a) && (a - S).is_multiple_of(28) && (0x11a8..0x11c3).contains(&b) {
        return Some(a + b - 0x11a7);
    }
    if class(b) == 0 && !(0x900..0x3100).contains(&b) && b < 0x11000 {
        return None;
    }
    DECOMPOSED.iter().find(|d| d.1 == a && d.2 == b && d.3).map(|d| d.0)
}

fn decompose(c: u32, out: &mut Vec<(u32, u8)>) {
    if (S..0xd7a4).contains(&c) {
        let i = c - S;
        out.push((0x1100 + i / 588, 0));
        out.push((0x1161 + i % 588 / 28, 0));
        if !i.is_multiple_of(28) {
            out.push((0x11a7 + i % 28, 0));
        }
    } else if let Some((a, b)) = split(c) {
        // The first part may split again (at most three levels).
        decompose(a, out);
        if b != 0 {
            out.push((b, class(b)));
        }
    } else {
        out.push((c, class(c)));
    }
}

/// A character without its marks, and the first of those (0: none).
pub fn base(c: char) -> (char, u32) {
    let (mut b, mut mark) = (c as u32, 0);
    while let Some((x, m)) = split(b) {
        (b, mark) = (x, if m == 0 { mark } else { m });
    }
    (char::from_u32(b).unwrap_or(c), mark)
}

pub fn normalize(s: &JsStr, compose: bool) -> JsStr {
    if matches!(s.flat(), Flat::Ascii(_)) {
        return s.clone();
    }
    let mut v = Vec::new();
    for c in char::decode_utf16(s.to_units()) {
        match c {
            Ok(c) => decompose(c as u32, &mut v),
            Err(e) => v.push((e.unpaired_surrogate() as u32, 0)),
        }
    }
    // Marks in the order of their classes.
    let mut i = 0;
    while i < v.len() {
        let n = v[i..].iter().take_while(|x| x.1 != 0).count();
        v[i..i + n].sort_by_key(|x| x.1);
        i += n + 1;
    }
    if compose {
        let mut out: Vec<(u32, u8)> = Vec::new();
        let mut start = None;
        let mut last = 0;
        for (c, k) in v {
            if let Some(i) = start
                && (last < k || last == 0 && out.len() == i + 1)
            {
                let a: &mut (u32, u8) = &mut out[i];
                if let Some(x) = join(a.0, c) {
                    a.0 = x;
                    continue;
                }
            }
            if k == 0 {
                start = Some(out.len());
            }
            last = k;
            out.push((c, k));
        }
        v = out;
    }
    let mut b = StrBuf::default();
    v.iter().for_each(|c| b.push_code(c.0));
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms() {
        let n = |s: &str, c| normalize(&JsStr::from(s), c).as_str().chars().map(|c| c as u32).collect::<Vec<_>>();
        assert_eq!(n("e\u{301}", true), [0xe9]);
        assert_eq!(n("\u{1e69}", false), [0x73, 0x323, 0x307]);
        assert_eq!(n("s\u{307}\u{323}", true), [0x1e69]);
        assert_eq!(n("\u{ac01}", false), [0x1100, 0x1161, 0x11a8]);
        assert_eq!(n("\u{1100}\u{1161}\u{11a8}", true), [0xac01]);
        // Thai: the tone mark goes after the vowel below, sara am stays whole.
        assert_eq!(n("ก\u{e48}\u{e38}", true), [0xe01, 0xe38, 0xe48]);
        assert_eq!(n("น้ำ", true), [0xe19, 0xe49, 0xe33]);
        // Excluded from composition.
        assert_eq!(n("\u{958}", true), [0x915, 0x93c]);
    }
}
