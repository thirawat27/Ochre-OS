//! The keys: where they are, which one is under the pointer, and which ones the keyboard plays.

use abi::key;
use alovira::prelude::*;

use crate::synth::{HIGHEST, LOWEST};

/// White keys are about this wide.
const WIDTH: f32 = 40.0;
/// The white notes of an octave.
const WHITE: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];

/// Two rows of the keyboard for each octave, white keys below and black ones above, as people know
/// it from other programs. The letters are those of an English keyboard.
const TYPED: [(u32, u8, &str); 32] = [
    (key::letter(b'z'), 0, "Z"),
    (key::letter(b's'), 1, "S"),
    (key::letter(b'x'), 2, "X"),
    (key::letter(b'd'), 3, "D"),
    (key::letter(b'c'), 4, "C"),
    (key::letter(b'v'), 5, "V"),
    (key::letter(b'g'), 6, "G"),
    (key::letter(b'b'), 7, "B"),
    (key::letter(b'h'), 8, "H"),
    (key::letter(b'n'), 9, "N"),
    (key::letter(b'j'), 10, "J"),
    (key::letter(b'm'), 11, "M"),
    (key::letter(b'q'), 12, "Q"),
    (key::N1 + 1, 13, "2"),
    (key::letter(b'w'), 14, "W"),
    (key::N1 + 2, 15, "3"),
    (key::letter(b'e'), 16, "E"),
    (key::letter(b'r'), 17, "R"),
    (key::N1 + 4, 18, "5"),
    (key::letter(b't'), 19, "T"),
    (key::N1 + 5, 20, "6"),
    (key::letter(b'y'), 21, "Y"),
    (key::N1 + 6, 22, "7"),
    (key::letter(b'u'), 23, "U"),
    (key::letter(b'i'), 24, "I"),
    (key::N1 + 8, 25, "9"),
    (key::letter(b'o'), 26, "O"),
    (key::N0, 27, "0"),
    (key::letter(b'p'), 28, "P"),
    // The lower row goes on into the next octave too.
    (key::COMMA, 12, ","),
    (key::letter(b'l'), 13, "L"),
    (key::DOT, 14, "."),
];

/// How far above the lowest C a key of the keyboard is.
pub fn typed(code: u32) -> Option<u8> {
    TYPED.iter().find(|t| t.0 == code).map(|t| t.1)
}

fn is_black(note: u8) -> bool {
    !WHITE.contains(&(note % 12))
}

/// The keys that fit in a place.
pub struct Board {
    keys: Vec<(u8, Rect)>,
}

impl Board {
    /// Shows as many octaves as there is room for, beginning at `octave`, or lower at the end of
    /// the keys. A last C closes the row.
    pub fn new(r: Rect, octave: &mut usize) -> Self {
        let most = usize::from(HIGHEST - LOWEST) / 12;
        let octaves = ((r.width() / WIDTH / 7.0).round() as usize).clamp(2, most);
        *octave = (*octave).min(most - 1);
        let first = LOWEST + 12 * (*octave).min(most - octaves) as u8;
        let width = r.width() / (7 * octaves + 1) as f32;
        let mut keys = Vec::new();
        let mut white = 0;
        for note in first..=first + 12 * octaves as u8 {
            let x = r.min.x + white as f32 * width;
            if is_black(note) {
                keys.push((note, rect(x - 0.3 * width, r.min.y, 0.6 * width, 0.62 * r.height())));
            } else {
                keys.push((note, rect(x, r.min.y, width, r.height())));
                white += 1;
            }
        }
        // Black ones lie on the white ones.
        keys.sort_by_key(|k| is_black(k.0));
        Self { keys }
    }

    pub fn key_at(&self, p: Vec2) -> Option<u8> {
        self.keys.iter().rev().find(|k| k.1.contains(p)).map(|k| k.0)
    }

    /// `held` has a bit for each key that is down, and `base` is the note of the letter Z.
    pub fn draw(&self, ui: &mut Ui, held: u64, base: u8) {
        let accent = ui.ctx.theme.accent;
        // A piano looks the same in a dark room.
        let dim = if ui.ctx.theme.dark { 0.86 } else { 1.0 };
        for (note, r) in &self.keys {
            let (black, down) = (is_black(*note), held >> (note - LOWEST) & 1 == 1);
            let ground = if black { Color::hex(0x1d1d21) } else { Color::rgb(0.99 * dim, 0.99 * dim, 0.98 * dim) };
            let color = if down { accent } else { ground };
            let place = if black { *r } else { rect(r.min.x + 1.0, r.min.y, r.width() - 2.0, r.height()) };
            let round = Corners::Round((0.16 * r.width()).min(7.0));
            ui.painter().fill(place, round, color);
            ui.painter().stroke(place, round, 1.0, Color::hex(0x000000).alpha(if black { 0.6 } else { 0.22 }));
            let ink = if down || black { Color::WHITE.alpha(0.85) } else { Color::hex(0x55555c) };
            let small = TextStyle::new((0.3 * r.width()).clamp(9.0, 12.0));
            // Where the letters stop, the names of the notes remain.
            let letter = note.checked_sub(base).and_then(|n| TYPED.iter().find(|t| t.1 == n)).map_or("", |t| t.2);
            let mut y = r.max.y - 8.0;
            if note.is_multiple_of(12) {
                let l = ui.layout_text(&format!("C{}", note / 12 - 1), &small, None);
                y -= l.size.y;
                ui.painter().text(vec2(r.center().x - 0.5 * l.size.x, y), &l, ink);
            } else if !black {
                y -= 16.0;
            }
            if !letter.is_empty() {
                let l = ui.layout_text(letter, &small.weight(Weight::Semibold), None);
                ui.painter().text(vec2(r.center().x - 0.5 * l.size.x, y - l.size.y - 2.0), &l, ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_board_has_whole_octaves() {
        for width in [300.0, 388.0, 868.0, 1568.0, 4000.0] {
            for start in 0..9 {
                let mut octave = start;
                let b = Board::new(rect(10.0, 20.0, width, 200.0), &mut octave);
                let (low, high) = (b.keys.iter().map(|k| k.0).min().unwrap(), b.keys.iter().map(|k| k.0).max().unwrap());
                assert!(low % 12 == 0 && high % 12 == 0 && low >= LOWEST && high <= HIGHEST && octave < 5);
                assert!(b.keys.iter().all(|k| k.1.min.x >= 9.9 && k.1.max.x <= 10.1 + width));
                // The first octave that the keyboard plays can be seen.
                let base = LOWEST + 12 * octave as u8;
                assert!((low..high).contains(&base));
            }
        }
    }

    #[test]
    fn black_keys_are_found_first() {
        let b = Board::new(rect(0.0, 0.0, 15.0 * 40.0, 100.0), &mut 0);
        let at = |x: f32, y: f32| b.key_at(vec2(x, y)).map(|n| n - LOWEST);
        assert_eq!((at(5.0, 10.0), at(40.0, 10.0), at(38.0, 90.0), at(42.0, 90.0), at(100.0, 10.0)), (Some(0), Some(1), Some(0), Some(2), Some(4)));
        assert_eq!((at(599.0, 50.0), at(601.0, 50.0), at(5.0, 101.0)), (Some(24), None, None));
    }

    #[test]
    fn letters_are_used_once() {
        for (i, t) in TYPED.iter().enumerate() {
            assert!(TYPED[..i].iter().all(|o| o.0 != t.0), "{}", t.2);
        }
        assert_eq!((typed(key::letter(b'z')), typed(key::letter(b'q')), typed(key::SPACE)), (Some(0), Some(12), None));
    }
}
