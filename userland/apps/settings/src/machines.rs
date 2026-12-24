//! Other computers with Ochre: whether this one is seen, whom it trusts and what it shares. The
//! service does the work; here is only what the user can say about it.

use std::time::{Duration, Instant};

use alovira::prelude::*;
use alovira::{FileDialog, icons};
use peer::ask::{CONTROL, Near, State, around, ask};
use peers::names::{MOST_NAME, is_machine};
use peers::{Key, hex};

use crate::find::{group, row};

/// The page is read again so often while it is shown.
const AGAIN: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Page {
    /// `None` while the service is off.
    state: Option<State>,
    near: Vec<Near>,
    read: Option<Instant>,
    /// What is in the field; `None` until somebody types there.
    name: Option<String>,
    /// The machine whose pairing is to end, after a question.
    leaves: Option<(Key, String)>,
    pub wrong: Option<String>,
}

impl Page {
    pub fn leave(&mut self) {
        *self = Page { wrong: self.wrong.take(), ..Page::default() };
    }

    fn look(&mut self) {
        if self.read.is_none_or(|r| r.elapsed() >= AGAIN) {
            self.state = State::get().ok();
            self.near = if self.state.is_some() { around().unwrap_or_default() } else { Vec::new() };
            self.read = Some(Instant::now());
        }
    }

    fn tell(&mut self, line: &str) {
        self.wrong = ask(CONTROL, line).err().map(|e| tr(&e).to_owned());
        self.read = None;
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.look();
        ui.ctx.request_repaint_after(AGAIN);
        ui.secondary(tr(
            "Send files between computers with Ochre, read shared folders, and run commands with 'remote'. Only machines that you have paired can do anything.",
        ));
        let mut on = self.state.is_some();
        ui.card(|ui| {
            row(ui, tr("Connect with other machines"), |ui| {
                if ui.add(Toggle::new(tr("Connect with other machines"), &mut on).hide_label()).changed {
                    self.switch(on);
                }
            });
            ui.caption(tr("While this is on, everybody on this network can see the name of this computer and ask to be paired."));
        });
        let Some(state) = self.state.clone() else { return };
        ui.card(|ui| {
            self.own_name(ui, &state);
            self.folder(ui, &state);
        });
        group(ui, tr("Paired machines"));
        ui.section(tr("Paired machines"), |ui| self.paired(ui, &state));
        group(ui, tr("Others on this network"));
        ui.section(tr("Others on this network"), |ui| self.others(ui, &state));
        self.question(ui);
    }

    fn switch(&mut self, on: bool) {
        self.read = None;
        self.wrong = match services::ask(if on { "enable peer" } else { "disable peer" }) {
            Ok(a) if a.starts_with("ok\n") => None,
            Ok(a) => Some(a.split_once('\n').map_or("", |t| t.1).trim().into()),
            Err(e) => Some(abi::err::name(e).into()),
        };
        // It listens a moment after it has started.
        for _ in 0..10 {
            if State::get().is_ok() == on || self.wrong.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn own_name(&mut self, ui: &mut Ui, state: &State) {
        let mut name = self.name.clone().unwrap_or_else(|| state.name.clone());
        let mut keep = false;
        row(ui, tr("Name of this machine"), |ui| {
            let width = (ui.available_width() - 90.0).clamp(100.0, 220.0);
            let r = ui.add(TextField::new(tr("Name of this machine"), &mut name).max_length(MOST_NAME).width(width));
            if r.changed {
                self.name = Some(name.clone());
            }
            let new = name.trim() != state.name && is_machine(name.trim());
            keep = ui.enabled(new, |ui| ui.add(Button::new(tr("Save")).small()).clicked) || new && r.submitted(ui);
        });
        if keep {
            self.name = None;
            self.tell(&format!("name {}", name.trim()));
        }
    }

    fn folder(&mut self, ui: &mut Ui, state: &State) {
        let mut stops = false;
        row(ui, tr("Shared folder"), |ui| {
            if ui.add(Button::new(tr("Choose…")).small()).clicked {
                ui.ctx.choose_files(FileDialog::folder("share").title(tr("Choose a folder")).starts_in("/home"));
            }
            if state.share.is_some() {
                stops = ui.add(Button::icon_only(icons::TRASH).plain().small()).tooltip(ui, tr("Do not share it any more")).clicked;
            }
        });
        ui.secondary(state.share.as_deref().unwrap_or(tr("Nothing is shared.")));
        ui.caption(tr("Paired machines can read everything in it, but change nothing. Hidden files are left out."));
        let chosen = ui.ctx.chosen_files("share").and_then(|f| f.into_iter().next());
        if let Some(f) = chosen {
            self.tell(&format!("share {}", f.to_string_lossy()));
        } else if stops {
            self.tell("unshare");
        }
    }

    fn paired(&mut self, ui: &mut Ui, state: &State) {
        if state.paired.is_empty() {
            ui.secondary(tr("None yet."));
        }
        for p in &state.paired {
            let here = self.near.iter().any(|n| n.key == p.key);
            ui.keyed(hex(&p.key), |ui| {
                ui.setting(p.name.as_str(), |ui| {
                    ui.secondary(tr(if here { "Here now" } else { "Not here" }));
                    if ui.add(Button::icon_only(icons::TRASH).plain().small()).tooltip(ui, tr("End the pairing")).clicked {
                        self.leaves = Some((p.key, p.name.clone()));
                    }
                });
            });
        }
    }

    fn others(&mut self, ui: &mut Ui, state: &State) {
        let others: Vec<Near> = self.near.iter().filter(|n| state.name_of(&n.key).is_none()).cloned().collect();
        if others.is_empty() {
            ui.secondary(tr("Nobody was found. The other computer has to have this page switched on too."));
        }
        for n in others {
            let key = hex(&n.key);
            ui.keyed(key.clone(), |ui| {
                ui.setting(n.name.as_str(), |ui| {
                    ui.secondary(&key[..8]);
                    if ui.add(Button::new(tr("Pair")).small()).clicked
                        && let Err(e) = rt::proc::spawn("/sys/apps/peerd", &["pair", &key])
                    {
                        self.wrong = Some(abi::err::name(e).into());
                    }
                });
            });
        }
    }

    fn question(&mut self, ui: &mut Ui) {
        let Some((key, name)) = self.leaves.clone() else { return };
        let mut open = true;
        let text = format!("{name}\n{}", tr("It can do nothing here any more until the two are paired again."));
        let answer = ui.alert(&mut open, tr("End the pairing?"), &text, &[tr("Cancel"), tr("Remove")]);
        if answer == Some(1) {
            self.tell(&format!("remove {}", hex(&key)));
        }
        if answer.is_some() || !open {
            self.leaves = None;
        }
    }
}
