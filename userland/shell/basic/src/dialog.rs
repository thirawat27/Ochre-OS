//! The windows of MSGBOX, ASK and INPUTBOX$. Each is a process of its own, so that a script needs a
//! window server only for these. The answer is the exit code, and a text on the output.

use std::cell::Cell;
use std::rc::Rc;

use alovira::prelude::*;
use alovira::{Key, close_window};

pub const OPTION: &str = "--dialog";
/// Characters of a text in such a window.
pub const MOST: usize = 4000;
/// The exit code when there is no desktop.
pub const NO_WINDOW: i32 = 3;

pub fn main(args: &[String]) {
    let [kind, title, text, usual] = args else { std::process::exit(2) };
    let has_field = kind == "text";
    let is_message = kind == "message";
    // Only a window that was there can have an answer.
    let code = Rc::new(Cell::new(NO_WINDOW));
    let shown = code.clone();
    let typed = Rc::new(std::cell::RefCell::new(usual.clone()));
    let field_text = typed.clone();
    let lines: usize = text.lines().map(|l| l.chars().count() / 48 + 1).sum();
    let height = (110.0 + 22.0 * lines as f32 + if has_field { 60.0 } else { 0.0 }).clamp(150.0, 460.0);
    let (text, mut is_new) = (text.clone(), true);
    App::new(title.as_str()).size(420.0, height).fixed_size().run(move |ui: &mut Ui| {
        if shown.get() == NO_WINDOW {
            shown.set(1);
        }
        let mut answer = None;
        let all = ui.area();
        let place = rect(all.min.x + 24.0, all.min.y + 20.0, all.width() - 48.0, all.height() - 96.0);
        ui.at(ui.id().with("text"), place, |ui| {
            ui.scroll(|ui| {
                ui.label(text.as_str());
                if has_field {
                    ui.space(12.0);
                    let r = ui.add(TextField::new("", &mut field_text.borrow_mut()).name(tr("Answer")).width(place.width()).max_length(MOST));
                    if std::mem::take(&mut is_new) {
                        ui.ctx.set_focus(Some(r.id));
                    }
                }
            });
        });
        ui.at(ui.id().with("buttons"), rect(all.min.x + 24.0, all.max.y - 60.0, all.width() - 48.0, 40.0), |ui| {
            ui.row_right(|ui| {
                let (no, yes) = if has_field { ("Cancel", "OK") } else { ("No", "Yes") };
                if !is_message && ui.add(Button::new(tr(no))).clicked {
                    answer = Some(1);
                }
                if ui.add(Button::new(tr(if is_message { "OK" } else { yes })).prominent()).clicked {
                    answer = Some(0);
                }
            });
        });
        // Not for a question: a line that was meant for the terminal would answer it.
        if has_field && ui.ctx.input.take_key(Key::Enter) {
            answer = Some(0);
        }
        if ui.ctx.take_escape() {
            answer = Some(1);
        }
        if let Some(a) = answer {
            shown.set(a);
            close_window("");
        }
    });
    if code.get() == 0 && has_field {
        print!("{}", typed.borrow());
        _ = std::io::Write::flush(&mut std::io::stdout());
    }
    std::process::exit(code.get());
}
