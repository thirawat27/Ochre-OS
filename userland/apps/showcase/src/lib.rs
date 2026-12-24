//! Showcase: everything that Alovira can show, to try out. Each page is a module of its own.

mod pages;

use alovira::prelude::*;
use alovira::{Key, icons, is_thai};

use crate::pages::Pages;

/// One of two languages. The texts here only make sense next to what they describe, so they are
/// not in the word list of the system.
pub fn t(english: &'static str, thai: &'static str) -> &'static str {
    if is_thai() { thai } else { english }
}

/// Below this width the list of pages is a menu.
const NARROW: f32 = 700.0;
const SIDE: f32 = 200.0;

/// How the showcase looks. It starts as the system looks.
struct Look {
    /// `None` follows the system.
    dark: Option<bool>,
    finish: usize,
    accent: Option<Color>,
    roundness: f32,
    speed: f32,
    bounce: f32,
    text: f32,
    contrast: bool,
    glass_tint: f32,
}

impl Look {
    fn of(t: &Theme) -> Self {
        Self {
            dark: None,
            finish: Finish::ALL.iter().position(|f| f.1 == t.regular.finish).unwrap_or(0),
            accent: None,
            roundness: t.roundness,
            speed: t.motion_speed,
            bounce: t.motion_bounce,
            text: t.body_size,
            contrast: t.increase_contrast,
            glass_tint: t.glass_tint,
        }
    }

    fn put_on(&self, base: &Theme) -> Theme {
        Theme {
            dark: self.dark.unwrap_or(base.dark),
            accent: self.accent.unwrap_or(base.accent),
            roundness: self.roundness,
            motion_speed: self.speed,
            motion_bounce: self.bounce,
            body_size: self.text,
            caption_size: self.text - 1.5,
            title_size: self.text + 8.0,
            increase_contrast: self.contrast,
            glass_tint: self.glass_tint,
            ..base.clone()
        }
        .made_of(Finish::ALL[self.finish].1)
    }
}

#[derive(Default)]
struct Showcase {
    page: usize,
    /// The theme of the system, and what the showcase makes of it.
    look: Option<(Theme, Look)>,
    pages: Pages,
    palette: bool,
}

impl Program for Showcase {
    fn system_event(&mut self, ctx: &mut Context, e: &alovira::abi::Event) -> bool {
        if e.kind == alovira::abi::ev::SETTINGS_CHANGED {
            // The window has just put on the new theme of the system.
            self.look = Some((ctx.theme.clone(), Look::of(&ctx.theme)));
        }
        false
    }

    fn header(&mut self, ui: &mut Ui) {
        if ui.ctx.screen().width() < NARROW {
            let page = pages::ALL[self.page];
            MenuButton::new(t(page.title.0, page.title.1)).icon(page.icon).chevron().show(ui, |ui| {
                for (i, p) in pages::ALL.iter().enumerate() {
                    if ui.add(MenuItem::new(t(p.title.0, p.title.1)).icon(p.icon)).clicked() {
                        self.page = i;
                    }
                }
            });
        }
        ui.row_right(|ui| {
            let dark = ui.ctx.theme.dark;
            let icon = if dark { icons::LIGHT_BULB } else { icons::MOON };
            if ui.add(Button::icon_only(icon).clear().small()).tooltip(ui, t("Light or dark", "สว่างหรือมืด")).clicked() {
                if let Some((_, look)) = &mut self.look {
                    look.dark = Some(!dark);
                }
            }
            if ui.add(Button::icon_only(Icon::Search).clear().small()).tooltip(ui, t("Search, Ctrl+K", "ค้นหา Ctrl+K")).clicked() {
                self.palette = true;
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        let (base, look) = self.look.get_or_insert_with(|| (ui.ctx.theme.clone(), Look::of(&ui.ctx.theme)));
        let theme = look.put_on(base);
        if ui.ctx.theme != theme {
            ui.ctx.theme = theme;
            ui.ctx.request_repaint();
        }
        self.keys(ui);
        let page = pages::ALL[self.page];
        let all = ui.area();
        let side = if all.width() < NARROW { 0.0 } else { SIDE };
        if side > 0.0 {
            let id = ui.id().with("side");
            ui.at(id, rect(all.min.x, all.min.y, side, all.height()), |ui| {
                Scroll::vertical().id("pages").show(ui, |ui| {
                    ui.padded(10.0, |ui| {
                        let rows: Vec<_> = pages::ALL.iter().map(|p| (p.icon, t(p.title.0, p.title.1))).collect();
                        ui.nav_list(&mut self.page, &rows);
                    });
                });
            });
        }
        let content = rect(all.min.x + side, all.min.y, all.width() - side, all.height());
        let id = ui.id().with(("page", self.page));
        ui.at(id, content, |ui| {
            if page.fills {
                return ui.padded(16.0, |ui| (page.show)(&mut self.pages, ui)).inner;
            }
            Scroll::vertical().id("content").show(ui, |ui| {
                ui.padded(20.0, |ui| {
                    ui.heading(t(page.title.0, page.title.1));
                    ui.secondary(t(page.about.0, page.about.1));
                    ui.space(6.0);
                    if page.title.0 == "Theme" { self.theme(ui) } else { (page.show)(&mut self.pages, ui) }
                });
            });
        });
        self.search(ui);
    }
}

impl Showcase {
    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx.input.take_shortcut('k') {
            self.palette = !self.palette;
        }
        let last = pages::ALL.len() - 1;
        if ui.ctx.input.take_key(Key::PageDown) {
            self.page = if self.page == last { 0 } else { self.page + 1 };
        }
        if ui.ctx.input.take_key(Key::PageUp) {
            self.page = self.page.checked_sub(1).unwrap_or(last);
        }
    }

    fn search(&mut self, ui: &mut Ui) {
        let items: Vec<_> = pages::ALL.iter().map(|p| PaletteItem::new(t(p.title.0, p.title.1)).icon(p.icon).keywords(p.words)).collect();
        let hint = t("Search pages and widgets", "ค้นหาหน้าหรือวิดเจ็ต");
        if let Some(i) = CommandPalette::new(hint).empty(t("Nothing found", "ไม่พบ")).show(ui, &mut self.palette, &items) {
            self.page = i;
        }
    }

    /// The only page that changes the others.
    fn theme(&mut self, ui: &mut Ui) {
        let Some((base, look)) = &mut self.look else { return };
        ui.section(t("Surface", "พื้นผิว"), |ui| {
            ui.setting(t("Dark", "มืด"), |ui| {
                let mut on = ui.ctx.theme.dark;
                if ui.add(Toggle::new(t("Dark", "มืด"), &mut on).hide_label()).changed() {
                    look.dark = Some(on);
                }
            });
            ui.setting(t("Made of", "ทำจาก"), |ui| {
                let names = [
                    ("Glass", "กระจก"),
                    ("Paper", "กระดาษ"),
                    ("Rubber", "ยาง"),
                    ("Acrylic", "อะคริลิก"),
                    ("Hologram", "โฮโลแกรม"),
                    ("Ceramic", "เซรามิก"),
                    ("Fabric", "ผ้า"),
                ];
                let names = names.map(|n| t(n.0, n.1));
                ui.combo_sized(t("Made of", "ทำจาก"), &mut look.finish, &names, 160.0);
            });
            ui.setting(t("Accent", "สีเน้น"), |ui| {
                let mut c = ui.ctx.theme.accent;
                let choices = alovira::ACCENTS.map(|a| Color::hex(a.1));
                if ui.add(ColorPicker::new(t("Accent", "สีเน้น"), &mut c).palette(&choices)).changed() {
                    look.accent = Some(c);
                }
            });
            ui.setting(t("Tint of glass", "ความทึบของกระจก"), |ui| {
                ui.add(Slider::new(t("Tint of glass", "ความทึบของกระจก"), &mut look.glass_tint, 0.0..=1.0).width(180.0));
            });
        });
        ui.section(t("Shape and text", "รูปทรงและตัวอักษร"), |ui| {
            ui.setting(t("Roundness", "ความมน"), |ui| {
                ui.add(Slider::new(t("Roundness", "ความมน"), &mut look.roundness, 0.0..=1.5).width(180.0));
            });
            ui.setting(t("Text size", "ขนาดตัวอักษร"), |ui| {
                ui.add(Stepper::new(t("Text size", "ขนาดตัวอักษร"), &mut look.text, 11.0..=20.0).step(1.0));
            });
            ui.setting(t("High contrast", "คอนทราสต์สูง"), |ui| {
                ui.add(Toggle::new(t("High contrast", "คอนทราสต์สูง"), &mut look.contrast).hide_label());
            });
        });
        ui.section(t("Motion", "การเคลื่อนไหว"), |ui| {
            ui.setting(t("Speed", "ความเร็ว"), |ui| {
                ui.add(Slider::new(t("Speed", "ความเร็ว"), &mut look.speed, 0.25..=3.0).width(180.0));
            });
            ui.setting(t("Bounce", "ความเด้ง"), |ui| {
                ui.add(Slider::new(t("Bounce", "ความเด้ง"), &mut look.bounce, 0.0..=2.0).width(180.0));
            });
        });
        ui.section(t("Preview", "ตัวอย่าง"), |ui| pages::sample(&mut self.pages, ui));
        if ui.add(Button::new(t("Use the settings of the system", "ใช้ค่าของระบบ")).icon(Icon::Undo)).clicked() {
            *look = Look::of(base);
        }
    }
}

pub fn main() {
    App::new("Showcase").size(980.0, 640.0).run_program(Showcase::default());
}
