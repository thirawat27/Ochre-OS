use alovira::FileDialog;
use alovira::icons;
use alovira::prelude::*;

use super::{Page, Pages, pair};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Menus and dialogs", "เมนูและหน้าต่างย่อย"),
    about: ("What opens above the rest", "สิ่งที่เปิดซ้อนอยู่ด้านบน"),
    icon: Icon::Window,
    words: "menu popover alert modal sheet window bubble island tooltip เมนู หน้าต่าง",
    fills: false,
    show,
};

pub struct State {
    wrap: bool,
    alert: bool,
    modal: bool,
    sheet: bool,
    window: bool,
    bubble: bool,
    island: bool,
    island_open: bool,
    name: String,
    answer: &'static str,
    files: Vec<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            wrap: true,
            alert: false,
            modal: false,
            sheet: false,
            window: false,
            bubble: false,
            island: false,
            island_open: false,
            name: "Untitled".into(),
            answer: "",
            files: Vec::new(),
        }
    }
}

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.overlays;
    pair(ui, |ui, i| match i {
        0 => _ = ui.section(t("Menus", "เมนู"), |ui| menus(ui, s)),
        _ => _ = ui.section(t("Questions", "คำถาม"), |ui| questions(ui, s)),
    });
    ui.section(t("Things that float", "สิ่งที่ลอยอยู่"), |ui| {
        ui.toggle(t("A window in the window", "หน้าต่างในหน้าต่าง"), &mut s.window);
        ui.toggle(t("A bubble at the edge", "ฟองที่ขอบ"), &mut s.bubble);
        ui.toggle(t("An island at the top", "เกาะด้านบน"), &mut s.island);
    });
    floating(ui, s);
}

fn menus(ui: &mut Ui, s: &mut State) {
    ui.row(|ui| {
        MenuButton::new(t("Edit", "แก้ไข")).chevron().show(ui, |ui| {
            ui.add(MenuItem::new(t("Copy", "คัดลอก")).icon(Icon::Copy).shortcut("Ctrl C"));
            ui.add(MenuItem::new(t("Paste", "วาง")).icon(Icon::Paste).shortcut("Ctrl V"));
            ui.separator();
            if ui.add(MenuItem::new(t("Wrap lines", "ตัดบรรทัด")).checked(s.wrap).keep_open()).clicked() {
                s.wrap = !s.wrap;
            }
            ui.menu(t("More", "เพิ่มเติม"), |ui| {
                ui.item(t("Upper case", "ตัวพิมพ์ใหญ่"));
                ui.item(t("Lower case", "ตัวพิมพ์เล็ก"));
            });
            ui.separator();
            ui.add(MenuItem::new(t("Delete", "ลบ")).icon(Icon::Trash).destructive());
        });
        ui.button(t("Popover", "ป๊อปโอเวอร์")).popover(ui, 240.0, |ui| {
            ui.strong(t("Anything can be in here", "ใส่อะไรไว้ในนี้ก็ได้"));
            ui.toggle(t("Wrap lines", "ตัดบรรทัด"), &mut s.wrap);
        });
    });
    let r = ui.button(t("Click with the right button", "คลิกขวาที่นี่")).tooltip(ui, t("This is a tooltip", "นี่คือคำอธิบาย"));
    r.context_menu(ui, |ui| {
        ui.add(MenuItem::new(t("Open", "เปิด")).icon(Icon::Folder));
        ui.add(MenuItem::new(t("Rename", "เปลี่ยนชื่อ")).icon(Icon::Pencil));
    });
}

fn questions(ui: &mut Ui, s: &mut State) {
    ui.row(|ui| {
        s.alert |= ui.button(t("Alert", "แจ้งเตือน")).clicked();
        s.modal |= ui.button(t("Dialog", "กล่องโต้ตอบ")).clicked();
        s.sheet |= ui.button(t("Sheet", "แผ่นล่าง")).clicked();
    });
    ui.row(|ui| {
        if ui.add(Button::new(t("Open files", "เปิดไฟล์")).icon(Icon::Folder)).clicked() {
            ui.ctx.choose_files(FileDialog::open_many("open").kind(t("Pictures", "รูปภาพ"), &["png", "bmp"]));
        }
        if ui.add(Button::new(t("Save as", "บันทึกเป็น")).icon(Icon::Save)).clicked() {
            ui.ctx.choose_files(FileDialog::save("save").file_name("letter").kind(t("Text", "ข้อความ"), &["txt"]));
        }
    });
    for name in ["open", "save"] {
        if let Some(files) = ui.ctx.chosen_files(name) {
            s.files = files.iter().map(|f| f.display().to_string()).collect();
        }
    }
    for f in &s.files {
        ui.caption(f.as_str());
    }
    if !s.answer.is_empty() {
        ui.caption(s.answer);
    }
    let buttons = [t("Keep", "เก็บไว้"), t("Delete", "ลบ")];
    let (title, text) = (t("Delete the picture?", "ลบรูปภาพนี้ไหม"), t("It cannot be brought back.", "ลบแล้วเอากลับมาไม่ได้"));
    if let Some(i) = ui.alert(&mut s.alert, title, text, &buttons) {
        s.answer = [t("It was kept", "เก็บไว้แล้ว"), t("It was deleted", "ลบแล้ว")][i];
    }
    let mut close = false;
    ui.modal("rename", &mut s.modal, 340.0, |ui| {
        ui.subheading(t("Rename", "เปลี่ยนชื่อ"));
        ui.text_field(t("Name", "ชื่อ"), &mut s.name);
        ui.row_right(|ui| {
            close |= ui.prominent_button(t("Rename", "เปลี่ยนชื่อ")).clicked();
            close |= ui.button(t("Cancel", "ยกเลิก")).clicked();
        });
    });
    s.modal &= !close;
    ui.sheet("share", &mut s.sheet, vec2(420.0, 220.0), |ui| {
        ui.subheading(t("Share", "แชร์"));
        let to = [(Icon::Mail, t("Mail", "อีเมล")), (Icon::Chat, t("Message", "ข้อความ")), (Icon::Link, t("Copy link", "คัดลอกลิงก์"))];
        for (icon, name) in to {
            ui.add(Button::new(name).icon(icon).plain().width(ui.available_width()));
        }
    });
}

fn floating(ui: &mut Ui, s: &mut State) {
    let wrap = &mut s.wrap;
    Window::new(t("A window", "หน้าต่าง")).position(vec2(260.0, 160.0)).width(280.0).resizable(vec2(200.0, 120.0)).snaps().open(&mut s.window).show(ui, |ui| {
        ui.label(t("Drag me by the title. My edges change the size.", "ลากที่ชื่อหน้าต่างเพื่อย้าย ลากขอบเพื่อปรับขนาด"));
        ui.toggle(t("Wrap lines", "ตัดบรรทัด"), wrap);
    });
    if s.bubble {
        Bubble::new(t("Help", "ช่วยเหลือ"), Icon::Chat).badge(3).show(ui, |ui| {
            ui.strong(t("How can we help?", "มีอะไรให้ช่วยไหม"));
            ui.secondary(t("Drag the bubble along the edge", "ลากฟองไปตามขอบได้"));
        });
    }
    if s.island {
        Island::new(t("Timer", "จับเวลา")).expanded(300.0, 110.0).show(ui, &mut s.island_open, |ui, stage| match stage {
            Stage::Compact => {
                ui.row_centered(|ui| {
                    ui.add(Spinner::new().diameter(14.0));
                    ui.label("04:12");
                });
            }
            Stage::Expanded => {
                ui.row_centered(|ui| {
                    ui.add(Gauge::new("04:12", 0.42).diameter(72.0).tint(Color::ORANGE));
                    ui.icon_button(Icon::Pause);
                    ui.icon_button(icons::CLOSE);
                });
            }
        });
    }
}
