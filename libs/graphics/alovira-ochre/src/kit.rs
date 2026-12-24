//! The layouts that programs share. `docs/DESIGN.md` tells when to use which.

use alovira_core::context::Order;
use alovira_core::paint::Glass;
use alovira_core::{Corners, Icon, Motion, Outline, TextStyle, Ui, Weight, rect, vec2};
use alovira_widgets::{Button, MenuButton, MenuItem, Scroll, Widgets};

/// Below this width of the window, what is in the side column moves into the title bar.
pub const NARROW: f32 = 620.0;
/// Width of the side column.
pub const SIDE: f32 = 200.0;
/// A page of settings or a form is not wider than this.
pub const PAGE: f32 = 640.0;

/// Whether the window is too narrow for a side column.
pub fn is_narrow(ui: &Ui) -> bool {
    ui.ctx.screen().width() < NARROW
}

/// A column at the side for places, lists or tools, and the content next to it. `side` scrolls,
/// and `foot` stays below it, `foot_height` points high. A narrow window only shows the content.
pub fn beside<R>(ui: &mut Ui, side: impl FnOnce(&mut Ui), foot_height: f32, foot: impl FnOnce(&mut Ui), content: impl FnOnce(&mut Ui) -> R) -> R {
    let (all, id) = (ui.area(), ui.id());
    let width = if is_narrow(ui) { 0.0 } else { SIDE };
    if width > 0.0 {
        ui.at(id.with("side"), rect(all.min.x, all.min.y, width, all.height() - foot_height), |ui| {
            Scroll::vertical().id("side").show(ui, |ui| ui.padded(10.0, side));
        });
        if foot_height > 0.0 {
            ui.at(id.with("foot"), rect(all.min.x, all.max.y - foot_height, width, foot_height), |ui| ui.padded(10.0, foot));
        }
    }
    let rest = rect(all.min.x + width, all.min.y, all.width() - width, all.height());
    ui.at(id.with("beside"), rest, |ui| ui.clipped(rest, content)).inner
}

/// The sections of a program in the side column, and the chosen one next to it. Give the same rows
/// to [`sections_menu`] in the header of the program, which takes over in a narrow window.
pub fn sections<S: AsRef<str>, R>(ui: &mut Ui, selected: &mut usize, rows: &[(Icon, S)], content: impl FnOnce(&mut Ui, usize) -> R) -> R {
    let mut now = *selected;
    let r = beside(ui, |ui| _ = ui.nav_list(&mut now, rows), 0.0, |_| {}, |ui| content(ui, *selected));
    if now != *selected {
        *selected = now;
        ui.ctx.request_repaint();
    }
    r
}

/// The sections as a menu, in a window that is too narrow for the column.
pub fn sections_menu<S: AsRef<str>>(ui: &mut Ui, selected: &mut usize, rows: &[(Icon, S)]) {
    if is_narrow(ui) {
        pick_section(ui, selected, rows);
    }
}

/// The same menu, for a program that decides by itself when it has no room for the column.
pub fn pick_section<S: AsRef<str>>(ui: &mut Ui, selected: &mut usize, rows: &[(Icon, S)]) {
    let Some((icon, name)) = rows.get(*selected) else { return };
    MenuButton::new(name.as_ref()).icon(*icon).chevron().show(ui, |ui| {
        for (i, (icon, name)) in rows.iter().enumerate() {
            if ui.add(MenuItem::new(name.as_ref()).icon(*icon)).clicked {
                *selected = i;
            }
        }
    });
}

/// A page that scrolls: a title, and one column that is easy to read. `key` tells pages apart, so
/// that each keeps its place.
pub fn page<R>(ui: &mut Ui, key: &str, title: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    Scroll::vertical().id(("page", key)).show(ui, |ui| {
        ui.padded(24.0, |ui| {
            let width = ui.available_width().min(PAGE);
            ui.column(width, |ui| {
                ui.spacing = 16.0;
                ui.heading(title);
                content(ui)
            })
            .inner
        })
        .inner
    })
}

/// What an empty screen shows: an icon, what is missing, what to do, and the button that does it.
/// Returns whether the button was clicked.
pub fn empty(ui: &mut Ui, icon: Icon, title: &str, text: &str, button: Option<&str>) -> bool {
    let room = ui.available();
    let width = (room.width() - 32.0).clamp(120.0, 360.0);
    let strong = TextStyle::new(ui.ctx.theme.body_size + 3.0).weight(Weight::Semibold);
    let body = ui.ctx.theme.body();
    let (title, text) = (ui.layout_text(title, &strong, Some(width)), ui.layout_text(text, &body, Some(width)));
    let height = 60.0 + title.size.y + 6.0 + text.size.y + if button.is_some() { 60.0 } else { 0.0 };
    let (x, mut y) = (room.center().x, room.min.y + ((room.height() - height) * 0.45).max(8.0));
    let s = ui.surface;
    ui.painter().icon(vec2(x, y + 22.0), 44.0, icon, s.tertiary());
    y += 60.0;
    for (l, ink) in [(title, s.text()), (text, s.secondary())] {
        ui.painter().text_centered(rect(x - 0.5 * width, y, width, l.size.y), &l, ink, 1.0);
        y += l.size.y + 6.0;
    }
    button.is_some_and(|label| {
        let id = ui.id().with("empty");
        ui.at(id, rect(x - 0.5 * width, y + 14.0, width, 40.0), |ui| ui.row_centered(|ui| ui.add(Button::new(label).prominent()).clicked).inner).inner
    })
}

/// What can be done with a selection: a bar that floats at the bottom of the region while `shown`.
pub fn shelf(ui: &mut Ui, shown: bool, content: impl FnOnce(&mut Ui)) {
    const HEIGHT: f32 = 48.0;
    let id = ui.id().with("shelf");
    let t = ui.ctx.animate(id.with("rise"), f32::from(shown), Motion::new(0.32, 0.86));
    if t < 0.01 {
        return;
    }
    let width: f32 = ui.ctx.try_get(id).unwrap_or_else(|| {
        ui.ctx.request_relayout();
        240.0
    });
    let all = ui.area();
    let r = rect((all.center().x - 0.5 * width).round(), all.max.y - 16.0 - HEIGHT + (1.0 - t) * (HEIGHT + 24.0), width, HEIGHT);
    let surface = ui.surface;
    let used = ui.layer(Order::Bar, id, r, surface, |ui| {
        ui.faded(t.min(1.0), |ui| {
            let corners = ui.ctx.theme.corners(Corners::Round(0.5 * HEIGHT), r.size());
            let mut glass = Glass::new(Outline::new(r, corners), ui.ctx.theme.regular);
            glass.darkness = ui.surface.darkness;
            let on = ui.glass(id.with("glass"), glass, true);
            ui.interact(id.with("under"), r, alovira_core::Sense::Hover);
            ui.on_surface(on, |ui| {
                ui.at(id.with("row"), rect(r.min.x + 8.0, r.min.y, 2000.0, HEIGHT), |ui| {
                    let row = ui.row(|ui| {
                        // Everything stands in the middle of the bar.
                        ui.spacing = 0.0;
                        ui.allocate(vec2(0.0, HEIGHT));
                        ui.spacing = 6.0;
                        content(ui);
                    });
                    row.rect.width()
                })
                .inner
            })
        })
    });
    let now = used.inner + 16.0;
    if (now - width).abs() > 0.5 {
        ui.ctx.set(id, now);
        ui.ctx.request_relayout();
    }
}
