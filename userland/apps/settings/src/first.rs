//! The first start of an installed system (`setup`): language and time, who uses the computer, and how
//! it looks. Init shows it before the desktop as long as `/home/settings.ini` says `setup=1`, which
//! the installer and a reset write.

use abi::config;
use alovira::prelude::*;
use alovira::wizard::{self, Tile};
use alovira::{Key, files, icons};

use crate::{account, get, set, system};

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

/// A word in its own letters.
fn greeting(ui: &mut Ui, r: Rect, word: &str) {
    let ground = ui.ctx.theme.accent.alpha(0.12);
    let corners = ui.ctx.theme.corners(10.0, r.size());
    let word = ui.layout_text(word, &TextStyle::new(34.0).weight(Weight::Bold), None);
    let ink = ui.surface.text();
    let mut p = ui.painter();
    p.fill(r, corners, ground);
    p.text_centered(r, &word, ink, 1.0);
}

/// A small picture of the desktop: the ground, a window and the bar.
fn desktop(ui: &mut Ui, r: Rect, dark: bool, top: bool) {
    let accent = ui.ctx.theme.accent;
    let corners = ui.ctx.theme.corners(10.0, r.size());
    let (ground, window, line, bar) = if dark {
        (Color::hex(0x3a2217), Color::hex(0x1d1c1b), Color::WHITE.alpha(0.2), Color::hex(0x120e0c))
    } else {
        (Color::hex(0xe9b36c), Color::hex(0xffffff), Color::BLACK.alpha(0.13), Color::hex(0xf6efe7))
    };
    let mut p = ui.painter();
    p.fill(r, corners, ground);
    let height = 13.0;
    let y = if top { r.min.y + 5.0 } else { r.max.y - height - 5.0 };
    p.fill(rect(r.min.x + 5.0, y, r.width() - 10.0, height), Corners::Round(5.0), bar);
    for i in 0..4 {
        let ink = if i == 0 { accent } else { line };
        p.fill(rect(r.min.x + 10.0 + 11.0 * i as f32, y + 3.0, 7.0, 7.0), Corners::Round(2.0), ink);
    }
    let (w, h) = ((0.5 * r.width()).min(150.0), r.height() - 42.0);
    let w = rect((r.center().x - 0.5 * w).round(), r.min.y + if top { 28.0 } else { 12.0 }, w, h);
    p.fill(w, Corners::Round(6.0), window);
    p.fill(rect(w.min.x + 9.0, w.min.y + 9.0, 0.4 * w.width(), 5.0), Corners::Capsule, accent);
    for i in 0..3 {
        p.fill(rect(w.min.x + 9.0, w.min.y + 22.0 + 10.0 * i as f32, w.width() * (0.8 - 0.14 * i as f32), 4.0), Corners::Capsule, line);
    }
}

fn hint(ui: &mut Ui, icon: Icon, title: &str, text: &str) {
    let theme = &ui.ctx.theme;
    let (strong, body, accent) = (TextStyle::new(theme.body_size + 1.0).weight(Weight::Semibold), theme.body(), theme.accent);
    let width = ui.available_width();
    let (title, text) = (ui.layout_text(title, &strong, Some(width - 60.0)), ui.layout_text(text, &body, Some(width - 60.0)));
    let high = title.size.y + 3.0 + text.size.y;
    let r = ui.allocate(vec2(width, high.max(44.0) + 6.0));
    let spot = Rect::from_center_size(vec2(r.min.x + 22.0, r.center().y), Vec2::splat(44.0));
    let s = ui.surface;
    let mut p = ui.painter();
    p.fill(spot, Corners::Round(12.0), accent.alpha(0.14));
    p.icon(spot.center(), 22.0, icon, accent);
    let y = r.center().y - 0.5 * high;
    p.text(vec2(r.min.x + 60.0, y), &title, s.text());
    p.text(vec2(r.min.x + 60.0, y + title.size.y + 3.0), &text, s.secondary());
}

impl Setup {
    fn page(&mut self, ui: &mut Ui) {
        match self.page {
            0 => {
                wizard::question(
                    ui,
                    tr("Welcome to Ochre OS"),
                    tr("A few questions, then the computer is ready. Everything can be changed later in Settings."),
                );
                let mut thai = usize::from(get(config::LANGUAGE) == 1);
                let hello = |word: &'static str| move |ui: &mut Ui, r: Rect| greeting(ui, r, word);
                let (english, own) = (hello("Hello"), hello("สวัสดี"));
                let tiles =
                    [Tile { title: "English", text: "Use the system in English", art: &english }, Tile { title: "ไทย", text: "ใช้ระบบเป็นภาษาไทย", art: &own }];
                if wizard::tiles(ui, "language", &mut thai, 96.0, &tiles) {
                    set("language", thai as i64);
                }
                system::time_zone(ui);
            }
            1 => {
                wizard::question(ui, tr("Who uses this computer?"), tr("The name is shown on the lock screen and in the Terminal."));
                ui.section(tr("Your name"), |ui| {
                    let r = ui.add(TextField::new(tr("Your name"), &mut self.name).max_length(account::MOST_NAME));
                    self.entered |= r.submitted(ui);
                });
                ui.section(tr("Password"), |ui| {
                    ui.secondary(tr("It unlocks the screen and is asked for before changes to the system. Leave it empty for no password."));
                    let first = ui.add(TextField::new(tr("New password"), &mut self.password).password().max_length(abi::user::MAX_PASSWORD));
                    let second = ui.add(TextField::new(tr("New password again"), &mut self.again).password().max_length(abi::user::MAX_PASSWORD));
                    self.entered |= first.submitted(ui) || second.submitted(ui);
                    self.second = Some(second.id);
                });
            }
            2 => {
                wizard::question(ui, tr("How should it look?"), tr("The screen changes at once, so just try it."));
                let theme = get(config::THEME);
                let mut dark = (theme & 1) as usize;
                let mut top = get(config::BAR_TOP) as usize;
                let (is_dark, is_top) = (dark == 1, top == 1);
                let art = |dark: bool, top: bool| move |ui: &mut Ui, r: Rect| desktop(ui, r, dark, top);
                let (light, night) = (art(false, is_top), art(true, is_top));
                let tiles = [Tile { title: tr("Light"), text: "", art: &light }, Tile { title: tr("Dark"), text: "", art: &night }];
                if wizard::tiles(ui, "mode", &mut dark, 112.0, &tiles) {
                    set("theme", theme & !1 | dark as i64);
                }
                let (below, above) = (art(is_dark, false), art(is_dark, true));
                let tiles = [Tile { title: tr("Bar below"), text: "", art: &below }, Tile { title: tr("Bar above"), text: "", art: &above }];
                if wizard::tiles(ui, "bar", &mut top, 112.0, &tiles) {
                    set("bar_top", top as i64);
                }
            }
            _ => {
                wizard::question(ui, tr("Ochre OS is ready"), tr("Three things that are good to know:"));
                for (icon, title, text) in [
                    (icons::SEARCH, tr("The Windows key opens the Start menu"), tr("Type there to find apps and files.")),
                    (icons::BAG, tr("More programs are in the App Store"), tr("Games and special tools, all free.")),
                    (icons::HELP, tr("F1 opens Help"), tr("From everywhere, also without a network.")),
                ] {
                    hint(ui, icon, title, text);
                }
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
        let label = if self.page == LAST { tr("Start using Ochre OS") } else { tr("Continue") };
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
        let steps = [tr("Language"), tr("You"), tr("Look"), tr("Ready")];
        let at = self.page;
        wizard::wizard(ui, tr("First setup"), &steps, at, self, Self::page, Self::foot);
    }

    /// There is nothing behind it to go to before the last page.
    fn close_requested(&mut self, _: &mut Context) -> bool {
        self.done
    }
}

pub fn main() {
    // No desktop runs yet: apply what is known here.
    rt::settings::apply_all();
    let (width, height) = wizard::size();
    rt::log("setup: ready");
    App::new("Set up Ochre OS").size(width, height).run_program(Setup::default());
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
