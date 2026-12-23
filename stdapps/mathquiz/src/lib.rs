//! Maths Practice: rounds of ten sums in the head.

mod sums;
#[path = "../../chess/src/table.rs"]
mod table;

use alovira::Key;
use alovira::icons;
use alovira::prelude::*;

use sums::{Question, Rng, question};
use table::{Act, Choice, Plate, Tools, Watch, now};

const ROUND: usize = 10;

pub fn log(s: &str) {
    rt::log(&format!("mathquiz: {s}"));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Ready,
    Running,
    Over,
}

struct Quiz {
    kind: usize,
    level: usize,
    mode: Mode,
    rng: Rng,
    now: Question,
    done: usize,
    right: usize,
    typed: String,
    /// The last sum with its answer, and whether that was given.
    told: Option<(String, bool)>,
    watch: Watch,
}

impl Quiz {
    fn new() -> Self {
        let mut rng = Rng(table::seed());
        let now = question(4, 0, &mut rng);
        Self { kind: 4, level: 0, mode: Mode::Ready, rng, now, done: 0, right: 0, typed: String::new(), told: None, watch: Watch::default() }
    }

    fn start(&mut self) {
        self.now = question(self.kind, self.level, &mut self.rng);
        (self.mode, self.done, self.right) = (Mode::Running, 0, 0);
        (self.told, self.watch) = (None, Watch::default());
        self.typed.clear();
        log("round started");
    }

    fn digit(&mut self, d: u8) {
        if self.mode == Mode::Running && self.typed.len() < 7 {
            self.typed.push(char::from(b'0' + d));
        }
    }

    fn submit(&mut self) {
        let Ok(answer) = self.typed.parse::<i64>() else { return };
        let right = answer == self.now.answer();
        self.told = Some((format!("{} {}", self.now.text(), self.now.answer()), right));
        self.right += usize::from(right);
        self.done += 1;
        self.typed.clear();
        if self.done < ROUND {
            self.now = question(self.kind, self.level, &mut self.rng);
            return;
        }
        self.watch.stop(now());
        self.mode = Mode::Over;
        log(&format!("round over: {} of {ROUND} right in {} s", self.right, self.watch.read(now()) / 1000));
        alovira::sound::play("done");
    }

    fn enter(&mut self) {
        if self.mode == Mode::Running { self.submit() } else { self.start() }
    }

    fn figures(&self) -> [(&'static str, String); 3] {
        [
            (tr("Sum"), format!("{}/{ROUND}", (self.done + 1).min(ROUND))),
            (tr("Right"), self.right.to_string()),
            (tr("Time"), table::minutes(self.watch.read(now()))),
        ]
    }
}

impl Program for Quiz {
    fn header(&mut self, ui: &mut Ui) {
        let kinds = [tr("Add"), tr("Subtract"), tr("Times"), tr("Divide"), tr("Mix")];
        let levels = [tr("Easy"), tr("Medium"), tr("Hard")];
        let choices = [Choice { name: tr("Kind"), options: &kinds, chosen: self.kind }, Choice { name: tr("Level"), options: &levels, chosen: self.level }];
        match (Tools { figures: &self.figures(), choices: &choices, ..Tools::default() }).show(ui) {
            Some(Act::Choose(i, k)) => {
                *(if i == 0 { &mut self.kind } else { &mut self.level }) = k;
                // Other sums need a new round.
                if self.mode == Mode::Running {
                    self.start();
                }
            }
            Some(_) => self.start(),
            None => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        table::leave(ui);
        for k in table::keys(ui) {
            match k {
                Key::Enter => self.enter(),
                Key::Backspace => _ = self.typed.pop(),
                Key::Char('n') => self.start(),
                k => {
                    if let Some(d) = table::digit(k) {
                        self.digit(d);
                    }
                }
            }
        }
        if ui.ctx.input.focused && self.mode == Mode::Running {
            self.watch.run(now());
        } else {
            self.watch.stop(now());
        }
        self.watch.tick(ui, now());
        let room = table::room(ui, &self.figures());
        let beside = room.width() > 560.0 && room.width() > 1.2 * room.height();
        let (sum, pad) = if beside {
            let side = (0.4 * room.width()).min(320.0);
            (rect(room.min.x, room.min.y, room.width() - side - 24.0, room.height()), rect(room.max.x - side, room.min.y, side, room.height()))
        } else {
            let top = 0.42 * room.height();
            (rect(room.min.x, room.min.y, room.width(), top), rect(room.min.x, room.min.y + top + 8.0, room.width(), room.height() - top - 8.0))
        };
        let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
        let (paper, edge) = (table::paper(&ui.ctx.theme), ui.surface.separator());
        ui.painter().fill(sum, Corners::Smooth(16.0), paper);
        ui.painter().stroke(sum, Corners::Smooth(16.0), 1.0, edge);
        let text = match self.mode {
            Mode::Running => format!("{} {}", self.now.text(), if self.typed.is_empty() { "?" } else { &self.typed }),
            _ => format!("{}/{ROUND}", self.right),
        };
        let size = (sum.width() / 8.5).min(0.4 * sum.height()).clamp(20.0, 84.0);
        let above = if self.mode == Mode::Ready { tr("Ready?").to_owned() } else { text };
        table::label(ui, sum.translate(vec2(0.0, -0.5 * size)), &above, size, Weight::Bold, ink, 1.0);
        if let Some((text, right)) = &self.told {
            let (color, icon) = if *right { (ui.ctx.theme.success, Icon::Check) } else { (ui.ctx.theme.danger, Icon::Close) };
            let r = Rect::from_center_size(vec2(sum.center().x, sum.center().y + 0.75 * size), vec2(sum.width(), 24.0));
            let l = ui.layout_text(text, &TextStyle::new(17.0).weight(Weight::Semibold), None);
            ui.painter().text_centered(r, &l, faint, 1.0);
            ui.painter().icon(vec2(r.center().x - 0.5 * l.size.x - 16.0, r.center().y), 18.0, icon, color);
        }
        self.pad(ui, pad);
        let plate = match self.mode {
            Mode::Running => return,
            Mode::Ready => Plate { icon: Icon::Play, title: tr("Maths Practice"), text: tr("Ten sums, and the clock runs."), button: tr("Start") },
            Mode::Over => Plate { icon: icons::TROPHY, title: tr("Round over"), text: tr("Press Enter for another round"), button: tr("Start") },
        };
        // Beside the keys it stays below the sum.
        if plate.show(ui, if beside { sum } else { room }) {
            self.start();
        }
    }
}

impl Quiz {
    /// Digits for the mouse.
    fn pad(&mut self, ui: &mut Ui, r: Rect) {
        let gap = 8.0;
        let size = vec2(((r.width() - 2.0 * gap) / 3.0).min(140.0), ((r.height() - 3.0 * gap) / 4.0).min(90.0));
        let from = r.center() - vec2(1.5 * size.x + gap, 2.0 * size.y + 1.5 * gap);
        let (id, ink, on) = (ui.id().with("pad"), ui.surface.text(), self.mode == Mode::Running);
        for (i, key) in ["7", "8", "9", "4", "5", "6", "1", "2", "3", "<", "0", "="].into_iter().enumerate() {
            let at = rect(from.x + (i % 3) as f32 * (size.x + gap), from.y + (i / 3) as f32 * (size.y + gap), size.x, size.y);
            let icon = match key {
                "<" => Some((icons::BACKSPACE, tr("Clear"))),
                "=" => Some((Icon::Check, "Enter")),
                _ => None,
            };
            if table::button(ui, id.with(i), at, icon.map_or(key, |i| i.1), on, key == "=" && !self.typed.is_empty()).clicked {
                match key {
                    "<" => _ = self.typed.pop(),
                    "=" => self.submit(),
                    _ => self.digit(key.as_bytes()[0] - b'0'),
                }
            }
            match icon {
                Some((icon, _)) => ui.painter().icon(at.center(), 22.0, icon, ink),
                None => table::label(ui, at, key, (0.42 * size.y).clamp(15.0, 30.0), Weight::Semibold, ink, 1.0),
            }
        }
    }
}

pub fn main() {
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(sums::run(&args));
    }
    log("ready");
    App::new("Maths Practice").size(720.0, 460.0).run_program(Quiz::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_has_ten_sums() {
        let mut q = Quiz::new();
        q.start();
        q.submit();
        assert_eq!(q.done, 0, "nothing was typed");
        for i in 0..ROUND {
            let a = q.now.answer() + i64::from(i == 3);
            a.to_string().bytes().for_each(|b| q.digit(b - b'0'));
            q.submit();
        }
        assert!(q.mode == Mode::Over && q.right == 9);
    }
}
