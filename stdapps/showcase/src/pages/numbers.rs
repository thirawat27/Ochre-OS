use alovira::prelude::*;

use super::{Page, Pages, pair};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Numbers and dates", "ตัวเลขและวันที่"),
    about: ("Sliders, wheels, calendars and colors", "แถบเลื่อน วงล้อ ปฏิทิน และสี"),
    icon: Icon::Calendar,
    words: "slider range stepper drag number date time picker wheel color ตัวเลข วันที่ เวลา สี",
    fills: false,
    show,
};

pub struct State {
    level: f32,
    whole: u32,
    price: (u32, u32),
    count: i32,
    dose: f64,
    angle: f32,
    day: Date,
    stay: (Date, Date),
    alarm: Time,
    fruit: usize,
    color: Color,
}

impl Default for State {
    fn default() -> Self {
        let today = Date::today(420);
        Self {
            level: 0.4,
            whole: 3,
            price: (300, 1200),
            count: 2,
            dose: 1.25,
            angle: 45.0,
            day: today,
            stay: (today, today.add_days(3)),
            alarm: Time::default(),
            fruit: 2,
            color: Color::hex(0xd9822b),
        }
    }
}

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.numbers;
    pair(ui, |ui, i| match i {
        0 => {
            ui.section(t("Sliders", "แถบเลื่อน"), |ui| {
                ui.slider(t("Free", "อิสระ"), &mut s.level, 0.0..=1.0);
                ui.add(Slider::new(t("In steps", "ทีละขั้น"), &mut s.whole, 0..=10).step(1).tint(Color::GREEN));
                ui.add(RangeSlider::new(t("Price", "ราคา"), &mut s.price, 0..=2000).step(50));
                ui.caption(format!("฿{} – ฿{}", s.price.0, s.price.1));
            });
        }
        _ => {
            ui.section(t("Exact numbers", "ตัวเลขที่แน่นอน"), |ui| {
                ui.stepper(t("Tickets", "ตั๋ว"), &mut s.count, 0..=9);
                ui.add(NumberField::new(t("Dose", "ปริมาณ"), &mut s.dose).range(0.0..=5.0).step(0.25).decimals(2).suffix("ml"));
                ui.row(|ui| {
                    ui.label(t("Drag it", "ลากเพื่อเปลี่ยน"));
                    ui.add(DragValue::new(t("Angle", "มุม"), &mut s.angle).range(0.0..=360.0).decimals(0).suffix("°"));
                });
            });
        }
    });
    let today = Date::today(420);
    pair(ui, |ui, i| match i {
        0 => {
            ui.section(t("Dates", "วันที่"), |ui| {
                DatePicker::new(t("Due", "กำหนดส่ง"), &mut s.day).today(today).show(ui);
                DateRangePicker::new(t("Stay", "วันเข้าพัก"), &mut s.stay).today(today).show(ui);
                let nights = s.stay.1.days() - s.stay.0.days();
                ui.caption(if crate::is_thai() { format!("{nights} คืน") } else { format!("{nights} nights") });
                TimePicker::new(t("Alarm", "ปลุก"), &mut s.alarm).step(5).show(ui);
            });
        }
        _ => {
            ui.section(t("Wheel", "วงล้อ"), |ui| {
                let fruit = [t("Mango", "มะม่วง"), t("Durian", "ทุเรียน"), t("Papaya", "มะละกอ"), t("Longan", "ลำไย"), t("Rambutan", "เงาะ"), t("Banana", "กล้วย")];
                ui.add(Wheel::new(t("Fruit", "ผลไม้"), &mut s.fruit, &fruit).rows(5).width(200.0).wrap());
            });
        }
    });
    ui.section(t("Color", "สี"), |ui| {
        ui.add(ColorPicker::new(t("Color", "สี"), &mut s.color).inline().alpha().hex_field().width(ui.available_width().min(360.0)));
    });
}
