//! Characters: the characters of a block, large, with their codes, and to copy.
//!
//! `charmap --info U+0E01` in the Terminal prints a character and whether a font has it.

mod fonts;
mod table;

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Command, Key, icons, kit};

use fonts::{BLOCKS, Fonts, parse_cp};

struct Charmap {
    fonts: Fonts,
    block: usize,
    /// First and last code that is shown.
    range: (u32, u32),
    chosen: Option<char>,
    goto: String,
    /// The chosen character has to come into view.
    reveal: bool,
    columns: u32,
}

impl Charmap {
    fn open(&mut self, block: usize) {
        self.block = block;
        self.range = (BLOCKS[block].1, BLOCKS[block].2);
        (self.chosen, self.reveal) = (None, true);
    }

    /// Goes to the code in the field. Returns whether it is one.
    fn go(&mut self) -> bool {
        let Some(c) = parse_cp(&self.goto) else {
            rt::log(&format!("charmap: refused {:?}", self.goto));
            return false;
        };
        let code = u32::from(c);
        if let Some(b) = BLOCKS.iter().position(|b| (b.1..=b.2).contains(&code)) {
            self.open(b);
        } else {
            // Outside the blocks of the list: its surroundings.
            self.range = (code & !0xff, code | 0xff);
        }
        (self.chosen, self.reveal) = (Some(c), true);
        self.goto.clear();
        true
    }

    fn copy(&self, ui: &mut Ui) {
        if let Some(c) = self.chosen {
            ui.toast(format!("{} U+{:04X}", tr("Copied"), u32::from(c)));
            ui.ctx.command(Command::Copy(c.to_string()));
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if self.chosen.is_some() && ui.ctx.take_escape() {
            self.chosen = None;
        }
        table::leave(ui);
        if ui.ctx.focus().is_some() {
            return;
        }
        if ui.ctx.input.take_shortcut('c') {
            self.copy(ui);
        }
        for k in table::keys(ui) {
            if k == Key::Enter {
                self.copy(ui);
            } else if let Some((dx, dy)) = table::arrow(k) {
                let by = i64::from(dx) + i64::from(dy) * i64::from(self.columns);
                let from = self.chosen.map_or(i64::from(self.range.0) - by, |c| i64::from(u32::from(c)));
                let to = (from + by) as u32;
                if from + by >= i64::from(self.range.0) && to <= self.range.1 {
                    self.chosen = char::from_u32(to).or(self.chosen);
                    self.reveal = true;
                }
            }
        }
    }

    fn grid(&mut self, ui: &mut Ui) {
        ui.spacing = 0.0;
        let width = ui.available_width() - 12.0;
        let columns = ((width / 46.0).floor() as u32).clamp(4, 24);
        self.columns = columns;
        let cell = (width / columns as f32).floor();
        let count = self.range.1 - self.range.0 + 1;
        let area = Scroll::vertical().id("grid");
        if std::mem::take(&mut self.reveal) {
            let row = self.chosen.map_or(0, |c| u32::from(c).saturating_sub(self.range.0) / columns);
            let (top, height) = (row as f32 * cell, ui.available().height());
            let now = area.offset(ui).y;
            if top < now || top + cell > now + height {
                area.scroll_to(ui, vec2(0.0, (top - 0.4 * height).max(0.0)));
            }
        }
        let (paper, ink, accent) = (table::paper(&ui.ctx.theme), ui.surface.text(), ui.ctx.theme.accent);
        area.show_rows(ui, cell, count.div_ceil(columns) as usize, |ui, rows| {
            for row in rows {
                let line = ui.allocate(vec2(width, cell));
                for x in 0..columns {
                    let i = row as u32 * columns + x;
                    let Some(c) = char::from_u32(self.range.0 + i).filter(|_| i < count) else { continue };
                    let r = rect(line.min.x + x as f32 * cell, line.min.y, cell, cell).shrink(2.0);
                    let have = !c.is_control() && self.fonts.have(c);
                    let hit = ui.interact(ui.id().with(c), r, Sense::Click);
                    if hit.clicked {
                        self.chosen = Some(c);
                        ui.ctx.set_focus(None);
                    }
                    if hit.double_clicked {
                        self.copy(ui);
                    }
                    let mut fill = if have { paper } else { paper.alpha(0.35) };
                    if self.chosen == Some(c) || hit.hovered {
                        fill = paper.lerp(accent, if self.chosen == Some(c) { 0.4 } else { 0.12 });
                    }
                    ui.painter().fill(r, Corners::Smooth(8.0), fill);
                    if have {
                        table::label(ui, r, c.encode_utf8(&mut [0; 4]), 0.46 * cell, Weight::Regular, ink, 1.0);
                    }
                }
            }
        });
    }

    /// Goes to a code. In a small window it stands above the characters.
    fn field(&mut self, ui: &mut Ui, width: f32) {
        let field = ui.add(TextField::new("U+0E01", &mut self.goto).name(tr("Go to (U+XXXX):")).search().max_length(12).width(width));
        if ui.ctx.input.take_shortcut('f') || ui.ctx.input.take_shortcut('g') {
            ui.ctx.set_focus(Some(field.id));
        }
        if field.submitted(ui) && !self.go() {
            ui.toast(tr("Not a character code (U+0000 to U+10FFFF, no surrogates)"));
        }
    }

    fn details(&self, ui: &mut Ui) {
        let Some(c) = self.chosen else { return };
        let have = self.fonts.have(c);
        let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
        let r = ui.allocate(vec2(ui.available_width(), 72.0));
        let sign = c.to_string();
        let tile = rect(r.min.x, r.min.y + 4.0, 64.0, 64.0);
        let paper = table::paper(&ui.ctx.theme);
        ui.painter().fill(tile, Corners::Smooth(12.0), paper);
        table::label(ui, tile, if have && !c.is_control() { &sign } else { "?" }, 38.0, Weight::Regular, ink, 1.0);
        let bytes: Vec<String> = sign.bytes().map(|b| format!("{b:02X}")).collect();
        let room = Some((r.width() - 210.0).max(60.0));
        let code = ui.layout_text(&format!("U+{:04X}", u32::from(c)), &TextStyle::new(18.0).weight(Weight::Bold), room);
        let small = ui.ctx.theme.caption().max_lines(1);
        let utf = ui.layout_text(&format!("UTF-8: {}", bytes.join(" ")), &small, room);
        let font = ui.layout_text(tr(if have { "In the system fonts" } else { "No system font has it" }), &small, room);
        ui.painter().text(vec2(r.min.x + 78.0, r.min.y + 6.0), &code, ink);
        ui.painter().text(vec2(r.min.x + 78.0, r.min.y + 32.0), &utf, faint);
        ui.painter().text(vec2(r.min.x + 78.0, r.min.y + 49.0), &font, faint);
        ui.at(ui.id().with("copy"), rect(r.max.x - 116.0, r.min.y + 20.0, 116.0, 34.0), |ui| {
            if ui.add(Button::new(tr("Copy")).icon(Icon::Copy).prominent().width(112.0)).tooltip(ui, "Ctrl+C").clicked {
                self.copy(ui);
            }
        });
    }
}

fn rows() -> Vec<(Icon, &'static str)> {
    BLOCKS.iter().map(|b| (icons::TEXT, tr(b.0))).collect()
}

/// The blocks in the side column, each with one of its characters: a name alone tells little about
/// a writing that one does not know.
fn blocks(ui: &mut Ui, chosen: &mut usize) {
    ui.spacing = 2.0;
    for (i, b) in BLOCKS.iter().enumerate() {
        let (name, on) = (tr(b.0), i == *chosen);
        let id = ui.name(("block", i));
        let r = ui.allocate_response(id, vec2(ui.available_width(), 38.0), Sense::Press);
        ui.focusable(&r);
        if r.hovered {
            ui.ctx.set_cursor(Cursor::Hand);
        }
        let s = ui.surface;
        let fill = if on {
            s.strong_fill()
        } else if r.hovered {
            s.fill().fade(0.7)
        } else {
            Color::TRANSPARENT
        };
        ui.painter().fill(r.rect, Corners::Capsule, fill);
        let accent = ui.ctx.theme.accent.lerp(Color::WHITE, 0.35 * s.darkness);
        let sign = rect(r.rect.min.x + 8.0, r.rect.min.y, 28.0, r.rect.height());
        table::label(ui, sign, b.3.encode_utf8(&mut [0; 4]), 18.0, Weight::Semibold, if on { accent } else { s.secondary() }, 1.0);
        let style = ui.ctx.theme.body().weight(if on { Weight::Semibold } else { Weight::Medium }).max_lines(1);
        let l = ui.layout_text(name, &style, Some(r.rect.width() - 54.0));
        ui.painter().text(vec2(r.rect.min.x + 42.0, r.rect.center().y - 0.5 * l.size.y), &l, s.text());
        ui.focus_ring(id, r.rect.shrink(3.5), Corners::Capsule);
        ui.describe(|| AccessNode::new(id, Role::Tab, r.rect, name).selected(on));
        if r.clicked {
            *chosen = i;
        }
    }
}

impl Program for Charmap {
    fn header(&mut self, ui: &mut Ui) {
        if kit::is_narrow(ui) {
            let mut block = self.block;
            kit::sections_menu(ui, &mut block, &rows());
            if block != self.block {
                self.open(block);
            }
        } else {
            ui.row_right(|ui| self.field(ui, 180.0));
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        let mut block = self.block;
        let side = |ui: &mut Ui| blocks(ui, &mut block);
        kit::beside(
            ui,
            side,
            0.0,
            |_| {},
            |ui| {
                let all = ui.area();
                let id = ui.id();
                let foot = if self.chosen.is_some() { 84.0 } else { 0.0 };
                let mut top = all.min.y + 4.0;
                if kit::is_narrow(ui) {
                    let height = ui.ctx.theme.control_height;
                    ui.at(id.with("field"), rect(all.min.x + 14.0, top, all.width() - 28.0, height), |ui| self.field(ui, all.width() - 28.0));
                    top += height + 8.0;
                }
                ui.at(id.with("grid"), rect(all.min.x + 12.0, top, all.width() - 18.0, all.max.y - top - foot), |ui| self.grid(ui));
                if foot > 0.0 {
                    let line = ui.surface.separator();
                    ui.painter().fill(rect(all.min.x + 14.0, all.max.y - foot, all.width() - 28.0, 1.0), Corners::Sharp, line);
                    ui.at(id.with("details"), rect(all.min.x + 14.0, all.max.y - foot + 4.0, all.width() - 28.0, foot), |ui| self.details(ui));
                }
            },
        );
        if block != self.block {
            self.open(block);
            ui.ctx.request_repaint();
        }
    }
}

/// `--info`: whether a font has a character.
fn info(text: &str) -> i32 {
    let Some(c) = parse_cp(text) else {
        println!("charmap: {text:?} is not a character code");
        rt::log(&format!("charmap: refused {text:?}"));
        return 1;
    };
    let have = Fonts::load().have(c);
    println!("U+{:04X} {} {}", u32::from(c), c, if have { "in the system fonts" } else { "no system font has it" });
    rt::log(&format!("charmap: U+{:04X} {}", u32::from(c), if have { "covered" } else { "not covered" }));
    0
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a == "--info") {
        std::process::exit(info(args.get(1).map_or("", |s| s)));
    }
    let mut c = Charmap { fonts: Fonts::load(), block: 0, range: (0, 0), chosen: None, goto: String::new(), reveal: false, columns: 8 };
    c.open(0);
    App::new("Characters").size(860.0, 560.0).run_program(c);
}
