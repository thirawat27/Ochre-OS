//! The layouts that programs share. `docs/DESIGN.md` tells when to use which.

use alovira_core::access::Role;
use alovira_core::context::Order;
use alovira_core::paint::Glass;
use alovira_core::{AccessNode, Color, Corners, Icon, Motion, Outline, Paint, Rect, TextStyle, Ui, Vec2, Weight, rect, vec2};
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

/// The colors of [`badge`], one for each kind of thing. Settings has the same ones for its groups.
pub const CLAY: Color = Color::hex(0xc8741a);
pub const LAGOON: Color = Color::hex(0x1b8580);
pub const INDIGO: Color = Color::hex(0x4f5bc4);
pub const MOSS: Color = Color::hex(0x5a8637);
pub const BRICK: Color = Color::hex(0xb5473d);
pub const STONE: Color = Color::hex(0x6f675f);

/// The colored square behind an icon.
pub fn badge(ui: &mut Ui, center: Vec2, size: f32, icon: Icon, color: Color) {
    let r = Rect::from_center_size(center, Vec2::splat(size));
    let round = ui.ctx.theme.corners(0.3 * size, r.size());
    let mut p = ui.painter();
    p.fill(r, round, Paint::vertical(color.lerp(Color::WHITE, 0.14), color));
    p.icon(center, (0.6 * size).round(), icon, Color::WHITE);
}

/// The card of the library with a thin edge: a dark card is hardly lighter than the ground.
pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    // The card takes its inner space from what is left of the visible page, which is nothing for one
    // that begins below it. So it gets a place that is always high enough.
    const ENOUGH: f32 = 10_000.0;
    let (id, at, width) = (ui.name("card"), ui.cursor(), ui.available_width());
    let placed = ui.at(id, rect(at.x, at.y, width, ENOUGH), |ui| ui.card(content));
    let r = ui.allocate(vec2(width, placed.inner.rect.height()));
    if ui.ctx.theme.regular.finish.is_glass() {
        let (round, line) = (ui.ctx.theme.corners(20.0, r.size()), ui.surface.separator());
        ui.painter().stroke(r, round, 1.0, line);
    }
    placed.inner.inner
}

/// The ground of a card, for what a program draws by itself. It looks like [`card`].
pub fn plate(ui: &mut Ui, r: Rect, round: f32) {
    let corners = ui.ctx.theme.corners(round, r.size());
    let (dark, line) = (ui.surface.darkness > 0.5, ui.surface.separator());
    let mut p = ui.painter();
    p.fill(r, corners, if dark { Color::WHITE.alpha(0.06) } else { Color::WHITE });
    p.stroke(r, corners, 1.0, line);
}

/// A title above a card, in line with what is in it.
pub fn headline(ui: &mut Ui, title: &str) {
    let style = TextStyle::new(ui.ctx.theme.body_size).weight(Weight::Semibold).max_lines(1);
    let l = ui.layout_text(title, &style, Some((ui.available_width() - 4.0).max(20.0)));
    let (r, ink) = (ui.allocate(vec2(ui.available_width(), l.size.y)), ui.surface.secondary());
    ui.painter().text(vec2(r.min.x + 4.0, r.min.y), &l, ink);
    let id = ui.name(("headline", title));
    ui.describe(|| AccessNode::new(id, Role::Heading, r, title));
}

/// Names with their values at the end of the line, close together: much to read and nothing to do.
pub fn facts<A: AsRef<str>, B: AsRef<str>>(ui: &mut Ui, all: &[(A, B)]) {
    let spacing = std::mem::replace(&mut ui.spacing, 0.0);
    let (full, body) = (ui.available_width(), ui.ctx.theme.body());
    let (ink, quiet, line) = (ui.surface.text(), ui.surface.secondary(), ui.surface.separator());
    for (i, (name, value)) in all.iter().enumerate() {
        let name = ui.layout_text(name.as_ref(), &body, Some(0.45 * full));
        let said = ui.layout_text(value.as_ref(), &body, Some((full - name.size.x - 16.0).max(0.4 * full)));
        let r = ui.allocate(vec2(full, name.size.y.max(said.size.y) + 14.0));
        let mut p = ui.painter();
        if i > 0 {
            p.fill(rect(r.min.x, r.min.y, full, 1.0), 0.0, line);
        }
        p.text(vec2(r.min.x, r.min.y + 7.0), &name, quiet);
        p.text(vec2(r.max.x - said.size.x, r.min.y + 7.0), &said, ink);
        let id = ui.id().with(("fact", i));
        ui.describe(|| AccessNode::new(id, Role::Label, r, all[i].0.as_ref()).value(all[i].1.as_ref()));
    }
    ui.spacing = spacing;
}

/// A number that matters, for [`stats`].
pub struct Stat<'a> {
    pub icon: Icon,
    pub name: &'a str,
    pub value: &'a str,
    /// What it is a part of. May be empty.
    pub detail: &'a str,
    /// How full it is, from 0 to 1, as a thin bar.
    pub share: Option<f32>,
}

/// How many columns `count` tiles get where `most` have room: none stays alone in its line if there
/// is a way around it.
pub fn columns(count: usize, most: usize) -> usize {
    let most = most.clamp(1, count.max(1));
    (2..=most).rev().find(|c| count % c != 1).unwrap_or(most)
}

/// Tiles next to each other, each with one number. What finds no room goes into the next line.
pub fn stats(ui: &mut Ui, all: &[Stat]) {
    const GAP: f32 = 10.0;
    // A bare number needs less room than one with more to say.
    let bare = all.iter().all(|s| s.share.is_none() && s.detail.is_empty());
    let least = if bare { 104.0 } else { 130.0 } * (ui.ctx.theme.body_size / 13.0);
    let columns = columns(all.len(), ((ui.available_width() + GAP) / (least + GAP)) as usize);
    let size = ui.ctx.theme.body_size + if bare { 2.0 } else { 5.0 };
    let (caption, strong) = (ui.ctx.theme.caption().max_lines(1), TextStyle::new(size).weight(Weight::Bold).max_lines(1));
    let bar = all.iter().any(|s| s.share.is_some());
    let spacing = std::mem::replace(&mut ui.spacing, GAP);
    for (row, part) in all.chunks(columns).enumerate() {
        ui.keyed(("stats", row), |ui| {
            ui.grid(columns, GAP, |ui, i| {
                let Some(s) = part.get(i) else { return };
                let width = ui.available_width();
                let room = Some((width - 24.0).max(20.0));
                let name = ui.layout_text(s.name, &caption, Some((width - 46.0).max(20.0)));
                let value = ui.layout_text(s.value, &strong, room);
                let detail = ui.layout_text(s.detail, &caption, None);
                let height = 10.0 + name.size.y + 2.0 + value.size.y + if bar { 20.0 } else { 10.0 };
                let r = ui.allocate(vec2(width, height));
                plate(ui, r, 14.0);
                let (ink, quiet, faint, track, accent) =
                    (ui.surface.text(), ui.surface.secondary(), ui.surface.tertiary(), ui.surface.fill(), ui.ctx.theme.accent);
                let (x, y) = (r.min.x + 12.0, r.min.y + 10.0);
                let mut p = ui.painter();
                p.icon(vec2(x + 7.0, y + 0.5 * name.size.y), 14.0, s.icon, quiet);
                p.text(vec2(x + 20.0, y), &name, quiet);
                let y = y + name.size.y + 2.0;
                p.text(vec2(x, y), &value, ink);
                if value.size.x + detail.size.x <= width - 32.0 {
                    p.text(vec2(x + value.size.x + 8.0, y + value.size.y - detail.size.y - 2.0), &detail, faint);
                }
                if let Some(share) = s.share {
                    meter(ui, rect(x, r.max.y - 12.0, width - 24.0, 4.0), share, track, accent);
                }
                let id = ui.id().with("stat");
                ui.describe(|| AccessNode::new(id, Role::Label, r, s.name).value(format!("{} {}", s.value, s.detail)));
            });
        });
    }
    ui.spacing = spacing;
}

/// A thin bar that is filled from 0 to 1.
pub fn meter(ui: &mut Ui, r: Rect, share: f32, track: Color, ink: Color) {
    let share = if share.is_finite() { share.clamp(0.0, 1.0) } else { 0.0 };
    let mut p = ui.painter();
    p.fill(r, Corners::Capsule, track);
    if share > 0.0 {
        // Round at both ends, also when it is hardly filled.
        p.fill(rect(r.min.x, r.min.y, (r.width() * share).max(r.height()), r.height()), Corners::Capsule, ink);
    }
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

#[cfg(test)]
mod tests {
    #[test]
    fn no_tile_stands_alone_if_it_can_be_helped() {
        let all: Vec<usize> = [(5, 4), (4, 3), (3, 3), (3, 2), (1, 9), (0, 2), (5, 0)].into_iter().map(|(count, most)| super::columns(count, most)).collect();
        assert_eq!(all, [3, 2, 3, 2, 1, 1, 1]);
    }
}
