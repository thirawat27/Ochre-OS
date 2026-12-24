//! The window of a program that draws (`SCREEN`, `_NEWIMAGE`): a picture below a title bar. The
//! title bar is drawn here, where the window server expects its buttons.

use std::collections::HashMap;

use abi::win::{RESIZABLE, TITLE_H};
use abi::{Rect, config, cursor, drag, ev, key, mods, win, wm};
use gfx::{Canvas, color};
use qb_runtime::keymap::{Key, KeyInput};
use qb_runtime::window::{Cmd, Event, Host, Options, cursor as shape};
use rt::win::RawWindow;
use text::{FontData, FontSet, Style};

/// Between two buttons of the title bar.
const APART: i32 = 32;
/// Wakes the loop for the program.
const WAKE_TIMER: u32 = 0x5142;

/// The window system, if there is a desktop.
pub fn host() -> Option<Box<dyn Host>> {
    let s = rt::win::screen_info();
    (s.width > 0 && s.height > 0).then(|| Box::new(Screen::default()) as Box<dyn Host>)
}

struct Shown {
    raw: RawWindow,
    title: String,
    w: i32,
    h: i32,
    resizable: bool,
    focused: bool,
    maximized: bool,
    /// The button under the pointer, from the end.
    under: Option<i32>,
}

#[derive(Default)]
struct Screen {
    window: Option<Shown>,
    fonts: Option<FontSet>,
    /// The keys that are down, and what they were then: a character belongs to the press only.
    held: HashMap<u32, Key>,
}

/// The dark or light colors of the system.
fn theme() -> gfx::Theme {
    gfx::theme_from_config(rt::config_get(config::THEME))
}

fn fonts() -> FontSet {
    fn file(name: &str) -> &'static [u8] {
        rt::shm::file(&format!("/sys/fonts/{name}")).unwrap_or_default()
    }
    FontSet::new(&FontData {
        regular: file("NotoSans-Regular.ttf"),
        bold: file("NotoSans-Bold.ttf"),
        mono: file("NotoSansMono-Regular.ttf"),
        thai: file("NotoSansThai-Regular.ttf"),
        thai_bold: file("NotoSansThai-Bold.ttf"),
        cjk: Some(|| file("NotoSansCJK-Regular.otf")),
    })
}

impl Shown {
    fn canvas(&mut self) -> Canvas<'_> {
        let (stride, rows) = (self.raw.stride as i32, self.h + TITLE_H);
        // SAFETY: the server gave the window this buffer, which has room for the largest size.
        let px = unsafe { std::slice::from_raw_parts_mut(self.raw.buf, stride as usize * rows as usize) };
        Canvas::new(px, self.w, rows, stride)
    }

    fn buttons(&self) -> i32 {
        if self.resizable { 3 } else { 2 }
    }

    /// Where the middle of button `i` is, counted from the end of the bar.
    fn middle(&self, i: i32) -> i32 {
        let away = TITLE_H / 2 + i * APART;
        if rt::config_get(config::BUTTONS_LEFT) == 1 { away } else { self.w - away }
    }

    fn draw_bar(&mut self, fonts: &mut FontSet) {
        let theme = theme();
        let left = rt::config_get(config::BUTTONS_LEFT) == 1;
        let ink = if self.focused { theme.text } else { theme.text2 };
        let (w, count, under, resizable) = (self.w, self.buttons(), self.under, self.resizable);
        let middles: Vec<i32> = (0..count).map(|i| self.middle(i)).collect();
        let title = self.title.clone();
        let mut c = self.canvas();
        c.set_rect(Rect::new(0, 0, w, TITLE_H), theme.bg);
        let y = TITLE_H / 2;
        for (i, &x) in middles.iter().enumerate() {
            // Close, maximize if there is one, minimize.
            let kind = if resizable || i == 0 { i } else { 2 };
            let on = under == Some(i as i32);
            let ink = if on && kind == 0 { color::hex(0xffffff) } else { ink };
            if on {
                c.round_rect(Rect::new(x - 14, y - 14, 28, 28), 8, if kind == 0 { color::hex(0xc42b1c) } else { theme.surface_hover });
            }
            match kind {
                0 => {
                    c.line(x - 5, y - 5, x + 5, y + 5, ink, 1);
                    c.line(x - 5, y + 5, x + 5, y - 5, ink, 1);
                }
                1 => c.round_rect_outline(Rect::new(x - 5, y - 5, 11, 11), 2, ink),
                _ => c.hline(x - 5, y, 11, ink),
            }
        }
        let taken = TITLE_H / 2 + count * APART;
        let (from, end) = if left { (taken, w - 14) } else { (14, w - taken) };
        c.set_clip(Rect::new(from, 0, (end - from).max(0), TITLE_H));
        let (_, _, high) = fonts.line_metrics(13.0);
        fonts.draw(&mut c, from, (TITLE_H - high) / 2, &title, 13.0, Style::Bold, ink);
        rt::win::present(self.raw.id, Rect::new(0, 0, w, TITLE_H));
    }
}

impl Screen {
    fn bar(&mut self) {
        if let Some(w) = &mut self.window {
            w.draw_bar(self.fonts.get_or_insert_with(fonts));
        }
    }

    fn event(&mut self, e: &abi::Event, out: &mut Vec<Event>) {
        if e.kind == ev::SETTINGS_CHANGED {
            self.bar();
            return;
        }
        let Some(w) = self.window.as_mut().filter(|w| w.raw.id == e.window) else { return };
        match e.kind {
            ev::FOCUS | ev::BLUR => {
                w.focused = e.kind == ev::FOCUS;
                if !w.focused {
                    // Nobody tells when they are let go.
                    let up = |k| Event::Key(KeyInput { pressed: false, repeat: false, key: k, shift: false, ctrl: false, alt: false });
                    out.extend(self.held.drain().map(|(_, k)| up(k)));
                }
                out.push(Event::Focus(e.kind == ev::FOCUS));
                self.bar();
            }
            ev::RESIZE => {
                (w.w, w.h) = (e.x, e.y);
                let s = rt::win::screen_info();
                w.maximized = w.resizable && w.w >= s.width as i32;
                out.push(Event::Resize { width: w.w, height: w.h, maximized: w.maximized });
                self.bar();
            }
            ev::MINIMIZE => out.push(Event::Minimized(e.x == 1)),
            ev::MOUSE_MOVE | ev::MOUSE_LEAVE => {
                let in_bar = e.kind == ev::MOUSE_MOVE && e.y < 0;
                let under = (0..w.buttons()).find(|&i| in_bar && (e.x - w.middle(i)).abs() < APART / 2);
                if std::mem::replace(&mut w.under, under) != under {
                    self.bar();
                }
                if e.kind == ev::MOUSE_MOVE && !in_bar {
                    out.push(Event::Move(e.x, e.y));
                }
            }
            ev::MOUSE_DOWN if e.y < 0 => {}
            ev::MOUSE_DOWN | ev::MOUSE_UP => {
                let button = match e.code {
                    abi::button::LEFT => 0,
                    abi::button::MIDDLE => 1,
                    _ => 2,
                };
                out.push(Event::Button { button, down: e.kind == ev::MOUSE_DOWN, x: e.x, y: e.y });
            }
            // The system counts towards the user.
            ev::WHEEL => out.push(Event::Wheel { notches: -(e.code as i32), x: e.x, y: e.y }),
            ev::KEY_DOWN | ev::KEY_UP => out.extend(self.key(e).map(Event::Key)),
            ev::DRAG_OVER => rt::win::drag_answer(e.window, if e.code == drag::FILES { drag::COPY } else { drag::NOTHING }),
            ev::DROP => {
                rt::win::drag_answer(e.window, drag::COPY);
                let files = rt::win::drag_take(e.window).unwrap_or_default();
                out.extend(files.lines().map(|f| Event::Drop(f.into())));
            }
            ev::CLOSE => out.push(Event::Close),
            _ => {}
        }
    }

    fn key(&mut self, e: &abi::Event) -> Option<KeyInput> {
        let pressed = e.kind == ev::KEY_DOWN;
        let (key, repeat) = if pressed {
            let k = key_of(e.code, char::from_u32(e.ch))?;
            (k, self.held.insert(e.code, k).is_some())
        } else {
            (self.held.remove(&e.code).or_else(|| key_of(e.code, char::from_u32(e.ch)))?, false)
        };
        let has = |m: u16| e.mods & m != 0;
        Some(KeyInput { pressed, repeat, key, shift: has(mods::SHIFT), ctrl: has(mods::CTRL), alt: has(mods::ALT) })
    }
}

/// A key of the system as QBNex knows it. `ch`: what it types.
fn key_of(code: u32, ch: Option<char>) -> Option<Key> {
    Some(match code {
        key::F1..=key::F12 => Key::F((code - key::F1 + 1) as u8),
        key::PAGEUP => Key::PageUp,
        key::PAGEDOWN => Key::PageDown,
        key::HOME => Key::Home,
        key::END => Key::End,
        key::LEFT => Key::Left,
        key::UP => Key::Up,
        key::RIGHT => Key::Right,
        key::DOWN => Key::Down,
        key::INSERT => Key::Insert,
        key::DELETE => Key::Delete,
        key::LCTRL => Key::LCtrl,
        key::RCTRL => Key::RCtrl,
        key::LSHIFT => Key::LShift,
        key::RSHIFT => Key::RShift,
        key::LALT => Key::LAlt,
        key::RALT => Key::RAlt,
        key::PAUSE => Key::Pause,
        key::ENTER | key::KP_ENTER => Key::Enter,
        key::ESCAPE => Key::Escape,
        key::TAB => Key::Tab,
        key::BACKSPACE => Key::Backspace,
        // Virtual key codes, as QBNex counts these.
        key::CAPSLOCK => Key::Other(0x14),
        key::NUMLOCK => Key::Other(0x90),
        key::SCROLLLOCK => Key::Other(0x91),
        key::LGUI => Key::Other(0x5B),
        key::RGUI => Key::Other(0x5C),
        key::MENU => Key::Other(0x5D),
        // With Ctrl a key types nothing, but it is still a letter.
        _ => Key::Char(ch.filter(|c| !c.is_control()).or_else(|| plain(code))?),
    })
}

/// The character of a key without Shift on an English keyboard.
fn plain(code: u32) -> Option<char> {
    Some(match code {
        key::A..=key::Z => (b'a' + (code - key::A) as u8) as char,
        key::N1..key::N0 => (b'1' + (code - key::N1) as u8) as char,
        key::N0 | key::KP_0 => '0',
        key::KP_1..key::KP_0 => (b'1' + (code - key::KP_1) as u8) as char,
        key::SPACE => ' ',
        key::MINUS | key::KP_MINUS => '-',
        key::EQUAL => '=',
        key::LBRACKET => '[',
        key::RBRACKET => ']',
        key::BACKSLASH => '\\',
        key::SEMICOLON => ';',
        key::APOSTROPHE => '\'',
        key::GRAVE => '`',
        key::COMMA => ',',
        key::DOT | key::KP_DOT => '.',
        key::SLASH | key::KP_SLASH => '/',
        key::KP_STAR => '*',
        key::KP_PLUS => '+',
        _ => return None,
    })
}

impl Host for Screen {
    fn waker(&self) -> Box<dyn Fn() + Send + Sync> {
        Box::new(|| rt::win::timer_set(WAKE_TIMER, 1))
    }

    fn desktop(&self) -> (i32, i32) {
        let s = rt::win::screen_info();
        (s.width as i32, s.height as i32)
    }

    fn open(&mut self, o: &Options) -> Option<(i32, i32)> {
        let (x, y) = o.position.unwrap_or((0, 0));
        // It can always be resized: a program without `$RESIZE:ON` has its picture scaled.
        let flags = RESIZABLE | if o.position.is_none() { win::CENTER } else { 0 };
        let raw = rt::win::create(&o.title, x, y, o.width.max(1) as u32, o.height.max(1) as u32, flags).ok()?;
        let (w, h) = (raw.width as i32, raw.height as i32);
        let mut new = Shown { raw, title: o.title.clone(), w, h, resizable: true, focused: true, maximized: false, under: None };
        new.canvas().set_rect(Rect::new(0, 0, w, h + TITLE_H), color::hex(0));
        rt::win::present(new.raw.id, Rect::new(0, 0, w, h + TITLE_H));
        let id = new.raw.id;
        self.window = Some(new);
        self.bar();
        if o.fullscreen {
            _ = rt::win::wm_config(wm::TOGGLE_MAXIMIZED, id as usize);
        }
        Some((w, h))
    }

    fn apply(&mut self, command: Cmd) {
        let Some(w) = &mut self.window else { return };
        let id = w.raw.id;
        match command {
            Cmd::Title(t) => {
                rt::win::set_title(id, &t);
                w.title = t;
                self.bar();
            }
            Cmd::Size(width, height) if (width, height) != (w.w, w.h) => _ = rt::win::resize(id, width as u32, height as u32),
            Cmd::Fullscreen(on) if on != w.maximized => _ = rt::win::wm_config(wm::TOGGLE_MAXIMIZED, id as usize),
            Cmd::Position(x, y) => rt::win::move_to(id, x, y),
            Cmd::Visible(on) => _ = rt::win::wm_config(if on { wm::ACTIVATE } else { wm::MINIMIZE }, id as usize),
            Cmd::Minimize => _ = rt::win::wm_config(wm::MINIMIZE, id as usize),
            Cmd::Cursor(c) => rt::win::set_cursor(
                id,
                match c {
                    shape::LINK => cursor::HAND,
                    shape::TEXT => cursor::TEXT,
                    shape::VERTICAL => cursor::RESIZE_NS,
                    shape::HORIZONTAL => cursor::RESIZE_EW,
                    shape::TOPLEFT_BOTTOMRIGHT => cursor::RESIZE_NWSE,
                    shape::TOPRIGHT_BOTTOMLEFT => cursor::RESIZE_NESW,
                    shape::WAIT => cursor::BUSY,
                    shape::MOVE => cursor::MOVE,
                    _ => cursor::ARROW,
                },
            ),
            // The pointer belongs to the user, and icons to apps.
            _ => {}
        }
    }

    fn draw(&mut self, pixels: &[u32], width: i32, height: i32) {
        let Some(w) = self.window.as_mut().filter(|w| (w.w, w.h) == (width, height)) else { return };
        let stride = w.raw.stride as usize;
        // SAFETY: as in `Shown::canvas`; the picture is below the title bar.
        let to = unsafe { std::slice::from_raw_parts_mut(w.raw.buf.add(stride * TITLE_H as usize), stride * height as usize) };
        for (to, from) in to.chunks_exact_mut(stride).zip(pixels.chunks_exact(width as usize)) {
            to.iter_mut().zip(from).for_each(|(d, &s)| *d = color::hex(s & 0xff_ffff));
        }
        rt::win::present(w.raw.id, Rect::new(0, TITLE_H, width, height));
    }

    fn wait(&mut self, events: &mut Vec<Event>) {
        let mut wait = None;
        while let Some(e) = rt::win::event_wait(wait) {
            wait = Some(0);
            if e.kind == ev::TIMER && e.code == WAKE_TIMER {
                rt::win::timer_set(WAKE_TIMER, 0);
            } else {
                self.event(&e, events);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_type_and_are_let_go() {
        let mut s = Screen::default();
        let mut key = |kind, code, ch: char, mods| s.key(&abi::Event { kind, mods, window: 1, x: 0, y: 0, code, ch: ch as u32 }).unwrap();
        let k = key(ev::KEY_DOWN, key::A, 'ฟ', mods::THAI);
        assert_eq!((k.key, k.pressed, k.repeat), (Key::Char('ฟ'), true, false));
        assert!(key(ev::KEY_DOWN, key::A, 'ฟ', 0).repeat);
        // The release says no character.
        assert_eq!(key(ev::KEY_UP, key::A, '\0', 0).key, Key::Char('ฟ'));
        let k = key(ev::KEY_DOWN, key::letter(b'c'), '\u{3}', mods::CTRL);
        assert_eq!((k.key, k.ctrl), (Key::Char('c'), true));
        assert_eq!(key(ev::KEY_DOWN, key::f(12), '\0', 0).key, Key::F(12));
        assert_eq!([plain(key::N0), plain(key::KP_1 + 4), plain(0xff)], [Some('0'), Some('5'), None]);
    }
}
