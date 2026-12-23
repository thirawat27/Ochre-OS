use alovira::prelude::*;

use super::{Page, Pages};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Icons", "ไอคอน"),
    about: ("All built-in icons. A click copies the name.", "ไอคอนในตัวทั้งหมด คลิกเพื่อคัดลอกชื่อ"),
    icon: Icon::Star,
    words: "icon symbol ไอคอน สัญลักษณ์",
    fills: true,
    show,
};

pub struct State {
    find: String,
    size: f32,
}

impl Default for State {
    fn default() -> Self {
        Self { find: String::new(), size: 24.0 }
    }
}

fn show(all: &mut Pages, ui: &mut Ui) {
    const CELL: Vec2 = vec2(92.0, 78.0);
    let s = &mut all.icons;
    ui.row(|ui| {
        ui.add(TextField::new(t("Search", "ค้นหา"), &mut s.find).search().width(220.0));
        ui.add(Slider::new(t("Size", "ขนาด"), &mut s.size, 14.0..=40.0).width(140.0));
    });
    let wanted = s.find.to_lowercase();
    let found: Vec<Icon> = Icon::ALL.iter().copied().filter(|i| i.label().to_lowercase().contains(&wanted)).collect();
    if found.is_empty() {
        ui.secondary(t("No icon has this name", "ไม่มีไอคอนชื่อนี้"));
        return;
    }
    let columns = ((ui.available_width() / CELL.x) as usize).max(1);
    let size = s.size;
    Scroll::vertical().id("icons").show_rows(ui, CELL.y, found.len().div_ceil(columns), |ui, rows| {
        ui.spacing = 0.0;
        for row in rows {
            ui.row(|ui| {
                ui.spacing = 0.0;
                for icon in found.iter().skip(row * columns).take(columns) {
                    let id = ui.id().with(("icon", icon.label()));
                    let r = ui.allocate_response(id, CELL, Sense::Click);
                    let (fill, ink, quiet) = (ui.surface.fill(), ui.surface.text(), ui.surface.secondary());
                    let name = ui.layout_text(icon.label(), &TextStyle::new(10.5).max_lines(1), Some(CELL.x - 8.0));
                    let mut p = ui.painter();
                    if r.hovered {
                        p.fill(r.rect, 10.0, fill);
                    }
                    p.icon(vec2(r.rect.center().x, r.rect.min.y + 30.0), size, *icon, ink);
                    p.text(vec2(r.rect.center().x - 0.5 * name.size.x, r.rect.max.y - 20.0), &name, quiet);
                    if r.clicked {
                        ui.ctx.copy_text(icon.label());
                        ui.toast_with(*icon, t("Name copied", "คัดลอกชื่อแล้ว"));
                    }
                }
            });
        }
    });
}
