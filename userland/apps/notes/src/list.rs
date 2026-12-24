//! The notes, and the file that keeps them.

use crate::keep::{Read, from_text, to_text};

pub const FILE: &str = "/home/.notes";
/// The first word of the file.
const KIND: &str = "ochre-notes";
/// Longest note, in characters, and most notes kept.
pub const MAX_TEXT: usize = 20_000;
pub const MAX_NOTES: usize = 2000;
pub const COLORS: usize = 7;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// Tells it apart from the others while the program runs.
    pub id: u64,
    pub color: usize,
    pub pinned: bool,
    /// Seconds since 1970, in the time of the place.
    pub changed: u64,
    pub text: String,
}

/// A text without control characters besides line breaks and tabs, and not too long.
pub fn clean(s: &str) -> String {
    s.replace("\r\n", "\n").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).take(MAX_TEXT).collect()
}

/// The first line that holds something, and what follows it.
pub fn parts(text: &str) -> (&str, &str) {
    let text = text.trim();
    text.split_once('\n').map_or((text, ""), |(a, b)| (a.trim_end(), b.trim_start_matches('\n')))
}

pub fn write(notes: &[Note]) -> String {
    let row = |n: &Note| vec![n.color.to_string(), u8::from(n.pinned).to_string(), n.changed.to_string(), n.text.clone()];
    // One without a text is only there while it is open.
    to_text(KIND, notes.iter().filter(|n| !n.text.trim().is_empty()).map(row))
}

pub fn read(text: &str) -> Read<Note> {
    let mut id = 0;
    from_text(KIND, text, |f| {
        let [color, pinned, changed, text] = f else { return None };
        let pinned = match pinned.as_str() {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        id += 1;
        let color = color.parse().ok().filter(|c| *c < COLORS)?;
        // More than fits could not be written again.
        (id <= MAX_NOTES as u64 && text.chars().count() <= MAX_TEXT).then_some(())?;
        Some(Note { id, color, pinned, changed: changed.parse().ok()?, text: text.clone() })
    })
}

/// The places of the notes to show: pinned ones first, and then those that changed last.
/// `words` all have to be in a note.
pub fn order(notes: &[Note], words: &str, color: Option<usize>) -> Vec<usize> {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    let fits = |n: &Note| {
        let text = if words.is_empty() { String::new() } else { n.text.to_lowercase() };
        color.is_none_or(|c| c == n.color) && words.iter().all(|w| text.contains(w))
    };
    let mut all: Vec<usize> = (0..notes.len()).filter(|i| fits(&notes[*i])).collect();
    all.sort_by_key(|i| (!notes[*i].pinned, u64::MAX - notes[*i].changed, usize::MAX - i));
    all
}

/// Puts things of these heights below each other in columns, each where there is most room.
/// Returns the column and the top of each, and the height of all.
pub fn columns(heights: &[f32], count: usize, gap: f32) -> (Vec<(usize, f32)>, f32) {
    let mut ends = vec![0.0f32; count.max(1)];
    let places = heights.iter().map(|h| {
        let c = (0..ends.len()).fold(0, |best, i| if ends[i] < ends[best] - 0.5 { i } else { best });
        let top = ends[c];
        ends[c] += h + gap;
        (c, top)
    });
    let places = places.collect();
    (places, ends.iter().fold(0.0f32, |a, b| a.max(*b)) - if heights.is_empty() { 0.0 } else { gap })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u64, pinned: bool, changed: u64, text: &str) -> Note {
        Note { id, color: 0, pinned, changed, text: text.into() }
    }

    #[test]
    fn notes_come_back_from_the_file() {
        let all = vec![note(1, true, 5, "Milk\nEggs\tten"), Note { color: 6, ..note(2, false, 9, "ซื้อของ \\ x") }];
        let mut with_empty = all.clone();
        with_empty.push(note(3, false, 9, " \n"));
        assert_eq!(read(&write(&with_empty)), Read { items: all, bad: None });
    }

    #[test]
    fn wrong_fields_are_damage() {
        for line in ["7\t0\t1\tx", "0\t2\t1\tx", "0\t0\t-1\tx", "0\t0\t1", "0\t0\t1\tx\ty"] {
            assert_eq!(read(&format!("ochre-notes 1\n{line}\nend 1\n")).bad, Some(2), "{line}");
        }
    }

    #[test]
    fn pinned_and_new_ones_come_first() {
        let all = [note(1, false, 5, "Alpha beta"), note(2, false, 9, "BETA"), note(3, true, 1, "gamma"), note(4, false, 9, "ข้าว beta")];
        assert_eq!(order(&all, "", None), [2, 3, 1, 0]);
        assert_eq!(order(&all, "beta al", None), [0]);
        assert_eq!(order(&all, "ข้าว", None), [3]);
        assert!(order(&all, "", Some(3)).is_empty());
    }

    #[test]
    fn a_note_has_a_title() {
        assert_eq!(parts("\n\n Title \n\n  body\nmore"), ("Title", "  body\nmore"));
        assert_eq!((parts("only"), parts(" ")), (("only", ""), ("", "")));
        assert_eq!(clean("a\r\nb\u{7}\tc"), "a\nb\tc");
        assert_eq!(clean(&"ก".repeat(MAX_TEXT + 5)).chars().count(), MAX_TEXT);
    }

    #[test]
    fn columns_fill_evenly() {
        let (at, height) = columns(&[100.0, 50.0, 20.0, 30.0], 2, 10.0);
        assert_eq!(at, [(0, 0.0), (1, 0.0), (1, 60.0), (1, 90.0)]);
        assert_eq!(height, 120.0);
        assert_eq!(columns(&[], 0, 10.0), (vec![], 0.0));
    }
}
