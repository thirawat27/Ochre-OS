//! On-Screen Keyboard: types into the window that has the focus, in English and in Thai, for a
//! mouse, a pen or a touch screen. Its own window never takes the focus.
//!
//! `keys --type TEXT` types a text and ends, `\n` in it is the Enter key.

mod layout;

use std::time::Duration;

use abi::{err, key, mods, win};
use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{icons, is_thai};

use layout::{COLUMNS, KEYS, Key, ROWS, place_of};

/// Around the keys, between them, and the line above them.
const EDGE: f32 = 10.0;
const GAP: f32 = 5.0;
const LINE: f32 = 24.0;
/// The usual size of a key with its gap.
const WIDE: f32 = 58.0;
const HIGH: f32 = 50.0;
/// A key that stays down is pressed again after the first time, and then again and again.
const FIRST: f64 = 0.45;
const NEXT: f64 = 0.05;

/// A key such as Shift.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Held {
    #[default]
    No,
    /// For the next key.
    Once,
    /// Until it is pressed again.
    Locked,
}

impl Held {
    fn press(&mut self) {
        *self = match self {
            Held::No => Held::Once,
            Held::Once => Held::Locked,
            Held::Locked => Held::No,
        };
    }

    fn is_on(self) -> bool {
        self != Held::No
    }

    fn done(&mut self) {
        if *self == Held::Once {
            *self = Held::No;
        }
    }
}

#[derive(Default)]
struct Keyboard {
    thai: bool,
    caps: bool,
    shift: Held,
    ctrl: Held,
    alt: Held,
    /// The key that is down, and when it counts again.
    down: Option<(u32, f64)>,
    wrong: Option<&'static str>,
}

/// What goes to the system: the place of the key, the character, and what is held.
type Press = (u32, Option<char>, u16);

impl Keyboard {
    /// What a character key types now.
    fn char_of(&self, english: [char; 2], thai: [char; 2]) -> char {
        let shift = self.shift.is_on();
        if self.thai {
            return thai[usize::from(shift)];
        }
        english[usize::from(shift != (self.caps && english[0].is_ascii_alphabetic()))]
    }

    /// Presses a key. What is to be typed, if it types.
    fn press(&mut self, k: Key) -> Option<Press> {
        let (code, c) = match k {
            Key::Char(code, english, thai) => (code, Some(self.char_of(english, thai))),
            Key::Does(code, c) => (code, Some(c).filter(|c| *c != '\0')),
            Key::Shift => {
                self.shift.press();
                return None;
            }
            Key::Ctrl => {
                self.ctrl.press();
                return None;
            }
            Key::Alt => {
                self.alt.press();
                return None;
            }
            Key::Caps => {
                self.caps = !self.caps;
                return None;
            }
            Key::Language => {
                self.thai = !self.thai;
                return None;
            }
        };
        let held = [(self.shift, mods::SHIFT), (self.ctrl, mods::CTRL), (self.alt, mods::ALT)];
        let held = held.into_iter().filter(|h| h.0.is_on()).fold(0, |all, h| all | h.1);
        [&mut self.shift, &mut self.ctrl, &mut self.alt].into_iter().for_each(Held::done);
        Some((code, c, held))
    }

    fn is_on(&self, k: Key) -> bool {
        match k {
            Key::Shift => self.shift.is_on(),
            Key::Ctrl => self.ctrl.is_on(),
            Key::Alt => self.alt.is_on(),
            Key::Caps => self.caps,
            _ => false,
        }
    }

    fn send(&mut self, (code, c, held): Press) {
        self.wrong = rt::win::press_key(code, c, held).err().map(why);
    }

    fn key(&mut self, ui: &mut Ui, place: Rect, k: Key, at: (usize, usize)) {
        let id = ui.id().with(("key", at));
        let r = ui.interact(id, place, Sense::Press);
        let now = ui.ctx.time();
        if r.pressed {
            if let Some(p) = self.press(k) {
                self.down = Some((p.0, now + FIRST));
                self.send(p);
            }
        } else if r.held
            && let Key::Char(code, ..) | Key::Does(code, _) = k
            && let Some((_, next)) = self.down.filter(|d| d.0 == code)
        {
            if now >= next {
                self.down = Some((code, now + NEXT));
                if let Some(p) = self.press(k) {
                    self.send(p);
                }
            }
            ui.ctx.request_repaint_after(Duration::from_secs_f64(NEXT));
        }
        self.draw(ui, place, k, &r);
    }

    fn draw(&self, ui: &mut Ui, place: Rect, k: Key, r: &Response) {
        let on = self.is_on(k);
        let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
        let theme = &ui.ctx.theme;
        let (accent, on_accent) = (theme.accent, Color::WHITE);
        let corners = theme.corners(8.0, place.size());
        let is_char = matches!(k, Key::Char(..) | Key::Does(key::SPACE, _));
        let fill = match (on, r.held) {
            (true, _) => accent,
            (_, true) => accent.alpha(0.35),
            _ => ui.surface.fill(),
        };
        let edge = ui.surface.separator();
        ui.painter().fill(place, corners, fill);
        if is_char || r.hovered {
            ui.painter().stroke(place, corners, 1.0, if r.hovered { accent.alpha(0.6) } else { edge });
        }
        let color = if on { on_accent } else { ink };
        let side = 0.36 * place.height();
        let icon = match k {
            Key::Does(key::BACKSPACE, _) => Some(icons::BACKSPACE),
            Key::Does(key::ENTER, _) => Some(icons::ENTER),
            Key::Does(key::UP, _) => Some(icons::ARROW_UP),
            Key::Does(key::DOWN, _) => Some(icons::ARROW_DOWN),
            Key::Does(key::LEFT, _) => Some(icons::ARROW_LEFT),
            Key::Does(key::RIGHT, _) => Some(icons::ARROW_RIGHT),
            _ => None,
        };
        if let Some(icon) = icon {
            ui.painter().icon(place.center(), 1.3 * side, icon, color);
        }
        let name = name_of(k, self.thai);
        if let Key::Char(_, english, thai) = k {
            let own = if self.thai { thai } else { english };
            let shown = self.char_of(english, thai);
            text(ui, place, &alone(shown), 1.15 * side, Weight::Medium, color);
            // The other character of the key, small in the corner. A letter is only larger there.
            if !own[0].is_ascii_alphabetic() {
                let other = own[usize::from(own[0] == shown)];
                let corner = rect(place.max.x - 0.5 * place.height(), place.min.y + 1.0, 0.46 * place.height(), 0.4 * place.height());
                text(ui, corner, &alone(other), 0.62 * side, Weight::Regular, faint);
            }
        } else if icon.is_none() {
            text(ui, place, &name, 0.78 * side, Weight::Medium, color);
        }
        // The dot tells what stays on until it is pressed again.
        let locked = match k {
            Key::Shift => self.shift,
            Key::Ctrl => self.ctrl,
            Key::Alt => self.alt,
            _ => Held::No,
        };
        if locked == Held::Locked {
            let dot = Rect::from_center_size(vec2(place.max.x - 9.0, place.min.y + 9.0), Vec2::splat(5.0));
            ui.painter().fill(dot, 2.5, on_accent);
        }
        let id = r.id;
        ui.describe(|| AccessNode::new(id, Role::Button, place, name));
    }

    /// What the line above the keys says.
    fn line(&self, ui: &mut Ui, place: Rect) {
        let words = self.wrong.unwrap_or("Types into the window in front. Press Shift twice to keep it on.");
        let color = if self.wrong.is_some() { ui.ctx.theme.warning } else { ui.surface.secondary() };
        let size = 0.9 * ui.ctx.theme.body_size;
        let l = ui.layout_text(tr(words), &TextStyle::new(size), None);
        let fits = (place.width() / l.size.x.max(1.0)).min(1.0);
        text(ui, place, tr(words), (size * fits).floor(), Weight::Regular, color);
    }

    fn show(&mut self, ui: &mut Ui) {
        let all = ui.available().shrink(EDGE);
        self.line(ui, rect(all.min.x, all.min.y - 4.0, all.width(), LINE));
        let top = all.min.y + LINE;
        let (wide, high) = ((all.width() + GAP) / COLUMNS, (all.max.y - top + GAP) / ROWS as f32);
        for (y, row) in KEYS.iter().enumerate() {
            let mut from = 0.0;
            for (x, (k, width)) in row.iter().enumerate() {
                let (a, b) = ((from * wide).round(), ((from + width) * wide).round());
                let (c, d) = ((y as f32 * high).round(), ((y + 1) as f32 * high).round());
                from += width;
                self.key(ui, rect(all.min.x + a, top + c, b - a - GAP, d - c - GAP), *k, (y, x));
            }
        }
        if !ui.ctx.input.down {
            self.down = None;
        }
    }
}

fn text(ui: &mut Ui, place: Rect, s: &str, size: f32, weight: Weight, color: Color) {
    let l = ui.layout_text(s, &TextStyle::new(size).weight(weight), None);
    ui.painter().text_centered(place, &l, color, 1.0);
}

/// Vowels and tones that stand above or below a letter get a circle in its place.
fn alone(c: char) -> String {
    if matches!(c, 'ั' | 'ิ'..='ฺ' | '็'..='๎') { format!("\u{25cc}{c}") } else { c.into() }
}

fn name_of(k: Key, thai: bool) -> String {
    let name = match k {
        Key::Char(_, e, t) => return if thai { t[0] } else { e[0] }.into(),
        Key::Shift => "Shift",
        Key::Caps => "Caps",
        Key::Ctrl => "Ctrl",
        Key::Alt => "Alt",
        // It says what is on now.
        Key::Language => return if thai { "ไทย" } else { "English" }.into(),
        Key::Does(code, _) => match code {
            key::BACKSPACE => "Backspace",
            key::TAB => "Tab",
            key::ENTER => "Enter",
            key::SPACE => "Space",
            key::ESCAPE => "Esc",
            key::DELETE => "Del",
            key::UP => "Up",
            key::DOWN => "Down",
            key::LEFT => "Left",
            _ => "Right",
        },
    };
    tr(name).into()
}

fn why(e: isize) -> &'static str {
    match -e {
        err::EPERM => "The keyboard may not type there",
        err::EBUSY => "Answer the question on the screen first",
        err::ENOENT => "Click where you want to type first",
        _ => "Cannot type",
    }
}

/// `keys --type TEXT`.
fn type_text(s: &str) -> i32 {
    let s = s.replace("\\n", "\n");
    if let Some(c) = s.chars().find(|c| place_of(*c).is_none()) {
        eprintln!("keys: no key types {c:?}");
        return 1;
    }
    for (c, (code, shift)) in s.chars().filter_map(|c| Some((c, place_of(c)?))) {
        if let Err(e) = rt::win::press_key(code, Some(c), if shift { mods::SHIFT } else { 0 }) {
            eprintln!("keys: {}: {}", why(e), err::name(e));
            return 1;
        }
    }
    // Only how much: what somebody types is nothing for the log.
    rt::log(&format!("keys: typed {}", s.chars().count()));
    0
}

pub fn main() {
    let args = rt::args();
    match args.first().map(String::as_str) {
        None => {}
        Some("--type") if args.len() > 1 => std::process::exit(type_text(&args[1..].join(" "))),
        Some(_) => {
            eprintln!("usage: keys [--type TEXT]");
            std::process::exit(2);
        }
    }
    alovira::add_words(include_str!("th.txt"));
    let s = rt::win::screen_info();
    let (sw, sh) = (s.width as i32, s.height as i32);
    let w = ((COLUMNS * WIDE + 2.0 * EDGE) as i32).min(sw - 16);
    let h = ((ROWS as f32 * HIGH + LINE + 2.0 * EDGE) as i32).min(sh / 2);
    let bar = if rt::config_get(abi::config::BAR_TOP) == 1 { 0 } else { win::bar_height(rt::config_get(abi::config::BAR_SIZE)) };
    let mut keyboard = Keyboard { thai: is_thai(), ..Default::default() };
    rt::log(&format!("keys: {w} x {h}"));
    App::new("On-Screen Keyboard")
        .size(w as f32, h as f32)
        .position((sw - w) / 2, sh - bar - h - win::TITLE_H - 12)
        .fixed_size()
        .flags(win::TOPMOST | win::NO_FOCUS)
        .run(move |ui| keyboard.show(ui));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letter(c: u8) -> Key {
        KEYS.iter().copied().flatten().map(|k| k.0).find(|k| matches!(k, Key::Char(code, ..) if *code == key::letter(c))).unwrap()
    }

    #[test]
    fn letters() {
        let mut k = Keyboard::default();
        let a = letter(b'a');
        assert_eq!(k.press(a), Some((key::A, Some('a'), 0)));
        // Shift is for one key.
        assert_eq!(k.press(Key::Shift), None);
        assert_eq!(k.press(a), Some((key::A, Some('A'), mods::SHIFT)));
        assert_eq!(k.press(a), Some((key::A, Some('a'), 0)));
        // Pressed twice it stays.
        k.press(Key::Shift);
        k.press(Key::Shift);
        assert_eq!([k.press(a), k.press(a)], [Some((key::A, Some('A'), mods::SHIFT)); 2]);
        k.press(Key::Shift);
        assert_eq!(k.press(a), Some((key::A, Some('a'), 0)));
    }

    #[test]
    fn capitals_and_thai() {
        let mut k = Keyboard::default();
        k.press(Key::Caps);
        assert_eq!(k.press(letter(b'q')).unwrap().1, Some('Q'));
        let one = KEYS[0][1].0;
        assert_eq!(k.press(one).unwrap().1, Some('1'));
        k.press(Key::Shift);
        assert_eq!(k.press(letter(b'q')).unwrap().1, Some('q'));
        k.press(Key::Language);
        assert_eq!(k.press(letter(b'd')).unwrap().1, Some('ก'));
        k.press(Key::Shift);
        assert_eq!(k.press(letter(b'd')), Some((key::letter(b'd'), Some('ฏ'), mods::SHIFT)));
    }

    #[test]
    fn shortcuts_and_others() {
        let mut k = Keyboard::default();
        k.press(Key::Ctrl);
        k.press(Key::Alt);
        assert_eq!(k.press(letter(b'c')), Some((key::letter(b'c'), Some('c'), mods::CTRL | mods::ALT)));
        assert_eq!(k.press(Key::Does(key::UP, '\0')), Some((key::UP, None, 0)));
        assert_eq!(k.press(Key::Does(key::ENTER, '\n')), Some((key::ENTER, Some('\n'), 0)));
    }

    #[test]
    fn marks_have_a_circle() {
        assert_eq!([alone('ก'), alone('่'), alone('ำ'), alone('A')], ["ก", "\u{25cc}่", "ำ", "A"]);
    }
}
