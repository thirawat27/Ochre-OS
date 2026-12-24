//! Typing Practice: type the line that is shown, and see how fast and how accurate that was.

mod lesson;
#[path = "../../../games/chess/src/table.rs"]
mod table;

use std::time::Duration;

use alovira::prelude::*;
use alovira::{Key, TextLayout, icons, is_thai, kit};

use lesson::{EN, Lesson, TH, score};
use table::now;

pub fn log(s: &str) {
    rt::log(&format!("typing: {s}"));
}

struct Typing {
    thai: usize,
    lesson: Lesson,
    best: u32,
}

impl Typing {
    fn open(&mut self, index: usize) {
        self.lesson = Lesson::new(if self.thai == 1 { &TH } else { &EN }, index);
    }

    fn keys(&mut self, ui: &mut Ui) {
        table::leave(ui);
        if !ui.ctx.has_keyboard() {
            return;
        }
        for k in table::keys(ui) {
            match k {
                Key::Backspace if self.lesson.done_ms.is_none() => _ = self.lesson.typed.pop(),
                Key::Enter if self.lesson.done_ms.is_some() => self.open(self.lesson.index + 1),
                _ => {}
            }
        }
        // While a button has the focus, Space belongs to it.
        if ui.ctx.focus().is_some() {
            return;
        }
        for c in std::mem::take(&mut ui.ctx.input.text).chars() {
            if self.lesson.press(c, now()) {
                let l = &self.lesson;
                let (speed, right) = score(&l.target, &l.typed, l.errors, l.elapsed());
                self.best = self.best.max(speed);
                log(&format!("line done: {speed} words per minute, {right}% accurate"));
            }
        }
    }

    /// The line, letter by letter: green what is right, red what is not, a mark where it goes on.
    fn line(&self, ui: &mut Ui, r: Rect) {
        let size = (r.width() / 24.0).clamp(20.0, 34.0);
        let style = TextStyle::new(size).weight(Weight::Medium);
        let (paper, edge, faint) = (table::paper(&ui.ctx.theme), ui.surface.separator(), ui.surface.secondary());
        let (accent, danger, success) = (ui.ctx.theme.accent, ui.ctx.theme.danger, ui.ctx.theme.success);
        let done = if ui.ctx.theme.dark { success } else { success.lerp(Color::BLACK, 0.35) };
        ui.painter().fill(r, Corners::Smooth(16.0), paper);
        ui.painter().stroke(r, Corners::Smooth(16.0), 1.0, edge);
        let l = &self.lesson;
        let room = r.width() - 40.0;
        // Rows break after a space if there is one.
        let mut rows: Vec<Vec<(std::ops::Range<usize>, std::sync::Arc<TextLayout>, f32)>> = vec![Vec::new()];
        let mut x = 0.0;
        for c in l.clusters() {
            let text: String = l.target[c.clone()].iter().collect();
            let layout = ui.layout_text(&text, &style, None);
            // A space at the end of a text has no width of its own.
            let w = if text == " " { 0.3 * size } else { layout.size.x };
            if x + w > room && x > 0.0 {
                let row = rows.last_mut().expect("there is always a row");
                let space = row.iter().rposition(|p| l.target[p.0.start] == ' ').map_or(row.len(), |i| i + 1);
                let rest = row.split_off(space);
                x = rest.iter().map(|p| p.2).sum();
                rows.push(rest);
            }
            x += w;
            rows.last_mut().expect("there is always a row").push((c, layout, w));
        }
        let height = 1.75 * size;
        let mut y = r.center().y - 0.5 * height * rows.len() as f32;
        for row in &rows {
            let mut x = r.center().x - 0.5 * row.iter().map(|p| p.2).sum::<f32>();
            for (c, layout, w) in row {
                let wrong = c.clone().any(|k| l.typed.get(k).is_some_and(|t| *t != l.target[k]));
                let color = if wrong {
                    danger
                } else if l.typed.len() >= c.end {
                    done
                } else {
                    faint
                };
                let under = rect(x, y + 1.42 * size, w.max(6.0), 3.0);
                if wrong {
                    ui.painter().fill(rect(x, y, *w, 1.4 * size), Corners::Round(4.0), danger.alpha(0.18));
                }
                ui.painter().text(vec2(x, y), layout, color);
                if c.contains(&l.typed.len()) && l.done_ms.is_none() {
                    ui.painter().fill(under, Corners::Round(1.5), accent);
                }
                x += w;
            }
            y += height;
        }
    }
}

impl Program for Typing {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            let mut thai = self.thai;
            ui.add(Segmented::new(&mut thai, if kit::is_narrow(ui) { &["EN", "TH"] } else { &["English", "ไทย"] }).fit());
            if ui.add(Button::icon_only(icons::SKIP_NEXT).clear().small()).tooltip(ui, tr("Next line")).clicked {
                self.open(self.lesson.index + 1);
            }
            if thai != self.thai {
                self.thai = thai;
                self.open(0);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        let l = &self.lesson;
        if l.first_ms.is_some() && l.done_ms.is_none() {
            ui.ctx.request_repaint_after(Duration::from_millis(500));
        }
        let all = ui.area().shrink(table::MARGIN);
        let figures = 84.0;
        self.line(ui, rect(all.min.x, all.min.y, all.width(), all.height() - figures - 34.0));
        let (speed, right) = score(&l.target, &l.typed, l.errors, l.elapsed());
        let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
        let third = all.width() / 3.0;
        let top = all.max.y - figures - 22.0;
        for (i, (name, value)) in
            [(tr("Words per minute"), speed.to_string()), (tr("Accuracy"), format!("{right}%")), (tr("Best"), self.best.to_string())].into_iter().enumerate()
        {
            let x = all.min.x + i as f32 * third;
            let small = ui.ctx.theme.caption().max_lines(1);
            let n = ui.layout_text(name, &small, Some(third - 8.0));
            ui.painter().text(vec2(x + 4.0, top), &n, faint);
            let v = ui.layout_text(&value, &TextStyle::new(34.0).weight(Weight::Bold), None);
            ui.painter().text(vec2(x + 4.0, top + 18.0), &v, ink);
        }
        let hint = tr(if l.done_ms.is_some() { "Well done! Press Enter for the next line." } else { "Type the line above. Backspace corrects." });
        let h = ui.layout_text(hint, &ui.ctx.theme.body().max_lines(1), Some(all.width()));
        ui.painter().text(vec2(all.min.x + 4.0, all.max.y - h.size.y), &h, faint);
    }
}

pub fn main() {
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(lesson::run(&args));
    }
    let mut t = Typing { thai: usize::from(is_thai()), lesson: Lesson::new(&EN, 0), best: 0 };
    t.open(0);
    log("ready");
    App::new("Typing Practice").size(760.0, 400.0).run_program(t);
}
