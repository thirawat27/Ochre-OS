//! Every layout types what its published table says, and the keys that change a letter do so.

use abi::{key, mods};
use keymap::{Keyboard, LAYOUTS, from_ps2, from_virtio};

const SHIFT: u32 = key::LSHIFT;
const ALTGR: u32 = key::RALT;

/// The keys of the four rows, by their USB numbers.
const ROWS: [&[u32]; 4] = [
    &[0x35, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2d, 0x2e],
    &[0x14, 0x1a, 0x08, 0x15, 0x17, 0x1c, 0x18, 0x0c, 0x12, 0x13, 0x2f, 0x30],
    &[0x04, 0x16, 0x07, 0x09, 0x0a, 0x0b, 0x0d, 0x0e, 0x0f, 0x33, 0x34, 0x31],
    &[0x64, 0x1d, 0x1b, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38],
];

fn with(layout: usize) -> Keyboard {
    let mut k = Keyboard::new();
    // Alone, so that the key left of 1 types.
    k.choose(1 << layout);
    k
}

/// Presses keys together, the last one after the others, and lets them go. Returns the text.
fn press(k: &mut Keyboard, keys: &[u32]) -> String {
    let mut text = String::new();
    for c in keys {
        text.extend(k.key(*c, true).iter().flatten().filter_map(|s| char::from_u32(s.ch).filter(|c| *c != '\0')));
    }
    for c in keys.iter().rev() {
        assert!(k.key(*c, false).iter().flatten().all(|s| s.ch == 0));
    }
    text
}

/// What the keys of a row type, with others held.
fn row(layout: usize, row: usize, held: &[u32]) -> String {
    ROWS[row].iter().map(|c| press(&mut with(layout), &[held, &[*c]].concat())).collect()
}

fn rows(layout: usize, held: &[u32]) -> [String; 4] {
    [0, 1, 2, 3].map(|r| row(layout, r, held))
}

#[test]
fn tables_have_a_place_for_every_key() {
    for l in &LAYOUTS {
        for (table, whole) in [(&l.plain, true), (&l.shift, true), (&l.altgr, false), (&l.altgr_shift, false)] {
            for (line, keys) in table.iter().zip(ROWS) {
                let n = line.chars().count();
                assert!(n == keys.len() || !whole && n <= keys.len(), "{}: {line:?}", l.name);
            }
        }
    }
}

#[test]
fn american() {
    assert_eq!(rows(0, &[]), ["`1234567890-=", "qwertyuiop[]", "asdfghjkl;'\\", "\\zxcvbnm,./"]);
    assert_eq!(rows(0, &[SHIFT]), ["~!@#$%^&*()_+", "QWERTYUIOP{}", "ASDFGHJKL:\"|", "|ZXCVBNM<>?"]);
    // The right Alt key is one like the left.
    assert_eq!(rows(0, &[ALTGR]), [""; 4]);
}

#[test]
fn thai_kedmanee() {
    assert_eq!(rows(1, &[]), ["_ๅ/-ภถุึคตจขช", "ๆไำพะัีรนยบล", "ฟหกดเ้่าสวงฃ", "ฃผปแอิืทมใฝ"]);
    assert_eq!(rows(1, &[SHIFT])[0], "%+๑๒๓๔ู฿๕๖๗๘๙");
    let mut k = with(1);
    // สวัสดี
    assert_eq!([0x0f, 0x33, 0x1c, 0x0f, 0x09, 0x18].map(|c| press(&mut k, &[c])).concat(), "สวัสดี");
    assert_eq!(press(&mut k, &[SHIFT, 0x04]), "ฤ");
}

#[test]
fn thai_pattachote() {
    let mut k = with(2);
    // สวัสดี: its commonest letters are under the fingers.
    assert_eq!([0x10, 0x12, 0x0a, 0x10, 0x18, 0x0b].map(|c| press(&mut k, &[c])).concat(), "สวัสดี");
    assert_eq!(rows(2, &[])[0], "_=๒๓๔๕ู๗๘๙๐๑๖");
    assert_eq!(rows(2, &[SHIFT])[0], "฿+\"/,?ุ_.()-%");
    assert_eq!(rows(2, &[SHIFT])[1], "๊ฤๆญษึฝซถฒฯฦ");
}

#[test]
fn every_thai_letter_can_be_typed() {
    let all = |l: usize| (rows(l, &[]).concat() + &rows(l, &[SHIFT]).concat()).chars().collect::<Vec<_>>();
    let (kedmanee, pattachote) = (all(1), all(2));
    let thai = ('ก'..='ฺ').chain('฿'..='ํ').chain('๐'..='๙');
    for c in thai {
        assert!(kedmanee.contains(&c), "{c} {:x}", c as u32);
        // The published table does not have these three, which hardly any text needs.
        assert!(pattachote.contains(&c) || "ฃฅฺๅ".contains(c), "{c} {:x}", c as u32);
    }
}

#[test]
fn dvorak() {
    assert_eq!(rows(3, &[]), ["`1234567890[]", "',.pyfgcrl/=", "aoeuidhtns-\\", "\\;qjkxbmwvz"]);
    assert_eq!(rows(3, &[SHIFT])[1], "\"<>PYFGCRL?+");
}

#[test]
fn british() {
    assert_eq!(rows(4, &[SHIFT])[0], "¬!\"£$%^&*()_+");
    assert_eq!((press(&mut with(4), &[0x31]), press(&mut with(4), &[SHIFT, 0x34])), ("#".into(), "@".into()));
    assert_eq!(rows(4, &[ALTGR]), ["¦€", "éúíó", "á\\", ""]);
    assert_eq!(rows(4, &[SHIFT, ALTGR]), ["", "ÉÚÍÓ", "Á|", ""]);
}

#[test]
fn german() {
    assert_eq!(rows(5, &[])[1..], ["qwertzuiopü+", "asdfghjklöä#", "<yxcvbnm,.-"]);
    assert_eq!(rows(5, &[SHIFT])[1..], ["QWERTZUIOPÜ*", "ASDFGHJKLÖÄ'", ">YXCVBNM;:_"]);
    assert_eq!(rows(5, &[]).concat().matches('ß').count(), 1);
    assert_eq!(rows(5, &[ALTGR]), ["²³{[]}\\", "@€~", "", "|µ"]);
    assert_eq!(press(&mut with(5), &[SHIFT, ALTGR, 0x2d]), "ẞ");
    assert_eq!(press(&mut with(5), &[key::KP_DOT]), ",");
}

#[test]
fn french() {
    assert_eq!(rows(6, &[])[0], "²&é\"'(-è_çà)=");
    assert_eq!(rows(6, &[SHIFT])[0], "1234567890°+");
    assert_eq!(rows(6, &[])[2..], ["qsdfghjklmù*", "<wxcvbn,;:!"]);
    assert_eq!(rows(6, &[SHIFT])[2..], ["QSDFGHJKLM%µ", ">WXCVBN?./§"]);
    assert_eq!(rows(6, &[ALTGR]), ["#{[|\\^@]}", "€¤", "", ""]);
}

#[test]
fn spanish() {
    assert_eq!(rows(7, &[])[0], "º1234567890'¡");
    assert_eq!(rows(7, &[SHIFT])[0], "ª!\"·$%&/()=?¿");
    assert_eq!((press(&mut with(7), &[0x33]), press(&mut with(7), &[SHIFT, 0x33])), ("ñ".into(), "Ñ".into()));
    assert_eq!(rows(7, &[ALTGR]), ["\\|@#€¬", "€[]", "{}", ""]);
}

#[test]
fn japanese() {
    assert_eq!(rows(8, &[]), ["1234567890-^", "qwertyuiop@[", "asdfghjkl;:]", "\\zxcvbnm,./"]);
    assert_eq!(rows(8, &[SHIFT]), ["!\"#$%&'()=~", "QWERTYUIOP`{", "ASDFGHJKL+*}", "_ZXCVBNM<>?"]);
    // The two keys that others do not have.
    let mut k = with(8);
    assert_eq!([press(&mut k, &[0x87]), press(&mut k, &[SHIFT, 0x87]), press(&mut k, &[0x89]), press(&mut k, &[SHIFT, 0x89])], ["\\", "_", "\\", "|"]);
}

#[test]
fn a_mark_changes_the_next_letter() {
    // ´ is right of ß on a German keyboard, ` with Shift, ^ left of 1.
    let mut k = with(5);
    let mut typed = |keys: &[&[u32]]| keys.iter().map(|c| press(&mut k, c)).collect::<String>();
    let (acute, grave, circumflex, e) = ([0x2e], [SHIFT, 0x2e], [0x35], [0x08]);
    assert_eq!(typed(&[&acute, &e]), "é");
    assert_eq!(typed(&[&grave, &[SHIFT, 0x04]]), "À", "Shift in between does no harm");
    assert_eq!(typed(&[&circumflex, &e]), "ê");
    assert_eq!(typed(&[&acute, &[key::SPACE]]), "´");
    assert_eq!(typed(&[&circumflex, &circumflex]), "^", "twice is the sign");
    assert_eq!(typed(&[&e]), "e");
    assert_eq!(typed(&[&circumflex, &[0x1b]]), "^x", "nothing is lost");
    assert_eq!(typed(&[&acute, &grave, &e]), "´è");
    assert_eq!(typed(&[&acute, &[key::BACKSPACE], &e]), "\u{8}e", "Backspace takes it back");
    let mut k = with(6);
    assert_eq!([&[SHIFT, 0x2f][..], &[0x0c], &[ALTGR, 0x1f], &[0x11]].map(|c| press(&mut k, c)).concat(), "ïñ");
    let mut k = with(7);
    assert_eq!([&[SHIFT, 0x34][..], &[0x18], &[0x34], &[0x12]].map(|c| press(&mut k, c)).concat(), "üó");
}

#[test]
fn a_mark_that_is_held_is_one() {
    let mut k = with(5);
    assert_eq!(k.key(0x2e, true)[1].unwrap().ch, 0);
    for _ in 0..5 {
        assert_eq!(k.key(0x2e, true), [None; 2]);
    }
    k.key(0x2e, false);
    assert_eq!(press(&mut k, &[0x08]), "é");
}

#[test]
fn caps_lock() {
    let caps = |layout: usize, keys: &[&[u32]]| {
        let mut k = with(layout);
        press(&mut k, &[key::CAPSLOCK]);
        keys.iter().map(|c| press(&mut k, c)).collect::<String>()
    };
    let (one, a) = (&[key::N1][..], &[key::A][..]);
    assert_eq!(caps(0, &[one, a, &[SHIFT, key::A], &[SHIFT, key::N1]]), "1Aa!");
    assert_eq!(caps(5, &[one, &[0x2f], &[SHIFT, 0x2f]]), "!Üü");
    assert_eq!(caps(6, &[one, a, &[0x34], &[SHIFT, key::N1]]), "1Q%&");
    assert_eq!(caps(7, &[one, &[0x33]]), "1Ñ");
    assert_eq!(caps(1, &[a]), "ฟ");
}

#[test]
fn shortcuts_go_by_the_letter() {
    let code = |layout: usize, held: u32, c: u32| {
        let mut k = with(layout);
        k.key(held, true);
        let down = k.key(c, true)[0].unwrap();
        // The other key comes up first.
        k.key(held, false);
        let up = k.key(c, false)[0].unwrap();
        assert_eq!((down.code, down.ch), (up.code, if held == key::LGUI { down.ch } else { 0 }));
        down.code
    };
    let z = key::letter(b'z');
    // Ctrl+Z is where Z is.
    assert_eq!(code(0, key::LCTRL, z), z);
    assert_eq!(code(5, key::LCTRL, key::letter(b'y')), z);
    assert_eq!(code(6, key::LCTRL, key::letter(b'q')), key::letter(b'a'));
    assert_eq!(code(3, key::LGUI, key::letter(b'p')), key::letter(b'l'), "the one that locks the screen");
    // Thai letters have no place there, so the keys stay where they are.
    assert_eq!(code(1, key::LCTRL, z), z);
    assert_eq!(code(2, key::LCTRL, z), z);
    // Numbers stay numbers, also where they need Shift.
    assert_eq!(code(6, key::LCTRL, key::N1), key::N1);
    assert_eq!(code(5, key::LCTRL, key::RBRACKET), key::EQUAL, "+");
    assert_eq!(code(5, key::LCTRL, key::LEFT), key::LEFT);
    // Alone, a key is a place: games.
    assert_eq!(with(6).key(key::letter(b'w'), true)[0].unwrap().code, key::letter(b'w'));
}

#[test]
fn altgr_is_no_alt() {
    let mut k = with(5);
    k.key(ALTGR, true);
    assert_eq!(k.mods() & mods::ALT, 0);
    let mut k = with(0);
    k.key(ALTGR, true);
    assert_eq!(k.mods() & mods::ALT, mods::ALT);
}

#[test]
fn the_key_left_of_1_changes_between_thai_and_the_other() {
    // As it was before there were more.
    let mut k = Keyboard::new();
    assert_eq!(k.layout(), 0);
    assert_eq!(k.key(key::GRAVE, true), [None; 2]);
    assert_eq!(k.key(key::GRAVE, true), [None; 2], "once, however long it is held");
    assert_eq!(k.key(key::GRAVE, false), [None; 2]);
    assert_eq!((k.layout(), k.mods() & mods::THAI), (1, mods::THAI));
    assert_eq!(press(&mut k, &[SHIFT, key::GRAVE]), "%");
    press(&mut k, &[key::GRAVE]);
    assert_eq!((k.layout(), press(&mut k, &[SHIFT, key::GRAVE])), (0, "~".into()));
    // Without Thai it types what is on it.
    k.choose(0b10_0001);
    press(&mut k, &[key::LGUI, key::SPACE]);
    assert_eq!((k.layout(), press(&mut k, &[key::GRAVE, key::A])), (5, "â".into()));
}

#[test]
fn windows_and_space_goes_around_the_chosen_ones() {
    let mut k = Keyboard::new();
    k.choose(0b1_0010_0010);
    assert_eq!(k.layout(), 1, "the one in use was not chosen");
    let next = |k: &mut Keyboard, back: bool| {
        if back {
            k.key(SHIFT, true);
        }
        k.key(key::LGUI, true);
        let [Some(s), None] = k.key(key::SPACE, true) else { panic!("something has to be heard, or the menu opens") };
        assert_eq!((s.code, s.ch), (0, 0), "no space is typed");
        assert_eq!(k.key(key::SPACE, false), [None; 2]);
        k.key(key::LGUI, false);
        k.key(SHIFT, false);
        k.layout()
    };
    assert_eq!([next(&mut k, false), next(&mut k, false), next(&mut k, false)], [5, 8, 1]);
    assert_eq!([next(&mut k, true), next(&mut k, true)], [8, 5]);
    // On a Japanese keyboard the key left of 1 does it, too.
    k.choose(0b1_0000_0001);
    k.set_layout(8);
    press(&mut k, &[key::GRAVE]);
    assert_eq!(k.layout(), 0);
    k.choose(0);
    k.set_layout(99);
    assert_eq!((k.chosen(), k.layout()), (0b1_0000_0001, 0), "nonsense changes nothing");
}

#[test]
fn a_key_is_the_same_wherever_the_keyboard_is_connected() {
    // The scan codes of the main block (IBM's set 1), row by row like ROWS.
    let ps2: [&[u8]; 4] = [
        &[0x29, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13],
        &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b],
        &[0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2b],
        &[0x56, 0x2c, 0x2d, 0x2e, 0x2f, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35],
    ];
    for (scan, usb) in ps2.iter().zip(ROWS) {
        for (scan, usb) in scan.iter().zip(usb) {
            assert_eq!((from_ps2(*scan, false), from_virtio((*scan).into())), (*usb, *usb), "{scan:x}");
        }
    }
    let more = [(0x38, true, 100, ALTGR), (0x5b, true, 125, key::LGUI), (0x73, false, 89, 0x87), (0x7d, false, 124, 0x89), (0x53, true, 111, key::DELETE)];
    for (scan, extended, virtio, usb) in more {
        assert_eq!((from_ps2(scan, extended), from_virtio(virtio)), (usb, usb));
    }
    // A USB keyboard has two numbers for the key next to Enter, depending on where it was sold.
    for l in 0..LAYOUTS.len() {
        for held in [&[][..], &[SHIFT], &[ALTGR]] {
            let with_code = |c: u32| press(&mut with(l), &[held, &[c]].concat());
            assert_eq!(with_code(0x32), with_code(0x31));
        }
    }
}

#[test]
fn any_keys_are_survived() {
    let (mut k, mut n) = (Keyboard::new(), 7u32);
    k.choose(u32::MAX);
    for _ in 0..200_000 {
        n = n.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let code = if n & 0x100_0000 == 0 { n >> 16 & 0xff } else { n >> 8 };
        for s in k.key(code, n & 0x8000_0000 != 0).iter().flatten() {
            assert!(char::from_u32(s.ch).is_some());
        }
    }
    for scan in 0..=255 {
        from_ps2(scan, true);
        from_ps2(scan, false);
        from_virtio(u16::from(scan) * 257);
    }
}

#[test]
fn the_settings_know_how_many_there_are() {
    assert_eq!(LAYOUTS.len() as i64, abi::config::LAYOUTS);
    assert_eq!([keymap::next(0, 0b11, false), keymap::next(1, 0b11, false), keymap::next(0, 0b1001, true), keymap::next(4, 0, false)], [1, 0, 3, 4]);
}
