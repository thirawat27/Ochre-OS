use alovira::prelude::*;

use super::{Page, Pages};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Layout", "เค้าโครง"),
    about: ("Panes to move, split and put in order", "แผงที่ย้าย แบ่ง และเรียงใหม่ได้"),
    icon: Icon::Layers,
    words: "dock split tabs drag drop reorder swipe list columns แบ่งจอ ลากวาง",
    fills: true,
    show,
};

pub struct State {
    view: usize,
    dock: Dock<Tool>,
    side: f32,
    side_open: bool,
    lower: f32,
    tasks: Vec<String>,
    letters: Vec<(u32, &'static str, &'static str)>,
    left: Vec<&'static str>,
    right: Vec<&'static str>,
}

#[derive(Clone, Copy, Hash)]
enum Tool {
    Files,
    Editor,
    Preview,
    Log,
}

impl Default for State {
    fn default() -> Self {
        let tabs = |t: &[Tool]| Dock::tabs(t.to_vec());
        Self {
            view: 0,
            dock: Dock::beside(0.26, tabs(&[Tool::Files]), Dock::stacked(0.66, tabs(&[Tool::Editor, Tool::Preview]), tabs(&[Tool::Log]))),
            side: 200.0,
            side_open: true,
            lower: 160.0,
            tasks: ["Water the ferns", "Buy paper", "Call home", "Fix the bicycle", "อ่านหนังสือให้จบ"].map(String::from).to_vec(),
            letters: vec![
                (1, "Mali", "Dinner on Friday?"),
                (2, "Library", "Two books are due"),
                (3, "Post office", "A parcel is on its way"),
                (4, "ป้าน้อย", "มะม่วงสุกแล้วนะ"),
            ],
            left: vec!["Bread", "Milk", "Eggs"],
            right: vec!["Rice"],
        }
    }
}

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.layout;
    let views = [t("Dock", "แผงงาน"), t("Split", "แบ่งจอ"), t("Order", "เรียงลำดับ"), t("Swipe", "ปัด"), t("Drag", "ลากวาง")];
    ui.segmented(&mut s.view, &views);
    match s.view {
        0 => dock(ui, s),
        1 => split(ui, s),
        2 => order(ui, s),
        3 => swipe(ui, s),
        _ => drag(ui, s),
    }
}

fn dock(ui: &mut Ui, s: &mut State) {
    ui.caption(t("Drag a tab to the edge of a pane, or the line between two of them", "ลากแท็บไปที่ขอบแผง หรือลากเส้นแบ่งระหว่างแผง"));
    let title = |tool: &Tool| match tool {
        Tool::Files => t("Files", "ไฟล์").into(),
        Tool::Editor => "main.rs".into(),
        Tool::Preview => t("Preview", "ตัวอย่าง").into(),
        Tool::Log => t("Log", "บันทึก").into(),
    };
    DockArea::new("tools").show(ui, &mut s.dock, title, |ui, tool| match tool {
        Tool::Files => {
            for (icon, name) in [(Icon::Folder, "src"), (Icon::Code, "main.rs"), (Icon::Document, "README.md")] {
                ui.add(Button::new(name).icon(icon).plain().small());
            }
        }
        Tool::Editor => ui.markdown("```\nfn main() {\n    App::new(\"Hello\").run(|ui| {\n        ui.label(\"Hello\");\n    });\n}\n```"),
        Tool::Preview => _ = ui.label("Hello"),
        Tool::Log => _ = ui.caption("Compiling hello v0.1.0\nFinished in 0.84s"),
    });
}

fn split(ui: &mut Ui, s: &mut State) {
    ui.toggle(t("Show the side", "แสดงแถบข้าง"), &mut s.side_open);
    let lower = &mut s.lower;
    Split::new("mail", &mut s.side).range(140.0..=320.0).open(&mut s.side_open).show(ui, |ui, pane| match pane {
        Pane::First => {
            ui.padded(12.0, |ui| {
                ui.strong(t("Folders", "โฟลเดอร์"));
                ui.label(t("Inbox", "กล่องเข้า"));
                ui.label(t("Sent", "ส่งแล้ว"));
            });
        }
        Pane::Second => {
            Split::new("letter", lower).stacked().size_of_second().range(80.0..=300.0).show(ui, |ui, pane| {
                ui.padded(12.0, |ui| match pane {
                    Pane::First => _ = ui.label(t("Letters", "จดหมาย")),
                    Pane::Second => _ = ui.secondary(t("The letter itself. Both lines can be dragged.", "เนื้อจดหมาย ลากเส้นแบ่งได้ทั้งสองเส้น")),
                });
            });
        }
    });
}

fn order(ui: &mut Ui, s: &mut State) {
    ui.caption(t("Drag a line to another place", "ลากแต่ละบรรทัดไปวางที่ใหม่"));
    ui.section(t("To do", "สิ่งที่ต้องทำ"), |ui| {
        ui.reorder("tasks", &mut s.tasks, |ui, task| {
            ui.row_centered(|ui| {
                ui.label("⋮⋮");
                ui.label(task.as_str());
            });
        });
    });
}

fn swipe(ui: &mut Ui, s: &mut State) {
    ui.caption(t("Drag a letter to the left", "ลากจดหมายไปทางซ้าย"));
    let mut gone = None;
    ui.list(
        "letters",
        s.letters.iter(),
        |l| l.0,
        |ui, &(key, from, text)| {
            let row = Swipe::new(key).action(Icon::Star, t("Mark", "ติดดาว"), Color::ORANGE).action(Icon::Trash, t("Delete", "ลบ"), Color::RED);
            let done = row.show(ui, |ui| {
                ui.row(|ui| {
                    ui.add(Avatar::new(from));
                    ui.column(ui.available_width(), |ui| {
                        ui.strong(from);
                        ui.secondary(text);
                    });
                });
            });
            match done {
                Some(0) => ui.toast_with(Icon::Star, from),
                Some(_) => gone = Some(key),
                None => {}
            }
        },
    );
    if let Some(key) = gone {
        s.letters.retain(|l| l.0 != key);
    }
    if s.letters.is_empty() && ui.button(t("Bring them back", "เอากลับมา")).clicked() {
        s.letters = State::default().letters;
    }
}

fn drag(ui: &mut Ui, s: &mut State) {
    ui.caption(t("Drag things from one list to the other", "ลากของจากรายการหนึ่งไปอีกรายการ"));
    let names = [t("To buy", "ต้องซื้อ"), t("In the basket", "อยู่ในตะกร้า")];
    let lists = [&mut s.left, &mut s.right];
    let mut moved = None;
    ui.grid(2, 16.0, |ui, i| {
        ui.strong(names[i]);
        let (_, dropped) = ui.drop_zone(("list", i), vec2(ui.available_width(), 200.0), |ui| {
            for thing in lists[i].iter() {
                ui.drag_source(*thing, *thing, |ui| _ = ui.add(Chip::new(*thing).icon(Icon::Tag)));
            }
        });
        if let Some(thing) = dropped {
            moved = Some((thing, i));
        }
    });
    if let Some((thing, to)) = moved {
        let [left, right] = lists;
        left.retain(|x| *x != thing);
        right.retain(|x| *x != thing);
        if to == 0 { left.push(thing) } else { right.push(thing) }
    }
}
