//! The window server, without the system around it: windows and their layers, focus, the pointer
//! and the keys, dragging, snapping and sizing, animations, the lock, and composing the picture.
//!
//! Applications draw into a 64-bit-per-pixel buffer shared with the window server
//! and call `win_present` with the damaged rectangle. The compositor redraws
//! only damaged regions into a 64-bit back buffer — wallpaper, soft shadows,
//! frosted-glass surfaces, windows and the cursor — and hands them to the
//! display, at up to 60 frames per second.
//!
//! It draws nothing of a user interface. A window's buffer holds its title
//! bar too, and the bar, menus, notifications, the window switcher and the
//! lock screen are windows of the desktop program (`/sys/apps/desktop`),
//! which hears about them in events. What must hold when a program does not
//! answer stays here: windows are moved, sized and closed by the window
//! server, and a locked screen shows and reaches nothing but the lock window.
//!
//! Everything from outside comes through [`Host`], so the same code runs in the kernel and in the
//! tests on the host. Programs' system calls arrive as a [`Request`] ([`Wm::serve`]).
#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

/// A line for the system's log.
macro_rules! log {
    ($host:expr, $($arg:tt)*) => { $host.log(format_args!($($arg)*)) };
}

mod anim;
mod bootscreen;
mod carry;
mod compose;
mod draw;
mod input;
mod layout;
mod lock;
pub mod notify;
mod serve;
mod shade;
#[cfg(test)]
mod tests;
mod wallpaper;
mod windows;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;

use abi::win::{BORDER, MAX_HEADER, TITLE_H};
use abi::{Event, Rect, err, ev, key, mods, win};
use gfx::pointer::Edge;
use gfx::{Px, color, screens};

pub use compose::shrink;
pub use serve::{Answer, Request};
pub use windows::shown_pages;

const FRAME_NS: u64 = 16_666_666;
const DOUBLE_CLICK_NS: u64 = 400_000_000;
/// Margin around windows reserved for the drop shadow.
const SHADOW: i32 = 32;

/// Largest window corner radius (bounds the corner anti-aliasing buffer).
const MAX_RADIUS: usize = 24;

/// What the keyboard and the pointer did.
#[derive(Clone, Copy, Debug)]
pub enum InputEvent {
    Key {
        code: u32,
        pressed: bool,
        mods: u16,
        ch: u32,
    },
    /// Relative motion (mouse).
    MouseRel {
        dx: i32,
        dy: i32,
        wheel: i32,
    },
    /// Absolute position in 0..=32767 (tablet).
    MouseAbs {
        x: u32,
        y: u32,
        wheel: i32,
    },
    Buttons {
        buttons: u32,
    },
    /// Horizontal wheel steps, positive to the right.
    HWheel {
        d: i32,
    },
}

/// The memory of a window, which its program draws into.
pub trait Buffer {
    fn pixels(&self) -> &[Px];
}

/// How a buffer is laid out, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// Pixels of a row.
    pub stride: i32,
    pub rows: i32,
    /// How much of it the window shows for now. The rest needs no memory yet.
    pub w: i32,
    pub h: i32,
}

/// What the window server needs from the system around it. Nothing here may call back into the
/// window server, which is busy meanwhile.
pub trait Host {
    type Buffer: Buffer;

    /// Nanoseconds since the start.
    fn now(&self) -> u64;
    /// Minutes since midnight where the user is.
    fn minute_of_day(&self) -> i64;
    /// A setting ([`abi::config`]).
    fn setting(&self, key: usize) -> i64;
    fn log(&self, line: fmt::Arguments);
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
    /// Whether that much memory may go to a picture.
    fn has_memory(&self, bytes: usize) -> bool;
    /// Have [`Wm::turn`] called again soon.
    fn wake(&self);

    // Input.
    fn next_input(&mut self) -> Option<InputEvent>;
    /// The modifier keys that are held now ([`abi::mods`]).
    fn modifiers(&self) -> u16;
    /// Number of the keyboard layout.
    fn keyboard_layout(&self) -> u32;

    // Programs.
    /// An event for a process; nothing if there is none.
    fn send(&self, pid: u32, e: Event);
    /// An event for every process.
    fn send_all(&self, e: Event);
    fn user_of(&self, pid: u32) -> Option<u32>;
    /// Starts a program of the system for the user at the desktop.
    fn start(&self, name: &str);
    /// This process has the keyboard now.
    fn focused(&self, pid: u32);
    /// Whether the system has a question about a permission for the user.
    fn is_asking(&self) -> bool;
    /// Whether one program runs instead of the desktop: repair, installation or the first setup.
    fn is_alone(&self) -> bool;
    /// Looks whether an account has a password. The answer comes with [`Wm::lock_info`]: finding
    /// out takes time.
    fn look_for_password(&self, uid: u32);
    /// Checks a password. The answer comes with [`Wm::password_checked`].
    fn check_password(&self, uid: u32, password: Vec<u8>);

    // Buffers of windows.
    /// Memory for a window of process `pid`, full of pixels of one color, or an error number.
    fn new_buffer(&mut self, window: u32, pid: u32, shape: Shape, plain: Px) -> Result<Self::Buffer, isize>;
    /// Gives a buffer all the memory for a window that shows more of it now.
    fn grow_buffer(&mut self, pid: u32, buffer: &mut Self::Buffer, shape: Shape) -> Result<(), isize>;
    fn free_buffer(&mut self, pid: u32, buffer: Self::Buffer);

    // The display.
    /// The outputs that have a screen, at least one, and the sizes of the screens.
    fn outputs(&self) -> Vec<(u32, (u32, u32))>;
    /// Whether there is news of the screens since the last call.
    fn screens_changed(&self) -> bool;
    /// Looks which screens are plugged in. Whether `outputs` are other ones now.
    fn look_again(&mut self) -> bool;
    /// Whether the display only knows the size that it has.
    fn is_fixed(&self) -> bool;
    fn set_mode(&mut self, output: u32, w: u32, h: u32) -> bool;
    /// The main screen has this size now.
    fn main_screen(&mut self, w: u32, h: u32);
    /// Copies `r` from a picture (rows of `stride` pixels) to the screen of an output.
    fn present(&mut self, output: u32, back: &[Px], stride: usize, r: Rect);
    /// Called once per frame after all `present` calls.
    fn flush(&mut self);
    /// Has the hardware show the pointer (32x32 ARGB8). Whether it does.
    fn set_cursor(&mut self, img: &[u32], hot: (u32, u32)) -> bool;
    /// Shows it at a place on the screen of an output, and on no other one.
    fn move_cursor(&mut self, output: u32, x: i32, y: i32);
}

pub struct Window<B> {
    pub id: u32,
    pub pid: u32,
    pub app: String,
    pub title: String,
    /// Outer rectangle (frame included) on the desktop.
    pub rect: Rect,
    pub flags: u32,
    pub cw: i32,
    pub ch: i32,
    pub stride: i32,
    pub buffer: B,
    pub minimized: bool,
    pub maximized: Option<Rect>,
    /// The app has presented at least one frame.
    presented: bool,
    /// Pointer shape over the client area (`WIN_SET_CURSOR`).
    cursor: u32,
    /// The frosted part (`WIN_GLASS`), if it is not all of it.
    glass: Option<(Rect, i32)>,
    /// Where the program has something in the title bar (`WIN_HEADER`).
    header: Vec<[i32; 2]>,
    /// Where it goes when minimized (`WIN_ICON`).
    icon: Option<Rect>,
}

impl<B: Buffer> Window<B> {
    fn framed(&self) -> bool {
        self.flags & (win::BORDERLESS | win::DESKTOP) == 0
    }
    pub fn client(&self) -> Rect {
        if self.framed() {
            Rect::new(self.rect.x + BORDER, self.rect.y + TITLE_H, self.cw, self.ch)
        } else {
            Rect::new(self.rect.x, self.rect.y, self.cw, self.ch)
        }
    }
    /// Rows above the client area in the window's buffer: the title bar, which
    /// the program draws.
    fn bar(&self) -> i32 {
        if self.framed() { TITLE_H } else { 0 }
    }
    fn pixels(&self) -> &[Px] {
        self.buffer.pixels()
    }
    fn is_listed(&self) -> bool {
        self.flags & (win::NO_TASKBAR | win::DESKTOP | win::POPUP | win::LOCK | win::ASK) == 0 && self.framed()
    }
    fn layer(&self) -> u8 {
        if self.flags & win::DESKTOP != 0 {
            0
        } else if self.flags & win::LOCK != 0 {
            5
        } else if self.flags & win::ASK != 0 {
            4
        } else if self.flags & (win::TOPMOST | win::POPUP) != 0 {
            3
        } else if self.flags & win::DOCK != 0 {
            2
        } else {
            1
        }
    }
    /// The frosted part and its corner radius, on the screen. `round` is how round windows are ([`win::radius`]).
    fn body(&self, round: i32) -> (Rect, i32) {
        match self.glass {
            Some((r, rad)) => (r.offset(self.rect.x, self.rect.y).intersect(&self.rect), rad),
            None => (self.rect, self.radius(round)),
        }
    }
    /// Whether what is there belongs to the program, and not to the window
    /// server, which moves the window by the rest of the title bar.
    fn gives(&self, x: i32, y: i32) -> bool {
        let at = x - self.rect.x;
        self.client().contains(x, y) || (self.rect.contains(x, y) && self.header.iter().any(|h| (h[0]..h[1]).contains(&at)))
    }
    /// Whether a click there is for this window.
    fn takes(&self, x: i32, y: i32) -> bool {
        if self.minimized || !self.presented || !self.rect.contains(x, y) {
            return false;
        }
        let Some((glass, _)) = self.glass else { return true };
        let at = ((y - self.rect.y) * self.stride + (x - self.rect.x)) as usize;
        glass.offset(self.rect.x, self.rect.y).contains(x, y) || self.pixels().get(at).is_some_and(|p| p >> 48 > 0x4000)
    }
    fn has_shadow(&self) -> bool {
        (self.framed() && self.maximized.is_none()) || (self.flags & win::GLASS != 0 && !self.framed() && self.flags & (win::DESKTOP | win::DOCK) == 0)
    }
    fn radius(&self, round: i32) -> i32 {
        if self.maximized.is_some() {
            0
        } else if self.framed() {
            round
        } else if self.flags & win::GLASS != 0 {
            20
        } else {
            0
        }
    }
    /// Whether this window, as drawn, hides everything below it inside `r`:
    /// a framed window without glass is opaque except for its rounded corners.
    fn hides(&self, r: &Rect, round: i32) -> bool {
        if self.minimized || !self.framed() || self.flags & win::GLASS != 0 || !self.presented {
            return false;
        }
        let (w, rad) = (self.rect, self.radius(round));
        let inside = |o: Rect| r.x >= o.x && r.y >= o.y && r.right() <= o.right() && r.bottom() <= o.bottom();
        inside(Rect::new(w.x, w.y + rad, w.w, w.h - 2 * rad)) || inside(Rect::new(w.x + rad, w.y, w.w - 2 * rad, w.h))
    }

    /// Area affected by drawing this window (shadow included).
    fn paint_rect(&self) -> Rect {
        if self.has_shadow() {
            Rect::new(self.rect.x - SHADOW, self.rect.y - SHADOW, self.rect.w + 2 * SHADOW, self.rect.h + 2 * SHADOW + 8)
        } else {
            self.rect
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Move,
    /// Resizing by the sides in the edge.
    Resize(Edge),
}

/// A dragged window gliding towards where the pointer puts it: each frame
/// it covers part of the remaining distance (time constant `GLIDE_NS`), so
/// it moves smoothly even when frames are slow, and settles after release.
struct Glide {
    id: u32,
    x: f32,
    y: f32,
    tx: i32,
    ty: i32,
    last: u64,
}

const GLIDE_NS: f32 = 45_000_000.0;

#[derive(Clone, Copy)]
struct Drag {
    id: u32,
    kind: DragKind,
    ox: i32,
    oy: i32,
    start: Rect,
}

/// Smallest outer size a window is resized to by dragging its edges.
const MIN_W: i32 = 160;
const MIN_H: i32 = 100;
/// Largest window width or height an application can ask for.
const MAX_WINDOW_SIDE: u32 = 4096;
/// Windows as large as the main screen, whatever they want.
const WHOLE_SCREEN: u32 = win::DESKTOP | win::LOCK | win::ASK;

/// A button in the title bar of a window: 0 closes, 1 maximizes, 2 minimizes.
type Caption = (u32, u8);

/// A window drawn as a 3D card during an animation.
struct Card {
    px: Arc<Vec<Px>>,
    w: i32,
    h: i32,
    quad: [(f32, f32); 4],
    opacity: u32,
    high: bool,
    rad: i32,
}

/// A screen, and what it shows. Where the desktop has several, [`gfx::screens`] tells their places.
struct Screen {
    /// The output of the display that it is on.
    output: u32,
    /// Its place on the desktop.
    rect: Rect,
    back: Vec<Px>,
    wallpaper: Arc<Vec<Px>>,
    backdrop: Arc<wallpaper::Backdrop>,
    /// The last picture with what the settings do to it ([`shade`]).
    shaded: Vec<Px>,
    /// What has to be drawn again, on the desktop.
    damage: Vec<Rect>,
    /// The room that maximized windows were made for.
    filled: Rect,
}

impl Screen {
    fn new(output: u32, rect: Rect) -> Screen {
        let back = alloc::vec![0; (rect.w * rect.h) as usize];
        Screen { output, rect, back, wallpaper: Arc::default(), backdrop: Arc::default(), shaded: Vec::new(), damage: Vec::new(), filled: Rect::default() }
    }

    fn add_damage(&mut self, r: &Rect) {
        let r = r.intersect(&self.rect);
        if r.is_empty() {
            return;
        }
        for d in self.damage.iter_mut() {
            let u = d.union(&r);
            if (u.w as i64 * u.h as i64) <= (d.w as i64 * d.h as i64 + r.w as i64 * r.h as i64) * 5 / 4 {
                *d = u;
                return;
            }
        }
        self.damage.push(r);
        if self.damage.len() > 24 {
            let mut u = Rect::default();
            for d in self.damage.drain(..) {
                u = u.union(&d);
            }
            self.damage.push(u);
        }
    }
}

/// The size of a screen.
struct Size {
    w: i32,
    h: i32,
}

pub struct Wm<H: Host> {
    host: H,
    /// The main screen comes first. There is always one.
    screens: Vec<Screen>,
    /// Their places.
    places: Vec<Rect>,
    /// The sizes that the user has chosen, by output.
    sizes: [Option<(u32, u32)>; abi::config::MAX_SCREENS],
    /// Size of the main screen, which begins at (0, 0).
    w: i32,
    h: i32,
    windows: Vec<Window<H::Buffer>>,
    next_id: u32,
    focus: Option<u32>,
    cx: i32,
    cy: i32,
    buttons: u32,
    capture: Option<u32>,
    hover_win: Option<u32>,
    /// The button in a title bar that was pressed and not let go yet.
    pressed: Option<Caption>,
    drag: Option<Drag>,
    /// What is dragged from one program to another.
    carried: Option<carry::Carried>,
    /// What was dropped on a window that did not fetch it yet.
    dropped: Option<(u32, String)>,
    glide: Option<Glide>,
    /// The bar on its way out of the screen or back.
    bar_glide: Option<Glide>,
    /// The corner of the main screen where the pointer is.
    corner: Option<usize>,
    /// What the settings do to the picture ([`shade`]).
    shade: shade::Shade,
    hw_cursor: bool,
    /// Pointer shape shown now ([`abi::cursor`]).
    shape: u32,
    pointers: draw::Pointers,
    accent: Px,
    fonts: text::FontSet,
    lang: u32,
    last_click: (u64, i32, i32, u32),
    frames: u64,
    stats: abi::WmStats,
    last_frame: u64,
    /// When somebody last used the keyboard or the pointer.
    last_input: u64,
    mouse_speed: i32,
    /// The settings that the picture behind everything was made for.
    wallpaper_kind: [i64; 4],
    dark: bool,
    /// Animations and transparency effects enabled (config EFFECTS).
    effects: bool,
    anims: Vec<anim::Anim>,
    /// Snap target shown while a window is dragged to a screen edge.
    snap: Option<Rect>,
    /// Boot splash (until the desktop is up) or the power-off screen.
    boot: Option<bootscreen::BootScreen>,
    /// The switcher of the desktop is open: keys go to it until Alt is let go.
    switching: bool,
    /// Windows that were minimized to show the desktop.
    put_away: Vec<u32>,
    /// Something about the windows changed that the desktop does not know yet.
    news: bool,
    /// The keyboard layout that the desktop knows.
    keyboard_layout: u32,
    /// The lock screen, while the screen is locked.
    lock: Option<lock::Lock>,
    /// The Windows key is down and no other key was pressed with it (the
    /// Start menu opens when it is released alone; Win+L locks instead).
    gui_alone: bool,
}

impl<H: Host> Wm<H> {
    /// A window server that has not begun yet ([`Wm::start`]). `size` is that of the main screen.
    pub fn new(host: H, size: (u32, u32), fonts: text::FontSet) -> Wm<H> {
        Wm {
            screens: Vec::new(),
            places: Vec::new(),
            sizes: [None; abi::config::MAX_SCREENS],
            w: size.0 as i32,
            h: size.1 as i32,
            windows: Vec::new(),
            next_id: 1,
            focus: None,
            cx: size.0 as i32 / 2,
            cy: size.1 as i32 / 2,
            buttons: 0,
            capture: None,
            hover_win: None,
            pressed: None,
            drag: None,
            carried: None,
            dropped: None,
            glide: None,
            bar_glide: None,
            corner: None,
            shade: shade::NONE,
            hw_cursor: false,
            shape: abi::cursor::ARROW,
            pointers: draw::Pointers::default(),
            accent: 0,
            fonts,
            lang: 0,
            last_click: (0, 0, 0, 0),
            frames: 0,
            stats: abi::WmStats::default(),
            last_frame: 0,
            last_input: host.now(),
            mouse_speed: 5,
            wallpaper_kind: [-1; 4],
            dark: false,
            effects: true,
            anims: Vec::new(),
            snap: None,
            boot: None,
            switching: false,
            put_away: Vec::new(),
            news: false,
            keyboard_layout: 0,
            lock: None,
            gui_alone: false,
            host,
        }
    }

    /// Lays out the screens and shows the boot screen, if there is a picture for it. That comes
    /// before the slower load of the wallpaper, so that the screen is never black meanwhile.
    pub fn start(&mut self, splash: Option<&image::Image>) {
        self.start_screens();
        if let Some(img) = splash {
            let px = wallpaper::from_image(img, self.w, self.h);
            self.boot = Some(bootscreen::BootScreen::new(px, self.w, self.h, self.host.now(), "Starting Ochre…", false));
            self.damage_all();
            self.compose();
        }
        self.apply_settings();
        self.setup_cursor();
        self.damage_all();
    }

    /// Does what there is to do: news of the screens, input, the lock, and a picture if it is time
    /// for one. Returns when to call it again at the latest; [`Host::wake`] asks for it sooner.
    pub fn turn(&mut self) -> u64 {
        if self.host.screens_changed() {
            self.look_at_screens();
        }
        while let Some(e) = self.host.next_input() {
            self.handle_input(e);
        }
        let now = self.host.now();
        self.tick_lock();
        self.lock_when_idle(now);
        self.look_for_shade();
        self.look_for_bar();
        self.look_under_carried();
        self.tell_news();
        if (self.is_damaged() || self.is_animating()) && now >= self.last_frame + FRAME_NS {
            self.tick_anims(now);
            self.compose();
            self.last_frame = now;
        }
        let next_frame = if !self.is_damaged() && !self.is_animating() { u64::MAX } else { self.last_frame + FRAME_NS };
        next_frame.min(now + 1_000_000_000)
    }

    /// Fades in the boot screen with a status line, before the machine powers off or restarts.
    pub fn show_power(&mut self, img: &image::Image, reboot: bool) {
        let text = match (self.lang == 1, reboot) {
            (true, true) => "กำลังรีสตาร์ท…",
            (true, false) => "กำลังปิดเครื่อง…",
            (false, true) => "Restarting…",
            (false, false) => "Shutting down…",
        };
        let px = wallpaper::from_image(img, self.w, self.h);
        self.boot = Some(bootscreen::BootScreen::new(px, self.w, self.h, self.host.now(), text, true));
        self.damage_all();
    }

    /// A process has ended: its windows close.
    pub fn process_exited(&mut self, pid: u32) {
        let ids: Vec<u32> = self.windows.iter().filter(|w| w.pid == pid).map(|w| w.id).collect();
        for id in ids {
            self.destroy(id);
        }
    }

    pub fn window_count(&self, pid: u32) -> usize {
        self.windows.iter().filter(|w| w.pid == pid).count()
    }

    /// How round the corners of windows are.
    fn round(&self) -> i32 {
        win::radius(self.host.setting(abi::config::ROUNDNESS))
    }

    /// The window of the desktop program.
    pub fn desktop(&self) -> Option<&Window<H::Buffer>> {
        self.windows.iter().find(|w| w.flags & win::DESKTOP != 0)
    }

    /// What only the desktop program may do.
    pub fn check_desktop(&self, pid: u32) -> Result<(), isize> {
        self.desktop().filter(|d| d.pid == pid).map(|_| ()).ok_or(-err::EPERM)
    }

    /// An event for the desktop program, if there is one.
    pub fn tell_desktop(&self, mut e: Event) {
        if let Some(d) = self.desktop() {
            e.window = d.id;
            self.host.send(d.pid, e);
        }
    }

    /// Tell the desktop once about everything that happened to the windows.
    fn tell_news(&mut self) {
        let l = self.host.keyboard_layout();
        if core::mem::take(&mut self.news) | (core::mem::replace(&mut self.keyboard_layout, l) != l) {
            self.tell_desktop(Event { kind: ev::WINDOWS_CHANGED, ..Default::default() });
        }
    }

    pub fn get(&self, id: u32) -> Option<&Window<H::Buffer>> {
        self.windows.iter().find(|w| w.id == id)
    }
    fn get_mut(&mut self, id: u32) -> Option<&mut Window<H::Buffer>> {
        self.windows.iter_mut().find(|w| w.id == id)
    }
    fn get_owned(&self, id: u32, pid: u32) -> Result<&Window<H::Buffer>, isize> {
        self.get(id).filter(|w| w.pid == pid).ok_or(-err::EBADF)
    }
    fn get_owned_mut(&mut self, id: u32, pid: u32) -> Result<&mut Window<H::Buffer>, isize> {
        self.get_mut(id).filter(|w| w.pid == pid).ok_or(-err::EBADF)
    }
}
