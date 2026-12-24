//! What is on the keys, and where they are.

use abi::key;

/// Columns of the widest row, in widths of a letter.
pub const COLUMNS: f32 = 15.0;
pub const ROWS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Types a character. The place on the keyboard, and what it types in English and in Thai,
    /// without and with Shift.
    Char(u32, [char; 2], [char; 2]),
    /// Does something, by its place on the keyboard, and what the system sends along.
    Does(u32, char),
    Shift,
    Caps,
    Ctrl,
    Alt,
    Language,
}

const fn c(code: u32, english: [char; 2], thai: [char; 2]) -> (Key, f32) {
    (Key::Char(code, english, thai), 1.0)
}

const fn l(letter: u8, thai: [char; 2]) -> (Key, f32) {
    c(key::letter(letter), [letter as char, letter.to_ascii_uppercase() as char], thai)
}

const NONE: char = '\0';

/// The keys from the left to the right, with their widths.
pub const KEYS: [&[(Key, f32)]; ROWS] = [
    &[
        c(key::GRAVE, ['`', '~'], ['_', '%']),
        c(key::N1, ['1', '!'], ['ๅ', '+']),
        c(key::N1 + 1, ['2', '@'], ['/', '๑']),
        c(key::N1 + 2, ['3', '#'], ['-', '๒']),
        c(key::N1 + 3, ['4', '$'], ['ภ', '๓']),
        c(key::N1 + 4, ['5', '%'], ['ถ', '๔']),
        c(key::N1 + 5, ['6', '^'], ['ุ', 'ู']),
        c(key::N1 + 6, ['7', '&'], ['ึ', '฿']),
        c(key::N1 + 7, ['8', '*'], ['ค', '๕']),
        c(key::N1 + 8, ['9', '('], ['ต', '๖']),
        c(key::N0, ['0', ')'], ['จ', '๗']),
        c(key::MINUS, ['-', '_'], ['ข', '๘']),
        c(key::EQUAL, ['=', '+'], ['ช', '๙']),
        (Key::Does(key::BACKSPACE, '\x08'), 2.0),
    ],
    &[
        (Key::Does(key::TAB, '\t'), 1.5),
        l(b'q', ['ๆ', '๐']),
        l(b'w', ['ไ', '"']),
        l(b'e', ['ำ', 'ฎ']),
        l(b'r', ['พ', 'ฑ']),
        l(b't', ['ะ', 'ธ']),
        l(b'y', ['ั', 'ํ']),
        l(b'u', ['ี', '๊']),
        l(b'i', ['ร', 'ณ']),
        l(b'o', ['น', 'ฯ']),
        l(b'p', ['ย', 'ญ']),
        c(key::LBRACKET, ['[', '{'], ['บ', 'ฐ']),
        c(key::RBRACKET, [']', '}'], ['ล', ',']),
        (Key::Char(key::BACKSLASH, ['\\', '|'], ['ฃ', 'ฅ']), 1.5),
    ],
    &[
        (Key::Caps, 1.75),
        l(b'a', ['ฟ', 'ฤ']),
        l(b's', ['ห', 'ฆ']),
        l(b'd', ['ก', 'ฏ']),
        l(b'f', ['ด', 'โ']),
        l(b'g', ['เ', 'ฌ']),
        l(b'h', ['้', '็']),
        l(b'j', ['่', '๋']),
        l(b'k', ['า', 'ษ']),
        l(b'l', ['ส', 'ศ']),
        c(key::SEMICOLON, [';', ':'], ['ว', 'ซ']),
        c(key::APOSTROPHE, ['\'', '"'], ['ง', '.']),
        (Key::Does(key::ENTER, '\n'), 2.25),
    ],
    &[
        (Key::Shift, 2.25),
        l(b'z', ['ผ', '(']),
        l(b'x', ['ป', ')']),
        l(b'c', ['แ', 'ฉ']),
        l(b'v', ['อ', 'ฮ']),
        l(b'b', ['ิ', 'ฺ']),
        l(b'n', ['ื', '์']),
        l(b'm', ['ท', '?']),
        c(key::COMMA, [',', '<'], ['ม', 'ฒ']),
        c(key::DOT, ['.', '>'], ['ใ', 'ฬ']),
        c(key::SLASH, ['/', '?'], ['ฝ', 'ฦ']),
        (Key::Does(key::UP, NONE), 1.0),
        (Key::Does(key::DELETE, '\x7f'), 1.75),
    ],
    &[
        (Key::Ctrl, 1.25),
        (Key::Alt, 1.25),
        (Key::Language, 2.0),
        (Key::Does(key::SPACE, ' '), 5.25),
        (Key::Does(key::ESCAPE, '\x1b'), 1.5),
        (Key::Does(key::LEFT, NONE), 1.0),
        (Key::Does(key::DOWN, NONE), 1.0),
        (Key::Does(key::RIGHT, NONE), 1.75),
    ],
];

/// The key that types `c`: its place, and whether that takes Shift.
pub fn place_of(c: char) -> Option<(u32, bool)> {
    KEYS.iter().copied().flatten().find_map(|(k, _)| match *k {
        Key::Char(code, english, thai) => [english, thai].iter().find_map(|p| p.iter().position(|x| *x == c)).map(|i| (code, i == 1)),
        Key::Does(code, x) if x == c && c != NONE => Some((code, false)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_as_wide() {
        for row in KEYS {
            assert_eq!(row.iter().map(|k| k.1).sum::<f32>(), COLUMNS);
        }
    }

    #[test]
    fn every_key_is_there_once() {
        let chars = || KEYS.iter().copied().flatten().filter_map(|(k, _)| if let Key::Char(code, e, t) = *k { Some((code, e, t)) } else { None });
        let mut codes: Vec<_> = chars().map(|k| k.0).collect();
        assert_eq!(codes.len(), 47);
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 47);
        // All that can be typed on an American keyboard.
        let english: Vec<_> = chars().flat_map(|k| k.1).collect();
        assert!(('!'..='~').all(|c| english.iter().filter(|x| **x == c).count() == 1));
        // Every Thai letter, vowel, tone and digit that is in use, once.
        let thai: Vec<_> = chars().flat_map(|k| k.2).collect();
        let not_there = ['๎', '๏', '๚', '๛'];
        for c in ('ก'..='ฺ').chain('฿'..='๛').filter(|c| !not_there.contains(c)) {
            assert_eq!(thai.iter().filter(|x| **x == c).count(), 1, "{c:?}");
        }
    }

    #[test]
    fn places() {
        assert_eq!(place_of('a'), Some((key::A, false)));
        assert_eq!(place_of('A'), Some((key::A, true)));
        assert_eq!(place_of('ก'), Some((key::letter(b'd'), false)));
        assert_eq!(place_of('ฏ'), Some((key::letter(b'd'), true)));
        assert_eq!(place_of(' '), Some((key::SPACE, false)));
        assert_eq!(place_of('\n'), Some((key::ENTER, false)));
        assert_eq!([place_of('é'), place_of('\0')], [None, None]);
    }
}
