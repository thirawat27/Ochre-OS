//! The page to set up an account, and the question for its password.

use alovira::prelude::*;
use alovira::{icons, kit};
use zeroize::Zeroizing;

use crate::account::{Account, Hint, guess, is_host};
use crate::message::is_address;
use crate::wire::{Safety, Server};

/// Tells honestly what keeping a password means.
pub const KEPT: &str = "The password is then in a file in your home folder that only you can read. It is not encrypted.";

pub enum Done {
    Save(Box<Account>, Zeroizing<String>, bool),
    Remove(u64),
    Cancel,
}

/// The fields for a server.
struct Way {
    host: String,
    port: String,
    safety: usize,
}

impl Way {
    fn new(s: &Server) -> Self {
        Self { host: s.host.clone(), port: s.port.to_string(), safety: usize::from(s.safety == Safety::StartTls) }
    }

    fn server(&self) -> Option<Server> {
        let host = self.host.trim().to_ascii_lowercase();
        let port = self.port.parse().ok().filter(|p| *p > 0)?;
        is_host(&host).then_some(Server { host, port, safety: if self.safety == 0 { Safety::Tls } else { Safety::StartTls } })
    }

    fn show(&mut self, ui: &mut Ui, name: &str, ports: [u16; 2]) -> bool {
        let mut touched = false;
        ui.caption(name);
        ui.row(|ui| {
            let width = (ui.available_width() - 90.0 - 210.0 - 2.0 * ui.spacing).max(120.0);
            touched |= ui.add(TextField::new(tr("Server"), &mut self.host).name(format!("{name}: {}", tr("Server"))).width(width).max_length(253)).changed;
            let port = TextField::new(tr("Port"), &mut self.port).name(format!("{name}: {}", tr("Port"))).width(90.0).max_length(5);
            touched |= ui.add(port.accept(|c| c.is_ascii_digit())).changed;
            if ui.combo_sized(format!("{name}: {}", tr("Encryption")), &mut self.safety, &[tr("TLS"), tr("STARTTLS")], 210.0) {
                self.port = ports[self.safety].to_string();
                touched = true;
            }
        });
        touched
    }
}

pub struct Form {
    account: Account,
    /// It is not in the list yet.
    is_new: bool,
    password: Zeroizing<String>,
    keep: bool,
    imap: Way,
    smtp: Way,
    /// The user has written the names of the servers or the user themselves.
    own: bool,
    own_user: bool,
    error: &'static str,
    focus: bool,
    removing: bool,
}

impl Form {
    pub fn new(old: Option<(&Account, &str, bool)>) -> Self {
        let (imap, smtp, _) = guess("");
        let (account, password, keep) = old.map_or((Account { imap, smtp, ..Default::default() }, "", false), |o| (o.0.clone(), o.1, o.2));
        let is_new = old.is_none();
        Self {
            imap: Way::new(&account.imap),
            smtp: Way::new(&account.smtp),
            own_user: !is_new && account.user != account.address,
            account,
            is_new,
            password: Zeroizing::new(password.into()),
            keep,
            own: !is_new,
            error: "",
            focus: true,
            removing: false,
        }
    }

    fn done(&mut self) -> Option<Done> {
        let mut a = self.account.clone();
        a.address = a.address.trim().into();
        a.name = a.name.trim().into();
        a.user = if self.own_user { a.user.trim().into() } else { a.address.clone() };
        self.error = match (self.imap.server(), self.smtp.server()) {
            _ if !is_address(&a.address) => "Write your whole e-mail address, such as name@example.com.",
            (Some(i), Some(s)) if !a.user.is_empty() => {
                (a.imap, a.smtp) = (i, s);
                return Some(Done::Save(Box::new(a), std::mem::take(&mut self.password), self.keep));
            }
            _ => "Look at the servers: each one needs a name and a port.",
        };
        None
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<Done> {
        const FOOT: f32 = 60.0;
        let (mut save, mut cancel) = (false, false);
        if ui.ctx.has_keyboard() {
            save = ui.ctx.input.take_shortcut('s');
            cancel = !self.removing && ui.ctx.take_escape();
        }
        let (all, id) = (ui.area(), ui.id());
        ui.at(id.with("fields"), rect(all.min.x, all.min.y, all.width(), all.height() - FOOT), |ui| {
            Scroll::vertical().id("fields").content_width(kit::PAGE).show(ui, |ui| {
                ui.padded(24.0, |ui| {
                    ui.spacing = 12.0;
                    ui.heading(tr(if self.is_new { "New mail account" } else { "Mail account" }));
                    save |= self.fields(ui);
                });
            });
        });
        ui.at(id.with("foot"), rect(all.min.x, all.max.y - FOOT, all.width(), FOOT), |ui| {
            ui.centered(kit::PAGE, |ui| {
                ui.padded(Insets::symmetric(24.0, 12.0), |ui| {
                    ui.row_right(|ui| {
                        save |= ui.prominent_button(tr(if self.is_new { "Add account" } else { "Save" })).clicked;
                        cancel |= ui.button(tr("Cancel")).clicked;
                        if !self.is_new {
                            self.removing |= ui.add(Button::new(tr("Remove account…")).icon(icons::TRASH)).clicked;
                        }
                    });
                });
            });
        });
        if self.removing {
            let text = tr("Its mail stays on the server. What this computer knows about the account goes, also a kept password.");
            if ui.alert(&mut self.removing, tr("Remove this account?"), text, &[tr("Remove"), tr("Cancel")]) == Some(0) {
                return Some(Done::Remove(self.account.id));
            }
        }
        if cancel {
            return Some(Done::Cancel);
        }
        if save { self.done() } else { None }
    }

    /// Returns whether Enter was pressed in a field of one line.
    fn fields(&mut self, ui: &mut Ui) -> bool {
        let width = ui.available_width();
        let mut enter = false;
        if !self.error.is_empty() {
            Banner::error(tr(self.error)).show(ui);
        }
        let r = ui.add(TextField::new(tr("E-mail address"), &mut self.account.address).icon(icons::MAIL).width(width).max_length(254));
        if std::mem::take(&mut self.focus) {
            ui.ctx.set_focus(Some(r.id));
        }
        enter |= r.submitted(ui);
        let (imap, smtp, hint) = guess(&self.account.address);
        if r.changed && !self.own {
            (self.imap, self.smtp) = (Way::new(&imap), Way::new(&smtp));
        }
        enter |= ui.add(TextField::new(tr("Your name, as others see it"), &mut self.account.name).icon(icons::USER).width(width).max_length(100)).submitted(ui);
        enter |= ui.add(TextField::new(tr("Password"), &mut self.password).password().icon(icons::KEY).width(width).max_length(500)).submitted(ui);
        match hint {
            Hint::None => {}
            Hint::AppPassword => {
                let text = tr("This provider only takes a password that you make for mail programs in the settings of your account there (\"app password\").");
                Banner::info(tr("It needs an app password")).text(text).show(ui);
            }
            Hint::NoPassword => {
                let text = tr("This provider only lets programs in that sign in through its web page. Mail cannot do that yet.");
                Banner::warning(tr("This may not work")).text(text).show(ui);
            }
        }
        ui.checkbox(tr("Keep the password on this computer"), &mut self.keep);
        ui.caption(tr(if self.keep { KEPT } else { "Without this, Mail asks for it every time it starts." }));
        ui.space(6.0);
        ui.subheading(tr("Servers"));
        ui.caption(tr("These are the usual names. If they do not work, the help of your provider has the right ones."));
        self.own |= self.imap.show(ui, tr("Receiving (IMAP)"), [993, 143]);
        self.own |= self.smtp.show(ui, tr("Sending (SMTP)"), [465, 587]);
        ui.checkbox(tr("The user name is not the address"), &mut self.own_user);
        if self.own_user {
            enter |= ui.add(TextField::new(tr("User name"), &mut self.account.user).icon(icons::USER).width(width).max_length(254)).submitted(ui);
        }
        ui.space(6.0);
        ui.add(TextField::new(tr("Signature under your messages"), &mut self.account.signature).rows(3).width(width).max_length(2000));
        enter
    }
}

/// Asks for the password of an account.
pub struct Question {
    pub account: u64,
    address: String,
    /// What the server said about the last one.
    why: String,
    password: Zeroizing<String>,
    keep: bool,
    focus: bool,
}

impl Question {
    pub fn new(a: &Account, why: String, keep: bool) -> Self {
        Self { account: a.id, address: a.address.clone(), why, password: Zeroizing::default(), keep, focus: true }
    }

    /// The password and whether to keep it, or `Some(None)` for none.
    pub fn show(&mut self, ui: &mut Ui) -> Option<Option<(Zeroizing<String>, bool)>> {
        let (mut open, mut go) = (true, false);
        let width = (ui.area().width() - 32.0).min(420.0);
        ui.modal("password", &mut open, width, |ui| {
            ui.spacing = 12.0;
            ui.subheading(tr("Password"));
            ui.secondary(&self.address);
            if !self.why.is_empty() {
                Banner::error(tr("The mail server does not accept the name or the password.")).text(&self.why).show(ui);
            }
            let r = ui.add(TextField::new(tr("Password"), &mut self.password).password().icon(icons::KEY).width(ui.available_width()).max_length(500));
            if std::mem::take(&mut self.focus) {
                ui.ctx.set_focus(Some(r.id));
            }
            go |= r.submitted(ui);
            ui.checkbox(tr("Keep the password on this computer"), &mut self.keep);
            if self.keep {
                ui.caption(tr(KEPT));
            }
            ui.row_right(|ui| {
                go |= ui.prominent_button(tr("Sign in")).clicked;
                if ui.button(tr("Cancel")).clicked {
                    self.password.clear();
                    self.focus = true;
                }
            });
        });
        if !open || self.focus {
            return Some(None);
        }
        (go && !self.password.is_empty()).then(|| Some((std::mem::take(&mut self.password), self.keep)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_makes_an_account() {
        let mut f = Form::new(None);
        assert!(f.done().is_none() && !f.error.is_empty());
        f.account.address = " me@example.com ".into();
        let (i, s, _) = guess("me@example.com");
        (f.imap, f.smtp) = (Way::new(&i), Way::new(&s));
        let Some(Done::Save(a, _, false)) = f.done() else { panic!() };
        assert_eq!((a.address.as_str(), a.user.as_str(), &a.imap, &a.smtp), ("me@example.com", "me@example.com", &i, &s));
        f.imap.port = "70000".into();
        assert!(f.done().is_none());
        f.imap = Way { host: "a b".into(), port: "1".into(), safety: 0 };
        assert!(f.done().is_none());
    }
}
