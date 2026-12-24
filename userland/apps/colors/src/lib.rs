//! Colour Picker: find a color, copy it as hex, rgb or hsl, see what goes with it and which text
//! can be read on it.

mod color;

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Command, Key, Outline, icons, kit};

use color::{contrast, describe, hsl_to_rgb, luminance, palettes, parse_hex, rgb_to_hsl};

type Rgb = (u8, u8, u8);

pub fn log(s: &str) {
    rt::log(&format!("colors: {s}"));
}

fn paint((r, g, b): Rgb) -> Color {
    Color::hex(u32::from_be_bytes([0, r, g, b]))
}

struct Colors {
    h: f32,
    s: f32,
    l: f32,
    hex: String,
    recent: Vec<Rgb>,
}

impl Colors {
    fn rgb(&self) -> Rgb {
        hsl_to_rgb(self.h, self.s, self.l)
    }

    fn set(&mut self, c: Rgb) {
        let (h, s, l) = rgb_to_hsl(c.0, c.1, c.2);
        // Gray has no hue, so the last one stays.
        if s > 0.0 {
            self.h = h;
        }
        (self.s, self.l) = (s, l);
        self.hex = describe(c.0, c.1, c.2)[0].clone();
    }

    fn remember(&mut self) {
        let c = self.rgb();
        self.recent.retain(|&x| x != c);
        self.recent.insert(0, c);
        self.recent.truncate(10);
    }

    fn copy(&mut self, ui: &mut Ui, i: usize) {
        let (r, g, b) = self.rgb();
        let text = describe(r, g, b)[i].clone();
        log(&format!("copied {text}"));
        ui.toast(format!("{}: {text}", tr("Copied")));
        ui.ctx.command(Command::Copy(text));
        self.remember();
    }

    /// Saturation and lightness at this hue, and the hues below. Returns its height.
    fn area(&mut self, ui: &mut Ui, room: Rect) {
        let id = ui.id();
        let square = rect(room.min.x, room.min.y, room.width(), room.height() - 40.0);
        let bar = rect(room.min.x, room.max.y - 24.0, room.width(), 24.0);
        // In lightness each column goes from white over its color to black.
        const COLUMNS: usize = 48;
        let w = square.width() / COLUMNS as f32;
        let shape = Outline::new(square, Corners::Round(12.0));
        for i in 0..COLUMNS {
            let s = i as f32 / (COLUMNS - 1) as f32;
            let full = paint(hsl_to_rgb(self.h, s, 0.5));
            let x = square.min.x + i as f32 * w;
            // A little wider, so that nothing shines through between them.
            let wide = if i + 1 < COLUMNS { w + 1.0 } else { w };
            // On a whole pixel, or a line shows where the two parts meet.
            let half = (0.5 * square.height()).round();
            ui.painter().inside(shape).fill(rect(x, square.min.y, wide, half), Corners::Sharp, Paint::vertical(Color::WHITE, full));
            ui.painter().inside(shape).fill(rect(x, square.min.y + half, wide, half), Corners::Sharp, Paint::vertical(full, Color::BLACK));
        }
        for i in 0..36 {
            let w = bar.width() / 36.0;
            let at = |i: usize| paint(hsl_to_rgb(i as f32 * 10.0, 1.0, 0.5));
            ui.painter().inside(Outline::new(bar, Corners::Capsule)).fill(
                rect(bar.min.x + i as f32 * w, bar.min.y, if i < 35 { w + 1.0 } else { w }, 24.0),
                Corners::Sharp,
                Paint::horizontal(at(i), at(i + 1)),
            );
        }
        let first = ui.interact(id.with("square"), square, Sense::Drag);
        let second = ui.interact(id.with("hue"), bar, Sense::Drag);
        if let Some(p) = first.pointer.filter(|_| first.held || first.pressed) {
            self.s = ((p.x - square.min.x) / square.width()).clamp(0.0, 1.0);
            self.l = 1.0 - ((p.y - square.min.y) / square.height()).clamp(0.0, 1.0);
        } else if let Some(p) = second.pointer.filter(|_| second.held || second.pressed) {
            self.h = ((p.x - bar.min.x) / bar.width() * 360.0).clamp(0.0, 359.9);
        }
        if first.held || first.pressed || second.held || second.pressed {
            let (r, g, b) = self.rgb();
            self.hex = describe(r, g, b)[0].clone();
        }
        if first.released || second.released {
            self.remember();
        }
        let ring = |ui: &mut Ui, at: Vec2, fill: Color| {
            for (d, c) in [(22.0, Color::BLACK.alpha(0.45)), (20.0, Color::WHITE), (14.0, fill)] {
                ui.painter().fill(Rect::from_center_size(at, Vec2::splat(d)), Corners::Round(0.5 * d), c);
            }
        };
        let now = paint(self.rgb());
        ring(ui, square.min + vec2(self.s * square.width(), (1.0 - self.l) * square.height()), now);
        ring(ui, vec2(bar.min.x + self.h / 360.0 * bar.width(), bar.center().y), paint(hsl_to_rgb(self.h, 1.0, 0.5)));
    }

    /// A row of colors to choose from.
    fn row(&mut self, ui: &mut Ui, key: &str, all: &[Rgb]) {
        let gap = 6.0;
        let w = ((ui.available_width() - gap * (all.len().max(7) - 1) as f32) / all.len().max(7) as f32).min(96.0);
        let r = ui.allocate(vec2(ui.available_width(), 32.0));
        for (i, &c) in all.iter().enumerate() {
            let at = rect(r.min.x + i as f32 * (w + gap), r.min.y, w, 32.0);
            let id = ui.id().with((key, i));
            let hit = ui.interact(id, at, Sense::Click);
            ui.focusable(&hit);
            let edge = ui.surface.separator();
            ui.painter().fill(at, Corners::Smooth(8.0), paint(c));
            ui.painter().stroke(at, Corners::Smooth(8.0), 1.0, edge);
            ui.focus_ring(id, at, Corners::Smooth(8.0));
            if hit.tooltip(ui, &describe(c.0, c.1, c.2)[0]).clicked {
                self.set(c);
            }
        }
    }

    fn values(&mut self, ui: &mut Ui) {
        ui.spacing = 10.0;
        let c = self.rgb();
        let (mut typed, mut copies) = (false, None);
        ui.row(|ui| {
            ui.spacing = 8.0;
            let height = ui.ctx.theme.control_height;
            let r = ui.allocate(Vec2::splat(height));
            let (round, edge) = (ui.ctx.theme.corners(9.0, r.size()), ui.surface.separator());
            ui.painter().fill(r, round, paint(c));
            ui.painter().stroke(r, round, 1.0, edge);
            let width = ui.available_width() - height - 8.0;
            typed = ui.add(TextField::new("#RRGGBB", &mut self.hex).name(tr("Color")).max_length(9).width(width)).changed;
            if ui.add(Button::icon_only(icons::COPY).plain().id(("copy", 0))).tooltip(ui, tr("Copy")).clicked {
                copies = Some(0);
            }
        });
        if typed && let Some(c) = parse_hex(&self.hex) {
            let typed = self.hex.clone();
            self.set(c);
            self.hex = typed;
        }
        for (i, text) in describe(c.0, c.1, c.2).iter().enumerate().skip(1) {
            if value(ui, i, text) {
                copies = Some(i);
            }
        }
        if let Some(i) = copies {
            self.copy(ui, i);
        }
        let y = luminance(c.0, c.1, c.2);
        for (name, ink, other) in [(tr("Black text"), Color::BLACK, 0.0), (tr("White text"), Color::WHITE, 1.0)] {
            let ratio = contrast(y, other);
            let r = ui.allocate(vec2(ui.available_width(), 44.0));
            ui.painter().fill(r, Corners::Smooth(10.0), paint(c));
            let verdict = if ratio >= 4.5 {
                tr("easy to read")
            } else if ratio >= 3.0 {
                tr("only for large text")
            } else {
                tr("hard to read")
            };
            let (strong, small) = (ui.ctx.theme.body().weight(Weight::Semibold), ui.ctx.theme.caption());
            let a = ui.layout_text(&format!("{name} · {ratio:.1} : 1"), &strong, Some(r.width() - 20.0));
            let b = ui.layout_text(verdict, &small, Some(r.width() - 20.0));
            ui.painter().text(r.min + vec2(10.0, 4.0), &a, ink);
            ui.painter().text(vec2(r.min.x + 10.0, r.max.y - b.size.y - 4.0), &b, ink);
        }
    }

    fn rows(&mut self, ui: &mut Ui) {
        ui.spacing = 4.0;
        for (name, all) in palettes(self.h, self.s, self.l) {
            ui.caption(tr(name));
            self.row(ui, name, &all);
            ui.space(6.0);
        }
        if !self.recent.is_empty() {
            ui.caption(tr("Recent colours"));
            let all = self.recent.clone();
            self.row(ui, "recent", &all);
        }
    }
}

/// A way to write the color. A click copies it.
fn value(ui: &mut Ui, i: usize, text: &str) -> bool {
    let id = ui.name(("copy", i));
    let r = ui.allocate_response(id, vec2(ui.available_width(), 40.0), Sense::Click);
    ui.focusable(&r);
    kit::plate(ui, r.rect, 12.0);
    let round = ui.ctx.theme.corners(12.0, r.rect.size());
    let (ink, quiet, hover) = (ui.surface.text(), ui.surface.secondary(), ui.surface.fill());
    if r.hovered {
        ui.ctx.set_cursor(Cursor::Hand);
        ui.painter().fill(r.rect, round, hover.fade(0.7));
    }
    // "rgb(1, 2, 3)" tells its name itself.
    let (name, numbers) = text.split_once('(').map_or(("", text), |t| (t.0, t.1.trim_end_matches(')')));
    let (small, body) = (ui.ctx.theme.caption().weight(Weight::Semibold), ui.ctx.theme.body().max_lines(1));
    let a = ui.layout_text(&name.to_uppercase(), &small, None);
    let b = ui.layout_text(numbers, &body, Some((r.rect.width() - 92.0).max(20.0)));
    let y = r.rect.center().y;
    ui.painter().text(vec2(r.rect.min.x + 12.0, y - 0.5 * a.size.y), &a, quiet);
    ui.painter().text(vec2(r.rect.min.x + 54.0, y - 0.5 * b.size.y), &b, ink);
    ui.painter().icon(vec2(r.rect.max.x - 20.0, y), 16.0, icons::COPY, quiet);
    ui.focus_ring(id, r.rect, round);
    ui.describe(|| AccessNode::new(id, Role::Button, r.rect, text));
    r.tooltip(ui, tr("Copy")).clicked
}

impl Program for Colors {
    fn ui(&mut self, ui: &mut Ui) {
        if ui.ctx.take_escape() {
            ui.ctx.command(Command::Close);
        }
        if ui.ctx.focus().is_none() {
            if ui.ctx.input.take_shortcut('c') {
                self.copy(ui, 0);
            }
            // The arrow keys move in the square, a page is a step in the hues.
            let mut moved = true;
            let step = 0.01;
            match ui.ctx.input.take_keys().first() {
                Some(Key::Left) => self.s = (self.s - step).max(0.0),
                Some(Key::Right) => self.s = (self.s + step).min(1.0),
                Some(Key::Up) => self.l = (self.l + step).min(1.0),
                Some(Key::Down) => self.l = (self.l - step).max(0.0),
                Some(Key::PageUp) => self.h = (self.h + 355.0) % 360.0,
                Some(Key::PageDown) => self.h = (self.h + 5.0) % 360.0,
                Some(Key::Tab) => {
                    moved = false;
                    ui.ctx.input.apply(&alovira::input::Event::Key(Key::Tab), 0.0);
                }
                _ => moved = false,
            }
            if moved {
                let (r, g, b) = self.rgb();
                self.hex = describe(r, g, b)[0].clone();
            }
        }
        let small = kit::is_narrow(ui);
        let foot = if small { 0.0 } else { 16.0 };
        ui.padded(Insets { left: 16.0, top: 16.0, right: 16.0, bottom: foot }, |ui| {
            let all = ui.area();
            if small {
                Scroll::vertical().id("all").insets(0.0, 16.0).show(ui, |ui| {
                    ui.spacing = 14.0;
                    let height = (0.55 * all.height()).clamp(160.0, 320.0);
                    let r = ui.allocate(vec2(ui.available_width(), height));
                    self.area(ui, r);
                    self.values(ui);
                    self.rows(ui);
                });
                return;
            }
            let id = ui.id();
            let side = 250.0;
            let below = 250.0;
            self.area(ui, rect(all.min.x, all.min.y, all.width() - side - 20.0, all.height() - below));
            ui.at(id.with("values"), rect(all.max.x - side, all.min.y, side, all.height()), |ui| self.values(ui));
            ui.at(id.with("rows"), rect(all.min.x, all.max.y - below + 12.0, all.width() - side - 20.0, below - 12.0), |ui| self.rows(ui));
        });
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(color::run(&args));
    }
    let mut c = Colors { h: 210.0, s: 0.7, l: 0.5, hex: String::new(), recent: Vec::new() };
    c.set(hsl_to_rgb(210.0, 0.7, 0.5));
    log("ready");
    App::new("Colour Picker").size(760.0, 600.0).run_program(c);
}
