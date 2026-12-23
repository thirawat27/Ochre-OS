//! Soft shadows.

use alovira_core::Color;

use crate::canvas::{Canvas, Cover, Limits, Source};
use crate::pixel::{color, times};
use crate::shape::Shape;

/// How much light a soft edge lets through, by the distance in parts of its softness: the integral
/// of the bell curve, after the usual short formula for `erf`.
fn dim(d: f32) -> f32 {
    let x = (d * std::f32::consts::FRAC_1_SQRT_2).abs();
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let tail = t * (0.254_829_6 + t * (-0.284_496_7 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4)))) * (-x * x).exp();
    if d > 0.0 { tail * 0.5 } else { 1.0 - tail * 0.5 }
}

/// Paints the shadow of a shape that is softened by `sigma` pixels. Nothing shows below `hole`.
pub fn paint(c: &mut Canvas, l: &Limits, s: &Shape, sigma: f32, ink: Color, hole: Option<&Shape>) {
    if s.is_empty() || ink.a <= 0.0 || !sigma.is_finite() {
        return;
    }
    let sigma = sigma.max(0.4);
    let far = (sigma * 3.2).ceil();
    let [left, top, right, bottom] = s.sides();
    let ink = color(ink, 1.0);
    let mut clip = l.clip;
    if s.is_upright() {
        clip = clip.intersect(&crate::Area::new((left - far) as i32, (top - far) as i32, (right + far) as i32 + 1, (bottom + far) as i32 + 1));
    }
    let limits = Limits { clip, ..*l };
    if clip.is_empty() {
        return;
    }
    // Along each side the shadow of a rectangle depends on one direction only.
    let line = |from: i32, to: i32, a: f32, b: f32| -> Vec<u32> {
        let at = |p: f32| dim((a - p) / sigma) - dim((b - p) / sigma);
        (from..to).map(|p| (at(p as f32 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u32).collect()
    };
    let (across, down) = (line(clip.x0, clip.x1, left, right), line(clip.y0, clip.y1, top, bottom));
    // Softness rounds the corners by itself. Rounder ones need their real distance.
    let round = s.radius();
    let real = !s.is_upright() || round > sigma * 1.3;
    let reach = round + sigma;
    let mut row = vec![0u8; clip.width()];
    for (y, down) in (clip.y0..clip.y1).zip(&down) {
        let py = y as f32 + 0.5;
        let corner = real && (py < top + reach || py > bottom - reach || !s.is_upright());
        let (a, b) = hole.map(|h| h.row(y)).filter(|h| h.level == 255).map_or((clip.x1, clip.x1), |h| h.even());
        let (a, b) = (a.clamp(clip.x0, clip.x1), b.clamp(clip.x0, clip.x1));
        for (from, to) in [(clip.x0, a), (b, clip.x1)] {
            let part = (from - clip.x0) as usize..(to - clip.x0) as usize;
            for ((x, across), to) in (from..).zip(&across[part.clone()]).zip(&mut row[part.clone()]) {
                let px = x as f32 + 0.5;
                *to = if corner && (px < left + reach || px > right - reach || !s.is_upright()) {
                    (dim(s.edge([px, py]).0 / sigma) * 255.0 + 0.5) as u8
                } else {
                    times(*across, *down) as u8
                };
            }
            c.put(&limits, y, (from, to), Cover::Each(&row[part]), Source::Flat(ink));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_soft_edge_is_half_dark() {
        assert!((dim(0.0) - 0.5).abs() < 1e-3);
        assert!((dim(1.0) - 0.158_65).abs() < 1e-3 && (dim(-1.0) - 0.841_35).abs() < 1e-3);
        assert!(dim(4.0) < 1e-3 && dim(-4.0) > 0.999);
    }
}
