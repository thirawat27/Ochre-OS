//! The window server with a system around it that only takes notes.

use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::string::ToString;
use alloc::vec;
use core::cell::{Cell, RefCell};

use abi::button::{LEFT, MIDDLE, RIGHT};
use abi::{config, cursor, drag, sys, wm as op};

use super::*;

const RED: Px = 0xffff_ffff_0000_0000;
const BLUE: Px = 0xffff_0000_0000_ffff;
const GROUND: u32 = 0x336699;

const DESKTOP: u32 = 10;
const ANN: u32 = 1;
const BOB: u32 = 2;

/// What the system knows and has heard.
struct State {
    now: Cell<u64>,
    settings: RefCell<[i64; config::COUNT]>,
    sent: RefCell<Vec<(u32, Event)>>,
    started: RefCell<Vec<String>>,
    asking: Cell<bool>,
    outputs: RefCell<Vec<(u32, (u32, u32))>>,
    screens_changed: Cell<bool>,
    input: RefCell<VecDeque<InputEvent>>,
    /// Passwords to check, and accounts to look at.
    passwords: RefCell<Vec<(u32, Vec<u8>)>>,
    looked_for: RefCell<Vec<u32>>,
    /// Pixels that windows may still have, and buffers that there are.
    room: Cell<usize>,
    buffers: Cell<usize>,
    /// What the screens show, and what was copied there since the last look.
    pictures: RefCell<Vec<(u32, Vec<Px>)>>,
    presented: RefCell<Vec<(u32, Rect)>>,
}

struct Fake(Rc<State>);

struct Memory(Vec<Px>);

impl Buffer for Memory {
    fn pixels(&self) -> &[Px] {
        &self.0
    }
}

impl Host for Fake {
    type Buffer = Memory;

    fn now(&self) -> u64 {
        self.0.now.get()
    }
    fn minute_of_day(&self) -> i64 {
        720
    }
    fn setting(&self, key: usize) -> i64 {
        self.0.settings.borrow()[key]
    }
    fn log(&self, _line: fmt::Arguments) {}
    fn read_file(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }
    fn has_memory(&self, _bytes: usize) -> bool {
        true
    }
    fn wake(&self) {}
    fn next_input(&mut self) -> Option<InputEvent> {
        self.0.input.borrow_mut().pop_front()
    }
    fn modifiers(&self) -> u16 {
        0
    }
    fn keyboard_layout(&self) -> u32 {
        0
    }
    fn send(&self, pid: u32, e: Event) {
        self.0.sent.borrow_mut().push((pid, e));
    }
    fn send_all(&self, e: Event) {
        self.send(0, e);
    }
    fn user_of(&self, pid: u32) -> Option<u32> {
        Some(1000 + pid)
    }
    fn start(&self, name: &str) {
        self.0.started.borrow_mut().push(name.to_string());
    }
    fn focused(&self, _pid: u32) {}
    fn is_asking(&self) -> bool {
        self.0.asking.get()
    }
    fn is_alone(&self) -> bool {
        false
    }
    fn look_for_password(&self, uid: u32) {
        self.0.looked_for.borrow_mut().push(uid);
    }
    fn check_password(&self, uid: u32, password: Vec<u8>) {
        self.0.passwords.borrow_mut().push((uid, password));
    }
    fn new_buffer(&mut self, _window: u32, _pid: u32, shape: Shape, plain: Px) -> Result<Memory, isize> {
        let n = (shape.stride * shape.rows) as usize;
        if n > self.0.room.get() {
            return Err(-err::ENOMEM);
        }
        self.0.buffers.update(|b| b + 1);
        Ok(Memory(vec![plain; n]))
    }
    fn grow_buffer(&mut self, _pid: u32, _buffer: &mut Memory, _shape: Shape) -> Result<(), isize> {
        Ok(())
    }
    fn free_buffer(&mut self, _pid: u32, _buffer: Memory) {
        self.0.buffers.update(|b| b - 1);
    }
    fn outputs(&self) -> Vec<(u32, (u32, u32))> {
        self.0.outputs.borrow().clone()
    }
    fn screens_changed(&self) -> bool {
        self.0.screens_changed.take()
    }
    fn look_again(&mut self) -> bool {
        true
    }
    fn is_fixed(&self) -> bool {
        true
    }
    fn set_mode(&mut self, output: u32, w: u32, h: u32) -> bool {
        self.0.outputs.borrow_mut().iter_mut().filter(|o| o.0 == output).for_each(|o| o.1 = (w, h));
        true
    }
    fn main_screen(&mut self, _w: u32, _h: u32) {}
    fn present(&mut self, output: u32, back: &[Px], stride: usize, r: Rect) {
        self.0.presented.borrow_mut().push((output, r));
        let mut all = self.0.pictures.borrow_mut();
        let i = all.iter().position(|p| p.0 == output).unwrap_or_else(|| {
            all.push((output, Vec::new()));
            all.len() - 1
        });
        let picture = &mut all[i].1;
        picture.resize(back.len(), 0);
        for y in r.y..r.bottom() {
            let row = y as usize * stride + r.x as usize..y as usize * stride + r.right() as usize;
            picture[row.clone()].copy_from_slice(&back[row]);
        }
    }
    fn flush(&mut self) {}
    fn set_cursor(&mut self, _img: &[u32], _hot: (u32, u32)) -> bool {
        false
    }
    fn move_cursor(&mut self, _output: u32, _x: i32, _y: i32) {}
}

struct Test {
    wm: Wm<Fake>,
    s: Rc<State>,
}

impl Test {
    /// Screens next to each other, without animations, round corners and shadows.
    fn new(sizes: &[(u32, u32)]) -> Test {
        let mut settings = [0; config::COUNT];
        for (key, value) in [
            (config::WALLPAPER, config::PLAIN),
            (config::GROUND, GROUND as i64),
            (config::MOUSE_SPEED, 5),
            (config::BAR_SIZE, 1),
            (config::BRIGHTNESS, 100),
            (config::SNAP, 1),
        ] {
            settings[key] = value;
        }
        let s = Rc::new(State {
            now: Cell::new(1_000_000_000),
            settings: RefCell::new(settings),
            sent: RefCell::default(),
            started: RefCell::default(),
            asking: Cell::new(false),
            outputs: RefCell::new((0..).zip(sizes.iter().copied()).collect()),
            screens_changed: Cell::new(false),
            input: RefCell::default(),
            passwords: RefCell::default(),
            looked_for: RefCell::default(),
            room: Cell::new(usize::MAX),
            buffers: Cell::new(0),
            pictures: RefCell::default(),
            presented: RefCell::default(),
        });
        let regular = include_bytes!("../../../../assets/fonts/NotoSans-Regular.ttf");
        let fonts = text::FontSet::new(&text::FontData { regular, bold: &[], mono: &[], thai: &[], thai_bold: &[], cjk: None });
        let mut wm = Wm::new(Fake(s.clone()), sizes[0], fonts);
        wm.start(None);
        let mut t = Test { wm, s };
        t.frame();
        t
    }

    fn one() -> Test {
        Test::new(&[(800, 600)])
    }

    fn set(&mut self, key: usize, value: i64) {
        self.s.settings.borrow_mut()[key] = value;
        self.wm.setting_changed(key as u32);
    }

    fn serve(&mut self, pid: u32, num: usize, args: &[i32], data: &[u8]) -> Result<Answer, isize> {
        let mut a = [0; 6];
        a.iter_mut().zip(args).for_each(|(to, v)| *to = *v as usize);
        self.wm.serve(&Request { num, pid, app: "test", a, data })
    }

    fn ask_with(&mut self, pid: u32, num: usize, args: &[i32], data: &[u8]) -> Result<isize, isize> {
        self.serve(pid, num, args, data).map(|a| match a {
            Answer::Value(v) => v,
            _ => panic!("another kind of answer"),
        })
    }

    fn ask(&mut self, pid: u32, num: usize, args: &[i32]) -> Result<isize, isize> {
        self.ask_with(pid, num, args, b"")
    }

    /// Opens a window that has drawn nothing yet. `r` is without the title bar.
    fn create(&mut self, pid: u32, r: Rect, flags: u32) -> Result<u32, isize> {
        self.ask_with(pid, sys::WIN_CREATE, &[r.x, r.y, r.w, r.h, flags as i32], b"title").map(|id| id as u32)
    }

    /// Fills a window with a color and shows it.
    fn draw(&mut self, id: u32, px: Px) {
        let w = self.wm.get_mut(id).unwrap();
        let pid = w.pid;
        w.buffer.0.fill(px);
        self.ask(pid, sys::WIN_PRESENT, &[id as i32, 0, 0, 9999, 9999]).unwrap();
    }

    fn open(&mut self, pid: u32, r: Rect, flags: u32) -> u32 {
        let id = self.create(pid, r, flags).unwrap();
        self.draw(id, if pid == BOB { BLUE } else { RED });
        id
    }

    fn open_desktop(&mut self) -> u32 {
        self.open(DESKTOP, Rect::default(), win::DESKTOP)
    }

    fn input(&mut self, e: InputEvent) {
        self.s.input.borrow_mut().push_back(e);
        self.wm.turn();
    }

    fn point(&mut self, x: i32, y: i32) {
        let all = screens::around(&self.wm.places);
        let part = |at: i32, size: i32| (at as u32 * 32767).div_ceil(size as u32 - 1);
        self.input(InputEvent::MouseAbs { x: part(x, all.w), y: part(y, all.h), wheel: 0 });
        assert_eq!((self.wm.cx, self.wm.cy), (x, y));
    }

    fn buttons(&mut self, buttons: u32) {
        self.input(InputEvent::Buttons { buttons });
    }

    fn click(&mut self, x: i32, y: i32) {
        self.point(x, y);
        self.buttons(LEFT);
        self.buttons(0);
        // So that two clicks are not a double click.
        self.wait(1000);
    }

    /// Presses at a place, goes to another one and lets go there.
    fn drag(&mut self, from: (i32, i32), to: (i32, i32)) {
        self.point(from.0, from.1);
        self.buttons(LEFT);
        self.point(to.0, to.1);
        self.buttons(0);
        self.wait(1000);
    }

    fn key(&mut self, code: u32, mods: u16) {
        for pressed in [true, false] {
            self.input(InputEvent::Key { code, pressed, mods, ch: 0 });
        }
    }

    fn wait(&mut self, ms: u64) {
        self.s.now.update(|t| t + ms * 1_000_000);
    }

    /// Lets the time of a picture pass.
    fn frame(&mut self) {
        self.wait(17);
        self.wm.turn();
    }

    fn command(&mut self, pid: u32, what: usize, id: u32) -> Result<isize, isize> {
        self.ask(pid, sys::WM_CONFIG, &[what as i32, id as i32, 0])
    }

    /// The events that a process got since the last look.
    fn events(&mut self, pid: u32) -> Vec<Event> {
        let mut all = self.s.sent.borrow_mut();
        let mine = all.iter().filter(|e| e.0 == pid).map(|e| e.1).collect();
        all.retain(|e| e.0 != pid);
        mine
    }

    fn kinds(&mut self, pid: u32) -> Vec<u16> {
        self.events(pid).iter().map(|e| e.kind).collect()
    }

    fn rect(&self, id: u32) -> Rect {
        self.wm.get(id).unwrap().rect
    }

    fn order(&self) -> Vec<u32> {
        self.wm.windows.iter().map(|w| w.id).collect()
    }

    /// The color on the screen of an output.
    fn color(&self, output: u32, x: i32, y: i32) -> Px {
        let stride = self.wm.screens.iter().find(|s| s.output == output).unwrap().rect.w;
        self.s.pictures.borrow().iter().find(|p| p.0 == output).unwrap().1[(y * stride + x) as usize]
    }

    fn presented(&mut self) -> Vec<(u32, Rect)> {
        self.s.presented.take()
    }

    fn is_locked(&self) -> bool {
        self.wm.lock.is_some()
    }
}

fn ground() -> Px {
    color::hex(GROUND) | color::OPAQUE
}

// ---- focus and layers

#[test]
fn a_new_window_has_the_keyboard_until_another_one_is_clicked() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(50, 50, 200, 200), 0);
    assert_eq!(t.wm.focus, Some(a));
    let b = t.open(BOB, Rect::new(400, 50, 200, 200), 0);
    assert_eq!(t.kinds(ANN), [ev::FOCUS, ev::BLUR]);
    t.kinds(BOB);
    t.key(key::A, 0);
    assert_eq!((t.kinds(ANN), t.kinds(BOB)), (vec![], vec![ev::KEY_DOWN, ev::KEY_UP]));
    t.click(100, 200);
    assert_eq!((t.wm.focus, t.order()), (Some(a), vec![b, a]));
    assert_eq!(t.kinds(ANN), [ev::MOUSE_MOVE, ev::FOCUS, ev::MOUSE_DOWN, ev::MOUSE_UP]);
    assert_eq!(t.kinds(BOB), [ev::BLUR]);
}

#[test]
fn the_keyboard_goes_to_the_next_window_when_one_closes_or_is_minimized() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(50, 50, 200, 200), 0);
    let b = t.open(BOB, Rect::new(400, 50, 200, 200), 0);
    let tip = t.open(BOB, Rect::new(10, 10, 50, 50), win::BORDERLESS | win::NO_FOCUS);
    assert_eq!(t.wm.focus, Some(b));
    t.command(BOB, op::MINIMIZE, b).unwrap();
    assert_eq!(t.wm.focus, Some(a));
    t.command(BOB, op::ACTIVATE, b).unwrap();
    assert_eq!((t.wm.focus, t.wm.get(b).unwrap().minimized), (Some(b), false));
    t.ask(BOB, sys::WIN_DESTROY, &[b as i32]).unwrap();
    assert_eq!(t.wm.focus, Some(a));
    t.wm.process_exited(ANN);
    assert_eq!((t.wm.focus, t.order()), (None, vec![tip]));
}

#[test]
fn a_program_types_into_the_window_in_front_but_not_into_questions() {
    let mut t = Test::one();
    assert_eq!(t.wm.typed_into(), Err(-err::ENOENT));
    let a = t.open(ANN, Rect::new(50, 50, 200, 200), 0);
    let keys = t.open(BOB, Rect::new(400, 50, 200, 200), win::TOPMOST | win::NO_FOCUS);
    // A click on the keyboard leaves the focus where it is.
    t.click(450, 200);
    t.command(BOB, op::ACTIVATE, keys).unwrap();
    assert_eq!((t.wm.focus, t.wm.typed_into()), (Some(a), Ok(ANN)));
    t.kinds(ANN);
    t.wm.press_key(key::TAB, 0, mods::ALT);
    assert_eq!((t.kinds(ANN), t.wm.focus), (vec![ev::KEY_DOWN, ev::KEY_UP], Some(a)));
    let (t, ..) = locked();
    assert_eq!(t.wm.typed_into(), Err(-err::EBUSY));
}

#[test]
fn windows_stay_in_their_layers() {
    let mut t = Test::one();
    let r = Rect::new(100, 100, 200, 200);
    let popup = t.open(DESKTOP, r, win::BORDERLESS | win::POPUP);
    let bar = t.open(DESKTOP, r, win::BORDERLESS | win::DOCK);
    let top = t.open(ANN, r, win::TOPMOST);
    let a = t.open(ANN, r, 0);
    let b = t.open(BOB, r, 0);
    let desktop = t.open_desktop();
    assert_eq!(t.order(), [desktop, a, b, bar, popup, top]);
    t.wm.raise(a);
    assert_eq!(t.order(), [desktop, b, a, bar, popup, top]);
    t.wm.lower(a);
    assert_eq!(t.order(), [desktop, a, b, bar, popup, top]);
    t.command(ANN, op::TOGGLE_ON_TOP, a).unwrap();
    assert_eq!(t.order(), [desktop, b, bar, popup, top, a]);
    // There is only one desktop.
    let other = t.open(BOB, r, win::DESKTOP);
    assert_eq!(t.wm.get(other).unwrap().flags & win::DESKTOP, 0);
    assert!(t.wm.check_desktop(DESKTOP).is_ok() && t.wm.check_desktop(BOB).is_err());
}

#[test]
fn a_popup_closes_when_something_else_is_clicked() {
    let mut t = Test::one();
    t.open(ANN, Rect::new(50, 50, 200, 200), 0);
    let menu = t.open(BOB, Rect::new(400, 300, 100, 100), win::BORDERLESS | win::POPUP);
    t.click(450, 350);
    assert!(!t.kinds(BOB).contains(&ev::CLOSE));
    t.click(100, 200);
    assert!(t.kinds(BOB).contains(&ev::CLOSE));
    assert!(t.wm.get(menu).unwrap().minimized);
}

#[test]
fn alt_and_tab_go_to_the_desktop() {
    let mut t = Test::one();
    t.open_desktop();
    t.open(ANN, Rect::new(50, 50, 200, 200), 0);
    t.events(DESKTOP);
    t.events(ANN);
    let press = |code, pressed| InputEvent::Key { code, pressed, mods: mods::ALT, ch: 0 };
    t.input(press(key::TAB, true));
    t.input(press(key::TAB, true));
    t.input(press(key::LALT, false));
    let codes: Vec<u32> = t.events(DESKTOP).iter().filter(|e| e.kind == ev::SWITCHER).map(|e| e.code).collect();
    assert_eq!((codes, t.kinds(ANN)), (vec![1, 1, 3], vec![]));
    t.key(key::PRINTSCREEN, 0);
    assert_eq!(t.s.started.take(), ["shot"]);
}

// ---- which window is under the pointer

#[test]
fn a_click_reaches_the_window_on_top_that_is_seen_there() {
    let mut t = Test::one();
    let r = Rect::new(100, 100, 200, 200);
    let a = t.open(ANN, r, 0);
    let b = t.create(BOB, r, 0).unwrap();
    // It has shown nothing yet.
    assert_eq!(t.wm.window_at(150, 200), Some(a));
    t.draw(b, BLUE);
    assert_eq!(t.wm.window_at(150, 200), Some(b));
    assert_eq!((t.wm.window_at(299, 343), t.wm.window_at(300, 200), t.wm.window_at(150, 344)), (Some(b), None, None));
    t.wm.minimize(b);
    assert_eq!(t.wm.window_at(150, 200), Some(a));
}

#[test]
fn a_click_goes_through_what_glass_leaves_empty() {
    let mut t = Test::one();
    let r = Rect::new(100, 100, 200, 200);
    let a = t.open(ANN, r, win::BORDERLESS);
    let sheet = t.open(BOB, r, win::BORDERLESS | win::GLASS);
    assert_eq!(t.ask(BOB, sys::WIN_GLASS, &[sheet as i32, 0, 0, 200, 100, 0]), Ok(0));
    t.draw(sheet, 0);
    assert_eq!((t.wm.window_at(150, 150), t.wm.window_at(150, 250)), (Some(sheet), Some(a)));
    // Something is drawn outside of the glass.
    t.wm.get_mut(sheet).unwrap().buffer.0[150 * 200 + 50] = BLUE;
    assert_eq!((t.wm.window_at(150, 250), t.wm.window_at(151, 250)), (Some(sheet), Some(a)));
}

#[test]
fn a_program_has_its_places_in_the_title_bar() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 300, 200), 0);
    let places: Vec<u8> = [40i32, 80].iter().flat_map(|v| v.to_ne_bytes()).collect();
    t.ask_with(ANN, sys::WIN_HEADER, &[a as i32], &places).unwrap();
    t.events(ANN);
    t.drag((150, 120), (250, 220));
    assert_eq!(t.rect(a).x, 100);
    let down = t.events(ANN).into_iter().find(|e| e.kind == ev::MOUSE_DOWN).unwrap();
    assert_eq!((down.x, down.y), (50, 20 - TITLE_H));
    t.drag((190, 120), (290, 220));
    assert_eq!((t.rect(a).x, t.rect(a).y), (200, 200));
}

#[test]
fn the_buttons_of_a_title_bar() {
    let mut t = Test::one();
    t.open_desktop();
    let a = t.open(ANN, Rect::new(100, 100, 300, 200), win::RESIZABLE);
    let small = t.rect(a);
    let at = |k: i32| (small.right() - TITLE_H / 2 - k * 32, small.y + 20);
    // Let go somewhere else, it does nothing.
    t.drag(at(0), (150, 250));
    assert!(!t.kinds(ANN).contains(&ev::CLOSE));
    t.click(at(0).0, at(0).1);
    assert!(t.kinds(ANN).contains(&ev::CLOSE));
    t.click(at(1).0, at(1).1);
    assert_eq!(t.rect(a), Rect::new(0, 0, 800, 600));
    t.command(ANN, op::TOGGLE_MAXIMIZED, a).unwrap();
    assert_eq!(t.rect(a), small);
    t.events(DESKTOP);
    t.point(150, 120);
    t.buttons(RIGHT);
    t.buttons(0);
    assert!(t.events(DESKTOP).iter().any(|e| e.kind == ev::WINDOW_MENU && e.code == a));
    t.click(at(2).0, at(2).1);
    assert!(t.wm.get(a).unwrap().minimized);
}

#[test]
fn a_middle_click_on_a_title_bar_sends_the_window_back() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), 0);
    let b = t.open(BOB, Rect::new(100, 100, 200, 200), 0);
    t.point(150, 120);
    t.buttons(MIDDLE);
    t.buttons(0);
    assert_eq!((t.order(), t.wm.focus), (vec![b, a], Some(a)));
}

// ---- dragging, snapping, sizing

#[test]
fn a_title_bar_moves_its_window() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), 0);
    t.events(ANN);
    t.drag((150, 120), (250, 320));
    assert_eq!(t.rect(a), Rect::new(200, 300, 200, 244));
    let heard = t.kinds(ANN);
    assert!(!heard.contains(&ev::MOUSE_DOWN) && !heard.contains(&ev::MOUSE_UP), "{heard:?}");
    // Some of it can always be taken hold of again.
    t.drag((250, 320), (799, 599));
    let r = t.rect(a);
    assert!(r.x < 800 && r.y < 600);
    t.wm.move_window(a, -5000, -5000);
    let r = t.rect(a);
    assert!(r.right() > 0 && r.y >= 0);
}

#[test]
fn a_window_glides_after_the_pointer_and_arrives() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), 0);
    t.set(config::EFFECTS, 1);
    t.frame();
    t.drag((150, 120), (350, 220));
    let way: Vec<i32> = (0..60)
        .map(|_| {
            t.frame();
            t.rect(a).x
        })
        .collect();
    assert!(way.is_sorted() && way[0] < 300, "{way:?}");
    assert_eq!((t.rect(a).x, t.rect(a).y), (300, 200));
    assert!(!t.wm.is_animating());
}

#[test]
fn a_window_dragged_to_an_edge_fills_half_of_the_screen() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 300, 200), win::RESIZABLE);
    let before = t.rect(a);
    t.drag((150, 120), (0, 300));
    assert_eq!(t.rect(a), Rect::new(0, 0, 400, 600));
    // Dragged away it has its size again.
    t.drag((150, 20), (400, 300));
    assert_eq!((t.rect(a).w, t.rect(a).h), (before.w, before.h));
    let r = t.rect(a);
    t.drag((r.x + 100, r.y + 20), (799, 300));
    assert_eq!(t.rect(a), Rect::new(400, 0, 400, 600));
    t.drag((500, 20), (300, 0));
    assert_eq!(t.rect(a), Rect::new(0, 0, 800, 600));
}

#[test]
fn snapping_leaves_room_for_the_bar_and_can_be_off() {
    let mut t = Test::one();
    t.open(DESKTOP, Rect::new(0, 544, 800, 56), win::BORDERLESS | win::DOCK | win::NO_FOCUS);
    let a = t.open(ANN, Rect::new(100, 100, 300, 200), win::RESIZABLE);
    t.key(key::LEFT, mods::GUI);
    assert_eq!(t.rect(a), Rect::new(0, 0, 400, 544));
    // The room changed: it still fills its half.
    t.set(config::BAR_SIZE, 2);
    assert_eq!(t.rect(a), Rect::new(0, 0, 400, 532));
    t.command(ANN, op::TOGGLE_MAXIMIZED, a).unwrap();
    let r = t.rect(a);
    t.set(config::SNAP, 0);
    t.drag((r.x + 50, r.y + 20), (0, 300));
    assert_eq!((t.rect(a).w, t.rect(a).h), (300, 244));
    // One that has a fixed size does not snap.
    t.set(config::SNAP, 1);
    let fixed = t.open(BOB, Rect::new(300, 100, 300, 200), 0);
    t.drag((350, 120), (0, 300));
    assert_eq!((t.rect(fixed).w, t.rect(fixed).h), (300, 244));
}

#[test]
fn nothing_snaps_between_two_screens() {
    let mut t = Test::new(&[(800, 600), (640, 480)]);
    let a = t.open(ANN, Rect::new(100, 100, 300, 200), win::RESIZABLE);
    t.drag((150, 120), (799, 300));
    assert_eq!((t.rect(a).w, t.rect(a).h), (300, 244));
    let r = t.rect(a);
    t.drag((r.x + 30, r.y + 20), (1439, 300));
    assert_eq!(t.rect(a), Rect::new(1120, 0, 320, 480));
}

#[test]
fn edges_size_a_window_and_the_other_sides_stay() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 300, 200), win::RESIZABLE);
    t.point(399, 250);
    assert_eq!(t.wm.shape, Edge(Edge::RIGHT).shape());
    t.events(ANN);
    t.drag((399, 250), (499, 250));
    assert_eq!(t.rect(a), Rect::new(100, 100, 400, 244));
    assert!(t.events(ANN).iter().any(|e| e.kind == ev::RESIZE && (e.x, e.y) == (400, 200)));
    // The left one, further than the smallest size allows.
    t.drag((100, 250), (490, 250));
    assert_eq!(t.rect(a), Rect::new(500 - MIN_W, 100, MIN_W, 244));
    // No band around a window with a fixed size.
    let b = t.open(BOB, Rect::new(550, 100, 200, 200), 0);
    t.drag((749, 250), (790, 250));
    assert_eq!(t.rect(b).w, 200);
}

#[test]
fn two_clicks_on_a_title_bar_fill_the_screen() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 300, 200), win::RESIZABLE);
    t.point(150, 120);
    for buttons in [LEFT, 0, LEFT, 0] {
        t.buttons(buttons);
    }
    assert_eq!(t.rect(a), Rect::new(0, 0, 800, 600));
}

// ---- the lock and questions

/// A desktop that shows a locked screen over Ann's window.
fn locked() -> (Test, u32, u32) {
    let mut t = Test::one();
    t.open_desktop();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), 0);
    t.key(key::A + 11, mods::GUI);
    assert!(t.is_locked());
    let lock = t.create(DESKTOP, Rect::default(), win::LOCK | win::BORDERLESS).unwrap();
    t.draw(lock, BLUE);
    t.events(ANN);
    t.events(DESKTOP);
    (t, a, lock)
}

#[test]
fn a_locked_screen_shows_and_reaches_only_the_lock_window() {
    let (mut t, a, lock) = locked();
    assert_eq!(t.s.looked_for.take(), [1000 + DESKTOP]);
    t.wm.lock_info(true);
    assert!(t.events(DESKTOP).iter().any(|e| e.kind == ev::LOCKED && (e.code, e.x) == (1, 1)));
    t.frame();
    assert_eq!(t.color(0, 150, 200), BLUE);
    t.click(150, 200);
    t.key(key::A, 0);
    t.key(key::PRINTSCREEN, 0);
    assert_eq!((t.wm.focus, t.kinds(ANN)), (Some(lock), vec![]));
    assert!(t.s.started.take().is_empty());
    t.wm.activate(a);
    assert_eq!(t.wm.focus, Some(lock));
    // The desktop has crashed: there is nothing to see, and nothing is reached.
    t.wm.process_exited(DESKTOP);
    t.frame();
    assert_ne!(t.color(0, 150, 200), RED);
    t.click(150, 200);
    t.key(key::A, 0);
    assert_eq!((t.is_locked(), t.kinds(ANN)), (true, vec![]));
    // The next one is told to show the lock again.
    t.open_desktop();
    assert_eq!(t.s.looked_for.take(), [1000 + DESKTOP]);
}

#[test]
fn only_the_right_password_unlocks() {
    let (mut t, a, lock) = locked();
    let unlock = |t: &mut Test, pid, password: &[u8]| t.ask_with(pid, sys::UNLOCK, &[], password);
    assert_eq!(unlock(&mut t, ANN, b"right"), Err(-err::EPERM));
    // An answer without a question is none.
    t.wm.password_checked(true);
    t.wm.turn();
    assert!(t.is_locked());
    assert_eq!(unlock(&mut t, DESKTOP, b"wrong"), Ok(0));
    assert_eq!(unlock(&mut t, DESKTOP, b"right"), Err(-err::EAGAIN));
    assert_eq!(t.s.passwords.take(), [(1000 + DESKTOP, b"wrong".to_vec())]);
    t.wm.password_checked(false);
    t.wm.turn();
    assert!(t.is_locked() && t.events(DESKTOP).iter().any(|e| e.kind == ev::LOCKED && e.code == 2));
    assert_eq!(unlock(&mut t, DESKTOP, b"right"), Ok(0));
    t.wm.password_checked(true);
    t.wm.turn();
    assert!(!t.is_locked() && t.events(DESKTOP).iter().any(|e| e.kind == ev::LOCKED && e.code == 0));
    assert_eq!(t.wm.focus, Some(a));
    t.ask(DESKTOP, sys::WIN_DESTROY, &[lock as i32]).unwrap();
    assert_eq!(unlock(&mut t, DESKTOP, b"right"), Err(-err::EINVAL));
}

#[test]
fn the_screen_locks_when_nobody_is_there() {
    let mut t = Test::one();
    t.open_desktop();
    t.set(config::LOCK_AFTER, 2);
    t.wait(119_000);
    t.wm.turn();
    assert!(!t.is_locked());
    t.point(5, 300);
    t.wait(119_000);
    t.wm.turn();
    assert!(!t.is_locked());
    t.wait(1_000);
    t.wm.turn();
    assert!(t.is_locked());
}

#[test]
fn lock_windows_and_questions_are_only_for_the_desktop() {
    let mut t = Test::one();
    t.open_desktop();
    for flags in [win::LOCK, win::ASK] {
        assert_eq!(t.create(DESKTOP, Rect::default(), flags), Err(-err::EPERM));
    }
    t.s.asking.set(true);
    t.wm.lock_screen();
    for flags in [win::LOCK, win::ASK] {
        assert_eq!(t.create(ANN, Rect::default(), flags), Err(-err::EPERM));
        assert!(t.create(DESKTOP, Rect::default(), flags | win::BORDERLESS).is_ok());
    }
}

#[test]
fn a_question_has_the_keys_and_the_mouse() {
    let mut t = Test::one();
    t.open_desktop();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), win::TOPMOST);
    t.point(150, 120);
    t.buttons(LEFT);
    t.s.asking.set(true);
    let ask = t.create(DESKTOP, Rect::default(), win::ASK | win::BORDERLESS).unwrap();
    t.draw(ask, BLUE);
    t.events(ANN);
    // The window that was being moved stays.
    t.point(300, 300);
    t.buttons(0);
    assert_eq!((t.rect(a).x, t.wm.window_at(150, 200)), (100, Some(ask)));
    // It hears only that the pointer is gone.
    t.click(150, 200);
    t.key(key::A, 0);
    t.key(key::TAB, mods::ALT);
    assert_eq!((t.kinds(ANN), t.wm.focus, t.wm.switching), (vec![ev::MOUSE_LEAVE], Some(ask), false));
    t.frame();
    assert_eq!(t.color(0, 250, 250), BLUE);
    t.key(key::A + 11, mods::GUI);
    assert!(t.is_locked());
}

// ---- carried drags

/// Ann's window at the left holds the button and has begun to drag a text; Bob's is at the right.
fn carrying() -> (Test, u32, u32) {
    let mut t = Test::one();
    t.open_desktop();
    let a = t.open(ANN, Rect::new(50, 100, 200, 200), 0);
    let b = t.open(BOB, Rect::new(400, 100, 200, 200), 0);
    t.point(100, 200);
    t.buttons(LEFT);
    assert_eq!(t.ask_with(ANN, sys::DRAG_START, &[a as i32, drag::TEXT as i32], b"some text"), Ok(0));
    t.events(ANN);
    t.events(BOB);
    (t, a, b)
}

#[test]
fn what_is_dragged_goes_to_the_window_that_takes_it() {
    let (mut t, a, b) = carrying();
    assert_eq!(t.ask_with(ANN, sys::DRAG_START, &[a as i32, drag::TEXT as i32], b"more"), Err(-err::EBUSY));
    t.point(450, 200);
    let over = t.events(BOB);
    assert_eq!((over[0].kind, over[0].code, over[0].x, over[0].y), (ev::DRAG_OVER, drag::TEXT, 50, 56));
    assert_eq!(t.kinds(ANN), [ev::MOUSE_LEAVE]);
    assert_eq!(t.wm.shape, cursor::NOT_ALLOWED);
    assert_eq!(t.ask(BOB, sys::DRAG_ANSWER, &[b as i32, 9]), Err(-err::EINVAL));
    t.ask(BOB, sys::DRAG_ANSWER, &[b as i32, drag::COPY as i32]).unwrap();
    assert_eq!(t.wm.shape, cursor::ARROW);
    // Nobody gets it before the button comes up.
    assert_eq!(t.ask(BOB, sys::DRAG_TAKE, &[b as i32, 0, 100]), Err(-err::ENOENT));
    t.buttons(0);
    assert!(t.events(ANN).iter().any(|e| e.kind == ev::DRAG_END && e.code == drag::COPY));
    assert!(t.kinds(BOB).contains(&ev::DROP));
    assert_eq!(t.wm.focus, Some(b));
    // With too little room it stays; only the window that it was dropped on gets it, and only once.
    assert_eq!(t.ask(BOB, sys::DRAG_TAKE, &[b as i32, 0, 3]), Ok(9));
    assert_eq!(t.ask(ANN, sys::DRAG_TAKE, &[a as i32, 0, 100]), Err(-err::ENOENT));
    assert!(matches!(t.serve(BOB, sys::DRAG_TAKE, &[b as i32, 0, 100], b""), Ok(Answer::Bytes(d)) if d == b"some text"));
    assert_eq!(t.ask(BOB, sys::DRAG_TAKE, &[b as i32, 0, 100]), Err(-err::ENOENT));
}

#[test]
fn a_window_that_does_not_want_it_gets_nothing() {
    let (mut t, _, b) = carrying();
    t.point(450, 200);
    t.ask(BOB, sys::DRAG_ANSWER, &[b as i32, drag::NOTHING as i32]).unwrap();
    t.buttons(0);
    assert!(t.events(ANN).iter().any(|e| e.kind == ev::DRAG_END && e.code == drag::NOTHING));
    let heard = t.kinds(BOB);
    assert!(heard.contains(&ev::DRAG_LEAVE) && !heard.contains(&ev::DROP));
    assert_eq!(t.ask(BOB, sys::DRAG_TAKE, &[b as i32, 0, 100]), Err(-err::ENOENT));
}

#[test]
fn a_drag_needs_the_pressed_button() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(50, 100, 200, 200), 0);
    let start = |t: &mut Test, pid| t.ask_with(pid, sys::DRAG_START, &[a as i32, drag::TEXT as i32], b"x");
    assert_eq!(start(&mut t, ANN), Err(-err::EACCES));
    t.point(100, 200);
    t.buttons(LEFT);
    assert_eq!(start(&mut t, BOB), Err(-err::EBADF));
    assert_eq!(start(&mut t, ANN), Ok(0));
}

#[test]
fn a_drag_ends_with_escape_its_window_a_question_and_the_lock() {
    let ends: [fn(&mut Test, u32); 4] = [
        |t, _| t.key(key::ESCAPE, 0),
        |t, _| t.wm.process_exited(ANN),
        |t, _| {
            t.s.asking.set(true);
            t.create(DESKTOP, Rect::default(), win::ASK | win::BORDERLESS).unwrap();
        },
        |t, _| t.key(key::A + 11, mods::GUI),
    ];
    for (i, end) in ends.into_iter().enumerate() {
        let (mut t, a, _) = carrying();
        t.point(450, 200);
        t.events(BOB);
        end(&mut t, a);
        assert!(t.wm.carried.is_none(), "{i}");
        assert!(t.kinds(BOB).contains(&ev::DRAG_LEAVE), "{i}");
        t.buttons(0);
        assert!(!t.kinds(BOB).contains(&ev::DROP) && t.wm.dropped.is_none(), "{i}");
    }
}

// ---- damage and the picture

#[test]
fn only_what_was_drawn_goes_to_the_screen() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), win::BORDERLESS);
    t.point(5, 500);
    t.frame();
    assert_eq!((t.color(0, 100, 100), t.color(0, 299, 299)), (RED, RED));
    assert_eq!((t.color(0, 99, 100), t.color(0, 300, 299)), (ground(), ground()));
    t.presented();
    t.frame();
    assert_eq!(t.presented(), []);
    t.wm.get_mut(a).unwrap().buffer.0.fill(BLUE);
    t.ask(ANN, sys::WIN_PRESENT, &[a as i32, 10, 20, 30, 40]).unwrap();
    t.frame();
    assert_eq!(t.presented(), [(0, Rect::new(110, 120, 30, 40))]);
    assert_eq!((t.color(0, 110, 120), t.color(0, 109, 120)), (BLUE, RED));
    // Out of the window there is nothing of it.
    for r in [[-50, -50, 10, 10], [500, 0, 10, 10], [0, 0, -5, 10], [i32::MAX, i32::MAX, i32::MAX, i32::MAX]] {
        t.ask(ANN, sys::WIN_PRESENT, &[a as i32, r[0], r[1], r[2], r[3]]).unwrap();
        t.frame();
        assert!(t.presented().iter().all(|p| p.1.intersect(&Rect::new(100, 100, 200, 200)) == p.1), "{r:?}");
    }
    t.wm.minimize(a);
    t.frame();
    assert_eq!(t.color(0, 150, 150), ground());
    t.presented();
    t.ask(ANN, sys::WIN_PRESENT, &[a as i32, 0, 0, 200, 200]).unwrap();
    t.frame();
    assert_eq!(t.presented(), []);
}

#[test]
fn a_moved_window_leaves_nothing_behind() {
    let mut t = Test::one();
    t.open(BOB, Rect::new(50, 50, 300, 300), win::BORDERLESS);
    let a = t.open(ANN, Rect::new(100, 100, 100, 100), win::BORDERLESS);
    t.point(5, 500);
    t.frame();
    t.ask(ANN, sys::WIN_MOVE, &[a as i32, 300, 300]).unwrap();
    t.frame();
    assert_eq!((t.color(0, 150, 150), t.color(0, 320, 320), t.color(0, 399, 399)), (BLUE, RED, RED));
    t.wm.process_exited(ANN);
    t.frame();
    assert_eq!((t.color(0, 320, 320), t.color(0, 399, 399)), (BLUE, ground()));
}

#[test]
fn many_small_damages_become_few() {
    let mut s = Screen::new(0, Rect::new(0, 0, 800, 600));
    for i in 0..100 {
        s.add_damage(&Rect::new(i % 10 * 80, i / 10 * 60, 2, 2));
        assert!(s.damage.len() <= 24);
    }
    let covered = |x, y| s.damage.iter().any(|d| d.contains(x, y));
    assert!((0..100).all(|i| covered(i % 10 * 80, i / 10 * 60)));
    s.damage.clear();
    s.add_damage(&Rect::new(-10, -10, 5, 5));
    s.add_damage(&Rect::new(10, 10, 20, 20));
    s.add_damage(&Rect::new(15, 10, 20, 20));
    assert_eq!(s.damage, [Rect::new(10, 10, 25, 20)]);
}

#[test]
fn there_is_a_picture_at_most_60_times_a_second() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), 0);
    t.frame();
    t.presented();
    t.draw(a, BLUE);
    let now = t.s.now.get();
    assert_eq!((t.wm.turn(), t.presented()), (now + FRAME_NS, vec![]));
    t.s.now.set(now + FRAME_NS);
    // With nothing left to draw it sleeps, but looks at the clock now and then.
    assert_eq!(t.wm.turn(), now + FRAME_NS + 1_000_000_000);
    assert_eq!(t.presented().len(), 1);
}

#[test]
fn pictures_of_the_screen_and_of_windows() {
    let mut t = Test::new(&[(800, 600), (640, 480)]);
    t.open_desktop();
    let a = t.open(ANN, Rect::new(700, 100, 200, 200), win::BORDERLESS);
    t.point(5, 500);
    t.frame();
    let part = |t: &mut Test, r: [i32; 4], room: i32| t.serve(ANN, sys::SCREEN_PART, &[r[0], r[1], r[2], r[3], room], b"");
    let Ok(Answer::Picture(px)) = part(&mut t, [790, 150, 20, 2], 40) else { panic!() };
    assert_eq!(px, [RED; 40]);
    for (r, room) in [([790, 150, 20, 2], 39), ([-1, 0, 5, 5], 25), ([1430, 0, 20, 5], 100), ([0, 0, 0, 5], 100)] {
        assert_eq!(part(&mut t, r, room).err(), Some(-err::EINVAL), "{r:?}");
    }
    assert_eq!(t.serve(ANN, sys::WIN_SNAPSHOT, &[a as i32], b"").err(), Some(-err::EPERM));
    let Ok(Answer::Snapshot(px, w, h)) = t.serve(DESKTOP, sys::WIN_SNAPSHOT, &[a as i32], b"") else { panic!() };
    assert_eq!((px.len(), w, h), (200 * 200, 200, 200));
    let (px, w, h) = shrink(px, w, h, 50, 30);
    assert_eq!((px.len() as i32, w <= 50, h <= 30), (w * h, true, true));
    assert!(px.iter().all(|p| *p == RED));
}

// ---- screens, memory and who may do what

#[test]
fn windows_of_a_screen_that_is_gone_come_to_the_main_one() {
    let mut t = Test::new(&[(800, 600), (640, 480)]);
    let a = t.open(ANN, Rect::new(900, 100, 200, 200), 0);
    t.s.outputs.borrow_mut().pop();
    t.s.screens_changed.set(true);
    t.wm.turn();
    assert_eq!((t.wm.screens.len(), t.rect(a)), (1, Rect::new(100, 100, 200, 244)));
    assert!(t.events(0).iter().any(|e| (e.kind, e.code) == (ev::SETTINGS_CHANGED, config::RESOLUTION as u32)));
    // Sizes: too small, then a good one.
    assert_eq!(t.wm.set_screen_size(None, 100, 100), Err(-err::ENOSYS));
    assert_eq!(t.wm.set_screen_size(None, 1024, 768), Ok(()));
    assert!(matches!(t.serve(ANN, sys::SCREEN_INFO, &[], b""), Ok(Answer::Screen(i)) if (i.width, i.height, i.flags) == (1024, 768, 2)));
}

#[test]
fn memory_of_windows_comes_back() {
    let mut t = Test::one();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), 0);
    t.open(ANN, Rect::new(100, 100, 200, 200), win::RESIZABLE);
    t.open(BOB, Rect::new(100, 100, 200, 200), 0);
    assert_eq!(t.s.buffers.get(), 3);
    t.ask(ANN, sys::WIN_DESTROY, &[a as i32]).unwrap();
    assert_eq!(t.s.buffers.get(), 2);
    t.s.room.set(100);
    assert_eq!(t.create(BOB, Rect::new(0, 0, 200, 200), 0), Err(-err::ENOMEM));
    assert_eq!(t.wm.window_count(BOB), 1);
    t.wm.process_exited(ANN);
    t.wm.process_exited(BOB);
    assert_eq!((t.s.buffers.get(), t.order()), (0, vec![]));
}

#[test]
fn a_program_has_only_its_own_windows() {
    let mut t = Test::one();
    t.open_desktop();
    let a = t.open(ANN, Rect::new(100, 100, 200, 200), win::RESIZABLE);
    let id = a as i32;
    for num in [
        sys::WIN_PRESENT,
        sys::WIN_DESTROY,
        sys::WIN_SET_TITLE,
        sys::WIN_MOVE,
        sys::WIN_RESIZE,
        sys::WIN_GLASS,
        sys::WIN_HEADER,
        sys::WIN_SET_CURSOR,
        sys::DRAG_ANSWER,
        sys::DRAG_TAKE,
    ] {
        assert_eq!(t.ask(BOB, num, &[id]), Err(-err::EBADF), "{num}");
    }
    assert_eq!(t.ask(ANN, sys::WIN_ICON, &[id]), Err(-err::EPERM));
    assert_eq!(t.ask(ANN, sys::WIN_SET_CURSOR, &[id, cursor::COUNT as i32]), Err(-err::EINVAL));
    assert_eq!(t.ask(ANN, 9999, &[id]), Err(-err::ENOSYS));
    for what in [op::TOGGLE_MAXIMIZED, op::TOGGLE_ON_TOP, op::LOWER, op::SHOW_DESKTOP, op::DRAG, op::CLOSE] {
        assert_eq!(t.command(BOB, what, a), Err(-err::EPERM), "{what}");
    }
    // Only the desktop makes up keys, not even a program for its own window.
    t.events(ANN);
    assert_eq!(t.command(ANN, op::PASTE, a), Err(-err::EPERM));
    assert_eq!(t.kinds(ANN), []);
    assert_eq!(t.command(DESKTOP, op::PASTE, a), Ok(0));
    assert_eq!(
        t.events(ANN).iter().map(|e| (e.kind, e.code, e.mods)).collect::<Vec<_>>(),
        [(ev::KEY_DOWN, key::letter(b'v'), mods::CTRL), (ev::KEY_UP, key::letter(b'v'), 0)]
    );
    // The system says that Bob may end Ann's program.
    t.events(ANN);
    assert_eq!(t.ask(BOB, sys::WM_CONFIG, &[op::CLOSE as i32, id, 1]), Ok(0));
    assert_eq!(t.kinds(ANN), [ev::CLOSE]);
    assert_eq!(t.command(DESKTOP, op::SHOW_DESKTOP, 0), Ok(0));
    assert!(t.wm.get(a).unwrap().minimized);
    assert_eq!(t.command(DESKTOP, op::SHOW_DESKTOP, 0), Ok(0));
    assert!(!t.wm.get(a).unwrap().minimized);
}

#[test]
fn pages_that_a_window_shows() {
    // Rows of 1024 pixels are two pages of 512.
    let shown = |w, h| (0..8).filter(|p| shown_pages(4096, 1024, w, h)(*p)).collect::<Vec<_>>();
    assert_eq!(shown(1024, 4), [0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(shown(512, 2), [0, 2]);
    assert_eq!(shown(513, 1), [0, 1]);
    // Every pixel that is shown is on a page that counts.
    for (stride, w, h) in [(700, 300, 9), (100, 40, 30), (513, 513, 3), (1, 1, 1000)] {
        let is_shown = shown_pages(4096, stride, w, h);
        assert!((0..h).all(|y| (0..w).all(|x| is_shown((y * stride + x) as usize / 512))), "{stride} {w} {h}");
    }
}

#[test]
fn notifications_are_clean_few_and_limited() {
    const SECOND: u64 = 1_000_000_000;
    let mut n = notify::Notes::new();
    let post = |n: &mut notify::Notes<u8>, pid, title: &str, at: u64| n.post(pid, 7, "app", title, "a\nb\t", "", at * SECOND, 5);
    assert_eq!(post(&mut n, 1, " A\u{7}b\n", 0), Some(1));
    assert_eq!(n.text(), "1\t5\tapp\tAb\ta\rb\n");
    assert_eq!(n.get(1).map(|n| n.poster), Some(7));
    assert!((1..notify::RATE).all(|_| post(&mut n, 1, "x", 0).is_some()));
    assert_eq!(post(&mut n, 1, "x", 59), None);
    assert!(post(&mut n, 2, "x", 59).is_some() && post(&mut n, 1, "x", 61).is_some());
    assert!((100..200).all(|pid| post(&mut n, pid, "x", 61).is_some()));
    assert_eq!(n.text().lines().count(), notify::MAX_KEPT);
    let newest = post(&mut n, 3, "last", 61).unwrap();
    assert!(n.clear(newest) && !n.clear(newest) && n.get(newest).is_none());
    assert!(n.clear(0) && n.text().is_empty());
}
