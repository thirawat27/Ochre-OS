//! Notifications that show for a while, each in a window in the corner that the settings say.

use abi::{config, win};
use alovira::prelude::*;
use alovira::{close_window, icons, program_icon};
use rt::win::Notification;

use crate::Want;
use crate::seam::{BODY, LITTLE, STRONG, on_seam, round, text_at};

const W: i32 = 360;
const H: i32 = 84;
const MOST: usize = 3;

#[derive(Default)]
pub struct Toasts {
    shown: Vec<Toast>,
}

struct Toast {
    note: Notification,
    slot: usize,
    left: f64,
    last: Option<f64>,
}

fn window_of(id: u32) -> String {
    format!("note {id}")
}

impl Toasts {
    pub fn show(&mut self, note: Notification) {
        self.shown.retain(|t| t.note.id != note.id && alovira::handle_of(&window_of(t.note.id)).is_some());
        let Some(slot) = (0..MOST).find(|s| !self.shown.iter().any(|t| t.slot == *s)) else { return };
        let (room, place) = (crate::room(), rt::config_get(config::TOAST_PLACE));
        let away = 12 + (H + 8) * slot as i32;
        let x = if place & 2 == 0 { room.w - W - 12 } else { 12 };
        let y = if place & 1 == 0 { room.bottom() - away - H } else { room.y + away };
        crate::part("Notification", abi::Rect::new(x, y, W, H), win::TOPMOST | win::NO_FOCUS).open(window_of(note.id));
        self.shown.push(Toast { note, slot, left: rt::config_get(config::TOAST_TIME) as f64, last: None });
    }

    pub fn ui(&mut self, ui: &mut Ui, window: &str) -> Vec<Want> {
        let mut wants = Vec::new();
        let Some(i) = self.shown.iter().position(|t| window_of(t.note.id) == window) else {
            close_window(window);
            return wants;
        };
        let t = &mut self.shown[i];
        let now = ui.ctx.time();
        let over = ui.ctx.input.pointer.is_some();
        if !over {
            t.left -= t.last.map_or(0.0, |l| now - l);
        }
        t.last = Some(now);
        let mut done = t.left <= 0.0;
        on_seam(ui, LITTLE, |ui| {
            let all = ui.ctx.screen();
            let r = ui.interact(ui.id().with("open"), all, Sense::Click);
            if r.hovered {
                let ink = ui.surface.text();
                ui.painter().fill(all, Corners::Round(round(LITTLE)), ink.alpha(0.05));
            }
            note(ui, all, &t.note);
            let place = rect(all.max.x - 34.0, 8.0, 26.0, 26.0);
            let close = ui.interact(ui.id().with("close"), place, Sense::Click);
            if over {
                crate::seam::chosen(ui, place, close.hovered, false);
                let ink = ui.surface.secondary();
                ui.painter().icon(place.center(), 14.0, icons::CLOSE, ink);
            }
            if close.clicked {
                rt::win::clear_notifications(t.note.id);
                done = true;
            } else if r.clicked {
                _ = rt::win::open_notification(t.note.id);
                done = true;
            }
        });
        if done {
            wants.clear();
            close_window(window);
            self.shown.remove(i);
        } else if !over {
            ui.ctx.request_repaint_after(std::time::Duration::from_secs_f64(self.shown[i].left.max(0.01)));
        }
        wants
    }
}

/// The icon, title and text of a notification.
pub fn note(ui: &mut Ui, place: Rect, n: &Notification) {
    let name = match n.app.as_str() {
        "system" => "info",
        "update" => "settings",
        name => name,
    };
    let icon = program_icon(ui.ctx, name, 32.0);
    if let Some(icon) = icon {
        ui.painter().image(rect(place.min.x + 14.0, place.min.y + 14.0, 32.0, 32.0), 0.0, icon);
    }
    let x = place.min.x + 58.0;
    let room = place.max.x - x - 40.0;
    let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
    text_at(ui, x, place.min.y + 21.0, room, &n.title, STRONG, ink);
    let body = ui.layout_text(&n.body, &BODY.max_lines(2), Some(room + 24.0));
    ui.painter().text(vec2(x, place.min.y + 33.0), &body, faint);
}
