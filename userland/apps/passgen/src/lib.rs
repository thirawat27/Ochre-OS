//! Password Maker: random passwords from the random numbers of the system, and how strong they are.

mod secret;

use alovira::prelude::*;
use alovira::{Command, Key, icons};

use secret::{alphabet, bits, make};

pub fn log(s: &str) {
    rt::log(&format!("passgen: {s}"));
}

struct Passgen {
    password: String,
    length: i32,
    /// Lower case, upper case, digits, symbols.
    sets: [bool; 4],
    clear: bool,
}

impl Passgen {
    fn set(&self) -> Vec<char> {
        let [a, b, c, d] = self.sets;
        alphabet(a, b, c, d, self.clear)
    }

    fn again(&mut self) {
        let set = self.set();
        self.password = if set.is_empty() { String::new() } else { make(self.length.clamp(8, 64) as usize, &set) };
    }

    fn copy(&self, ui: &mut Ui) {
        if !self.password.is_empty() {
            ui.ctx.command(Command::Copy(self.password.clone()));
            ui.toast(tr("Copied to the clipboard"));
            log("copied a password");
        }
    }

    fn strength(&self, ui: &mut Ui) {
        let b = bits(self.password.chars().count(), self.set().len());
        let t = &ui.ctx.theme;
        let (word, color) = if b < 40.0 {
            ("Weak", t.danger)
        } else if b < 60.0 {
            ("Fair", t.warning)
        } else if b < 80.0 {
            ("Strong", t.success)
        } else {
            ("Very strong", t.success)
        };
        let width = ui.available_width();
        ui.add(Progress::new(tr("Strength"), (b / 128.0).min(1.0)).tint(color).width(width));
        ui.secondary(format!("{} · {b:.0} {}", tr(word), tr("bits")));
    }
}

impl Program for Passgen {
    fn ui(&mut self, ui: &mut Ui) {
        if ui.ctx.take_escape() {
            ui.ctx.command(Command::Close);
        }
        if ui.ctx.input.take_shortcut('c') {
            self.copy(ui);
        }
        if ui.ctx.focus().is_none() && ui.ctx.input.take_key(Key::Enter) {
            self.again();
        }
        let before = (self.length, self.sets, self.clear);
        ui.padded(Insets { left: 16.0, top: 16.0, right: 16.0, bottom: 0.0 }, |ui| {
            Scroll::vertical().id("all").content_width(560.0).insets(0.0, 16.0).show(ui, |ui| {
                ui.spacing = 12.0;
                ui.card(|ui| {
                    if self.password.is_empty() {
                        ui.secondary(tr("Choose at least one kind of character"));
                    } else {
                        // Long ones go on in the next line, so that all of it can be read.
                        let style = TextStyle::new(if self.password.len() > 32 { 19.0 } else { 24.0 }).weight(Weight::Semibold);
                        let size = style.size;
                        let mut lines = vec![String::new()];
                        for c in self.password.chars() {
                            let mut longer = lines[lines.len() - 1].clone();
                            longer.push(c);
                            if ui.layout_text(&longer, &style, None).size.x > ui.available_width() {
                                lines.push(c.to_string());
                            } else {
                                let last = lines.len() - 1;
                                lines[last] = longer;
                            }
                        }
                        ui.spacing = 2.0;
                        for l in lines {
                            let ink = ui.surface.text();
                            ui.text(&l, &TextStyle::new(size).weight(Weight::Semibold), ink);
                        }
                    }
                });
                self.strength(ui);
                ui.row(|ui| {
                    if ui.add(Button::new(tr("Copy")).icon(Icon::Copy).prominent()).tooltip(ui, "Ctrl+C").clicked {
                        self.copy(ui);
                    }
                    if ui.add(Button::new(tr("New password")).icon(icons::REFRESH)).tooltip(ui, "Enter").clicked {
                        self.again();
                    }
                });
                ui.section(tr("Characters"), |ui| {
                    ui.setting(format!("{}: {}", tr("Length"), self.length), |ui| {
                        let width = (ui.available_width() - 8.0).clamp(80.0, 260.0);
                        ui.add(Slider::new(tr("Length"), &mut self.length, 8..=64).width(width));
                    });
                    let names = ["Lower case (a-z)", "Upper case (A-Z)", "Digits (0-9)", "Symbols (!#$…)"];
                    for (name, on) in names.into_iter().zip(&mut self.sets) {
                        ui.setting(tr(name), |ui| ui.add(Toggle::new(tr(name), on).hide_label()));
                    }
                    let name = tr("Leave out look-alikes (0 O 1 l I)");
                    ui.setting(name, |ui| ui.add(Toggle::new(name, &mut self.clear).hide_label()));
                });
            });
        });
        if before != (self.length, self.sets, self.clear) {
            self.again();
            ui.ctx.request_relayout();
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(secret::run(&args));
    }
    let mut p = Passgen { password: String::new(), length: 20, sets: [true; 4], clear: false };
    p.again();
    log("ready");
    App::new("Password Maker").size(560.0, 560.0).run_program(p);
}
