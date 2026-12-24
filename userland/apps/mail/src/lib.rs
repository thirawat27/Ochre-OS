//! Mail: reads and writes e-mail in the mailboxes of several accounts, over IMAP and SMTP and
//! always encrypted. Accounts and drafts are in `/home/.mail`, the messages stay on the server.
//!
//! `mail mailto:ADDRESS` begins a message. From a terminal, where the password is asked for:
//! `mail --list ADDRESS SERVER[:PORT] [FOLDER]`, `mail --read ADDRESS SERVER[:PORT] NUMBER`,
//! `mail --send ADDRESS SERVER[:PORT] TO SUBJECT TEXT`.

mod account;
mod code;
mod command;
mod compose;
mod html;
mod imap;
mod letter;
mod message;
mod reader;
mod setup;
mod smtp;
#[cfg(test)]
mod tests;
mod wire;
mod worker;

use std::collections::HashMap;
use std::time::Duration;

use abi::ev;
use alovira::access::{AccessNode, Role};
use alovira::files::size;
use alovira::prelude::*;
use alovira::{Key, icons, kit, waker};
use notepad::parts::{Row as Line, more, tool};
use notes::keep::{Kept, day_text, today};

use account::{Account, Draft, FOLDER, Keys, MOST_ACCOUNTS, MOST_DRAFTS};
use code::from_percent;
use compose::{Letter, forward, reply};
use imap::{Folder, Row, Use};
use message::file_name;
use reader::{Act, Reader};
use setup::{Form, Question};
use wire::Trouble;
use worker::{Job, News, Sending, Worker};

const LIST: f32 = 290.0;
const ROW: f32 = 62.0;
/// How often the open mailbox is looked at.
const AGAIN: Duration = Duration::from_secs(300);
/// A draft is saved when nothing was typed for so long.
const PAUSE: u64 = 1500;

fn log(s: &str) {
    rt::log(&format!("mail: {s}"));
}

/// The start of a text with at most so many signs.
fn short(s: &str, most: usize) -> String {
    if s.chars().count() <= most { s.into() } else { s.chars().take(most - 1).chain(['…']).collect() }
}

/// Files in a few rows. The one that was clicked.
fn files(ui: &mut Ui, all: &[(&str, Result<u64, &str>)], hint: &str) -> Option<usize> {
    let mut clicked = None;
    let height = (32.0 * all.len() as f32).min(32.0 * 3.5);
    let r = rect(ui.cursor().x, ui.cursor().y, ui.available_width(), height);
    ui.at(ui.id().with("files"), r, |ui| {
        Scroll::vertical().id("files").show(ui, |ui| {
            ui.spacing = 0.0;
            for (i, (name, bytes)) in all.iter().enumerate() {
                let end = bytes.map_or_else(str::to_owned, size);
                let row = Line { icon: Some(if bytes.is_ok() { icons::ATTACH } else { icons::WARNING }), title: name, end: &end, ..Default::default() };
                if row.show(ui, i).tooltip(ui, hint).clicked {
                    clicked = Some(i);
                }
            }
        });
    });
    ui.allocate(vec2(r.width(), height));
    clicked
}

/// What the list shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Drafts,
    Folder(u64, String),
}

struct Post {
    accounts: Kept<Vec<Account>>,
    drafts: Kept<Vec<Draft>>,
    keys: Keys,
    workers: HashMap<u64, Worker>,
    boxes: HashMap<u64, Vec<Folder>>,
    at: Option<Place>,
    rows: Vec<Row>,
    /// How many messages the folder or the search has.
    all: usize,
    /// The rows are on their way.
    waiting: bool,
    /// The words that the rows are for.
    found: Option<String>,
    search: String,
    searching: bool,
    find_now: bool,
    typing: bool,
    picked: Option<u32>,
    reveal: bool,
    open: Option<(u32, Reader)>,
    /// What to do with the message that is on its way.
    then: Option<Act>,
    form: Option<Form>,
    question: Option<Question>,
    page: Option<letter::Page>,
    typed: u64,
    /// Drafts that are being sent.
    sending: Vec<u64>,
    trouble: Option<(u64, Trouble)>,
    /// Goes for good, if the user says so.
    removing: Option<u32>,
    leaving: bool,
    looked: u64,
}

impl Post {
    fn new() -> Self {
        _ = std::fs::create_dir_all(FOLDER);
        let accounts = Kept::new("mail", &format!("{FOLDER}/accounts"), account::read_accounts, |a| account::write_accounts(a));
        let drafts = Kept::new("mail", &format!("{FOLDER}/drafts"), account::read_drafts, |d| account::write_drafts(d));
        log(&format!("ready with {} accounts and {} drafts", accounts.now.len(), drafts.now.len()));
        Self {
            accounts,
            drafts,
            keys: Keys::load(FOLDER),
            workers: HashMap::new(),
            boxes: HashMap::new(),
            at: None,
            rows: Vec::new(),
            all: 0,
            waiting: false,
            found: None,
            search: String::new(),
            searching: false,
            find_now: false,
            typing: false,
            picked: None,
            reveal: false,
            open: None,
            then: None,
            form: None,
            question: None,
            page: None,
            typed: 0,
            sending: Vec::new(),
            trouble: None,
            removing: None,
            leaving: false,
            looked: 0,
        }
    }

    fn start(&mut self) {
        let ids: Vec<u64> = self.accounts.now.iter().map(|a| a.id).collect();
        for id in &ids {
            if self.keys.get(*id).is_some() {
                self.ask(*id, Job::Folders);
            }
        }
        // Without any password there would be nothing to see.
        if let Some(first) = ids.first().filter(|_| self.workers.is_empty()) {
            self.sign_in(*first, String::new());
        }
    }

    fn account(&self, id: u64) -> Option<&Account> {
        self.accounts.now.iter().find(|a| a.id == id)
    }

    fn sign_in(&mut self, id: u64, why: String) {
        let keep = self.keys.is_kept(id);
        self.question = self.account(id).map(|a| Question::new(a, why, keep));
    }

    /// Lets the worker of an account do something. Without a password the user is asked for it.
    fn ask(&mut self, id: u64, job: Job) -> bool {
        if !self.workers.contains_key(&id) {
            let (Some(a), Some(p)) = (self.account(id), self.keys.get(id)) else {
                self.sign_in(id, String::new());
                return false;
            };
            let wake = waker();
            let w = Worker::new(wire::dial, a.clone(), p, move || wake.wake());
            self.workers.insert(id, w);
        }
        if let Some(w) = self.workers.get_mut(&id) {
            w.ask(job);
        }
        true
    }

    fn folder(&self) -> Option<(u64, String)> {
        if let Some(Place::Folder(a, f)) = &self.at { Some((*a, f.clone())) } else { None }
    }

    /// The folder of an account that is for something.
    fn used(&self, id: u64, what: Use) -> Option<String> {
        self.boxes.get(&id)?.iter().find(|f| f.used == what).map(|f| f.raw.clone())
    }

    fn turn_to(&mut self, p: Place) {
        (self.picked, self.open, self.then, self.found) = (None, None, None, None);
        (self.searching, self.search, self.all) = (false, String::new(), 0);
        self.rows.clear();
        self.at = Some(p);
        self.reload();
    }

    /// Asks for the newest messages of the folder.
    fn reload(&mut self) {
        let Some((a, f)) = self.folder() else { return };
        self.looked = rt::time::uptime_ms();
        let job = match &self.found {
            Some(w) => Job::Search(f, w.clone()),
            None => Job::List(f, 0),
        };
        self.waiting = self.ask(a, job);
    }

    fn refresh(&mut self) {
        self.trouble = None;
        for id in self.accounts.now.iter().map(|a| a.id).collect::<Vec<_>>() {
            if self.keys.get(id).is_some() {
                self.ask(id, Job::Folders);
            }
        }
        self.reload();
    }

    fn row(&mut self, uid: u32) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.uid == uid)
    }

    /// Changes the number of unread messages of the open folder.
    fn count(&mut self, by: i32) {
        if let Some((a, raw)) = self.folder()
            && let Some(f) = self.boxes.get_mut(&a).and_then(|b| b.iter_mut().find(|f| f.raw == raw))
        {
            f.unread = f.unread.saturating_add_signed(by);
        }
    }

    fn pick(&mut self, uid: u32) {
        let Some((a, f)) = self.folder() else { return };
        self.then = None;
        if self.picked != Some(uid) || self.open.is_none() {
            (self.picked, self.open) = (Some(uid), None);
            self.ask(a, Job::Read(f, uid));
        }
    }

    fn listen(&mut self, ui: &mut Ui) {
        let mut all = Vec::new();
        for (id, w) in &mut self.workers {
            while let Some(n) = w.next() {
                all.push((*id, n));
            }
        }
        for (id, n) in all {
            self.hear(ui, id, n);
            ui.ctx.request_repaint();
        }
    }

    fn hear(&mut self, ui: &mut Ui, id: u64, n: News) {
        let here = self.folder();
        let mine = |f: &str| here.as_ref().is_some_and(|h| h.0 == id && h.1 == f);
        if !matches!(n, News::Failed(_) | News::NotSent(..) | News::Skipped) && self.trouble.as_ref().is_some_and(|t| t.0 == id) {
            self.trouble = None;
        }
        match n {
            News::Folders(f) => {
                log(&format!("{} folders", f.len()));
                let inbox = f.iter().find(|f| f.used == Use::Inbox).or(f.first()).map(|f| f.raw.clone());
                self.boxes.insert(id, f);
                if let Some(raw) = inbox.filter(|_| self.at.is_none()) {
                    self.turn_to(Place::Folder(id, raw));
                }
            }
            News::Rows { folder, but, words, rows, all } => {
                if !mine(&folder) || words != self.found {
                    return;
                }
                log(&format!("{} of {all} messages", rows.len()));
                (self.waiting, self.all) = (false, all);
                if but == 0 {
                    self.rows = rows;
                } else {
                    let new = rows.into_iter().filter(|r| !self.rows.iter().any(|o| o.uid == r.uid)).collect::<Vec<_>>();
                    self.rows.extend(new);
                }
            }
            News::Mail(folder, uid, mail) => {
                if !mine(&folder) {
                    return;
                }
                if let Some(r) = self.row(uid).filter(|r| !r.seen) {
                    r.seen = true;
                    self.count(-1);
                }
                if self.picked != Some(uid) {
                    return;
                }
                log(&format!("a message with {} files", mail.parts.len()));
                self.open = Some((uid, Reader::new(*mail)));
                if let Some(act) = self.then.take() {
                    self.act(ui, uid, act);
                }
            }
            News::Gone | News::Done | News::Skipped => {}
            News::Sent(draft, copy) => {
                log("sent a message");
                self.sending.retain(|d| *d != draft);
                let origin = self.drafts.now.iter().find(|d| d.id == draft).and_then(|d| d.origin.clone());
                if let Some((_, uid)) = origin.filter(|o| mine(&o.0))
                    && let Some(r) = self.row(uid)
                {
                    r.answered = true;
                }
                self.forget(draft);
                match copy {
                    None => ui.toast(tr("The message is sent")),
                    Some(t) => ui.toast(format!("{} {}", tr("The message is sent, but there is no copy of it."), t.text())),
                }
            }
            News::NotSent(draft, t) => {
                log("could not send a message");
                self.sending.retain(|d| *d != draft);
                self.failed(id, t);
            }
            News::Failed(t) => {
                log("the server did not do it");
                self.waiting = false;
                self.failed(id, t);
            }
        }
    }

    fn failed(&mut self, id: u64, t: Trouble) {
        if let Trouble::Password(why) = &t {
            // The worker only knows the wrong one.
            self.workers.remove(&id);
            self.sign_in(id, why.clone());
        }
        self.trouble = Some((id, t));
    }

    // ---- Writing ----

    fn write(&mut self, ui: &mut Ui, mut d: Draft) {
        self.close_page(ui);
        if self.accounts.now.is_empty() {
            self.form = Some(Form::new(None));
            return;
        }
        if self.drafts.now.len() >= MOST_DRAFTS {
            return ui.toast(tr("There is no room for more drafts. Discard some first."));
        }
        if d.id == 0 {
            d.id = self.drafts.now.iter().map(|d| d.id).max().unwrap_or(0).max(rt::time::now_ms()) + 1;
        }
        self.page = Some(letter::Page::new(d));
    }

    /// The account that a new message is from.
    fn sender(&self) -> u64 {
        self.folder().map(|f| f.0).or(self.accounts.now.first().map(|a| a.id)).unwrap_or(0)
    }

    fn signed(&self, id: u64) -> String {
        let s = self.account(id).map_or("", |a| a.signature.trim_end());
        if s.is_empty() { String::new() } else { format!("\n\n-- \n{s}") }
    }

    fn fresh(&mut self, ui: &mut Ui, to: String, subject: String, text: String) {
        let account = self.sender();
        let text = format!("{text}{}", self.signed(account));
        self.write(ui, Draft { account, to, subject, text, ..Default::default() });
    }

    fn answer(&mut self, ui: &mut Ui, uid: u32, act: Act) {
        let (Some((id, folder)), Some((_, r))) = (self.folder(), self.open.as_ref().filter(|o| o.0 == uid)) else { return };
        let Some(me) = self.account(id).map(Account::me) else { return };
        let m = &r.mail;
        let from = m.head.from.first().map_or(String::new(), |a| a.full());
        let when = m.head.date.map_or(String::new(), |d| when(ui, d, true));
        let l: Letter = if act == Act::Forward {
            let to = m.head.to.iter().map(|a| a.full()).collect::<Vec<_>>().join(", ");
            let intro = format!(
                "{}\n{}: {from}\n{}: {when}\n{}: {}\n{}: {to}",
                tr("---- Forwarded message ----"),
                tr("From"),
                tr("Date"),
                tr("Subject"),
                m.head.subject,
                tr("To")
            );
            forward(m, &me, &intro)
        } else {
            reply(m, &me, act == Act::ReplyAll, &format!("{when}  {from}:"))
        };
        let mut d = Draft::of(&l, id);
        d.text = format!("{}{}", self.signed(id), d.text);
        d.id = rt::time::now_ms();
        if act != Act::Forward {
            d.origin = Some((folder, uid));
        }
        // The files of a message lie beside the draft until it is sent.
        for (i, (name, bytes)) in l.files.iter().enumerate() {
            let place = format!("{FOLDER}/parts/{}", d.id);
            let path = format!("{place}/{i}-{}", file_name(name));
            match std::fs::create_dir_all(&place).and_then(|()| std::fs::write(&path, bytes)) {
                Ok(()) => d.files.push((name.clone(), path)),
                Err(e) => return ui.toast(format!("{}: {e}", tr("Cannot save"))),
            }
        }
        self.write(ui, d);
    }

    fn keep_draft(&mut self) {
        let Some(p) = self.page.as_mut().filter(|p| p.is_changed()) else { return };
        let mut all = self.drafts.now.clone();
        match all.iter_mut().find(|d| d.id == p.draft.id) {
            Some(d) => *d = p.draft.clone(),
            None => all.push(p.draft.clone()),
        }
        p.saved = p.draft.clone();
        self.drafts.change(all);
    }

    fn close_page(&mut self, ui: &mut Ui) {
        let Some(p) = &self.page else { return };
        let is_known = self.drafts.now.iter().any(|d| d.id == p.draft.id);
        if !is_known && (p.is_empty() || !p.is_changed()) {
            let id = p.draft.id;
            self.page = None;
            return self.forget(id);
        }
        if p.is_changed() || !is_known {
            self.keep_draft();
            ui.toast(tr("The draft is kept"));
        }
        self.page = None;
    }

    /// Removes a draft and the files that lie beside it.
    fn forget(&mut self, id: u64) {
        if self.drafts.now.iter().any(|d| d.id == id) {
            let all = self.drafts.now.iter().filter(|d| d.id != id).cloned().collect();
            self.drafts.change(all);
        }
        let place = format!("{FOLDER}/parts/{id}");
        if std::fs::symlink_metadata(&place).is_ok_and(|m| m.is_dir()) {
            _ = std::fs::remove_dir_all(&place);
        }
    }

    fn send(&mut self, ui: &mut Ui, letter: Letter) {
        self.keep_draft();
        let Some(p) = self.page.take() else { return };
        let mut d = p.draft;
        // One that was not changed since it began is not in the list yet.
        if !self.drafts.now.iter().any(|o| o.id == d.id) {
            let mut all = self.drafts.now.clone();
            all.push(d.clone());
            self.drafts.change(all);
        }
        let sent = self.used(d.account, Use::Sent);
        let job = Sending { letter, sent, origin: d.origin.take(), draft: d.id };
        if self.ask(d.account, Job::Send(Box::new(job))) {
            self.sending.push(d.id);
            ui.toast(tr("Sending…"));
        }
    }

    // ---- What is done with a message ----

    fn act(&mut self, ui: &mut Ui, uid: u32, act: Act) {
        let Some((a, f)) = self.folder() else { return };
        match act {
            Act::Open => self.pick(uid),
            Act::Back => (self.picked, self.open) = (None, None),
            Act::Reply | Act::ReplyAll | Act::Forward => {
                if self.open.as_ref().is_some_and(|o| o.0 == uid) {
                    self.answer(ui, uid, act);
                } else {
                    // It has to be read first.
                    self.pick(uid);
                    self.then = Some(act);
                }
            }
            Act::Seen(on) => {
                if let Some(r) = self.row(uid).filter(|r| r.seen != on) {
                    r.seen = on;
                    self.count(if on { -1 } else { 1 });
                    self.ask(a, Job::Flag(f, uid, "\\Seen", on));
                }
            }
            Act::Flag(on) => {
                if let Some(r) = self.row(uid) {
                    r.flagged = on;
                    self.ask(a, Job::Flag(f, uid, "\\Flagged", on));
                }
            }
            Act::Move(to) => self.put(uid, Some(to)),
            Act::Remove => match self.used(a, Use::Trash).filter(|t| *t != f) {
                Some(trash) => {
                    self.put(uid, Some(trash));
                    ui.toast(tr("It is in the trash now."));
                }
                None => self.removing = Some(uid),
            },
        }
        ui.ctx.request_repaint();
    }

    fn put(&mut self, uid: u32, to: Option<String>) {
        let (Some((a, f)), Some(i)) = (self.folder(), self.rows.iter().position(|r| r.uid == uid)) else { return };
        if !self.rows.remove(i).seen {
            self.count(-1);
        }
        self.all = self.all.saturating_sub(1);
        if self.picked == Some(uid) {
            (self.picked, self.open) = (None, None);
        }
        self.ask(a, Job::Put(f, uid, to));
    }

    // ---- What one sees ----

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() || self.question.is_some() || self.removing.is_some() {
            return;
        }
        let narrow = kit::is_narrow(ui);
        if ui.ctx.input.take_shortcut('n') {
            return self.fresh(ui, String::new(), String::new(), String::new());
        }
        if ui.ctx.input.take_shortcut('f') {
            (self.searching, self.find_now) = (true, true);
            if narrow {
                (self.picked, self.open) = (None, None);
            }
        }
        if ui.ctx.input.take_shortcut('u') {
            self.refresh();
        }
        let here = self.rows.iter().position(|r| Some(r.uid) == self.picked);
        for (key, by) in [(Key::Down, 1), (Key::Up, -1)] {
            if !self.rows.is_empty() && !narrow && ui.ctx.input.take_key(key) {
                let to = here.map_or(0, |i| i.saturating_add_signed(by).min(self.rows.len() - 1));
                self.reveal = true;
                self.pick(self.rows[to].uid);
            }
        }
        if (self.searching || self.found.is_some() || narrow && self.picked.is_some()) && ui.ctx.take_escape() {
            if narrow && self.picked.is_some() {
                (self.picked, self.open) = (None, None);
            } else {
                self.end_search();
            }
        }
        let Some(uid) = self.picked.filter(|_| !self.typing) else { return };
        if ui.ctx.input.take_key(Key::Delete) {
            self.act(ui, uid, Act::Remove);
        }
        let shift = ui.ctx.input.modifiers.shift;
        if ui.ctx.input.take_shortcut('r') {
            self.act(ui, uid, if shift { Act::ReplyAll } else { Act::Reply });
        }
        if ui.ctx.input.take_shortcut('l') {
            self.act(ui, uid, Act::Forward);
        }
    }

    fn end_search(&mut self) {
        (self.searching, self.search) = (false, String::new());
        if self.found.take().is_some() {
            (self.picked, self.open) = (None, None);
            self.rows.clear();
            self.reload();
        }
    }

    fn search_field(&mut self, ui: &mut Ui, width: f32) {
        let r = ui.add(TextField::new(tr("Search this folder"), &mut self.search).search().width(width).max_length(200));
        if std::mem::take(&mut self.find_now) {
            ui.ctx.set_focus(Some(r.id));
        }
        self.typing |= r.focused;
        // The server searches, so only when the words are complete.
        if r.submitted(ui) && !self.search.trim().is_empty() {
            self.found = Some(self.search.trim().into());
            (self.picked, self.open) = (None, None);
            self.rows.clear();
            self.reload();
        } else if r.changed && self.search.is_empty() && self.found.is_some() {
            self.end_search();
        }
    }

    /// The folders of all accounts.
    fn folders(&mut self, ui: &mut Ui) {
        let (mut to, mut change, mut enter) = (None, None, None);
        ui.spacing = 2.0;
        Scroll::vertical().id("folders").insets(0.0, 12.0).show(ui, |ui| {
            for a in &self.accounts.now {
                ui.keyed(a.id, |ui| {
                    let r = Line { title: &a.address, icon: Some(icons::USER), ..Default::default() }.show(ui, "account");
                    if r.tooltip(ui, tr("Change the account")).clicked {
                        change = Some(a.id);
                    }
                    let Some(all) = self.boxes.get(&a.id) else {
                        let is_busy = self.workers.get(&a.id).is_some_and(|w| w.busy > 0);
                        let title = tr(if is_busy { "Connecting…" } else { "Sign in" });
                        if (Line { title, icon: Some(icons::SIGN_IN), depth: 1, ..Default::default() }).show(ui, "sign in").clicked && !is_busy {
                            enter = Some(a.id);
                        }
                        return;
                    };
                    for f in all {
                        let place = Place::Folder(a.id, f.raw.clone());
                        let end = if f.unread > 0 { f.unread.to_string() } else { String::new() };
                        let r = Line {
                            title: title(f),
                            icon: Some(icon(f.used)),
                            end: &end,
                            depth: 1,
                            selected: self.at.as_ref() == Some(&place),
                            ..Default::default()
                        };
                        if r.show(ui, &f.raw).clicked {
                            to = Some(place);
                        }
                    }
                });
                ui.space(6.0);
            }
            let end = self.drafts.now.len();
            let end = if end > 0 { end.to_string() } else { String::new() };
            let selected = self.at == Some(Place::Drafts);
            if (Line { title: tr("Not sent yet"), icon: Some(icons::PENCIL), end: &end, selected, ..Default::default() }).show(ui, "drafts").clicked {
                to = Some(Place::Drafts);
            }
        });
        if let Some(p) = to {
            self.turn_to(p);
        } else if let Some(id) = change {
            let a = self.accounts.now.iter().find(|a| a.id == id);
            self.form = a.map(|a| Form::new(Some((a, self.keys.get(id).unwrap_or(""), self.keys.is_kept(id)))));
        } else if let Some(id) = enter {
            self.trouble = None;
            self.ask(id, Job::Folders);
        } else {
            return;
        }
        ui.ctx.request_repaint();
    }

    fn place_name(&self) -> &str {
        match &self.at {
            Some(Place::Drafts) => tr("Not sent yet"),
            Some(Place::Folder(a, raw)) => self.boxes.get(a).and_then(|b| b.iter().find(|f| f.raw == *raw)).map_or("", title),
            None => tr("Mail"),
        }
    }

    /// The list of messages. `menu`: the folders are in a menu above it.
    fn list(&mut self, ui: &mut Ui, menu: bool) {
        ui.spacing = 6.0;
        if menu {
            let name = short(self.place_name(), 24);
            MenuButton::new(name).icon(icons::FOLDER).menu_width(280.0).show(ui, |ui| {
                let lines = self.accounts.now.iter().map(|a| 1 + self.boxes.get(&a.id).map_or(1, Vec::len)).sum::<usize>() + 1;
                let height = (34.0 * lines as f32 + 8.0 * self.accounts.now.len() as f32 + 12.0).min(340.0);
                let r = rect(ui.cursor().x, ui.cursor().y, ui.available_width(), height);
                let was = self.at.clone();
                ui.at(ui.id().with("in"), r, |ui| self.folders(ui));
                ui.allocate(r.size());
                if self.at != was || self.form.is_some() || self.question.is_some() {
                    ui.close_popover();
                }
            });
        }
        if self.searching || self.found.is_some() || !kit::is_narrow(ui) && self.folder().is_some() {
            let width = ui.available_width();
            self.search_field(ui, width);
        }
        if self.at == Some(Place::Drafts) {
            return self.draft_list(ui);
        }
        if self.rows.is_empty() {
            if self.waiting || self.at.is_none() && self.workers.values().any(|w| w.busy > 0) {
                ui.space(40.0);
                ui.row_centered(|ui| ui.spinner());
            } else if self.found.is_some() {
                if kit::empty(ui, icons::SEARCH, tr("Nothing found."), "", Some(tr("Show all"))) {
                    self.end_search();
                }
            } else if self.folder().is_some() && self.trouble.is_none() {
                kit::empty(ui, icons::INBOX, tr("There are no messages here"), "", None);
            }
            return;
        }
        let scroll = Scroll::vertical().id(("rows", self.place_name().to_owned())).insets(0.0, 12.0);
        ui.spacing = 2.0;
        let here = self.rows.iter().position(|r| Some(r.uid) == self.picked);
        if let Some(i) = here.filter(|_| std::mem::take(&mut self.reveal)) {
            let (top, view) = (i as f32 * (ROW + ui.spacing), ui.available_height());
            let y = scroll.offset(ui).y;
            if top < y || top + ROW > y + view - 12.0 {
                scroll.scroll_to(ui, vec2(0.0, (top - 0.4 * view).max(0.0)));
            }
        }
        let is_sent = self.folder().is_some_and(|(a, f)| self.used(a, Use::Sent) == Some(f));
        let has_more = self.found.is_none() && self.rows.len() < self.all;
        let (mut did, mut older) = (None, false);
        let moves = self.folder().map(|(a, f)| self.moves(a, &f)).unwrap_or_default();
        scroll.show_rows(ui, ROW, self.rows.len() + usize::from(has_more), |ui, range| {
            for i in range {
                let Some(m) = self.rows.get(i) else {
                    ui.row_centered(|ui| {
                        if self.waiting {
                            ui.spinner();
                        } else {
                            older = ui.button(tr("Show older messages")).clicked;
                        }
                    });
                    continue;
                };
                let r = row(ui, m, self.picked == Some(m.uid), is_sent);
                if r.clicked {
                    did = Some((m.uid, Act::Open));
                }
                if let Some(act) = r.context_menu(ui, |ui| reader::menu(ui, m.seen, m.flagged, &moves)).flatten() {
                    did = Some((m.uid, act));
                }
            }
        });
        if let (true, Some((a, f))) = (older, self.folder()) {
            self.waiting = self.ask(a, Job::List(f, self.rows.len()));
        }
        if let Some((uid, act)) = did {
            self.act(ui, uid, act);
        }
    }

    /// Where a message of a folder can go.
    fn moves(&self, account: u64, from: &str) -> Vec<(String, String)> {
        let all = self.boxes.get(&account).map(Vec::as_slice).unwrap_or_default();
        all.iter().filter(|f| f.raw != from && f.used != Use::Drafts).take(12).map(|f| (f.raw.clone(), short(title(f), 30))).collect()
    }

    fn draft_list(&mut self, ui: &mut Ui) {
        if self.drafts.now.is_empty() {
            kit::empty(ui, icons::PENCIL, tr("Nothing is being written"), tr("A message that is not sent yet stays here, on this computer."), None);
            return;
        }
        let mut open = None;
        ui.spacing = 2.0;
        Scroll::vertical().id("drafts").insets(0.0, 12.0).show(ui, |ui| {
            for d in self.drafts.now.iter().rev() {
                let subject = if d.subject.is_empty() { tr("(no subject)") } else { &d.subject };
                let to = if d.to.is_empty() { tr("(nobody yet)") } else { &d.to };
                let end = if self.sending.contains(&d.id) { tr("Sending…") } else { "" };
                if (Line { icon: Some(icons::PENCIL), title: subject, detail: to, end, ..Default::default() }).show(ui, d.id).clicked && end.is_empty() {
                    open = Some(d.clone());
                }
            }
        });
        if let Some(d) = open {
            self.write(ui, d);
            ui.ctx.request_repaint();
        }
    }

    fn page(&mut self, ui: &mut Ui, narrow: bool) {
        let Some(uid) = self.picked else {
            if !self.rows.is_empty() {
                kit::empty(ui, icons::MAIL_OPEN, tr("No message is chosen"), tr("Choose one in the list."), None);
            }
            return;
        };
        let (seen, flagged) = self.rows.iter().find(|r| r.uid == uid).map_or((true, false), |r| (r.seen, r.flagged));
        let moves = self.folder().map(|(a, f)| self.moves(a, &f)).unwrap_or_default();
        let act = match &mut self.open {
            Some((u, r)) if *u == uid => r.show(ui, narrow, (seen, flagged), &moves),
            _ => {
                let mut back = false;
                if narrow {
                    ui.padded(12.0, |ui| back = tool(ui, icons::CHEVRON_LEFT, tr("Back")));
                }
                if self.trouble.is_none() {
                    ui.space(60.0);
                    ui.row_centered(|ui| ui.spinner());
                }
                back.then_some(Act::Back)
            }
        };
        if let Some(act) = act {
            self.act(ui, uid, act);
        }
    }

    /// Accounts are set up, passwords are asked for.
    fn questions(&mut self, ui: &mut Ui) {
        if let Some(q) = &mut self.question {
            let id = q.account;
            match q.show(ui) {
                Some(Some((password, keep))) => {
                    self.question = None;
                    self.trouble = None;
                    self.know(ui, id, Some(&password), keep);
                    self.ask(id, Job::Folders);
                    if self.folder().is_some_and(|f| f.0 == id) {
                        self.reload();
                    }
                }
                Some(None) => self.question = None,
                None => {}
            }
        }
        if let Some(uid) = self.removing {
            let mut open = true;
            let answer = ui.alert(&mut open, tr("Remove the message for good?"), tr("It cannot be brought back."), &[tr("Remove"), tr("Keep it")]);
            if answer.is_some() || !open {
                self.removing = None;
            }
            if answer == Some(0) {
                self.put(uid, None);
            }
        }
        if self.leaving {
            let text = tr("A message is still being sent. If Mail closes now, nobody knows whether it arrives. The draft stays.");
            if ui.alert(&mut self.leaving, tr("Close Mail?"), text, &[tr("Close anyway"), tr("Wait")]) == Some(0) {
                std::process::exit(0);
            }
        }
    }

    fn know(&mut self, ui: &mut Ui, id: u64, password: Option<&str>, keep: bool) {
        self.workers.remove(&id);
        if let Err(e) = self.keys.set(FOLDER, id, password, keep) {
            ui.toast(format!("{} {e}", tr("The password could not be kept:")));
        }
    }

    fn set_up(&mut self, ui: &mut Ui, done: setup::Done) {
        self.form = None;
        let mut all = self.accounts.now.clone();
        match done {
            setup::Done::Cancel => return,
            setup::Done::Save(mut a, password, keep) => {
                let id = if a.id == 0 { all.iter().map(|a| a.id).max().unwrap_or(0) + 1 } else { a.id };
                a.id = id;
                let room = all.len() < MOST_ACCOUNTS;
                match all.iter_mut().find(|o| o.id == id) {
                    Some(o) => *o = *a,
                    None if room => all.push(*a),
                    None => return ui.toast(tr("There is no room for more accounts.")),
                }
                self.accounts.change(all);
                self.know(ui, id, Some(password.as_str()).filter(|p| !p.is_empty()), keep);
                self.boxes.remove(&id);
                self.trouble = None;
                if self.folder().is_none_or(|f| f.0 == id) {
                    self.at = None;
                }
                self.ask(id, Job::Folders);
            }
            setup::Done::Remove(id) => {
                all.retain(|a| a.id != id);
                self.accounts.change(all);
                self.know(ui, id, None, false);
                self.boxes.remove(&id);
                self.trouble = None;
                if self.folder().is_some_and(|f| f.0 == id) {
                    (self.at, self.picked, self.open) = (None, None, None);
                    self.rows.clear();
                }
            }
        }
        ui.ctx.request_repaint();
    }

    /// Looks for new messages from time to time.
    fn look(&mut self, ui: &mut Ui) {
        let since = rt::time::uptime_ms().saturating_sub(self.looked);
        if self.folder().is_some() && since >= AGAIN.as_millis() as u64 && self.workers.values().all(|w| w.busy == 0) {
            self.looked = rt::time::uptime_ms();
            // A long list that somebody reads stays as it is.
            if self.found.is_none() && self.rows.len() <= imap::PAGE {
                self.reload();
            }
            for id in self.boxes.keys().copied().collect::<Vec<_>>() {
                if self.workers.contains_key(&id) {
                    self.ask(id, Job::Folders);
                }
            }
        }
        if !self.workers.is_empty() {
            ui.ctx.request_repaint_after(AGAIN);
        }
    }

    fn show_trouble(&mut self, ui: &mut Ui) {
        let Some((id, t)) = &self.trouble else { return };
        let (id, text, address) = (*id, t.text(), self.account(*id).map_or("", |a| a.address.as_str()).to_owned());
        if Banner::error(address).text(text).action(tr("Try again")).show(ui) {
            self.trouble = None;
            self.ask(id, Job::Folders);
            self.reload();
            ui.ctx.request_repaint();
        }
    }
}

/// The name of a folder. Those that every mailbox has are in the language of the user.
fn title(f: &Folder) -> &str {
    match f.used {
        Use::Inbox => tr("Inbox"),
        Use::Drafts => tr("Drafts"),
        Use::Sent => tr("Sent"),
        Use::Archive => tr("Archive"),
        Use::Junk => tr("Junk"),
        Use::Trash => tr("Trash"),
        Use::Other => &f.name,
    }
}

fn icon(u: Use) -> Icon {
    match u {
        Use::Inbox => icons::INBOX,
        Use::Drafts => icons::DOCUMENT,
        Use::Sent => icons::SEND,
        Use::Archive => icons::ARCHIVE,
        Use::Junk => icons::SHIELD_ALERT,
        Use::Trash => icons::TRASH,
        Use::Other => icons::FOLDER,
    }
}

/// When something was: the time today, or else the day. `long` has both.
fn when(ui: &Ui, unix: i64, long: bool) -> String {
    let offset = rt::time::local_secs() as i64 - (rt::time::now_ms() / 1000) as i64;
    let local = unix + offset;
    let day = Date::from_days(local.div_euclid(86400));
    let time = || clock(local.max(0) as u64);
    if long {
        format!("{} {}", day_text(&ui.ctx.theme.words.calendar, day), time())
    } else if day == today() {
        time()
    } else {
        day_text(&ui.ctx.theme.words.calendar, day)
    }
}

fn clock(local: u64) -> String {
    let (_, _, _, h, m, _) = rt::time::civil(local);
    format!("{h:02}:{m:02}")
}

/// A message in the list.
fn row(ui: &mut Ui, m: &Row, picked: bool, is_sent: bool) -> alovira::Response {
    let id = ui.id().with(("message", m.uid));
    let r = ui.allocate_response(id, vec2(ui.available_width(), ROW), Sense::Press);
    ui.focusable(&r);
    let (s, corners) = (ui.surface, Corners::Round(10.0));
    if picked || r.hovered {
        ui.painter().fill(r.rect, corners, if picked { s.strong_fill() } else { s.fill() });
    }
    let accent = ui.ctx.theme.accent.lerp(Color::WHITE, 0.35 * s.darkness);
    let (x, right, top) = (r.rect.min.x + 22.0, r.rect.max.x - 12.0, r.rect.min.y + 9.0);
    if !m.seen {
        ui.painter().fill(Rect::from_center_size(vec2(r.rect.min.x + 11.0, top + 10.0), vec2(8.0, 8.0)), Corners::Capsule, accent);
    }
    let who = if is_sent { &m.head.to } else { &m.head.from };
    let who = who.first().map_or(tr("(unknown)"), |a| a.title());
    let subject = if m.head.subject.is_empty() { tr("(no subject)") } else { &m.head.subject };
    let day = m.head.date.map_or(String::new(), |d| when(ui, d, false));
    let small = ui.ctx.theme.caption().max_lines(1);
    let day = ui.layout_text(&day, &small, None);
    let body = ui.ctx.theme.body().max_lines(1);
    let weight = |t: TextStyle| if m.seen { t } else { t.weight(Weight::Semibold) };
    let who_text = ui.layout_text(who, &weight(body), Some((right - x - day.size.x - 10.0).max(20.0)));
    ui.painter().text(vec2(x, top), &who_text, s.text());
    ui.painter().text(vec2(right - day.size.x, top + 0.5 * (who_text.size.y - day.size.y)), &day, s.secondary());
    let below = top + who_text.size.y + 4.0;
    let mut end = right;
    for (on, icon, ink) in
        [(m.flagged, icons::FLAG_SOLID, Color::hex(0xff9500)), (m.head.has_parts, icons::ATTACH, s.secondary()), (m.answered, icons::REPLY, s.secondary())]
    {
        if on {
            ui.painter().icon(vec2(end - 7.0, below + 8.0), 14.0, icon, ink);
            end -= 20.0;
        }
    }
    let line = ui.layout_text(subject, &small, Some((end - x - 4.0).max(20.0)));
    ui.painter().text(vec2(x, below), &line, if m.seen { s.secondary() } else { s.text() });
    ui.focus_ring(id, r.rect.shrink(2.0), corners);
    ui.describe(|| AccessNode::new(id, Role::ListItem, r.rect, format!("{who}: {subject}")).selected(picked));
    r
}

/// What a link such as `mailto:a@b.c?subject=Hello` asks for: to whom, subject and text.
fn mailto(link: &str) -> Option<(String, String, String)> {
    let rest = link.get(..7).filter(|s| s.eq_ignore_ascii_case("mailto:")).map(|_| &link[7..])?;
    let (to, query) = rest.split_once('?').unwrap_or((rest, ""));
    let plain = |s: &str| code::decode(&from_percent(s.as_bytes()), None);
    // Nothing else, such as files or hidden copies, comes from a link.
    let get = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0.eq_ignore_ascii_case(name)).map(|p| plain(p.1)).unwrap_or_default();
    Some((code::clean(&plain(to)), code::clean(&get("subject")), get("body").replace("\r\n", "\n")))
}

struct Window {
    post: Post,
    link: Option<String>,
}

impl Program for Window {
    fn setup(&mut self, _: &mut Context) {
        if !self.post.accounts.is_broken() {
            self.post.start();
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let p = &mut self.post;
        if p.accounts.is_broken() || p.drafts.is_broken() || p.form.is_some() || p.page.is_some() || p.accounts.now.is_empty() {
            return;
        }
        p.keys(ui);
        p.typing = false;
        if p.page.is_some() {
            return;
        }
        let narrow = kit::is_narrow(ui);
        ui.row_right(|ui| {
            more(ui, tr("More"), 220.0, |ui| {
                if ui.add(MenuItem::new(tr("Look for new mail")).icon(icons::REFRESH).shortcut("Ctrl+U")).clicked {
                    p.refresh();
                }
                if ui.add(MenuItem::new(tr("Add an account…")).icon(icons::USER_PLUS)).clicked {
                    p.form = Some(Form::new(None));
                }
            });
            if narrow {
                if tool(ui, icons::PENCIL, tr("New message (Ctrl+N)")) {
                    p.fresh(ui, String::new(), String::new(), String::new());
                }
                if p.picked.is_none() && p.folder().is_some() && tool(ui, icons::SEARCH, tr("Search this folder")) {
                    if p.searching {
                        p.end_search();
                    } else {
                        (p.searching, p.find_now) = (true, true);
                    }
                }
            } else {
                if ui.add(Button::new(tr("New message")).icon(icons::PENCIL).prominent()).tooltip(ui, "Ctrl+N").clicked {
                    p.fresh(ui, String::new(), String::new(), String::new());
                }
                if tool(ui, icons::REFRESH, tr("Look for new mail")) {
                    p.refresh();
                }
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        let p = &mut self.post;
        if p.accounts.show_broken(ui) || p.drafts.show_broken(ui) {
            return;
        }
        p.listen(ui);
        if !p.accounts.now.is_empty()
            && let Some((to, subject, text)) = self.link.take().and_then(|l| mailto(&l))
        {
            p.fresh(ui, to, subject, text);
        }
        let (id, mut all) = (ui.id(), ui.available());
        if p.accounts.trouble().or(p.drafts.trouble()).is_some() || p.trouble.is_some() && p.form.is_none() && p.page.is_none() {
            let head = ui.at(id.with("trouble"), all.shrink(12.0), |ui| {
                ui.spacing = 8.0;
                p.accounts.show_trouble(ui);
                p.drafts.show_trouble(ui);
                if p.form.is_none() && p.page.is_none() {
                    p.show_trouble(ui);
                }
            });
            all.min.y = head.rect.max.y;
        }
        let narrow = kit::is_narrow(ui);
        if let Some(form) = &mut p.form {
            if let Some(done) = ui.at(id.with("form"), all, |ui| form.show(ui)).inner {
                p.set_up(ui, done);
            }
        } else if let Some(page) = &mut p.page {
            let before = page.draft.clone();
            let done = ui.at(id.with("letter"), all, |ui| page.show(ui, &p.accounts.now, narrow)).inner;
            let now = rt::time::uptime_ms();
            if page.draft != before {
                p.typed = now;
            }
            match done {
                Some(letter::Done::Send(l)) => p.send(ui, *l),
                Some(letter::Done::Close) => p.close_page(ui),
                Some(letter::Done::Discard) => {
                    let id = page.draft.id;
                    p.page = None;
                    p.forget(id);
                }
                None if page.is_changed() && now >= p.typed + PAUSE => p.keep_draft(),
                None if page.is_changed() => ui.ctx.request_repaint_after(Duration::from_millis(p.typed + PAUSE - now + 10)),
                None => {}
            }
            if p.page.is_none() {
                ui.ctx.request_repaint();
            }
        } else if p.accounts.now.is_empty() {
            let text = tr("Add the account that you have with a mail provider. Mail only talks to its servers, and always encrypted.");
            if ui.at(id.with("none"), all, |ui| kit::empty(ui, icons::MAIL, tr("No mail account yet"), text, Some(tr("Add an account…")))).inner {
                p.form = Some(Form::new(None));
                ui.ctx.request_repaint();
            }
        } else {
            let wide = all.width() >= 860.0;
            if narrow && p.picked.is_some() {
                ui.at(id.with("page"), all, |ui| p.page(ui, true));
            } else {
                let mut x = all.min.x;
                if wide {
                    ui.at(id.with("folders"), rect(x + 8.0, all.min.y + 8.0, kit::SIDE, all.height() - 8.0), |ui| p.folders(ui));
                    x += kit::SIDE + 8.0;
                }
                let alone = narrow || p.at == Some(Place::Drafts);
                let width = if alone { all.max.x - x } else { LIST };
                ui.at(id.with("list"), rect(x + 8.0, all.min.y + 8.0, width - 16.0, all.height() - 8.0), |ui| p.list(ui, !wide));
                if !alone {
                    ui.at(id.with("page"), rect(x + width, all.min.y, all.max.x - x - width, all.height()), |ui| p.page(ui, false));
                }
            }
        }
        p.questions(ui);
        p.look(ui);
    }

    fn system_event(&mut self, _: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::FOCUS && self.post.page.is_none() {
            self.post.accounts.look_again();
            self.post.drafts.look_again();
        }
        false
    }

    fn close_requested(&mut self, _: &mut Context) -> bool {
        let p = &mut self.post;
        p.keep_draft();
        if !p.sending.is_empty() {
            p.leaving = true;
            return false;
        }
        p.accounts.may_close() && p.drafts.may_close()
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a.starts_with("--")) {
        std::process::exit(command::run(&args));
    }
    App::new("Mail").size(1040.0, 660.0).run_program(Window { post: Post::new(), link: args.into_iter().next() });
}
