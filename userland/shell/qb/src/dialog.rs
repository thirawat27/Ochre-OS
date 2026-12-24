//! The windows of `ochre.dialog`. Each is a process of its own, so that a program needs a window
//! server only for these. The answer is the exit code, and a text on the output.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::process::{Command, exit};
use std::rc::Rc;

use alovira::prelude::*;
use alovira::{FileDialog, Key, close_window};

pub const OPTION: &str = "--dialog";
/// Characters of a text in such a window.
pub const MOST: usize = 4000;
/// The exit codes: No, or closed without an answer. 0 is Yes or OK.
pub const NO: i32 = 1;
const CLOSED: i32 = 2;
/// There is no desktop.
pub const NO_WINDOW: i32 = 3;

/// Tells the user something in a window, if there is a desktop.
pub fn tell(title: &str, text: &str) {
    // Tests on another system open no windows.
    if !cfg!(target_os = "ochre") {
        return;
    }
    _ = Command::new(crate::own_program()).args([OPTION, "message", title, text]).status();
}

pub fn main(args: &[String]) {
    let word = |i: usize| args.get(i).cloned().unwrap_or_default();
    let (code, answer) = match word(0).as_str() {
        kind @ ("message" | "ask" | "input") => question(kind, &word(1), word(2), word(3)),
        "open" => files(FileDialog::open("file").title(word(1)), &word(2), &word(3)),
        "save" => files(FileDialog::save("file").title(word(1)).file_name(word(2)), "", &word(3)),
        "folder" => files(FileDialog::folder("file").title(word(1)), "", &word(2)),
        _ => exit(NO_WINDOW),
    };
    print!("{answer}");
    _ = std::io::stdout().flush();
    exit(code)
}

fn question(kind: &str, title: &str, text: String, usual: String) -> (i32, String) {
    let has_field = kind == "input";
    let is_message = kind == "message";
    // Only a window that was there can have an answer.
    let code = Rc::new(Cell::new(NO_WINDOW));
    let shown = code.clone();
    let typed = Rc::new(RefCell::new(usual));
    let field_text = typed.clone();
    let lines: usize = text.lines().map(|l| l.chars().count() / 48 + 1).sum();
    let height = (110.0 + 22.0 * lines as f32 + if has_field { 60.0 } else { 0.0 }).clamp(150.0, 460.0);
    let mut is_new = true;
    App::new(title).size(420.0, height).fixed_size().run(move |ui: &mut Ui| {
        if shown.get() == NO_WINDOW {
            shown.set(CLOSED);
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
                    answer = Some(if has_field { CLOSED } else { NO });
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
            answer = Some(CLOSED);
        }
        if let Some(a) = answer {
            shown.set(a);
            close_window("");
        }
    });
    let answer = if code.get() == 0 && has_field { typed.take() } else { String::new() };
    (code.get(), answer)
}

/// Lets the user pick a file. `kinds`: the endings, with spaces between them.
fn files(mut ask: FileDialog, kinds: &str, folder: &str) -> (i32, String) {
    let endings: Vec<String> = kinds.split([' ', ',', ';']).map(|k| k.trim_start_matches(['*', '.']).to_lowercase()).filter(|k| !k.is_empty()).collect();
    if !endings.is_empty() {
        let name = endings.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(", ");
        ask = ask.kind(name, &endings.iter().map(String::as_str).collect::<Vec<_>>());
    }
    ask = ask.starts_in(if folder.is_empty() { "/home" } else { folder });
    let answer = Rc::new(RefCell::new((NO_WINDOW, String::new())));
    let given = answer.clone();
    let mut ask = Some(ask);
    // The window of the system for this belongs to one of the program.
    App::new("BASIC").size(1.0, 1.0).frameless().transparent().run(move |ui: &mut Ui| {
        if let Some(ask) = ask.take() {
            given.borrow_mut().0 = CLOSED;
            ui.ctx.choose_files(ask);
        }
        if let Some(files) = ui.ctx.chosen_files("file") {
            if let Some(f) = files.first() {
                *given.borrow_mut() = (0, f.to_string_lossy().into_owned());
            }
            close_window("");
        }
    });
    answer.take()
}
