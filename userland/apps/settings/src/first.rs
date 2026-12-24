//! The first start of an installed system (`setup`): language and time, who uses the computer, and how
//! it looks. Init shows it before the desktop as long as `/home/settings.ini` says `setup=1`, which
//! the installer and a reset write.

use abi::config;
use alovira::prelude::*;
use alovira::{Key, files, icons, kit};

use crate::{account, get, row, set, system, wide_row};

const PADDING: f32 = 24.0;
const FOOT: f32 = 64.0;
const LAST: usize = 3;

#[derive(Default)]
struct Setup {
    page: usize,
    name: String,
    password: String,
    again: String,
    wrong: Option<String>,
    /// The field for the password again.
    second: Option<Id>,
    /// Enter was pressed in a field: it goes on as it does elsewhere.
    entered: bool,
    done: bool,
}

/// What is wrong with a new password.
fn refused(password: &str, again: &str) -> Option<&'static str> {
    (password != again).then_some("The two passwords are not the same.")
}

impl Setup {
    fn page(&mut self, ui: &mut Ui) {
        match self.page {
            0 => {
                ui.heading(tr("Welcome to Ochre-OS"));
                ui.secondary(tr("A few questions, then the computer is ready. Everything can be changed later in Settings."));
                ui.section(tr("Language and time"), |ui| {
                    let mut thai = usize::from(get(config::LANGUAGE) == 1);
                    row(ui, tr("Language of the system"), |ui| {
                        if ui.add(Segmented::new(&mut thai, &["English", "ไทย"]).fit()).changed {
                            set("language", thai as i64);
                        }
                    });
                    system::time_zone(ui);
                });
            }
            1 => {
                ui.heading(tr("Who uses this computer?"));
                ui.section(tr("Your name"), |ui| {
                    wide_row(ui, tr("Name that is shown"), 300.0, |ui| {
                        let r = ui.add(TextField::new(tr("Your name"), &mut self.name).max_length(account::MOST_NAME).width(280.0));
                        self.entered |= r.submitted(ui);
                    });
                });
                ui.section(tr("Password"), |ui| {
                    let first = ui.add(TextField::new(tr("New password"), &mut self.password).password().max_length(abi::user::MAX_PASSWORD));
                    let second = ui.add(TextField::new(tr("New password again"), &mut self.again).password().max_length(abi::user::MAX_PASSWORD));
                    self.entered |= first.submitted(ui) || second.submitted(ui);
                    self.second = Some(second.id);
                    ui.caption(tr("It unlocks the screen and is asked for before changes to the system. Leave it empty for no password."));
                });
            }
            2 => {
                ui.heading(tr("How should it look?"));
                ui.section(tr("Colors"), |ui| {
                    let theme = get(config::THEME);
                    let mut dark = (theme & 1) as usize;
                    row(ui, tr("Mode"), |ui| {
                        if ui.add(Segmented::new(&mut dark, &[tr("Light"), tr("Dark")]).fit()).changed {
                            set("theme", theme & !1 | dark as i64);
                        }
                    });
                });
                ui.section(tr("Bar"), |ui| {
                    let mut top = get(config::BAR_TOP) as usize;
                    row(ui, tr("Edge of the screen"), |ui| {
                        if ui.add(Segmented::new(&mut top, &[tr("Below"), tr("Above")]).fit()).changed {
                            set("bar_top", top as i64);
                        }
                    });
                });
            }
            _ => {
                ui.heading(tr("Ochre-OS is ready"));
                Banner::success(tr("Everything is set up")).text(tr("The App Store has more programs, and F1 opens Help.")).show(ui);
            }
        }
        if let Some(why) = &self.wrong {
            Banner::error(tr("That did not work")).icon(icons::WARNING).text(why).show(ui);
        }
    }

    /// Keeps what was typed on this page. Whether the next one may come.
    fn keep(&mut self) -> bool {
        self.wrong = None;
        if self.page != 1 {
            return true;
        }
        if let Some(why) = refused(&self.password, &self.again) {
            self.wrong = Some(tr(why).into());
            self.again.clear();
            return false;
        }
        let name = account::clean(&self.name, account::MOST_NAME);
        if !name.is_empty()
            && let Err(e) = files::replace(account::NAME, name)
        {
            self.wrong = Some(format!("{}: {e}", tr("Cannot keep it")));
            return false;
        }
        if !self.password.is_empty() {
            if let Err(e) = rt::user::change_password("", &self.password) {
                self.wrong = Some(format!("{}: {}", tr("Cannot keep it"), abi::err::name(e)));
                return false;
            }
            crate::undo::done("password", true);
            // It is set now, and is not set again when the user comes back to this page.
            self.password.clear();
            self.again.clear();
        }
        true
    }

    fn next(&mut self, ui: &mut Ui) {
        if !self.keep() {
            ui.ctx.set_focus(self.second);
            return;
        }
        if self.page == LAST {
            rt::settings::store("setup", 0);
            rt::log("setup: done");
            self.done = true;
            ui.ctx.command(alovira::Command::Close);
        } else {
            self.page += 1;
            rt::log(&format!("setup: page {}", self.page + 1));
        }
        ui.ctx.set_focus(None);
        ui.ctx.request_repaint();
    }

    fn foot(&mut self, ui: &mut Ui) {
        let entered = std::mem::take(&mut self.entered);
        let back = self.page > 0 && ui.button(tr("Back")).clicked;
        let label = if self.page == LAST { tr("Start using Ochre-OS") } else { tr("Continue") };
        let next = ui.add(Button::new(label).prominent().min_width(110.0)).clicked;
        if back {
            self.wrong = None;
            self.page -= 1;
            ui.ctx.request_repaint();
        } else if next || entered || ui.ctx.input.take_key(Key::Enter) {
            self.next(ui);
        }
    }
}

impl Program for Setup {
    fn ui(&mut self, ui: &mut Ui) {
        let all = ui.area();
        let width = (all.width() - 2.0 * PADDING).min(kit::PAGE);
        let x = (all.center().x - 0.5 * width).round();
        let id = ui.id();
        let above = rect(all.min.x, all.min.y, all.width(), all.height() - FOOT);
        ui.at(id.with("page"), above, |ui| {
            Scroll::vertical().id(("page", self.page)).show(ui, |ui| {
                let side = x - all.min.x;
                ui.padded(Insets { left: side, top: PADDING, right: side, bottom: PADDING }, |ui| {
                    ui.spacing = 16.0;
                    ui.steps(&[tr("Language"), tr("You"), tr("Look"), tr("Ready")], self.page);
                    self.page(ui);
                });
            });
        });
        ui.at(id.with("foot"), rect(x, all.max.y - FOOT, width, FOOT - 16.0), |ui| ui.row_right(|ui| self.foot(ui)));
    }

    /// There is nothing behind it to go to before the last page.
    fn close_requested(&mut self, _: &mut Context) -> bool {
        self.done
    }
}

pub fn main() {
    // No desktop runs yet: apply what is known here.
    rt::settings::apply_all();
    let screen = rt::win::screen_info();
    let width = (screen.width as i32 - 80).clamp(420, 760);
    let height = (screen.height as i32 - abi::win::BAR_H - abi::win::TITLE_H - 60).clamp(400, 600);
    rt::log("setup: ready");
    App::new("Set up Ochre-OS").size(width as f32, height as f32).run_program(Setup::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_passwords_have_to_be_the_same() {
        assert!(refused("", "").is_none() && refused("a", "a").is_none());
        assert!(refused("a", "").is_some() && refused("a", "A").is_some());
    }

    #[test]
    fn it_only_closes_when_all_is_done() {
        let mut s = Setup { page: 1, password: "a".into(), again: "b".into(), ..Default::default() };
        assert!(!s.keep() && s.wrong.is_some() && !s.done);
    }
}
