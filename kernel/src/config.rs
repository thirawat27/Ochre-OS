//! System-wide settings held by the kernel (applied by the Settings app and
//! persisted by it in `/home/settings.ini`).

use core::sync::atomic::{AtomicI64, Ordering};

use abi::{config, err};

static VALUES: [AtomicI64; config::COUNT] = [const { AtomicI64::new(0) }; config::COUNT];

pub fn init() {
    for (key, v) in VALUES.iter().enumerate() {
        v.store(config::usual(key), Ordering::Relaxed);
    }
}

pub fn get(key: usize) -> i64 {
    match key {
        config::KBD_LAYOUT => crate::input::layout() as i64,
        config::TZ_OFFSET => crate::time::TZ_OFFSET_MIN.load(Ordering::Relaxed),
        config::RESOLUTION => {
            let (w, h) = crate::wm::screen_size();
            ((w as i64) << 16) | h as i64
        }
        k if k < VALUES.len() => VALUES[k].load(Ordering::Relaxed),
        _ => 0,
    }
}

pub fn set(key: usize, v: i64) -> Result<(), isize> {
    let (least, most) = config::allowed(key);
    if key >= VALUES.len() || v < least || v > most {
        return Err(-err::EINVAL);
    }
    match key {
        config::KBD_LAYOUT => crate::input::set_layout(v as u32),
        config::KEYBOARDS => crate::input::choose_layouts(v as u32),
        config::TZ_OFFSET => crate::time::TZ_OFFSET_MIN.store(v.clamp(-12 * 60, 14 * 60), Ordering::Relaxed),
        config::RESOLUTION => {
            crate::wm::set_resolution((v >> 16) as u32, (v & 0xffff) as u32)?;
        }
        config::SCREEN_SIZE => {
            crate::wm::set_screen_size((v >> 32) as u32, (v >> 16 & 0xffff) as u32, (v & 0xffff) as u32)?;
        }
        config::VOLUME => crate::audio::set_volume(v.clamp(0, 100) as u32),
        _ => {}
    }
    VALUES[key].store(v, Ordering::Relaxed);
    crate::wm::settings_changed(key as u32);
    Ok(())
}
