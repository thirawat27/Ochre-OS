//! The picture of all screens over them, to pick a part of it.

use abi::Rect as Part;
use alovira::prelude::*;
use alovira::{Command, Key, Picture};

use crate::wish::between;

/// Something smaller was a click, and no area.
const LEAST: i32 = 4;

/// Lets the user pick. The picture begins at `origin` on the desktop. `windows` are those that can be picked, from front to back; without them
/// the user drags over an area.
pub fn pick(screen: &mut Option<Picture>, origin: (i32, i32), windows: Option<Vec<Part>>) -> Option<Part> {
    let Some((width, height)) = screen.as_ref().map(|p| (p.width as i32, p.height as i32)) else { return None };
    // What to do is written on the main screen.
    let middle = 0.5 * rt::win::screen_info().width as f32 - origin.0 as f32;
    let mut image = None;
    let mut chosen: Option<Part> = None;
    let mut from: Option<(i32, i32)> = None;
    let mut taken = None;
    let flags = abi::win::TOPMOST | abi::win::NO_TASKBAR;
    App::new("Screenshot").size(width as f32, height as f32).position(origin.0, origin.1).frameless().flags(flags).run(|ui| {
        if let Some(p) = screen.take() {
            image = p.upload(ui.ctx);
        }
        let all = ui.area();
        let id = ui.id().with("pick");
        let r = ui.interact(id, all, Sense::Drag);
        ui.ctx.set_cursor(Cursor::Crosshair);
        let at = |p: Vec2| (p.x.round() as i32, p.y.round() as i32);
        let mut done = ui.ctx.input.take_key(Key::Enter) && chosen.is_some();
        match &windows {
            Some(windows) => {
                if let Some(p) = r.pointer.filter(|_| ui.ctx.input.pointer_delta != Vec2::ZERO || r.pressed).map(at) {
                    chosen = windows.iter().find(|w| w.contains(p.0, p.1)).copied();
                }
                let now = chosen.and_then(|c| windows.iter().position(|w| *w == c));
                if ui.ctx.input.take_key(Key::Tab) || ui.ctx.input.take_key(Key::Right) || ui.ctx.input.take_key(Key::Down) {
                    chosen = windows.get(now.map_or(0, |n| (n + 1) % windows.len())).copied();
                }
                done |= r.clicked && chosen.is_some();
            }
            None => {
                if r.pressed {
                    from = r.pointer.map(at);
                }
                if let (Some(a), Some(b)) = (from.filter(|_| r.held || r.released), r.pointer.map(at)) {
                    chosen = Some(between(a, b, (width, height))).filter(|c| c.w >= LEAST && c.h >= LEAST);
                }
                done |= r.released && chosen.is_some();
                // From the keyboard: arrows move the area, with Shift they change its size.
                let large = ui.ctx.input.modifiers.shift;
                for (key, x, y) in [(Key::Left, -10, 0), (Key::Right, 10, 0), (Key::Up, 0, -10), (Key::Down, 0, 10)] {
                    if ui.ctx.input.take_key(key) {
                        let c = chosen.unwrap_or(Part::new(width / 4, height / 4, width / 2, height / 2));
                        let c = if large {
                            Part::new(c.x, c.y, (c.w + x).max(LEAST), (c.h + y).max(LEAST))
                        } else {
                            Part::new((c.x + x).clamp(0, width - c.w), (c.y + y).clamp(0, height - c.h), c.w, c.h)
                        };
                        chosen = Some(between((c.x, c.y), (c.right(), c.bottom()), (width, height)));
                    }
                }
            }
        }
        if let Some(i) = image {
            ui.painter().image(all, 0.0, i);
        }
        let dim = Color::BLACK.alpha(0.45);
        let c = chosen.map_or(rect(0.0, 0.0, 0.0, 0.0), |c| rect(c.x as f32, c.y as f32, c.w as f32, c.h as f32));
        let accent = ui.ctx.theme.accent;
        let mut p = ui.painter();
        p.fill(rect(0.0, 0.0, all.max.x, c.min.y), 0.0, dim);
        p.fill(rect(0.0, c.max.y, all.max.x, all.max.y - c.max.y), 0.0, dim);
        p.fill(rect(0.0, c.min.y, c.min.x, c.height()), 0.0, dim);
        p.fill(rect(c.max.x, c.min.y, all.max.x - c.max.x, c.height()), 0.0, dim);
        let label = match chosen {
            Some(part) => {
                p.stroke(c.expand(2.0), 0.0, 2.0, accent);
                format!("{} × {}", part.w, part.h)
            }
            None if windows.is_some() => tr("Click a window. Esc cancels.").to_owned(),
            None => tr("Drag over the area. Esc cancels.").to_owned(),
        };
        let text = ui.layout_text(&label, &TextStyle::new(14.0).weight(Weight::Semibold), Some(all.width() - 48.0));
        let size = text.size + vec2(28.0, 14.0);
        let y = if chosen.is_none() {
            40.0
        } else if c.max.y + size.y + 12.0 < all.max.y {
            c.max.y + 8.0
        } else {
            (c.max.y - size.y - 8.0).max(8.0)
        };
        let x = if chosen.is_none() { middle } else { c.center().x }.clamp(0.5 * size.x + 8.0, all.max.x - 0.5 * size.x - 8.0);
        let plate = rect((x - 0.5 * size.x).round(), y, size.x, size.y);
        ui.painter().fill(plate, Corners::Round(0.5 * size.y), Color::hex(0x1e1a21));
        ui.painter().text_centered(plate, &text, Color::hex(0xf4f0f2), 1.0);
        if done {
            taken = chosen;
        }
        if done || ui.ctx.input.take_key(Key::Escape) || r.secondary_clicked {
            ui.ctx.command(Command::Close);
        }
    });
    taken
}
