//! What the window server reports, in the words of Alovira.

use abi::{button, cursor, ev, key, mods};
use alovira_core::input::{Event, Input, Key, Modifiers};
use alovira_core::{Cursor, vec2};

/// Points that one step of a wheel scrolls, unless the user wants it otherwise.
const WHEEL_STEP: f32 = 56.0;

/// Turns the events of a window into input.
#[derive(Debug, Default)]
pub struct Translator {
    modifiers: Modifiers,
    /// How much farther than usual the wheel goes, in percent.
    pub faster: i64,
}

impl Translator {
    /// Hands the input that an event stands for to `push`. `scale` is the number of pixels per
    /// point. Returns whether the user wants to paste.
    pub fn translate(&mut self, e: &abi::Event, scale: f32, mut push: impl FnMut(Event)) -> bool {
        let at = vec2(e.x as f32, e.y as f32) / scale;
        let wheel = -(e.code as i32 as f32) * WHEEL_STEP * (100 + self.faster) as f32 / 100.0;
        if matches!(e.kind, ev::KEY_DOWN | ev::KEY_UP | ev::MOUSE_MOVE | ev::MOUSE_DOWN | ev::MOUSE_UP | ev::WHEEL | ev::HWHEEL | ev::DRAG_OVER | ev::DROP) {
            let held = |m: u16| e.mods & m != 0;
            let m = Modifiers { shift: held(mods::SHIFT), ctrl: held(mods::CTRL), alt: held(mods::ALT), command: held(mods::CTRL) };
            if m != self.modifiers {
                self.modifiers = m;
                push(Event::Modifiers(m));
            }
        }
        match e.kind {
            ev::MOUSE_MOVE => push(Event::PointerMoved(at)),
            ev::MOUSE_LEAVE => push(Event::PointerLeft),
            ev::MOUSE_DOWN | ev::MOUSE_UP => {
                push(Event::PointerMoved(at));
                match (e.code, e.kind) {
                    (button::LEFT, ev::MOUSE_DOWN) => push(Event::PointerDown),
                    (button::LEFT, _) => push(Event::PointerUp),
                    (button::RIGHT, ev::MOUSE_DOWN) => push(Event::SecondaryClick),
                    _ => {}
                }
            }
            // The system counts towards the user, Alovira away from them.
            ev::WHEEL => push(Event::Scroll(vec2(0.0, wheel))),
            ev::HWHEEL => push(Event::Scroll(vec2(wheel, 0.0))),
            ev::FOCUS => push(Event::Focus(true)),
            ev::BLUR => {
                self.modifiers = Modifiers::default();
                push(Event::Modifiers(self.modifiers));
                push(Event::Focus(false));
            }
            ev::KEY_DOWN => return self.key(e, push),
            _ => {}
        }
        false
    }

    fn key(&self, e: &abi::Event, mut push: impl FnMut(Event)) -> bool {
        let m = self.modifiers;
        let typed = char::from_u32(e.ch).filter(|c| !c.is_control());
        // Shortcuts go by the place of the key, which is the same on a Thai keyboard.
        let key = named(e.code).or_else(|| if m.command || m.alt { latin(e.code) } else { None });
        let key = key.or_else(|| typed.map(|c| Key::Char(c.to_ascii_lowercase()))).or_else(|| latin(e.code));
        if m.command && !m.alt && key == Some(Key::Char('v')) {
            return true;
        }
        if let Some(k) = key {
            push(Event::Key(k));
        }
        // The Windows key belongs to the system.
        let shortcut = m.command || m.alt || e.mods & mods::GUI != 0;
        if let Some(c) = typed.filter(|_| !shortcut) {
            push(Event::Text(c.into()));
        }
        false
    }
}

fn named(code: u32) -> Option<Key> {
    Some(match code {
        key::ENTER | key::KP_ENTER => Key::Enter,
        key::ESCAPE => Key::Escape,
        key::TAB => Key::Tab,
        key::SPACE => Key::Space,
        key::BACKSPACE => Key::Backspace,
        key::DELETE => Key::Delete,
        key::LEFT => Key::Left,
        key::RIGHT => Key::Right,
        key::UP => Key::Up,
        key::DOWN => Key::Down,
        key::HOME => Key::Home,
        key::END => Key::End,
        key::PAGEUP => Key::PageUp,
        key::PAGEDOWN => Key::PageDown,
        _ => return None,
    })
}

/// What the key at this place types on an American keyboard.
fn latin(code: u32) -> Option<Key> {
    let c = match code {
        key::A..=key::Z => b'a' + (code - key::A) as u8,
        key::N0 => b'0',
        key::N1..key::N0 => b'1' + (code - key::N1) as u8,
        key::MINUS | key::KP_MINUS => b'-',
        key::EQUAL => b'=',
        key::KP_PLUS => b'+',
        key::LBRACKET => b'[',
        key::RBRACKET => b']',
        key::BACKSLASH => b'\\',
        key::SEMICOLON => b';',
        key::APOSTROPHE => b'\'',
        key::GRAVE => b'`',
        key::COMMA => b',',
        key::DOT => b'.',
        key::SLASH => b'/',
        _ => return None,
    };
    Some(Key::Char(c.into()))
}

/// Splits what happened into frames. A frame only knows that a key was pressed and not how often,
/// so the second press of the same key belongs to the next one: otherwise a slow computer would
/// miss it. Letters are typed as text, unless they are shortcuts. The toolkit also puts off what
/// would lose its order in a frame. That has to be split here, too: what waits there meets the
/// press that was kept apart from it. `input` is what is held at the beginning.
pub fn frames(events: impl IntoIterator<Item = Event>, input: &Input) -> Vec<Vec<Event>> {
    let mut input = input.clone();
    input.begin_frame();
    let mut all = vec![Vec::new()];
    for e in events {
        let command = input.modifiers.command || input.modifiers.alt;
        let repeats = match &e {
            Event::Key(Key::Char(_)) if !command => false,
            Event::Key(k) => input.key(*k),
            _ => false,
        };
        if repeats || input.must_defer(&e) {
            all.push(Vec::new());
            input.begin_frame();
        }
        input.apply(&e, 0.0);
        if let Some(f) = all.last_mut() {
            f.push(e);
        }
    }
    all
}

/// The pointer of the system with this shape.
pub fn shape_of(c: Cursor) -> u32 {
    match c {
        Cursor::Arrow => cursor::ARROW,
        Cursor::Hand => cursor::HAND,
        Cursor::Grab => cursor::MOVE,
        Cursor::Text => cursor::TEXT,
        Cursor::ResizeHorizontal => cursor::RESIZE_EW,
        Cursor::ResizeVertical => cursor::RESIZE_NS,
        Cursor::ResizeDiagonal => cursor::RESIZE_NWSE,
        Cursor::ResizeAntiDiagonal => cursor::RESIZE_NESW,
        Cursor::Crosshair => cursor::ARROW,
        Cursor::Forbidden => cursor::NOT_ALLOWED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alovira_core::context::Viewport;
    use alovira_core::{Context, TextEngine};
    use alovira_widgets::TextField;

    fn all(events: &[abi::Event]) -> (Vec<Event>, bool) {
        let (mut t, mut out, mut paste) = (Translator::default(), Vec::new(), false);
        for e in events {
            paste |= t.translate(e, 1.0, |e| out.push(e));
        }
        (out, paste)
    }

    fn down(code: u32, ch: char, mods: u16) -> abi::Event {
        abi::Event { kind: ev::KEY_DOWN, code, ch: ch as u32, mods, ..Default::default() }
    }

    #[test]
    fn letters_are_a_key_and_text() {
        let (out, _) = all(&[down(key::A, 'A', mods::SHIFT)]);
        let shift = Modifiers { shift: true, ..Default::default() };
        assert_eq!(out, [Event::Modifiers(shift), Event::Key(Key::Char('a')), Event::Text("A".into())]);
    }

    #[test]
    fn thai_letters_are_typed_and_shortcuts_still_work() {
        let c = key::letter(b'c');
        assert_eq!(all(&[down(c, 'แ', mods::THAI)]).0, [Event::Key(Key::Char('แ')), Event::Text("แ".into())]);
        let (out, _) = all(&[down(c, 'แ', mods::THAI | mods::CTRL)]);
        assert_eq!(out[1..], [Event::Key(Key::Char('c'))], "nothing is typed");
        assert!(all(&[down(key::letter(b'v'), 'อ', mods::THAI | mods::CTRL)]).1, "it pastes");
    }

    #[test]
    fn keys_without_a_letter_type_nothing() {
        for (code, ch, key) in [(key::ENTER, '\n', Key::Enter), (key::BACKSPACE, '\u{8}', Key::Backspace), (key::UP, '\0', Key::Up), (key::TAB, '\t', Key::Tab)]
        {
            assert_eq!(all(&[down(code, ch, 0)]).0, [Event::Key(key)]);
        }
        assert_eq!(all(&[down(key::f(5), '\0', 0)]).0, [], "Alovira does not know it");
        assert_eq!(all(&[down(key::SPACE, ' ', 0)]).0, [Event::Key(Key::Space), Event::Text(" ".into())]);
    }

    #[test]
    fn the_wheel_turns_the_way_of_the_system() {
        let wheel = |steps: i32| abi::Event { kind: ev::WHEEL, code: steps as u32, ..Default::default() };
        assert_eq!(all(&[wheel(1)]).0, [Event::Scroll(vec2(0.0, -WHEEL_STEP))]);
        assert_eq!(all(&[wheel(-2)]).0, [Event::Scroll(vec2(0.0, 2.0 * WHEEL_STEP))]);
    }

    #[test]
    fn a_window_that_loses_the_focus_lets_go_of_the_keys() {
        let (out, _) = all(&[down(key::LSHIFT, '\0', mods::SHIFT), abi::Event { kind: ev::BLUR, ..Default::default() }]);
        assert_eq!(out[1..], [Event::Modifiers(Modifiers::default()), Event::Focus(false)]);
    }

    #[test]
    fn a_click_is_where_the_pointer_is() {
        let e = |kind, code| abi::Event { kind, code, x: 7, y: 9, ..Default::default() };
        let (out, _) = all(&[e(ev::MOUSE_DOWN, button::LEFT), e(ev::MOUSE_UP, button::LEFT), e(ev::MOUSE_DOWN, button::RIGHT), e(ev::MOUSE_UP, button::RIGHT)]);
        let at = Event::PointerMoved(vec2(7.0, 9.0));
        assert_eq!(out, [at.clone(), Event::PointerDown, at.clone(), Event::PointerUp, at.clone(), Event::SecondaryClick, at]);
    }

    #[test]
    fn a_key_that_is_pressed_twice_counts_twice() {
        let (down, up) = (Event::Key(Key::Down), Event::Key(Key::Up));
        let split = frames([down.clone(), down.clone(), up.clone(), down.clone()], &Input::default());
        assert_eq!(split, [vec![down.clone()], vec![down.clone(), up], vec![down]]);
        assert_eq!(frames([], &Input::default()), [vec![]], "there is always a frame");
    }

    #[test]
    fn typing_the_same_letter_twice_is_one_frame_but_shortcuts_are_not() {
        let z = Event::Key(Key::Char('z'));
        let typed = [z.clone(), Event::Text("z".into()), z.clone(), Event::Text("z".into())];
        assert_eq!(frames(typed, &Input::default()).len(), 1);
        let ctrl = Event::Modifiers(Modifiers { ctrl: true, command: true, ..Default::default() });
        let mut held = Input::default();
        held.apply(&ctrl, 0.0);
        assert_eq!(frames([z.clone(), z.clone()], &held).len(), 2);
        assert_eq!(frames([ctrl, z.clone(), z], &Input::default()).len(), 2);
    }

    #[test]
    fn no_press_is_lost_after_typing() {
        let (tab, text) = (Event::Key(Key::Tab), |t: &str| Event::Text(t.into()));
        let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../assets/fonts/NotoSans-Regular.ttf")).expect("the font");
        let mut ctx = Context::new(TextEngine::from_fonts([font]));
        let view = Viewport { size: vec2(300.0, 300.0), pixels_per_point: 1.0 };
        let mut fields = [const { String::new() }; 4];
        let mut run = |events: Vec<Event>| {
            for part in frames(events, &ctx.input) {
                ctx.run(view, 0.0, part, |ctx| {
                    alovira_widgets::run(ctx, |ui| {
                        for (i, f) in fields.iter_mut().enumerate() {
                            ui.add(TextField::new("", f).name(i.to_string()));
                        }
                    });
                });
            }
        };
        run(vec![]);
        run(vec![tab.clone(), text("a"), tab.clone(), tab.clone(), text("c"), tab, text("d")]);
        // Whatever still waits.
        run(vec![]);
        run(vec![]);
        assert_eq!(fields, ["a", "", "c", "d"]);
    }

    #[test]
    fn any_event_is_survived() {
        let mut t = Translator::default();
        for kind in 0..64 {
            for (code, ch) in [(0, 0), (u32::MAX, u32::MAX), (key::A, 0xd800), (0x7fff_ffff, 0x10ffff)] {
                t.translate(&abi::Event { kind, mods: u16::MAX, x: i32::MIN, y: i32::MAX, code, ch, ..Default::default() }, 1.0, |_| {});
            }
        }
    }
}
