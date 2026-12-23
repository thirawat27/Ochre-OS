//! The bytes that a key sends to a program which reads every key.

use abi::{key, mods};

pub fn bytes(e: &abi::Event, application_arrows: bool) -> Vec<u8> {
    let held = |m: u16| e.mods & m != 0;
    let (ctrl, shift, alt) = (held(mods::CTRL), held(mods::SHIFT), held(mods::ALT));
    // Programs learn about these keys by a number: 2 with Shift, 3 with Alt, 5 with Ctrl.
    let with = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let letter = match e.code {
        key::UP => 'A',
        key::DOWN => 'B',
        key::RIGHT => 'C',
        key::LEFT => 'D',
        key::HOME => 'H',
        key::END => 'F',
        _ => '\0',
    };
    if letter != '\0' {
        return match with {
            1 if application_arrows && letter <= 'D' => format!("\x1bO{letter}"),
            1 => format!("\x1b[{letter}"),
            n => format!("\x1b[1;{n}{letter}"),
        }
        .into_bytes();
    }
    let number = match e.code {
        key::INSERT => 2,
        key::DELETE => 3,
        key::PAGEUP => 5,
        key::PAGEDOWN => 6,
        c if (key::f(1)..=key::f(12)).contains(&c) => [11, 12, 13, 14, 15, 17, 18, 19, 20, 21, 23, 24][(c - key::f(1)) as usize],
        _ => 0,
    };
    if number != 0 {
        return if with == 1 { format!("\x1b[{number}~") } else { format!("\x1b[{number};{with}~") }.into_bytes();
    }
    let mut out = if alt { vec![0x1b] } else { Vec::new() };
    match e.code {
        key::ENTER | key::KP_ENTER => out.push(b'\r'),
        key::BACKSPACE => out.push(if ctrl { 8 } else { 0x7f }),
        key::TAB if shift => out.extend_from_slice(b"\x1b[Z"),
        key::TAB => out.push(b'\t'),
        key::ESCAPE => out.push(0x1b),
        key::SPACE if ctrl => out.push(0),
        c if ctrl && (key::A..=key::Z).contains(&c) => out.push((c - key::A + 1) as u8),
        key::LBRACKET if ctrl => out.push(0x1b),
        key::BACKSLASH if ctrl => out.push(0x1c),
        key::RBRACKET if ctrl => out.push(0x1d),
        _ => match char::from_u32(e.ch).filter(|c| *c != '\0') {
            Some(c) => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
            None => out.clear(),
        },
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(code: u32, ch: char, mods: u16) -> String {
        String::from_utf8(bytes(&abi::Event { code, ch: ch as u32, mods, ..Default::default() }, false)).unwrap()
    }

    #[test]
    fn keys_are_sent_as_programs_know_them() {
        assert_eq!(sent(key::ENTER, '\n', 0), "\r");
        assert_eq!(sent(key::BACKSPACE, '\u{8}', 0), "\x7f");
        assert_eq!([key::UP, key::DOWN, key::RIGHT, key::LEFT].map(|k| sent(k, '\0', 0)), ["\x1b[A", "\x1b[B", "\x1b[C", "\x1b[D"]);
        assert_eq!([key::HOME, key::END, key::DELETE, key::PAGEUP].map(|k| sent(k, '\0', 0)), ["\x1b[H", "\x1b[F", "\x1b[3~", "\x1b[5~"]);
        assert_eq!(sent(key::letter(b'c'), 'c', mods::CTRL), "\x03");
        assert_eq!(sent(key::letter(b'c'), 'แ', mods::CTRL | mods::THAI), "\x03");
        assert_eq!(sent(key::letter(b'a'), 'A', mods::SHIFT), "A");
        assert_eq!(sent(key::letter(b'a'), 'ฟ', mods::THAI), "ฟ");
        assert_eq!(sent(key::letter(b'b'), 'b', mods::ALT), "\x1bb");
        assert_eq!(sent(key::RIGHT, '\0', mods::CTRL), "\x1b[1;5C");
        assert_eq!((sent(key::f(1), '\0', 0), sent(key::f(12), '\0', 0)), ("\x1b[11~".into(), "\x1b[24~".into()));
        assert_eq!(sent(key::LSHIFT, '\0', mods::SHIFT | mods::ALT), "", "a key that types nothing");
        assert_eq!(bytes(&abi::Event { code: key::UP, ..Default::default() }, true), b"\x1bOA");
    }
}
