use std::cmp::Ordering;

use alovira::prelude::*;

use super::{Page, Pages};
use crate::t;

pub const PAGE: Page = Page {
    title: ("Tables and trees", "ตารางและแผนผัง"),
    about: ("Ten thousand rows, with sorting, editing and folders", "ข้อมูลหนึ่งหมื่นแถว เรียง แก้ไข และเปิดโฟลเดอร์ได้"),
    icon: Icon::Table,
    words: "datagrid table tree list sort edit pagination ตาราง รายการ",
    fills: true,
    show,
};

const ROWS: u32 = 10_000;

struct Part {
    number: u32,
    name: String,
    stock: u32,
    price: f64,
}

pub struct State {
    view: usize,
    parts: Vec<Part>,
    sort: Option<Sort>,
    at: Option<GridCell>,
    file: Option<&'static str>,
    opened: String,
    page: usize,
}

impl Default for State {
    fn default() -> Self {
        const THINGS: [&str; 8] = ["Bolt", "Washer", "Spring", "Bearing", "Gear", "Hinge", "Valve", "Fuse"];
        // Numbers that look random but are the same every time.
        let mix = |n: u32| n.wrapping_mul(2_654_435_761) >> 12;
        let parts = (1..=ROWS)
            .map(|n| Part {
                number: n,
                name: format!("{} M{}", THINGS[mix(n) as usize % 8], 2 + mix(n + 7) % 20),
                stock: mix(n + 99) % 500,
                price: f64::from(mix(n + 1234) % 90_000) / 100.0,
            })
            .collect();
        Self { view: 0, parts, sort: None, at: None, file: None, opened: String::new(), page: 0 }
    }
}

fn show(all: &mut Pages, ui: &mut Ui) {
    let s = &mut all.data;
    ui.segmented(&mut s.view, &[t("Table", "ตาราง"), t("Tree", "แผนผัง"), t("Pages", "แบ่งหน้า")]);
    match s.view {
        0 => table(ui, s),
        1 => tree(ui, s),
        _ => pages(ui, s),
    }
}

fn table(ui: &mut Ui, s: &mut State) {
    ui.caption(t("Double click a name to change it. Arrow keys move, Ctrl+C copies.", "ดับเบิลคลิกชื่อเพื่อแก้ไข ปุ่มลูกศรใช้เลื่อน Ctrl+C ใช้คัดลอก"));
    let columns = [
        Column::new(t("Number", "เลขที่")).width(80.0).at_end().sortable(),
        Column::new(t("Name", "ชื่อ")).fill().sortable().editable(),
        Column::new(t("In stock", "คงเหลือ")).width(150.0).sortable().largest_first(),
        Column::new(t("Price", "ราคา")).width(100.0).at_end().sortable(),
    ];
    let parts = &s.parts;
    let grid = DataGrid::new("parts", &columns).sort(s.sort).selected(&mut s.at).by_cell().keys(|r| parts[r].number);
    let grid = grid.draw(|ui, c| {
        if c.column != 2 {
            return false;
        }
        let n = parts[c.row].stock;
        let color = if n < 50 {
            Color::RED
        } else if n < 150 {
            Color::ORANGE
        } else {
            Color::GREEN
        };
        ui.row_centered(|ui| {
            ui.add(Progress::new("", n as f32 / 500.0).tint(color).width(80.0).height(5.0));
            ui.caption(n.to_string());
        });
        true
    });
    let event = grid.show(ui, parts.len(), |c| {
        let p = &parts[c.row];
        match c.column {
            0 => p.number.to_string().into(),
            1 => p.name.as_str().into(),
            2 => p.stock.to_string().into(),
            _ => format!("{:.2}", p.price).into(),
        }
    });
    match event {
        Some(GridEvent::Sorted(sort)) => {
            s.parts.sort_by(|a, b| {
                let o = match sort.column {
                    0 => a.number.cmp(&b.number),
                    1 => a.name.cmp(&b.name),
                    2 => a.stock.cmp(&b.stock),
                    _ => a.price.total_cmp(&b.price),
                };
                if sort.descending { o.reverse() } else { o }.then(Ordering::Equal)
            });
            s.sort = Some(sort);
        }
        Some(GridEvent::Edited(c, text)) => s.parts[c.row].name = text,
        _ => {}
    }
}

fn tree(ui: &mut Ui, s: &mut State) {
    let opened = Tree::new("files").open().height(ui.available_height() - 40.0).show(ui, &mut s.file, |t| {
        t.branch("src", Icon::Folder, "src", |t| {
            t.branch("src/pages", Icon::Folder, "pages", |t| {
                t.leaf("src/pages/charts.rs", Icon::Code, "charts.rs");
                t.leaf("src/pages/glass.rs", Icon::Code, "glass.rs");
            });
            t.leaf("src/main.rs", Icon::Code, "main.rs");
        });
        t.branch("photos", Icon::Folder, "photos", |t| {
            t.leaf("photos/strata.png", Icon::Photo, "strata.png");
            t.leaf("photos/night.png", Icon::Photo, "night.png");
        });
        t.leaf("notes.md", Icon::Document, "notes.md");
        t.leaf("song.wav", Icon::Music, "song.wav");
    });
    if let Some(path) = opened {
        s.opened = path.into();
    }
    ui.caption(if s.opened.is_empty() {
        t("Double click a file to open it", "ดับเบิลคลิกไฟล์เพื่อเปิด").into()
    } else {
        format!("{} {}", t("Opened", "เปิดแล้ว:"), s.opened)
    });
}

fn pages(ui: &mut Ui, s: &mut State) {
    const EACH: usize = 12;
    let count = s.parts.len().div_ceil(EACH);
    let from = s.page.min(count - 1) * EACH;
    let rows: Vec<[String; 3]> = s.parts[from..].iter().take(EACH).map(|p| [p.number.to_string(), p.name.clone(), format!("{:.2}", p.price)]).collect();
    Scroll::vertical().id("page").height(ui.available_height() - 48.0).show(ui, |ui| {
        ui.table(&[t("Number", "เลขที่"), t("Name", "ชื่อ"), t("Price", "ราคา")], &rows);
    });
    ui.pagination(&mut s.page, count);
}
