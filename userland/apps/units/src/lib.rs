//! Unit Converter: a value in one unit, and what that is in all others of its kind.

mod table;

use alovira::prelude::*;
use alovira::{Command, Key, icons};

use table::{KINDS, convert, parse_value, read_pairs, search, show, write_pairs};

const FAVORITES: &str = "/home/.units";

pub fn log(s: &str) {
    rt::log(&format!("units: {s}"));
}

struct Units {
    value: String,
    /// The field of the value, once it was shown.
    field: Option<Id>,
    kind: usize,
    from: usize,
    to: usize,
    words: String,
    favorites: Vec<(usize, usize, usize)>,
}

impl Units {
    fn choose(&mut self, kind: usize, unit: usize) {
        (self.kind, self.from) = (kind, unit);
        if self.to == unit || self.to >= KINDS[kind].units.len() {
            self.to = usize::from(unit == 0);
        }
    }

    fn result(&self, to: usize) -> Result<String, String> {
        convert(parse_value(&self.value)?, self.kind, self.from, to).map(show)
    }

    fn copy(&self, ui: &mut Ui, to: usize) {
        if let Ok(r) = self.result(to) {
            ui.toast(format!("{}: {r}", tr("Copied")));
            ui.ctx.command(Command::Copy(r));
        }
    }

    fn star(&mut self) {
        let pair = (self.kind, self.from, self.to);
        if self.favorites.contains(&pair) {
            self.favorites.retain(|p| *p != pair);
        } else {
            self.favorites.push(pair);
        }
        _ = std::fs::write(FAVORITES, write_pairs(&self.favorites));
    }
}

/// A line of a list: symbol, name, and something at the right. Returns whether it was clicked.
fn line(ui: &mut Ui, key: (usize, usize), sym: &str, name: &str, right: &str, chosen: bool) -> Response {
    let r = ui.allocate(vec2(ui.available_width(), 36.0));
    let id = ui.id().with(key);
    let hit = ui.interact(id, r, Sense::Click);
    ui.focusable(&hit);
    let (ink, faint, fill, accent) = (ui.surface.text(), ui.surface.secondary(), ui.surface.fill(), ui.ctx.theme.accent);
    if chosen || hit.hovered {
        ui.painter().fill(r, Corners::Smooth(9.0), if chosen { accent.alpha(0.2) } else { fill });
    }
    ui.focus_ring(id, r, Corners::Smooth(9.0));
    let (body, strong) = (ui.ctx.theme.body().max_lines(1), ui.ctx.theme.body().max_lines(1).weight(Weight::Semibold));
    let right = ui.layout_text(right, &strong, Some(0.5 * r.width()));
    let sym = ui.layout_text(sym, &strong, Some(64.0));
    let name = ui.layout_text(name, &body, Some((r.width() - right.size.x - 100.0).max(20.0)));
    let y = r.min.y + 0.5 * (36.0 - sym.size.y);
    ui.painter().text(vec2(r.min.x + 10.0, y), &sym, ink);
    ui.painter().text(vec2(r.min.x + 74.0, y), &name, faint);
    ui.painter().text(vec2(r.max.x - 10.0 - right.size.x, y), &right, ink);
    hit
}

impl Program for Units {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            let width = (ui.available_width() - 8.0).clamp(90.0, 230.0);
            let field = ui.add(TextField::new(tr("Search units"), &mut self.words).search().width(width));
            if ui.ctx.input.take_shortcut('f') {
                ui.ctx.set_focus(Some(field.id));
            }
            if field.submitted(ui)
                && let Some(&(k, i)) = search(&self.words, tr).first().filter(|_| !self.words.trim().is_empty())
            {
                self.choose(k, i);
                self.words.clear();
                ui.ctx.set_focus(None);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if ui.ctx.take_escape() {
            if self.words.is_empty() {
                ui.ctx.command(Command::Close);
            }
            self.words.clear();
        }
        ui.padded(Insets { left: 16.0, top: 6.0, right: 16.0, bottom: 0.0 }, |ui| {
            if self.words.trim().is_empty() {
                Scroll::vertical().id("convert").content_width(640.0).insets(10.0, 16.0).show(ui, |ui| self.convert(ui));
            } else {
                Scroll::vertical().id("found").content_width(640.0).insets(10.0, 16.0).show(ui, |ui| self.found(ui));
            }
        });
    }
}

impl Units {
    fn found(&mut self, ui: &mut Ui) {
        let found = search(&self.words, tr);
        if found.is_empty() {
            ui.secondary(tr("No unit has this name."));
        }
        ui.spacing = 2.0;
        for (k, i) in found {
            let u = &KINDS[k].units[i];
            if line(ui, (k, i), u.sym, tr(u.name), tr(KINDS[k].name), false).clicked {
                self.choose(k, i);
                self.words.clear();
            }
        }
    }

    fn convert(&mut self, ui: &mut Ui) {
        ui.spacing = 12.0;
        if !self.favorites.is_empty() {
            let all = self.favorites.clone();
            ui.flow(all.len(), |ui, i| {
                let (k, a, b) = all[i];
                let units = KINDS[k].units;
                let mut on = (k, a, b) == (self.kind, self.from, self.to);
                if ui.chip(format!("{} → {}", units[a].sym, units[b].sym), &mut on).clicked {
                    (self.kind, self.from, self.to) = (k, a, b);
                }
            });
        }
        let units = KINDS[self.kind].units;
        let names: Vec<String> = units.iter().map(|u| format!("{} · {}", u.sym, tr(u.name))).collect();
        // Two columns with the button to swap between them.
        let height = ui.ctx.theme.control_height;
        let (width, gap) = (ui.available_width(), height + 20.0);
        let half = 0.5 * (width - gap);
        let first = ui.allocate(vec2(width, height));
        let second = ui.allocate(vec2(width, height));
        let id = ui.id();
        let place = |row: Rect, right: bool| rect(if right { row.max.x - half } else { row.min.x }, row.min.y, half, height);
        let kinds = KINDS.each_ref().map(|k| tr(k.name));
        let mut kind = self.kind;
        if ui.at(id.with("kind"), place(first, false), |ui| ui.combo_sized(tr("Kind"), &mut kind, &kinds, half)).inner {
            (self.kind, self.from, self.to) = (kind, 0, 1);
            // The lists of the old kind are not right any more.
            return ui.ctx.request_relayout();
        }
        let typed = ui.ctx.input.text.chars().any(|c| !c.is_control() && c != ' ');
        if ui.ctx.focus().is_none() && ui.ctx.has_keyboard() && typed && self.field.is_some() {
            // Typing begins a new value without a click. The field takes the letters below.
            self.value.clear();
            ui.ctx.set_focus(self.field);
        }
        let suffix = units[self.from].sym;
        let field = TextField::new(tr("Value"), &mut self.value).name(tr("Value")).max_length(40).suffix(suffix).width(half);
        let value = ui.at(id.with("value"), place(first, true), |ui| ui.add(field)).inner;
        self.field = Some(value.id);
        if value.submitted(ui) || (ui.ctx.focus().is_none() && ui.ctx.input.take_key(Key::Enter)) {
            self.copy(ui, self.to);
        }
        ui.at(id.with("from"), place(second, false), |ui| ui.combo_sized(tr("From"), &mut self.from, &names, half));
        ui.at(id.with("to"), place(second, true), |ui| ui.combo_sized(tr("To"), &mut self.to, &names, half));
        let middle = rect(second.min.x + half + 10.0, second.min.y, height, height);
        if ui.at(id.with("swap"), middle, |ui| ui.add(Button::icon_only(icons::SWAP).clear()).tooltip(ui, tr("Swap")).clicked).inner {
            std::mem::swap(&mut self.from, &mut self.to);
        }
        let result = self.result(self.to);
        let good = result.is_ok();
        ui.card(|ui| {
            match result {
                Ok(r) => {
                    let text = format!("{r} {}", units[self.to].sym);
                    // As large as it fits.
                    let mut size = 34.0;
                    let room = ui.available_width();
                    while size > 15.0 && ui.layout_text(&text, &TextStyle::new(size).weight(Weight::Bold), None).size.x > room {
                        size -= 1.0;
                    }
                    let ink = ui.surface.text();
                    ui.text(text.as_str(), &TextStyle::new(size).weight(Weight::Bold), ink);
                }
                Err(e) => {
                    // No value yet is no fault.
                    let none = self.value.trim().is_empty();
                    let ink = if none { ui.surface.secondary() } else { ui.ctx.theme.danger };
                    let r = ui.allocate(vec2(ui.available_width(), 44.0));
                    let l = ui.layout_text(if none { "–" } else { tr(&e) }, &TextStyle::new(17.0), Some(r.width()));
                    ui.painter().text(vec2(r.min.x, r.min.y + 8.0), &l, ink);
                }
            }
            let starred = self.favorites.contains(&(self.kind, self.from, self.to));
            ui.row(|ui| {
                if ui.enabled(good, |ui| ui.add(Button::new(tr("Copy")).icon(Icon::Copy)).tooltip(ui, "Enter").clicked) {
                    self.copy(ui, self.to);
                }
                let (icon, name) = if starred { (icons::STAR, tr("Remove from favorites")) } else { (icons::STAR_LINE, tr("Add to favorites")) };
                if ui.add(Button::icon_only(icon).clear()).tooltip(ui, name).clicked {
                    self.star();
                }
            });
        });
        ui.spacing = 2.0;
        for (i, u) in units.iter().enumerate() {
            let r = self.result(i).unwrap_or_else(|_| "–".into());
            let hit = line(ui, (self.kind, i), u.sym, tr(u.name), &r, i == self.to);
            if hit.double_clicked {
                self.copy(ui, i);
            } else if hit.clicked {
                self.to = i;
            }
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(table::run(&args));
    }
    let favorites = read_pairs(&std::fs::read_to_string(FAVORITES).unwrap_or_default());
    let units = Units { value: "1".into(), field: None, kind: 0, from: 0, to: 1, words: String::new(), favorites };
    App::new("Unit Converter").size(640.0, 620.0).run_program(units);
}
