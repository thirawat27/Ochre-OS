//! Raw window-system calls (programs with windows use `alovira-ochre` instead).

use abi::{Event, Rect, ScreenInfo, ScreenPlace, WinCreate, WinInfo};

use crate::sys::{self, call0, call1, call2, call3, call4, check};

pub struct RawWindow {
    pub id: u32,
    pub buf: *mut u64,
    pub stride: u32,
    pub width: u32,
    pub height: u32,
    pub cap: usize,
}

pub fn create(title: &str, x: i32, y: i32, w: u32, h: u32, flags: u32) -> Result<RawWindow, isize> {
    let mut a = WinCreate { x, y, w, h, flags, title_ptr: title.as_ptr() as usize, title_len: title.len(), ..Default::default() };
    check(call1(sys::WIN_CREATE, &mut a as *mut WinCreate as usize))?;
    Ok(RawWindow { id: a.out_id, buf: a.out_buf as *mut u64, stride: a.out_stride, width: w, height: h, cap: a.out_cap })
}

pub fn present(id: u32, r: Rect) {
    call2(sys::WIN_PRESENT, id as usize, &r as *const Rect as usize);
}

pub fn destroy(id: u32) {
    call1(sys::WIN_DESTROY, id as usize);
}

pub fn set_title(id: u32, title: &str) {
    call3(sys::WIN_SET_TITLE, id as usize, title.as_ptr() as usize, title.len());
}

/// Pointer shape ([`abi::cursor`]) over the window's client area.
pub fn set_cursor(id: u32, shape: u32) {
    call2(sys::WIN_SET_CURSOR, id as usize, shape as usize);
}

pub fn move_to(id: u32, x: i32, y: i32) {
    call3(sys::WIN_MOVE, id as usize, x as usize, y as usize);
}

pub fn resize(id: u32, w: u32, h: u32) -> Result<(), isize> {
    check(call3(sys::WIN_RESIZE, id as usize, w as usize, h as usize)).map(|_| ())
}

/// Wait for the next event; `timeout_ms = None` waits forever. Returns None on timeout.
pub fn event_wait(timeout_ms: Option<u64>) -> Option<Event> {
    let mut e = Event::default();
    let t = timeout_ms.map(|t| t as usize).unwrap_or(usize::MAX);
    let r = call2(sys::EVENT_WAIT, &mut e as *mut Event as usize, t);
    if r > 0 { Some(e) } else { None }
}

/// Fire an `ev::TIMER` event with `code = id` every `ms` milliseconds (0 stops it).
pub fn timer_set(id: u32, ms: u64) {
    call2(sys::TIMER_SET, id as usize, ms as usize);
}

pub fn clip_set(text: &str) {
    call3(sys::CLIP_SET, text.as_ptr() as usize, text.len(), 0);
}

/// Copies a password or the like, which the desktop does not keep in its list of what was copied.
pub fn clip_set_secret(text: &str) {
    call3(sys::CLIP_SET, text.as_ptr() as usize, text.len(), abi::clip::SECRET);
}

/// What was copied, unless it is a secret or has more than `most` bytes.
pub fn clip_shown(most: usize) -> Option<alloc::string::String> {
    // Room for one character more tells whether there is more.
    let mut buf = alloc::vec![0u8; most + 4];
    let n = check(call3(sys::CLIP_GET, buf.as_mut_ptr() as usize, buf.len(), abi::clip::SHOWN)).ok()? as usize;
    buf.truncate(n);
    alloc::string::String::from_utf8(buf).ok().filter(|t| t.len() <= most)
}

pub fn clip_get() -> alloc::string::String {
    let mut buf = alloc::vec![0u8; 64 * 1024];
    let n = call2(sys::CLIP_GET, buf.as_mut_ptr() as usize, buf.len());
    buf.truncate(n.max(0) as usize);
    alloc::string::String::from_utf8_lossy(&buf).into_owned()
}

/// What is dragged out of a window goes on to other programs ([`abi::drag`]).
pub fn drag_start(window: u32, kind: u32, data: &str) -> Result<(), isize> {
    check(call4(sys::DRAG_START, window as usize, kind as usize, data.as_ptr() as usize, data.len())).map(|_| ())
}

/// Says what a window would do with what is over it.
pub fn drag_answer(window: u32, effect: u32) {
    call2(sys::DRAG_ANSWER, window as usize, effect as usize);
}

/// What was dropped on a window, once.
pub fn drag_take(window: u32) -> Option<alloc::string::String> {
    let len = check(call3(sys::DRAG_TAKE, window as usize, 0, 0)).ok()?;
    let mut buf = alloc::vec![0u8; len as usize];
    check(call3(sys::DRAG_TAKE, window as usize, buf.as_mut_ptr() as usize, buf.len())).ok()?;
    alloc::string::String::from_utf8(buf).ok()
}

/// What the compositor has done since boot (frames, time spent, pixels).
pub fn wm_stats() -> abi::WmStats {
    let mut s = abi::WmStats::default();
    call1(sys::WM_STATS, &mut s as *mut abi::WmStats as usize);
    s
}

pub fn screen_info() -> ScreenInfo {
    let mut s = ScreenInfo::default();
    call1(sys::SCREEN_INFO, &mut s as *mut ScreenInfo as usize);
    s
}

/// All screens, the main one first.
pub fn screens() -> alloc::vec::Vec<ScreenPlace> {
    let mut all = alloc::vec![ScreenPlace::default(); abi::config::MAX_SCREENS];
    let n = call2(sys::SCREENS, all.as_mut_ptr() as usize, all.len());
    all.truncate(n.max(0) as usize);
    all
}

/// The screen at a place on the desktop, or the main one.
pub fn screen_at(x: i32, y: i32) -> ScreenPlace {
    let all = screens();
    all.iter().find(|s| s.rect.contains(x, y)).or(all.first()).copied().unwrap_or_default()
}

/// Copy a part of the desktop, over several screens if it is so large, into `buf` (width*height
/// 64-bit pixels).
pub fn screen_part(r: Rect, buf: &mut [u64]) -> Result<usize, isize> {
    check(call3(sys::SCREEN_PART, &r as *const Rect as usize, buf.as_mut_ptr() as usize, buf.len()))
}

/// Press and let go of a key ([`abi::key`]) in the window that has the focus, which gets `ch` as what
/// it types. `mods`: Shift, Ctrl and Alt ([`abi::mods`]).
pub fn press_key(code: u32, ch: Option<char>, mods: u16) -> Result<(), isize> {
    check(call3(sys::PRESS_KEY, code as usize, ch.map_or(0, |c| c as usize), mods as usize)).map(|_| ())
}

/// Copy the composed main screen into `buf` (width*height 64-bit pixels).
pub fn screen_capture(buf: &mut [u64]) -> Result<usize, isize> {
    check(call2(sys::SCREEN_CAPTURE, buf.as_mut_ptr() as usize, buf.len()))
}

pub fn windows() -> alloc::vec::Vec<WinInfo> {
    let mut v = alloc::vec![WinInfo::default(); 64];
    let n = call2(sys::WIN_INFO, v.as_mut_ptr() as usize, v.len());
    v.truncate((n.max(0) as usize).min(64));
    v
}

/// Window manager control: `op` from [`abi::wm`].
pub fn wm_config(op: usize, value: usize) -> isize {
    call2(sys::WM_CONFIG, op, value)
}

/// Only this part of a glass window is frosted and takes clicks where nothing is drawn.
pub fn set_glass(id: u32, r: Rect, radius: u32) {
    call3(sys::WIN_GLASS, id as usize, &r as *const Rect as usize, radius as usize);
}

/// Where the title bar of a window holds something of the program: from x to x.
pub fn set_header(id: u32, places: &[[i32; 2]]) {
    call3(sys::WIN_HEADER, id as usize, places.as_ptr() as usize, places.len());
}

/// Where window `id` goes on the screen when it is minimized (desktop only).
pub fn set_icon_place(id: u32, r: Rect) {
    call2(sys::WIN_ICON, id as usize, &r as *const Rect as usize);
}

/// A picture of window `id` that fits in `w` x `h` pixels (desktop only): its size and pixels.
pub fn snapshot(id: u32, w: u32, h: u32) -> Result<(u32, u32, alloc::vec::Vec<u64>), isize> {
    let mut buf = alloc::vec![0u64; w as usize * h as usize];
    let r = check(crate::sys::call4(sys::WIN_SNAPSHOT, id as usize, buf.as_mut_ptr() as usize, w as usize, h as usize))?;
    let (w, h) = ((r >> 16) as u32, (r & 0xffff) as u32);
    buf.truncate(w as usize * h as usize);
    Ok((w, h, buf))
}

// ---- notifications and locking -------------------------------------------------------

/// One entry of the notification list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub id: u32,
    /// Unix time it was posted.
    pub time: u64,
    /// The program that posted it.
    pub app: alloc::string::String,
    pub title: alloc::string::String,
    pub body: alloc::string::String,
}

/// Post a notification: a toast in the corner (unless Do Not Disturb is on)
/// that is also kept in the list. `action` (`program [argument]`, may be
/// empty) starts when the toast is clicked. `EAGAIN` after 10 in a minute.
pub fn notify(title: &str, body: &str, action: &str) -> Result<u32, isize> {
    let r = unsafe {
        crate::sys::syscall6(sys::NOTIFY, title.as_ptr() as usize, title.len(), body.as_ptr() as usize, body.len(), action.as_ptr() as usize, action.len())
    };
    check(r).map(|v| v as u32)
}

/// The notifications, newest first.
pub fn notifications() -> alloc::vec::Vec<Notification> {
    let mut buf = alloc::vec![0u8; 16 * 1024];
    loop {
        let n = call2(sys::NOTIFY_LIST, buf.as_mut_ptr() as usize, buf.len());
        if n < 0 {
            return alloc::vec::Vec::new();
        }
        if n as usize > buf.len() {
            buf.resize(n as usize, 0);
            continue;
        }
        let text = alloc::string::String::from_utf8_lossy(&buf[..n as usize]).into_owned();
        return text
            .lines()
            .filter_map(|l| {
                let f: alloc::vec::Vec<&str> = l.splitn(5, '\t').collect();
                if f.len() != 5 {
                    return None;
                }
                Some(Notification { id: f[0].parse().ok()?, time: f[1].parse().ok()?, app: f[2].into(), title: f[3].into(), body: f[4].replace('\r', "\n") })
            })
            .collect();
    }
}

/// Remove one notification, or all of them with `id` 0.
pub fn clear_notifications(id: u32) {
    call1(sys::NOTIFY_CLEAR, id as usize);
}

/// Start what a click on a notification starts, and remove it (desktop only).
pub fn open_notification(id: u32) -> Result<(), isize> {
    check(call1(sys::NOTIFY_OPEN, id as usize)).map(|_| ())
}

/// Check the password of the locked session (desktop only). The answer is an `ev::LOCKED`.
pub fn unlock(password: &str) -> Result<(), isize> {
    check(call2(sys::UNLOCK, password.as_ptr() as usize, password.len())).map(|_| ())
}

/// Lock the screen (as Win+L does).
pub fn lock_screen() {
    call0(sys::LOCK_SCREEN);
}
