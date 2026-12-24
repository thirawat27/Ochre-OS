//! The kernel's side of the window server, which itself is `libs/graphics/wm`.
//!
//! It runs on a kernel thread here. The kernel gives it input, the display and the memory of
//! windows ([`host`]), checks what programs ask of it ([`syscall`]), and keeps what is no matter of
//! windows: notifications, the clipboard, timers and the screen for a panic.

pub mod display;
mod host;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::mm::user;
use crate::permission::{self, Who};
use crate::proc;
use crate::sched::{self, Mutex, WaitQueue};
use crate::users::Cred;
use abi::permission::{INPUT, NOTICES, SCREEN, SETTINGS};
use abi::win::MAX_HEADER;
use abi::{Event, Rect, WinCreate, err, ev, key, mods, win};
use display::Display;
use host::{HW_CURSOR, Kernel};
use windowing::notify::{self, Notes};
use windowing::{Answer, Request, Wm};

static WQ: WaitQueue = WaitQueue::new();
static PENDING: AtomicBool = AtomicBool::new(false);
/// The display has news of its screens.
static SCREENS_CHANGED: AtomicBool = AtomicBool::new(false);
static PANICKED: AtomicBool = AtomicBool::new(false);
static WM: Mutex<Option<Wm<Kernel>>> = Mutex::new(None);
/// Notifications, with whose they are and for whom their actions run.
static NOTES: Mutex<Notes<(Cred, Who)>> = Mutex::new(Notes::new());
/// The text, and whether it is a password or the like.
static CLIPBOARD: Mutex<(String, bool)> = Mutex::new((String::new(), false));
static TIMERS: Mutex<Vec<Timer>> = Mutex::new(Vec::new());
static SCREEN_W: AtomicU32 = AtomicU32::new(0);
static SCREEN_H: AtomicU32 = AtomicU32::new(0);
/// Linear framebuffer for the panic console: (address, stride in pixels, width, height).
static PANIC_FB: crate::sync::SpinLock<Option<(usize, usize, usize, usize)>> = crate::sync::SpinLock::new(None);

pub fn configure(cmdline: &str) {
    HW_CURSOR.store(cmdline.split_whitespace().any(|w| w == "hwcursor"), Ordering::Relaxed);
}

/// Timers one process can have at a time (TIMER_SET).
const MAX_TIMERS_PER_PROCESS: usize = 64;

struct Timer {
    pid: u32,
    id: u32,
    interval: u64,
    next: u64,
}

/// A font straight from the initrd (no copy, no file system call, so it can
/// be fetched while the window server's lock is held).
fn font(name: &str) -> &'static [u8] {
    crate::splash::initrd_file(name).unwrap_or(&[])
}

// ---- public kernel API ----------------------------------------------------------

pub fn init(display: Box<dyn Display>) {
    let (w, h) = display.size();
    set_main_screen(display.linear_fb(), w, h);
    sched::spawn_kernel("wm", move || wm_main(display));
}

/// The main screen has this size. The panic console writes to the framebuffer, which may have moved.
fn set_main_screen(fb: Option<(*mut u32, usize)>, w: u32, h: u32) {
    if let Some((p, s)) = fb {
        *PANIC_FB.lock() = Some((p as usize, s, w as usize, h as usize));
    }
    SCREEN_W.store(w, Ordering::Relaxed);
    SCREEN_H.store(h, Ordering::Relaxed);
}

pub fn input_ready() {
    PENDING.store(true, Ordering::Release);
    WQ.wake_all();
}

fn kick() {
    PENDING.store(true, Ordering::Release);
    WQ.wake_all();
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
    wm.process_exited(pid);
    drop(g);
    TIMERS.lock().retain(|t| t.pid != pid);
    NOTES.lock().process_exited(pid);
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

/// An event for the desktop, if there is one.
fn tell_desktop(e: Event) {
    if let Some(wm) = WM.lock().as_ref() {
        wm.tell_desktop(e);
    }
}

/// `ENODEV` while there is no window server.
fn check_runs() -> Result<(), isize> {
    WM.lock().as_ref().map(|_| ()).ok_or(-err::ENODEV)
}

/// `EPERM` for every program but the desktop.
pub fn check_is_desktop() -> Result<(), isize> {
    WM.lock().as_ref().ok_or(-err::ENODEV)?.check_desktop(proc::current_pid())
}

pub fn notify_crash(pid: u32, name: &str, kind: i32) {
    crate::recovery::crash_report(pid, name, kind);
    if check_runs().is_err() {
        return;
    }
    let (title, body) = if crate::config::get(abi::config::LANGUAGE) == 1 {
        (alloc::format!("\"{name}\" หยุดทำงานและถูกปิดแล้ว"), alloc::format!("{} ส่วนอื่นของระบบทำงานตามปกติ", fault_th(kind)))
    } else {
        (
            alloc::format!("\"{name}\" stopped working and was closed"),
            alloc::format!("Reason: {}. The rest of the system is not affected.", abi::fault::name(kind)),
        )
    };
    let id = NOTES.lock().post(0, (Cred::ROOT, Who::at_desktop()), "system", &title, &body, "", crate::hal::now_ns(), crate::time::unix_time());
    if let Some(id) = id {
        tell_desktop(Event { kind: ev::NOTIFICATIONS_CHANGED, code: id, ..Default::default() });
    }
    tell_desktop(Event { kind: ev::APP_CRASH, code: pid, x: kind, ..Default::default() });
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
    WM.lock().as_ref().map_or(0, |wm| wm.window_count(pid))
}

pub fn settings_changed(key: u32) {
    if let Some(wm) = WM.lock().as_mut() {
        wm.setting_changed(key);
    }
    kick();
}

/// The size of the main screen.
pub fn set_resolution(w: u32, h: u32) -> Result<(), isize> {
    set_size(None, w, h)
}

/// The size of the screen on an output, now or when there is one.
pub fn set_screen_size(output: u32, w: u32, h: u32) -> Result<(), isize> {
    set_size(Some(output), w, h)
}

fn set_size(output: Option<u32>, w: u32, h: u32) -> Result<(), isize> {
    WM.lock().as_mut().ok_or(-err::ENODEV)?.set_screen_size(output, w, h)?;
    kick();
    Ok(())
}

/// The display has news of its screens. Interrupt handlers call this, too.
pub fn screens_changed() {
    SCREENS_CHANGED.store(true, Ordering::Release);
    kick();
}

/// Fade in the splash with a status line before the machine powers off or
/// restarts (called by the SHUTDOWN / REBOOT system calls).
pub fn power_screen(reboot: bool) {
    let img = crate::fs::read_file("/sys/boot/splash.png").ok().and_then(|d| image::decode(&d).ok());
    {
        let mut g = WM.lock();
        let Some(wm) = g.as_mut() else { return };
        let Some(img) = img else { return };
        wm.show_power(&img, reboot);
    }
    kick();
    // Let the fade-in and a few spinner turns show.
    sched::sleep_ms(1200);
}

/// Volumes were mounted or removed: tell every application.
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
    let name = display.name();
    let mut wm = Wm::new(Kernel { display }, (w, h), fonts);
    wm.start(crate::splash::take_image().as_ref());
    klog!("wm: {}x{} on {} (64-bit colour), ready in {} ms", w, h, name, (crate::hal::now_ns() - t0) / 1_000_000);
    *WM.lock() = Some(wm);
    crate::log::CONSOLE_ECHO.store(false, Ordering::Relaxed);

    loop {
        if PANICKED.load(Ordering::Relaxed) {
            sched::sleep_ms(1000);
            continue;
        }
        PENDING.store(false, Ordering::Release);
        run_timers(crate::hal::now_ns());
        let next = WM.lock().as_mut().map_or(u64::MAX, |wm| wm.turn());
        let next_timer = TIMERS.lock().iter().map(|t| t.next).min().unwrap_or(u64::MAX);
        WQ.wait_until_timeout(Some(next.min(next_timer)), || PENDING.load(Ordering::Acquire));
    }
}

fn run_timers(now: u64) {
    let mut fire = Vec::new();
    for t in TIMERS.lock().iter_mut() {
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

// ---- syscalls -----------------------------------------------------------------------

pub fn syscall(num: usize, a: [usize; 6]) -> Result<isize, isize> {
    use abi::sys;
    let p = proc::current_process().ok_or(-err::EINVAL)?;
    match num {
        sys::EVENT_WAIT => event_wait(&p, a[0], a[1]),
        sys::CLIP_GET => {
            let (s, secret) = CLIPBOARD.lock().clone();
            if secret && a[2] & abi::clip::SHOWN != 0 {
                return Err(-err::EPERM);
            }
            let n = text::floor_char(&s, s.len().min(a[1]));
            user::copy_to_user(a[0], &s.as_bytes()[..n])?;
            Ok(n as isize)
        }
        sys::CLIP_SET => {
            check_runs()?;
            let b = user::read_bytes(a[0], a[1].min(256 * 1024))?;
            let secret = a[2] & abi::clip::SECRET != 0;
            *CLIPBOARD.lock() = (String::from_utf8_lossy(&b).into_owned(), secret);
            if let Some(wm) = WM.lock().as_ref() {
                wm.tell_desktop(Event { kind: ev::CLIPBOARD_CHANGED, code: secret.into(), x: p.pid as i32, ..Default::default() });
            }
            Ok(0)
        }
        sys::TIMER_SET => {
            check_runs()?;
            let id = a[0] as u32;
            let mut timers = TIMERS.lock();
            timers.retain(|t| !(t.pid == p.pid && t.id == id));
            if a[1] > 0 {
                if timers.iter().filter(|t| t.pid == p.pid).count() >= MAX_TIMERS_PER_PROCESS {
                    return Err(-err::EAGAIN);
                }
                let iv = (a[1] as u64).saturating_mul(1_000_000);
                timers.push(Timer { pid: p.pid, id, interval: iv, next: crate::hal::now_ns().saturating_add(iv) });
            }
            drop(timers);
            kick();
            Ok(0)
        }
        sys::NOTIFY => {
            let (title, body, mut action) = notify_args(&a)?;
            // The action would run outside of the sandbox of the program.
            if p.sandbox.lock().is_some() {
                action.clear();
            }
            check_runs()?;
            let quiet = crate::config::get(abi::config::DND) == 1;
            let poster = (p.cred(), permission::who());
            let id = NOTES.lock().post(p.pid, poster, &p.name, &title, &body, &action, crate::hal::now_ns(), crate::time::unix_time());
            let id = id.ok_or_else(|| {
                klog!("wm: notify rate limited (pid {} {})", p.pid, p.name);
                -err::EAGAIN
            })?;
            klog!("wm: notify {}\"{}\" from {}", if quiet { "(quiet) " } else { "" }, title, p.name);
            tell_desktop(Event { kind: ev::NOTIFICATIONS_CHANGED, code: if quiet { 0 } else { id }, ..Default::default() });
            kick();
            Ok(id as isize)
        }
        sys::NOTIFY_LIST => {
            permission::check(NOTICES)?;
            let s = NOTES.lock().text();
            let n = text::floor_char(&s, s.len().min(a[1]));
            user::copy_to_user(a[0], &s.as_bytes()[..n])?;
            Ok(s.len() as isize)
        }
        sys::NOTIFY_CLEAR => {
            let poster = NOTES.lock().get(a[0] as u32).map(|n| n.poster.1.clone());
            if !poster.is_some_and(|who| permission::is_from_caller(&who)) {
                permission::check(NOTICES)?;
            }
            check_runs()?;
            if NOTES.lock().clear(a[0] as u32) {
                tell_desktop(Event { kind: ev::NOTIFICATIONS_CHANGED, ..Default::default() });
            }
            Ok(0)
        }
        sys::NOTIFY_OPEN => {
            check_is_desktop()?;
            let mut notes = NOTES.lock();
            let (action, (cred, who)) = notes.get(a[0] as u32).map(|n| (n.action.clone(), n.poster.clone())).ok_or(-err::ENOENT)?;
            notes.clear(a[0] as u32);
            drop(notes);
            tell_desktop(Event { kind: ev::NOTIFICATIONS_CHANGED, ..Default::default() });
            run_action(&action, cred, who);
            Ok(0)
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
            let owner = wm.typed_into()?;
            // What an administrator has opened is for the hands of the user.
            if !permission::who().is_user() {
                proc::may_signal(owner)?;
            }
            wm.press_key(code, ch, held as u16);
            Ok(0)
        }
        _ => ask(&p, num, a),
    }
}

/// Hands a system call to the window server: with what its pointers point to, after the checks that
/// only the kernel can do. Then gives the program the answer.
fn ask(p: &Arc<proc::Process>, num: usize, a: [usize; 6]) -> Result<isize, isize> {
    use abi::sys;
    let with_rect = |before: &[usize], r: Rect, after: usize| {
        let mut all = [0; 6];
        let list = before.iter().copied().chain([r.x, r.y, r.w, r.h].map(|v| v as usize)).chain([after]);
        all.iter_mut().zip(list).for_each(|(to, v)| *to = v);
        all
    };
    let mut args = a;
    let mut data = Vec::new();
    let mut create = None;
    match num {
        sys::UNLOCK => data = user::read_bytes(a[0], a[1].min(abi::user::MAX_PASSWORD + 1))?,
        sys::SCREEN_CAPTURE => permission::check(SCREEN)?,
        sys::SCREEN_PART => {
            args = with_rect(&[], user::read_val(a[0])?, a[2]);
            permission::check(SCREEN)?;
        }
        sys::DRAG_START => {
            let kind = u32::try_from(a[1]).map_err(|_| -err::EINVAL)?;
            // What is too long is refused, not cut: half a text or fewer files are no help.
            if a[3] > abi::drag::MAX {
                return Err(-err::E2BIG);
            }
            data = user::read_bytes(a[2], a[3])?;
            check_carried(kind, core::str::from_utf8(&data).map_err(|_| -err::EINVAL)?)?;
        }
        sys::WM_CONFIG => {
            args[2] = 0;
            if a[0] == abi::wm::RELOAD_WALLPAPER {
                permission::check(SETTINGS)?;
            }
            // The lock is free again below: a question to the user needs it.
            let owner = WM.lock().as_ref().and_then(|wm| wm.get(a[1] as u32).map(|w| w.pid));
            if let Some(owner) = owner.filter(|_| a[0] == abi::wm::CLOSE) {
                // The desktop closes windows of root, too.
                if !permission::who().is_user() {
                    proc::may_end(owner)?;
                }
                args[2] = proc::may_signal(owner).is_ok() as usize;
            }
        }
        sys::WIN_CREATE => {
            let mut wc: WinCreate = user::read_val(a[0])?;
            // The desktop answers questions about programs, so it cannot be one.
            if !permission::who().is_user() {
                wc.flags &= !win::DESKTOP;
            }
            data = user::read_str(wc.title_ptr, wc.title_len.min(256)).unwrap_or_default().into_bytes();
            args = [wc.x as usize, wc.y as usize, wc.w as usize, wc.h as usize, wc.flags as usize, 0];
            create = Some(wc);
        }
        sys::WIN_PRESENT => {
            let r = if a[1] != 0 { user::read_val(a[1])? } else { Rect::new(0, 0, i32::MAX / 2, i32::MAX / 2) };
            args = with_rect(&a[..1], r, 0);
        }
        sys::WIN_SET_TITLE => data = user::read_str(a[1], a[2].min(256))?.into_bytes(),
        sys::WIN_GLASS => args = with_rect(&a[..1], user::read_val(a[1])?, a[2]),
        sys::WIN_ICON => args = with_rect(&a[..1], user::read_val(a[1])?, 0),
        sys::WIN_HEADER => data = user::read_bytes(a[1], a[2].min(MAX_HEADER) * size_of::<[i32; 2]>())?,
        _ => {}
    }
    let mut g = WM.lock();
    let wm = g.as_mut().ok_or(-err::ENODEV)?;
    let answer = wm.serve(&Request { num, pid: p.pid, app: &p.name, a: args, data: &data })?;
    if let (Some(wc), Answer::Value(id)) = (&mut create, &answer) {
        let w = wm.get(*id as u32).ok_or(-err::EBADF)?;
        (wc.out_id, wc.out_buf, wc.out_stride, wc.out_cap) = (w.id, w.buffer.user_va, w.stride as u32, w.buffer.size());
    }
    drop(g);
    if let Some(wc) = create {
        user::write_val(a[0], &wc)?;
        return Ok(0);
    }
    match answer {
        Answer::Value(v) => Ok(v),
        Answer::Bytes(b) => {
            user::copy_to_user(a[1], &b)?;
            Ok(b.len() as isize)
        }
        Answer::Picture(px) => {
            user::write_slice(if num == sys::SCREEN_PART { a[1] } else { a[0] }, &px)?;
            Ok(px.len() as isize)
        }
        Answer::Snapshot(px, w, h) => {
            let (mw, mh) = (a[2].min(4096) as i32, a[3].min(4096) as i32);
            if mw < 2 || mh < 2 {
                return Err(-err::EINVAL);
            }
            let (px, w, h) = windowing::shrink(px, w, h, mw, mh);
            user::write_slice(a[1], &px)?;
            Ok(((w << 16) | h) as isize)
        }
        Answer::Windows(all) => {
            let n = all.len().min(a[1]);
            user::write_slice(a[0], &all[..n])?;
            Ok(n as isize)
        }
        Answer::Screens(all) => {
            user::write_slice(a[0], &all[..all.len().min(a[1])])?;
            Ok(all.len() as isize)
        }
        Answer::Screen(i) => {
            user::write_val(a[0], &i)?;
            Ok(0)
        }
        Answer::Stats(s) => {
            user::write_val(a[0], &s)?;
            Ok(0)
        }
    }
}

/// Whether the calling process may send this to another program.
fn check_carried(kind: u32, data: &str) -> Result<(), isize> {
    if !gfx::carry::is_good(kind, data) {
        return Err(-err::EINVAL);
    }
    if kind == abi::drag::FILES {
        for path in data.split('\n') {
            // So that what the sandbox allows is what the other program opens.
            if crate::fs::normalize("/", path) != path {
                return Err(-err::EINVAL);
            }
            crate::sandbox::check_path(path, false)?;
        }
    }
    Ok(())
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
        // A signal is taken on the way out: a program that waits for the user can be ended, too.
        ev.is_some() || crate::signal::deliverable()
    });
    match ev {
        Some(e) => {
            user::write_val(out, &e)?;
            Ok(1)
        }
        None => Ok(0),
    }
}

/// Start a notification's action (`program [argument]`) as the user who
/// posted it. Bare names are programs in /sys/apps or /home/apps.
fn run_action(action: &str, cred: Cred, who: Who) {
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
