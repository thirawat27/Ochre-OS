//! What the keys of a keyboard type. Drivers report keys as USB HID usages, wherever the keyboard
//! is connected, so the layouts are the same for all of them. Without hardware, so that the tests
//! run on the host.

#![no_std]

mod layouts;

use abi::{key, mods};

use layouts::{ACUTE, CIRCUMFLEX, COMPOSED, DIAERESIS, GRAVE, TILDE};
pub use layouts::{LAYOUTS, Layout};

/// Number of the layout of an American keyboard, and of a Japanese one.
pub const US: usize = 0;
pub const JAPANESE: usize = 8;

/// Keys that only some keyboards have: left of Z, next to Enter (another number for the key that
/// others have there), left of the right Shift, left of Backspace.
const LEFT_OF_Z: u32 = 0x64;
const NEXT_TO_ENTER: u32 = 0x32;
const RO: u32 = 0x87;
const YEN: u32 = 0x89;

impl Layout {
    fn has_altgr(&self) -> bool {
        self.altgr.iter().any(|r| !r.is_empty())
    }
}

/// Row and column of a key in the tables.
fn place(code: u32) -> Option<(usize, usize)> {
    const ROWS: [&[u8]; 4] = [
        &[0x35, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2d, 0x2e],
        &[0x14, 0x1a, 0x08, 0x15, 0x17, 0x1c, 0x18, 0x0c, 0x12, 0x13, 0x2f, 0x30],
        &[0x04, 0x16, 0x07, 0x09, 0x0a, 0x0b, 0x0d, 0x0e, 0x0f, 0x33, 0x34, 0x31],
        &[LEFT_OF_Z as u8, 0x1d, 0x1b, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38],
    ];
    ROWS.iter().enumerate().find_map(|(r, row)| Some((r, row.iter().position(|k| u32::from(*k) == code)?)))
}

/// The key that types a character on an American keyboard without Shift.
fn key_of(c: char) -> Option<u32> {
    (0x04..=key::SLASH).find(|k| at(&LAYOUTS[US].plain, *k) == Some(c))
}

fn at(table: &[&str; 4], code: u32) -> Option<char> {
    let (row, column) = place(code)?;
    table[row].chars().nth(column).filter(|c| *c != ' ')
}

/// What a key types in a layout, or a mark for the next letter.
fn typed(layout: &Layout, code: u32, shift: bool, caps: bool, altgr: bool) -> Option<char> {
    if altgr && layout.has_altgr() {
        return at(if shift { &layout.altgr_shift } else { &layout.altgr }, code);
    }
    // A Japanese keyboard has two keys more.
    let both = match code {
        RO => Some(('\\', '_')),
        YEN => Some(('\\', '|')),
        _ => None,
    };
    if let Some((plain, shifted)) = both {
        return Some(if shift { shifted } else { plain });
    }
    let plain = at(&layout.plain, code);
    let changes = plain.is_some_and(|c| layout.caps.contains(c) || c.is_lowercase() && c.to_uppercase().eq(at(&layout.shift, code)));
    if shift != (caps && changes) { at(&layout.shift, code) } else { plain }
}

/// What keys type that are the same in all layouts.
fn fixed(code: u32, decimal: char) -> Option<char> {
    Some(match code {
        key::ENTER | key::KP_ENTER => '\n',
        key::ESCAPE => '\x1b',
        key::BACKSPACE => '\x08',
        key::TAB => '\t',
        key::SPACE => ' ',
        key::DELETE => '\x7f',
        key::KP_SLASH => '/',
        key::KP_STAR => '*',
        key::KP_MINUS => '-',
        key::KP_PLUS => '+',
        key::KP_DOT => decimal,
        key::KP_0 => '0',
        key::KP_1..key::KP_0 => char::from(b'1' + (code - key::KP_1) as u8),
        _ => return None,
    })
}

/// A mark by itself.
fn alone(mark: char) -> char {
    match mark {
        GRAVE => '`',
        CIRCUMFLEX => '^',
        TILDE => '~',
        c => c,
    }
}

fn is_mark(c: char) -> bool {
    [ACUTE, GRAVE, CIRCUMFLEX, DIAERESIS, TILDE].contains(&c)
}

fn compose(mark: char, c: char) -> Option<char> {
    let (_, from, to) = COMPOSED.iter().find(|m| m.0 == mark)?;
    to.chars().nth(from.chars().position(|f| f == c)?)
}

/// The layout after one of the chosen ones, a bit for each, or the one before.
pub fn next(layout: usize, chosen: u32, back: bool) -> usize {
    let n = LAYOUTS.len();
    (1..=n).map(|i| (layout + if back { n - i } else { i }) % n).find(|l| chosen & 1 << l != 0).unwrap_or(layout)
}

/// What programs hear about a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stroke {
    pub code: u32,
    pub pressed: bool,
    pub mods: u16,
    /// The character, or 0.
    pub ch: u32,
}

/// One keyboard, or all of them together: what is held, and what the last key left behind.
pub struct Keyboard {
    layout: usize,
    /// The layouts to change between, a bit for each.
    chosen: u32,
    /// Which modifier keys are held, from [`key::LCTRL`] on.
    held: [bool; 8],
    caps: bool,
    /// The mark for the next letter.
    mark: Option<char>,
    /// The code that programs were told for each key that is held, or [`TAKEN`].
    told: [u8; 256],
}

/// In `told`: programs do not hear about it.
const TAKEN: u8 = 0xff;

impl Default for Keyboard {
    fn default() -> Self {
        Self::new()
    }
}

impl Keyboard {
    pub const fn new() -> Self {
        Self { layout: US, chosen: 0b11, held: [false; 8], caps: false, mark: None, told: [0; 256] }
    }

    pub fn layout(&self) -> usize {
        self.layout
    }

    pub fn set_layout(&mut self, layout: usize) {
        if layout < LAYOUTS.len() {
            (self.layout, self.mark) = (layout, None);
        }
    }

    pub fn chosen(&self) -> u32 {
        self.chosen
    }

    /// Which layouts to change between. One that is in use and not among them gives way.
    pub fn choose(&mut self, layouts: u32) {
        let layouts = layouts & ((1 << LAYOUTS.len()) - 1);
        if layouts != 0 {
            self.chosen = layouts;
            if layouts & 1 << self.layout == 0 {
                self.set_layout(layouts.trailing_zeros() as usize);
            }
        }
    }

    fn change(&mut self, back: bool) {
        self.set_layout(next(self.layout, self.chosen, back));
    }

    /// The key left of 1 changes the layout where it does so on the keyboards that are sold.
    fn changes_by_corner(&self) -> bool {
        let thai = LAYOUTS.iter().enumerate().any(|(i, l)| l.thai && self.chosen & 1 << i != 0);
        self.chosen.count_ones() > 1 && (thai || self.layout == JAPANESE)
    }

    pub fn mods(&self) -> u16 {
        let [ctrl, shift, alt, gui, rctrl, rshift, ralt, rgui] = self.held;
        let layout = &LAYOUTS[self.layout];
        let bit = |on: bool, bit: u16| if on { bit } else { 0 };
        bit(shift || rshift, mods::SHIFT)
            | bit(ctrl || rctrl, mods::CTRL)
            | bit(alt || ralt && !layout.has_altgr(), mods::ALT)
            | bit(gui || rgui, mods::GUI)
            | bit(self.caps, mods::CAPS)
            | bit(layout.thai, mods::THAI)
    }

    /// The code for a shortcut. Programs know shortcuts by the place of the letter on an American
    /// keyboard, so another Latin layout gives the place of its letter there.
    fn shortcut(&self, code: u32) -> u32 {
        let layout = &LAYOUTS[self.layout];
        if layout.thai || (key::N1..=key::N0).contains(&code) {
            return code;
        }
        let c = typed(layout, code, false, false, false);
        // The key for "larger" needs no Shift there.
        let c = if c == Some('+') { Some('=') } else { c };
        c.and_then(key_of).unwrap_or(code)
    }

    /// A key went down (again, if it is held) or up. Returns what programs hear, in this order.
    pub fn key(&mut self, code: u32, pressed: bool) -> [Option<Stroke>; 2] {
        let code = if code == NEXT_TO_ENTER { key::BACKSLASH } else { code };
        if (key::LCTRL..=key::RGUI).contains(&code) {
            self.held[(code - key::LCTRL) as usize] = pressed;
        }
        if code == key::CAPSLOCK && pressed {
            self.caps = !self.caps;
        }
        let m = self.mods();
        let slot = (code & 0xff) as usize;
        let before = self.told[slot];
        if !pressed {
            self.told[slot] = 0;
            let code = if before == 0 { code } else { before.into() };
            return if before == TAKEN { [None; 2] } else { [Some(Stroke { code, pressed, mods: m, ch: 0 }), None] };
        }
        if before == TAKEN {
            return [None; 2];
        }
        let shortcut = m & (mods::CTRL | mods::ALT) != 0;
        if code == key::SPACE && m & mods::GUI != 0 && !shortcut {
            self.told[slot] = TAKEN;
            self.change(m & mods::SHIFT != 0);
            // The Windows key was not pressed alone.
            return [Some(Stroke { pressed, mods: self.mods(), ..Stroke::default() }), None];
        }
        if code == key::GRAVE && m & (mods::SHIFT | mods::GUI) == 0 && !shortcut && self.changes_by_corner() {
            self.told[slot] = TAKEN;
            self.change(false);
            return [None; 2];
        }
        let known = if shortcut || m & mods::GUI != 0 { self.shortcut(code) } else { code };
        self.told[slot] = known as u8;
        let stroke = |ch: Option<char>| Some(Stroke { code: known, pressed, mods: m, ch: ch.map_or(0, u32::from) });
        if shortcut {
            self.mark = None;
            return [stroke(None), None];
        }
        let layout = &LAYOUTS[self.layout];
        let (shift, altgr) = (m & mods::SHIFT != 0, self.held[6]);
        let c = fixed(code, layout.decimal).or_else(|| typed(layout, code, shift, self.caps, altgr));
        if (key::LCTRL..=key::RGUI).contains(&code) || code == key::CAPSLOCK {
            return [stroke(None), None];
        }
        let mark = self.mark.take();
        // The sign of a key that changed nothing comes before the next one.
        let sign = |m: char| Some(Stroke { pressed, ch: alone(m).into(), ..Stroke::default() });
        match (mark, c) {
            // While it is held it stays one mark.
            (_, Some(c)) if is_mark(c) && before != 0 => {
                self.mark = mark;
                [None; 2]
            }
            (Some(m), Some(c)) if is_mark(c) && c == m => [stroke(Some(alone(m))), None],
            (_, Some(c)) if is_mark(c) => {
                self.mark = Some(c);
                [mark.and_then(sign), stroke(None)]
            }
            (Some(m), Some(' ')) => [stroke(Some(alone(m))), None],
            (Some(m), Some(c)) if !c.is_control() => match compose(m, c) {
                Some(c) => [stroke(Some(c)), None],
                None => [sign(m), stroke(Some(c))],
            },
            _ => [stroke(c), None],
        }
    }
}

/// The key of a PS/2 keyboard (scan code set 1), without and with 0xe0 before it, or 0.
pub fn from_ps2(scan: u8, extended: bool) -> u32 {
    if extended {
        let code = match scan {
            0x1c => 0x58, // Enter of the number pad
            0x1d => 0xe4, // right Ctrl
            0x35 => 0x54, // / of the number pad
            0x37 => 0x46, // Print Screen
            0x38 => 0xe6, // right Alt
            0x47 => 0x4a, // Home
            0x48 => 0x52, // up
            0x49 => 0x4b, // Page Up
            0x4b => 0x50, // left
            0x4d => 0x4f, // right
            0x4f => 0x4d, // End
            0x50 => 0x51, // down
            0x51 => 0x4e, // Page Down
            0x52 => 0x49, // Insert
            0x53 => 0x4c, // Delete
            0x5b => 0xe3, // left Windows key
            0x5c => 0xe7, // right Windows key
            0x5d => 0x65, // menu
            _ => 0,
        };
        return code;
    }
    match scan {
        // Of a Japanese keyboard: kana, the one left of the right Shift, conversion, none, yen.
        0x70 => 0x88,
        0x73 => RO,
        0x79 => 0x8a,
        0x7b => 0x8b,
        0x7d => YEN,
        s => SET1.get(usize::from(s)).copied().unwrap_or(0).into(),
    }
}

/// The key of a virtio keyboard, or 0.
pub fn from_virtio(code: u16) -> u32 {
    match code {
        85 => key::GRAVE, // the key left of 1 of a Japanese keyboard
        0..=0x56 => from_ps2(code as u8, false),
        87 => 0x44,  // F11
        88 => 0x45,  // F12
        89 => RO,    // left of the right Shift
        92 => 0x8a,  // conversion
        93 => 0x88,  // kana
        94 => 0x8b,  // no conversion
        96 => 0x58,  // Enter of the number pad
        97 => 0xe4,  // right Ctrl
        98 => 0x54,  // / of the number pad
        99 => 0x46,  // Print Screen
        100 => 0xe6, // right Alt
        102 => 0x4a, // Home
        103 => 0x52, // up
        104 => 0x4b, // Page Up
        105 => 0x50, // left
        106 => 0x4f, // right
        107 => 0x4d, // End
        108 => 0x51, // down
        109 => 0x4e, // Page Down
        110 => 0x49, // Insert
        111 => 0x4c, // Delete
        119 => 0x48, // Pause
        124 => YEN,
        125 => 0xe3, // left Windows key
        126 => 0xe7, // right Windows key
        127 => 0x65, // menu
        _ => 0,
    }
}

/// Scan codes without 0xe0 before them.
static SET1: [u8; 0x59] = [
    0, 0x29, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2d, 0x2e, 0x2a, 0x2b, // 0x00
    0x14, 0x1a, 0x08, 0x15, 0x17, 0x1c, 0x18, 0x0c, 0x12, 0x13, 0x2f, 0x30, 0x28, 0xe0, 0x04, 0x16, // 0x10
    0x07, 0x09, 0x0a, 0x0b, 0x0d, 0x0e, 0x0f, 0x33, 0x34, 0x35, 0xe1, 0x31, 0x1d, 0x1b, 0x06, 0x19, // 0x20
    0x05, 0x11, 0x10, 0x36, 0x37, 0x38, 0xe5, 0x55, 0xe2, 0x2c, 0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, // 0x30
    0x3f, 0x40, 0x41, 0x42, 0x43, 0x53, 0x47, 0x5f, 0x60, 0x61, 0x56, 0x5c, 0x5d, 0x5e, 0x57, 0x59, // 0x40
    0x5a, 0x5b, 0x62, 0x63, 0, 0, 0x64, 0x44, 0x45, // 0x50
];
