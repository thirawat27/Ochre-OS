//! The loop of the program window when another program supplies the window ([`Host`]).

use super::*;
use crate::gfx::canvas;
use crate::raster::{self, Source, Target};

/// How the window is to be made.
#[derive(Clone, Debug)]
pub struct Options {
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub resizable: bool,
    pub hidden: bool,
    pub fullscreen: bool,
    pub position: Option<(i32, i32)>,
}

/// What happened to the window. Positions are pixels of its content.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Key(KeyInput),
    /// The buttons are 0 (left), 1 (middle) and 2 (right).
    Button { button: i32, down: bool, x: i32, y: i32 },
    Move(i32, i32),
    /// Notches: 1 is up (away from the user), -1 down.
    Wheel { notches: i32, x: i32, y: i32 },
    /// The new size of the content and whether the user maximized the window.
    Resize { width: i32, height: i32, maximized: bool },
    Moved(i32, i32),
    Minimized(bool),
    Focus(bool),
    /// The path of a file that was dropped on the window.
    Drop(String),
    Close,
    /// The content has to be handed over again.
    Redraw,
}

/// A window. All calls but the one that [`Host::waker`] returns come from one thread.
pub trait Host {
    /// Ends a [`Host::wait`] from any thread.
    fn waker(&self) -> Box<dyn Fn() + Send + Sync>;
    /// Size of the desktop.
    fn desktop(&self) -> (i32, i32);
    /// Makes the window and returns the size of its content.
    fn open(&mut self, options: &Options) -> Option<(i32, i32)>;
    /// Title, size and so on of the window that is open.
    fn apply(&mut self, command: Cmd);
    /// Shows a picture (`0xAARRGGBB`) of the size of the content.
    fn draw(&mut self, pixels: &[u32], width: i32, height: i32);
    /// Waits for events, or for the waker, and adds them.
    fn wait(&mut self, events: &mut Vec<Event>);
}

static WAKER: Mutex<Option<Box<dyn Fn() + Send + Sync>>> = Mutex::new(None);

pub(super) fn wake() -> bool {
    lock(&WAKER).as_ref().map(|w| w()).is_some()
}

struct Loop {
    host: Box<dyn Host>,
    options: Options,
    open: bool,
    /// Commands given before the window exists.
    pending: Vec<Cmd>,
    scaled: Vec<u32>,
}

/// Runs the window. The program ends with `exit()` from another thread.
pub(super) fn run(host: Box<dyn Host>, options: Options) -> i32 {
    let (w, h) = host.desktop();
    DESK_W.store(w, Ordering::SeqCst);
    DESK_H.store(h, Ordering::SeqCst);
    canvas::set_ready(false);
    *lock(&WAKER) = Some(host.waker());
    let mut l = Loop { host, options, open: false, pending: Vec::new(), scaled: Vec::new() };
    if !l.options.hidden && !l.create() {
        *lock(&WAKER) = None;
        return run_headless();
    }
    let mut events = Vec::new();
    loop {
        l.commands();
        l.draw();
        l.host.wait(&mut events);
        for e in events.drain(..) {
            l.event(e);
        }
    }
}

impl Loop {
    fn create(&mut self) -> bool {
        let Some((w, h)) = self.host.open(&self.options) else { return false };
        self.open = true;
        WIN_W.store(w, Ordering::SeqCst);
        WIN_H.store(h, Ordering::SeqCst);
        EXISTS.store(true, Ordering::SeqCst);
        SHOWN.store(u64::MAX, Ordering::SeqCst);
        for c in std::mem::take(&mut self.pending) {
            self.host.apply(c);
        }
        if let Some(f) = cb().created {
            f(std::ptr::null_mut());
        }
        if let Some(f) = cb().resize {
            f(w, h);
        }
        start_script();
        true
    }

    fn commands(&mut self) {
        // as in `App::run_cmds`: cleared first, so that no wake-up is lost
        WAKE_PENDING.store(false, Ordering::Release);
        let cmds = std::mem::take(&mut *lock(&CMDS));
        for c in cmds {
            match &c {
                Cmd::Title(t) => self.options.title = t.clone(),
                Cmd::Resizable(on) => self.options.resizable = *on,
                Cmd::Fullscreen(on) => self.options.fullscreen = *on,
                Cmd::Position(x, y) => {
                    self.options.position = Some((*x, *y));
                    POS_X.store(*x, Ordering::SeqCst);
                    POS_Y.store(*y, Ordering::SeqCst);
                }
                Cmd::Size(w, h) if *w <= 0 || *h <= 0 => continue,
                Cmd::Size(w, h) => (self.options.width, self.options.height) = (*w, *h),
                Cmd::Visible(on) => {
                    self.options.hidden = !on;
                    if *on && !self.open {
                        self.create();
                        continue;
                    }
                }
                Cmd::Minimize => MINIMIZED.store(true, Ordering::SeqCst),
                _ => {}
            }
            match c {
                c if self.open => self.host.apply(c),
                // the options have the others
                Cmd::Minimize | Cmd::Cursor(_) | Cmd::Icon(..) => self.pending.push(c),
                _ => {}
            }
        }
    }

    fn draw(&mut self) {
        if !self.open {
            return;
        }
        let (w, h) = qb_window_size();
        // as in `App::redraw`: taken out while it is scaled
        let (px, fw, fh, serial, l) = {
            let mut frame = lock(&FRAME);
            if frame.serial == SHOWN.load(Ordering::SeqCst) || w <= 0 || h <= 0 {
                return;
            }
            if let Some(list) = frame.list.take() {
                frame.px = list.pixels();
            }
            let mode = shown_full_screen(frame.full_screen, self.options.resizable);
            let l = raster::layout(frame.w as i32, frame.h as i32, w, h, mode, frame.fullscreen_smooth, frame.resize_auto);
            (std::mem::take(&mut frame.px), frame.w, frame.h, frame.serial, l)
        };
        if (fw as i32, fh as i32) == (w, h) {
            self.host.draw(&px, w, h);
        } else {
            let (w, h) = (w as usize, h as usize);
            self.scaled.resize(w * h, 0);
            raster::scale_to_window(&mut Target { px: &mut self.scaled, w, h }, Source { px: &px, w: fw, h: fh }, &l);
            self.host.draw(&self.scaled, w as i32, h as i32);
        }
        let mut frame = lock(&FRAME);
        if frame.serial == serial && frame.px.is_empty() {
            frame.px = px;
        }
        SHOWN.store(serial, Ordering::SeqCst);
    }

    fn event(&mut self, e: Event) {
        let c = cb();
        match e {
            Event::Key(k) => deliver(&keymap::translate(&k)),
            Event::Button { button, down, x, y } => {
                if let Some(f) = c.mouse_button {
                    f(button, i32::from(down), x, y);
                }
            }
            Event::Move(x, y) => {
                if let Some(f) = c.mouse_move {
                    f(x, y);
                }
            }
            Event::Wheel { notches, x, y } => {
                if let Some(f) = c.mouse_wheel {
                    (0..notches.unsigned_abs()).for_each(|_| f(notches.signum(), x, y));
                }
            }
            Event::Resize { width, height, maximized } => {
                // Before the callback, which decides whether the window goes back to its size.
                // This window lets the user resize it even if the program does not want to
                // know: the page is then scaled as in a maximized one.
                let own = (self.options.width, self.options.height);
                MAXIMIZED.store(maximized || (!self.options.resizable && (width, height) != own), Ordering::SeqCst);
                let old = (WIN_W.swap(width, Ordering::SeqCst), WIN_H.swap(height, Ordering::SeqCst));
                SHOWN.store(u64::MAX, Ordering::SeqCst);
                if old != (width, height)
                    && let Some(f) = c.resize
                {
                    f(width, height);
                }
            }
            Event::Moved(x, y) => {
                POS_X.store(x, Ordering::SeqCst);
                POS_Y.store(y, Ordering::SeqCst);
            }
            Event::Minimized(on) => MINIMIZED.store(on, Ordering::SeqCst),
            Event::Focus(on) => {
                if let Some(f) = c.focus {
                    f(i32::from(on));
                }
            }
            Event::Drop(path) => {
                if let Some(f) = c.file_drop {
                    f(path.as_bytes());
                }
            }
            Event::Close => {
                if let Some(f) = c.close {
                    f();
                }
            }
            Event::Redraw => SHOWN.store(u64::MAX, Ordering::SeqCst),
        }
    }
}
