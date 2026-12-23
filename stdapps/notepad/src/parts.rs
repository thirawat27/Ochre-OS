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
