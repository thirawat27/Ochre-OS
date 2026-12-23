use alovira::icons;
use alovira::prelude::*;

use super::{Page, Pages, pair};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Buttons and choices", "ปุ่มและตัวเลือก"),
    about: ("What is pressed, switched and picked", "สิ่งที่ใช้กด เปิดปิด และเลือก"),
    icon: icons::POINTING_HAND,
    words: "button toggle checkbox radio segmented chip combo multiselect rating ปุ่ม สวิตช์",
    fills: false,
    show,
};

pub struct State {
    pub sample: bool,
    pub level: f32,
    pressed: u32,
    checks: [bool; 3],
    size: usize,
    drink: u8,
    view: usize,
    chips: [bool; 5],
    font: usize,
    days: Vec<usize>,
    stars: u32,
    hearts: u32,
    tool: usize,
}

impl Default for State {
    fn default() -> Self {
        Self {
            sample: true,
            level: 0.6,
            pressed: 0,
            checks: [true, false, true],
            size: 1,
            drink: 0,
            view: 0,
            chips: [true, false, false, true, false],
            font: 0,
            days: vec![0, 2],
            stars: 4,
            hearts: 2,
            tool: 0,
        }
    }
}

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.choices;
    ui.section(t("Buttons", "ปุ่ม"), |ui| {
        let kinds = [
            Button::new(t("Plain glass", "กระจก")),
            Button::new(t("Prominent", "ปุ่มหลัก")).prominent(),
            Button::new(t("With icon", "มีไอคอน")).icon(Icon::Download),
            Button::new(t("Tinted", "ย้อมสี")).tinted(Color::GREEN),
            Button::new(t("Danger", "อันตราย")).tinted(Color::RED).icon(Icon::Trash),
            Button::new(t("Without glass", "ไม่มีกรอบ")).plain(),
            Button::new(t("Small", "เล็ก")).small(),
            Button::new(t("Large", "ใหญ่")).large(),
            Button::new(t("Square", "เหลี่ยม")).corners(Corners::Sharp),
            Button::icon_only(Icon::Star),
        ];
        let mut kinds = kinds.map(Some);
        ui.flow(kinds.len(), |ui, i| {
            if ui.add(kinds[i].take().expect("each is shown once")).clicked() {
                s.pressed += 1;
            }
        });
        ui.row(|ui| {
            ui.enabled(false, |ui| ui.button(t("Disabled", "กดไม่ได้")));
            ui.caption(if crate::is_thai() {
                format!("กดไปแล้ว {} ครั้ง", s.pressed)
            } else {
                format!("Pressed {} times", s.pressed)
            });
        });
        let tools = [(icons::ALIGN_LEFT, t("Left", "ซ้าย")), (icons::ALIGN_CENTER, t("Center", "กลาง")), (icons::ALIGN_RIGHT, t("Right", "ขวา"))];
        if let Some(i) = ui.button_group(&tools) {
            s.tool = i;
            ui.toast(tools[i].1);
        }
    });
    pair(ui, |ui, i| match i {
        0 => {
            ui.section(t("Switches", "เปิดและปิด"), |ui| {
                ui.toggle(t("Switch", "สวิตช์"), &mut s.sample);
                ui.add(Toggle::new(t("In green", "สีเขียว"), &mut s.sample).tint(Color::GREEN));
                let names = [t("Bread", "ขนมปัง"), t("Butter", "เนย"), t("Honey", "น้ำผึ้ง")];
                for (name, on) in names.into_iter().zip(&mut s.checks) {
                    ui.checkbox(name, on);
                }
            });
        }
        _ => {
            ui.section(t("One of several", "เลือกอย่างเดียว"), |ui| {
                for (i, name) in [t("Tea", "ชา"), t("Coffee", "กาแฟ"), t("Water", "น้ำเปล่า")].into_iter().enumerate() {
                    ui.radio(name, &mut s.drink, i as u8);
                }
                ui.segmented(&mut s.size, &["S", "M", "L", "XL"]);
                ui.segmented(&mut s.view, &[t("List", "รายการ"), t("Grid", "ตาราง")]);
            });
        }
    });
    ui.section(t("Chips", "ชิป"), |ui| {
        let names = [t("Vegetarian", "มังสวิรัติ"), t("Spicy", "เผ็ด"), t("Cold", "เย็น"), t("New", "ใหม่"), t("Under 100 baht", "ไม่เกิน 100 บาท")];
        ui.flow(names.len(), |ui, i| _ = ui.chip(names[i], &mut s.chips[i]));
    });
    pair(ui, |ui, i| match i {
        0 => {
            ui.section(t("Lists to pick from", "รายการให้เลือก"), |ui| {
                let fonts = ["Noto Sans", "Noto Sans Thai", "Noto Sans Mono"];
                ComboBox::new(t("Font", "แบบอักษร"), &mut s.font, &fonts).show(ui);
                let days: Vec<&str> = ui.ctx.theme.words.calendar.weekdays.to_vec();
                MultiSelect::new(t("Days", "วัน"), &mut s.days, &days).hint(t("No day yet", "ยังไม่ได้เลือกวัน")).show(ui);
            });
        }
        _ => {
            ui.section(t("Rating", "ให้คะแนน"), |ui| {
                ui.add(Rating::new(t("Stars", "ดาว"), &mut s.stars));
                ui.add(Rating::new(t("Hearts", "หัวใจ"), &mut s.hearts).icon(Icon::Heart).tint(Color::RED).most(4));
            });
        }
    });
}
