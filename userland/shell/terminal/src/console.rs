//! `console`: the terminals of the text mode, right on the screen without a window server, and the
//! one on the serial port. The kernel starts it as root in place of the desktop and gives it
//! `/dev/screen`, `/dev/keys` and `/dev/serial` (see `kernel/src/textmode.rs`).

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use abi::{Rect, ev, key, mods, sig};
use gfx::{Canvas, Px, color};
use text::{FontData, FontSet, Style as Font};

use crate::keys;
use crate::screen::{Cell, Ink, Screen, Style, bits};
use crate::view::{DARK, block, indexed};

/// Terminals on the screen, for Alt+F1 and so on.
const TERMINALS: usize = 6;
const GROUND: u32 = 0x0f1014;
const TEXT: u32 = 0xd8dbe2;
const CARET: u32 = 0xd98f3a;
/// A held key is typed again after this, and then so often.
const FIRST_REPEAT: Duration = Duration::from_millis(400);
const NEXT_REPEAT: Duration = Duration::from_millis(33);
/// A login that ends at once is not started without end.
const LOGIN_AGAIN: Duration = Duration::from_secs(1);

static ENDED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_: u32) {
    ENDED.store(true, Relaxed);
}

pub fn main() {
    let result = match std::env::args().nth(1).as_deref() {
        Some("--screen") => on_screen(),
        Some("--serial") => on_serial(),
        _ => Err("the system starts this in the text mode (see 'mode')".into()),
    };
    if let Err(e) = result {
        eprintln!("console: {e}");
        rt::log(&format!("console: {e}"));
        std::process::exit(1);
    }
}

type Done<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn device(name: &str, write: bool) -> Done<File> {
    let path = format!("/dev/{name}");
    OpenOptions::new().read(!write).write(write).open(&path).map_err(|e| format!("{path}: {e}").into())
}

// ---- A login in a terminal ----

/// The end of a terminal whose other end a login has.
struct Login {
    fd: usize,
    began: Instant,
}

impl Login {
    fn start(cols: usize, lines: usize) -> Done<Self> {
        let failed = |what: &str, e: isize| format!("{what}: {}", crate::shell::why(e));
        let (ours, theirs) = rt::pty::open(rt::pty::MASTER_NONBLOCK).map_err(|e| failed("terminal", e))?;
        let _ = rt::pty::set_size(ours, lines as u16, cols as u16);
        let vars = [("HOME", "/home"), ("PATH", "/sys/apps:/home/apps"), ("TERM", "xterm-256color"), ("COLORTERM", "truecolor")];
        let pid = rt::proc::spawn_env("/sys/apps/login", &["-a"], "/home", [theirs as i32; 3], &vars);
        rt::fs::close_fd(theirs);
        match pid {
            Ok(p) => _ = rt::pty::set_foreground(ours, p),
            Err(e) => {
                rt::fs::close_fd(ours);
                return Err(failed("login", e).into());
            }
        }
        Ok(Self { fd: ours, began: Instant::now() })
    }

    /// What was written to the terminal. `None`: nobody is there any more.
    fn read(&self, buf: &mut [u8]) -> Option<usize> {
        match rt::fs::read_fd(self.fd, buf) {
            Ok(0) => None,
            Ok(n) => Some(n),
            Err(_) => Some(0),
        }
    }

    fn send(&self, mut b: &[u8]) {
        while !b.is_empty()
            && let Ok(n @ 1..) = rt::fs::write_fd(self.fd, b)
        {
            b = &b[n..];
        }
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        rt::fs::close_fd(self.fd);
    }
}

// ---- The serial port ----

fn on_serial() -> Done {
    // `mode` ends the console of the screen this way; this one stays.
    let _ = rt::signal::ignore(sig::TERM);
    let (mut from, mut to) = (device("serial", false)?, device("serial", true)?);
    let (send, typed) = channel::<Vec<u8>>();
    let (wake, waker) = rt::proc::pipe(0).map_err(crate::shell::why)?;
    std::thread::spawn(move || {
        let mut buf = [0; 256];
        while let Ok(n) = from.read(&mut buf) {
            if send.send(buf[..n].to_vec()).is_err() {
                break;
            }
            let _ = rt::fs::write_fd(waker, &[0]);
        }
    });
    let mut buf = vec![0; 4096];
    loop {
        let login = Login::start(80, 24)?;
        while let Some(n) = login.read(&mut buf) {
            to.write_all(&buf[..n])?;
            typed.try_iter().for_each(|b| login.send(&b));
            if n == 0 {
                wait(&[login.fd, wake], Duration::from_secs(1));
                drain(wake);
            }
        }
        std::thread::sleep(LOGIN_AGAIN.saturating_sub(login.began.elapsed()));
    }
}

/// Waits until one of them has something, or so long.
fn wait(fds: &[usize], most: Duration) {
    let mut all: Vec<abi::PollFd> = fds.iter().map(|f| abi::PollFd { fd: *f as i32, events: abi::poll::IN, revents: 0 }).collect();
    let _ = rt::fs::poll(&mut all, Some(most.as_millis() as u64));
}

/// Empties the pipe that wakes the waiting. Only called after something woke it, or the time was over.
fn drain(pipe: usize) {
    let mut one = [abi::PollFd { fd: pipe as i32, events: abi::poll::IN, revents: 0 }];
    if rt::fs::poll(&mut one, Some(0)).is_ok_and(|n| n > 0) {
        let _ = rt::fs::read_fd(pipe, &mut [0; 64]);
    }
}

// ---- The screen ----

struct Tab {
    screen: Screen<()>,
    login: Login,
    /// Rows that one went back.
    back: usize,
    /// When the next login may begin.
    again: Option<Instant>,
}

impl Tab {
    fn new(p: &Painter) -> Done<Self> {
        Ok(Self { screen: Screen::new(p.cols, p.lines), login: Login::start(p.cols, p.lines)?, back: 0, again: None })
    }

    /// Takes what programs wrote, but not without end.
    fn read(&mut self, buf: &mut [u8]) -> Done {
        if let Some(t) = self.again {
            if t <= Instant::now() {
                let (cols, lines) = self.screen.size();
                (self.login, self.again) = (Login::start(cols, lines)?, None);
            }
            return Ok(());
        }
        for _ in 0..16 {
            match self.login.read(buf) {
                Some(0) => break,
                Some(n) => self.screen.feed(&buf[..n]),
                None => {
                    self.screen.feed(b"\x1b[0m\r\n");
                    self.again = Some(self.login.began + LOGIN_AGAIN);
                    break;
                }
            }
        }
        Ok(())
    }
}

fn on_screen() -> Done {
    let _ = rt::signal::handle(sig::TERM, on_term);
    let mut painter = Painter::new()?;
    let (events, wake) = read_keys()?;
    let mut tabs: [Option<Tab>; TERMINALS] = Default::default();
    let mut now = 0;
    let mut held: Option<(abi::Event, Instant)> = None;
    let mut buf = vec![0; 16 * 1024];
    tabs[0] = Some(Tab::new(&painter)?);
    rt::log(&format!("console: ready ({} x {} cells)", painter.cols, painter.lines));
    while !ENDED.load(Relaxed) {
        let mut typed: Vec<abi::Event> = Vec::new();
        for e in events.try_iter() {
            if e.kind == ev::KEY_DOWN {
                held = Some((e, Instant::now() + FIRST_REPEAT));
                typed.push(e);
            } else if held.is_some_and(|(h, _)| h.code == e.code) {
                held = None;
            }
        }
        if let Some((e, t)) = held.as_mut().filter(|(_, t)| *t <= Instant::now()) {
            typed.push(*e);
            *t = Instant::now() + NEXT_REPEAT;
        }
        for e in typed {
            let only_alt = e.mods & (mods::ALT | mods::CTRL | mods::SHIFT) == mods::ALT;
            if only_alt && (key::f(1)..key::f(1) + TERMINALS as u32).contains(&e.code) {
                now = (e.code - key::f(1)) as usize;
                painter.forget();
            } else if let Some(t) = &mut tabs[now] {
                t.key(&e);
            }
        }
        let tab = match &mut tabs[now] {
            Some(t) => t,
            none => none.insert(Tab::new(&painter)?),
        };
        painter.draw(tab)?;
        let mut fds = vec![wake];
        fds.extend(tabs.iter().flatten().filter(|t| t.again.is_none()).map(|t| t.login.fd));
        let soon = [held.map(|h| h.1), tabs[now].as_ref().and_then(|t| t.again)].into_iter().flatten().min();
        wait(&fds, soon.map_or(Duration::from_secs(5), |t| t.saturating_duration_since(Instant::now())));
        drain(wake);
        for t in tabs.iter_mut().flatten() {
            t.read(&mut buf)?;
        }
    }
    // The desktop goes on from here.
    std::process::exit(0);
}

impl Tab {
    fn key(&mut self, e: &abi::Event) {
        let half = self.screen.size().1 / 2;
        if e.mods & mods::SHIFT != 0 && matches!(e.code, key::PAGEUP | key::PAGEDOWN) {
            let most = if self.screen.is_full() { 0 } else { self.screen.top() };
            self.back = if e.code == key::PAGEUP { (self.back + half).min(most) } else { self.back.saturating_sub(half) };
            return;
        }
        let b = keys::bytes(e, self.screen.arrows);
        if !b.is_empty() {
            self.back = 0;
            self.login.send(&b);
        }
    }
}

/// Keys come through a thread, because one cannot wait for the device and for programs at the same
/// time. The pipe has something to read after each of them.
fn read_keys() -> Done<(Receiver<abi::Event>, usize)> {
    const SIZE: usize = size_of::<abi::Event>();
    let mut file = device("keys", false)?;
    let (wake, waker) = rt::proc::pipe(0).map_err(crate::shell::why)?;
    let (send, events) = channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 32 * SIZE];
        loop {
            match file.read(&mut buf) {
                Ok(n) => {
                    for e in buf[..n].as_chunks::<SIZE>().0 {
                        // Every pattern of bits is an event.
                        let e: abi::Event = unsafe { std::ptr::read_unaligned(e.as_ptr().cast()) };
                        if send.send(e).is_err() {
                            return;
                        }
                    }
                    let _ = rt::fs::write_fd(waker, &[0]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return,
            }
        }
    });
    Ok((events, wake))
}

/// A row as it is on the screen, with the column of the caret.
type Shown = (Vec<Cell>, Option<usize>);

/// Draws cells with the fonts of the system.
struct Painter {
    file: File,
    fonts: FontSet,
    width: usize,
    size: f32,
    cell: (i32, i32),
    /// From the top of a row to the line that letters stand on.
    base: i32,
    cols: usize,
    lines: usize,
    shown: Vec<Option<Shown>>,
    row: Vec<Px>,
}

fn font(name: &str) -> &'static [u8] {
    std::fs::read(format!("/sys/fonts/{name}.ttf")).unwrap_or_default().leak()
}

fn wide_font() -> &'static [u8] {
    std::fs::read("/sys/fonts/NotoSansCJK-Regular.otf").unwrap_or_default().leak()
}

impl Painter {
    fn new() -> Done<Self> {
        let size = std::fs::read_to_string("/dev/screen")?;
        let (width, height) =
            size.trim().split_once(' ').and_then(|(w, h)| Some((w.parse::<usize>().ok()?, h.parse::<usize>().ok()?))).ok_or("no size of the screen")?;
        let mono = font("NotoSansMono-Regular");
        let thai = font("NotoSansThai-Regular");
        let mut fonts = FontSet::new(&FontData { regular: mono, bold: mono, mono, thai, thai_bold: thai, cjk: Some(wide_font) });
        let size = (height as f32 / 50.0).round().clamp(13.0, 40.0);
        // Many letters tell their width better than one, which is rounded.
        let cell = ((fonts.measure(&"0".repeat(100), size, Font::Mono) as f32 / 100.0).round() as i32).max(1);
        let (above, _, high) = fonts.line_metrics(size);
        let (cols, lines) = (width / cell as usize, height / high as usize);
        let mut p = Self {
            file: device("screen", true)?,
            fonts,
            width,
            size,
            cell: (cell, high),
            base: above,
            cols,
            lines,
            shown: vec![None; lines],
            row: vec![0; width * high as usize],
        };
        // The rows do not reach all of the screen.
        let empty = GROUND.to_le_bytes().repeat(width);
        for _ in 0..height {
            p.file.write_all(&empty)?;
        }
        Ok(p)
    }

    /// Everything is drawn again.
    fn forget(&mut self) {
        self.shown.fill(None);
    }

    fn draw(&mut self, t: &Tab) -> Done {
        let s = &t.screen;
        let caret = s.caret();
        for y in 0..self.lines {
            let i = (s.top() + y).saturating_sub(t.back);
            let cells = s.row(i).map_or_else(Vec::new, |r| r.cells.clone());
            let now = (cells, (s.caret_shown && caret.0 == i).then(|| caret.1.min(self.cols - 1)));
            if self.shown[y].as_ref() != Some(&now) {
                self.paint(&now);
                let mut line = vec![0u32; self.width];
                let mut out = Vec::with_capacity(self.row.len() * 4);
                for (y, from) in self.row.chunks(self.width).enumerate() {
                    gfx::dither_row(from, &mut line, 0, y);
                    out.extend(line.iter().flat_map(|p| p.to_le_bytes()));
                }
                self.file.seek(SeekFrom::Start((y * self.row.len() * 4) as u64))?;
                self.file.write_all(&out)?;
                self.shown[y] = Some(now);
            }
        }
        Ok(())
    }

    fn paint(&mut self, (cells, caret): &Shown) {
        let (wide, high) = self.cell;
        let mut c = Canvas::new(&mut self.row, self.width as i32, high, self.width as i32);
        c.clear(color::hex(GROUND));
        let mut text = String::new();
        for x in 0..cells.len().max(caret.map_or(0, |x| x + 1)) {
            let one = cells.get(x).copied().unwrap_or(Cell::of(' '));
            if one.ch == Cell::TAIL {
                continue;
            }
            let columns = if cells.get(x + 1).is_some_and(|c| c.ch == Cell::TAIL) { 2 } else { 1 };
            let place = Rect::new(x as i32 * wide, 0, columns * wide, high);
            let (mut ink, mut ground) = colors(one.style);
            if *caret == Some(x) {
                (ink, ground) = (GROUND, CARET);
            }
            let ink = color::hex(ink);
            c.fill_rect(place, color::hex(ground));
            if let Some([left, top, right, bottom]) = block(one.ch) {
                let at = |v: f32, whole: i32| (v * whole as f32).round() as i32;
                let (l, t) = (at(left, place.w), at(top, high));
                c.fill_rect(Rect::new(place.x + l, t, at(right, place.w) - l, at(bottom, high) - t), ink);
            } else if one.ch != ' ' && one.style.bits & bits::HIDDEN == 0 {
                text.clear();
                one.push_to(&mut text);
                let x = place.x + (place.w - self.fonts.measure(&text, self.size, Font::Mono)) / 2;
                // Bold is drawn twice: the system has no bold font of equal widths.
                for x in x..=x + i32::from(one.style.bits & bits::BOLD != 0) {
                    self.fonts.draw_baseline(&mut c, x, self.base, &text, self.size, Font::Mono, ink);
                }
            }
            for (bit, y) in [(bits::UNDERLINE, self.base + 2), (bits::STRIKE, high / 2)] {
                if one.style.bits & bit != 0 {
                    c.fill_rect(Rect::new(place.x, y, place.w, (self.size / 13.0).round() as i32), ink);
                }
            }
        }
    }
}

/// Text and ground as `0xRRGGBB`.
fn colors(s: Style) -> (u32, u32) {
    let of = |ink: Ink, usual: u32| match ink {
        Ink::Usual => usual,
        // Bold is a brighter color as well, as programs expect.
        Ink::Index(i @ 0..8) if s.bits & bits::BOLD != 0 => DARK[i as usize + 8],
        Ink::Index(i) => indexed(i, true),
        Ink::Rgb(r, g, b) => u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b),
    };
    let (mut ink, mut ground) = (of(s.ink, TEXT), of(Ink::Usual, GROUND));
    if s.ground != Ink::Usual {
        ground = of(s.ground, GROUND);
    }
    if s.bits & bits::REVERSE != 0 {
        (ink, ground) = (ground, ink);
    }
    if s.bits & bits::DIM != 0 {
        // Closer to the ground by a third.
        let part = |shift: u32| (((ink >> shift & 0xff) * 2 + (ground >> shift & 0xff)) / 3) << shift;
        ink = part(16) | part(8) | part(0);
    }
    (ink, ground)
}
