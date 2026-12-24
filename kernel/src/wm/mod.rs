//! Window server (in the kernel).
//!
//! Applications draw into a 64-bit-per-pixel buffer shared with the kernel
//! and call `win_present` with the damaged rectangle. The compositor redraws
//! only damaged regions into a 64-bit back buffer — wallpaper, soft shadows,
//! frosted-glass surfaces, windows and the cursor — and converts them to the
//! screen format with dithering, at up to 60 frames per second.
//!
//! It draws nothing of a user interface. A window's buffer holds its title
//! bar too, and the bar, menus, notifications, the window switcher and the
//! lock screen are windows of the desktop program (`/sys/apps/desktop`),
//! which hears about them in events. What must hold when a program does not
//! answer stays here: windows are moved, sized and closed by the window
//! server, and a locked screen shows and reaches nothing but the lock window.

mod anim;
mod bootscreen;
mod carry;
pub mod display;
mod draw;
mod lock;
mod notify;
mod shade;
mod wallpaper;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::input::{self, InputEvent};
use crate::mm::paging::flags;
use crate::mm::vmm::VmError;
use crate::mm::{PAGE_SIZE, frame, kvm, user};
use crate::permission::{self, Who};
use crate::proc;
use crate::sched::{self, Mutex, WaitQueue};
use abi::permission::{INPUT, NOTICES, SCREEN, SETTINGS};
use abi::win::{BORDER, MAX_HEADER, TITLE_H};
use abi::{Event, Rect, WinCreate, err, ev, key, mods, win};
use display::Display;
use gfx::pointer::Edge;
use gfx::{Px, color, screens};

static WQ: WaitQueue = WaitQueue::new();
static PENDING: AtomicBool = AtomicBool::new(false);
/// The display has news of its screens.
static SCREENS_CHANGED: AtomicBool = AtomicBool::new(false);
static PANICKED: AtomicBool = AtomicBool::new(false);
static WM: Mutex<Option<Wm>> = Mutex::new(None);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);
static SCREEN_W: AtomicU32 = AtomicU32::new(0);
static SCREEN_H: AtomicU32 = AtomicU32::new(0);
/// Linear framebuffer for the panic console: (address, stride in pixels, width, height).
static PANIC_FB: crate::sync::SpinLock<Option<(usize, usize, usize, usize)>> = crate::sync::SpinLock::new(None);

const FRAME_NS: u64 = 16_666_666;
const DOUBLE_CLICK_NS: u64 = 400_000_000;
/// Margin around windows reserved for the drop shadow.
const SHADOW: i32 = 32;

/// Largest window corner radius (bounds the corner anti-aliasing buffer).
const MAX_RADIUS: usize = 24;

pub struct Window {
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
    /// The pages of the buffer. Those that the window is too small to show are all `spare`.
    frames: Vec<usize>,
    /// Memory for the pages that the window does not need yet (0: it needs all).
    spare: usize,
    /// What a page holds until the program has drawn there.
    plain: Px,
    kva: usize,
    pub minimized: bool,
    pub maximized: Option<Rect>,
    pub user_va: usize,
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

impl Window {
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
        unsafe { core::slice::from_raw_parts(self.kva as *const Px, self.frames.len() * PAGE_SIZE / 8) }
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
    /// The frosted part and its corner radius, on the screen.
    fn body(&self) -> (Rect, i32) {
        match self.glass {
            Some((r, rad)) => (r.offset(self.rect.x, self.rect.y).intersect(&self.rect), rad),
            None => (self.rect, self.radius()),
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
        let Some(_) = self.glass else { return true };
        let at = ((y - self.rect.y) * self.stride + (x - self.rect.x)) as usize;
        self.body().0.contains(x, y) || self.pixels().get(at).is_some_and(|p| p >> 48 > 0x4000)
    }
    fn has_shadow(&self) -> bool {
        (self.framed() && self.maximized.is_none()) || (self.flags & win::GLASS != 0 && !self.framed() && self.flags & (win::DESKTOP | win::DOCK) == 0)
    }
    fn radius(&self) -> i32 {
        if self.maximized.is_some() {
            0
        } else if self.framed() {
            win::radius(crate::config::get(abi::config::ROUNDNESS))
        } else if self.flags & win::GLASS != 0 {
            20
        } else {
            0
        }
    }
    /// Whether this window, as drawn, hides everything below it inside `r`:
    /// a framed window without glass is opaque except for its rounded corners.
    fn hides(&self, r: &Rect) -> bool {
        if self.minimized || !self.framed() || self.flags & win::GLASS != 0 || !self.presented {
            return false;
        }
        let (w, rad) = (self.rect, self.radius());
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

/// Tells whether a page of a buffer with rows of `stride` pixels holds any of
/// the first `w` pixels of the first `h` rows.
fn shown_pages(stride: i32, w: i32, h: i32) -> impl Fn(usize) -> bool {
    const PIXELS: usize = PAGE_SIZE / 8;
    let (stride, w, h) = (stride as usize, w as usize, h as usize);
    move |page| {
        let (row, column) = (page * PIXELS / stride, page * PIXELS % stride);
        row < h && (column < w || (column + PIXELS > stride && row + 1 < h))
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

/// Draw the hardware cursor of the display (virtio-gpu) instead of painting
/// the cursor into the picture: boot option `hwcursor`. Off by default,
/// because whether the host shows a guest's hardware cursor depends on the
/// emulator's display (with some it is never shown) and screenshots never
/// contain it.
pub static HW_CURSOR: AtomicBool = AtomicBool::new(false);

pub fn configure(cmdline: &str) {
    HW_CURSOR.store(cmdline.split_whitespace().any(|w| w == "hwcursor"), Ordering::Relaxed);
}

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
/// Timers one process can have at a time (TIMER_SET).
const MAX_TIMERS_PER_PROCESS: usize = 64;
/// Windows as large as the main screen, whatever they want.
const WHOLE_SCREEN: u32 = win::DESKTOP | win::LOCK | win::ASK;

struct Timer {
    pid: u32,
    id: u32,
    interval: u64,
    next: u64,
}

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

pub struct Wm {
    display: Box<dyn Display>,
    /// The main screen comes first. There is always one.
    screens: Vec<Screen>,
    /// Their places.
    places: Vec<Rect>,
    /// The sizes that the user has chosen, by output.
    sizes: [Option<(u32, u32)>; abi::config::MAX_SCREENS],
    /// Size of the main screen, which begins at (0, 0).
    pub w: i32,
    pub h: i32,
    pub windows: Vec<Window>,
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
    accent: Px,
    pub fonts: text::FontSet,
    lang: u32,
    clipboard: String,
    timers: Vec<Timer>,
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
    /// Notifications.
    notes: notify::Notes,
    /// The lock screen, while the screen is locked.
    lock: Option<lock::Lock>,
    /// The Windows key is down and no other key was pressed with it (the
    /// Start menu opens when it is released alone; Win+L locks instead).
    gui_alone: bool,
}

/// A font straight from the initrd (no copy, no file system call, so it can
/// be fetched while the window server's lock is held).
fn font(name: &str) -> &'static [u8] {
    crate::splash::initrd_file(name).unwrap_or(&[])
}

// ---- public kernel API ----------------------------------------------------------

pub fn init(display: Box<dyn Display>) {
    let (w, h) = display.size();
    if let Some((p, s)) = display.linear_fb() {
        *PANIC_FB.lock() = Some((p as usize, s, w as usize, h as usize));
    }
    SCREEN_W.store(w, Ordering::Relaxed);
    SCREEN_H.store(h, Ordering::Relaxed);
    sched::spawn_kernel("wm", move || wm_main(display));
}

pub fn input_ready() {
    PENDING.store(true, Ordering::Release);
    WQ.wake_all();
}

fn kick() {
    PENDING.store(true, Ordering::Release);
    WQ.wake_all();
}

/// Wake the window server (for its helper threads: lock screen checks).
pub(super) fn wake() {
    kick();
}

pub fn layout_changed() {
    kick();
}

pub fn screen_size() -> (u32, u32) {
    (SCREEN_W.load(Ordering::Relaxed), SCREEN_H.load(Ordering::Relaxed))
}

pub fn panic_takeover() {
    PANICKED.store(true, Ordering::SeqCst);
    #[cfg(target_arch = "x86_64")]
    crate::drivers::vmsvga::show_writes();
    if let Some((p, stride, w, h)) = unsafe { *PANIC_FB.get_unchecked() } {
        crate::console::set_fb(p as *mut u32, w, h, stride);
    }
}

pub fn process_exited(pid: u32) {
    let mut g = WM.lock();
    let Some(wm) = g.as_mut() else { return };
    let was_desktop = wm.check_desktop(pid).is_ok();
    let ids: Vec<u32> = wm.windows.iter().filter(|w| w.pid == pid).map(|w| w.id).collect();
    for id in ids {
        wm.destroy(id);
    }
    wm.timers.retain(|t| t.pid != pid);
    wm.notes.process_exited(pid);
    drop(g);
    if was_desktop {
        permission::desktop_ended();
    }
    kick();
}

/// Has the desktop of user `uid` show question `id`, or take it away (0). False if it is not there.
pub fn tell_question(uid: u32, id: u32) -> bool {
    let g = WM.lock();
    let Some(wm) = g.as_ref() else { return false };
    let is_there = wm.desktop().and_then(|d| proc::get(d.pid)).is_some_and(|p| p.cred().uid == uid);
    if is_there {
        wm.tell_desktop(Event { kind: ev::PERMISSION, code: id, ..Default::default() });
    }
    is_there
}

/// `EPERM` for every program but the desktop.
pub fn check_is_desktop() -> Result<(), isize> {
    WM.lock().as_ref().ok_or(-err::ENODEV)?.check_desktop(proc::current_pid())
}

/// Starts a program of the system for the user at the desktop.
fn start(name: &str) {
    let opts = proc::SpawnOpts { who: Some(Who::at_desktop()), ..Default::default() };
    let _ = proc::spawn_ex(&alloc::format!("/sys/apps/{name}"), &[], 0, opts);
}

pub fn notify_crash(pid: u32, name: &str, kind: i32) {
    crate::recovery::crash_report(pid, name, kind);
    let mut g = WM.lock();
    let Some(wm) = g.as_mut() else { return };
    let (title, body) = if wm.lang == 1 {
        (alloc::format!("\"{name}\" หยุดทำงานและถูกปิดแล้ว"), alloc::format!("{} ส่วนอื่นของระบบทำงานตามปกติ", fault_th(kind)))
    } else {
        (
            alloc::format!("\"{name}\" stopped working and was closed"),
            alloc::format!("Reason: {}. The rest of the system is not affected.", abi::fault::name(kind)),
        )
    };
    if let Ok(id) = wm.notes.post(0, crate::users::Cred::ROOT, Who::at_desktop(), "system", &title, &body, "", crate::hal::now_ns()) {
        wm.tell_desktop(Event { kind: ev::NOTIFICATIONS_CHANGED, code: id, ..Default::default() });
    }
    wm.tell_desktop(Event { kind: ev::APP_CRASH, code: pid, x: kind, ..Default::default() });
    drop(g);
    kick();
}

fn fault_th(k: i32) -> &'static str {
    match k {
        abi::fault::PAGE_FAULT => "เข้าถึงหน่วยความจำที่ไม่ได้รับอนุญาต",
        abi::fault::PROTECTION => "ละเมิดการป้องกันหน่วยความจำ",
        abi::fault::ILLEGAL_INSTRUCTION => "คำสั่งที่ไม่ถูกต้อง",
        abi::fault::DIVIDE => "หารด้วยศูนย์",
        abi::fault::BAD_SYSCALL_POINTER => "ส่ง pointer ที่ไม่ถูกต้องให้เคอร์เนล",
        abi::fault::PANIC => "โปรแกรมหยุดทำงาน (panic)",
        _ => "ข้อผิดพลาดของ CPU",
    }
}

pub fn window_count(pid: u32) -> usize {
    WM.lock().as_ref().map(|w| w.windows.iter().filter(|x| x.pid == pid).count()).unwrap_or(0)
}

pub fn settings_changed(key: u32) {
    let mut g = WM.lock();
    if let Some(wm) = g.as_mut() {
        if key == abi::config::WALLPAPER as u32 {
            // The user's picture may be another one in the same file.
            wm.wallpaper_kind = [-1; 4];
        }
        if matches!(key as usize, abi::config::SCREEN_MAIN | abi::config::SCREEN_ORDER) {
            wm.lay_out();
        }
        wm.apply_settings();
        if matches!(key as usize, abi::config::BAR_SIZE | abi::config::BAR_TOP | abi::config::BAR_HIDES) {
            wm.fill_again();
        }
        for p in proc::all() {
            p.push_event(Event { kind: ev::SETTINGS_CHANGED, code: key, ..Default::default() });
        }
        wm.damage_all();
    }
    drop(g);
    kick();
}

/// The size of the main screen.
pub fn set_resolution(w: u32, h: u32) -> Result<(), isize> {
    let main = WM.lock().as_ref().and_then(|wm| wm.screens.first().map(|s| s.output)).ok_or(-err::ENODEV)?;
    set_screen_size(main, w, h)
}

/// The size of the screen on an output, now or when there is one.
pub fn set_screen_size(output: u32, w: u32, h: u32) -> Result<(), isize> {
    let mut g = WM.lock();
    let wm = g.as_mut().ok_or(-err::ENODEV)?;
    let now = wm.screens.iter().find(|s| s.output == output).map(|s| (s.rect.w as u32, s.rect.h as u32));
    let good = now == Some((w, h)) || ((640..=2560).contains(&w) && (480..=1600).contains(&h));
    if !good || (now.is_some_and(|n| n != (w, h)) && !wm.display.set_mode(output, w, h)) {
        return Err(-err::ENOSYS);
    }
    if let Some(s) = wm.sizes.get_mut(output as usize) {
        *s = Some((w, h));
    }
    wm.lay_out();
    drop(g);
    kick();
    Ok(())
}

/// The display has news of its screens. Interrupt handlers call this, too.
pub fn screens_changed() {
    SCREENS_CHANGED.store(true, Ordering::Release);
    kick();
}

/// Volumes were mounted or removed: tell every application.
/// Fade in the splash with a status line before the machine powers off or
/// restarts (called by the SHUTDOWN / REBOOT system calls).
pub fn power_screen(reboot: bool) {
    let img = crate::fs::read_file("/sys/boot/splash.png").ok().and_then(|d| image::decode(&d).ok());
    {
        let mut g = WM.lock();
        let Some(wm) = g.as_mut() else { return };
        let Some(img) = img else { return };
        let text = match (wm.lang == 1, reboot) {
            (true, true) => "กำลังรีสตาร์ท…",
            (true, false) => "กำลังปิดเครื่อง…",
            (false, true) => "Restarting…",
            (false, false) => "Shutting down…",
        };
        let px = wallpaper::from_image(&img, wm.w, wm.h);
        wm.boot = Some(bootscreen::BootScreen::new(px, wm.w, wm.h, crate::hal::now_ns(), text, true));
        wm.damage_all();
    }
    kick();
    // Let the fade-in and a few spinner turns show.
    sched::sleep_ms(1200);
}

pub fn usb_changed() {
    for p in proc::all() {
        p.push_event(Event { kind: ev::APPS_CHANGED, code: 1, ..Default::default() });
    }
}

/// Block until the window server is running (or 10 s passed).
pub fn wait_ready() {
    for _ in 0..1000 {
        if WM.lock().is_some() {
            return;
        }
        sched::sleep_ms(10);
    }
}

// ---- the WM thread ------------------------------------------------------------------

fn wm_main(display: Box<dyn Display>) {
    let (w, h) = display.size();
    let t0 = crate::hal::now_ns();
    let fonts = text::FontSet::new(&text::FontData {
        regular: font("fonts/NotoSans-Regular.ttf"),
        bold: font("fonts/NotoSans-Bold.ttf"),
        mono: &[],
        thai: font("fonts/NotoSansThai-Regular.ttf"),
        thai_bold: font("fonts/NotoSansThai-Bold.ttf"),
        cjk: Some(|| font("fonts/NotoSansCJK-Regular.otf")),
    });
    let mut wm = Wm {
        display,
        screens: Vec::new(),
        places: Vec::new(),
        sizes: [None; abi::config::MAX_SCREENS],
        w: w as i32,
        h: h as i32,
        windows: Vec::new(),
        focus: None,
        cx: w as i32 / 2,
        cy: h as i32 / 2,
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
        accent: 0,
        fonts,
        lang: 0,
        clipboard: String::new(),
        timers: Vec::new(),
        last_click: (0, 0, 0, 0),
        frames: 0,
        stats: abi::WmStats::default(),
        last_frame: 0,
        last_input: crate::hal::now_ns(),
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
        notes: notify::Notes::default(),
        lock: None,
        gui_alone: false,
    };
    wm.start_screens();
    // Show the boot splash first (before the slower wallpaper load), so the
    // screen is never black while the window server starts.
    if let Some(img) = crate::splash::take_image() {
        let px = wallpaper::from_image(&img, wm.w, wm.h);
        wm.boot = Some(bootscreen::BootScreen::new(px, wm.w, wm.h, crate::hal::now_ns(), "Starting Ochre…", false));
        wm.damage_all();
        wm.compose();
    }
    wm.apply_settings();
    wm.setup_cursor();
    wm.damage_all();
    klog!("wm: {}x{} on {} (64-bit colour), ready in {} ms", w, h, wm.display.name(), (crate::hal::now_ns() - t0) / 1_000_000);
    *WM.lock() = Some(wm);
    crate::log::CONSOLE_ECHO.store(false, Ordering::Relaxed);

    loop {
        if PANICKED.load(Ordering::Relaxed) {
            sched::sleep_ms(1000);
            continue;
        }
        let deadline;
        {
            let mut g = WM.lock();
            let wm = g.as_mut().unwrap();
            PENDING.store(false, Ordering::Release);
            if SCREENS_CHANGED.swap(false, Ordering::AcqRel) {
                wm.look_at_screens();
            }
            while let Some(e) = input::pop() {
                wm.handle_input(e);
            }
            let now = crate::hal::now_ns();
            wm.run_timers(now);
            wm.tick_lock();
            wm.lock_when_idle(now);
            wm.look_for_shade();
            wm.look_for_bar();
            wm.look_under_carried();
            wm.tell_news();
            let animating = wm.is_animating();
            if (wm.is_damaged() || animating) && now >= wm.last_frame + FRAME_NS {
                wm.tick_anims(now);
                wm.compose();
                wm.last_frame = now;
            }
            let next_frame = if !wm.is_damaged() && !wm.is_animating() { u64::MAX } else { wm.last_frame + FRAME_NS };
            let next_timer = wm.timers.iter().map(|t| t.next).min().unwrap_or(u64::MAX);
            deadline = next_frame.min(next_timer).min(now + 1_000_000_000);
        }
        WQ.wait_until_timeout(Some(deadline), || PENDING.load(Ordering::Acquire));
    }
}

// ---- syscalls -----------------------------------------------------------------------

pub fn syscall(num: usize, a: [usize; 6]) -> Result<isize, isize> {
    use abi::sys;
    let p = proc::current_process().ok_or(-err::EINVAL)?;
    match num {
        sys::EVENT_WAIT => return event_wait(&p, a[0], a[1]),
        sys::CLIP_GET => {
            let s = WM.lock().as_ref().map(|w| w.clipboard.clone()).unwrap_or_default();
            let n = text::floor_char(&s, s.len().min(a[1]));
            user::copy_to_user(a[0], &s.as_bytes()[..n])?;
            return Ok(n as isize);
        }
        sys::WM_STATS => {
            let st = WM.lock().as_ref().map(|w| w.stats).ok_or(-err::ENODEV)?;
            user::write_val(a[0], &st)?;
            return Ok(0);
        }
        sys::SCREEN_INFO => {
            let g = WM.lock();
            let wm = g.as_ref().ok_or(-err::ENODEV)?;
            let i = abi::ScreenInfo {
                width: wm.w as u32,
                height: wm.h as u32,
                cursor_x: wm.cx,
                cursor_y: wm.cy,
                flags: wm.hw_cursor as u32 | (wm.display.is_fixed() as u32) << 1,
                refresh: 60,
            };
            drop(g);
            user::write_val(a[0], &i)?;
            return Ok(0);
        }
        sys::NOTIFY => {
            let (title, body, mut action) = notify_args(&a)?;
            // The action would run outside of the sandbox of the program.
            if p.sandbox.lock().is_some() {
                action.clear();
            }
            let quiet = crate::config::get(abi::config::DND) == 1;
            let who = permission::who();
            let mut g = WM.lock();
            let wm = g.as_mut().ok_or(-err::ENODEV)?;
            let now = crate::hal::now_ns();
            let id = wm.notes.post(p.pid, p.cred(), who, &p.name, &title, &body, &action, now).map_err(|_| {
                klog!("wm: notify rate limited (pid {} {})", p.pid, p.name);
                -err::EAGAIN
            })?;
            klog!("wm: notify {}\"{}\" from {}", if quiet { "(quiet) " } else { "" }, title, p.name);
            wm.tell_desktop(Event { kind: ev::NOTIFICATIONS_CHANGED, code: if quiet { 0 } else { id }, ..Default::default() });
            drop(g);
            kick();
            return Ok(id as isize);
        }
        sys::NOTIFY_LIST => {
            permission::check(NOTICES)?;
            let s = WM.lock().as_ref().map(|w| w.notes.text()).unwrap_or_default();
            let n = text::floor_char(&s, s.len().min(a[1]));
            user::copy_to_user(a[0], &s.as_bytes()[..n])?;
            return Ok(s.len() as isize);
        }
        sys::NOTIFY_CLEAR => {
            let is_own = WM.lock().as_ref().and_then(|w| w.notes.poster(a[0] as u32).cloned()).is_some_and(|who| permission::is_from_caller(&who));
            if !is_own {
                permission::check(NOTICES)?;
            }
            let mut g = WM.lock();
            let wm = g.as_mut().ok_or(-err::ENODEV)?;
            if wm.notes.clear(a[0] as u32) {
                wm.tell_desktop(Event { kind: ev::NOTIFICATIONS_CHANGED, ..Default::default() });
            }
            return Ok(0);
        }
        sys::NOTIFY_OPEN => {
            let mut g = WM.lock();
            let wm = g.as_mut().ok_or(-err::ENODEV)?;
            wm.check_desktop(p.pid)?;
            let (action, cred, who) = wm.notes.action(a[0] as u32).ok_or(-err::ENOENT)?;
            wm.notes.clear(a[0] as u32);
            wm.tell_desktop(Event { kind: ev::NOTIFICATIONS_CHANGED, ..Default::default() });
            drop(g);
            run_action(&action, cred, who);
            return Ok(0);
        }
        sys::UNLOCK => {
            let pw = user::read_bytes(a[0], a[1].min(abi::user::MAX_PASSWORD + 1))?;
            let mut g = WM.lock();
            let wm = g.as_mut().ok_or(-err::ENODEV)?;
            wm.check_desktop(p.pid)?;
            let lock = wm.lock.as_mut().ok_or(-err::EINVAL)?;
            return if lock.check(pw) { Ok(0) } else { Err(-err::EAGAIN) };
        }
        sys::WIN_SNAPSHOT => {
            let (w, h) = (a[2].min(4096) as i32, a[3].min(4096) as i32);
            let mut g = WM.lock();
            let wm = g.as_mut().ok_or(-err::ENODEV)?;
            wm.check_desktop(p.pid)?;
            let (px, pw, ph) = wm.snapshot(a[0] as u32).ok_or(-err::EBADF)?;
            drop(g);
            if w < 2 || h < 2 {
                return Err(-err::EINVAL);
            }
            let (px, pw, ph) = shrink(px, pw, ph, w, h);
            user::write_slice(a[1], &px)?;
            return Ok(((pw << 16) | ph) as isize);
        }
        sys::LOCK_SCREEN => {
            let mut g = WM.lock();
            let wm = g.as_mut().ok_or(-err::ENODEV)?;
            wm.lock_screen();
            drop(g);
            kick();
            return Ok(0);
        }
        sys::SCREEN_CAPTURE => {
            permission::check(SCREEN)?;
            let g = WM.lock();
            let wm = g.as_ref().ok_or(-err::ENODEV)?;
            let n = (wm.w * wm.h) as usize;
            if a[1] < n {
                return Err(-err::EINVAL);
            }
            let copy = wm.screens[0].back.clone();
            drop(g);
            user::write_slice(a[0], &copy)?;
            return Ok(n as isize);
        }
        sys::SCREENS => {
            let all: Vec<abi::ScreenPlace> = {
                let g = WM.lock();
                let wm = g.as_ref().ok_or(-err::ENODEV)?;
                let place = |(i, s): (usize, &Screen)| abi::ScreenPlace { output: s.output, main: (i == 0) as u32, rect: s.rect, room: wm.room_of(i) };
                wm.screens.iter().enumerate().map(place).collect()
            };
            user::write_slice(a[0], &all[..all.len().min(a[1])])?;
            return Ok(all.len() as isize);
        }
        sys::DRAG_START => {
            let kind = u32::try_from(a[1]).map_err(|_| -err::EINVAL)?;
            // What is too long is refused, not cut: half a text or fewer files are no help.
            if a[3] > abi::drag::MAX {
                return Err(-err::E2BIG);
            }
            let data = String::from_utf8(user::read_bytes(a[2], a[3])?).map_err(|_| -err::EINVAL)?;
            carry::check(kind, &data)?;
            let mut g = WM.lock();
            let wm = g.as_mut().ok_or(-err::ENODEV)?;
            wm.carry(p.pid, a[0] as u32, kind, data)?;
            drop(g);
            kick();
            return Ok(0);
        }
        sys::DRAG_TAKE => {
            let mut g = WM.lock();
            let wm = g.as_mut().ok_or(-err::ENODEV)?;
            wm.get_owned(a[0] as u32, p.pid)?;
            let len = wm.dropped.as_ref().filter(|d| d.0 == a[0] as u32).ok_or(-err::ENOENT)?.1.len();
            let data = if len <= a[2] { wm.dropped.take() } else { None };
            drop(g);
            if let Some((_, data)) = data {
                user::copy_to_user(a[1], data.as_bytes())?;
            }
            return Ok(len as isize);
        }
        sys::SCREEN_PART => {
            let r: Rect = user::read_val(a[0])?;
            permission::check(SCREEN)?;
            let g = WM.lock();
            let wm = g.as_ref().ok_or(-err::ENODEV)?;
            if r.is_empty() || screens::around(&wm.places).intersect(&r) != r || a[2] < (r.w * r.h) as usize {
                return Err(-err::EINVAL);
            }
            let mut out = alloc::vec![0 as Px; (r.w * r.h) as usize];
            for s in &wm.screens {
                let c = s.rect.intersect(&r);
                for y in c.y..c.bottom() {
                    let from = ((y - s.rect.y) * s.rect.w + c.x - s.rect.x) as usize;
                    let to = ((y - r.y) * r.w + c.x - r.x) as usize;
                    out[to..to + c.w as usize].copy_from_slice(&s.back[from..from + c.w as usize]);
                }
            }
            drop(g);
            user::write_slice(a[1], &out)?;
            return Ok(out.len() as isize);
        }
        sys::PRESS_KEY => {
            let [code, ch, held, ..] = a.map(|v| u32::try_from(v).unwrap_or(u32::MAX));
            let is_key = (key::A..key::LCTRL).contains(&code) || code == 0 && ch != 0;
            if !is_key || char::from_u32(ch).is_none() || held & !u32::from(mods::SHIFT | mods::CTRL | mods::ALT) != 0 {
                return Err(-err::EINVAL);
            }
            permission::check(INPUT)?;
            let g = WM.lock();
            let wm = g.as_ref().ok_or(-err::ENODEV)?;
            if wm.only().is_some() {
                return Err(-err::EBUSY);
            }
            let (id, owner) = wm.focus.and_then(|f| wm.get(f)).map(|w| (w.id, w.pid)).ok_or(-err::ENOENT)?;
            // What an administrator has opened is for the hands of the user.
            if !permission::who().is_user() {
                proc::may_signal(owner)?;
            }
            for kind in [ev::KEY_DOWN, ev::KEY_UP] {
                wm.send(id, Event { kind, code, ch, mods: held as u16, ..Default::default() });
            }
            return Ok(0);
        }
        sys::WM_CONFIG if a[0] == abi::wm::RELOAD_WALLPAPER => permission::check(SETTINGS)?,
        sys::WM_CONFIG if a[0] == abi::wm::CLOSE => {
            // The desktop closes windows of root, too.
            let owner = WM.lock().as_ref().and_then(|wm| wm.get(a[1] as u32).map(|w| w.pid));
            if let Some(owner) = owner.filter(|_| !permission::who().is_user()) {
                proc::may_end(owner)?;
            }
        }
        _ => {}
    }
    let mut g = WM.lock();
    let wm = g.as_mut().ok_or(-err::ENODEV)?;
    let r = match num {
        sys::WIN_CREATE => {
            let mut wc: WinCreate = user::read_val(a[0])?;
            // The desktop answers questions about programs, so it cannot be one.
            if !permission::who().is_user() {
                wc.flags &= !win::DESKTOP;
            }
            let title = user::read_str(wc.title_ptr, wc.title_len.min(256)).unwrap_or_default();
            let (id, va, stride, cap) = wm.create(p.pid, &p.name, &title, &wc, Some(&p))?;
            wc.out_id = id;
            wc.out_buf = va;
            wc.out_stride = stride as u32;
            wc.out_cap = cap;
            user::write_val(a[0], &wc)?;
            Ok(0)
        }
        sys::WIN_PRESENT => {
            let id = a[0] as u32;
            let r: Rect = if a[1] != 0 { user::read_val(a[1])? } else { Rect::new(0, 0, i32::MAX / 2, i32::MAX / 2) };
            let w = wm.get_owned(id, p.pid)?;
            let first = !w.presented;
            if first {
                wm.first_present(id);
            }
            let w = wm.get(id).unwrap();
            if !w.minimized {
                // The buffer holds the whole window, title bar included.
                let c = w.rect;
                let d = Rect::new(c.x.saturating_add(r.x.max(0)), c.y.saturating_add(r.y.max(0)), r.w, r.h).intersect(&c);
                wm.add_damage(d);
            }
            Ok(0)
        }
        sys::WIN_DESTROY => {
            wm.get_owned(a[0] as u32, p.pid)?;
            wm.destroy(a[0] as u32);
            Ok(0)
        }
        sys::WIN_SET_TITLE => {
            let t = user::read_str(a[1], a[2].min(256))?;
            let w = wm.get_owned_mut(a[0] as u32, p.pid)?;
            w.title = t;
            wm.news = true;
            Ok(0)
        }
        sys::WIN_MOVE => {
            let id = a[0] as u32;
            wm.get_owned(id, p.pid)?;
            wm.move_window(id, a[1] as i32, a[2] as i32);
            Ok(0)
        }
        sys::WIN_RESIZE => {
            let id = a[0] as u32;
            wm.get_owned(id, p.pid)?;
            wm.resize_client(id, a[1] as i32, a[2] as i32).map(|_| 0)
        }
        sys::WIN_GLASS => {
            let r: Rect = user::read_val(a[1])?;
            let w = wm.get_owned_mut(a[0] as u32, p.pid)?;
            let old = w.paint_rect();
            w.glass = Some((r, (a[2] as i32).clamp(0, MAX_RADIUS as i32)));
            let new = w.paint_rect();
            wm.add_damage(old);
            wm.add_damage(new);
            Ok(0)
        }
        sys::WIN_HEADER => {
            let mut header = alloc::vec![[0i32; 2]; a[2].min(MAX_HEADER)];
            for (i, h) in header.iter_mut().enumerate() {
                *h = user::read_val(a[1] + i * core::mem::size_of::<[i32; 2]>())?;
            }
            wm.get_owned_mut(a[0] as u32, p.pid)?.header = header;
            Ok(0)
        }
        sys::WIN_ICON => {
            let r: Rect = user::read_val(a[1])?;
            wm.check_desktop(p.pid)?;
            wm.get_mut(a[0] as u32).ok_or(-err::EBADF)?.icon = Some(r);
            Ok(0)
        }
        sys::WIN_SET_CURSOR => {
            let shape = a[1] as u32;
            if shape >= abi::cursor::COUNT {
                return Err(-err::EINVAL);
            }
            wm.get_owned_mut(a[0] as u32, p.pid)?.cursor = shape;
            wm.update_shape();
            Ok(0)
        }
        sys::DRAG_ANSWER => {
            wm.get_owned(a[0] as u32, p.pid)?;
            wm.carry_answer(a[0] as u32, u32::try_from(a[1]).map_err(|_| -err::EINVAL)?)?;
            Ok(0)
        }
        sys::CLIP_SET => {
            let b = user::read_bytes(a[0], a[1].min(256 * 1024))?;
            wm.clipboard = String::from_utf8_lossy(&b).into_owned();
            Ok(0)
        }
        sys::WIN_INFO => {
            let infos: Vec<abi::WinInfo> = wm
                .windows
                .iter()
                .map(|w| {
                    let mut i = abi::WinInfo { id: w.id, pid: w.pid, rect: w.rect, flags: w.flags, minimized: w.minimized as u32, ..Default::default() };
                    (i.focused, i.maximized) = ((wm.focus == Some(w.id)) as u32, w.maximized.is_some() as u32);
                    let (t, a) = (w.title.as_bytes(), w.app.as_bytes());
                    let (n, m) = (t.len().min(63), a.len().min(31));
                    i.title[..n].copy_from_slice(&t[..n]);
                    i.app[..m].copy_from_slice(&a[..m]);
                    i
                })
                .collect();
            drop(g);
            let n = infos.len().min(a[1]);
            user::write_slice(a[0], &infos[..n])?;
            return Ok(n as isize);
        }
        sys::TIMER_SET => {
            let id = a[0] as u32;
            wm.timers.retain(|t| !(t.pid == p.pid && t.id == id));
            if a[1] > 0 {
                if wm.timers.iter().filter(|t| t.pid == p.pid).count() >= MAX_TIMERS_PER_PROCESS {
                    return Err(-err::EAGAIN);
                }
                let iv = (a[1] as u64).saturating_mul(1_000_000);
                wm.timers.push(Timer { pid: p.pid, id, interval: iv, next: crate::hal::now_ns().saturating_add(iv) });
            }
            Ok(0)
        }
        sys::WM_CONFIG => {
            use abi::wm as op;
            let id = a[1] as u32;
            let for_all = match a[0] {
                op::RELOAD_WALLPAPER => true,
                // Not those that no list shows: hiding the lock's window would leave nothing to unlock with.
                op::ACTIVATE | op::MINIMIZE => wm.get(id).is_some_and(|w| w.is_listed()),
                // Who may end a program may ask its window to close, too.
                op::CLOSE => wm.get(id).is_some_and(|w| w.is_listed() && proc::may_signal(w.pid).is_ok()),
                _ => false,
            };
            if !for_all && wm.get_owned(id, p.pid).is_err() {
                wm.check_desktop(p.pid)?;
            }
            match a[0] {
                op::ACTIVATE => wm.activate(id),
                op::MINIMIZE => wm.minimize(id),
                op::RELOAD_WALLPAPER => {
                    wm.wallpaper_kind = [-1; 4];
                    wm.apply_settings();
                    wm.damage_all();
                }
                op::TOGGLE_MAXIMIZED => wm.toggle_maximize(id),
                op::CLOSE => wm.send(id, Event { kind: ev::CLOSE, ..Default::default() }),
                op::TOGGLE_ON_TOP => {
                    if let Some(w) = wm.get_mut(id) {
                        w.flags ^= win::TOPMOST;
                    }
                    wm.raise(id);
                    wm.set_focus(Some(id));
                }
                op::LOWER => wm.lower(id),
                op::SHOW_DESKTOP => wm.show_desktop(),
                op::DRAG => wm.drag_by_program(id),
                _ => return Err(-err::EINVAL),
            }
            Ok(0)
        }
        _ => Err(-err::ENOSYS),
    };
    drop(g);
    kick();
    r
}

/// The strings of `NOTIFY`: (title, body, action), each within its limit
/// (`EINVAL` past it; the title must not be empty).
fn notify_args(a: &[usize; 6]) -> Result<(String, String, String), isize> {
    // Up to 4 bytes a character.
    if a[1] == 0 || a[1] > notify::MAX_TITLE * 4 || a[3] > notify::MAX_BODY * 4 || a[5] > notify::MAX_ACTION {
        return Err(-err::EINVAL);
    }
    let title = user::read_str(a[0], a[1])?;
    let body = if a[3] > 0 { user::read_str(a[2], a[3])? } else { String::new() };
    let action = if a[5] > 0 { user::read_str(a[4], a[5])? } else { String::new() };
    if title.chars().count() > notify::MAX_TITLE || body.chars().count() > notify::MAX_BODY {
        return Err(-err::EINVAL);
    }
    Ok((title, body, action))
}

fn event_wait(p: &alloc::sync::Arc<proc::Process>, out: usize, timeout: usize) -> Result<isize, isize> {
    let deadline = if timeout == usize::MAX { None } else { Some(crate::hal::now_ns().saturating_add((timeout as u64).saturating_mul(1_000_000))) };
    let mut ev = None;
    p.event_wq.wait_until_timeout(deadline, || {
        ev = p.events.lock().pop_front();
        ev.is_some()
    });
    match ev {
        Some(e) => {
            user::write_val(out, &e)?;
            Ok(1)
        }
        None => Ok(0),
    }
}

// ---- window management ----------------------------------------------------------------

/// Height of the bar as the settings want it.
fn bar_height() -> i32 {
    win::bar_height(crate::config::get(abi::config::BAR_SIZE))
}

fn bar_is_at_top() -> bool {
    crate::config::get(abi::config::BAR_TOP) == 1
}

/// Whether there is memory to decode this picture. A large one takes hundreds of MB, and the kernel
/// stops where it cannot get what it needs. The space stays in the heap for the decoder.
fn fits(data: &[u8]) -> bool {
    /// 8 for the pixels of the file and 8 for those it becomes.
    const FOR_A_PIXEL: usize = 16;
    let Some((w, h)) = image::dimensions(data) else { return false };
    let bytes = (w as usize).saturating_mul(h as usize).saturating_mul(FOR_A_PIXEL);
    bytes <= frame::free_for_programs() / 2 && Vec::<u8>::new().try_reserve_exact(bytes).is_ok()
}

impl Wm {
    fn work_area(&self) -> Rect {
        let stays = crate::config::get(abi::config::BAR_HIDES) == 0;
        let bar = if stays && self.windows.iter().any(|w| w.flags & win::DOCK != 0) { bar_height() } else { 0 };
        Rect::new(0, if bar_is_at_top() { bar } else { 0 }, self.w, self.h - bar)
    }

    /// What a screen has for windows: the bar is only on the main one.
    fn room_of(&self, screen: usize) -> Rect {
        if screen == 0 { self.work_area() } else { self.places[screen] }
    }

    /// The screens as they are when the window server starts, without any windows.
    fn start_screens(&mut self) {
        self.display.look_again();
        self.lay_out();
        for s in &mut self.screens {
            s.wallpaper = Arc::new(alloc::vec![color::OPAQUE; s.back.len()]);
            s.backdrop = Arc::new(wallpaper::Backdrop::new(&s.wallpaper, s.rect.w, s.rect.h));
        }
    }

    /// Put the bar where it is seen, or out of the screen while nobody uses it.
    fn look_for_bar(&mut self) {
        let Some(bar) = self.windows.iter().find(|w| w.flags & win::DOCK != 0 && w.presented) else { return };
        let (id, y, high, desktop) = (bar.id, bar.rect.y, bar.rect.h, bar.pid);
        let top = bar_is_at_top();
        let (home, away) = if top { (0, -high) } else { (self.h - high, self.h) };
        let target = self.bar_glide.as_ref().map_or(y, |g| g.ty);
        let shown = crate::config::get(abi::config::BAR_HIDES) == 0 || {
            // It comes when the pointer touches the edge, and stays while the pointer is near.
            let near = if target == home { high + 8 } else { 2 };
            let far = if screens::at(&self.places, self.cx, self.cy) != 0 {
                i32::MAX
            } else if top {
                self.cy
            } else {
                self.h - 1 - self.cy
            };
            far < near || self.switching || self.windows.iter().any(|w| w.pid == desktop && w.flags & win::POPUP != 0 && !w.minimized)
        };
        let wanted = if shown { home } else { away };
        if wanted == target {
            return;
        }
        if self.effects {
            self.bar_glide = Some(Glide { id, x: 0.0, y: y as f32, tx: 0, ty: wanted, last: crate::hal::now_ns() });
        } else {
            self.bar_glide = None;
            self.move_window(id, 0, wanted);
        }
    }

    /// The brightness and the colors that the settings want at this time of the day.
    fn look_for_shade(&mut self) {
        let minute = (crate::time::local_time() / 60 % 1440) as i64;
        let now = shade::now(crate::config::get, minute);
        if now != self.shade {
            self.shade = now;
            self.screens.iter_mut().for_each(|s| s.shaded = Vec::new());
            self.damage_all();
        }
    }

    fn desktop(&self) -> Option<&Window> {
        self.windows.iter().find(|w| w.flags & win::DESKTOP != 0)
    }

    /// What only the desktop program may do.
    fn check_desktop(&self, pid: u32) -> Result<(), isize> {
        self.desktop().filter(|d| d.pid == pid).map(|_| ()).ok_or(-err::EPERM)
    }

    fn tell_desktop(&self, mut e: Event) {
        if let Some(d) = self.desktop()
            && let Some(p) = proc::get(d.pid)
        {
            e.window = d.id;
            p.push_event(e);
        }
    }

    /// Tell the desktop once about everything that happened to the windows.
    fn tell_news(&mut self) {
        static LAYOUT: AtomicU32 = AtomicU32::new(0);
        let l = input::LAYOUT.load(Ordering::Relaxed);
        if core::mem::take(&mut self.news) | (LAYOUT.swap(l, Ordering::Relaxed) != l) {
            self.tell_desktop(Event { kind: ev::WINDOWS_CHANGED, ..Default::default() });
        }
    }

    fn get(&self, id: u32) -> Option<&Window> {
        self.windows.iter().find(|w| w.id == id)
    }
    fn get_mut(&mut self, id: u32) -> Option<&mut Window> {
        self.windows.iter_mut().find(|w| w.id == id)
    }
    fn get_owned(&self, id: u32, pid: u32) -> Result<&Window, isize> {
        self.get(id).filter(|w| w.pid == pid).ok_or(-err::EBADF)
    }
    fn get_owned_mut(&mut self, id: u32, pid: u32) -> Result<&mut Window, isize> {
        self.get_mut(id).filter(|w| w.pid == pid).ok_or(-err::EBADF)
    }

    fn add_damage(&mut self, r: Rect) {
        for s in &mut self.screens {
            s.add_damage(&r);
        }
    }

    fn is_damaged(&self) -> bool {
        self.screens.iter().any(|s| !s.damage.is_empty())
    }

    fn damage_window(&mut self, id: u32) {
        if let Some(w) = self.get(id) {
            let r = w.paint_rect();
            self.add_damage(r);
        }
    }

    pub fn damage_all(&mut self) {
        for s in &mut self.screens {
            s.damage.clear();
            s.damage.push(s.rect);
        }
    }

    fn apply_settings(&mut self) {
        let tv = crate::config::get(abi::config::THEME);
        let own = crate::config::get(abi::config::ACCENT);
        self.accent = if own & abi::config::OWN_COLOR != 0 { color::hex((own & 0xff_ffff) as u32) } else { gfx::theme_from_config(tv).accent };
        self.dark = tv & 1 != 0;
        self.lang = crate::config::get(abi::config::LANGUAGE) as u32;
        self.mouse_speed = crate::config::get(abi::config::MOUSE_SPEED).clamp(1, 10) as i32;
        self.effects = crate::config::get(abi::config::EFFECTS) != 0;
        let wk = [abi::config::WALLPAPER, abi::config::PICTURE_FIT, abi::config::GROUND, abi::config::PICTURE_DIM].map(crate::config::get);
        if wk != self.wallpaper_kind {
            self.wallpaper_kind = wk;
            self.screens.iter_mut().for_each(|s| s.wallpaper = Arc::default());
            self.load_wallpapers();
        }
    }
}

impl Size {
    /// The picture behind everything, and the blurred one.
    fn load_wallpaper(&self, [kind, fit, ground, dim]: [i64; 4]) -> (Vec<Px>, wallpaper::Backdrop) {
        let t0 = crate::hal::now_ns();
        let mut wp = None;
        // Built-in wallpapers and the user's picture are image files; the
        // procedural renderer is only a fallback when the files are missing.
        let ground = color::hex(ground as u32) | color::OPAQUE;
        let fit = if kind >= 100 { fit } else { 0 };
        let files: Vec<String> = if kind == abi::config::PLAIN {
            wp = Some(alloc::vec![ground; (self.w * self.h) as usize]);
            Vec::new()
        } else if kind >= 100 {
            alloc::vec![String::from("/home/wallpaper.png"), String::from("/home/wallpaper.bmp")]
        } else {
            wallpaper::file_for(kind).into_iter().collect()
        };
        for f in files {
            let Ok(data) = crate::fs::read_file(&f) else { continue };
            if !fits(&data) {
                klog!("wm: no memory for the picture {}", f);
                continue;
            }
            if let Ok((iw, ih, px)) = image::decode_png64(&data) {
                wp = Some(wallpaper::fitted(&px, iw as i32, ih as i32, self.w, self.h, fit, ground));
            } else if let Ok(img) = image::decode(&data)
                && fit != 0
            {
                let px: Vec<Px> = img.pixels.iter().map(|p| color::argb8(*p)).collect();
                wp = Some(wallpaper::fitted(&px, img.width as i32, img.height as i32, self.w, self.h, fit, ground));
            } else if let Ok(img) = image::decode(&data) {
                wp = Some(wallpaper::from_image(&img, self.w, self.h));
            }
            if wp.is_some() {
                break;
            }
        }
        let mut picture = wp.unwrap_or_else(|| wallpaper::render(if kind >= 100 { 0 } else { kind }, self.w, self.h));
        if dim > 0 {
            let less = [256 * (100 - dim.min(100) as u32) / 100; 3];
            picture.iter_mut().for_each(|p| *p = shade::shaded(*p, &less));
        }
        let backdrop = wallpaper::Backdrop::new(&picture, self.w, self.h);
        klog!("wm: wallpaper {} ready in {} ms", kind, (crate::hal::now_ns() - t0) / 1_000_000);
        (picture, backdrop)
    }
}

impl Wm {
    /// Makes the pictures behind everything for the screens that have none.
    fn load_wallpapers(&mut self) {
        if self.wallpaper_kind[0] < 0 {
            // The settings have not said yet which one.
            return;
        }
        for i in 0..self.screens.len() {
            let Rect { w, h, .. } = self.screens[i].rect;
            let has = |s: &Screen| s.wallpaper.len() == (w * h) as usize;
            if has(&self.screens[i]) {
                continue;
            }
            // Two screens of the same size share them.
            let same = self.screens.iter().find(|s| (s.rect.w, s.rect.h) == (w, h) && has(s));
            (self.screens[i].wallpaper, self.screens[i].backdrop) = match same {
                Some(s) => (s.wallpaper.clone(), s.backdrop.clone()),
                None => {
                    let (picture, backdrop) = Size { w, h }.load_wallpaper(self.wallpaper_kind);
                    (Arc::new(picture), Arc::new(backdrop))
                }
            };
        }
    }

    /// Gives the screens their places by the outputs that are in use and by the settings. Windows
    /// stay on their screens; those whose screen is gone come to the main one.
    fn lay_out(&mut self) {
        let outputs: Vec<(u32, (i32, i32))> = self.display.outputs().iter().map(|(o, (w, h))| (*o, (*w as i32, *h as i32))).collect();
        let new = screens::arrange(&outputs, crate::config::get(abi::config::SCREEN_ORDER), crate::config::get(abi::config::SCREEN_MAIN));
        if new.is_empty() || new.iter().copied().eq(self.screens.iter().map(|s| (s.output, s.rect))) {
            return;
        }
        // The panic console writes to the framebuffer, which may have moved.
        if let Some((p, s)) = self.display.linear_fb() {
            *PANIC_FB.lock() = Some((p as usize, s, new[0].1.w as usize, new[0].1.h as usize));
        }
        let before: Vec<(u32, Rect, Rect)> = self.screens.iter().map(|s| (s.output, s.rect, s.filled)).collect();
        let was = core::mem::replace(&mut self.places, new.iter().map(|p| p.1).collect());
        let mut old = core::mem::take(&mut self.screens);
        for &(output, rect) in &new {
            let same = old.iter().position(|s| s.output == output && (s.rect.w, s.rect.h) == (rect.w, rect.h));
            self.screens.push(match same {
                Some(i) => Screen { rect, ..old.swap_remove(i) },
                None => Screen::new(output, rect),
            });
        }
        drop(old);
        let main = self.places[0];
        let main_resized = was.first().is_none_or(|m| (m.w, m.h) != (main.w, main.h));
        (self.w, self.h) = (main.w, main.h);
        SCREEN_W.store(main.w as u32, Ordering::Relaxed);
        SCREEN_H.store(main.h as u32, Ordering::Relaxed);
        self.load_wallpapers();
        // Nothing goes on at a place that is another one now.
        self.end_carry();
        (self.drag, self.glide, self.snap, self.corner) = (None, None, None, None);
        self.anims.clear();

        // Where the screen before[i] is now, and whether it is the same but for its place.
        let now_at = |i: usize| new.iter().position(|p| p.0 == before[i].0);
        let is_same = |i: usize, to: usize| new[to].0 == before[i].0 && (new[to].1.w, new[to].1.h) == (before[i].1.w, before[i].1.h);
        let from = screens::at(&was, self.cx, self.cy);
        // At the start there were no screens before.
        (self.cx, self.cy) = match was.get(from).and_then(|_| now_at(from)) {
            Some(to) => screens::nearest(&self.places, self.cx - was[from].x + self.places[to].x, self.cy),
            None => (main.w / 2, main.h / 2),
        };
        let desktop = self.desktop().map(|d| d.pid);
        let mut fill = Vec::new();
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            let (id, rect, flags) = (w.id, w.rect, w.flags);
            if flags & WHOLE_SCREEN != 0 {
                // A larger screen needs a larger buffer: the desktop opens its
                // window again when it hears about it.
                if main_resized && (self.resize_client(id, main.w, main.h).is_err() || self.get(id).is_some_and(|d| d.cw != main.w)) {
                    self.send(id, Event { kind: ev::RESIZE, x: main.w, y: main.h, ..Default::default() });
                }
                continue;
            }
            // The parts of the desktop are always on the main screen.
            let (from, to) = if desktop == Some(w.pid) && !w.framed() {
                (0, 0)
            } else {
                let from = screens::of_window(&was, &rect);
                (from, now_at(from).unwrap_or(0))
            };
            let (a, b) = (was[from], self.places[to]);
            let stays = is_same(from, to) || (from, to, main_resized) == (0, 0, false);
            let top = if flags & win::DOCK == 0 { self.room_of(to).y } else { 0 };
            let place = |r: Rect| {
                if stays {
                    return r.offset(b.x - a.x, 0);
                }
                let r = screens::moved(&r, &a, &b, bar_height() + 40);
                Rect { y: r.y.max(top), ..r }
            };
            let w = &mut self.windows[i];
            w.rect = place(rect);
            w.maximized = w.maximized.map(place);
            if w.maximized.is_some() {
                fill.push((id, screens::stretched(&rect, &before[from].2, &self.room_of(to))));
            } else if let Some((x, y)) = self.clamp_pos(id, self.windows[i].rect.x, self.windows[i].rect.y) {
                (self.windows[i].rect.x, self.windows[i].rect.y) = (x, y);
            }
        }
        for (id, room) in fill {
            self.fill(id, room);
        }
        for i in 0..self.screens.len() {
            self.screens[i].filled = self.room_of(i);
        }
        self.fill_again();
        if self.hw_cursor {
            self.show_hw_cursor();
        }
        for s in &self.screens {
            klog!("wm: screen {} at {}: {}x{}", s.output, s.rect.x, s.rect.w, s.rect.h);
        }
        self.damage_all();
    }

    /// Monitors were plugged in or pulled out, or want another size.
    fn look_at_screens(&mut self) {
        let before: Vec<u32> = self.screens.iter().map(|s| s.output).collect();
        if !self.display.look_again() {
            return;
        }
        for (output, _) in self.display.outputs() {
            if !before.contains(&output)
                && let Some(Some((w, h))) = self.sizes.get(output as usize).copied()
            {
                self.display.set_mode(output, w, h);
            }
        }
        self.lay_out();
        for p in proc::all() {
            p.push_event(Event { kind: ev::SETTINGS_CHANGED, code: abi::config::RESOLUTION as u32, ..Default::default() });
        }
    }

    /// The screen that shows the most of a rectangle.
    fn screen_of(&self, r: &Rect) -> usize {
        screens::of_window(&self.places, r)
    }

    /// Where a window without a place of its own opens: on the screen of its program, if the user
    /// works with that, or where the pointer is.
    fn screen_for(&self, pid: u32) -> usize {
        match self.focus.and_then(|f| self.get(f)).filter(|w| w.pid == pid && w.framed()) {
            Some(w) => self.screen_of(&w.rect),
            None => screens::at(&self.places, self.cx, self.cy),
        }
    }

    fn show_hw_cursor(&mut self) {
        if let Some(s) = self.screens.get(screens::at(&self.places, self.cx, self.cy)) {
            self.display.move_cursor(s.output, self.cx - s.rect.x, self.cy - s.rect.y);
        }
    }

    fn setup_cursor(&mut self) {
        // The hardware only shows the usual size.
        if !HW_CURSOR.load(Ordering::Relaxed) || draw::cursor_scale() > 1 {
            self.hw_cursor = false;
            return;
        }
        let img = draw::cursor_image(self.shape);
        let hot = draw::cursor_hot(self.shape);
        self.hw_cursor = self.display.set_cursor(&img, (hot.0 as u32, hot.1 as u32));
        if self.hw_cursor {
            self.show_hw_cursor();
        }
    }

    /// A frame full of pixels of one color.
    fn alloc_plain(plain: Px) -> Option<usize> {
        let f = frame::alloc_for_program()?;
        // SAFETY: the frame is nobody else's yet, and the direct map holds all of it.
        unsafe { core::slice::from_raw_parts_mut(crate::mm::p2v(f) as *mut Px, PAGE_SIZE / 8) }.fill(plain);
        Some(f)
    }

    /// Memory for a window's buffer: its pages, the one that stands for those
    /// that are not `shown`, and where the kernel sees them.
    fn alloc_buffer(bytes: usize, plain: Px, shown: impl Fn(usize) -> bool) -> Option<(Vec<usize>, usize, usize)> {
        let pages = bytes.div_ceil(PAGE_SIZE).max(1);
        let spare = if (0..pages).all(&shown) { 0 } else { Self::alloc_plain(plain)? };
        let mut frames = Vec::with_capacity(pages);
        for page in 0..pages {
            match if shown(page) { Self::alloc_plain(plain) } else { Some(spare) } {
                Some(f) => frames.push(f),
                None => {
                    Self::free_buffer(&frames, spare);
                    return None;
                }
            }
        }
        let Some(kva) = kvm::map_frames(&frames, flags::WRITE) else {
            Self::free_buffer(&frames, spare);
            return None;
        };
        Some((frames, spare, kva))
    }

    fn free_buffer(frames: &[usize], spare: usize) {
        frames.iter().filter(|f| **f != spare).for_each(|f| frame::free(*f));
        if spare != 0 {
            frame::free(spare);
        }
    }

    /// Gives a window the pages that it needs to show `cw` x `ch` pixels.
    fn grow_buffer(&mut self, id: u32, cw: i32, ch: i32) -> Result<(), isize> {
        let win = self.get_mut(id).ok_or(-err::EBADF)?;
        if win.spare == 0 {
            return Ok(());
        }
        let shown = shown_pages(win.stride, cw, ch + win.bar());
        let mut new = Vec::new();
        for page in (0..win.frames.len()).filter(|&p| win.frames[p] == win.spare && shown(p)) {
            match Self::alloc_plain(win.plain) {
                Some(f) => new.push((page, f)),
                None => {
                    new.iter().for_each(|n| frame::free(n.1));
                    return Err(-err::ENOMEM);
                }
            }
        }
        if new.is_empty() {
            return Ok(());
        }
        new.iter().for_each(|&(page, f)| win.frames[page] = f);
        kvm::change_frames(win.kva, &new, flags::WRITE);
        if let Some(p) = proc::get(win.pid) {
            p.aspace.lock().change_shared(win.user_va, &new);
        }
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    fn create(
        &mut self,
        pid: u32,
        app: &str,
        title: &str,
        wc: &WinCreate,
        p: Option<&alloc::sync::Arc<proc::Process>>,
    ) -> Result<(u32, usize, i32, usize), isize> {
        let wa = self.room_of(self.screen_for(pid));
        let mut flags = wc.flags;
        if flags & win::DESKTOP != 0 && self.windows.iter().any(|w| w.flags & win::DESKTOP != 0) {
            flags &= !win::DESKTOP; // there is only one desktop
        }
        if flags & win::LOCK != 0 && (self.lock.is_none() || self.check_desktop(pid).is_err()) {
            return Err(-err::EPERM);
        }
        if flags & win::ASK != 0 {
            if !permission::is_asking() || self.check_desktop(pid).is_err() {
                return Err(-err::EPERM);
            }
            // What the user was doing with the mouse ends here.
            self.end_carry();
            (self.drag, self.pressed, self.capture) = (None, None, None);
        }
        let (cw, ch) =
            if flags & WHOLE_SCREEN != 0 { (self.w, self.h) } else { (wc.w.clamp(1, MAX_WINDOW_SIDE) as i32, wc.h.clamp(1, MAX_WINDOW_SIDE) as i32) };
        let resizable = flags & win::RESIZABLE != 0;
        let (stride, rows) = if resizable {
            {
                // As large as it can become on any screen.
                self.places.iter().fold((cw, ch), |(w, h), s| (w.max(s.w), h.max(s.h)))
            }
        } else {
            (cw, ch)
        };
        let framed = flags & (win::BORDERLESS | win::DESKTOP) == 0;
        let bytes = (stride * (rows + if framed { TITLE_H } else { 0 })) as usize * 8;
        // What a growing window shows until its program has drawn it again.
        let plain = if self.dark { color::hex(0x1c1c1e) } else { color::hex(0xd9d9d9) };
        let plain = if framed && flags & win::GLASS == 0 { plain | color::OPAQUE } else { 0 };
        let shown = shown_pages(stride, cw, ch + if framed { TITLE_H } else { 0 });
        let (frames, spare, kva) = Self::alloc_buffer(bytes, plain, shown).ok_or(-err::ENOMEM)?;
        let user_va = match p {
            Some(p) => match p.aspace.lock().map_shared(&frames, flags::WRITE) {
                Ok(v) => v,
                Err(_) => {
                    if kvm::unmap_frames(kva, frames.len()) {
                        Self::free_buffer(&frames, spare);
                    }
                    return Err(-err::ENOMEM);
                }
            },
            None => 0,
        };
        let (ow, oh) = if framed { (cw + 2 * BORDER, ch + TITLE_H + BORDER) } else { (cw, ch) };
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let (x, y) = if flags & WHOLE_SCREEN != 0 {
            (0, 0)
        } else if flags & win::CENTER != 0 || (wc.x < 0 && wc.y < 0) {
            let n = self.windows.iter().filter(|w| w.framed()).count() as i32 % 8;
            (((wa.w - ow) / 2 + n * 28 - 98).max(8) + wa.x, ((wa.h - oh) / 2 + n * 28 - 98).max(8))
        } else {
            (wc.x, wc.y)
        };
        let w = Window {
            id,
            pid,
            app: String::from(app),
            title: String::from(title),
            rect: Rect::new(x, y, ow, oh),
            flags,
            cw,
            ch,
            stride,
            frames,
            spare,
            plain,
            kva,
            minimized: false,
            maximized: None,
            user_va,
            presented: false,
            cursor: abi::cursor::ARROW,
            glass: None,
            header: Vec::new(),
            icon: None,
        };
        let cap = w.frames.len() * PAGE_SIZE;
        self.windows.push(w);
        self.sort_layers();
        if flags & (win::NO_FOCUS | win::DESKTOP) == 0 {
            self.set_focus(Some(id));
        }
        self.news = true;
        Ok((id, user_va, stride, cap))
    }

    /// A window appears with its first picture.
    fn first_present(&mut self, id: u32) {
        let Some(w) = self.get_mut(id) else { return };
        w.presented = true;
        let (r, flags, framed, minimized) = (w.rect, w.flags, w.framed(), w.minimized);
        if flags & win::DESKTOP != 0 {
            klog!("wm: desktop is up");
            if self.lock.is_some() {
                // A desktop that was started again has to show the lock screen.
                self.announce_lock();
            }
        } else if self.effects && !minimized && flags & (win::LOCK | win::ASK) == 0 && (framed || flags & (win::GLASS | win::DOCK) == win::GLASS) {
            let popup = flags & win::POPUP != 0 || !framed;
            self.start_anim(id, anim::Kind::Open, anim::open_from(r, popup), anim::Xf::rest(r), anim::OPEN_NS, None, r.w, r.h);
        }
        self.damage_window(id);
    }

    fn sort_layers(&mut self) {
        self.windows.sort_by_key(|w| w.layer());
    }

    fn destroy(&mut self, id: u32) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        let visible = !self.windows[i].minimized && self.windows[i].presented && self.windows[i].flags & WHOLE_SCREEN == 0;
        if self.effects && visible && (self.windows[i].framed() || self.windows[i].flags & win::GLASS != 0) {
            let r = self.windows[i].rect;
            let popup = self.windows[i].flags & win::POPUP != 0 || !self.windows[i].framed();
            let high = self.windows[i].layer() > 1;
            let rad = self.windows[i].radius();
            // Replace a running open animation; keep its current state as the start.
            let now = crate::hal::now_ns();
            let from = self.anims.iter().find(|a| a.win == id).map(|a| a.current(now)).unwrap_or(anim::Xf::rest(r));
            self.anims.retain(|a| a.win != id);
            if let Some((px, gw, gh)) = self.snapshot(id) {
                let ghost = anim::Ghost { px: Arc::new(px), w: gw, h: gh, rad, high };
                self.start_anim(id, anim::Kind::Close, from, anim::close_to(r, popup), anim::CLOSE_NS, Some(ghost), r.w, r.h);
            }
        } else {
            self.anims.retain(|a| a.win != id);
        }
        let w = self.windows.remove(i);
        let mut unused = true;
        if w.user_va != 0
            && let Some(p) = proc::get(w.pid)
        {
            unused = p.aspace.lock().unmap(w.user_va, w.frames.len() * PAGE_SIZE) != Err(VmError::Busy);
        }
        if kvm::unmap_frames(w.kva, w.frames.len()) && unused {
            Self::free_buffer(&w.frames, w.spare);
        }
        self.add_damage(w.paint_rect());
        if self.capture == Some(id) {
            self.capture = None;
        }
        self.carry_lost(id);
        if self.drag.is_some_and(|d| d.id == id) {
            self.drag = None;
        }
        if self.focus == Some(id) {
            self.focus = None;
            let next = self.windows.iter().rev().find(|w| !w.minimized && w.flags & (win::DESKTOP | win::NO_FOCUS) == 0).map(|w| w.id);
            self.set_focus(next);
        }
        self.news = true;
        self.update_shape();
    }

    fn send(&self, id: u32, mut e: Event) {
        let Some(w) = self.get(id) else { return };
        e.window = id;
        if w.pid == 0 {
            return;
        }
        if let Some(p) = proc::get(w.pid) {
            p.push_event(e);
        }
    }

    fn set_focus(&mut self, id: Option<u32>) {
        let locked_out = |id| self.get(id).is_some_and(|w| w.flags & win::NO_FOCUS != 0 || !self.is_reached(w));
        if self.focus == id || id.is_some_and(locked_out) {
            return;
        }
        if let Some(old) = self.focus {
            self.send(old, Event { kind: ev::BLUR, ..Default::default() });
            self.damage_window(old);
            if self.get(old).is_some_and(|w| w.flags & win::POPUP != 0) {
                self.send(old, Event { kind: ev::CLOSE, ..Default::default() });
            }
        }
        self.focus = id;
        if let Some(new) = id {
            self.send(new, Event { kind: ev::FOCUS, ..Default::default() });
            self.damage_window(new);
            let pid = self.get(new).map(|w| w.pid).unwrap_or(0);
            sched::FOCUS_PID.store(pid, Ordering::Relaxed);
        }
        self.news = true;
    }

    fn raise(&mut self, id: u32) {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            let w = self.windows.remove(i);
            self.windows.push(w);
            self.sort_layers();
            self.damage_window(id);
        }
    }

    fn activate(&mut self, id: u32) {
        if let Some(w) = self.get_mut(id) {
            if w.minimized {
                w.minimized = false;
                let (r, icon) = (w.rect, w.icon);
                self.send(id, Event { kind: ev::MINIMIZE, x: 0, ..Default::default() });
                if self.effects {
                    let target = icon.unwrap_or(Rect::new(self.w / 2 - 20, self.h - 60, 40, 40));
                    let now = crate::hal::now_ns();
                    let from = self.anims.iter().find(|a| a.win == id).map(|a| a.current(now)).unwrap_or(anim::bar_xf(r, target));
                    self.anims.retain(|a| a.win != id);
                    self.start_anim(id, anim::Kind::Restore, from, anim::Xf::rest(r), anim::RESTORE_NS, None, r.w, r.h);
                }
            }
        } else {
            return;
        }
        self.raise(id);
        self.set_focus(Some(id));
    }

    fn minimize(&mut self, id: u32) {
        if let Some(w) = self.get_mut(id) {
            w.minimized = true;
            let (r, icon) = (w.rect, w.icon);
            if self.effects {
                let target = icon.unwrap_or(Rect::new(self.w / 2 - 20, self.h - 60, 40, 40));
                let now = crate::hal::now_ns();
                let from = self.anims.iter().find(|a| a.win == id).map(|a| a.current(now)).unwrap_or(anim::Xf::rest(r));
                self.anims.retain(|a| a.win != id);
                self.start_anim(id, anim::Kind::Minimize, from, anim::bar_xf(r, target), anim::MINIMIZE_NS, None, r.w, r.h);
            }
        } else {
            return;
        }
        self.damage_window(id);
        self.send(id, Event { kind: ev::MINIMIZE, x: 1, ..Default::default() });
        if self.focus == Some(id) {
            let next = self.windows.iter().rev().find(|w| !w.minimized && w.id != id && w.flags & (win::DESKTOP | win::NO_FOCUS) == 0).map(|w| w.id);
            self.set_focus(next);
        }
        self.news = true;
    }

    /// Minimize all windows, or bring back those that this put away.
    fn show_desktop(&mut self) {
        let open: Vec<u32> = self.windows.iter().filter(|w| w.is_listed() && !w.minimized).map(|w| w.id).collect();
        if open.is_empty() {
            for id in core::mem::take(&mut self.put_away) {
                self.activate(id);
            }
        } else {
            open.iter().for_each(|&id| self.minimize(id));
            self.put_away = open;
        }
    }

    /// Move a window by a part of it that is no title bar, while the button is held.
    fn drag_by_program(&mut self, id: u32) {
        if self.buttons & abi::button::LEFT == 0 || self.only().is_some() || self.carried.is_some() {
            return;
        }
        let Some(w) = self.get(id) else { return };
        let start = w.rect;
        self.client_mouse_up(abi::button::LEFT);
        self.capture = None;
        self.drag = Some(Drag { id, kind: DragKind::Move, ox: self.cx - start.x, oy: self.cy - start.y, start });
    }

    /// Where a window may stand (some of it stays reachable).
    fn clamp_pos(&self, id: u32, x: i32, y: i32) -> Option<(i32, i32)> {
        let win = self.get(id)?;
        if !win.framed() {
            return Some((x, y));
        }
        if let [_] = self.places[..] {
            return Some(screens::within_reach(&[self.room_of(0)], win.rect.w, x, y));
        }
        let rooms: Vec<Rect> = (0..self.screens.len()).map(|i| self.room_of(i)).collect();
        Some(screens::within_reach(&rooms, win.rect.w, x, y))
    }

    /// Move a dragged window towards (x, y): smoothly with effects on.
    fn glide_to(&mut self, id: u32, x: i32, y: i32) {
        let Some((tx, ty)) = self.clamp_pos(id, x, y) else { return };
        if !self.effects {
            self.glide = None;
            self.move_window(id, tx, ty);
            return;
        }
        match self.glide.as_mut() {
            Some(g) if g.id == id => {
                g.tx = tx;
                g.ty = ty;
            }
            _ => {
                let r = self.get(id).unwrap().rect;
                self.glide = Some(Glide { id, x: r.x as f32, y: r.y as f32, tx, ty, last: crate::hal::now_ns() });
            }
        }
    }

    fn tick_glide(&mut self, now: u64) {
        self.glide = self.glide.take().and_then(|g| self.glide_on(g, now));
        self.bar_glide = self.bar_glide.take().and_then(|g| self.glide_on(g, now));
    }

    /// Move a window on its way. Returns what is left of the way.
    fn glide_on(&mut self, mut g: Glide, now: u64) -> Option<Glide> {
        self.get(g.id)?;
        let dt = now.saturating_sub(g.last).min(100_000_000) as f32;
        g.last = now;
        // First-order approach: the share of the distance covered this frame.
        let a = dt / (dt + GLIDE_NS);
        g.x += (g.tx as f32 - g.x) * a;
        g.y += (g.ty as f32 - g.y) * a;
        if gfx::g3d::abs(g.tx as f32 - g.x) < 0.75 && gfx::g3d::abs(g.ty as f32 - g.y) < 0.75 {
            self.move_window(g.id, g.tx, g.ty);
            None
        } else {
            self.move_window(g.id, g.x as i32, g.y as i32);
            Some(g)
        }
    }

    fn move_window(&mut self, id: u32, x: i32, y: i32) {
        let Some((nx, ny)) = self.clamp_pos(id, x, y) else { return };
        let win = self.get(id).unwrap();
        let old = win.paint_rect();
        let win = self.get_mut(id).unwrap();
        win.rect.x = nx;
        win.rect.y = ny;
        let new = win.paint_rect();
        self.add_damage(old);
        self.add_damage(new);
    }

    fn resize_client(&mut self, id: u32, cw: i32, ch: i32) -> Result<(), isize> {
        let win = self.get(id).ok_or(-err::EBADF)?;
        let old = win.paint_rect();
        let win = self.get_mut(id).unwrap();
        let cap_px = win.frames.len() * PAGE_SIZE / 8;
        // A window that was made with less than 32 pixels has a stride below that.
        let cw = cw.max(32).min(win.stride);
        let ch = ch.clamp(16, 4096);
        if (win.stride * (ch + win.bar())) as usize > cap_px {
            return Err(-err::ENOMEM);
        }
        self.grow_buffer(id, cw, ch)?;
        let win = self.get_mut(id).unwrap();
        win.cw = cw;
        win.ch = ch;
        if win.framed() {
            win.rect.w = cw + 2 * BORDER;
            win.rect.h = ch + TITLE_H + BORDER;
        } else {
            win.rect.w = cw;
            win.rect.h = ch;
        }
        let new = win.paint_rect();
        self.add_damage(old);
        self.add_damage(new);
        self.send(id, Event { kind: ev::RESIZE, x: cw, y: ch, ..Default::default() });
        Ok(())
    }

    /// Snap a window to `target` (left/right half or the whole work area).
    /// Dragging it away later restores its previous size.
    fn snap_to(&mut self, id: u32, target: Rect) {
        let Some(w) = self.get(id) else { return };
        if w.flags & win::RESIZABLE == 0 {
            return;
        }
        let cur = w.rect;
        let restore = w.maximized.unwrap_or(cur);
        let old = w.paint_rect();
        let screen = self.screen_of(&target);
        self.screens[screen].filled = self.room_of(screen);
        self.fill(id, target);
        if let Some(w) = self.get_mut(id) {
            w.maximized = Some(restore);
        }
        self.add_damage(old);
        if self.effects
            && let Some(nr) = self.get(id).map(|w| w.rect)
        {
            let mut from = anim::Xf::rest(cur);
            from.sx = cur.w as f32 / nr.w.max(1) as f32;
            from.sy = cur.h as f32 / nr.h.max(1) as f32;
            from.opacity = 0.7;
            self.anims.retain(|a| a.win != id);
            self.start_anim(id, anim::Kind::Maximize, from, anim::Xf::rest(nr), anim::MAXIMIZE_NS, None, nr.w, nr.h);
        }
    }

    /// Puts a window over an area, as far as its buffer goes: it may be from a time without a
    /// screen of this size.
    fn fill(&mut self, id: u32, area: Rect) {
        let Some(w) = self.get(id) else { return };
        let most = (w.frames.len() * PAGE_SIZE / 8) as i32 / w.stride.max(1) - w.bar();
        let _ = self.resize_client(id, area.w - 2 * BORDER, (area.h - TITLE_H - BORDER).min(most));
        self.move_window(id, area.x, area.y);
    }

    /// Maximized windows and those at a side fill the room again after it changed.
    fn fill_again(&mut self) {
        for i in 0..self.screens.len() {
            let (wa, old) = (self.room_of(i), self.screens[i].filled);
            self.screens[i].filled = wa;
            let here: Vec<(u32, Rect, bool)> =
                self.windows.iter().filter(|w| w.framed() && self.screen_of(&w.rect) == i).map(|w| (w.id, w.rect, w.maximized.is_some())).collect();
            // No title bar stays under the bar of the system.
            for (id, r, _) in here.iter().filter(|w| w.1.y < wa.y) {
                self.move_window(*id, r.x, wa.y);
            }
            if wa == old || old.is_empty() {
                continue;
            }
            for (id, r, _) in here.iter().filter(|w| w.2) {
                self.fill(*id, screens::stretched(r, &old, &wa));
            }
            self.damage_all();
        }
    }

    fn toggle_maximize(&mut self, id: u32) {
        let Some(w) = self.get(id) else { return };
        let screen = self.screen_of(&w.rect);
        let wa = self.room_of(screen);
        if w.flags & win::RESIZABLE == 0 {
            return;
        }
        let (restore, cur) = (w.maximized, w.rect);
        let old = w.paint_rect();
        match restore {
            Some(r) => {
                self.get_mut(id).unwrap().maximized = None;
                let _ = self.resize_client(id, r.w - 2 * BORDER, r.h - TITLE_H - BORDER);
                self.move_window(id, r.x, r.y);
            }
            None => {
                self.screens[screen].filled = wa;
                self.get_mut(id).unwrap().maximized = Some(cur);
                self.fill(id, wa);
            }
        }
        self.add_damage(old);
        if self.effects
            && let Some(nr) = self.get(id).map(|w| w.rect)
        {
            let mut from = anim::Xf::rest(cur);
            from.sx = cur.w as f32 / nr.w.max(1) as f32;
            from.sy = cur.h as f32 / nr.h.max(1) as f32;
            from.opacity = 0.6;
            self.anims.retain(|a| a.win != id);
            self.start_anim(id, anim::Kind::Maximize, from, anim::Xf::rest(nr), anim::MAXIMIZE_NS, None, nr.w, nr.h);
        }
    }

    /// Send a window to the bottom of its layer (middle click on its title bar).
    fn lower(&mut self, id: u32) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        let w = self.windows.remove(i);
        let layer = w.layer();
        let at = self.windows.iter().position(|o| o.layer() >= layer).unwrap_or(self.windows.len());
        self.windows.insert(at, w);
        self.damage_window(id);
        klog!("wm: lower {}", id);
        let next = self.windows.iter().rev().find(|w| !w.minimized && w.flags & (win::DESKTOP | win::NO_FOCUS) == 0).map(|w| w.id);
        self.set_focus(next);
    }

    // ---- input ----------------------------------------------------------------------

    /// The only kind of window that gets keys and the mouse now: the lock screen, or a question of
    /// the system.
    fn only(&self) -> Option<u32> {
        if self.lock.is_some() {
            return Some(win::LOCK);
        }
        (self.windows.iter().any(|w| w.flags & win::ASK != 0) && permission::is_asking()).then_some(win::ASK)
    }

    fn is_reached(&self, w: &Window) -> bool {
        self.only().is_none_or(|kind| w.flags & kind != 0)
    }

    fn window_at(&self, x: i32, y: i32) -> Option<u32> {
        self.windows.iter().rev().find(|w| w.takes(x, y) && self.is_reached(w)).map(|w| w.id)
    }

    fn handle_input(&mut self, e: InputEvent) {
        self.last_input = crate::hal::now_ns();
        match e {
            InputEvent::MouseRel { dx, dy, wheel } => {
                let s = self.mouse_speed;
                let f = |d: i32| if d.abs() > 6 { d * (s + 3) / 6 } else { d * (s + 5) / 10 };
                let (x, y) = screens::slide(&self.places, (self.cx, self.cy), (self.cx + f(dx), self.cy + f(dy)));
                self.move_cursor(x, y);
                if wheel != 0 {
                    self.wheel(wheel);
                }
            }
            InputEvent::MouseAbs { x, y, wheel } => {
                // All of the desktop is on a tablet.
                let all = screens::around(&self.places);
                let nx = all.x + (x as i64 * (all.w - 1) as i64 / 32767) as i32;
                let ny = all.y + (y as i64 * (all.h - 1) as i64 / 32767) as i32;
                let (nx, ny) = screens::nearest(&self.places, nx, ny);
                self.move_cursor(nx, ny);
                if wheel != 0 {
                    self.wheel(wheel);
                }
            }
            InputEvent::Buttons { buttons } => {
                let buttons = if crate::config::get(abi::config::LEFT_HANDED) == 1 {
                    let has = |bit: u32| buttons & bit != 0;
                    let swapped = if has(abi::button::LEFT) { abi::button::RIGHT } else { 0 } | if has(abi::button::RIGHT) { abi::button::LEFT } else { 0 };
                    buttons & !(abi::button::LEFT | abi::button::RIGHT) | swapped
                } else {
                    buttons
                };
                let changed = buttons ^ self.buttons;
                self.buttons = buttons;
                for bit in [abi::button::LEFT, abi::button::RIGHT, abi::button::MIDDLE] {
                    if changed & bit != 0 {
                        if buttons & bit != 0 { self.mouse_down(bit) } else { self.mouse_up(bit) }
                    }
                }
            }
            InputEvent::Key { code, pressed, mods: m, ch } => self.key(code, pressed, m, ch),
            InputEvent::HWheel { d } => self.wheel_event(ev::HWHEEL, d),
        }
        self.update_shape();
    }

    fn cursor_rect(&self) -> Rect {
        let (hot, times) = (draw::cursor_hot(self.shape), draw::cursor_scale());
        Rect::new(self.cx - hot.0 * times - 1, self.cy - hot.1 * times - 1, 32 * times + 2, 32 * times + 2)
    }

    /// The pointer shape for where the pointer is: the grabbed edge while
    /// resizing, the arrow while moving a window, else the shape the window
    /// under the pointer asked for over its client area.
    fn pointer_shape(&self) -> u32 {
        if let Some(d) = self.drag {
            return match d.kind {
                DragKind::Resize(e) => e.shape(),
                DragKind::Move => abi::cursor::ARROW,
            };
        }
        let (x, y) = (self.cx, self.cy);
        if let Some(shape) = self.carried_shape() {
            return shape;
        }
        if self.capture.is_none()
            && self.only().is_none()
            && let Some((_, e)) = self.band_at(x, y)
        {
            return e.shape();
        }
        let Some(id) = self.capture.or_else(|| self.window_at(x, y)) else { return abi::cursor::ARROW };
        let Some(w) = self.get(id) else { return abi::cursor::ARROW };
        if w.minimized || !w.gives(x, y) {
            return abi::cursor::ARROW;
        }
        w.cursor
    }

    /// The window whose resize band is at (x, y), and the edge: see
    /// [`gfx::pointer::band_owner`]. Framed resizable windows have bands,
    /// also when snapped to half the screen, but not when maximized.
    fn band_at(&self, x: i32, y: i32) -> Option<(u32, Edge)> {
        let wins: Vec<(Rect, bool)> = self
            .windows
            .iter()
            .rev()
            .filter(|w| !w.minimized && w.presented)
            .map(|w| {
                let wa = self.room_of(self.screen_of(&w.rect));
                let full = w.maximized.is_some() && w.rect.w >= wa.w && w.rect.h >= wa.h;
                (w.rect, w.framed() && w.flags & win::RESIZABLE != 0 && !full)
            })
            .collect();
        let (i, e) = gfx::pointer::band_owner(&wins, x, y)?;
        let id = self.windows.iter().rev().filter(|w| !w.minimized && w.presented).nth(i)?.id;
        Some((id, e))
    }

    /// Show the shape `pointer_shape` picks, if it changed.
    fn update_shape(&mut self) {
        let shape = self.pointer_shape();
        if shape == self.shape {
            return;
        }
        if self.hw_cursor {
            self.shape = shape;
            let hot = draw::cursor_hot(shape);
            self.display.set_cursor(&draw::cursor_image(shape), (hot.0 as u32, hot.1 as u32));
            self.show_hw_cursor();
        } else {
            let old = self.cursor_rect();
            self.add_damage(old);
            self.shape = shape;
            let new = self.cursor_rect();
            self.add_damage(new);
        }
    }

    /// The button of a title bar at a point.
    fn caption_at(&self, x: i32, y: i32) -> Option<Caption> {
        let w = self.get(self.window_at(x, y)?).filter(|w| w.framed())?;
        let k = draw::caption_buttons(w.rect, w.flags).iter().position(|b| b.is_some_and(|b| b.contains(x, y)))?;
        Some((w.id, k as u8))
    }

    /// The pointer comes to a place that a screen shows.
    fn move_cursor(&mut self, x: i32, y: i32) {
        if (x, y) == (self.cx, self.cy) {
            return;
        }
        if !self.hw_cursor {
            let old = self.cursor_rect();
            self.add_damage(old);
        }
        self.cx = x;
        self.cy = y;
        if self.hw_cursor {
            self.show_hw_cursor();
        } else {
            let new = self.cursor_rect();
            self.add_damage(new);
        }
        if let Some(d) = self.drag {
            match d.kind {
                DragKind::Move => {
                    if self.get(d.id).is_some_and(|w| w.maximized.is_some()) {
                        self.toggle_maximize(d.id);
                        let w = self.get(d.id).unwrap().rect.w;
                        self.drag = Some(Drag { ox: w / 2, ..d });
                    }
                    let d = self.drag.unwrap();
                    self.glide_to(d.id, x - d.ox, y - d.oy);
                    let resizable = self.get(d.id).is_some_and(|w| w.flags & win::RESIZABLE != 0);
                    let screen = screens::at(&self.places, x, y);
                    let (wa, own) = (self.room_of(screen), self.places[screen]);
                    // Between two screens there is nothing to snap to.
                    let ends = |x: i32| screens::ends_at(&self.places, x, y);
                    let zone = if !resizable || crate::config::get(abi::config::SNAP) == 0 {
                        None
                    } else if x <= wa.x + 4 && ends(own.x - 1) {
                        Some(Rect::new(wa.x, wa.y, wa.w / 2, wa.h))
                    } else if x >= own.right() - 5 && ends(own.right()) {
                        Some(Rect::new(wa.x + wa.w / 2, wa.y, wa.w - wa.w / 2, wa.h))
                    } else if y <= wa.y + 4 {
                        Some(wa)
                    } else {
                        None
                    };
                    if zone != self.snap {
                        if let Some(old) = self.snap {
                            self.add_damage(old);
                        }
                        if let Some(new) = zone {
                            self.add_damage(new);
                        }
                        self.snap = zone;
                    }
                }
                DragKind::Resize(e) => {
                    let top = self.room_of(self.screen_of(&d.start)).y;
                    let r = gfx::pointer::resize_rect_within(d.start, e, x - d.ox, y - d.oy, MIN_W, MIN_H, top);
                    if let Some(w) = self.get(d.id) {
                        // No larger than the window's pixel buffer holds.
                        let max_ch = (w.frames.len() * PAGE_SIZE / 8) as i32 / w.stride.max(1) - w.bar();
                        let (cw, ch) = ((r.w - 2 * BORDER).min(w.stride), (r.h - TITLE_H - BORDER).min(max_ch));
                        if (cw, ch) != (w.cw, w.ch) {
                            let _ = self.resize_client(d.id, cw, ch);
                        }
                    }
                    // The sides that were not dragged stay put, whatever size it got.
                    if let Some(w) = self.get(d.id) {
                        let p = gfx::pointer::place_resized(d.start, e, w.rect.w, w.rect.h);
                        if (p.x, p.y) != (w.rect.x, w.rect.y) {
                            self.move_window(d.id, p.x, p.y);
                        }
                    }
                }
            }
            return;
        }
        if self.carry_to(x, y) {
            return;
        }
        let target = self.capture.or_else(|| self.window_at(x, y));
        if self.hover_win != target {
            if let Some(hw) = self.hover_win {
                self.send(hw, Event { kind: ev::MOUSE_LEAVE, ..Default::default() });
            }
            self.hover_win = target;
            if self.buttons == 0
                && crate::config::get(abi::config::FOCUS_FOLLOWS) == 1
                && let Some(id) = target.filter(|&id| self.get(id).is_some_and(|w| w.framed()))
                && !self.windows.iter().any(|w| w.flags & win::POPUP != 0 && !w.minimized)
            {
                self.set_focus(Some(id));
            }
        }
        self.look_at_corner();
        if let Some(id) = target {
            let w = self.get(id).unwrap();
            let c = w.client();
            // Over the title bar `y` is negative: the program shows which button it is.
            if w.rect.contains(x, y) || self.capture == Some(id) {
                self.send(id, Event { kind: ev::MOUSE_MOVE, x: x - c.x, y: y - c.y, code: self.buttons, mods: input::modifiers(), ..Default::default() });
            }
        }
    }

    /// Do what a corner of the screen is for when the pointer comes there.
    fn look_at_corner(&mut self) {
        use abi::config::corner;
        let ends = |x: i32| screens::ends_at(&self.places, x, self.cy);
        let (right, bottom) = (self.cx == self.w - 1 && ends(self.w), self.cy == self.h - 1);
        let at = ((right || self.cx == 0 && ends(-1)) && (bottom || self.cy == 0)).then_some(right as usize + 2 * bottom as usize);
        if core::mem::replace(&mut self.corner, at) == at || self.buttons != 0 || self.only().is_some() {
            return;
        }
        let Some(i) = at else { return };
        match crate::config::get(abi::config::CORNERS) >> (4 * i) & 0xf {
            corner::APPS => self.send_start_menu(0),
            corner::NOW => self.send_start_menu(1),
            corner::DESKTOP => self.show_desktop(),
            corner::LOCK => self.lock_screen(),
            _ => {}
        }
    }

    fn wheel(&mut self, d: i32) {
        self.wheel_event(ev::WHEEL, d);
    }

    /// A wheel event of `kind` (`WHEEL` or `HWHEEL`) to the window under the pointer.
    fn wheel_event(&mut self, kind: u16, d: i32) {
        let d = if crate::config::get(abi::config::SCROLL_NATURAL) == 1 { -d } else { d };
        if let Some(id) = self.window_at(self.cx, self.cy) {
            let c = self.get(id).unwrap().client();
            self.send(id, Event { kind, x: self.cx - c.x, y: self.cy - c.y, code: d as u32, mods: input::modifiers(), ..Default::default() });
        }
    }

    fn close_popups_except(&mut self, keep: Option<u32>) {
        let popups: Vec<u32> = self.windows.iter().filter(|w| w.flags & win::POPUP != 0 && Some(w.id) != keep && !w.minimized).map(|w| w.id).collect();
        for p in popups {
            if self.get(p).is_some_and(|w| w.pid == 0) {
                self.destroy(p);
                continue;
            }
            self.send(p, Event { kind: ev::CLOSE, ..Default::default() });
            self.minimize(p);
        }
    }

    fn mouse_down(&mut self, bit: u32) {
        let (x, y) = (self.cx, self.cy);
        // Another button does nothing until it is let go.
        if self.carried.is_some() {
            return;
        }
        if let Some((id, k)) = self.caption_at(x, y) {
            self.close_popups_except(Some(id));
            self.raise(id);
            self.set_focus(Some(id));
            // Only the left button presses Close / Maximize / Minimize; the
            // others act as on the rest of the title bar.
            match bit {
                abi::button::LEFT => self.pressed = Some((id, k)),
                abi::button::RIGHT => self.ask_window_menu(id),
                _ => self.lower(id),
            }
            return;
        }
        if bit == abi::button::LEFT
            && self.only().is_none()
            && let Some((id, edge)) = self.band_at(x, y)
        {
            self.close_popups_except(Some(id));
            self.raise(id);
            self.set_focus(Some(id));
            if let Some(w) = self.get_mut(id) {
                // A window snapped to half the screen keeps its new size.
                w.maximized = None;
            }
            let rect = self.get(id).unwrap().rect;
            klog!("wm: resize start {}", edge.0);
            self.drag = Some(Drag { id, kind: DragKind::Resize(edge), ox: x, oy: y, start: rect });
            return;
        }
        let Some(id) = self.window_at(x, y) else {
            self.close_popups_except(None);
            return;
        };
        self.close_popups_except(Some(id));
        let (rect, client, flags, on_frame) = {
            let w = self.get(id).unwrap();
            (w.rect, w.client(), w.flags, w.framed() && !w.gives(x, y))
        };
        if flags & win::NO_FOCUS == 0 {
            if flags & win::DESKTOP == 0 {
                self.raise(id);
            }
            self.set_focus(Some(id));
        }
        if on_frame {
            if bit == abi::button::RIGHT && y < client.y {
                self.ask_window_menu(id);
                return;
            }
            if bit == abi::button::MIDDLE && y < client.y {
                self.lower(id);
                return;
            }
            if bit != abi::button::LEFT {
                return;
            }
            if y < client.y {
                let now = crate::hal::now_ns();
                if now - self.last_click.0 < DOUBLE_CLICK_NS && self.last_click.3 == id && (x - self.last_click.1).abs() < 5 {
                    self.toggle_maximize(id);
                    self.last_click = (0, 0, 0, 0);
                    return;
                }
                self.last_click = (now, x, y, id);
                self.drag = Some(Drag { id, kind: DragKind::Move, ox: x - rect.x, oy: y - rect.y, start: rect });
            }
            return;
        }
        self.capture = Some(id);
        self.send(id, Event { kind: ev::MOUSE_DOWN, x: x - client.x, y: y - client.y, code: bit, mods: input::modifiers(), ..Default::default() });
    }

    fn mouse_up(&mut self, bit: u32) {
        let (x, y) = (self.cx, self.cy);
        // Drags and pressed title-bar or message buttons belong to the left
        // button: releasing another one must not finish them.
        if bit != abi::button::LEFT {
            self.client_mouse_up(bit);
            return;
        }
        if self.let_go() {
            return;
        }
        let pressed = self.pressed.take();
        if let Some(d) = self.drag.take() {
            if let Some(target) = self.snap.take() {
                self.glide = None;
                self.add_damage(target);
                if d.kind == DragKind::Move {
                    self.snap_to(d.id, target);
                }
                return;
            }
            if matches!(d.kind, DragKind::Resize(_))
                && let Some(w) = self.get(d.id)
            {
                let (cw, ch) = (w.cw, w.ch);
                self.send(d.id, Event { kind: ev::RESIZE, x: cw, y: ch, ..Default::default() });
            }
            return;
        }
        if let Some((id, k)) = pressed {
            if self.caption_at(x, y) == pressed {
                match k {
                    0 => self.send(id, Event { kind: ev::CLOSE, ..Default::default() }),
                    1 => self.toggle_maximize(id),
                    _ => self.minimize(id),
                }
            }
            return;
        }
        self.client_mouse_up(bit);
    }

    /// A button release for the window holding the pointer capture.
    fn client_mouse_up(&mut self, bit: u32) {
        let (x, y) = (self.cx, self.cy);
        if let Some(id) = self.capture {
            if self.buttons == 0 {
                self.capture = None;
            }
            let Some(w) = self.get(id) else { return };
            let c = w.client();
            self.send(id, Event { kind: ev::MOUSE_UP, x: x - c.x, y: y - c.y, code: bit, mods: input::modifiers(), ..Default::default() });
        }
    }

    fn ask_window_menu(&mut self, id: u32) {
        self.close_popups_except(None);
        klog!("wm: window menu for {}", id);
        self.tell_desktop(Event { kind: ev::WINDOW_MENU, code: id, x: self.cx, y: self.cy, ..Default::default() });
    }

    fn send_start_menu(&self, code: u32) {
        self.tell_desktop(Event { kind: ev::START_MENU, code, ..Default::default() });
    }

    fn switch(&mut self, code: u32) {
        self.switching = code == 1 || code == 2;
        self.tell_desktop(Event { kind: ev::SWITCHER, code, ..Default::default() });
    }

    fn key(&mut self, code: u32, pressed: bool, m: u16, ch: u32) {
        // The screen can be locked while there is a question.
        let locks = pressed && m & mods::GUI != 0 && code == key::A + 11;
        if self.lock.is_some() || !locks && self.only().is_some() {
            if let Some(f) = self.focus {
                self.send(f, Event { kind: if pressed { ev::KEY_DOWN } else { ev::KEY_UP }, code, ch, mods: m, ..Default::default() });
            }
            return;
        }
        if self.carried.is_some() {
            if code == key::ESCAPE {
                if pressed {
                    self.end_carry();
                }
                return;
            }
            // Ctrl changes what happens to the files.
            self.carry_again();
        }
        let gui = code == key::LGUI || code == key::RGUI;
        if pressed && !gui {
            self.gui_alone = false;
        }
        // Win+L (by key position, so it works with the Thai layout too).
        if locks {
            self.lock_screen();
            return;
        }
        if gui && !pressed {
            if self.switching {
                self.switch(3);
                return;
            }
            // The programs show when the key comes up alone (not after Win+L or Win+Up).
            if core::mem::take(&mut self.gui_alone) {
                let open = self.windows.iter().any(|w| w.flags & win::POPUP != 0 && !w.minimized);
                if open {
                    self.close_popups_except(None);
                } else {
                    self.send_start_menu(0);
                }
            }
            return;
        }
        if self.switching {
            match (code, pressed) {
                (key::TAB, true) => self.switch(if m & mods::SHIFT != 0 { 2 } else { 1 }),
                (key::RIGHT | key::DOWN, true) => self.switch(1),
                (key::LEFT | key::UP, true) => self.switch(2),
                (key::ENTER | key::KP_ENTER | key::SPACE, true) | (key::LALT | key::RALT, false) => self.switch(3),
                (key::ESCAPE, true) => self.switch(0),
                _ => {}
            }
            return;
        }
        if pressed {
            if code == key::PRINTSCREEN {
                start("shot");
                return;
            }
            if code == key::f(4) && m & mods::ALT != 0 {
                if let Some(f) = self.focus {
                    self.send(f, Event { kind: ev::CLOSE, ..Default::default() });
                }
                return;
            }
            if code == key::TAB && m & (mods::ALT | mods::GUI) != 0 {
                self.close_popups_except(None);
                self.switch(if m & mods::SHIFT != 0 { 2 } else { 1 });
                return;
            }
            if gui {
                self.gui_alone = true;
                return;
            }
            if code == key::ESCAPE && m & mods::CTRL != 0 {
                let open = self.windows.iter().any(|w| w.flags & win::POPUP != 0 && !w.minimized);
                if open {
                    self.close_popups_except(None);
                } else {
                    self.send_start_menu(0);
                }
                return;
            }
            if code == key::DELETE && m & mods::CTRL != 0 && m & mods::ALT != 0 {
                start("taskmgr");
                return;
            }
            if m & mods::GUI != 0 && self.gui_key(code) {
                return;
            }
        }
        let Some(f) = self.focus else { return };
        let kind = if pressed { ev::KEY_DOWN } else { ev::KEY_UP };
        self.send(f, Event { kind, code, ch, mods: m, ..Default::default() });
    }

    /// Shortcuts with the Windows key (by position, so they work with the
    /// Thai layout too). Returns whether it was one.
    fn gui_key(&mut self, code: u32) -> bool {
        let wa = self.room_of(self.focus.and_then(|f| self.get(f)).map_or(0, |w| self.screen_of(&w.rect)));
        let half = wa.w / 2;
        match (code, self.focus) {
            (key::UP, Some(f)) => self.toggle_maximize(f),
            (key::LEFT, Some(f)) => self.snap_to(f, Rect::new(wa.x, wa.y, half, wa.h)),
            (key::RIGHT, Some(f)) => self.snap_to(f, Rect::new(wa.x + half, wa.y, wa.w - half, wa.h)),
            (key::DOWN, Some(f)) if self.get(f).is_some_and(|w| w.maximized.is_some()) => self.toggle_maximize(f),
            (key::DOWN, Some(f)) if self.get(f).is_some_and(|w| w.is_listed()) => self.minimize(f),
            (k, _) if k == key::letter(b'a') => {
                self.close_popups_except(None);
                self.send_start_menu(1);
            }
            (k, _) if k == key::letter(b'd') => self.show_desktop(),
            (k, _) if k == key::letter(b'e') => start("files"),
            (k, _) if k == key::letter(b'i') => start("settings"),
            _ => return false,
        }
        true
    }

    fn run_timers(&mut self, now: u64) {
        let mut fire = Vec::new();
        for t in self.timers.iter_mut() {
            if now >= t.next {
                fire.push((t.pid, t.id));
                t.next = t.next.saturating_add(t.interval);
                if t.next <= now {
                    t.next = now.saturating_add(t.interval);
                }
            }
        }
        for (pid, id) in fire {
            if let Some(p) = proc::get(pid) {
                let has = p.events.lock().iter().any(|e| e.kind == ev::TIMER && e.code == id);
                if !has {
                    p.push_event(Event { kind: ev::TIMER, code: id, ..Default::default() });
                }
            }
        }
    }

    /// Lock the screen when nobody has used it for as long as the settings say.
    fn lock_when_idle(&mut self, now: u64) {
        let minutes = crate::config::get(abi::config::LOCK_AFTER) as u64;
        if minutes == 0 || self.lock.is_some() || self.desktop().is_none() {
            return;
        }
        if now.saturating_sub(self.last_input) >= minutes * 60_000_000_000 {
            klog!("wm: idle for {} min", minutes);
            self.lock_screen();
        }
    }

    /// Lock the screen over the running session.
    fn lock_screen(&mut self) {
        if self.lock.is_some() {
            return;
        }
        self.close_popups_except(None);
        if self.switching {
            self.switch(0);
        }
        (self.drag, self.pressed) = (None, None);
        self.end_carry();
        self.capture = None;
        self.gui_alone = false;
        let uid = self.desktop().and_then(|d| proc::get(d.pid)).map_or(abi::user::DEFAULT_UID, |p| p.cred().uid);
        self.lock = Some(lock::Lock::new(uid));
        // The window with the keyboard does not see the keys typed now.
        self.set_focus(None);
        self.announce_lock();
        klog!("wm: locked");
        self.damage_all();
    }

    /// Have the desktop show the lock screen. Whether the account has a
    /// password is looked up on a kernel thread: reading the account file
    /// sleeps, which the window server must not do.
    fn announce_lock(&self) {
        let Some(uid) = self.lock.as_ref().map(|l| l.uid) else { return };
        sched::spawn_kernel("lockinfo", move || {
            let has_password = crate::users::has_password(uid);
            if let Some(wm) = WM.lock().as_ref().filter(|w| w.lock.is_some()) {
                wm.tell_desktop(Event { kind: ev::LOCKED, code: 1, x: has_password as i32, ..Default::default() });
            }
        });
    }

    /// The answer of a password check.
    fn tick_lock(&mut self) {
        let Some(l) = self.lock.as_mut() else { return };
        let Some(right) = l.answer() else { return };
        if right {
            klog!("wm: unlocked (after {} wrong tries)", l.tries);
            self.lock = None;
            let next = self.windows.iter().rev().find(|w| !w.minimized && w.flags & (win::DESKTOP | win::NO_FOCUS | win::LOCK) == 0).map(|w| w.id);
            self.set_focus(next);
            self.damage_all();
        }
        self.tell_desktop(Event { kind: ev::LOCKED, code: if right { 0 } else { 2 }, ..Default::default() });
    }

    // ---- composition ------------------------------------------------------------------

    // ---- animations --------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn start_anim(&mut self, id: u32, kind: anim::Kind, from: anim::Xf, to: anim::Xf, dur: u64, ghost: Option<anim::Ghost>, w: i32, h: i32) {
        let start = crate::hal::now_ns();
        let q = anim::corners(w, h, &from);
        let last = anim::bbox(&q, SHADOW + 8);
        self.add_damage(last);
        self.anims.push(anim::Anim { win: id, kind, start, dur, from, to, ghost, w, h, last });
        kick();
    }

    fn is_animating(&self) -> bool {
        self.boot.is_some() || !self.anims.is_empty() || self.glide.is_some() || self.bar_glide.is_some()
    }

    /// Advance animations: repaint where cards were and where they are now,
    /// and retire finished ones.
    fn tick_anims(&mut self, now: u64) {
        self.tick_glide(now);
        let mut dmg = Vec::new();
        for a in self.anims.iter_mut() {
            let (w, h) = match &a.ghost {
                Some(g) => (g.w, g.h),
                None => match self.windows.iter().find(|x| x.id == a.win) {
                    Some(win) => (win.rect.w, win.rect.h),
                    None => (a.w, a.h),
                },
            };
            let q = anim::corners(w, h, &a.current(now));
            let bb = anim::bbox(&q, SHADOW + 8);
            dmg.push(a.last);
            dmg.push(bb);
            a.last = bb;
        }
        let mut finished = Vec::new();
        self.anims.retain(|a| {
            if a.done(now) {
                finished.push((a.win, a.last, a.ghost.is_some()));
                false
            } else {
                true
            }
        });
        for r in dmg {
            self.add_damage(r);
        }
        for (id, last, _) in finished {
            self.add_damage(last);
            self.damage_window(id);
        }
        self.tick_boot(now);
    }

    /// Advance the boot / power screen: spin, then fade into the desktop once
    /// it has drawn its first frame (or after 60 s without one). In recovery
    /// and install mode there is no desktop: the first window drawn (Repair &
    /// Recovery, the installer) ends the splash.
    fn tick_boot(&mut self, now: u64) {
        let alone = crate::recovery::is_alone();
        let desktop_up = self.windows.iter().any(|w| (alone || w.flags & win::DESKTOP != 0) && w.presented);
        let Some(b) = self.boot.as_mut() else { return };
        match b.phase {
            bootscreen::Phase::Show => {
                let power = b.status.starts_with("Shutting") || b.status.starts_with("Restart") || b.status.starts_with("กำลัง");
                // Keep the splash up at least briefly so it never just flashes past.
                let shown_long_enough = now.saturating_sub(b.start) > bootscreen::MIN_SHOW_NS;
                if !power && ((desktop_up && shown_long_enough) || now.saturating_sub(b.start) > 60_000_000_000) {
                    b.phase = bootscreen::Phase::FadeOut(now);
                    self.damage_all();
                } else {
                    let r = b.activity_rect();
                    self.add_damage(r);
                }
            }
            bootscreen::Phase::FadeOut(t0) => {
                self.damage_all();
                if now.saturating_sub(t0) >= bootscreen::FADE_OUT_NS {
                    self.boot = None;
                    klog!("wm: boot screen done");
                }
            }
            bootscreen::Phase::FadeIn(t0) => {
                if now.saturating_sub(t0) >= bootscreen::FADE_IN_NS {
                    b.phase = bootscreen::Phase::Show;
                }
                self.damage_all();
            }
        }
    }

    /// Render window `id` (frame included, no shadow) into its own buffer.
    fn snapshot(&mut self, id: u32) -> Option<(Vec<Px>, i32, i32)> {
        let rect = self.get(id).filter(|w| w.presented)?.rect;
        let (w, h) = (rect.w, rect.h);
        if w <= 0 || h <= 0 || (w as i64 * h as i64) > 16 << 20 {
            return None;
        }
        let mut buf = alloc::vec![0u64; (w * h) as usize];
        self.get_mut(id)?.rect = Rect::new(0, 0, w, h);
        {
            let mut c = gfx::Canvas::new(&mut buf, w, h, w);
            self.draw_window(&mut c, id, &Rect::new(0, 0, w, h), true, false, 0);
        }
        if let Some(win) = self.get_mut(id) {
            win.rect = rect;
        }
        Some((buf, w, h))
    }

    /// Snapshots and screen quads of everything being animated this frame.
    fn prepare_cards(&mut self) -> Vec<Card> {
        let now = crate::hal::now_ns();
        let mut out = Vec::new();
        let list: Vec<(usize, u32, bool)> = self.anims.iter().enumerate().map(|(i, a)| (i, a.win, a.ghost.is_some())).collect();
        for (i, id, is_ghost) in list {
            let xf = self.anims[i].current(now);
            let (px, w, h, rad, high) = if is_ghost {
                let g = self.anims[i].ghost.as_ref().unwrap();
                (g.px.clone(), g.w, g.h, g.rad, g.high)
            } else {
                let Some(win) = self.get(id) else { continue };
                let (rad, high) = (win.radius(), win.layer() > 1);
                let Some((px, w, h)) = self.snapshot(id) else { continue };
                (Arc::new(px), w, h, rad, high)
            };
            let quad = anim::corners(w, h, &xf);
            let opacity = (gfx::g3d::clamp01(xf.opacity) * 65535.0) as u32;
            out.push(Card { px, w, h, quad, opacity, high, rad });
        }
        out
    }

    /// Draw a card on the screen whose upper left corner is at `origin` on the desktop.
    fn draw_card(c: &mut gfx::Canvas, k: &Card, dark: bool, origin: (i32, i32)) {
        if k.opacity == 0 {
            return;
        }
        let quad = k.quad.map(|(x, y)| (x - origin.0 as f32, y - origin.1 as f32));
        let bb = anim::bbox(&quad, 0);
        let a = ((if dark { 150 } else { 64 }) * k.opacity / 65535) as u8;
        if a > 0 {
            c.shadow(bb, k.rad, SHADOW - 4, 8, color::alpha(color::BLACK, a));
        }
        gfx::g3d::textured_quad(c, &k.px, k.w, k.h, k.w, &quad, k.opacity);
    }

    /// Draw window `id` on a screen, clipped to `r` there. `force` draws it even when
    /// minimized (for animations); `shadow` enables the drop shadow.
    fn draw_window(&mut self, c: &mut gfx::Canvas, id: u32, r: &Rect, force: bool, shadow: bool, screen: usize) {
        let dark = self.dark;
        let s = &self.screens[screen];
        let on_screen = |r: Rect| r.offset(-s.rect.x, -s.rect.y);
        let Some(win) = self.get(id) else { return };
        if (win.minimized && !force) || !win.presented || on_screen(win.paint_rect()).intersect(r).is_empty() {
            return;
        }
        let focused = self.focus == Some(win.id);
        let (body, rad) = win.body();
        let (body, rect) = (on_screen(body), on_screen(win.rect));
        if win.flags & win::DESKTOP != 0 {
            let cl = on_screen(win.client());
            c.blit_blend(win.pixels(), cl.w, cl.h, win.stride, cl.x, cl.y);
            return;
        }
        if shadow && win.has_shadow() {
            let (size, alpha) = if focused { (SHADOW, if dark { 92 } else { 54 }) } else { (SHADOW - 8, if dark { 64 } else { 32 }) };
            let whole = c.clip();
            // What unfolds from the bar casts no shadow on it.
            if win.framed() || screen > 0 {
            } else if bar_is_at_top() && body.y == bar_height() {
                c.set_clip(Rect::new(0, body.y, self.w, self.h).intersect(&whole));
            } else if body.bottom() == self.h - bar_height() {
                c.set_clip(Rect::new(0, 0, self.w, body.bottom()).intersect(&whole));
            }
            let alpha = (alpha * crate::config::get(abi::config::SHADOWS) / 100).clamp(0, 255) as u8;
            c.shadow(body, rad, size, if focused { 8 } else { 4 }, color::alpha(color::BLACK, alpha));
            c.set_clip(whole);
        }
        let glass = win.flags & win::GLASS != 0;
        if glass {
            // What is out of the window has corners too, but nobody sees them.
            let (whole, clip) = (win.glass.map_or(body, |g| g.0.offset(rect.x, rect.y)), c.clip());
            c.set_clip(body.intersect(&clip));
            c.glass(whole, rad, &s.backdrop, 0);
            c.set_clip(clip);
        }
        let cl = rect;
        let vis = cl.intersect(r).intersect(&c.clip());
        if !vis.is_empty() {
            let px = win.pixels();
            let blend = glass || !win.framed();
            // A part of a window rounds its own corners.
            let crad = if win.glass.is_some() { 0 } else { rad.min(MAX_RADIUS as i32) };
            for y in vis.y..vis.bottom() {
                let sy = y - cl.y;
                let so = (sy * win.stride + (vis.x - cl.x)) as usize;
                let d = (y * c.stride + vis.x) as usize;
                let src = &px[so..so + vis.w as usize];
                let from_bottom = cl.bottom() - 1 - y;
                let from_top = y - cl.y;
                let corner_dy = if crad > 0 && from_bottom < crad {
                    Some(crad - from_bottom - 1)
                } else if crad > 0 && from_top < crad {
                    Some(crad - from_top - 1)
                } else {
                    None
                };
                // Keep what is under the corner pixels to anti-alias them.
                // Room for the largest corner radius used by any window (glass popups: 20).
                let mut under = [0u64; 2 * MAX_RADIUS];
                if corner_dy.is_some() {
                    for i in 0..crad as usize {
                        for (j, xx) in [cl.x + i as i32, cl.right() - 1 - i as i32].into_iter().enumerate() {
                            if xx >= vis.x && xx < vis.right() {
                                under[i * 2 + j] = c.buf[(y * c.stride + xx) as usize];
                            }
                        }
                    }
                }
                let dst = &mut c.buf[d..d + vis.w as usize];
                if blend {
                    gfx::blend_row(dst, src)
                } else {
                    dst.copy_from_slice(src)
                }
                if let Some(dy) = corner_dy {
                    for i in 0..crad {
                        let cov = gfx::Canvas::corner_cov(crad - i - 1, dy, crad);
                        if cov == 65535 {
                            continue;
                        }
                        for (j, xx) in [cl.x + i, cl.right() - 1 - i].into_iter().enumerate() {
                            if xx < vis.x || xx >= vis.right() {
                                continue;
                            }
                            let k = (xx - vis.x) as usize;
                            dst[k] = color::mix(under[i as usize * 2 + j], dst[k], cov);
                        }
                    }
                }
            }
        }
    }

    fn compose(&mut self) {
        let t0 = crate::hal::now_ns();
        let mut pixels = 0;
        let animated: Vec<u32> = self.anims.iter().filter(|a| a.ghost.is_none()).map(|a| a.win).collect();
        let ids_low: Vec<u32> = self.windows.iter().filter(|x| x.layer() < 2 && (self.lock.is_none()) && !animated.contains(&x.id)).map(|x| x.id).collect();
        let ids_high: Vec<u32> = self
            .windows
            .iter()
            .filter(|x| x.layer() > 1 && x.flags & win::ASK == 0 && (self.lock.is_none() || x.flags & win::LOCK != 0) && !animated.contains(&x.id))
            .map(|x| x.id)
            .collect();
        // Nothing covers a question, not even a window on its way.
        let questions: Vec<u32> = self.windows.iter().filter(|x| x.flags & win::ASK != 0 && self.lock.is_none()).map(|x| x.id).collect();
        let locked = self.lock.is_some();
        let cards = if locked { Vec::new() } else { self.prepare_cards() };
        for si in 0..self.screens.len() {
            let damage = core::mem::take(&mut self.screens[si].damage);
            pixels += damage.iter().map(|r| r.w.max(0) as u64 * r.h.max(0) as u64).sum::<u64>();
            let Rect { x: sx, y: sy, w, h } = self.screens[si].rect;
            for area in &damage {
                // On this screen.
                let r = &area.offset(-sx, -sy);
                let mut back = core::mem::take(&mut self.screens[si].back);
                {
                    let mut c = gfx::Canvas::new(&mut back, w, h, w);
                    c.set_clip(*r);
                    let dragged = self.drag.map(|d| d.id);
                    // Start at the topmost window that hides this whole area:
                    // the wallpaper and the windows under it would be painted
                    // over anyway.
                    let first = ids_low.iter().rposition(|&id| Some(id) != dragged && self.get(id).is_some_and(|x| x.hides(area)));
                    if locked && crate::config::get(abi::config::LOCK_LOOK) == 0 {
                        c.glass(Rect::new(0, 0, w, h), 0, &self.screens[si].backdrop, 0);
                    } else if first.is_none() {
                        c.blit(&self.screens[si].wallpaper, w, h, w, 0, 0);
                    } else {
                        self.stats.occluded += 1;
                    }
                    for &id in &ids_low[first.unwrap_or(0)..] {
                        if Some(id) == dragged
                            && let Some(sr) = self.snap
                        {
                            let pr = Rect::new(sr.x - sx + 8, sr.y - sy + 8, sr.w - 16, sr.h - 16);
                            c.shadow(pr, 14, 18, 6, color::alpha(color::BLACK, 50));
                            c.glass(pr, 14, &self.screens[si].backdrop, color::alpha(self.accent, 70));
                            c.round_rect_outline(pr, 14, color::alpha(self.accent, 200));
                        }
                        self.draw_window(&mut c, id, r, false, true, si);
                    }
                    for card in cards.iter().filter(|k| !k.high) {
                        Self::draw_card(&mut c, card, self.dark, (sx, sy));
                    }
                    for &id in &ids_high {
                        self.draw_window(&mut c, id, r, false, true, si);
                    }
                    for card in cards.iter().filter(|k| k.high) {
                        Self::draw_card(&mut c, card, self.dark, (sx, sy));
                    }
                    self.draw_carried(&mut c, (sx, sy));
                    for &id in &questions {
                        self.draw_window(&mut c, id, r, false, true, si);
                    }
                    let mut covered = false;
                    if let Some(b) = self.boot.as_ref() {
                        let now = crate::hal::now_ns();
                        if si == 0 {
                            b.draw(&mut c, &mut self.fonts, now);
                        } else {
                            // The other screens are dark meanwhile.
                            c.fill_rect(*r, color::alpha(color::BLACK, (b.alpha(now) * 255.0) as u8));
                        }
                        covered = b.alpha(now) >= 1.0;
                    }
                    if !covered && !self.hw_cursor && !self.cursor_rect().intersect(area).is_empty() {
                        draw::cursor(&mut c, self.cx - sx, self.cy - sy, self.shape);
                    }
                }
                self.screens[si].back = back;
                let tp = crate::hal::now_ns();
                let s = &mut self.screens[si];
                if self.shade == shade::NONE {
                    self.display.present(s.output, &s.back, w as usize, *r);
                } else {
                    s.shaded.resize(s.back.len(), 0);
                    for y in r.y..r.bottom() {
                        let row = (y * w + r.x) as usize..(y * w + r.right()) as usize;
                        for (to, from) in s.shaded[row.clone()].iter_mut().zip(&s.back[row]) {
                            *to = shade::shaded(*from, &self.shade);
                        }
                    }
                    self.display.present(s.output, &s.shaded, w as usize, *r);
                }
                self.stats.present_ns_total += crate::hal::now_ns().saturating_sub(tp);
            }
        }
        let tf = crate::hal::now_ns();
        self.display.flush();
        self.stats.flush_ns_total += crate::hal::now_ns().saturating_sub(tf);
        self.frames += 1;
        let dt = crate::hal::now_ns().saturating_sub(t0);
        let s = &mut self.stats;
        s.frames += 1;
        s.compose_ns_total = s.compose_ns_total.saturating_add(dt);
        s.compose_ns_max = s.compose_ns_max.max(dt);
        s.compose_ns_last = dt;
        s.pixels = s.pixels.saturating_add(pixels);
    }
}

/// Start a notification's action (`program [argument]`) as the user who
/// posted it. Bare names are programs in /sys/apps or /home/apps.
fn run_action(action: &str, cred: crate::users::Cred, who: Who) {
    let mut parts = action.splitn(2, ' ');
    let Some(prog) = parts.next().filter(|p| !p.is_empty() && !p.contains('/') && !p.contains("..")) else { return };
    let arg: Vec<String> = parts.next().map(|a| alloc::vec![String::from(a.trim())]).unwrap_or_default();
    let Some(path) = crate::syscall::program_named(prog) else {
        klog!("wm: notification action {} not found", prog);
        return;
    };
    let opts = proc::SpawnOpts { cred: Some(cred), who: Some(who), ..Default::default() };
    match crate::syscall::may_start(cred, &path).and_then(|()| proc::spawn_ex(&path, &arg, 0, opts)) {
        Ok(_) => klog!("wm: notification opened {}", prog),
        Err(e) => klog!("wm: notification action {}: {}", prog, abi::err::name(e)),
    }
}

/// A picture no larger than `mw` x `mh` (bilinear, in halving steps plus one
/// final step so no source pixel is skipped).
fn shrink(px: Vec<Px>, w: i32, h: i32, mw: i32, mh: i32) -> (Vec<Px>, i32, i32) {
    let (mut px, mut w, mut h) = (px, w, h);
    while w > mw || h > mh {
        let f = (mw as f32 / w as f32).min(mh as f32 / h as f32).max(0.5);
        let (nw, nh) = (((w as f32 * f) as i32).max(1), ((h as f32 * f) as i32).max(1));
        let mut out = alloc::vec![0 as Px; (nw * nh) as usize];
        gfx::Canvas::new(&mut out, nw, nh, nw).blit_scaled(&px, w, h, Rect::new(0, 0, nw, nh), false);
        (px, w, h) = (out, nw, nh);
    }
    (px, w, h)
}
