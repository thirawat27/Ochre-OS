//! Pieces of a window that programs with a list at the side share.

use std::hash::Hash;

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Response, icons};

/// A row of a list that one chooses from.
#[derive(Clone, Copy, Default)]
pub struct Row<'a> {
    pub icon: Option<Icon>,
    /// Color of the icon, or of a dot if there is none.
    pub tint: Option<Color>,
    pub title: &'a str,
    /// A second line in small letters.
    pub detail: &'a str,
    /// What stands at the end, such as a number.
    pub end: &'a str,
    /// How far it is moved in.
    pub depth: usize,
    pub selected: bool,
}

impl Row<'_> {
    pub fn height(&self) -> f32 {
        if self.detail.is_empty() { 32.0 } else { 48.0 }
    }

    /// Shows it. `key` tells it apart from the other rows of its region.
    pub fn show(&self, ui: &mut Ui, key: impl Hash) -> Response {
        const PAD: f32 = 12.0;
        let id = ui.name(("row", key));
        let r = ui.allocate_response(id, vec2(ui.available_width(), self.height()), Sense::Press);
        ui.focusable(&r);
        let s = ui.surface;
        let corners = Corners::Round(10.0);
        if self.selected {
            ui.painter().fill(r.rect, corners, s.strong_fill());
        } else if r.hovered {
            ui.painter().fill(r.rect, corners, s.fill());
        }
        let body = ui.ctx.theme.body().max_lines(1);
        let small = ui.ctx.theme.caption().max_lines(1);
        let (mut x, mut right, middle) = (r.rect.min.x + PAD + 12.0 * self.depth as f32, r.rect.max.x - PAD, r.rect.center().y);
        let accent = ui.ctx.theme.accent.lerp(Color::WHITE, 0.35 * s.darkness);
        if let Some(icon) = self.icon {
            let ink = self.tint.unwrap_or(if self.selected { accent } else { s.secondary() });
            ui.painter().icon(vec2(x + 8.0, middle), 17.0, icon, ink);
            x += 26.0;
        } else if let Some(tint) = self.tint {
            ui.painter().fill(Rect::from_center_size(vec2(x + 5.0, middle), vec2(10.0, 10.0)), Corners::Capsule, tint);
            x += 20.0;
        }
        if !self.end.is_empty() {
            let end = ui.layout_text(self.end, &small, None);
            right -= end.size.x;
            ui.painter().text(vec2(right, middle - 0.5 * end.size.y), &end, s.secondary());
            right -= 8.0;
        }
        let width = (right - x).max(10.0);
        let title = ui.layout_text(self.title, &if self.selected { body.weight(Weight::Semibold) } else { body }, Some(width));
        let detail = (!self.detail.is_empty()).then(|| ui.layout_text(self.detail, &small, Some(width)));
        let mut y = middle - 0.5 * (title.size.y + detail.as_ref().map_or(0.0, |d| d.size.y + 1.0));
        ui.painter().text(vec2(x, y), &title, s.text());
        y += title.size.y + 1.0;
        if let Some(d) = detail {
            ui.painter().text(vec2(x, y), &d, s.secondary());
        }
        ui.focus_ring(id, r.rect.shrink(2.0), corners);
        ui.describe(|| AccessNode::new(id, Role::Tab, r.rect, self.title).selected(self.selected));
        r
    }
}

/// The field to search with in the header, or its button where there is no room. `open` tells
/// whether a narrow window shows the field, in place of the title. Returns whether the text
/// changed.
pub fn search(ui: &mut Ui, hint: &str, text: &mut String, focus: &mut bool, width: f32) -> bool {
    let r = ui.add(TextField::new(hint, text).search().width(width).max_length(200));
    if std::mem::take(focus) {
        ui.ctx.set_focus(Some(r.id));
    }
    r.changed
}

/// A round button of the header with a name that shows at the pointer.
pub fn tool(ui: &mut Ui, icon: Icon, name: &str) -> bool {
    ui.add(Button::icon_only(icon)).tooltip(ui, name).clicked
}

/// The button of a menu with everything that a header has no room for.
pub fn more<R>(ui: &mut Ui, name: &str, width: f32, menu: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    MenuButton::icon_only(icons::MORE).name(name).menu_width(width).show(ui, menu)
}

/// Colors to choose from, side by side in a menu. The answer is the one that was clicked.
pub fn swatches(ui: &mut Ui, colors: &[([u8; 3], &str)], now: Option<[u8; 3]>, columns: usize) -> Option<[u8; 3]> {
    const SIZE: f32 = 30.0;
    let area = ui.allocate(vec2(ui.available_width(), SIZE * colors.len().div_ceil(columns) as f32));
    let gap = area.width() / columns as f32;
    let ring = ui.surface.text();
    let mut chosen = None;
    for (i, (c, name)) in colors.iter().enumerate() {
        let place =
            Rect::from_center_size(vec2(area.min.x + gap * ((i % columns) as f32 + 0.5), area.min.y + SIZE * ((i / columns) as f32 + 0.5)), vec2(22.0, 22.0));
        let id = ui.name(("swatch", i));
        let r = ui.interact(id, place.expand(3.0), Sense::Click);
        ui.focusable(&r);
        let color = color(*c);
        ui.painter().fill(place, Corners::Capsule, color);
        ui.painter().stroke(place, Corners::Capsule, 1.0, ring.fade(0.22));
        if now == Some(*c) || r.hovered {
            ui.painter().stroke(place.expand(3.0), Corners::Capsule, if now == Some(*c) { 2.0 } else { 1.0 }, ring.fade(0.7));
        }
        ui.focus_ring(id, place.expand(3.0), Corners::Capsule);
        ui.describe(|| AccessNode::new(id, Role::Button, place, tr(name)).selected(now == Some(*c)));
        if r.tooltip(ui, tr(name)).clicked {
            chosen = Some(*c);
        }
    }
    chosen
}

pub fn color(c: [u8; 3]) -> Color {
    Color::hex(u32::from_be_bytes([0, c[0], c[1], c[2]]))
}

/// A color for letters that can be read on this ground: the one that is wanted, or one like it.
pub fn readable(ink: Color, ground: Color) -> Color {
    const ENOUGH: f32 = 3.0;
    let away = if ground.relative_luminance() > 0.35 { Color::BLACK } else { Color::WHITE };
    (0..=8).map(|i| ink.lerp(away, i as f32 / 8.0)).find(|c| c.contrast(ground) >= ENOUGH).unwrap_or(away)
}
