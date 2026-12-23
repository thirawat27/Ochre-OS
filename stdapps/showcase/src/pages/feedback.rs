use alovira::prelude::*;

use super::{Page, Pages, pair};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Status", "สถานะ"),
    about: ("What tells how things are going", "สิ่งที่บอกว่างานไปถึงไหน"),
    icon: Icon::Info,
    words: "banner badge progress spinner toast skeleton avatar steps breadcrumbs notification แจ้งเตือน",
    fills: false,
    show,
};

pub struct State {
    shown: [bool; 4],
    step: usize,
    folders: usize,
    tab: usize,
    more: bool,
}

impl Default for State {
    fn default() -> Self {
        Self { shown: [true; 4], step: 1, folders: 4, tab: 0, more: false }
    }
}

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.feedback;
    let banners = [
        Banner::info(t("An update is ready", "มีอัปเดตพร้อมติดตั้ง")).action(t("Install", "ติดตั้ง")),
        Banner::success(t("All files are saved", "บันทึกไฟล์ครบแล้ว")),
        Banner::warning(t("The disk is almost full", "ดิสก์ใกล้เต็ม")).text(t("2.1 GB are left.", "เหลือ 2.1 GB")),
        Banner::error(t("The printer does not answer", "เครื่องพิมพ์ไม่ตอบสนอง")).text(t("Is it switched on?", "เปิดเครื่องอยู่หรือเปล่า")),
    ];
    for (banner, shown) in banners.into_iter().zip(&mut s.shown) {
        if *shown && banner.dismissible(shown).show(ui) {
            ui.toast(t("Installing", "กำลังติดตั้ง"));
        }
    }
    if s.shown.contains(&false) && ui.add(Button::new(t("Show them again", "แสดงอีกครั้ง")).small()).clicked() {
        s.shown = [true; 4];
    }
    pair(ui, |ui, i| match i {
        0 => {
            ui.section(t("Waiting", "กำลังรอ"), |ui| {
                ui.row_centered(|ui| {
                    ui.spinner();
                    ui.label(t("Looking for devices", "กำลังหาอุปกรณ์"));
                });
                let part = (ui.ctx.time() as f32 * 0.12).fract();
                ui.progress(part);
                ui.ctx.request_repaint_after(std::time::Duration::from_millis(100));
                ui.row(|ui| {
                    ui.skeleton(vec2(40.0, 40.0), Corners::Round(20.0));
                    ui.column(ui.available_width(), |ui| {
                        ui.skeleton(vec2(150.0, 12.0), 6.0);
                        ui.skeleton(vec2(100.0, 12.0), 6.0);
                    });
                });
            });
        }
        _ => {
            ui.section(t("Small signs", "ป้ายเล็กๆ"), |ui| {
                ui.flow(4, |ui, i| match i {
                    0 => _ = ui.badge("12"),
                    1 => _ = ui.add(Badge::new(t("New", "ใหม่")).tint(Color::GREEN)),
                    2 => _ = ui.add(Badge::new(t("Failed", "ล้มเหลว")).tint(Color::RED).solid()),
                    _ => _ = ui.add(Badge::new(t("Locked", "ล็อก")).icon(Icon::Lock)),
                });
                let people = [("Mali Srisuk", Color::GREEN), ("Arthit", Color::ORANGE), ("Noi", Color::gray(0.6))];
                ui.flow(people.len(), |ui, i| _ = ui.add(Avatar::new(people[i].0).status(people[i].1).diameter(40.0)));
                if ui.add(Button::new(t("Show a toast", "แสดงข้อความสั้น")).icon(Icon::Bell)).clicked() {
                    ui.toast_with(Icon::Check, t("Saved", "บันทึกแล้ว"));
                }
                if ui.add(Button::new(t("Notify the system", "แจ้งเตือนผ่านระบบ")).icon(Icon::Send)).clicked() {
                    ui.ctx.notify(t("Showcase", "โชว์เคส"), t("This came from the showcase", "ข้อความนี้มาจากโชว์เคส"));
                }
            });
        }
    });
    ui.section(t("Finding the way", "นำทาง"), |ui| {
        let steps = [t("Cart", "ตะกร้า"), t("Address", "ที่อยู่"), t("Payment", "ชำระเงิน"), t("Done", "เสร็จ")];
        ui.steps(&steps, s.step);
        ui.row(|ui| {
            ui.enabled(s.step > 0, |ui| {
                if ui.button(t("Back", "ย้อนกลับ")).clicked() {
                    s.step -= 1;
                }
            });
            ui.enabled(s.step + 1 < steps.len(), |ui| {
                if ui.prominent_button(t("Next", "ถัดไป")).clicked() {
                    s.step += 1;
                }
            });
        });
        let path = ["home", "Pictures", "2026", "Beach"];
        if let Some(i) = ui.breadcrumbs(&path[..s.folders]) {
            s.folders = i + 1;
        }
        if s.folders < path.len() && ui.add(Button::new(t("Go back in", "กลับเข้าไป")).small()).clicked() {
            s.folders = path.len();
        }
        let tabs = [(Icon::Home, t("Home", "หน้าแรก")), (Icon::Search, t("Search", "ค้นหา")), (Icon::User, t("Profile", "โปรไฟล์"))];
        ui.tab_bar(&mut s.tab, &tabs);
    });
    ui.section(t("More when needed", "เปิดดูเพิ่มได้"), |ui| {
        ui.collapsing(t("What is Alovira?", "Alovira คืออะไร"), |ui| {
            ui.label(t(
                "A library for user interfaces in Rust. Every screen of Ochre is made with it.",
                "ไลบรารีส่วนติดต่อผู้ใช้ในภาษา Rust หน้าจอทุกหน้าของ Ochre สร้างด้วยไลบรารีนี้",
            ));
        });
        ui.toggle(t("Show a secret", "แสดงความลับ"), &mut s.more);
        ui.reveal("secret", s.more, |ui| ui.secondary(t("Ochre is a color made of earth", "Ochre คือสีที่ได้จากดิน")));
    });
}
