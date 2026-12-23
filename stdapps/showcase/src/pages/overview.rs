use alovira::icons;
use alovira::prelude::*;

use super::{Page, Pages, pair};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Overview", "ภาพรวม"),
    about: ("A home, in the widgets of Alovira. All of it works.", "บ้านหนึ่งหลังที่สร้างจากวิดเจ็ตของ Alovira กดใช้งานได้ทุกชิ้น"),
    icon: Icon::Home,
    words: "home dashboard ภาพรวม บ้าน",
    fills: false,
    show,
};

pub struct State {
    lamps: [bool; 4],
    warmth: f32,
    playing: bool,
    song: usize,
    volume: f32,
    days: usize,
}

impl Default for State {
    fn default() -> Self {
        Self { lamps: [true, false, true, false], warmth: 24.5, playing: false, song: 0, volume: 0.6, days: 0 }
    }
}

const SONGS: [(&str, &str); 3] = [("Morning on the Dunes", "3:42"), ("Warm Rain", "2:58"), ("Paper Boats", "4:10")];

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.overview;
    pair(ui, |ui, i| match i {
        0 => _ = ui.section(t("Lights", "ไฟ"), |ui| lights(ui, s)),
        _ => _ = ui.section(t("Climate", "อากาศ"), |ui| climate(ui, s)),
    });
    pair(ui, |ui, i| match i {
        0 => _ = ui.section(t("Music", "เพลง"), |ui| music(ui, s)),
        _ => _ = ui.section(t("Electricity", "ไฟฟ้า"), |ui| power(ui, s)),
    });
}

fn lights(ui: &mut Ui, s: &mut State) {
    let rooms = [
        (t("Living room", "ห้องนั่งเล่น"), icons::SOFA),
        (t("Kitchen", "ห้องครัว"), icons::POT),
        (t("Bedroom", "ห้องนอน"), icons::BED),
        (t("Garden", "สวน"), icons::PLANT),
    ];
    for ((name, icon), on) in rooms.into_iter().zip(&mut s.lamps) {
        Setting::new(name).icon(icon, if *on { Color::ORANGE } else { Color::gray(0.55) }).show(ui, |ui| {
            ui.add(Toggle::new(name, on).hide_label());
        });
    }
    let lit = s.lamps.iter().filter(|on| **on).count();
    ui.row(|ui| {
        if ui.add(Button::new(t("All off", "ปิดทั้งหมด")).icon(icons::POWER).small()).clicked() {
            s.lamps = [false; 4];
            ui.toast(t("All lights are off", "ปิดไฟหมดแล้ว"));
        }
        ui.caption(if crate::is_thai() { format!("เปิดอยู่ {lit} ดวง") } else { format!("{lit} on") });
    });
}

fn climate(ui: &mut Ui, s: &mut State) {
    ui.row(|ui| {
        let part = (s.warmth - 16.0) / 14.0;
        let color = Color::hex(0x3b82f6).lerp(Color::hex(0xf97316), part);
        ui.add(Gauge::new(format!("{:.1}°", s.warmth), part).diameter(116.0).thickness(10.0).tint(color));
        ui.column(ui.available_width(), |ui| {
            ui.strong(t("Inside", "ในบ้าน"));
            ui.add(Slider::new(t("Temperature", "อุณหภูมิ"), &mut s.warmth, 16.0..=30.0).step(0.5));
            ui.caption(if s.warmth < 22.0 { t("Bring a blanket", "ควรห่มผ้า") } else { t("Comfortable", "กำลังสบาย") });
        });
    });
}

fn music(ui: &mut Ui, s: &mut State) {
    let (name, long) = SONGS[s.song];
    ui.row(|ui| {
        let art = ui.allocate(vec2(56.0, 56.0));
        let hue = s.song as f32 / 3.0;
        ui.painter().fill(art, Corners::Smooth(10.0), Paint::diagonal(Color::from_hsv(hue, 0.55, 0.95), Color::from_hsv(hue + 0.15, 0.8, 0.6)));
        ui.painter().icon(art.center(), 24.0, Icon::Music, Color::WHITE);
        ui.column(ui.available_width(), |ui| {
            ui.strong(name);
            ui.caption(long);
        });
    });
    ui.row(|ui| {
        if ui.add(Button::icon_only(icons::SKIP_PREVIOUS).clear()).tooltip(ui, t("Previous", "ก่อนหน้า")).clicked() {
            s.song = (s.song + 2) % 3;
        }
        let icon = if s.playing { Icon::Pause } else { Icon::Play };
        if ui.add(Button::icon_only(icon).prominent()).tooltip(ui, t("Play or pause", "เล่นหรือหยุด")).clicked() {
            s.playing = !s.playing;
        }
        if ui.add(Button::icon_only(icons::SKIP_NEXT).clear()).tooltip(ui, t("Next", "ถัดไป")).clicked() {
            s.song = (s.song + 1) % 3;
        }
        ui.add(Slider::new(t("Volume", "ระดับเสียง"), &mut s.volume, 0.0..=1.0).width((ui.available_width() - 8.0).max(60.0)));
    });
}

fn power(ui: &mut Ui, s: &mut State) {
    const WEEK: [f32; 7] = [8.2, 7.4, 9.1, 6.8, 7.7, 11.3, 10.4];
    const YEAR: [f32; 12] = [210.0, 198.0, 240.0, 288.0, 301.0, 262.0, 241.0, 236.0, 228.0, 219.0, 205.0, 214.0];
    ui.segmented(&mut s.days, &[t("Week", "สัปดาห์"), t("Year", "ปี")]);
    let c = ui.ctx.theme.words.calendar;
    let name = t("Used", "ใช้ไป");
    if s.days == 0 {
        let days: Vec<&str> = c.weekdays.to_vec();
        ui.add(Chart::new(name).bars(name, &WEEK).labels(&days).unit(" kWh").decimals(1).height(120.0));
    } else {
        let months: Vec<&str> = c.short_months.to_vec();
        ui.add(Chart::new(name).area(name, &YEAR).labels(&months).unit(" kWh").height(120.0));
    }
}
