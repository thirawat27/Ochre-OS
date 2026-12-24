//! Sticky Notes: small texts on colored paper, kept in `/home/.notes` while one types.
//!
//! From a terminal: `notes --add TEXT`, `notes --list`.

pub mod keep;
mod list;
mod paper;

use std::collections::HashMap;
use std::time::Duration;

use abi::ev;
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{Key, icons, kit};
use notepad::parts::tool;

use keep::{Broken, Place, Way, day_text};
use list::{COLORS, FILE, MAX_NOTES, MAX_TEXT, Note, clean, columns, order, parts, read, write};
use paper::{Card, Face};

/// What was typed is saved after a pause of this many milliseconds, and at the latest after the
/// second number.
const PAUSE: (u64, u64) = (700, 5000);
const GAP: f32 = 12.0;

fn log(s: &str) {
    rt::log(&format!("notes: {s}"));
}

/// Something typed that is not in the file yet: when that began, and when it went on.
#[derive(Clone, Copy)]
struct Unsaved {
    since: u64,
    last: u64,
}

struct Board {
    place: Place,
    broken: Option<Broken>,
    trouble: Option<String>,
    notes: Vec<Note>,
    next: u64,
    faces: HashMap<u64, Face>,
    /// The notes on the board, by their ids. They keep their places while one writes.
    shown: Vec<u64>,
    open: Option<u64>,
    /// The last ones that were removed.
    removed: Vec<Note>,
    search: String,
    /// A narrow window shows the field to search with.
    searching: bool,
    /// A text field had the keyboard in the last frame.
    typing: bool,
    only: Option<usize>,
    color: usize,
    unsaved: Option<Unsaved>,
    /// The field of the open note, or the one to search with, gets the keyboard.
    write_now: bool,
    find_now: bool,
    /// The note with the focus, and the one that gets it.
    at: Option<u64>,
    go: Option<u64>,
    /// The user was told that closing loses something.
    warned: bool,
}

impl Board {
    fn new() -> Self {
        let mut b = Self {
            place: Place::new(FILE),
            broken: None,
            trouble: None,
            notes: Vec::new(),
            next: 0,
            faces: HashMap::new(),
            shown: Vec::new(),
            open: None,
            removed: Vec::new(),
            search: String::new(),
            searching: false,
            typing: false,
            only: None,
            color: 0,
            unsaved: None,
            write_now: false,
            find_now: false,
            at: None,
            go: None,
            warned: false,
        };
        b.load();
        b
    }

    fn load(&mut self) {
        let was = self.note().map(|n| n.text.clone());
        (self.broken, self.trouble, self.unsaved) = (None, None, None);
        match self.place.read() {
            Ok(None) => self.notes.clear(),
            Ok(Some(bytes)) => {
                let found = read(&String::from_utf8_lossy(&bytes));
                if let Some(line) = found.bad {
                    log(&format!("the file is damaged from line {line}"));
                    self.broken = Some(Broken::Damaged(line, found.items.len()));
                }
                self.notes = found.items;
            }
            Err(e) => {
                log("cannot read the file");
                self.notes.clear();
                self.broken = Some(Broken::Closed(e));
            }
        }
        for n in &mut self.notes {
            n.id += self.next;
        }
        self.next = self.notes.iter().map(|n| n.id + 1).max().unwrap_or(self.next);
        self.faces.clear();
        self.open = was.and_then(|t| self.notes.iter().find(|n| n.text == t).map(|n| n.id));
        self.arrange();
        if self.broken.is_none() {
            log(&format!("ready with {} notes", self.notes.len()));
        }
    }

    /// The user answered what to do with a file that cannot be used.
    fn mend(&mut self, ui: &mut Ui, way: Way) {
        if way == Way::Again {
            return self.load();
        }
        match self.place.set_aside() {
            Ok(name) => {
                self.broken = None;
                log(&format!("set the damaged file aside as {name}"));
                ui.toast(format!("{} {name}", tr("The damaged file is now")));
                self.save();
            }
            Err(e) => self.broken = Some(Broken::Closed(e)),
        }
    }

    fn save(&mut self) {
        match self.place.write(write(&self.notes).as_bytes()) {
            Ok(()) => (self.trouble, self.unsaved, self.warned) = (None, None, false),
            Err(e) => {
                if self.trouble.is_none() {
                    log("cannot save");
                }
                self.trouble = Some(e);
            }
        }
    }

    /// Saves what was typed, if there is something.
    fn flush(&mut self) {
        if self.broken.is_none() && self.unsaved.is_some() {
            self.save();
        }
    }

    fn arrange(&mut self) {
        self.shown = order(&self.notes, &self.search, self.only).into_iter().map(|i| self.notes[i].id).collect();
    }

    fn note(&self) -> Option<&Note> {
        self.notes.iter().find(|n| Some(n.id) == self.open)
    }

    fn get(&mut self, id: u64) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.id == id)
    }

    /// Opens a note, or closes the open one. One without a text goes away then.
    fn turn_to(&mut self, id: Option<u64>) {
        if self.open == id {
            return;
        }
        self.flush();
        if let Some(old) = self.open.take() {
            self.notes.retain(|n| n.id != old || !n.text.trim().is_empty());
            self.go = Some(old).filter(|_| id.is_none());
        }
        (self.open, self.write_now) = (id, id.is_some());
        self.arrange();
    }

    fn add(&mut self, ui: &mut Ui) {
        if self.broken.is_some() {
            return;
        }
        if self.note().is_some_and(|n| n.text.trim().is_empty()) {
            self.write_now = true;
            return;
        }
        if self.notes.len() >= MAX_NOTES {
            ui.toast(tr("There is no room for more notes. Remove some first."));
            return;
        }
        (self.search, self.searching) = (String::new(), false);
        let id = self.next;
        self.next += 1;
        let color = self.only.unwrap_or(self.color);
        self.notes.push(Note { id, color, pinned: false, changed: rt::time::local_secs(), text: String::new() });
        self.turn_to(Some(id));
    }

    fn remove(&mut self, ui: &mut Ui, id: u64) {
        let Some(i) = self.notes.iter().position(|n| n.id == id) else { return };
        // The next one on the board gets the focus.
        let place = self.shown.iter().position(|s| *s == id);
        let near = place.and_then(|p| self.shown.get(p + 1).or(self.shown.get(p.checked_sub(1)?)).copied());
        let old = self.notes.remove(i);
        if self.open == Some(id) {
            self.open = None;
        }
        self.go = near;
        if !old.text.trim().is_empty() {
            self.removed.push(old);
            self.save();
            ui.toast(tr("Removed. Ctrl+Z brings it back."));
        }
        self.arrange();
    }

    fn undo(&mut self) {
        if let Some(n) = self.removed.pop() {
            self.go = Some(n.id);
            self.notes.push(n);
            self.save();
            self.arrange();
        }
    }

    fn pin(&mut self, id: u64) {
        if let Some(n) = self.get(id) {
            n.pinned = !n.pinned;
            self.save();
            self.arrange();
        }
    }

    fn paint(&mut self, id: u64, color: usize) {
        self.color = color;
        if let Some(n) = self.get(id) {
            n.color = color;
            self.save();
            self.arrange();
        }
    }

    fn copy(&mut self, ui: &mut Ui, id: u64) {
        if let Some(n) = self.get(id) {
            let text = n.text.clone();
            ui.ctx.command(Command::Copy(text));
            ui.toast(tr("Copied to the clipboard"));
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() {
            return;
        }
        if ui.ctx.input.take_shortcut('n') {
            self.add(ui);
        }
        if ui.ctx.input.take_shortcut('f') {
            if kit::is_narrow(ui) {
                self.turn_to(None);
            }
            (self.searching, self.find_now) = (true, true);
        }
        if self.open.is_some() {
            if ui.ctx.take_escape() {
                self.turn_to(None);
            }
        } else if (self.searching || !self.search.is_empty()) && ui.ctx.take_escape() {
            self.end_search();
        }
        if self.typing {
            return;
        }
        if ui.ctx.input.take_shortcut('z') {
            self.undo();
        }
        let here = self.at.and_then(|id| self.shown.iter().position(|s| *s == id));
        for (key, by) in [(Key::Down, 1), (Key::Right, 1), (Key::Up, -1), (Key::Left, -1)] {
            if ui.ctx.input.take_key(key) && !self.shown.is_empty() {
                let to = here.map_or(0, |i| i.saturating_add_signed(by).min(self.shown.len() - 1));
                self.go = Some(self.shown[to]);
            }
        }
        if let Some(id) = self.at
            && ui.ctx.input.take_key(Key::Delete)
        {
            self.remove(ui, id);
        }
    }

    fn end_search(&mut self) {
        (self.searching, self.search) = (false, String::new());
        self.go = self.at;
        self.arrange();
    }

    fn search_field(&mut self, ui: &mut Ui, width: f32) {
        let r = ui.add(TextField::new(tr("Search notes"), &mut self.search).search().width(width).max_length(100));
        if std::mem::take(&mut self.find_now) {
            ui.ctx.set_focus(Some(r.id));
        }
        self.typing |= r.focused;
        if r.changed {
            self.arrange();
        }
    }

    /// Lets the board show the notes of one color only.
    fn filter(&mut self, ui: &mut Ui) {
        let name = self.only.map_or(tr("All colors"), paper::name);
        let mut chosen = None;
        MenuButton::icon_only(icons::PALETTE).name(name).menu_width(190.0).show(ui, |ui| {
            if ui.add(MenuItem::new(tr("All colors")).checked(self.only.is_none())).clicked {
                chosen = Some(None);
            }
            for c in 0..COLORS {
                if ui.add(MenuItem::new(paper::name(c)).checked(self.only == Some(c))).clicked {
                    chosen = Some(Some(c));
                }
            }
        });
        if let Some(only) = chosen {
            self.only = only;
            self.arrange();
        }
    }

    fn board(&mut self, ui: &mut Ui) {
        if self.shown.is_empty() {
            self.at = None;
            if self.notes.is_empty() {
                let text = tr("Write down what you want to remember. It is saved while you type.");
                if kit::empty(ui, icons::NOTE, tr("No notes yet"), text, Some(tr("New note"))) {
                    self.add(ui);
                }
            } else if kit::empty(ui, icons::SEARCH, tr("Nothing found."), "", Some(tr("Show all notes"))) {
                self.only = None;
                self.end_search();
            }
            return;
        }
        let mut did = None;
        let mut at = None;
        Scroll::vertical().id("board").insets(0.0, GAP).show(ui, |ui| {
            let all = ui.available_width();
            let count = (((all + GAP) / (190.0 + GAP)).floor() as usize).clamp(1, 8).min(self.shown.len().max(2));
            // A few notes do not grow over the whole window.
            let width = (((all + GAP) / count as f32) - GAP).min(300.0).floor();
            let names = ui.ctx.theme.words.calendar;
            let notes: HashMap<u64, &Note> = self.notes.iter().map(|n| (n.id, n)).collect();
            let shown: Vec<&Note> = self.shown.iter().filter_map(|id| notes.get(id).copied()).collect();
            let today = keep::today();
            let cards: Vec<Card> = shown
                .iter()
                .map(|n| {
                    let face = self.faces.entry(n.id).or_insert_with(|| Face::new(&n.text));
                    let day = Date::from_days((n.changed / 86400) as i64);
                    let date = if day == today { clock(n.changed) } else { day_text(&names, day) };
                    Card::new(ui, face, &date, width)
                })
                .collect();
            let (places, height) = columns(&cards.iter().map(|c| c.height).collect::<Vec<_>>(), count, GAP);
            let from = ui.cursor();
            let view = ui.clip().expand(40.0);
            for ((n, card), (column, top)) in shown.iter().zip(&cards).zip(places) {
                let r = rect(from.x + column as f32 * (width + GAP), from.y + top, width, card.height);
                let wanted = self.go == Some(n.id);
                // The one with the focus stays there, to go on from it.
                if !(view.intersects(r) || wanted || self.at == Some(n.id)) {
                    continue;
                }
                let (r, pinned) = card.show(ui, r, n, self.open == Some(n.id));
                if wanted {
                    ui.ctx.set_focus(Some(r.id));
                }
                if r.focused || wanted {
                    at = Some(n.id);
                }
                if pinned {
                    did = Some((n.id, Act::Pin));
                } else if r.clicked {
                    did = Some((n.id, Act::Open));
                }
                if let Some(act) = r.context_menu(ui, |ui| menu(ui, n)).flatten() {
                    did = Some((n.id, act));
                }
            }
            ui.allocate(vec2(all, height));
        });
        (self.at, self.go) = (at, None);
        match did {
            Some((id, Act::Open)) => self.turn_to(Some(id)),
            Some((id, act)) => self.act(ui, id, act),
            None => return,
        }
        ui.ctx.request_repaint();
    }

    fn act(&mut self, ui: &mut Ui, id: u64, act: Act) {
        match act {
            Act::Open => self.turn_to(Some(id)),
            Act::Pin => self.pin(id),
            Act::Color(c) => self.paint(id, c),
            Act::Copy => self.copy(ui, id),
            Act::Remove => self.remove(ui, id),
        }
    }

    /// The open note, as a large sheet of its paper.
    fn sheet(&mut self, ui: &mut Ui, r: Rect, narrow: bool) {
        let Some(i) = self.notes.iter().position(|n| Some(n.id) == self.open) else { return };
        let names = ui.ctx.theme.words.calendar;
        let n = &mut self.notes[i];
        let id = n.id;
        let on = paper::surface(ui);
        // A field darkens what it lies on. It lies on a lighter place, so that one writes on the
        // paper and not into a box.
        let (paper, below) = paper::sheet(ui, n.color);
        let corners = if narrow { Corners::Sharp } else { Corners::Round(12.0) };
        ui.painter().fill(r, corners, paper);
        // The accent color is hard to see on some papers.
        let accent = std::mem::replace(&mut ui.ctx.theme.accent, on.text());
        let (mut act, mut close) = (None, false);
        let focus = std::mem::take(&mut self.write_now);
        let (mut changed, mut typing) = (false, false);
        ui.on_surface(on, |ui| {
            ui.at(ui.id().with("sheet"), r.shrink(12.0), |ui| {
                ui.keyed(id, |ui| {
                    let id_of_field = ui.id().with("writing");
                    ui.row(|ui| {
                        ui.spacing = 4.0;
                        let (icon, name) = if narrow { (icons::CHEVRON_LEFT, "Back") } else { (icons::CLOSE, "Close") };
                        close = ui.add(Button::icon_only(icon).plain()).tooltip(ui, tr(name)).clicked;
                        act = paper::dots(ui, n.color).map(Act::Color);
                        ui.row_right(|ui| {
                            ui.spacing = 0.0;
                            let pin = tr(if n.pinned { "Unpin" } else { "Pin to the top" });
                            let tools = [(icons::TRASH, tr("Remove"), Act::Remove), (icons::COPY, tr("Copy text"), Act::Copy), (icons::PIN, pin, Act::Pin)];
                            for (icon, name, what) in tools {
                                let on = matches!(what, Act::Pin) && n.pinned;
                                if ui.add(Button::icon_only(icon).plain().selected(on)).tooltip(ui, name).clicked {
                                    act = Some(what);
                                }
                            }
                        });
                    });
                    let line = (1.28 * ui.ctx.theme.body_size).ceil();
                    let foot = ui.ctx.theme.caption_size * 1.4 + ui.spacing;
                    let place = rect(ui.cursor().x, ui.cursor().y, ui.available_width(), ui.available_height() - foot);
                    // The edge and the round corners of the field stay outside: the caret shows
                    // where one writes.
                    let field = place.expand(8.0);
                    let rows = ((field.height() - 22.0) / line).floor().max(3.0);
                    let text = TextField::new(tr("Write something"), &mut n.text).name(tr("Note")).rows(rows as usize).width(field.width());
                    let place = rect(place.min.x, place.min.y, place.width(), rows * line + 22.0 - 16.0);
                    ui.painter().fill(place, Corners::Sharp, below);
                    let r = ui.at(id_of_field, field, |ui| ui.clipped(place, |ui| ui.add(text.max_length(MAX_TEXT)))).inner;
                    ui.allocate(place.size());
                    if focus {
                        ui.ctx.set_focus(Some(r.id));
                    }
                    changed = r.changed;
                    typing = r.focused;
                    let day = Date::from_days((n.changed / 86400) as i64);
                    ui.caption(format!("{} {} {}", tr("Changed"), day_text(&names, day), clock(n.changed)));
                });
            });
        });
        ui.ctx.theme.accent = accent;
        self.typing |= typing;
        if changed {
            n.changed = rt::time::local_secs();
            self.faces.remove(&id);
            let now = rt::time::uptime_ms();
            self.unsaved = Some(Unsaved { since: self.unsaved.map_or(now, |u| u.since), last: now });
        }
        if let Some(act) = act {
            self.act(ui, id, act);
            ui.ctx.request_repaint();
        }
        if close {
            self.turn_to(None);
            ui.ctx.request_repaint();
        }
    }

    /// Saves once the user pauses.
    fn autosave(&mut self, ui: &mut Ui) {
        let Some(u) = self.unsaved else { return };
        let due = (u.last + PAUSE.0).min(u.since + PAUSE.1);
        let now = rt::time::uptime_ms();
        if now < due {
            ui.ctx.request_repaint_after(Duration::from_millis(due - now));
        } else if self.trouble.is_none() {
            self.save();
            ui.ctx.request_repaint();
        }
    }
}

/// What the user does with a note.
#[derive(Clone, Copy)]
enum Act {
    Open,
    Pin,
    Color(usize),
    Copy,
    Remove,
}

fn menu(ui: &mut Ui, n: &Note) -> Option<Act> {
    let mut act = None;
    let pin = if n.pinned { ("Unpin", icons::PIN_OFF) } else { ("Pin to the top", icons::PIN) };
    let items = [(("Open", icons::PENCIL), Act::Open), (pin, Act::Pin), (("Copy text", icons::COPY), Act::Copy)];
    for ((name, icon), what) in items {
        if ui.add(MenuItem::new(tr(name)).icon(icon)).clicked {
            act = Some(what);
        }
    }
    if let Some(c) = paper::dots(ui, n.color) {
        act = Some(Act::Color(c));
        ui.close_popover();
    }
    if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).shortcut("Delete").destructive()).clicked {
        act = Some(Act::Remove);
    }
    act
}

/// The time of day of some seconds.
fn clock(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 3600 % 24, secs / 60 % 60)
}

impl Program for Board {
    fn header(&mut self, ui: &mut Ui) {
        if self.broken.is_some() {
            return;
        }
        self.keys(ui);
        self.typing = false;
        let narrow = kit::is_narrow(ui);
        ui.row_right(|ui| {
            if narrow {
                if tool(ui, icons::PLUS, tr("New note (Ctrl+N)")) {
                    self.add(ui);
                }
                if self.open.is_none() {
                    if tool(ui, icons::SEARCH, tr("Search notes")) {
                        if self.searching {
                            self.end_search();
                        } else {
                            (self.searching, self.find_now) = (true, true);
                        }
                    }
                    self.filter(ui);
                }
                return;
            }
            if ui.add(Button::new(tr("New note")).icon(icons::PLUS).prominent()).tooltip(ui, "Ctrl+N").clicked {
                self.add(ui);
            }
            self.filter(ui);
            self.search_field(ui, 200.0);
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if let Some(b) = &self.broken {
            if let Some(way) = keep::broken(ui, self.place.path(), b) {
                self.mend(ui, way);
                ui.ctx.request_repaint();
            }
            return;
        }
        let narrow = kit::is_narrow(ui);
        let mut all = ui.available();
        if let Some(e) = &self.trouble {
            let mut again = false;
            let head = ui.at(ui.id().with("trouble"), all.shrink(GAP), |ui| {
                let action = tr(if self.place.changed() { "Load it again" } else { "Try again" });
                again = Banner::error(tr("Cannot save")).text(e.as_str()).action(action).show(ui);
            });
            all.min.y = head.rect.max.y;
            if again && self.place.changed() {
                self.load();
            } else if again {
                self.save();
            }
        }
        if narrow && self.open.is_some() {
            self.sheet(ui, all, true);
        } else {
            let side = if self.open.is_some() { (0.44 * all.width()).clamp(320.0, 460.0) } else { 0.0 };
            let taken = if side > 0.0 { side + GAP } else { 0.0 };
            let mut board = rect(all.min.x + GAP, all.min.y + GAP, all.width() - taken - 2.0 * GAP, all.height() - GAP);
            if narrow && self.searching {
                let r = rect(board.min.x, board.min.y, board.width(), ui.ctx.theme.control_height);
                ui.at(ui.id().with("search"), r, |ui| self.search_field(ui, r.width()));
                board.min.y = r.max.y + GAP;
            }
            // Wider than the notes, so that their shadows and rings are not cut off.
            ui.at(ui.id().with("notes"), board, |ui| ui.clipped(board.expand(GAP - 2.0), |ui| self.board(ui)));
            if side > 0.0 {
                self.sheet(ui, rect(all.max.x - side - GAP, all.min.y + GAP, side, all.height() - 2.0 * GAP), false);
            }
        }
        self.autosave(ui);
    }

    fn system_event(&mut self, _: &mut Context, e: &abi::Event) -> bool {
        match e.kind {
            ev::BLUR => self.flush(),
            // A note may have been added from a terminal.
            ev::FOCUS if self.broken.is_none() && self.unsaved.is_none() && self.place.changed() => self.load(),
            _ => {}
        }
        false
    }

    fn close_requested(&mut self, _: &mut Context) -> bool {
        self.flush();
        // It says why it cannot save. Whoever closes it again knows.
        self.unsaved.is_none() || std::mem::replace(&mut self.warned, true)
    }
}

/// Answers a command in the terminal, and writes the same to the log.
fn tell(s: &str) {
    println!("notes: {s}");
    log(s);
}

fn command(args: &[String]) -> i32 {
    let mut place = Place::new(FILE);
    let found = match place.read() {
        Ok(bytes) => read(&bytes.map_or_else(|| write(&[]), |b| String::from_utf8_lossy(&b).into_owned())),
        Err(e) => {
            tell(&format!("cannot read the file: {e}"));
            return 1;
        }
    };
    if let Some(line) = found.bad {
        tell(&format!("the file is damaged from line {line}"));
        return 1;
    }
    let mut notes = found.items;
    match args.first().map(String::as_str) {
        Some("--add") => {
            let text = clean(&args[1..].join(" "));
            if text.trim().is_empty() || notes.len() >= MAX_NOTES {
                tell(if text.trim().is_empty() { "refused an empty note" } else { "refused: there is no room for more notes" });
                return 1;
            }
            notes.push(Note { id: 0, color: 0, pinned: false, changed: rt::time::local_secs(), text });
            if let Err(e) = place.write(write(&notes).as_bytes()) {
                tell(&format!("cannot save: {e}"));
                return 1;
            }
            tell(&format!("added a note ({} in all)", notes.len()));
            0
        }
        Some("--list") => {
            for i in order(&notes, "", None) {
                println!("{} {}", if notes[i].pinned { '*' } else { '-' }, parts(&notes[i].text).0);
            }
            log(&format!("{} notes", notes.len()));
            0
        }
        _ => {
            println!("usage: notes [--add TEXT | --list]");
            2
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(command(&args));
    }
    App::new("Sticky Notes").size(900.0, 620.0).run_program(Board::new());
}
