//! The page to write a message.

use alovira::prelude::*;
use alovira::{FileDialog, Key, icons};
use notepad::parts::{more, tool};

use crate::account::{Account, Draft};
use crate::compose::{Letter, MOST_BYTES};
use crate::size;

pub enum Done {
    Send(Box<Letter>),
    /// The draft stays.
    Close,
    Discard,
}

pub struct Page {
    pub draft: Draft,
    /// As it was saved last.
    pub saved: Draft,
    copies: bool,
    focus: bool,
    error: String,
    asking: bool,
    /// It has no subject, and the user is asked about that.
    nameless: bool,
    sizes: Vec<Result<u64, String>>,
}

impl Page {
    pub fn new(draft: Draft) -> Self {
        let mut p = Self {
            copies: !(draft.cc.is_empty() && draft.bcc.is_empty()),
            focus: true,
            error: String::new(),
            asking: false,
            nameless: false,
            sizes: Vec::new(),
            saved: draft.clone(),
            draft,
        };
        p.measure();
        p
    }

    fn measure(&mut self) {
        let size = |p: &str| match std::fs::metadata(p) {
            Ok(m) if m.is_file() => Ok(m.len()),
            Ok(_) => Err(tr("This is not a file.").into()),
            Err(e) => Err(e.to_string()),
        };
        self.sizes = self.draft.files.iter().map(|f| size(&f.1)).collect();
    }

    pub fn attach(&mut self, paths: impl IntoIterator<Item = String>) {
        for p in paths {
            let name = p.rsplit('/').next().unwrap_or(&p).to_owned();
            if self.draft.files.len() < 50 && !self.draft.files.iter().any(|f| f.1 == p) {
                self.draft.files.push((name, p));
            }
        }
        self.measure();
    }

    /// The message with its files, or what is wrong.
    fn letter(&mut self, from: &Account) -> Result<Letter, String> {
        let mut l = self.draft.letter(from.me()).map_err(|a| format!("{} {a}", tr("This is no e-mail address:")))?;
        if l.to.is_empty() && l.cc.is_empty() && l.bcc.is_empty() {
            return Err(tr("Write to whom it goes.").into());
        }
        self.measure();
        let total: u64 = self.sizes.iter().flatten().sum();
        if total > MOST_BYTES {
            return Err(format!("{} {}", tr("The files are too large. Together they may have"), size(MOST_BYTES)));
        }
        for (name, path) in &self.draft.files {
            l.files.push((name.clone(), std::fs::read(path).map_err(|e| format!("{path}: {e}"))?));
        }
        Ok(l)
    }

    pub fn show(&mut self, ui: &mut Ui, accounts: &[Account], narrow: bool) -> Option<Done> {
        let mut done = None;
        let (mut send, mut attach, mut close) = (false, false, false);
        if let Some(files) = ui.ctx.chosen_files("attach") {
            self.attach(files.iter().map(|f| f.to_string_lossy().into_owned()));
        }
        if ui.ctx.has_keyboard() && !self.asking && !self.nameless {
            send = ui.ctx.input.modifiers.command && ui.ctx.input.take_key(Key::Enter);
            close = ui.ctx.take_escape() || ui.ctx.input.take_shortcut('s');
        }
        let pad = if narrow { 12.0 } else { 20.0 };
        ui.padded(pad, |ui| {
            ui.spacing = 8.0;
            ui.row(|ui| {
                close |= tool(ui, icons::CHEVRON_LEFT, tr("Close. The draft stays."));
                if !narrow {
                    ui.subheading(tr("New message"));
                }
                ui.row_right(|ui| {
                    attach = tool(ui, icons::ATTACH, tr("Attach files"));
                    more(ui, tr("More"), 220.0, |ui| {
                        if ui.add(MenuItem::new(tr("Copies (Cc, Bcc)")).icon(icons::USER_PLUS).checked(self.copies)).clicked {
                            self.copies ^= true;
                        }
                        self.asking |= ui.add(MenuItem::new(tr("Discard the draft")).icon(icons::TRASH).destructive()).clicked;
                    });
                    send |= ui.add(Button::new(tr("Send")).icon(icons::SEND).prominent()).tooltip(ui, "Ctrl+Enter").clicked;
                });
            });
            if !self.error.is_empty() {
                Banner::error(tr("The message is not sent")).text(&self.error).show(ui);
            }
            let width = ui.available_width();
            if accounts.len() > 1 {
                let names: Vec<&str> = accounts.iter().map(|a| a.address.as_str()).collect();
                let mut at = accounts.iter().position(|a| a.id == self.draft.account).unwrap_or(0);
                if ui.combo_sized(tr("From"), &mut at, &names, width) {
                    self.draft.account = accounts[at].id;
                }
            }
            let mut fields = vec![("To", &mut self.draft.to)];
            if self.copies {
                fields.extend([("Cc", &mut self.draft.cc), ("Bcc", &mut self.draft.bcc)]);
            }
            fields.push(("Subject", &mut self.draft.subject));
            let empty = fields[0].1.is_empty();
            let mut first = None;
            for (name, text) in fields {
                let r = ui.add(TextField::new(tr(name), text).name(tr(name)).width(width).max_length(5000));
                first.get_or_insert(r.id);
            }
            if !self.draft.files.is_empty() {
                self.files(ui);
            }
            let line = ui.ctx.theme.body_size * 1.31;
            let rows = ((ui.available_height() - 24.0) / line).floor().max(5.0) as usize;
            let r = ui.add(TextField::new(tr("Your message"), &mut self.draft.text).name(tr("Your message")).rows(rows).width(width).max_length(500_000));
            if std::mem::take(&mut self.focus) {
                ui.ctx.set_focus(if empty { first } else { Some(r.id) });
            }
        });
        if attach {
            ui.ctx.choose_files(FileDialog::open_many("attach").title(tr("Attach files")).starts_in("/home"));
        }
        if self.asking && ui.alert(&mut self.asking, tr("Discard the draft?"), tr("What you have written is lost."), &[tr("Discard"), tr("Keep it")]) == Some(0)
        {
            return Some(Done::Discard);
        }
        let mut anyway = false;
        if self.nameless {
            let text = tr("Others see in their list what a message is about.");
            anyway = ui.alert(&mut self.nameless, tr("Send it without a subject?"), text, &[tr("Send"), tr("Go back")]) == Some(0);
        }
        if send || anyway {
            let from = accounts.iter().find(|a| a.id == self.draft.account).or(accounts.first())?.clone();
            self.draft.account = from.id;
            match self.letter(&from) {
                Ok(_) if self.draft.subject.trim().is_empty() && !anyway => self.nameless = true,
                Ok(l) => done = Some(Done::Send(Box::new(l))),
                Err(e) => self.error = e,
            }
            ui.ctx.request_repaint();
        }
        if close { Some(Done::Close) } else { done }
    }

    fn files(&mut self, ui: &mut Ui) {
        let rows: Vec<_> = self.draft.files.iter().zip(&self.sizes).map(|(f, s)| (f.0.as_str(), s.as_ref().copied().map_err(String::as_str))).collect();
        if let Some(i) = crate::files(ui, &rows, tr("Take it out")) {
            self.draft.files.remove(i);
            self.measure();
        }
    }

    pub fn is_changed(&self) -> bool {
        self.draft != self.saved
    }

    /// Nothing is in it but what was there at the start.
    pub fn is_empty(&self) -> bool {
        let d = &self.draft;
        [&d.to, &d.cc, &d.bcc, &d.subject].iter().all(|s| s.trim().is_empty()) && d.files.is_empty()
    }
}
