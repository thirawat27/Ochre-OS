//! Which programs may do what concerns the whole computer, as the user has answered.

use abi::permission::COUNT;
use alovira::prelude::*;
use alovira::{apps, icons};
use rt::permission::{self, State};

use crate::find::row;
use crate::rows::{self, Row};

/// What the kinds of [`abi::permission`] are called.
const KINDS: [&str; COUNT] = [
    "Take pictures of the screen",
    "Change settings of the computer",
    "Turn off or restart",
    "Close other programs",
    "Read all notifications",
    "Type into other programs",
];

#[derive(Default)]
pub struct Page {
    /// Read again whenever the page opens or the window comes to the front: the user may have
    /// answered something in between.
    list: Option<(bool, Vec<(String, [State; COUNT])>)>,
    pub wrong: Option<String>,
}

impl Page {
    /// Something else is shown now.
    pub fn leave(&mut self) {
        self.list = None;
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let wrong = &mut self.wrong;
        let (mut asks, programs) = self.list.get_or_insert_with(|| permission::list().unwrap_or((true, Vec::new()))).clone();
        let mut done = None;
        ui.secondary(tr("Before a program first does something that concerns the whole computer, you are asked. Here you can change your answers."));
        rows::card(ui, |ui| {
            row(ui, tr("Programs have to ask"), |ui| {
                if rows::toggle(ui, tr("Programs have to ask"), &mut asks).changed {
                    done = Some(permission::set_asking(asks));
                }
            });
            ui.caption(tr(if asks {
                "The programs of the system and the commands that you type yourself are not asked about."
            } else {
                "Every program may do everything. Your answers are kept, and count again when you switch this on."
            }));
        });
        if programs.is_empty() {
            rows::card(ui, |ui| _ = ui.secondary(tr("No program has asked yet")));
        }
        for (path, states) in &programs {
            ui.keyed(path, |ui| {
                rows::card(ui, |ui| {
                    let mut again = false;
                    Row::new(&apps::name_at(path)).help(&apps::in_one_line(path, 120)).show(ui, |ui| {
                        again = ui.add(Button::new(tr("Ask me again")).icon(icons::REFRESH).plain().small()).clicked;
                    });
                    for (kind, state) in states.iter().enumerate().filter(|s| *s.1 != State::Ask) {
                        let mut now = state.number() - 1;
                        ui.keyed(kind, |ui| {
                            Row::new(tr(KINDS[kind])).show(ui, |ui| {
                                if ui.enabled(asks, |ui| ui.add(Segmented::new(&mut now, &[tr("Allow"), tr("Don't allow")]).fit()).changed) {
                                    done = Some(permission::set(path, kind, [State::Allow, State::Refuse][now]));
                                }
                            });
                        });
                    }
                    if again {
                        done = Some(permission::forget(path));
                    }
                });
            });
        }
        if let Some(r) = done {
            if let Err(e) = r {
                *wrong = Some(format!("{}: {}", tr("Cannot change the permission"), abi::err::name(e)));
            }
            self.list = None;
            ui.ctx.request_repaint();
        }
    }
}
