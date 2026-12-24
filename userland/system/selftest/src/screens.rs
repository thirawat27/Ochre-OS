//! `selftest screens`: tells the kernel log which screens there are and where the windows stand,
//! for tests that can only read the log.

use alloc::{format, vec};
use rt::abi::{Rect, err};

/// What must be refused, whatever the screens are.
fn refusals(all: Rect) -> bool {
    let picture = |r: Rect, n: usize| rt::win::screen_part(r, &mut vec![0u64; n]);
    let bad = Err(-err::EINVAL);
    let beside = Rect::new(all.right() - 4, 0, 8, 8);
    picture(beside, 64) == bad
        && picture(Rect::new(0, 0, 0, 8), 64) == bad
        && picture(Rect::new(0, 0, -8, -8), 64) == bad
        && picture(Rect::new(i32::MAX, i32::MAX, i32::MAX, i32::MAX), 64) == bad
        && picture(Rect::new(0, 0, 8, 9), 64) == bad
        && picture(Rect::new(0, 0, 8, 8), 64) == Ok(64)
}

pub fn report() -> i32 {
    let screens = rt::win::screens();
    for s in &screens {
        let main = if s.main == 1 { " main" } else { "" };
        rt::log(&format!("selftest: screen {} at {}: {}x{}{main}", s.output, s.rect.x, s.rect.w, s.rect.h));
    }
    for w in rt::win::windows().iter().filter(|w| w.is_listed()) {
        let r = w.rect;
        let on = rt::win::screen_at(r.x + r.w / 2, r.y + r.h / 2);
        let app = core::str::from_utf8(&w.app).unwrap_or("").trim_end_matches('\0');
        let full = if w.maximized == 1 { " maximized" } else { "" };
        rt::log(&format!("selftest: window {app} on screen {}: {}x{}{full} at {} {}", on.output, r.w, r.h, r.x, r.y));
    }
    let good = refusals(screens.iter().fold(Rect::default(), |all, s| all.union(&s.rect)));
    rt::log(if good { "selftest: screens: ok" } else { "selftest: screens: FAIL" });
    i32::from(!good)
}
