//! The material of the desktop, and small things drawn on it.

use std::sync::Arc;

use abi::Rect as Pixels;
use alovira::prelude::*;
use alovira::{Surface, TextLayout};

/// The ground that the system is made of.
pub const SEAM: Color = Color::hex(0x1e1a21);

/// The same where the desktop follows a light theme.
pub const PALE: Color = Color::hex(0xf4f0f2);

/// The material and lines on it, by the theme.
fn ground(ui: &Ui) -> (Color, Color) {
    if ui.ctx.theme.dark { (SEAM, Color::WHITE) } else { (PALE, Color::BLACK) }
}

/// What is on the material.
fn on(ui: &Ui) -> Surface {
    Surface { contrast: ui.ctx.theme.increase_contrast, ..Surface::glass(if ui.ctx.theme.dark { 1.0 } else { 0.0 }) }
}

/// Shows something on the material, which fills the window. `round` is the radius of its corners.
pub fn on_seam<R>(ui: &mut Ui, round: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    let all = ui.ctx.screen();
    // The system cuts the glass to this shape.
    rt::win::set_glass(alovira::handle(ui.ctx), Pixels::new(0, 0, all.width() as i32, all.height() as i32), round as u32);
    let solid = if ui.ctx.theme.reduce_transparency { 1.0 } else { 0.86 };
    let (fill, line) = ground(ui);
    ui.painter().fill(all, Corners::Round(round), fill.alpha(solid));
    if round > 0.0 {
        ui.painter().stroke(all.shrink(0.5), Corners::Round(round), 1.0, line.alpha(0.12));
    }
    let surface = on(ui);
    ui.on_surface(surface, f)
}

/// The line around a sheet, which stands on the bar.
pub fn edges(ui: &mut Ui) {
    let all = ui.ctx.screen();
    let top = if crate::bar_is_at_top() { -8.0 } else { 0.5 };
    let around = rect(0.5, top, all.width() - 1.0, all.height() + 8.0);
    let line = ground(ui).1;
    ui.painter().stroke(around, 0.0, 1.0, line.alpha(0.1));
}

/// Text in one line, which ends in dots where it is too long.
pub fn one_line(ui: &mut Ui, text: &str, style: TextStyle, room: f32) -> Arc<TextLayout> {
    ui.layout_text(text, &style.max_lines(1), Some(room.max(8.0)))
}

/// Paints a line of text whose left end is in the middle of a height.
pub fn text_at(ui: &mut Ui, x: f32, middle: f32, room: f32, text: &str, style: TextStyle, color: Color) -> f32 {
    let l = one_line(ui, text, style, room);
    ui.painter().text(vec2(x, middle - 0.5 * l.size.y), &l, color);
    l.size.x
}

/// Paints a line of text in the middle of a rectangle.
pub fn text_in(ui: &mut Ui, r: Rect, text: &str, style: TextStyle, color: Color) {
    let l = one_line(ui, text, style, r.width());
    ui.painter().text_centered(r, &l, color, 1.0);
}

/// Paints text on a picture, which is bright or not.
pub fn text_on_picture(ui: &mut Ui, at: Vec2, l: &Arc<TextLayout>, bright: bool) {
    let mut p = ui.painter();
    if bright {
        p.text(at, l, SEAM);
    } else {
        p.text(at + vec2(0.0, 1.0), l, Color::BLACK.alpha(0.35));
        p.text(at, l, Color::WHITE);
    }
}

/// What a line that can be chosen has behind it.
pub fn chosen(ui: &mut Ui, r: Rect, hovered: bool, selected: bool) {
    let fill = match (selected, hovered) {
        (true, _) => ui.surface.strong_fill(),
        (_, true) => ui.surface.fill(),
        _ => return,
    };
    ui.painter().fill(r, Corners::Round(8.0), fill);
}

pub const BODY: TextStyle = TextStyle::new(13.0);
pub const STRONG: TextStyle = TextStyle::new(13.0).weight(Weight::Semibold);
pub const SMALL: TextStyle = TextStyle::new(11.5);

/// A plate of the material in a part of the window, with something on it.
pub fn plate(ui: &mut Ui, r: Rect, f: impl FnOnce(&mut Ui)) {
    let (fill, surface) = (ground(ui).0, on(ui));
    ui.painter().fill(r, Corners::Round(12.0), fill.alpha(0.86));
    let id = ui.id().with("plate");
    ui.on_surface(surface, |ui| ui.at(id, r.shrink(8.0), f));
}
