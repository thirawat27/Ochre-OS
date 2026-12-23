//! {{title}}, an app for Ochre. How to write one: docs/APPS.md in the source of Ochre.

use alovira::icons;
use alovira::prelude::*;

/// What the app remembers while it runs.
#[derive(Default)]
struct List {
    typed: String,
    things: Vec<(String, bool)>,
}

impl Program for List {
    /// Called for every frame: draws the window and answers to what the user did in it.
    fn ui(&mut self, ui: &mut Ui) {
        ui.padded(20.0, |ui| {
            ui.heading("{{title}}");
            ui.row(|ui| {
                let field = ui.add(TextField::new("Something to remember", &mut self.typed).width(ui.available_width() - 92.0));
                let add = ui.add(Button::new("Add").icon(icons::PLUS).prominent());
                if (add.clicked || field.submitted(ui)) && !self.typed.trim().is_empty() {
                    self.things.push((std::mem::take(&mut self.typed), false));
                }
            });
            for (text, done) in &mut self.things {
                ui.checkbox(text.as_str(), done);
            }
            let left = self.things.iter().filter(|t| !t.1).count();
            ui.caption(format!("{left} left"));
        });
    }
}

fn main() {
    App::new("{{title}}").size(420.0, 360.0).run_program(List::default());
}
