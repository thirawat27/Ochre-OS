//! Focus Timer: blocks of work with short breaks, and a long one after every fourth block.

#[path = "../../charmap/src/table.rs"]
mod table;
mod timer;

use std::time::Duration;

use alovira::prelude::*;
use alovira::{Key, icons};

use table::now;
use timer::{Phase, Timer, mmss};

pub fn log(s: &str) {
    rt::log(&format!("focus: {s}"));
}

struct Focus(Timer);

impl Focus {
    fn tell(&self) {
        log(&format!("{} for {}", self.0.phase.name(), mmss(self.0.total)));
    }

    fn skip(&mut self) {
        self.0.advance(now());
        self.tell();
    }

    fn ring(&self, ui: &mut Ui, room: Rect) {
        let t = &self.0;
        let theme = &ui.ctx.theme;
        let color = match t.phase {
            Phase::Focus => theme.accent,
            Phase::Short => theme.success,
            Phase::Long => theme.info,
        };
        let (ink, faint, track) = (ui.surface.text(), ui.surface.secondary(), ui.surface.fill());
        let d = room.width().min(room.height()).min(420.0) - 8.0;
        let (c, width) = (room.center(), 0.05 * d);
        let left = t.left(now());
        let part = left as f32 / t.total.max(1) as f32;
        let turn = std::f32::consts::TAU;
        ui.painter().arc(c, 0.5 * (d - width), width, 0.0, turn, [track; 2]);
        if part > 0.0 {
            ui.painter().arc(c, 0.5 * (d - width), width, 0.0, part * turn, [color; 2]);
        }
        let at = |dy: f32| Rect::from_center_size(c + vec2(0.0, dy * d), vec2(d, 0.2 * d));
        table::label(ui, at(-0.19), t.phase.name(), (0.062 * d).max(12.0), Weight::Semibold, color, 1.0);
        table::label(ui, at(0.0), &mmss(left), 0.2 * d, Weight::Bold, ink, 1.0);
        table::label(ui, at(0.18), &format!("{} {}", t.finished, tr("blocks done")), (0.048 * d).max(11.0), Weight::Regular, faint, 1.0);
    }

    fn buttons(&mut self, ui: &mut Ui) {
        ui.row_centered(|ui| {
            let (icon, name) = if self.0.is_running() { (Icon::Pause, tr("Pause")) } else { (Icon::Play, tr("Start")) };
            if ui.add(Button::new(name).icon(icon).prominent().id("start")).tooltip(ui, "Space").clicked {
                self.0.toggle(now());
            }
            if ui.add(Button::new(tr("Skip")).icon(icons::SKIP_NEXT)).clicked {
                self.skip();
            }
            if ui.add(Button::new(tr("Reset")).icon(icons::REFRESH)).clicked {
                self.0.reset(now());
                self.tell();
            }
        });
    }

    fn lengths(&mut self, ui: &mut Ui) {
        let before = self.0.minutes;
        ui.section(tr("Length"), |ui| {
            let rows = [("Focus", 5..=60), ("Short break", 1..=30), ("Long break", 5..=45)];
            for ((name, range), m) in rows.into_iter().zip(&mut self.0.minutes) {
                ui.setting(format!("{}: {m} {}", tr(name), tr("min")), |ui| {
                    let width = (ui.available_width() - 8.0).clamp(60.0, 200.0);
                    ui.add(Slider::new(tr(name), m, range).width(width));
                });
            }
        });
        if before != self.0.minutes {
            self.0.lengths_changed(now());
        }
    }
}

impl Program for Focus {
    fn ui(&mut self, ui: &mut Ui) {
        table::leave(ui);
        if ui.ctx.focus().is_none() && ui.ctx.input.take_key(Key::Space) {
            self.0.toggle(now());
        }
        if self.0.is_running() {
            let left = self.0.left(now());
            if left == 0 {
                log(&format!("{} finished", self.0.phase.name()));
                alovira::sound::play("notify");
                self.skip();
            }
            // Once a second, when the digits change.
            let left = self.0.left(now());
            ui.ctx.request_repaint_after(Duration::from_millis((left.saturating_sub(1)) % 1000 + 1));
        }
        let all = ui.area().shrink(table::MARGIN);
        let id = ui.id();
        if all.width() > 1.3 * all.height() && all.width() > 640.0 {
            let side = 360.0;
            let ring = rect(all.min.x, all.min.y, all.width() - side - 24.0, all.height() - 52.0);
            self.ring(ui, ring);
            ui.at(id.with("buttons"), rect(ring.min.x, all.max.y - 44.0, ring.width(), 44.0), |ui| self.buttons(ui));
            ui.at(id.with("lengths"), rect(all.max.x - side, all.min.y, side, all.height()), |ui| self.lengths(ui));
            return;
        }
        ui.at(id.with("all"), all, |ui| {
            Scroll::vertical().id("all").content_width(520.0).show(ui, |ui| {
                ui.spacing = 14.0;
                let height = (all.height() - 290.0).clamp(220.0, 420.0);
                let r = ui.allocate(vec2(ui.available_width(), height));
                self.ring(ui, r);
                self.buttons(ui);
                self.lengths(ui);
            });
        });
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(timer::run(&args));
    }
    let f = Focus(Timer::new());
    f.tell();
    App::new("Focus Timer").size(440.0, 600.0).run_program(f);
}
