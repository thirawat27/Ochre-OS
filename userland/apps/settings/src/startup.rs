//! The programs that start with the computer. The Task Manager shows the same list.

use alovira::prelude::*;
use alovira::startup::{Entry, MOST, installed, read, write};
use alovira::{icons, is_thai, program_icon, programs};

#[derive(Default)]
pub struct Page {
    /// Read again whenever the page opens: the Task Manager changes it too.
    list: Option<Vec<Entry>>,
    installed: Vec<(String, String)>,
    adding: bool,
    pub wrong: Option<String>,
}

impl Page {
    /// Something else is shown now.
    pub fn leave(&mut self) {
        self.list = None;
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let old = self.list.get_or_insert_with(read).clone();
        let mut new = old.clone();
        ui.secondary(tr("These programs open by themselves after the computer has started."));
        if new.is_empty() {
            ui.card(|ui| _ = ui.secondary(tr("Nothing starts by itself")));
        } else {
            ui.card(|ui| {
                let mut gone = None;
                for (i, e) in new.iter_mut().enumerate() {
                    let title = programs::title(&e.name, is_thai()).unwrap_or(&e.name).to_owned();
                    ui.keyed(e.name.clone(), |ui| {
                        ui.setting(title.as_str(), |ui| {
                            if let Some(icon) = program_icon(ui.ctx, &e.name, 24.0) {
                                let place = ui.allocate(Vec2::splat(24.0));
                                ui.painter().image(place, 0.0, icon);
                            }
                            ui.add(Toggle::new(title.as_str(), &mut e.on).hide_label());
                            if ui.add(Button::icon_only(icons::TRASH).plain().small()).tooltip(ui, tr("Remove from the list")).clicked {
                                gone = Some(i);
                            }
                        });
                    });
                }
                if let Some(i) = gone {
                    new.remove(i);
                }
            });
        }
        if ui.enabled(new.len() < MOST, |ui| ui.add(Button::new(tr("Add a program")).icon(icons::PLUS)).clicked) {
            self.installed = installed();
            self.installed.retain(|a| new.iter().all(|e| e.name != a.0));
            self.adding = true;
        }
        ui.caption(tr("The Task Manager shows the same list."));
        let items: Vec<PaletteItem> = self.installed.iter().map(|a| PaletteItem::new(a.1.as_str()).icon(icons::PLUS).keywords(a.0.as_str())).collect();
        if let Some(i) = CommandPalette::new(tr("Find a program")).empty(tr("No program found")).show(ui, &mut self.adding, &items) {
            new.push(Entry { name: self.installed[i].0.clone(), on: true });
        }
        if new != old {
            match write(&new) {
                Ok(()) => {
                    rt::println!("settings: {} programs start with the computer", new.iter().filter(|e| e.on).count());
                    self.list = Some(new);
                }
                Err(e) => self.wrong = Some(format!("{}: {e}", tr("Cannot keep the list"))),
            }
            ui.ctx.request_repaint();
        }
    }
}
