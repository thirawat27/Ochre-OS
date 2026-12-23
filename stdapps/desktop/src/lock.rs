//! The lock screen: the picture and the time of the desktop, and the password.

use abi::win;
use alovira::prelude::*;
use alovira::{Key, close_window, icons, redraw, sound};

use crate::ground::{LOWER_LEFT, MARGIN, time};
use crate::seam::text_on_picture;
use crate::state::State;
use crate::{LOCK, Want};

#[derive(Default)]
pub struct Lock {
    has_password: bool,
    password: String,
    wrong: bool,
    waiting: bool,
    /// What the user wants everybody to read there.
    message: String,
}

/// The file with [`Lock::message`], which Settings writes.
const MESSAGE: &str = "/home/.desktop/lock.txt";

impl Lock {
    /// What the system says: 1 for a locked screen, 0 for a free one, 2 for a wrong password.
    pub fn change(&mut self, code: u32, has_password: bool) {
        match code {
            1 => {
                sound::play("lock");
                let message = std::fs::read_to_string(MESSAGE).unwrap_or_default().trim().to_owned();
                *self = Self { has_password, message, ..Self::default() };
                App::new("Lock").frameless().transparent().flags(win::LOCK | win::NO_TASKBAR).open(LOCK);
            }
            2 => {
                sound::play("error");
                (self.wrong, self.waiting) = (true, false);
                self.password.clear();
                redraw(LOCK);
            }
            _ => {
                sound::play("unlock");
                *self = Self::default();
                close_window(LOCK);
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, state: &State) -> Vec<Want> {
        let all = ui.ctx.screen();
        let id = ui.id();
        let anywhere = ui.interact(id.with("anywhere"), all, Sense::Click);
        ui.painter().fill(all, 0.0, Color::BLACK.alpha(0.28));
        let left = MARGIN;
        let form = 132.0;
        let top = all.max.y - form - MARGIN;
        let bar = if crate::bar_is_at_top() { 0.0 } else { crate::bar_height() as f32 };
        time(ui, state, Rect::from_min_max(all.min, vec2(all.max.x, top + bar + MARGIN - 20.0)), false, LOWER_LEFT);
        if !self.message.is_empty() {
            let text = ui.layout_text(&self.message, &TextStyle::new(20.0).weight(Weight::Semibold).max_lines(4), Some((all.width() - 2.0 * left).min(560.0)));
            text_on_picture(ui, vec2(left, MARGIN), &text, false);
        }

        let name = ui.layout_text(&state.user, &TextStyle::new(15.0).weight(Weight::Semibold), None);
        text_on_picture(ui, vec2(left, top + 12.0), &name, false);
        if !self.has_password {
            let hint = ui.layout_text(tr("Click or press a key to go on"), &TextStyle::new(13.0), None);
            text_on_picture(ui, vec2(left, top + 40.0), &hint, false);
            let key = !ui.ctx.input.take_keys().is_empty();
            if (key || anywhere.clicked) && !self.waiting {
                self.unlock();
            }
            return Vec::new();
        }
        let mut go = false;
        crate::seam::plate(ui, rect(left, top + 40.0, 320.0, 48.0), |ui| {
            ui.row(|ui| {
                let field = TextField::new(tr("Password"), &mut self.password).password().icon(icons::LOCK).width(260.0);
                let r = ui.add(field);
                if !r.focused {
                    ui.ctx.set_focus(Some(r.id));
                }
                go |= r.submitted(ui);
                if r.changed {
                    self.wrong = false;
                }
                go |= ui.add(Button::icon_only(icons::CHEVRON_RIGHT).prominent()).clicked;
            });
        });
        go |= ui.ctx.input.take_key(Key::Enter);
        if self.wrong {
            let text = ui.layout_text(tr("Wrong password"), &TextStyle::new(13.0).weight(Weight::Semibold), None);
            text_on_picture(ui, vec2(left, top + 98.0), &text, false);
        }
        if go && !self.waiting && !self.password.is_empty() {
            self.unlock();
        }
        Vec::new()
    }

    fn unlock(&mut self) {
        self.waiting = rt::win::unlock(&self.password).is_ok();
    }
}
