//! What stands around the page: the tabs in the title bar, flat buttons, and the colors of both.

use std::hash::Hash;

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Cursor, ImageId, Outline, Response, icons};

use crate::tab::Tab;

/// Height of the bar with the address, and of the one with the bookmarks.
pub const TOOLBAR: f32 = 46.0;
pub const BOOKMARKS: f32 = 34.0;
/// Room for a tab, and how round it is.
const WIDEST: f32 = 232.0;
const NARROWEST: f32 = 46.0;
const ROUND: f32 = 10.0;

/// The colors of the window.
#[derive(Clone, Copy)]
pub struct Colors {
    /// Behind the tabs.
    pub frame: Color,
    /// The bars, and the tab that is in front.
    pub bar: Color,
    /// The pages of the Browser itself.
    pub page: Color,
    pub ink: Color,
    pub faint: Color,
    pub line: Color,
    /// Under the pointer.
    pub hover: Color,
}

impl Colors {
    pub fn of(theme: &Theme) -> Self {
        if theme.dark {
            Self {
                frame: Color::hex(0x1f2023),
                bar: Color::hex(0x3a3b3f),
                page: Color::hex(0x202124),
                ink: Color::hex(0xe8eaed),
                faint: Color::hex(0xa9adb3),
                line: Color::WHITE.alpha(0.12),
                hover: Color::WHITE.alpha(0.10),
            }
        } else {
            Self {
                frame: Color::hex(0xdee1e6),
                bar: Color::WHITE,
                page: Color::WHITE,
                ink: Color::hex(0x202124),
                faint: Color::hex(0x5f6368),
                line: Color::BLACK.alpha(0.12),
                hover: Color::BLACK.alpha(0.07),
            }
        }
    }
}

/// A round button without a ground of its own until the pointer is over it.
pub fn round_button(ui: &mut Ui, key: impl Hash, center: Vec2, size: f32, icon: Icon, name: &str, enabled: bool) -> Response {
    let c = Colors::of(&ui.ctx.theme);
    let id = ui.id().with(key);
    let area = Rect::from_center_size(center, Vec2::splat(size));
    let sense = if enabled { Sense::Click } else { Sense::Hover };
    let mut r = ui.interact(id, area, sense);
    if enabled {
        ui.focusable(&r);
        let on = ui.ctx.animate(id.with("hover"), if r.held { 1.7 } else { f32::from(r.hovered) }, Motion::SNAP);
        ui.painter().fill(area, Corners::Capsule, c.hover.fade(on.max(0.0)));
        ui.focus_ring(id, area, Corners::Capsule);
    } else {
        r.clicked = false;
    }
    ui.painter().icon(center, 0.56 * size, icon, if enabled { c.faint } else { c.faint.fade(0.4) });
    ui.describe(|| AccessNode::new(id, Role::Button, area, name));
    r.tooltip(ui, name)
}

/// What happened in the strip of tabs.
#[derive(Default)]
pub struct Strip {
    pub to: Option<usize>,
    pub close: Option<usize>,
    pub new: bool,
}

/// How many tabs fit, how wide each is, and the first one that shows.
fn places(room: f32, count: usize, now: usize) -> (usize, f32, usize) {
    let width = (room / count.max(1) as f32).min(WIDEST);
    if width >= NARROWEST {
        return (count, width, 0);
    }
    let fit = ((room / NARROWEST) as usize).clamp(1, count.max(1));
    let first = now.saturating_sub(fit / 2).min(count.saturating_sub(fit));
    (fit, (room / fit as f32).min(WIDEST), first)
}

/// The tabs, in all of the title bar that is free. The one in front goes over into the bar below.
pub fn strip(ui: &mut Ui, tabs: &[Tab], now: usize, middle: Option<Vec2>, globe: Option<ImageId>) -> Strip {
    let c = Colors::of(&ui.ctx.theme);
    let all = ui.available();
    let (start, bottom) = (all.min.x - 4.0, all.max.y);
    let room = (all.width() - 48.0).max(40.0);
    let (count, width, first) = places(room, tabs.len(), now);
    let mut out = Strip::default();
    let place = |i: usize| rect(start + (i - first) as f32 * width, 8.0, width, bottom - 8.0);
    let style = TextStyle::new(12.5).max_lines(1);
    for i in first..first + count {
        let (t, area, front) = (&tabs[i], place(i), i == now);
        let id = ui.id().with(("tab", t.id));
        let r = ui.interact(id, area, Sense::Press);
        ui.focusable(&r);
        if r.clicked {
            out.to = Some(i);
        }
        if middle.is_some_and(|p| area.contains(p)) {
            out.close = Some(i);
        }
        if front {
            front_tab(ui, area, c.bar);
        } else {
            let on = ui.ctx.animate(id.with("hover"), f32::from(r.hovered), Motion::SNAP).clamp(0.0, 1.0);
            let pill = rect(area.min.x + 3.0, area.min.y, area.width() - 6.0, area.height() - 6.0);
            ui.painter().fill(pill, Corners::Round(8.0), c.hover.fade(on));
            // A line parts two tabs that both lie behind.
            if i + 1 < first + count && i + 1 != now {
                ui.painter().fill(rect(area.max.x - 0.5, area.min.y + 8.0, 1.0, area.height() - 22.0), 0.0, c.line.fade(1.0 - on));
            }
        }
        let middle_y = area.min.y + 0.5 * (area.height() - if front { 2.0 } else { 6.0 });
        let small = width < 90.0;
        let closes = front || (r.hovered && !small);
        // A narrow tab only has room for one of the two.
        if !(small && closes) {
            let at = vec2(if small { area.center().x } else { area.min.x + 20.0 }, middle_y);
            if t.loading() {
                let turn = (ui.ctx.time() * 5.0 % std::f64::consts::TAU) as f32;
                let accent = ui.ctx.theme.accent;
                ui.painter().arc(at, 6.5, 2.0, turn, 4.2, [accent, accent]);
                ui.ctx.request_repaint();
            } else if let Some(g) = globe.filter(|_| t.is_own()) {
                ui.painter().image(Rect::from_center_size(at, Vec2::splat(16.0)), 0.0, g);
            } else {
                ui.painter().icon(at, 15.0, icons::GLOBE, c.faint);
            }
        }
        if !small {
            let end = area.max.x - if closes { 32.0 } else { 12.0 };
            let l = ui.layout_text(&t.title, &style, Some((end - area.min.x - 34.0).max(8.0)));
            ui.painter().text(vec2(area.min.x + 34.0, middle_y - 0.5 * l.size.y), &l, if front { c.ink } else { c.faint });
        }
        ui.describe(|| AccessNode::new(id, Role::Tab, area, &t.title).selected(front));
        if closes {
            let x = if small { area.center().x } else { area.max.x - 19.0 };
            if round_button(ui, ("close", t.id), vec2(x, middle_y), 18.0, icons::CLOSE, tr("Close tab (Ctrl+W)"), true).clicked {
                out.close = Some(i);
            }
        }
    }
    let end = place(first + count - 1).max.x;
    out.new = round_button(ui, "new tab", vec2(end + 20.0, 0.5 * bottom + 2.0), 28.0, icons::PLUS, tr("New tab (Ctrl+T)"), true).clicked;
    out
}

/// The shape of the tab in front: round above, and turning outwards where it meets the bar.
fn front_tab(ui: &mut Ui, area: Rect, color: Color) {
    let body = rect(area.min.x, area.min.y, area.width(), area.height() + ROUND);
    ui.painter().clipped(rect(area.min.x, area.min.y, area.width(), area.height())).fill(body, Corners::Round(ROUND), color);
    for (corner, center) in [(area.min.x - ROUND, area.min.x - ROUND), (area.max.x, area.max.x + ROUND)] {
        let foot = rect(corner, area.max.y - ROUND, ROUND, ROUND);
        let hole = Rect::from_center_size(vec2(center, area.max.y - ROUND), Vec2::splat(2.0 * ROUND));
        ui.painter().outside(Outline::new(hole, Corners::Capsule)).fill(foot, 0.0, color);
    }
}

/// The bookmarks in a row, as many as fit. Returns the one that was clicked.
pub fn bookmarks(ui: &mut Ui, area: Rect, all: &[browserdata::Bookmark]) -> Option<(String, bool)> {
    let c = Colors::of(&ui.ctx.theme);
    let style = TextStyle::new(12.5).max_lines(1);
    let (mut x, middle) = (area.min.x + 8.0, area.center().y - 2.0);
    let mut chosen = None;
    for (i, b) in all.iter().enumerate() {
        let title = if b.title.trim().is_empty() { &b.url } else { &b.title };
        let l = ui.layout_text(title, &style, Some(150.0));
        let width = l.size.x + 40.0;
        if x + width > area.max.x - 8.0 {
            break;
        }
        let place = rect(x, middle - 13.0, width, 26.0);
        let id = ui.id().with(("bookmark", i));
        let r = ui.interact(id, place, Sense::Click);
        ui.focusable(&r);
        if r.hovered {
            ui.painter().fill(place, Corners::Capsule, c.hover);
            ui.ctx.set_cursor(Cursor::Hand);
        }
        ui.painter().icon(vec2(x + 17.0, middle), 14.0, icons::GLOBE, c.faint);
        ui.painter().text(vec2(x + 30.0, middle - 0.5 * l.size.y), &l, c.ink);
        ui.focus_ring(id, place, Corners::Capsule);
        ui.describe(|| AccessNode::new(id, Role::Button, place, title));
        if r.clicked {
            chosen = Some((b.url.clone(), ui.ctx.input.modifiers.command));
        }
        x += width + 2.0;
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_shrink_and_then_scroll_to_the_one_in_front() {
        assert_eq!(places(1000.0, 1, 0), (1, WIDEST, 0));
        assert_eq!(places(1000.0, 10, 9), (10, 100.0, 0));
        for now in 0..100 {
            let (fit, width, first) = places(460.0, 100, now);
            assert!((first..first + fit).contains(&now) && first + fit <= 100, "{now}");
            assert!(width >= NARROWEST);
        }
        assert_eq!(places(10.0, 1, 0).0, 1);
    }
}
