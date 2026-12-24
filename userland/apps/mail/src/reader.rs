//! A message as it is read.

use alovira::context::Command;
use alovira::prelude::*;
use alovira::{FileDialog, icons};
use notepad::parts::{more, tool};
use notepad::words::spaced;

use crate::message::{Address, Mail};

/// Pieces of a text that are laid out at once.
const PIECE: usize = 3000;
const MOST_LINKS: usize = 40;

/// What the user does with a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open,
    Back,
    Reply,
    ReplyAll,
    Forward,
    Seen(bool),
    Flag(bool),
    Move(String),
    Remove,
}

pub struct Reader {
    pub mail: Mail,
    /// The text in pieces, and whether it is quoted.
    pieces: Vec<(bool, String)>,
    links: Vec<String>,
}

/// The addresses of web pages in a text.
fn links(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for w in text.split(|c: char| c.is_whitespace() || "<>\"“”".contains(c)) {
        let Some(at) = w.find("https://").or_else(|| w.find("http://")) else { continue };
        let link = w[at..].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']);
        if link.len() > 10 && link.len() < 4000 && all.len() < MOST_LINKS && !all.iter().any(|l| l == link) {
            all.push(link.into());
        }
    }
    all
}

/// A link for a menu: the computer that it leads to always shows. What stands before an `@` is no
/// part of its name and is there to mislead.
fn shown(link: &str) -> String {
    let rest = link.split_once("://").map_or(link, |l| l.1);
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let host = rest[..end].rsplit('@').next().unwrap_or("");
    crate::short(&format!("{host}{}", &rest[end..]), 60.max(host.chars().count()))
}

fn pieces(text: &str) -> Vec<(bool, String)> {
    let mut all: Vec<(bool, String)> = Vec::new();
    for line in text.lines() {
        let quoted = line.starts_with('>');
        match all.last_mut() {
            Some((q, p)) if *q == quoted && p.len() + line.len() < PIECE => {
                p.push('\n');
                p.push_str(line);
            }
            _ => all.push((quoted, line.into())),
        }
    }
    for p in &mut all {
        p.1 = spaced(&p.1).into_owned();
    }
    all
}

fn people(all: &[Address]) -> String {
    let more = all.len().saturating_sub(8);
    let text = all.iter().take(8).map(Address::full).collect::<Vec<_>>().join(", ");
    if more > 0 { format!("{text} +{more}") } else { text }
}

/// What can be done with a message, for the menus of the list and of the page.
pub fn menu(ui: &mut Ui, seen: bool, flagged: bool, moves: &[(String, String)]) -> Option<Act> {
    let mut act = None;
    let read = if seen { "Mark as unread" } else { "Mark as read" };
    let flag = if flagged { "Take the flag away" } else { "Flag" };
    for (icon, name, key, what) in [
        (icons::REPLY, "Reply", "Ctrl+R", Act::Reply),
        (icons::REPLY_ALL, "Reply to all", "", Act::ReplyAll),
        (icons::FORWARD_MESSAGE, "Forward", "Ctrl+L", Act::Forward),
        (if seen { icons::MAIL } else { icons::MAIL_OPEN }, read, "", Act::Seen(!seen)),
        (icons::FLAG, flag, "", Act::Flag(!flagged)),
    ] {
        if ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(key)).clicked {
            act = Some(what);
        }
    }
    if !moves.is_empty() {
        ui.caption(tr("Move to"));
    }
    for (raw, name) in moves {
        if ui.add(MenuItem::new(name.as_str()).icon(icons::FOLDER)).clicked {
            act = Some(Act::Move(raw.clone()));
        }
    }
    if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).shortcut("Delete").destructive()).clicked {
        act = Some(Act::Remove);
    }
    act
}

impl Reader {
    pub fn new(mail: Mail) -> Self {
        Self { pieces: pieces(&mail.text), links: links(&mail.text), mail }
    }

    fn save(&self, ui: &mut Ui) {
        for (i, p) in self.mail.parts.iter().enumerate() {
            let Some(path) = ui.ctx.chosen_files(&format!("part {i}")).and_then(|f| f.into_iter().next()) else { continue };
            match std::fs::write(&path, &p.bytes) {
                Ok(()) => ui.toast(format!("{} {}", tr("Saved as"), path.to_string_lossy())),
                Err(e) => ui.toast(format!("{}: {e}", tr("Cannot save"))),
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, narrow: bool, (seen, flagged): (bool, bool), moves: &[(String, String)]) -> Option<Act> {
        let mut act = None;
        self.save(ui);
        let h = &self.mail.head;
        ui.padded(if narrow { 12.0 } else { 16.0 }, |ui| {
            ui.spacing = 10.0;
            ui.row(|ui| {
                if narrow && tool(ui, icons::CHEVRON_LEFT, tr("Back")) {
                    act = Some(Act::Back);
                }
                ui.row_right(|ui| {
                    if let Some(a) = more(ui, tr("More"), 230.0, |ui| {
                        if ui.add(MenuItem::new(tr("Copy the text")).icon(icons::COPY)).clicked {
                            ui.ctx.command(Command::Copy(self.mail.text.clone()));
                            ui.toast(tr("Copied to the clipboard"));
                        }
                        menu(ui, seen, flagged, moves)
                    }) {
                        act = a.or(act.take());
                    }
                    if !self.links.is_empty() {
                        MenuButton::icon_only(icons::LINK).name(tr("Links in the message")).menu_width(420.0).show(ui, |ui| {
                            for l in &self.links {
                                if ui.add(MenuItem::new(shown(l))).clicked {
                                    ui.ctx.command(Command::OpenUrl(l.clone()));
                                }
                            }
                        });
                    }
                    if tool(ui, icons::TRASH, tr("Remove")) {
                        act = Some(Act::Remove);
                    }
                    if tool(ui, icons::FORWARD_MESSAGE, tr("Forward (Ctrl+L)")) {
                        act = Some(Act::Forward);
                    }
                    if h.to.len() + h.cc.len() > 1 && tool(ui, icons::REPLY_ALL, tr("Reply to all (Ctrl+Shift+R)")) {
                        act = Some(Act::ReplyAll);
                    }
                    if ui.add(Button::new(tr("Reply")).icon(icons::REPLY)).tooltip(ui, "Ctrl+R").clicked {
                        act = Some(Act::Reply);
                    }
                });
            });
            Scroll::vertical().id("text").insets(0.0, 16.0).show(ui, |ui| {
                ui.spacing = 6.0;
                ui.heading(if h.subject.is_empty() { tr("(no subject)").into() } else { spaced(&h.subject).into_owned() });
                // The whole address is always there: a name alone proves nothing.
                ui.label(people(&h.from));
                for (name, all) in [("To", &h.to), ("Cc", &h.cc)] {
                    if !all.is_empty() {
                        ui.secondary(format!("{}: {}", tr(name), people(all)));
                    }
                }
                if let Some(d) = h.date {
                    ui.caption(crate::when(ui, d, true));
                }
                if !self.mail.parts.is_empty() {
                    let rows: Vec<_> = self.mail.parts.iter().map(|p| (p.name.as_str(), Ok(p.bytes.len() as u64))).collect();
                    if let Some(i) = crate::files(ui, &rows, tr("Save…")) {
                        let ask = FileDialog::save(format!("part {i}")).title(tr("Save the file")).starts_in("/home/Downloads");
                        ui.ctx.choose_files(ask.file_name(&self.mail.parts[i].name));
                    }
                }
                ui.space(8.0);
                for (quoted, text) in &self.pieces {
                    if *quoted {
                        ui.secondary(text.as_str());
                    } else {
                        ui.label(text.as_str());
                    }
                }
                if self.pieces.is_empty() {
                    ui.secondary(tr("This message has no text."));
                }
                if self.mail.is_cut {
                    ui.space(8.0);
                    Banner::info(tr("The message is longer than what is shown here.")).show(ui);
                }
                if self.mail.from_html {
                    ui.space(8.0);
                    ui.caption(tr("Shown as text. Pictures from the internet were not loaded."));
                }
            });
        });
        act
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_of_a_text() {
        assert_eq!(
            links("see <https://a.example/x>, http://b.example/y). https://a.example/x javascript:alert(1) https://"),
            ["https://a.example/x", "http://b.example/y"]
        );
        assert_eq!(shown("https://bank.example@evil.example/login"), "evil.example/login");
        assert_eq!(shown(&format!("https://{}@evil.example", "bank.example".repeat(20))), "evil.example");
    }

    #[test]
    fn quotes_are_apart() {
        let p = pieces("a\nb\n> c\n>> d\ne");
        assert_eq!(p, [(false, "a\nb".into()), (true, "> c\n>> d".into()), (false, "e".into())]);
        assert!(pieces(&"x\n".repeat(10_000)).len() > 5);
    }
}
