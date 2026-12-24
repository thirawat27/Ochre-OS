use alovira::icons;
use alovira::prelude::*;

use super::{Page, Pages, pair};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Charts", "แผนภูมิ"),
    about: ("Lines, areas and bars, also of values that keep coming", "เส้น พื้นที่ และแท่ง รวมถึงค่าที่เข้ามาเรื่อยๆ"),
    icon: icons::LINE_CHART,
    words: "chart line area bar gauge live กราฟ แผนภูมิ",
    fills: false,
    show,
};

/// Values that the live chart keeps.
const KEPT: usize = 90;

#[derive(Default)]
pub struct State {
    live: Vec<f32>,
    paused: bool,
    last: f64,
}

const HIGH: [f32; 12] = [32.0, 33.4, 34.6, 35.6, 34.4, 33.3, 32.9, 32.7, 32.5, 32.4, 32.3, 31.7];
const LOW: [f32; 12] = [22.6, 24.4, 25.9, 26.9, 26.3, 26.1, 25.7, 25.5, 25.0, 24.8, 23.9, 22.4];
const RAIN: [f32; 12] = [24.0, 19.0, 54.0, 93.0, 215.0, 210.0, 183.0, 212.0, 343.0, 304.0, 46.0, 13.0];

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.charts;
    let months: Vec<&str> = ui.ctx.theme.words.calendar.short_months.to_vec();
    ui.section(t("Temperature in Bangkok", "อุณหภูมิในกรุงเทพฯ"), |ui| {
        let chart = Chart::new(t("Temperature", "อุณหภูมิ")).line(t("High", "สูงสุด"), &HIGH).color(Color::ORANGE).line(t("Low", "ต่ำสุด"), &LOW).color(Color::BLUE);
        ui.add(chart.labels(&months).unit("°").decimals(1).range(15.0..=40.0).legend().height(190.0));
    });
    pair(ui, |ui, i| match i {
        0 => {
            ui.section(t("Rain", "ฝน"), |ui| {
                ui.add(Chart::new(t("Rain", "ฝน")).bars(t("Rain", "ฝน"), &RAIN).labels(&months).unit(" mm").height(170.0));
            });
        }
        _ => _ = ui.section(t("As it happens", "ข้อมูลสด"), |ui| live(ui, s)),
    });
    ui.section(t("Shares", "สัดส่วน"), |ui| {
        let parts = [
            (t("Memory", "หน่วยความจำ"), 0.46, Color::PURPLE),
            (t("Disk", "ดิสก์"), 0.71, Color::ORANGE),
            (t("Battery", "แบตเตอรี่"), 0.88, Color::GREEN),
            (t("Network", "เครือข่าย"), 0.12, Color::BLUE),
        ];
        ui.flow(parts.len(), |ui, i| {
            let (name, value, color) = parts[i];
            ui.add(Gauge::new(name, value).diameter(110.0).tint(color));
        });
    });
}

fn live(ui: &mut Ui, s: &mut State) {
    let now = ui.ctx.time();
    if s.live.is_empty() {
        s.live = (0..KEPT).map(|i| wave(i as f64 * 0.2)).collect();
    }
    if !s.paused {
        if now - s.last >= 0.2 {
            s.last = now;
            s.live.remove(0);
            s.live.push(wave(now + KEPT as f64 * 0.2));
        }
        ui.ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    ui.add(Chart::new(t("Signal", "สัญญาณ")).area(t("Signal", "สัญญาณ"), &s.live).color(Color::GREEN).range(0.0..=100.0).live().height(130.0));
    let mut on = !s.paused;
    ui.toggle(t("Running", "ทำงานอยู่"), &mut on);
    s.paused = !on;
}

fn wave(at: f64) -> f32 {
    (50.0 + 26.0 * (at * 0.9).sin() + 12.0 * (at * 2.3).sin() + 6.0 * (at * 5.1).cos()) as f32
}
