use std::f32::consts::TAU;

use alovira::icons;
use alovira::prelude::*;

use super::{Page, Pages, pair};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Motion", "การเคลื่อนไหว"),
    about: ("Springs, tracks and things that turn", "สปริง ลำดับการเคลื่อนไหว และการหมุน"),
    icon: icons::SPARKLES,
    words: "spring animation track easing transform morph แอนิเมชัน สปริง",
    fills: false,
    show,
};

#[derive(Default)]
pub struct State {
    right: bool,
    up: bool,
    big: Option<usize>,
    order: Vec<u32>,
}

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.motion;
    ui.section(t("Springs", "สปริง"), |ui| {
        let kinds = [("SNAP", Motion::SNAP), ("SMOOTH", Motion::SMOOTH), ("PRESS", Motion::PRESS), ("BOUNCY", Motion::BOUNCY)];
        for (name, motion) in kinds {
            let id = ui.id().with(name);
            let area = ui.allocate(vec2(ui.available_width(), 28.0));
            let end = area.width() - 90.0 - 28.0;
            let x = ui.ctx.animate(id, if s.right { end } else { 0.0 }, motion);
            let (line, ink, accent) = (ui.surface.fill(), ui.surface.secondary(), ui.ctx.theme.accent);
            let label = ui.layout_text(name, &TextStyle::new(11.0), None);
            let mut p = ui.painter();
            p.text(vec2(area.min.x, area.center().y - 0.5 * label.size.y), &label, ink);
            p.fill(rect(area.min.x + 90.0, area.center().y - 2.0, end + 28.0, 4.0), 2.0, line);
            p.fill(rect(area.min.x + 90.0 + x, area.min.y, 28.0, 28.0), 14.0, accent);
        }
        if ui.prominent_button(t("Move", "เคลื่อนที่")).clicked() {
            s.right = !s.right;
        }
    });
    pair(ui, |ui, i| match i {
        0 => _ = ui.section(t("A track", "ลำดับที่เล่นซ้ำ"), track),
        _ => _ = ui.section(t("Lift and turn", "ยกและหมุน"), |ui| lift(ui, s)),
    });
    pair(ui, |ui, i| match i {
        0 => _ = ui.section(t("Changing places", "สลับที่"), |ui| places(ui, s)),
        _ => _ = ui.section(t("Growing", "ขยาย"), |ui| grow(ui, s)),
    });
}

fn track(ui: &mut Ui) {
    let id = ui.id().with("dot");
    let area = ui.allocate(vec2(ui.available_width(), 120.0));
    let path = Track::new(0.0_f32).to(1.0, 0.9, Easing::OVERSHOOT).wait(0.3).to(0.0, 0.7, Easing::IN_OUT).wait(0.3).forever();
    let at = ui.ctx.play(id, &path);
    let colors = [Color::ORANGE, Color::PINK, Color::PURPLE, Color::BLUE];
    let mut p = ui.painter();
    for (i, color) in colors.into_iter().enumerate() {
        let turn = TAU * (i as f32 / 4.0 + 0.25 * at);
        let far = 14.0 + 30.0 * at;
        let center = area.center() + vec2(turn.cos(), turn.sin()) * far;
        p.fill(Rect::from_center_size(center, Vec2::splat(22.0)), 11.0, color);
    }
}

fn lift(ui: &mut Ui, s: &mut State) {
    let id = ui.id().with("lift");
    let at = ui.ctx.animate(id, if s.up { 1.0 } else { 0.0 }, Motion::BOUNCY);
    ui.space(8.0);
    ui.transformed(Transform::turn(-0.06 * at).scaled(1.0 + 0.08 * at), |ui| {
        ui.card(|ui| {
            ui.strong(t("A card", "การ์ด"));
            ui.secondary(t("All of it turns, also the text.", "หมุนทั้งใบรวมถึงตัวอักษร"));
        });
    });
    ui.space(8.0);
    ui.toggle(t("Lift", "ยกขึ้น"), &mut s.up);
}

fn places(ui: &mut Ui, s: &mut State) {
    if s.order.is_empty() {
        s.order = (1..=5).collect();
    }
    ui.list(
        "numbers",
        s.order.iter(),
        |n| **n,
        |ui, n| {
            let color = Color::from_hsv(*n as f32 / 6.0, 0.55, 0.85);
            ui.add(Badge::new(format!("{} {n}", t("Number", "หมายเลข"))).tint(color));
        },
    );
    if ui.button(t("Shuffle", "สลับ")).clicked() {
        let turn = 1 + ui.ctx.frame() as usize % 4;
        s.order.rotate_left(turn);
        s.order.swap(0, 2);
    }
}

fn grow(ui: &mut Ui, s: &mut State) {
    let area = ui.allocate(vec2(ui.available_width(), 180.0));
    let id = ui.id().with("tiles");
    let each = (area.width() - 16.0) / 3.0;
    let spots: Vec<Rect> = (0..3).map(|i| rect(area.min.x + i as f32 * (each + 8.0), area.min.y, each, 70.0)).collect();
    let order: Vec<usize> = (0..3).filter(|i| s.big != Some(*i)).chain(s.big).collect();
    for i in order {
        let (view, target) = if s.big == Some(i) { ("page", area) } else { ("grid", spots[i]) };
        let r = ui.ctx.morph(("tile", i), view, target);
        let color = Color::from_hsv(0.08 + 0.3 * i as f32, 0.6, 0.9);
        ui.painter().fill(r, Corners::Smooth(12.0), Paint::diagonal(color, color.lerp(Color::BLACK, 0.35)));
        if ui.interact(id.with(i), r, Sense::Click).clicked {
            s.big = if s.big == Some(i) { None } else { Some(i) };
        }
    }
}
