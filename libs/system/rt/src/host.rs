//! Stands in for the kernel when a program of `userland/` runs on the computer of its author
//! (`ochre preview`, see `docs/APPS.md`). It answers the system calls a window needs, plays a
//! script of input and writes pictures of the windows. Files are the ones under `/sys` and `/home`
//! of the folder that ochre has prepared. Time passes by itself only while the program waits, so a
//! preview takes as long as drawing does.

extern crate std;

use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};
use core::slice;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{env, eprintln, fs, io, println};

use abi::permission::op;
use abi::{Event, button, config, err, ev, key, mods, open, sys, win};

const PID: usize = 42;
/// Time between two steps of the script, and before a picture until everything has settled.
const STEP_NS: u64 = 60_000_000;
const SETTLE_NS: u64 = 700_000_000;

struct Win {
    id: u32,
    at: (i32, i32),
    /// Of what is below the title bar.
    size: (i32, i32),
    flags: u32,
    title: String,
    stride: usize,
    pixels: Vec<u64>,
}

impl Win {
    fn bar(&self) -> i32 {
        if self.flags & (win::BORDERLESS | win::DESKTOP) == 0 { win::TITLE_H } else { 0 }
    }

    fn holds(&self, (x, y): (i32, i32)) -> bool {
        x >= self.at.0 && y >= self.at.1 && x < self.at.0 + self.size.0 && y < self.at.1 + self.size.1 + self.bar()
    }
}

enum Open {
    File(fs::File),
    Folder(Vec<abi::DirEntry>),
    Sound,
}

struct Host {
    start: Instant,
    /// Since the start.
    now: u64,
    screen: (i32, i32),
    values: [i64; config::COUNT],
    windows: Vec<Win>,
    files: BTreeMap<usize, Open>,
    events: VecDeque<Event>,
    /// Number, time between two and time of the next one.
    timers: Vec<(u32, u64, u64)>,
    script: VecDeque<String>,
    next_step: u64,
    settled: bool,
    pointer: (i32, i32),
    /// The window that got the press gets what follows.
    held: Option<u32>,
    held_buttons: u32,
    modifiers: u16,
    /// The text, and whether it is a secret.
    clipboard: (String, bool),
    /// What the user is asked, see [`crate::permission::asked`].
    question: String,
    notes: Vec<String>,
    count: u32,
}

static HOST: Mutex<Option<Host>> = Mutex::new(None);

fn var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.is_empty())
}

impl Host {
    fn new() -> Self {
        let screen = var("OCHRE_SCREEN").and_then(|s| pair(&s.replace('x', " "))).unwrap_or((1280, 800));
        let mut values = std::array::from_fn(config::usual);
        values[config::RESOLUTION] = i64::from(screen.0) << 16 | i64::from(screen.1);
        for set in var("OCHRE_SETTINGS").unwrap_or_default().split([',', ' ']).filter(|s| !s.is_empty()) {
            let known = set.split_once('=').and_then(|(k, v)| Some((crate::settings::key_of(k)?, v.parse().ok()?)));
            match known {
                Some((k, v)) => values[k] = v,
                None => eprintln!("preview: no such setting: {set}"),
            }
        }
        let script = var("OCHRE_SCRIPT").unwrap_or_else(|| "shot window".into());
        Self {
            start: Instant::now(),
            now: 1_000_000_000,
            screen,
            values,
            windows: Vec::new(),
            files: BTreeMap::new(),
            events: VecDeque::new(),
            timers: Vec::new(),
            script: script.split([';', '\n']).map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect(),
            next_step: 1_000_000_000 + SETTLE_NS,
            settled: true,
            pointer: (-1, -1),
            held: None,
            held_buttons: 0,
            modifiers: 0,
            clipboard: Default::default(),
            question: String::new(),
            notes: Vec::new(),
            count: 2,
        }
    }

    fn window(&mut self, id: usize) -> Option<&mut Win> {
        self.windows.iter_mut().find(|w| w.id as usize == id)
    }

    fn send(&mut self, kind: u16, window: u32, x: i32, y: i32, code: u32, ch: u32) {
        self.events.push_back(Event { kind, mods: self.modifiers, window, x, y, code, ch });
    }

    fn resize(&mut self, id: usize, (x, y): (i32, i32)) {
        let Some(w) = self.window(id) else { return };
        w.size = (x.min(w.stride as i32), y.min((w.pixels.len() / w.stride) as i32 - win::TITLE_H));
        let (id, (x, y)) = (w.id, w.size);
        self.send(ev::RESIZE, id, x, y, 0, 0);
    }

    fn changed(&mut self, what: u32) {
        let all: Vec<u32> = self.windows.iter().map(|w| w.id).collect();
        all.into_iter().for_each(|id| self.send(ev::SETTINGS_CHANGED, id, 0, 0, what, 0));
    }

    /// The next event, or how long it is until something can happen.
    fn event(&mut self) -> Result<Event, u64> {
        if let Some(e) = self.events.pop_front() {
            return Ok(e);
        }
        for t in &mut self.timers {
            if t.2 <= self.now {
                t.2 = self.now + t.1;
                return Ok(Event { kind: ev::TIMER, code: t.0, ..Default::default() });
            }
        }
        while self.next_step <= self.now {
            self.step();
            if let Some(e) = self.events.pop_front() {
                return Ok(e);
            }
        }
        Err(self.timers.iter().map(|t| t.2).chain([self.next_step]).min().unwrap_or(u64::MAX) - self.now)
    }

    // ---- the script ------------------------------------------------------------------

    fn step(&mut self) {
        let Some(line) = self.script.front().cloned() else {
            println!("preview: done after {:.1} s", self.start.elapsed().as_secs_f32());
            std::process::exit(0);
        };
        let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
        if word == "shot" && !self.settled {
            (self.settled, self.next_step) = (true, self.now + SETTLE_NS);
            return;
        }
        self.script.pop_front();
        (self.settled, self.next_step) = (false, self.now + STEP_NS);
        let number = rest.trim().parse::<i64>();
        match word {
            "sleep" => self.next_step = self.now + number.unwrap_or(0) as u64 * 1_000_000,
            // For work in other threads, which needs time that really passes.
            "real" => std::thread::sleep(Duration::from_millis(number.unwrap_or(0) as u64)),
            "move" | "click" | "rclick" | "mclick" | "dclick" | "down" | "up" => {
                if let Some(at) = pair(rest) {
                    self.point(at);
                }
                let b = match word {
                    "rclick" => button::RIGHT,
                    "mclick" => button::MIDDLE,
                    _ => button::LEFT,
                };
                let times = if word == "dclick" { 2 } else { u32::from(word != "move") };
                for _ in 0..times {
                    if word != "up" {
                        self.press(b, true);
                    }
                    if word != "down" {
                        self.press(b, false);
                    }
                }
            }
            "wheel" | "hwheel" => {
                let kind = if word == "wheel" { ev::WHEEL } else { ev::HWHEEL };
                if let Some((id, x, y)) = self.under() {
                    self.send(kind, id, x, y, number.unwrap_or(1) as i32 as u32, 0);
                }
            }
            "key" => self.keys(rest),
            "type" => rest.chars().for_each(|c| self.letter(c)),
            "size" => {
                if let (Some(to), Some(id)) = (pair(rest), self.windows.first().map(|w| w.id)) {
                    self.resize(id as usize, to);
                }
            }
            "set" => match rest.split_once(' ').and_then(|(k, v)| Some((crate::settings::key_of(k)?, v.trim().parse().ok()?))) {
                Some((k, v)) => {
                    self.values[k] = v;
                    self.changed(k as u32);
                }
                None => eprintln!("preview: no such setting: {rest}"),
            },
            "ask" => {
                self.question = format!("1 {}", rest.trim());
                let to = self.windows.iter().find(|w| w.flags & win::DESKTOP != 0).map_or(0, |w| w.id);
                self.send(ev::PERMISSION, to, 0, 0, 1, 0);
            }
            "copy" => {
                self.call(sys::CLIP_SET, [rest.as_ptr() as usize, rest.len(), 0, 0, 0, 0]);
            }
            "shot" => self.shot(rest.trim()),
            _ => eprintln!("preview: unknown step: {line}"),
        }
    }

    /// The window that the pointer belongs to, and where it is in there.
    fn under(&self) -> Option<(u32, i32, i32)> {
        let at = self.pointer;
        let w = self.windows.iter().find(|w| Some(w.id) == self.held).or_else(|| self.windows.iter().rev().find(|w| w.holds(at)))?;
        Some((w.id, at.0 - w.at.0, at.1 - w.at.1 - w.bar()))
    }

    fn point(&mut self, at: (i32, i32)) {
        let before = self.under().map(|u| u.0);
        self.pointer = at;
        let now = self.under();
        if let Some(id) = before.filter(|b| now.is_none_or(|n| n.0 != *b)) {
            self.send(ev::MOUSE_LEAVE, id, 0, 0, 0, 0);
        }
        if let Some((id, x, y)) = now {
            self.send(ev::MOUSE_MOVE, id, x, y, self.held_buttons, 0);
        }
    }

    fn press(&mut self, b: u32, down: bool) {
        let under = self.under();
        // Popups go when something else is clicked.
        if down {
            let gone: Vec<u32> = self.windows.iter().filter(|w| w.flags & win::POPUP != 0 && under.is_none_or(|u| u.0 != w.id)).map(|w| w.id).collect();
            gone.into_iter().for_each(|id| self.send(ev::CLOSE, id, 0, 0, 0, 0));
        }
        let Some((id, x, y)) = under else { return };
        (self.held, self.held_buttons) = (down.then_some(id), if down { b } else { 0 });
        let Some(w) = self.window(id as usize) else { return };
        let end = w.size.0 - win::TITLE_H / 2;
        if y < 0 && w.bar() > 0 && x > end - 16 {
            if !down {
                self.send(ev::CLOSE, id, 0, 0, 0, 0);
            }
            return;
        }
        self.send(if down { ev::MOUSE_DOWN } else { ev::MOUSE_UP }, id, x, y, b, 0);
    }

    /// The window with the keyboard.
    fn front(&self) -> u32 {
        self.windows.iter().rev().find(|w| w.flags & win::NO_FOCUS == 0).map_or(0, |w| w.id)
    }

    fn keys(&mut self, names: &str) {
        let mut code = None;
        for n in names.split('+') {
            match n {
                "shift" => self.modifiers |= mods::SHIFT,
                "ctrl" => self.modifiers |= mods::CTRL,
                "alt" => self.modifiers |= mods::ALT,
                "win" => self.modifiers |= mods::GUI,
                _ => code = key_named(n),
            }
        }
        match code {
            // What the window server takes for the desktop.
            Some((code, _)) if self.modifiers & mods::GUI != 0 => {
                let what = if code == key::letter(b'v') { 2 } else { u32::from(code == key::letter(b'a')) };
                let to = self.windows.iter().find(|w| w.flags & win::DESKTOP != 0).map_or(0, |w| w.id);
                self.send(ev::START_MENU, to, 0, 0, what, 0);
            }
            Some((code, ch)) => {
                let (to, ch) = (self.front(), if self.modifiers & (mods::CTRL | mods::ALT) == 0 { ch } else { 0 });
                self.send(ev::KEY_DOWN, to, 0, 0, code, ch);
                self.send(ev::KEY_UP, to, 0, 0, code, 0);
            }
            None => eprintln!("preview: no such key: {names}"),
        }
        self.modifiers = 0;
    }

    fn letter(&mut self, c: char) {
        let code = if c.is_ascii_alphabetic() { key::letter(c.to_ascii_lowercase() as u8) } else { key_named(&format!("{c}")).map_or(0, |k| k.0) };
        let to = self.front();
        self.send(ev::KEY_DOWN, to, 0, 0, code, c as u32);
        self.send(ev::KEY_UP, to, 0, 0, code, 0);
    }

    /// Writes a picture of all windows. Its corner is the corner of the screen.
    fn shot(&self, name: &str) {
        let (mut w, mut h) = (1, 1);
        for v in &self.windows {
            w = w.max(v.at.0 + v.size.0);
            h = h.max(v.at.1 + v.size.1 + v.bar());
        }
        let (w, h) = (w.min(self.screen.0) as usize, h.min(self.screen.1) as usize);
        let mut rgb = vec![[96u8, 104, 116]; w * h];
        for v in &self.windows {
            for y in 0..v.size.1 + v.bar() {
                for x in 0..v.size.0 {
                    let (px, py) = (x + v.at.0, y + v.at.1);
                    if px < 0 || py < 0 || px as usize >= w || py as usize >= h {
                        continue;
                    }
                    let p = v.pixels[y as usize * v.stride + x as usize];
                    let to = &mut rgb[py as usize * w + px as usize];
                    let a = p >> 48;
                    for (c, shift) in to.iter_mut().zip([32, 16, 0]) {
                        let new = (p >> shift) & 0xffff;
                        *c = ((new * a + u64::from(*c) * 257 * (0xffff - a)) / 0xffff / 257) as u8;
                    }
                }
            }
        }
        let folder = var("OCHRE_SHOTS").unwrap_or_else(|| ".".into());
        let path = format!("{folder}/{name}.png");
        match fs::write(&path, png(w, h, &rgb)) {
            Ok(()) => println!("preview: took the picture {name}"),
            Err(e) => eprintln!("preview: cannot write {path}: {e}"),
        }
    }

    // ---- the calls -------------------------------------------------------------------

    fn call(&mut self, n: usize, a: [usize; 6]) -> isize {
        match n {
            sys::WIN_CREATE => {
                // SAFETY: the callers in this crate pass what these calls are documented to take.
                let c = unsafe { &mut *(a[0] as *mut abi::WinCreate) };
                let title = text(c.title_ptr, c.title_len);
                let whole = c.flags & (win::DESKTOP | win::LOCK | win::ASK) != 0;
                let size = if whole { self.screen } else { (c.w as i32, c.h as i32) };
                let first = self.windows.first().map(|w| w.size);
                let at = match first {
                    _ if c.flags & win::CENTER == 0 && c.x >= 0 => (c.x, c.y),
                    Some(f) => (((f.0 - size.0) / 2).max(0), ((f.1 - size.1) / 2).max(0)),
                    None => (0, 0),
                };
                let (stride, rows) = (size.0.max(self.screen.0) as usize, size.1.max(self.screen.1) + win::TITLE_H);
                let id = self.count;
                self.count += 1;
                let w = Win { id, at, size, flags: c.flags, title, stride, pixels: vec![0; stride * rows as usize] };
                (c.out_id, c.out_stride) = (id, stride as u32);
                (c.out_buf, c.out_cap) = (w.pixels.as_ptr() as usize, w.pixels.len() * 8);
                let over = if w.flags & win::DESKTOP != 0 { 0 } else { self.windows.len() };
                self.windows.insert(over, w);
                if c.flags & win::NO_FOCUS == 0 {
                    self.send(ev::FOCUS, id, 0, 0, 0, 0);
                }
                0
            }
            sys::WIN_DESTROY => {
                self.windows.retain(|w| w.id as usize != a[0]);
                0
            }
            sys::WIN_SET_TITLE => {
                let title = text(a[1], a[2]);
                self.window(a[0]).map_or(-err::EINVAL, |w| {
                    w.title = title;
                    0
                })
            }
            sys::WIN_MOVE => self.window(a[0]).map_or(-err::EINVAL, |w| {
                w.at = (a[1] as i32, a[2] as i32);
                0
            }),
            sys::WIN_PRESENT | sys::WIN_SET_CURSOR | sys::WIN_GLASS | sys::WIN_ICON | sys::WIN_HEADER | sys::WM_CONFIG => 0,
            sys::WIN_RESIZE => {
                self.resize(a[0], (a[1] as i32, a[2] as i32));
                0
            }
            sys::WIN_INFO => {
                let title = |t: &str| {
                    let mut b = [0u8; 64];
                    let n = t.len().min(64);
                    b[..n].copy_from_slice(&t.as_bytes()[..n]);
                    b
                };
                let list: Vec<abi::WinInfo> = self
                    .windows
                    .iter()
                    .map(|w| abi::WinInfo {
                        id: w.id,
                        pid: PID as u32,
                        rect: abi::Rect::new(w.at.0, w.at.1, w.size.0, w.size.1 + w.bar()),
                        flags: w.flags,
                        title: title(&w.title),
                        app: name32(&program()),
                        focused: u32::from(w.id == self.front()),
                        ..Default::default()
                    })
                    .collect();
                give(&list, a[0], a[1])
            }
            sys::SCREEN_INFO => put(
                a[0],
                abi::ScreenInfo {
                    width: self.screen.0 as u32,
                    height: self.screen.1 as u32,
                    cursor_x: self.pointer.0,
                    cursor_y: self.pointer.1,
                    flags: 1,
                    refresh: 60,
                },
            ),
            sys::SCREENS => {
                let rect = abi::Rect::new(0, 0, self.screen.0, self.screen.1);
                give(&[abi::ScreenPlace { output: 0, main: 1, rect, room: rect }], a[0], a[1])
            }
            sys::SCREEN_CAPTURE => {
                let (w, h) = (self.screen.0 as usize, self.screen.1 as usize);
                let out = bytes_of::<u64>(a[0], a[1].min(w * h));
                for (i, p) in out.iter_mut().enumerate() {
                    let (x, y) = ((i % w) as u64, (i / w) as u64);
                    *p = 0xffff << 48 | (0x3000 + x * 40) << 32 | (0x5000 + y * 30) << 16 | 0x9000;
                }
                (w * h) as isize
            }
            // The same picture for every part.
            sys::SCREEN_PART => {
                // SAFETY: as for `WIN_CREATE`.
                let r = unsafe { *(a[0] as *const abi::Rect) };
                let out = bytes_of::<u64>(a[1], a[2].min((r.w * r.h) as usize));
                for (i, p) in out.iter_mut().enumerate() {
                    let (x, y) = ((i as i32 % r.w + r.x) as u64, (i as i32 / r.w + r.y) as u64);
                    *p = 0xffff << 48 | (0x3000 + x * 40) << 32 | (0x5000 + y * 30) << 16 | 0x9000;
                }
                out.len() as isize
            }
            sys::TIMER_SET => {
                self.timers.retain(|t| t.0 != a[0] as u32);
                if a[1] > 0 {
                    let every = a[1] as u64 * 1_000_000;
                    self.timers.push((a[0] as u32, every, self.now + every));
                }
                0
            }
            sys::CLIP_SET => {
                self.clipboard = (text(a[0], a[1]), a[2] & abi::clip::SECRET != 0);
                let to = self.windows.iter().find(|w| w.flags & win::DESKTOP != 0).map(|w| w.id);
                if let Some(to) = to {
                    self.send(ev::CLIPBOARD_CHANGED, to, PID as i32, 0, self.clipboard.1.into(), 0);
                }
                0
            }
            sys::CLIP_GET if self.clipboard.1 && a[2] & abi::clip::SHOWN != 0 => -err::EPERM,
            sys::CLIP_GET => give(self.clipboard.0.as_bytes(), a[0], a[1]),
            sys::NOTIFY => {
                let note = format!("{}\t{}\t{}\t{}\t{}", self.notes.len() + 1, seconds(), program(), text(a[0], a[1]), text(a[2], a[3]).replace('\n', "\r"));
                println!("preview: notify {note:?}");
                self.notes.insert(0, note);
                let (front, id) = (self.windows.first().map_or(0, |w| w.id), self.notes.len() as u32);
                self.send(ev::NOTIFICATIONS_CHANGED, front, 0, 0, id, 0);
                id as isize
            }
            sys::NOTIFY_LIST => give(self.notes.join("\n").as_bytes(), a[0], a[1]),
            sys::NOTIFY_CLEAR => {
                self.notes.retain(|n| a[0] != 0 && !n.starts_with(&format!("{}\t", a[0])));
                0
            }
            sys::CONFIG_GET => self.values.get(a[0]).copied().unwrap_or(0) as isize,
            sys::CONFIG_SET if a[0] < config::COUNT => {
                self.values[a[0]] = a[1] as i64;
                self.changed(a[0] as u32);
                0
            }
            sys::UPTIME => self.now as isize,
            sys::TIME => (seconds() * 1000) as isize,
            sys::GETPID | sys::GETTID => PID as isize,
            sys::PS => {
                let one = |pid: u32, name: &str, mem_kb: u64, cpu_ms: u64| abi::ProcInfo {
                    pid,
                    ppid: 1,
                    state: 2,
                    cpu: pid % 4,
                    threads: 1 + pid % 5,
                    windows: u32::from(name == program()),
                    mem_kb,
                    cpu_ms,
                    name: name32(name),
                };
                let busy = self.now / 40_000_000;
                let all = [
                    one(1, "init", 900, 40),
                    one(7, "desktop", 48_200, 900 + busy),
                    one(PID as u32, &program(), 22_800, busy),
                    one(51, "browser", 61_000, 4300),
                    one(58, "terminal", 14_300, 210),
                ];
                give(&all, a[0], a[1])
            }
            sys::SYSINFO => {
                let mut version = [0; 32];
                version[..abi::VERSION.len()].copy_from_slice(abi::VERSION.as_bytes());
                put(
                    a[0],
                    abi::SysInfo {
                        total_mem: 2 << 30,
                        free_mem: (1340 << 20) - (self.now / 100_000 % (90 << 20)),
                        kernel_heap: 24 << 20,
                        uptime_ms: self.now / 1_000_000,
                        ncpu: 4,
                        nproc: 5,
                        arch: 1,
                        _pad: 0,
                        version,
                    },
                )
            }
            sys::CPU_STATS => {
                let ms = self.now / 1_000_000;
                let all: Vec<abi::CpuStat> =
                    (1..5).map(|i| abi::CpuStat { busy_ms: ms * i / 11 + ms % (300 * i), idle_ms: ms * (11 - i) / 11, ..Default::default() }).collect();
                give(&all, a[0], a[1])
            }
            sys::POWER_INFO => {
                put(a[0], abi::PowerInfo { objects: 40, power_button: 1, batteries: 1, percent: 76, battery_state: 2, ac: 2, lid: 1, ..Default::default() })
            }
            sys::NET_INFO => {
                let mut driver = [0; 16];
                driver[..10].copy_from_slice(b"virtio-net");
                let n = abi::NetInfo {
                    up: 1,
                    has_ip: 1,
                    ip: [10, 0, 2, 15],
                    prefix: 24,
                    gateway: [10, 0, 2, 2],
                    dns: [10, 0, 2, 3],
                    mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
                    rx_packets: 5120,
                    tx_packets: 3310,
                    driver,
                    ..Default::default()
                };
                put(a[0], n)
            }
            sys::AUDIO_INFO => {
                let mut driver = [0; 16];
                driver[..3].copy_from_slice(b"hda");
                put(a[0], abi::AudioInfo { present: 1, rate: 48000, channels: 2, volume: self.values[config::VOLUME] as u32, driver })
            }
            sys::AUDIO_OPEN => self.keep(Open::Sound),
            sys::DISK_LIST => give(b"vda\t4194304\tb\tVirtual disk\nsda\t62500864\t-\tUSB stick\n", a[0], a[1]),
            sys::MOUNTS => give(b"/sys initrd initrd\n/tmp ramfs ramfs\n/home vdap2 'OCHRE HOME' ext4\n/usb0 sdap1 'TRAVEL' fat32\n", a[0], a[1]),
            sys::DISK_SPACE => match space_of(&text(a[0], a[1])) {
                Some(s) => put(a[2], s),
                None => -err::EINVAL,
            },
            sys::DMESG => {
                let lines: String = (0..60)
                    .map(|i| {
                        format!(
                            "[{:5}.{:06}] {}\n",
                            i / 7,
                            i * 7919 % 999_983,
                            [
                                "net: link is up",
                                "wm: desktop is up",
                                "proc: started pid 47 /sys/apps/desktop",
                                "ext4: /home mounted",
                                "audio: hda 48000 Hz 2 ch"
                            ][i % 5]
                        )
                    })
                    .collect();
                give(lines.as_bytes(), a[0], a[1])
            }
            sys::GETUID | sys::GETGID => 1000,
            sys::USER_NAME | sys::GROUP_NAME => give(if a[0] == 0 { b"root" } else { b"user" }, a[1], a[2]),
            sys::GETRANDOM => {
                let mut x = self.start.elapsed().as_nanos() as u64 | 1;
                for b in bytes_of::<u8>(a[0], a[1]) {
                    x = (x ^ x << 13 ^ x >> 7).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                    *b = (x >> 32) as u8;
                }
                0
            }
            sys::GETARGS => {
                let args: Vec<u8> = env::args().skip(1).flat_map(|a| (a + "\0").into_bytes()).collect();
                give(&args, a[0], a[1])
            }
            sys::GETENV => -err::ENOENT,
            sys::ACT_FOR => 0,
            sys::PRESS_KEY => {
                println!("preview: key {:#x} {:?} {}", a[0], char::from_u32(a[1] as u32), a[2]);
                0
            }
            sys::PERMISSION => match a[0] {
                op::LIST => give(b"ask\n+-??- /home/apps/player.oapp\n???+? /home/tools/tidy.sh\n", a[1], a[2]),
                op::ASKED => give(self.question.as_bytes(), a[1], a[2]),
                op::ANSWER => {
                    println!("preview: answer {}", a[2]);
                    0
                }
                _ => 0,
            },
            sys::PROGRAM_FILE => match env::var("OCHRE_APP") {
                Ok(path) if a[0] == 0 => give(path.as_bytes(), a[1], a[2]),
                _ => -err::ENOENT,
            },
            sys::SPAWN | sys::SPAWN_EX => {
                println!("preview: would start {} {:?}", text(a[0], a[1]), text(a[2], a[3]).split_terminator('\0').collect::<Vec<_>>());
                100
            }
            sys::LOG => {
                std::print!("{}", text(a[0], a[1]));
                0
            }
            sys::SHUTDOWN | sys::REBOOT | sys::EXIT => std::process::exit(0),
            sys::OPEN => match self.open(&text(a[0], a[1]), a[2]) {
                Ok(o) => self.keep(o),
                Err(e) => code(&e),
            },
            sys::CLOSE => self.files.remove(&a[0]).map_or(-err::EBADF, |_| 0),
            sys::READ => match self.files.get_mut(&a[0]) {
                Some(Open::File(f)) => f.read(bytes_of(a[1], a[2])).map_or_else(|e| code(&e), |n| n as isize),
                _ => -err::EBADF,
            },
            sys::WRITE => match self.files.get_mut(&a[0]) {
                Some(Open::File(f)) => f.write(bytes_of(a[1], a[2])).map_or_else(|e| code(&e), |n| n as isize),
                Some(Open::Sound) => a[2] as isize,
                _ => -err::EBADF,
            },
            sys::SEEK => match self.files.get_mut(&a[0]) {
                Some(Open::File(f)) => {
                    let to = [SeekFrom::Start(a[1] as u64), SeekFrom::Current(a[1] as i64), SeekFrom::End(a[1] as i64)][a[2].min(2)];
                    f.seek(to).map_or_else(|e| code(&e), |n| n as isize)
                }
                _ => -err::EBADF,
            },
            sys::FTRUNCATE => match self.files.get_mut(&a[0]) {
                Some(Open::File(f)) => done(f.set_len(a[1] as u64)),
                _ => -err::EBADF,
            },
            sys::FSYNC => 0,
            sys::FSTAT => match self.files.get(&a[0]) {
                Some(Open::File(f)) => f.metadata().map_or_else(|e| code(&e), |m| put(a[1], stat(&m))),
                _ => -err::EBADF,
            },
            sys::STAT => fs::metadata(text(a[0], a[1])).map_or_else(|e| code(&e), |m| put(a[2], stat(&m))),
            sys::LSTAT => fs::symlink_metadata(text(a[0], a[1])).map_or_else(|e| code(&e), |m| put(a[2], stat(&m))),
            sys::READDIR => match self.files.get_mut(&a[0]) {
                Some(Open::Folder(all)) => {
                    let now: Vec<_> = all.drain(..a[2].min(all.len())).collect();
                    give(&now, a[1], a[2])
                }
                _ => -err::ENOTDIR,
            },
            sys::MKDIR => done(fs::create_dir(text(a[0], a[1]))),
            sys::UNLINK => {
                let path = text(a[0], a[1]);
                let folder = fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
                done(if folder { fs::remove_dir(path) } else { fs::remove_file(path) })
            }
            sys::RENAME => {
                let to = text(a[2], a[3]);
                if fs::symlink_metadata(&to).is_ok() { -err::EEXIST } else { done(fs::rename(text(a[0], a[1]), to)) }
            }
            sys::GETCWD => give(b"/home", a[0], a[1]),
            sys::CHMOD | sys::CHOWN | sys::AUDIO_VOLUME | sys::KILL | sys::YIELD | sys::SIG_ACTION | sys::SIG_MASK | sys::WM_STATS | sys::NET_INFO6 => 0,
            _ => -err::ENOSYS,
        }
    }

    fn open(&self, path: &str, flags: usize) -> io::Result<Open> {
        let folder = fs::metadata(path).is_ok_and(|m| m.is_dir());
        if flags & open::DIRECTORY != 0 || folder {
            let mut all = Vec::new();
            for e in fs::read_dir(path)? {
                let e = e?;
                let (name, m) = (e.file_name().to_string_lossy().into_owned(), e.metadata()?);
                let mut d =
                    abi::DirEntry { size: m.len(), mtime: age(&m), is_dir: u8::from(m.is_dir()), name_len: name.len().min(255) as u8, ..Default::default() };
                let n = d.name_len as usize;
                d.name[..n].copy_from_slice(&name.as_bytes()[..n]);
                all.push(d);
            }
            return Ok(Open::Folder(all));
        }
        let has = |f: usize| flags & f != 0;
        let f = fs::OpenOptions::new()
            .read(has(open::READ))
            .write(has(open::WRITE) && !has(open::APPEND))
            .append(has(open::APPEND))
            .create(has(open::CREATE))
            .truncate(has(open::TRUNCATE))
            .open(path)?;
        Ok(Open::File(f))
    }

    fn keep(&mut self, o: Open) -> isize {
        let fd = (3..).find(|n| !self.files.contains_key(n)).unwrap_or(3);
        self.files.insert(fd, o);
        fd as isize
    }
}

fn host() -> MutexGuard<'static, Option<Host>> {
    let mut h = HOST.lock().unwrap_or_else(|e| e.into_inner());
    h.get_or_insert_with(Host::new);
    h
}

/// Answers a system call as the kernel would.
pub fn call(n: usize, a: [usize; 6]) -> isize {
    match n {
        sys::EVENT_WAIT => {
            let mut limit = if a[1] == usize::MAX { u64::MAX } else { a[1] as u64 * 1_000_000 };
            loop {
                let mut guard = host();
                let Some(h) = guard.as_mut() else { return 0 };
                match h.event() {
                    Ok(e) => {
                        put(a[0], e);
                        return 1;
                    }
                    Err(_) if limit == 0 => return 0,
                    Err(free) => {
                        let go = free.min(limit);
                        h.now += go;
                        limit -= if limit == u64::MAX { 0 } else { go };
                    }
                }
                drop(guard);
                // Other threads get a turn.
                std::thread::sleep(Duration::from_micros(200));
            }
        }
        sys::SLEEP => {
            std::thread::sleep(Duration::from_millis(a[0] as u64));
            0
        }
        _ => host().as_mut().map_or(-err::ENOSYS, |h| h.call(n, a)),
    }
}

// ---- small things --------------------------------------------------------------------

fn program() -> String {
    var("OCHRE_PROGRAM").unwrap_or_else(|| "app".into())
}

fn pair(s: &str) -> Option<(i32, i32)> {
    let mut n = s.split_whitespace().map(|v| v.parse().ok());
    Some((n.next()??, n.next()??))
}

/// Unix time; `OCHRE_TIME` holds it still, for pictures that are the same every time.
fn seconds() -> u64 {
    var("OCHRE_TIME").and_then(|t| t.parse().ok()).unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

fn key_named(name: &str) -> Option<(u32, u32)> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let sign = [
            ('-', key::MINUS),
            ('=', key::EQUAL),
            ('.', key::DOT),
            (',', key::COMMA),
            ('/', key::SLASH),
            (';', key::SEMICOLON),
            ('\'', key::APOSTROPHE),
            ('[', key::LBRACKET),
            (']', key::RBRACKET),
            (' ', key::SPACE),
        ];
        let code = match c {
            'a'..='z' => key::letter(c as u8),
            '1'..='9' => key::N1 + c as u32 - '1' as u32,
            '0' => key::N0,
            _ => sign.iter().find(|s| s.0 == c)?.1,
        };
        return Some((code, c as u32));
    }
    let code = match name {
        "ret" | "enter" => key::ENTER,
        "esc" => key::ESCAPE,
        "tab" => key::TAB,
        "spc" | "space" => return Some((key::SPACE, 32)),
        "backspace" => key::BACKSPACE,
        "delete" => key::DELETE,
        "left" => key::LEFT,
        "right" => key::RIGHT,
        "up" => key::UP,
        "down" => key::DOWN,
        "home" => key::HOME,
        "end" => key::END,
        "pgup" => key::PAGEUP,
        "pgdn" => key::PAGEDOWN,
        _ => key::f(name.strip_prefix('f')?.parse().ok()?),
    };
    Some((code, 0))
}

fn text(ptr: usize, len: usize) -> String {
    String::from_utf8_lossy(bytes_of(ptr, len)).into_owned()
}

fn bytes_of<T: 'static>(ptr: usize, len: usize) -> &'static mut [T] {
    if ptr == 0 || len == 0 {
        return &mut [];
    }
    // SAFETY: the wrappers in this crate pass the address and the length of memory that they own
    // until the call returns, as the kernel needs it too.
    unsafe { slice::from_raw_parts_mut(ptr as *mut T, len) }
}

fn put<T: 'static>(to: usize, v: T) -> isize {
    if let Some(p) = bytes_of(to, 1).first_mut() {
        *p = v;
    }
    0
}

/// Copies what fits, and returns the length of all.
fn give<T: Clone + 'static>(from: &[T], to: usize, len: usize) -> isize {
    let n = from.len().min(len);
    bytes_of(to, n).clone_from_slice(&from[..n]);
    from.len() as isize
}

/// Space on the disks of `MOUNTS`, or nothing for what is not on one.
fn space_of(path: &str) -> Option<abi::DiskSpace> {
    let on = |mount: &str| path.strip_prefix(mount).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    if on("/home") {
        Some(abi::DiskSpace { total: 2 << 30, free: 1300 << 20 })
    } else if on("/usb0") {
        Some(abi::DiskSpace { total: 62_500_864 * 512, free: 21 << 30 })
    } else {
        None
    }
}

fn name32(s: &str) -> [u8; 32] {
    let mut b = [0; 32];
    let n = s.len().min(32);
    b[..n].copy_from_slice(&s.as_bytes()[..n]);
    b
}

fn age(m: &fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn stat(m: &fs::Metadata) -> abi::Stat {
    abi::Stat {
        size: m.len(),
        mtime: age(m),
        uid: 1000,
        gid: 1000,
        mode: if m.is_dir() { 0o755 } else { 0o644 },
        is_dir: u8::from(m.is_dir()),
        is_link: u8::from(m.is_symlink()),
        ..Default::default()
    }
}

fn done(r: io::Result<()>) -> isize {
    r.map_or_else(|e| code(&e), |()| 0)
}

fn code(e: &io::Error) -> isize {
    use io::ErrorKind::*;
    -match e.kind() {
        NotFound => err::ENOENT,
        AlreadyExists => err::EEXIST,
        PermissionDenied => err::EACCES,
        DirectoryNotEmpty => err::ENOTEMPTY,
        NotADirectory => err::ENOTDIR,
        IsADirectory => err::EISDIR,
        _ => err::EIO,
    }
}

fn png(w: usize, h: usize, rgb: &[[u8; 3]]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for row in rgb.chunks(w) {
        raw.push(0);
        raw.extend(row.iter().flatten());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let from = out.len();
        out.extend(kind);
        out.extend(data);
        let sum = !out[from..].iter().fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(*b), |c, _| if c & 1 != 0 { 0xedb8_8320 ^ c >> 1 } else { c >> 1 }));
        out.extend(sum.to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    head.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 4));
    chunk(b"IEND", &[]);
    out
}
