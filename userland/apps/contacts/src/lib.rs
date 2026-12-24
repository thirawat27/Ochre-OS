//! Contacts: people with their numbers, mail addresses and birthdays, kept in `/home/.contacts`.
//! vCard files bring them from and to other programs.
//!
//! `contacts FILE.vcf` asks whether to add the people of a file. From a terminal:
//! `contacts --list [WORDS]`, `contacts --import FILE`, `contacts --export FILE`.

mod form;
mod person;
mod vcard;

use abi::ev;
use alovira::access::{AccessNode, Role};
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{FileDialog, Key, icons, kit};
use notepad::parts::{more, tool};
use notepad::words;
use notes::keep::{Kept, today};

use form::{Done, Form};
use person::{Birthday, FILE, MAX_PEOPLE, Person};

/// Width of the list beside a person.
const LIST: f32 = 280.0;
const ROW: f32 = 52.0;
/// A birthday is announced this many days before.
const SOON: i64 = 14;

fn log(s: &str) {
    rt::log(&format!("contacts: {s}"));
}

fn keep() -> Kept<Vec<Person>> {
    let read = |t: &str| {
        let r = person::read(t);
        let count = r.items.len();
        (r.items, r.bad, count)
    };
    Kept::new("contacts", FILE, read, |all| person::write(all))
}

/// Reads the people of a vCard file, or tells why that does not work.
fn read_cards(path: &str) -> Result<Vec<Person>, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > vcard::MOST {
        return Err(tr("The file is too large.").into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let all = vcard::read(&String::from_utf8_lossy(&bytes));
    if all.is_empty() { Err(tr("There are no contacts in this file.").into()) } else { Ok(all) }
}

/// Adds the people who are not there yet. Returns the new list and how many were added.
fn merge(old: &[Person], new: Vec<Person>) -> (Vec<Person>, usize) {
    let mut all = old.to_vec();
    let mut next = all.iter().map(|p| p.id + 1).max().unwrap_or(0);
    for p in new {
        if all.len() < MAX_PEOPLE && !all.iter().any(|o| o.is_same(&p)) {
            all.push(Person { id: next, ..p });
            next += 1;
        }
    }
    let added = all.len() - old.len();
    person::sort(&mut all);
    (all, added)
}

struct Book {
    kept: Kept<Vec<Person>>,
    /// The places of the people in the list.
    shown: Vec<usize>,
    picked: Option<u64>,
    form: Option<Form>,
    search: String,
    /// A narrow window shows the field to search with.
    searching: bool,
    /// A text field had the keyboard in the last frame.
    typing: bool,
    find_now: bool,
    /// The list scrolls to the chosen person.
    reveal: bool,
    /// The people of a file that the user has not taken yet.
    offered: Option<Vec<Person>>,
    error: Option<(String, String)>,
}

impl Book {
    fn new(file: Option<&String>) -> Self {
        let kept = keep();
        log(&format!("ready with {} contacts", kept.now.len()));
        let mut b = Self {
            kept,
            shown: Vec::new(),
            picked: None,
            form: None,
            search: String::new(),
            searching: false,
            typing: false,
            find_now: false,
            reveal: false,
            offered: None,
            error: None,
        };
        b.arrange();
        if let Some(path) = file {
            b.offer(path);
        }
        b
    }

    fn arrange(&mut self) {
        let all = &self.kept.now;
        self.shown = (0..all.len()).filter(|i| all[*i].fits(&self.search)).collect();
        if self.person().is_none() {
            self.picked = None;
        }
    }

    fn person(&self) -> Option<&Person> {
        self.kept.now.iter().find(|p| Some(p.id) == self.picked)
    }

    fn offer(&mut self, path: &str) {
        match read_cards(path) {
            Ok(all) => self.offered = Some(all),
            Err(e) => self.error = Some((tr("Cannot import").into(), format!("{path}\n{e}"))),
        }
    }

    fn import(&mut self, ui: &mut Ui, new: Vec<Person>) {
        let count = new.len();
        let (all, added) = merge(&self.kept.now, new);
        if added > 0 {
            self.kept.change(all);
            self.arrange();
        }
        log(&format!("imported {added} of {count}"));
        let old = count - added;
        let more = if old == 0 { String::new() } else { format!("  {} {old}", tr("Left out (already there or no room):")) };
        ui.toast(format!("{} {added}{more}", tr("Contacts added:")));
    }

    fn export(&mut self, ui: &mut Ui, path: &str, one: bool) {
        let people: Vec<&Person> = if one { self.person().into_iter().collect() } else { self.kept.now.iter().collect() };
        let count = people.len();
        match std::fs::write(path, vcard::write(people)) {
            Ok(()) => {
                log(&format!("exported {count}"));
                ui.toast(format!("{} {path}", tr("Saved as")));
            }
            Err(e) => self.error = Some((tr("Cannot save").into(), format!("{path}\n{e}"))),
        }
    }

    fn ask_export(&self, ui: &mut Ui, one: bool) {
        let name = if one { self.person().map_or("", Person::title) } else { "contacts" };
        let name: String = name.chars().map(|c| if "/\\:*?\"<>|".contains(c) { '-' } else { c }).collect();
        let ask = FileDialog::save(if one { "one" } else { "all" }).title(tr("Export")).kind("vCard", &["vcf"]);
        ui.ctx.choose_files(ask.starts_in("/home/Documents").file_name(format!("{name}.vcf")));
    }

    fn ask_import(ui: &mut Ui) {
        ui.ctx.choose_files(FileDialog::open("import").title(tr("Import")).kind("vCard", &["vcf"]).starts_in("/home"));
    }

    /// Takes the answers of the windows to choose files with.
    fn files(&mut self, ui: &mut Ui) {
        for name in ["import", "one", "all"] {
            let Some(path) = ui.ctx.chosen_files(name).and_then(|f| f.into_iter().next()) else { continue };
            let path = path.to_string_lossy();
            if name == "import" {
                match read_cards(&path) {
                    Ok(all) => self.import(ui, all),
                    Err(e) => self.error = Some((tr("Cannot import").into(), format!("{path}\n{e}"))),
                }
            } else {
                self.export(ui, &path, name == "one");
            }
        }
    }

    fn add(&mut self, ui: &mut Ui) {
        if self.kept.now.len() >= MAX_PEOPLE {
            ui.toast(tr("There is no room for more contacts."));
        } else if self.form.is_none() {
            self.form = Some(Form::new(None, &ui.ctx.theme.words.calendar));
        }
    }

    fn edit(&mut self, ui: &Ui) {
        self.form = self.person().map(|p| Form::new(Some(p), &ui.ctx.theme.words.calendar));
    }

    fn store(&mut self, p: Person) {
        let mut all = self.kept.now.clone();
        let id = if p.id == form::NEW { all.iter().map(|o| o.id + 1).max().unwrap_or(0) } else { p.id };
        all.retain(|o| o.id != id);
        all.push(Person { id, ..p });
        person::sort(&mut all);
        self.kept.change(all);
        self.picked = Some(id);
        // The new one may not be among those that were found.
        self.search.clear();
        self.reveal = true;
        self.arrange();
    }

    fn remove(&mut self, ui: &mut Ui, id: u64) {
        let near = self.shown.iter().position(|i| self.kept.now[*i].id == id);
        let mut all = self.kept.now.clone();
        all.retain(|p| p.id != id);
        self.kept.change(all);
        self.arrange();
        if self.picked.is_none() && !kit::is_narrow(ui) {
            self.picked = near.and_then(|n| self.shown.get(n).or(self.shown.last())).map(|i| self.kept.now[*i].id);
        }
        ui.toast(tr("Removed. Ctrl+Z brings it back."));
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() || self.form.is_some() || self.kept.is_broken() {
            return;
        }
        if ui.ctx.input.take_shortcut('n') {
            self.add(ui);
        }
        if ui.ctx.input.take_shortcut('f') {
            (self.searching, self.find_now) = (true, true);
            if kit::is_narrow(ui) {
                self.picked = None;
            }
        }
        // The arrows go through the list while one searches as well.
        let here = self.shown.iter().position(|i| Some(self.kept.now[*i].id) == self.picked);
        for (key, by) in [(Key::Down, 1), (Key::Up, -1)] {
            if !self.shown.is_empty() && !kit::is_narrow(ui) && ui.ctx.input.take_key(key) {
                let to = here.map_or(0, |i| i.saturating_add_signed(by).min(self.shown.len() - 1));
                (self.picked, self.reveal) = (Some(self.kept.now[self.shown[to]].id), true);
            }
        }
        if (self.searching || !self.search.is_empty() || kit::is_narrow(ui) && self.picked.is_some()) && ui.ctx.take_escape() {
            if kit::is_narrow(ui) && self.picked.is_some() {
                self.picked = None;
            } else {
                self.end_search();
            }
        }
        if self.typing {
            return;
        }
        if ui.ctx.input.take_shortcut('z') && self.kept.undo() {
            self.arrange();
        }
        if let Some(id) = self.picked {
            if ui.ctx.input.take_shortcut('e') {
                self.edit(ui);
            }
            if ui.ctx.input.take_key(Key::Delete) {
                self.remove(ui, id);
            }
        }
    }

    fn end_search(&mut self) {
        (self.searching, self.search, self.reveal) = (false, String::new(), true);
        self.arrange();
    }

    fn search_field(&mut self, ui: &mut Ui, width: f32) {
        let r = ui.add(TextField::new(tr("Search contacts"), &mut self.search).search().width(width).max_length(100));
        if std::mem::take(&mut self.find_now) {
            ui.ctx.set_focus(Some(r.id));
        }
        self.typing |= r.focused;
        if r.changed {
            self.arrange();
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        if self.shown.is_empty() {
            if self.search.is_empty() {
                let text = tr("Add the first person, or import a vCard file from a phone or a mail program.");
                if kit::empty(ui, icons::USER, tr("No contacts yet"), text, Some(tr("New contact"))) {
                    self.add(ui);
                }
            } else if kit::empty(ui, icons::SEARCH, tr("Nothing found."), "", Some(tr("Show all"))) {
                self.end_search();
            }
            return;
        }
        let now = today();
        let mut did = None;
        ui.spacing = 2.0;
        let scroll = Scroll::vertical().id("people").insets(0.0, 12.0);
        let here = self.shown.iter().position(|i| Some(self.kept.now[*i].id) == self.picked);
        if let Some(i) = here.filter(|_| std::mem::take(&mut self.reveal)) {
            let (top, view) = (i as f32 * (ROW + ui.spacing), ui.available_height());
            let y = scroll.offset(ui).y;
            if top < y || top + ROW > y + view - 12.0 {
                scroll.scroll_to(ui, vec2(0.0, (top - 0.4 * view).max(0.0)));
            }
        }
        scroll.show_rows(ui, ROW, self.shown.len(), |ui, rows| {
            for i in rows {
                let p = &self.kept.now[self.shown[i]];
                let r = row(ui, p, self.picked == Some(p.id), now);
                if r.clicked {
                    did = Some((p.id, Act::Open));
                }
                r.context_menu(ui, |ui| {
                    if let Some(a) = menu(ui, p) {
                        did = Some((p.id, a));
                    }
                });
            }
        });
        if let Some((id, act)) = did {
            self.act(ui, id, act);
        }
    }

    fn act(&mut self, ui: &mut Ui, id: u64, act: Act) {
        if act != Act::Remove {
            self.picked = Some(id);
        }
        match act {
            Act::Open => {}
            Act::Edit => self.edit(ui),
            Act::Export => self.ask_export(ui, true),
            Act::Remove => self.remove(ui, id),
        }
        ui.ctx.request_repaint();
    }

    fn page(&mut self, ui: &mut Ui, narrow: bool) {
        let Some(p) = self.person() else {
            if !self.shown.is_empty() {
                kit::empty(ui, icons::USER, tr("Nobody is chosen"), tr("Choose somebody in the list."), None);
            }
            return;
        };
        let names = ui.ctx.theme.words.calendar;
        let mut act = None;
        let mut back = false;
        Scroll::vertical().id(("page", p.id)).content_width(kit::PAGE).show(ui, |ui| {
            ui.padded(if narrow { 14.0 } else { 24.0 }, |ui| {
                ui.row(|ui| {
                    if narrow {
                        back = tool(ui, icons::CHEVRON_LEFT, tr("Back"));
                    }
                    ui.row_right(|ui| {
                        if tool(ui, icons::TRASH, tr("Remove")) {
                            act = Some(Act::Remove);
                        }
                        if tool(ui, icons::SHARE, tr("Export…")) {
                            act = Some(Act::Export);
                        }
                        if ui.add(Button::new(tr("Edit")).icon(icons::PENCIL)).tooltip(ui, "Ctrl+E").clicked {
                            act = Some(Act::Edit);
                        }
                    });
                });
                ui.row_centered(|ui| ui.add(Avatar::new(p.title()).diameter(84.0)));
                let width = ui.available_width();
                let title = ui.layout_text(&words::spaced(p.title()), &ui.ctx.theme.title(), Some(width));
                let company =
                    (p.title() != p.company && !p.company.is_empty()).then(|| ui.layout_text(&words::spaced(&p.company), &ui.ctx.theme.body(), Some(width)));
                let s = ui.surface;
                for (l, ink) in [Some((title, s.text())), company.map(|c| (c, s.secondary()))].into_iter().flatten() {
                    let r = ui.allocate(vec2(width, l.size.y));
                    ui.painter().text_centered(r, &l, ink, 1.0);
                }
                ui.space(8.0);
                ui.spacing = 2.0;
                for phone in &p.phones {
                    fact(ui, icons::PHONE, tr("Phone"), phone);
                }
                for mail in &p.mails {
                    fact(ui, icons::MAIL, tr("E-mail"), mail);
                }
                if let Some(b) = p.birthday {
                    fact(ui, icons::CAKE, tr("Birthday"), &birthday_text(&names, b, today()));
                }
                for (icon, name, text) in [(icons::LOCATION, "Address", &p.address), (icons::NOTE, "Note", &p.note)] {
                    if !text.is_empty() {
                        fact(ui, icon, tr(name), text);
                    }
                }
            });
        });
        let id = p.id;
        if back {
            self.picked = None;
            ui.ctx.request_repaint();
        }
        if let Some(act) = act {
            self.act(ui, id, act);
        }
    }

    fn questions(&mut self, ui: &mut Ui) {
        if let Some(all) = &self.offered {
            let mut open = true;
            let text = format!("{} {}", tr("People in the file:"), all.len());
            let answer = ui.alert(&mut open, tr("Add these contacts?"), &text, &[tr("Cancel"), tr("Add")]);
            if answer == Some(1) {
                if let Some(all) = self.offered.take() {
                    self.import(ui, all);
                }
            } else if answer.is_some() || !open {
                self.offered = None;
            }
        }
        if let Some((title, text)) = &self.error {
            let mut open = true;
            if ui.alert(&mut open, title, text, &[tr("OK")]).is_some() || !open {
                self.error = None;
            }
        }
    }
}

/// What the user does with a person.
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Open,
    Edit,
    Export,
    Remove,
}

fn copy(ui: &mut Ui, text: &str) {
    ui.ctx.command(Command::Copy(text.into()));
    ui.toast(tr("Copied to the clipboard"));
}

fn menu(ui: &mut Ui, p: &Person) -> Option<Act> {
    let mut act = None;
    for (icon, name, all) in [(icons::PHONE, "Copy number", &p.phones), (icons::MAIL, "Copy e-mail", &p.mails)] {
        if let Some(first) = all.first()
            && ui.add(MenuItem::new(tr(name)).icon(icon)).clicked
        {
            copy(ui, first);
        }
    }
    for (icon, name, what) in [(icons::PENCIL, "Edit…", Act::Edit), (icons::SHARE, "Export…", Act::Export)] {
        if ui.add(MenuItem::new(tr(name)).icon(icon)).clicked {
            act = Some(what);
        }
    }
    if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).shortcut("Delete").destructive()).clicked {
        act = Some(Act::Remove);
    }
    act
}

fn birthday_text(names: &CalendarNames, b: Birthday, now: Date) -> String {
    let month = names.months[usize::from(b.month) - 1];
    let next = b.next(now);
    let mut text = format!("{} {month}", b.day);
    if let Some(y) = b.year {
        text += &format!(" {}", y + names.year_offset);
    }
    let age = b.year.map(|y| next.year() - y).filter(|a| *a > 0);
    let soon = match next.days() - now.days() {
        0 => tr("today").to_owned(),
        1 => tr("tomorrow").to_owned(),
        n if n <= SOON => format!("{} {n} {}", tr("in"), tr("days")),
        _ => String::new(),
    };
    if let Some(a) = age {
        text += &format!("  ·  {} {a}", tr("turns"));
    }
    if soon.is_empty() { text } else { format!("{text}  ·  {soon}") }
}

/// A person in the list.
fn row(ui: &mut Ui, p: &Person, picked: bool, now: Date) -> alovira::Response {
    let id = ui.id().with(("person", p.id));
    let r = ui.allocate_response(id, vec2(ui.available_width(), ROW), Sense::Press);
    ui.focusable(&r);
    let (s, corners) = (ui.surface, Corners::Round(10.0));
    if picked || r.hovered {
        ui.painter().fill(r.rect, corners, if picked { s.strong_fill() } else { s.fill() });
    }
    let place = rect(r.rect.min.x + 10.0, r.rect.center().y - 17.0, 34.0, 34.0);
    ui.at(id.with("avatar"), place, |ui| ui.add(Avatar::new(p.title()).diameter(34.0)));
    let mut right = r.rect.max.x - 12.0;
    if p.birthday.is_some_and(|b| b.next(now).days() - now.days() <= SOON) {
        ui.painter().icon(vec2(right - 8.0, r.rect.center().y), 17.0, icons::CAKE, s.secondary());
        right -= 26.0;
    }
    let (x, body) = (place.max.x + 12.0, ui.ctx.theme.body().max_lines(1));
    let width = (right - x).max(20.0);
    let title = ui.layout_text(p.title(), &if picked { body.weight(Weight::Semibold) } else { body }, Some(width));
    let below = [&p.company].into_iter().chain(&p.phones).chain(&p.mails).find(|t| !t.is_empty() && *t != p.title());
    let below = below.map(|t| ui.layout_text(t, &ui.ctx.theme.caption().max_lines(1), Some(width)));
    let mut y = r.rect.center().y - 0.5 * (title.size.y + below.as_ref().map_or(0.0, |b| b.size.y + 1.0));
    ui.painter().text(vec2(x, y), &title, s.text());
    y += title.size.y + 1.0;
    if let Some(b) = below {
        ui.painter().text(vec2(x, y), &b, s.secondary());
    }
    ui.focus_ring(id, r.rect.shrink(2.0), corners);
    ui.describe(|| AccessNode::new(id, Role::ListItem, r.rect, p.title()).selected(picked));
    r
}

/// Something that is known about a person. A click copies it.
fn fact(ui: &mut Ui, icon: Icon, name: &str, text: &str) {
    let width = ui.available_width();
    let id = ui.name(("fact", name));
    let name = ui.layout_text(name, &ui.ctx.theme.caption(), None);
    let l = ui.layout_text(&words::spaced(text), &ui.ctx.theme.body(), Some((width - 92.0).max(80.0)));
    let r = ui.allocate_response(id, vec2(width, name.size.y + l.size.y + 18.0), Sense::Press);
    ui.focusable(&r);
    let s = ui.surface;
    let shown = r.hovered || ui.ctx.shows_focus(id);
    if r.hovered {
        ui.painter().fill(r.rect, Corners::Round(10.0), s.fill());
    }
    let at = r.rect.min + vec2(48.0, 8.0);
    ui.painter().icon(vec2(r.rect.min.x + 24.0, r.rect.center().y), 19.0, icon, s.secondary());
    ui.painter().text(at, &name, s.secondary());
    ui.painter().text(at + vec2(0.0, name.size.y + 2.0), &l, s.text());
    if shown {
        ui.painter().icon(vec2(r.rect.max.x - 22.0, r.rect.center().y), 16.0, icons::COPY, s.secondary());
    }
    ui.focus_ring(id, r.rect.shrink(2.0), Corners::Round(10.0));
    ui.describe(|| AccessNode::new(id, Role::Button, r.rect, text));
    if r.clicked {
        copy(ui, text);
    }
}

impl Program for Book {
    fn header(&mut self, ui: &mut Ui) {
        if self.kept.is_broken() || self.form.is_some() {
            return;
        }
        self.keys(ui);
        self.typing = false;
        let narrow = kit::is_narrow(ui);
        ui.row_right(|ui| {
            more(ui, tr("More"), 190.0, |ui| {
                if ui.add(MenuItem::new(tr("Import…")).icon(icons::DOWNLOAD)).clicked {
                    Self::ask_import(ui);
                }
                ui.enabled(!self.kept.now.is_empty(), |ui| {
                    if ui.add(MenuItem::new(tr("Export all…")).icon(icons::UPLOAD)).clicked {
                        self.ask_export(ui, false);
                    }
                });
            });
            if narrow {
                if tool(ui, icons::PLUS, tr("New contact (Ctrl+N)")) {
                    self.add(ui);
                }
                if self.picked.is_none() && tool(ui, icons::SEARCH, tr("Search contacts")) {
                    if self.searching {
                        self.end_search();
                    } else {
                        (self.searching, self.find_now) = (true, true);
                    }
                }
            } else {
                if ui.add(Button::new(tr("New contact")).icon(icons::PLUS).prominent()).tooltip(ui, "Ctrl+N").clicked {
                    self.add(ui);
                }
                self.search_field(ui, 200.0);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if self.kept.show_broken(ui) {
            self.arrange();
            return;
        }
        self.files(ui);
        let mut all = ui.available();
        if self.kept.trouble().is_some() {
            let head = ui.at(ui.id().with("trouble"), all.shrink(12.0), |ui| self.kept.show_trouble(ui));
            all.min.y = head.rect.max.y;
            if head.inner {
                self.arrange();
            }
        }
        let narrow = kit::is_narrow(ui);
        let id = ui.id();
        if let Some(form) = &mut self.form {
            match ui.at(id.with("form"), all, |ui| form.show(ui)).inner {
                Some(Done::Save(p)) => {
                    self.form = None;
                    self.store(*p);
                    ui.ctx.request_repaint();
                }
                Some(Done::Cancel) => {
                    self.form = None;
                    ui.ctx.request_repaint();
                }
                None => {}
            }
        } else if narrow && self.picked.is_some() {
            ui.at(id.with("page"), all, |ui| self.page(ui, true));
        } else {
            let width = if narrow || self.kept.now.is_empty() { all.width() } else { LIST };
            let mut list = rect(all.min.x + 8.0, all.min.y + 8.0, width - 16.0, all.height() - 8.0);
            if narrow && self.searching {
                let r = rect(list.min.x, list.min.y, list.width(), ui.ctx.theme.control_height);
                ui.at(id.with("search"), r, |ui| self.search_field(ui, r.width()));
                list.min.y = r.max.y + 10.0;
            }
            ui.at(id.with("list"), list, |ui| self.list(ui));
            if width < all.width() {
                let r = rect(all.min.x + width, all.min.y, all.width() - width, all.height());
                ui.at(id.with("page"), r, |ui| self.page(ui, false));
            }
        }
        self.questions(ui);
    }

    fn system_event(&mut self, _: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::FOCUS && self.form.is_none() && self.kept.look_again() {
            self.arrange();
        }
        false
    }

    fn close_requested(&mut self, _: &mut Context) -> bool {
        match &mut self.form {
            Some(f) if f.is_changed() => {
                f.ask();
                false
            }
            _ => self.kept.may_close(),
        }
    }
}

/// Answers a command in the terminal, and writes the same to the log.
fn tell(s: &str) {
    println!("contacts: {s}");
    log(s);
}

fn command(args: &[String]) -> i32 {
    let mut kept = keep();
    if kept.is_broken() {
        // The log has more about it.
        println!("contacts: cannot read {FILE}");
        return 1;
    }
    match args {
        [a, words @ ..] if a == "--list" => {
            let words = words.join(" ");
            let found: Vec<&Person> = kept.now.iter().filter(|p| p.fits(&words)).collect();
            for p in &found {
                println!("{}\t{}\t{}", p.title(), p.phones.join(", "), p.mails.join(", "));
            }
            log(&format!("{} contacts", found.len()));
            0
        }
        [a, file] if a == "--import" => match read_cards(file) {
            Ok(new) => {
                let count = new.len();
                let (all, added) = merge(&kept.now, new);
                if added > 0 {
                    kept.change(all);
                }
                if let Some(e) = kept.trouble() {
                    println!("contacts: cannot save: {e}");
                    return 1;
                }
                tell(&format!("imported {added} of {count}"));
                0
            }
            Err(e) => {
                tell(&format!("cannot import: {e}"));
                1
            }
        },
        [a, file] if a == "--export" => match std::fs::write(file, vcard::write(&kept.now)) {
            Ok(()) => {
                tell(&format!("exported {}", kept.now.len()));
                0
            }
            Err(e) => {
                tell(&format!("cannot export: {e}"));
                1
            }
        },
        _ => {
            println!("usage: contacts [FILE.vcf | --list [WORDS] | --import FILE | --export FILE]");
            2
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a.starts_with("--")) {
        std::process::exit(command(&args));
    }
    App::new("Contacts").size(860.0, 600.0).run_program(Book::new(args.first()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use person::tests::somebody;

    #[test]
    fn nobody_is_added_twice() {
        let other = Person { name: "Bob".into(), ..Person::default() };
        let (all, added) = merge(&[somebody()], vec![somebody(), other.clone(), other]);
        assert_eq!((all.len(), added, all[0].title()), (2, 1, "Bob"));
        assert_ne!(all[0].id, all[1].id);
        let many = (0..MAX_PEOPLE + 9).map(|i| Person { name: i.to_string(), ..Person::default() }).collect();
        assert_eq!(merge(&[somebody()], many).0.len(), MAX_PEOPLE);
    }
}
