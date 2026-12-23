use alovira::prelude::*;
use alovira::{Picture, WALLPAPERS};

use super::{Page, Pages};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Materials", "วัสดุ"),
    about: ("Glass and six other materials over a picture. Drag the panels.", "กระจกและวัสดุอีกหกแบบบนรูปภาพ ลากแผ่นวัสดุได้"),
    icon: Icon::Drop,
    words: "glass material finish paper rubber acrylic hologram ceramic fabric กระจก วัสดุ",
    fills: true,
    show,
};

#[derive(Default)]
pub struct State {
    picture: usize,
    loaded: Option<(usize, ImageId, Vec2)>,
    finish: usize,
    places: Vec<Vec2>,
    on: bool,
    level: f32,
    tab: usize,
}

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.glass;
    ui.row(|ui| {
        ui.combo_sized(t("Picture", "รูปภาพ"), &mut s.picture, &WALLPAPERS, 130.0);
        let names = Finish::ALL.map(|f| f.0);
        ui.combo_sized(t("Material", "วัสดุ"), &mut s.finish, &names, 130.0);
    });
    if s.loaded.is_none_or(|l| l.0 != s.picture) {
        if let Some((_, id, _)) = s.loaded.take() {
            ui.ctx.remove_image(id);
        }
        let path = format!("/sys/wallpapers/{}.png", WALLPAPERS[s.picture].to_lowercase());
        let picture: Option<Picture> = std::fs::read(path).ok().and_then(|b| alovira::decode(&b));
        s.loaded = picture.and_then(|p| {
            let size = p.size();
            Some((s.picture, p.upload(ui.ctx)?, size))
        });
    }
    let area = ui.allocate(vec2(ui.available_width(), ui.available_height()));
    let Some((_, image, size)) = s.loaded else {
        ui.at(ui.id().with("none"), area, |ui| ui.secondary(t("The picture cannot be read", "อ่านรูปภาพไม่ได้")));
        return;
    };
    // As much of the picture as fits without changing its shape.
    let k = (area.width() / size.x).max(area.height() / size.y);
    let part = vec2(area.width() / (k * size.x), area.height() / (k * size.y));
    let from = vec2(0.5, 0.5) - part * 0.5;
    ui.painter().image_part(area, Corners::Smooth(14.0), image, Rect::from_min_max(from, from + part), Color::WHITE);
    let finish = Finish::ALL[s.finish].1;
    let id = ui.id().with("area");
    ui.at(id, area, |ui| ui.clipped(area, |ui| ui.made_of(finish, |ui| panels(ui, s, area))));
}

fn panels(ui: &mut Ui, s: &mut State, area: Rect) {
    const SIZES: [Vec2; 3] = [vec2(250.0, 150.0), vec2(220.0, 64.0), vec2(120.0, 120.0)];
    if s.places.is_empty() {
        s.places = vec![vec2(0.12, 0.14), vec2(0.5, 0.72), vec2(0.72, 0.2)];
        s.level = 0.5;
    }
    let theme = ui.ctx.theme.clone();
    for (i, size) in SIZES.into_iter().enumerate() {
        let room = vec2((area.width() - size.x).max(1.0), (area.height() - size.y).max(1.0));
        let at = area.min + vec2(room.x * s.places[i].x, room.y * s.places[i].y);
        let r = Rect::from_min_max(at, at + size);
        let id = ui.id().with(("panel", i));
        let handle = ui.interact(id, r, Sense::Drag);
        if handle.held {
            let to = s.places[i] + vec2(handle.delta.x / room.x, handle.delta.y / room.y);
            s.places[i] = vec2(to.x.clamp(0.0, 1.0), to.y.clamp(0.0, 1.0));
        }
        let mut material = [theme.thick, theme.regular, theme.clear][i];
        material.finish = Finish::ALL[s.finish].1;
        let corners = [Corners::Smooth(20.0), Corners::Round(32.0), Corners::Round(60.0)][i];
        Panel::new(("material", i), r).corners(corners).material(material).padding(16.0).adaptive().show(ui, |ui| match i {
            0 => {
                ui.subheading(Finish::ALL[s.finish].0);
                ui.toggle(t("Switch", "สวิตช์"), &mut s.on);
                ui.slider(t("Level", "ระดับ"), &mut s.level, 0.0..=1.0);
            }
            1 => _ = ui.segmented(&mut s.tab, &[t("Day", "วัน"), t("Week", "สัปดาห์"), t("Month", "เดือน")]),
            _ => {
                ui.space(20.0);
                ui.centered(60.0, |ui| ui.heading(format!("{:.0}", s.level * 100.0)));
            }
        });
    }
}
