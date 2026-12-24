//! Window animations: open, close, minimize, restore and maximize
//! transitions rendered as 3D "cards" (perspective-correct, with tilt,
//! scale and opacity), plus the timing helpers.
//!
//! A window being animated is not drawn by the normal path. Each frame the
//! compositor renders it into an offscreen snapshot (or uses the ghost
//! captured when it was destroyed) and draws that snapshot as a textured
//! quad with `gfx::g3d::textured_quad`.

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::Rect;
use gfx::Px;
use gfx::g3d::{self, ease};

/// Where a window appears on screen: centre, scale, tilt and opacity.
#[derive(Clone, Copy, Debug)]
pub struct Xf {
    pub cx: f32,
    pub cy: f32,
    pub sx: f32,
    pub sy: f32,
    /// Tilt around the horizontal axis (radians, top away from the viewer > 0).
    pub rx: f32,
    /// Tilt around the vertical axis.
    pub ry: f32,
    pub opacity: f32,
}

impl Xf {
    /// The resting transform of a window occupying `r`.
    pub fn rest(r: Rect) -> Xf {
        Xf { cx: r.x as f32 + r.w as f32 / 2.0, cy: r.y as f32 + r.h as f32 / 2.0, sx: 1.0, sy: 1.0, rx: 0.0, ry: 0.0, opacity: 1.0 }
    }
    pub fn lerp(&self, o: &Xf, t: f32) -> Xf {
        Xf {
            cx: g3d::lerp(self.cx, o.cx, t),
            cy: g3d::lerp(self.cy, o.cy, t),
            sx: g3d::lerp(self.sx, o.sx, t),
            sy: g3d::lerp(self.sy, o.sy, t),
            rx: g3d::lerp(self.rx, o.rx, t),
            ry: g3d::lerp(self.ry, o.ry, t),
            opacity: g3d::lerp(self.opacity, o.opacity, t),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Open,
    Close,
    Minimize,
    Restore,
    Maximize,
}

/// Pixels of a window that no longer exists (for the close animation).
pub struct Ghost {
    pub px: Arc<Vec<Px>>,
    pub w: i32,
    pub h: i32,
    pub rad: i32,
    pub high: bool,
}

pub struct Anim {
    pub win: u32,
    pub kind: Kind,
    pub start: u64,
    pub dur: u64,
    pub from: Xf,
    pub to: Xf,
    pub ghost: Option<Ghost>,
    /// Size of the card (the window's outer rect at the start).
    pub w: i32,
    pub h: i32,
    /// Screen area touched by the last frame (to repaint after it moves).
    pub last: Rect,
}

impl Anim {
    pub fn progress(&self, now: u64) -> f32 {
        if self.dur == 0 {
            return 1.0;
        }
        g3d::clamp01(now.saturating_sub(self.start) as f32 / self.dur as f32)
    }

    pub fn eased(&self, now: u64) -> f32 {
        let t = self.progress(now);
        match self.kind {
            Kind::Open | Kind::Restore => ease::out_cubic(t),
            Kind::Close => ease::in_cubic(t),
            Kind::Minimize => ease::in_out_cubic(t),
            Kind::Maximize => ease::out_cubic(t),
        }
    }

    pub fn current(&self, now: u64) -> Xf {
        self.from.lerp(&self.to, self.eased(now))
    }

    pub fn done(&self, now: u64) -> bool {
        now >= self.start + self.dur
    }
}

/// Camera distance (in pixels) for the perspective of window cards.
pub const DIST: f32 = 1600.0;

/// Screen corners of a card of size `w`x`h` with transform `x`.
pub fn corners(w: i32, h: i32, x: &Xf) -> [(f32, f32); 4] {
    // Non-uniform scale: scale the card first, then tilt and project.
    let (sw, sh) = (w as f32 * x.sx, h as f32 * x.sy);
    g3d::card_corners(sw, sh, x.cx, x.cy, x.rx, x.ry, 1.0, DIST)
}

/// Bounding box of projected corners, grown by `pad` (for the shadow).
pub fn bbox(q: &[(f32, f32); 4], pad: i32) -> Rect {
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for &(x, y) in q {
        x0 = x0.min_(x);
        y0 = y0.min_(y);
        x1 = x1.max_(x);
        y1 = y1.max_(y);
    }
    Rect::new(x0 as i32 - pad, y0 as i32 - pad, (x1 - x0) as i32 + 2 * pad + 2, (y1 - y0) as i32 + 2 * pad + 2)
}

trait MinMax {
    fn min_(self, o: f32) -> f32;
    fn max_(self, o: f32) -> f32;
}
impl MinMax for f32 {
    fn min_(self, o: f32) -> f32 {
        if o < self { o } else { self }
    }
    fn max_(self, o: f32) -> f32 {
        if o > self { o } else { self }
    }
}

/// Durations (ns).
pub const OPEN_NS: u64 = 240_000_000;
pub const CLOSE_NS: u64 = 180_000_000;
pub const MINIMIZE_NS: u64 = 340_000_000;
pub const RESTORE_NS: u64 = 300_000_000;
pub const MAXIMIZE_NS: u64 = 220_000_000;

/// Start transform for a window that is opening (it rises into place with a
/// slight backward tilt, like a card lifted towards the viewer).
pub fn open_from(r: Rect, popup: bool) -> Xf {
    let mut x = Xf::rest(r);
    if popup {
        // Out of the bar.
        x.cy += 20.0;
    } else {
        x.cy += 14.0;
        x.sx = 0.9;
        x.sy = 0.9;
        x.rx = 0.22;
    }
    x.opacity = 0.0;
    x
}

/// End transform for a window that is closing.
pub fn close_to(r: Rect, popup: bool) -> Xf {
    let mut x = Xf::rest(r);
    if popup {
        x.cy += 14.0;
    } else {
        x.sx = 0.92;
        x.sy = 0.92;
        x.rx = -0.16;
    }
    x.opacity = 0.0;
    x
}

/// Transform of a window shrunk into its icon in the bar at `target`.
pub fn bar_xf(r: Rect, target: Rect) -> Xf {
    let s = target.w as f32 / r.w.max(1) as f32;
    Xf { cx: target.x as f32 + target.w as f32 / 2.0, cy: target.y as f32 + target.h as f32 / 2.0, sx: s, sy: s * 0.9, rx: 0.9, ry: 0.0, opacity: 0.15 }
}
