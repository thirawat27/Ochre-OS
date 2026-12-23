//! The pages, and what they keep.

mod charts;
mod choices;
mod data;
mod feedback;
mod glass;
mod icon_list;
mod layout;
mod motion;
mod numbers;
mod overlays;
mod overview;
mod writing;

use alovira::icons;
use alovira::prelude::*;

use crate::t;

pub struct Page {
    pub title: (&'static str, &'static str),
    pub about: (&'static str, &'static str),
    pub icon: Icon,
    /// What else finds it.
    pub words: &'static str,
    /// It uses the whole window and scrolls by itself.
    pub fills: bool,
    pub show: fn(&mut Pages, &mut Ui),
}

pub const ALL: [&Page; 13] = [
    &overview::PAGE,
    &choices::PAGE,
    &writing::PAGE,
    &numbers::PAGE,
    &data::PAGE,
    &charts::PAGE,
    &layout::PAGE,
    &overlays::PAGE,
    &feedback::PAGE,
    &motion::PAGE,
    &glass::PAGE,
    &icon_list::PAGE,
    &THEME,
];

const THEME: Page = Page {
    title: ("Theme", "ธีม"),
    about: ("Changes how every page looks", "เปลี่ยนหน้าตาของทุกหน้า"),
    icon: icons::PALETTE,
    words: "dark light accent finish paper ceramic fabric contrast roundness ธีม สี มืด",
    fills: false,
    show: |_, _| {},
};

#[derive(Default)]
pub struct Pages {
    overview: overview::State,
    choices: choices::State,
    writing: writing::State,
    numbers: numbers::State,
    data: data::State,
    charts: charts::State,
    layout: layout::State,
    overlays: overlays::State,
    feedback: feedback::State,
    motion: motion::State,
    glass: glass::State,
    icons: icon_list::State,
}

/// A few widgets that show most of a theme.
pub fn sample(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.choices;
    ui.flow(4, |ui, i| match i {
        0 => _ = ui.button(t("Cancel", "ยกเลิก")),
        1 => _ = ui.prominent_button(t("Save", "บันทึก")),
        2 => _ = ui.icon_button(Icon::Heart),
        _ => _ = ui.chip(t("Chip", "ชิป"), &mut s.sample),
    });
    ui.toggle(t("Switch", "สวิตช์"), &mut s.sample);
    ui.slider(t("Slider", "แถบเลื่อน"), &mut s.level, 0.0..=1.0);
    ui.progress(s.level);
}

/// Two columns where there is room for them, otherwise one below the other.
fn pair(ui: &mut Ui, mut f: impl FnMut(&mut Ui, usize)) {
    if ui.available_width() < 560.0 {
        f(ui, 0);
        f(ui, 1);
    } else {
        ui.grid(2, 16.0, f);
    }
}
