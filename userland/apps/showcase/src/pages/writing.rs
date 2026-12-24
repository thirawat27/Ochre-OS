use alovira::icons;
use alovira::prelude::*;

use super::{Page, Pages, pair};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Text and forms", "ข้อความและแบบฟอร์ม"),
    about: ("Fields, tags, codes, and text with styles", "ช่องกรอก แท็ก รหัส และข้อความที่มีรูปแบบ"),
    icon: icons::PENCIL,
    words: "textfield password search autocomplete tag code markdown rich styled ข้อความ ฟอร์ม",
    fills: false,
    show,
};

pub struct State {
    name: String,
    mail: String,
    secret: String,
    city: String,
    find: String,
    code: String,
    tags: Vec<String>,
    note: StyledText,
    long: String,
}

impl Default for State {
    fn default() -> Self {
        let mut note = StyledText::new("Water the ferns before Friday. รดน้ำต้นไม้ก่อนวันศุกร์");
        note.toggle(10..15, Mark::BOLD);
        Self {
            name: String::new(),
            mail: String::new(),
            secret: String::new(),
            city: String::new(),
            find: String::new(),
            code: String::new(),
            tags: vec!["ochre".into(), "alovira".into()],
            note,
            long: String::new(),
        }
    }
}

const CITIES: [&str; 8] = ["Bangkok", "Chiang Mai", "Chiang Rai", "Khon Kaen", "Nakhon Ratchasima", "Phuket", "Songkhla", "Udon Thani"];

const MARKDOWN: &str = "### Markdown\n\nText with **bold**, *italic* and `code`, and lists:\n\n- [x] made with Alovira\n- [ ] read to the end\n\n| Widget | Lines |\n|---|---:|\n| Button | 1 |\n| Table | 12 |\n\n> ข้อความภาษาไทยก็ตัดคำได้ถูกต้อง\n";

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.writing;
    pair(ui, |ui, i| match i {
        0 => _ = ui.section(t("An account", "บัญชี"), |ui| account(ui, s)),
        _ => _ = ui.section(t("Helpful fields", "ช่องที่ช่วยกรอก"), |ui| helpful(ui, s)),
    });
    ui.section(t("Styles while you write", "จัดรูปแบบขณะพิมพ์"), |ui| {
        ui.add(TextField::styled(t("Note", "บันทึก"), &mut s.note).rows(4));
    });
    pair(ui, |ui, i| match i {
        0 => {
            ui.section(t("Several lines", "หลายบรรทัด"), |ui| {
                ui.add(TextField::new(t("Tell a story", "เล่าเรื่อง"), &mut s.long).rows(5).max_length(400));
                let n = s.long.chars().count();
                ui.caption(format!("{n} / 400"));
            });
        }
        _ => {
            ui.section(t("Text with parts", "ข้อความหลายแบบ"), |ui| {
                ui.heading(t("Heading", "หัวเรื่อง"));
                ui.subheading(t("Subheading", "หัวเรื่องย่อย"));
                ui.strong(t("Strong", "ตัวหนา"));
                ui.label(t("Body", "เนื้อความ"));
                ui.secondary(t("Secondary", "ข้อความรอง"));
                ui.caption(t("Caption", "คำบรรยาย"));
                let text = RichText::new(t("Press ", "กด ")).code("Ctrl+K").push(t(" to find ", " เพื่อค้นหา ")).bold(t("everything", "ทุกอย่าง"));
                ui.add(text.marked(t(" at once", " ในทันที"), Mark::color(Color::GREEN)));
            });
        }
    });
    ui.section("Markdown", |ui| ui.markdown(MARKDOWN));
}

fn account(ui: &mut Ui, s: &mut State) {
    ui.add(TextField::new(t("Name", "ชื่อ"), &mut s.name).icon(Icon::User).width(ui.available_width()));
    let wrong = !s.mail.is_empty() && !s.mail.contains('@');
    let mut mail = TextField::new(t("E-mail", "อีเมล"), &mut s.mail).icon(Icon::Mail).width(ui.available_width());
    if wrong {
        mail = mail.error(t("An address has an @ in it", "ที่อยู่อีเมลต้องมี @"));
    }
    ui.add(mail);
    ui.add(TextField::new(t("Password", "รหัสผ่าน"), &mut s.secret).password().icon(Icon::Lock).width(ui.available_width()));
    let strength = (s.secret.chars().count() as f32 / 12.0).min(1.0);
    let color = if strength < 0.5 {
        Color::RED
    } else if strength < 1.0 {
        Color::ORANGE
    } else {
        Color::GREEN
    };
    ui.add(Progress::new(t("Strength", "ความปลอดภัย"), strength).tint(color).height(4.0));
    let ready = !s.name.is_empty() && !wrong && !s.mail.is_empty() && strength >= 0.5;
    ui.enabled(ready, |ui| {
        if ui.prominent_button(t("Create account", "สร้างบัญชี")).clicked() {
            ui.toast_with(Icon::Check, t("It would be there now", "ถ้าเป็นของจริงก็สร้างเสร็จแล้ว"));
        }
    });
}

fn helpful(ui: &mut Ui, s: &mut State) {
    ui.search_field(t("Search", "ค้นหา"), &mut s.find);
    ui.add(Autocomplete::new(t("City", "เมือง"), &mut s.city, &CITIES).icon(Icon::Pin));
    ui.add(TagField::new(t("Add a tag", "เพิ่มแท็ก"), &mut s.tags).most(8));
    ui.caption(t("Code from the message", "รหัสจากข้อความ"));
    ui.add(CodeField::new(t("Code from the message", "รหัสจากข้อความ"), &mut s.code, 6).size(36.0));
    if s.code.len() == 6 {
        ui.add(Badge::new(t("Complete", "ครบแล้ว")).tint(Color::GREEN).icon(Icon::Check));
    }
}
