//! Password Vault: names and passwords behind one master password, kept in `/home/.vault`.
//!
//! The file is locked as [`seal`] says. The key and the passwords that this program holds are
//! cleared from memory when they go away. Copies that live for a moment while the file is written
//! or a field is shown are only freed.

mod item;
mod seal;

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use abi::ev;
use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Key as Press, icons, kit, waker};
use notepad::parts::{Row, more, tool};
use notepad::words;
use notes::keep::{Place, day_text};
use rt::time::{local_secs, uptime_ms};
use zeroize::Zeroizing;

use item::{Item, MAX_ITEMS, MAX_NOTE, MAX_TEXT, Mix, Secret, make};
use seal::{Key, Recipe};

const FILE: &str = "/home/.vault";
/// The fewest letters of a master password.
const SHORTEST: usize = 10;
/// Width of the list beside an entry.
const LIST: f32 = 280.0;
/// A copied password is cleared from the clipboard after this time.
const CLIP_MS: u64 = 30_000;
/// How long nothing may happen before the vault locks itself.
const IDLE_MS: u64 = 5 * 60_000;
/// How many changes can be taken back.
const BEFORE: usize = 20;

fn log(s: &str) {
    rt::log(&format!("vault: {s}"));
}

/// What a thread that makes a key is for.
#[derive(Clone, Copy, PartialEq)]
enum Goal {
    Create,
    Unlock,
    Change,
}

/// The fields for master passwords.
#[derive(Default)]
struct Typed {
    old: Secret,
    new: Secret,
    again: Secret,
    error: &'static str,
    focus: bool,
}

impl Typed {
    fn focused() -> Self {
        Self { focus: true, ..Self::default() }
    }

    fn check(&self) -> Result<(), &'static str> {
        if self.new.chars().count() < SHORTEST {
            Err("Use at least 10 letters. A few words are easy to remember.")
        } else if self.new != self.again {
            Err("The two passwords are different.")
        } else {
            Ok(())
        }
    }
}

/// An entry that is being written.
struct Form {
    item: Item,
    before: Item,
    shown: bool,
    mix: Mix,
    error: &'static str,
    focus: bool,
    asking: bool,
}

impl Form {
    fn new(item: Item) -> Self {
        Self { before: item.clone(), item, shown: false, mix: Mix::default(), error: "", focus: true, asking: false }
    }

    fn is_changed(&self) -> bool {
        self.item != self.before
    }
}

/// What is there while the vault is open.
struct Open {
    key: Key,
    items: Vec<Item>,
    before: Vec<Vec<Item>>,
    picked: Option<u64>,
    /// The password of the chosen entry can be read.
    shown: bool,
    form: Option<Form>,
    /// The fields to change the master password.
    typed: Option<Typed>,
    search: String,
    find_now: bool,
    typing: bool,
}

enum State {
    /// The file cannot be used, and why.
    Broken(String),
    /// There is no vault yet.
    New,
    Locked,
    Open(Box<Open>),
}

struct Vault {
    place: Place,
    /// The file with the last change, even if that could not be written.
    file: Vec<u8>,
    /// Why the last change could not be written.
    trouble: Option<String>,
    state: State,
    typed: Typed,
    work: Option<(Goal, Receiver<Option<Key>>)>,
    /// The entry that was being written when the vault locked itself, as it was before and after,
    /// sealed with its key.
    draft: Option<Vec<u8>>,
    /// A password on the clipboard, and when it is cleared.
    clip: Option<(Secret, u64)>,
    /// When the user did something last.
    last: u64,
    asks_new: bool,
    /// The user was told that closing loses something.
    warned: bool,
}

impl Vault {
    fn new(path: &str) -> Self {
        let mut v = Self {
            place: Place::new(path),
            file: Vec::new(),
            trouble: None,
            state: State::New,
            typed: Typed::focused(),
            work: None,
            draft: None,
            clip: None,
            last: uptime_ms(),
            asks_new: false,
            warned: false,
        };
        v.load();
        log("ready");
        v
    }

    /// Reads the file and asks for the password.
    fn load(&mut self) {
        (self.typed, self.trouble, self.work) = (Typed::focused(), None, None);
        self.state = match self.place.read() {
            Ok(None) => State::New,
            Ok(Some(file)) if Recipe::of(&file).is_some() => {
                self.file = file;
                State::Locked
            }
            Ok(Some(_)) => {
                log("the file is damaged");
                State::Broken(tr("The file is damaged").into())
            }
            Err(e) => {
                log("cannot read the file");
                State::Broken(e)
            }
        };
    }

    /// Makes a key in a thread, because that takes a while on purpose.
    fn begin(&mut self, goal: Goal) {
        let Self { file, typed, .. } = self;
        let typed = if let State::Open(o) = &mut self.state { o.typed.as_mut().unwrap_or(typed) } else { typed };
        if goal != Goal::Unlock
            && let Err(e) = typed.check()
        {
            (typed.error, typed.focus) = (e, true);
            return;
        }
        typed.error = "";
        let (old, new) = (std::mem::take(&mut typed.old), std::mem::take(&mut typed.new));
        typed.again = Secret::default();
        let (file, (tell, told), wake) = (file.clone(), channel(), waker());
        let work = move || {
            let new_key = || Recipe::new().key(&new);
            // The old password is right if its key opens the file.
            let old_key = || Recipe::of(&file).map(|r| r.key(&old)).filter(|k| k.open(&file).is_some());
            let key = match goal {
                Goal::Create => Some(new_key()),
                Goal::Unlock => old_key(),
                Goal::Change => old_key().map(|_| new_key()),
            };
            _ = tell.send(key);
            wake.wake();
        };
        std::thread::spawn(work);
        self.work = Some((goal, told));
    }
    /// Takes the key when the thread has made it.
    fn finish(&mut self, ui: &mut Ui) {
        let Some((goal, told)) = &self.work else { return };
        let (goal, Ok(key)) = (*goal, told.try_recv()) else { return };
        self.work = None;
        match (goal, key) {
            (Goal::Unlock, Some(key)) => self.open(key),
            (Goal::Create, Some(key)) => {
                self.state = State::Open(Box::new(Open::new(key, Vec::new())));
                self.save();
                log("made a new vault");
            }
            (Goal::Change, Some(key)) => {
                if self.change_key(key) {
                    log("changed the master password");
                    ui.toast(tr("The master password is changed"));
                }
            }
            (_, None) => {
                log("refused a password");
                let typed = match &mut self.state {
                    State::Open(o) => o.typed.as_mut(),
                    _ => Some(&mut self.typed),
                };
                if let Some(t) = typed {
                    (t.error, t.focus) = ("This password does not open the vault.", true);
                }
            }
        }
    }

    fn open(&mut self, key: Key) {
        let Some(items) = key.open(&self.file).and_then(|t| item::read(&t)) else {
            self.state = State::Broken(tr("Another version of this program has written it.").into());
            return;
        };
        let mut o = Open::new(key, items);
        if let Some([before, item]) = self.draft.take().and_then(|d| item::read(&o.key.open(&d)?)).and_then(|d| <[Item; 2]>::try_from(d).ok()) {
            let old = o.items.iter().find(|i| i.fields() == before.fields()).map_or(NEW, |i| i.id);
            o.form = Some(Form { before: Item { id: old, ..before }, item: Item { id: old, ..item }, ..Form::new(Item::default()) });
        }
        log(&format!("opened with {} entries", o.items.len()));
        self.state = State::Open(Box::new(o));
        self.typed = Typed::default();
    }

    /// Writes the vault. Returns whether that worked.
    fn save(&mut self) -> bool {
        let State::Open(o) = &self.state else { return false };
        self.warned = false;
        self.trouble = match o.key.seal(item::write(&o.items).as_bytes()) {
            Some(file) => {
                let done = self.place.write(&file);
                self.file = file;
                done.err()
            }
            None => Some(tr("The file is too large.").into()),
        };
        if self.trouble.is_some() {
            log("cannot save");
        }
        self.trouble.is_none()
    }

    fn change_key(&mut self, key: Key) -> bool {
        let State::Open(o) = &mut self.state else { return false };
        let old = std::mem::replace(&mut o.key, key);
        if self.save() {
            if let State::Open(o) = &mut self.state {
                o.typed = None;
            }
            return true;
        }
        // The file still has the old password, so it stays the one that counts.
        if let State::Open(o) = &mut self.state {
            o.key = old;
            o.typed = None;
        }
        self.save();
        false
    }

    fn change(&mut self, f: impl FnOnce(&mut Vec<Item>)) {
        let State::Open(o) = &mut self.state else { return };
        if o.before.len() == BEFORE {
            o.before.remove(0);
        }
        o.before.push(o.items.clone());
        f(&mut o.items);
        item::sort(&mut o.items);
        self.save();
    }

    /// Forgets the key and everything it opened. What was not finished stays, sealed.
    fn lock(&mut self) {
        let State::Open(o) = &self.state else { return };
        self.draft = o.form.as_ref().filter(|f| f.is_changed()).and_then(|f| o.key.seal(item::write(&[f.before.clone(), f.item.clone()]).as_bytes()));
        self.clear_clip();
        log("locked");
        if self.trouble.is_none() {
            self.load();
        } else {
            // The file is older than what is in memory.
            (self.state, self.typed, self.work) = (State::Locked, Typed::focused(), None);
        }
    }

    fn copy_secret(&mut self, ui: &mut Ui, text: &Secret) {
        rt::win::clip_set_secret(text);
        self.clip = Some((text.clone(), uptime_ms() + CLIP_MS));
        ui.toast(tr("Copied. In 30 seconds it is cleared from the clipboard."));
    }

    /// Clears the clipboard if the password is still on it.
    fn clear_clip(&mut self) {
        if let Some((text, _)) = self.clip.take()
            && Zeroizing::new(rt::win::clip_get()) == text
        {
            rt::win::clip_set("");
            log("cleared the clipboard");
        }
    }

    /// Does what is due at this time. Returns when to look again.
    fn tick(&mut self, now: u64) -> Option<u64> {
        if self.clip.as_ref().is_some_and(|c| now >= c.1) {
            self.clear_clip();
        }
        if matches!(self.state, State::Open(_)) && now >= self.last + IDLE_MS {
            self.lock();
        }
        let idle = matches!(self.state, State::Open(_)).then_some(self.last + IDLE_MS);
        idle.into_iter().chain(self.clip.as_ref().map(|c| c.1)).min().map(|t| t.saturating_sub(now))
    }

    /// Reads the file again if another window has written it.
    fn look_again(&mut self) {
        if self.trouble.is_some() || self.work.is_some() || !self.place.changed() {
            return;
        }
        let State::Open(o) = &mut self.state else { return self.load() };
        if o.form.is_some() || o.typed.is_some() {
            return;
        }
        let new = self.place.read().ok().flatten();
        match new.and_then(|file| Some((item::read(&o.key.open(&file)?)?, file))) {
            Some((items, file)) => {
                (o.items, self.file) = (items, file);
                o.before.clear();
                o.picked = None;
            }
            None => self.lock(),
        }
    }

    /// Moves the file aside, whole, and begins with none.
    fn start_over(&mut self, ui: &mut Ui) {
        match self.place.set_aside() {
            Ok(name) => {
                log("moved the old vault aside");
                ui.toast(format!("{} {name}", tr("The old vault is now")));
                (self.file, self.draft) = (Vec::new(), None);
                self.load();
            }
            Err(e) => self.state = State::Broken(e),
        }
    }
}

/// The id of an entry that is not in the list yet.
const NEW: u64 = u64::MAX;

impl Open {
    fn new(key: Key, items: Vec<Item>) -> Self {
        Self { key, items, before: Vec::new(), picked: None, shown: false, form: None, typed: None, search: String::new(), find_now: false, typing: false }
    }

    fn found(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|i| self.items[*i].fits(&self.search)).collect()
    }

    fn item(&self) -> Option<&Item> {
        self.items.iter().find(|i| Some(i.id) == self.picked)
    }

    fn pick(&mut self, id: Option<u64>) {
        (self.picked, self.shown) = (id, false);
    }

    fn add(&mut self, ui: &mut Ui) {
        if self.items.len() >= MAX_ITEMS {
            ui.toast(tr("There is no room for more entries."));
            return;
        }
        self.form = Some(Form::new(Item { id: NEW, ..Item::default() }));
    }
}

/// What the user does with an entry.
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Pick,
    CopyUser,
    CopyPassword,
    Edit,
    Remove,
}

fn act_menu(ui: &mut Ui, i: &Item) -> Option<Act> {
    let mut act = None;
    ui.enabled(!i.password.is_empty(), |ui| {
        if ui.add(MenuItem::new(tr("Copy password")).icon(icons::KEY).shortcut("Ctrl+C")).clicked {
            act = Some(Act::CopyPassword);
        }
    });
    ui.enabled(!i.user.is_empty(), |ui| {
        if ui.add(MenuItem::new(tr("Copy user name")).icon(icons::USER)).clicked {
            act = Some(Act::CopyUser);
        }
    });
    if ui.add(MenuItem::new(tr("Edit…")).icon(icons::PENCIL)).clicked {
        act = Some(Act::Edit);
    }
    if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).shortcut("Delete").destructive()).clicked {
        act = Some(Act::Remove);
    }
    act
}

/// A field for a master password.
fn master(ui: &mut Ui, hint: &str, text: &mut Secret, error: &str, focus: &mut bool) -> bool {
    let width = ui.available_width();
    let r = ui.add(TextField::new(hint, &mut **text).password().icon(icons::LOCK).width(width).max_length(MAX_TEXT).error(error));
    if std::mem::take(focus) {
        ui.ctx.set_focus(Some(r.id));
    }
    r.submitted(ui)
}

/// What is known of an entry: its name, the text, and buttons at the end.
fn fact(ui: &mut Ui, icon: Icon, name: &str, text: &str, ends: f32, buttons: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let id = ui.name(("fact", name));
    let name = ui.layout_text(name, &ui.ctx.theme.caption(), None);
    let body = ui.layout_text(&words::spaced(text), &ui.ctx.theme.body(), Some((width - 48.0 - ends).max(60.0)));
    let r = ui.allocate(vec2(width, (name.size.y + body.size.y + 18.0).max(52.0)));
    let s = ui.surface;
    let y = r.center().y - 0.5 * (name.size.y + body.size.y + 2.0);
    ui.painter().icon(vec2(r.min.x + 24.0, r.center().y), 19.0, icon, s.secondary());
    ui.painter().text(vec2(r.min.x + 48.0, y), &name, s.secondary());
    ui.painter().text(vec2(r.min.x + 48.0, y + name.size.y + 2.0), &body, s.text());
    ui.describe(|| AccessNode::new(id, Role::Label, r, text));
    let place = rect(r.max.x - ends, r.center().y - 0.5 * ui.ctx.theme.control_height, ends, ui.ctx.theme.control_height);
    ui.at(id.with("ends"), place, |ui| ui.row_right(buttons));
}

impl Vault {
    /// The screens before the vault is open.
    fn closed(&mut self, ui: &mut Ui) {
        let mut go = None;
        let busy = self.work.is_some();
        Scroll::vertical().id("closed").content_width(400.0).show(ui, |ui| {
            ui.padded(24.0, |ui| {
                ui.spacing = 12.0;
                if let State::Broken(why) = &self.state {
                    Banner::error(tr("The vault cannot be opened")).text(format!("{}\n{why}", self.place.path())).show(ui);
                    ui.label(words::spaced(tr("Nothing in it was changed. If you have a copy of the file, put it back and try again.")));
                    if ui.add(Button::new(tr("Try again")).icon(icons::REFRESH).prominent()).clicked {
                        self.load();
                        ui.ctx.request_repaint();
                    }
                    return self.offer_new(ui);
                }
                let new = matches!(self.state, State::New);
                ui.space(20.0);
                let icon = ui.allocate(vec2(ui.available_width(), 64.0));
                let (ink, plate) = (ui.surface.text(), ui.surface.fill());
                ui.painter().fill(Rect::from_center_size(icon.center(), vec2(64.0, 64.0)), Corners::Capsule, plate);
                ui.painter().icon(icon.center(), 30.0, icons::LOCK, ink);
                ui.row_centered(|ui| ui.heading(tr(if new { "A new vault" } else { "The vault is locked" })));
                if self.trouble.is_some() {
                    Banner::error(tr("Cannot save")).text(tr("The last change is not in the file yet. Unlock the vault and try again.")).show(ui);
                }
                ui.enabled(!busy, |ui| {
                    let t = &mut self.typed;
                    let mut enter = false;
                    if new {
                        ui.secondary(words::spaced(tr("One master password opens all others. Nobody can bring it back when it is lost, so keep it well.")));
                        enter |= master(ui, tr("Master password"), &mut t.new, tr(t.error), &mut t.focus);
                        enter |= master(ui, tr("The same again"), &mut t.again, "", &mut false);
                    } else {
                        enter |= master(ui, tr("Master password"), &mut t.old, tr(t.error), &mut t.focus);
                    }
                    ui.row_centered(|ui| {
                        if busy {
                            ui.spinner();
                            ui.secondary(tr("One moment…"));
                        } else {
                            enter |= ui.add(Button::new(tr(if new { "Create the vault" } else { "Unlock" })).prominent()).clicked;
                        }
                    });
                    if enter && !busy && (new || !t.old.is_empty()) {
                        go = Some(if new { Goal::Create } else { Goal::Unlock });
                    }
                });
                if !new && !busy {
                    self.offer_new(ui);
                }
            });
        });
        if let Some(goal) = go {
            self.begin(goal);
            ui.ctx.request_repaint();
        }
        if self.asks_new {
            let text = tr("The old file stays under another name. It still opens only with its own password.");
            if ui.alert(&mut self.asks_new, tr("Begin a new vault?"), text, &[tr("Begin a new vault"), tr("Cancel")]) == Some(0) {
                self.start_over(ui);
                ui.ctx.request_repaint();
            }
        }
    }

    fn offer_new(&mut self, ui: &mut Ui) {
        ui.row_centered(|ui| {
            if ui.add(Button::new(tr("Begin a new vault…")).plain()).clicked {
                self.asks_new = true;
            }
        });
    }

    fn act(&mut self, ui: &mut Ui, id: u64, act: Act) {
        let State::Open(o) = &mut self.state else { return };
        let Some(i) = o.items.iter().find(|i| i.id == id).cloned() else { return };
        match act {
            Act::Pick => o.pick(Some(id)),
            Act::CopyUser => {
                rt::win::clip_set(&i.user);
                self.clip = None;
                ui.toast(tr("Copied to the clipboard"));
            }
            Act::CopyPassword if i.password.is_empty() => {}
            Act::CopyPassword => self.copy_secret(ui, &i.password),
            Act::Edit => {
                o.pick(Some(id));
                o.form = Some(Form::new(i));
            }
            Act::Remove => {
                let found = o.found();
                let at = found.iter().position(|n| o.items[*n].id == id);
                let near = at.and_then(|n| found.get(n + 1).or(found.get(n.checked_sub(1)?))).map(|n| o.items[*n].id);
                if o.picked == Some(id) {
                    o.pick(near.filter(|_| !kit::is_narrow(ui)));
                }
                self.change(|all| all.retain(|i| i.id != id));
                ui.toast(tr("Removed. Ctrl+Z brings it back."));
            }
        }
        ui.ctx.request_repaint();
    }

    fn keys(&mut self, ui: &mut Ui) {
        let narrow = kit::is_narrow(ui);
        let State::Open(o) = &mut self.state else { return };
        if !ui.ctx.has_keyboard() {
            return;
        }
        if ui.ctx.input.take_shortcut('l') {
            return self.lock();
        }
        if o.form.is_some() || o.typed.is_some() {
            return;
        }
        if ui.ctx.input.take_shortcut('n') {
            o.add(ui);
        }
        if ui.ctx.input.take_shortcut('f') {
            o.find_now = true;
            if narrow {
                o.pick(None);
            }
        }
        let found = o.found();
        let here = found.iter().position(|i| Some(o.items[*i].id) == o.picked);
        for (key, by) in [(Press::Down, 1), (Press::Up, -1)] {
            if !narrow && !found.is_empty() && ui.ctx.input.take_key(key) {
                let to = here.map_or(0, |i| i.saturating_add_signed(by).min(found.len() - 1));
                let id = o.items[found[to]].id;
                o.pick(Some(id));
            }
        }
        if (!o.search.is_empty() || narrow && o.picked.is_some()) && ui.ctx.take_escape() {
            if narrow && o.picked.is_some() {
                o.pick(None);
            } else {
                o.search.clear();
            }
        }
        if o.typing {
            return;
        }
        if ui.ctx.input.take_shortcut('z')
            && let Some(old) = o.before.pop()
        {
            o.items = old;
            self.save();
            return;
        }
        let Some(id) = o.picked else { return };
        if ui.ctx.input.take_shortcut('c') {
            self.act(ui, id, Act::CopyPassword);
        } else if ui.ctx.input.take_shortcut('e') {
            self.act(ui, id, Act::Edit);
        } else if ui.ctx.input.take_key(Press::Delete) {
            self.act(ui, id, Act::Remove);
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        let State::Open(o) = &mut self.state else { return };
        let all = ui.available();
        let id = ui.id();
        let mut top = 0.0;
        if !o.items.is_empty() {
            let field = rect(all.min.x, all.min.y, all.width(), ui.ctx.theme.control_height);
            top = field.height() + 8.0;
            ui.at(id.with("search"), field, |ui| {
                let r = ui.add(TextField::new(tr("Search the vault"), &mut o.search).search().width(field.width()).max_length(100));
                if std::mem::take(&mut o.find_now) {
                    ui.ctx.set_focus(Some(r.id));
                }
                o.typing = r.focused;
            });
        }
        let found = o.found();
        let mut did = None;
        ui.at(id.with("rows"), rect(all.min.x, all.min.y + top, all.width(), all.height() - top), |ui| {
            if o.items.is_empty() {
                if kit::empty(ui, icons::KEY, tr("The vault is empty"), tr("Put in the first password, or let the vault make one."), Some(tr("New entry"))) {
                    o.add(ui);
                }
            } else if found.is_empty() {
                if kit::empty(ui, icons::SEARCH, tr("Nothing found."), "", Some(tr("Show all"))) {
                    o.search.clear();
                }
            } else {
                ui.spacing = 2.0;
                let scroll = Scroll::vertical().id("items").insets(0.0, 12.0);
                scroll.show_items(
                    ui,
                    48.0,
                    found.len(),
                    |n| o.items[found[n]].id,
                    |ui, n| {
                        let i = &o.items[found[n]];
                        let r =
                            Row { icon: Some(icons::KEY), title: &i.title, detail: &i.user, selected: o.picked == Some(i.id), ..Row::default() }.show(ui, i.id);
                        if r.clicked {
                            did = Some((i.id, Act::Pick));
                        }
                        r.context_menu(ui, |ui| did = act_menu(ui, i).map(|a| (i.id, a)).or(did));
                    },
                );
            }
        });
        if let Some((id, act)) = did {
            self.act(ui, id, act);
        }
    }

    fn page(&mut self, ui: &mut Ui, narrow: bool) {
        let State::Open(o) = &mut self.state else { return };
        let Some(i) = o.item().cloned() else {
            if !o.items.is_empty() {
                kit::empty(ui, icons::KEY, tr("Nothing is chosen"), tr("Choose an entry in the list."), None);
            }
            return;
        };
        let names = ui.ctx.theme.words.calendar;
        let mut did = None;
        Scroll::vertical().id(("page", i.id)).content_width(kit::PAGE).show(ui, |ui| {
            ui.padded(if narrow { 14.0 } else { 24.0 }, |ui| {
                ui.row(|ui| {
                    if narrow && tool(ui, icons::CHEVRON_LEFT, tr("Back")) {
                        o.pick(None);
                        ui.ctx.request_repaint();
                    }
                    ui.row_right(|ui| {
                        if tool(ui, icons::TRASH, tr("Remove")) {
                            did = Some(Act::Remove);
                        }
                        if ui.add(Button::new(tr("Edit")).icon(icons::PENCIL)).tooltip(ui, "Ctrl+E").clicked {
                            did = Some(Act::Edit);
                        }
                    });
                });
                ui.heading(words::spaced(&i.title));
                ui.space(4.0);
                ui.spacing = 4.0;
                if !i.user.is_empty() {
                    fact(ui, icons::USER, tr("User name"), &i.user, 44.0, |ui| {
                        if tool(ui, icons::COPY, tr("Copy user name")) {
                            did = Some(Act::CopyUser);
                        }
                    });
                }
                if !i.password.is_empty() {
                    // As many dots for every password, so that they do not tell its length.
                    let hidden = "•".repeat(12);
                    fact(ui, icons::KEY, tr("Password"), if o.shown { &i.password } else { &hidden }, 88.0, |ui| {
                        if tool(ui, icons::COPY, tr("Copy password")) {
                            did = Some(Act::CopyPassword);
                        }
                        if tool(ui, if o.shown { icons::EYE_OFF } else { icons::EYE }, tr(if o.shown { "Hide" } else { "Show" })) {
                            o.shown = !o.shown;
                        }
                    });
                }
                if !i.site.is_empty() {
                    fact(ui, icons::GLOBE, tr("Address on the web"), &i.site, 0.0, |_| {});
                }
                if !i.note.is_empty() {
                    fact(ui, icons::NOTE, tr("Note"), &i.note, 0.0, |_| {});
                }
                if !i.password.is_empty() {
                    ui.space(4.0);
                    ui.caption(format!("{} {}", tr("Password since"), day_text(&names, Date::from_days((i.since / 86400) as i64))));
                }
            });
        });
        if let Some(act) = did {
            self.act(ui, i.id, act);
        }
    }

    /// The page to write an entry.
    fn form(&mut self, ui: &mut Ui) {
        const FOOT: f32 = 60.0;
        let State::Open(o) = &mut self.state else { return };
        let Some(f) = &mut o.form else { return };
        let (mut save, mut cancel) = (false, false);
        if ui.ctx.has_keyboard() {
            save = ui.ctx.input.take_shortcut('s');
            cancel = ui.ctx.take_escape();
        }
        let all = ui.area();
        let id = ui.id();
        ui.at(id.with("fields"), rect(all.min.x, all.min.y, all.width(), all.height() - FOOT), |ui| {
            Scroll::vertical().id("fields").content_width(kit::PAGE).show(ui, |ui| {
                ui.padded(24.0, |ui| save |= f.fields(ui));
            });
        });
        ui.at(id.with("foot"), rect(all.min.x, all.max.y - FOOT, all.width(), FOOT), |ui| {
            ui.centered(kit::PAGE, |ui| {
                ui.padded(Insets::symmetric(24.0, 12.0), |ui| {
                    ui.row_right(|ui| {
                        cancel |= ui.button(tr("Cancel")).clicked;
                        save |= ui.prominent_button(tr("Save")).clicked;
                    });
                });
            });
        });
        if cancel && f.is_changed() {
            f.asking = true;
        } else if cancel {
            o.form = None;
            return ui.ctx.request_repaint();
        }
        if f.asking
            && ui.alert(&mut f.asking, tr("Discard the changes?"), tr("What you have written is lost."), &[tr("Discard"), tr("Keep editing")]) == Some(0)
        {
            o.form = None;
            return ui.ctx.request_repaint();
        }
        if !save {
            return;
        }
        f.item.title = f.item.title.trim().into();
        if f.item.title.is_empty() {
            (f.error, f.focus) = ("Type a name for the entry.", true);
            return;
        }
        let Some(f) = o.form.take() else { return };
        let mut new = f.item;
        if new.password != f.before.password {
            new.since = local_secs();
        }
        if new.id == NEW {
            new.id = o.items.iter().map(|i| i.id + 1).max().unwrap_or(1);
        }
        o.search.clear();
        o.pick(Some(new.id));
        self.change(|all| {
            all.retain(|i| i.id != new.id);
            all.push(new);
        });
        ui.ctx.request_repaint();
    }

    /// The window to change the master password.
    fn change_master(&mut self, ui: &mut Ui) {
        let busy = self.work.is_some();
        let State::Open(o) = &mut self.state else { return };
        let Some(t) = &mut o.typed else { return };
        let (mut open, mut go, mut cancel) = (true, false, false);
        ui.modal("master", &mut open, 380.0, |ui| {
            ui.subheading(tr("Change the master password"));
            ui.enabled(!busy, |ui| {
                go |= master(ui, tr("The present one"), &mut t.old, tr(t.error), &mut t.focus);
                go |= master(ui, tr("The new one"), &mut t.new, "", &mut false);
                go |= master(ui, tr("The same again"), &mut t.again, "", &mut false);
                ui.row_right(|ui| {
                    if busy {
                        ui.secondary(tr("One moment…"));
                        ui.spinner();
                    } else {
                        cancel = ui.button(tr("Cancel")).clicked;
                        go |= ui.prominent_button(tr("Change")).clicked;
                    }
                });
            });
        });
        if go && !busy {
            self.begin(Goal::Change);
            ui.ctx.request_repaint();
        } else if (cancel || !open) && !busy {
            o.typed = None;
        }
    }
}

impl Form {
    /// Returns whether Enter was pressed in a field of one line.
    fn fields(&mut self, ui: &mut Ui) -> bool {
        ui.spacing = 12.0;
        let width = ui.available_width();
        let i = &mut self.item;
        let mut enter = false;
        ui.heading(tr(if i.id == NEW { "New entry" } else { "Edit entry" }));
        let r = ui.add(
            TextField::new(tr("Name, such as a site or a program"), &mut i.title).icon(icons::TAG).width(width).max_length(MAX_TEXT).error(tr(self.error)),
        );
        if std::mem::take(&mut self.focus) {
            ui.ctx.set_focus(Some(r.id));
        }
        enter |= r.submitted(ui);
        enter |= ui.add(TextField::new(tr("User name"), &mut i.user).icon(icons::USER).width(width).max_length(MAX_TEXT)).submitted(ui);
        ui.row(|ui| {
            let field =
                TextField::new(tr("Password"), &mut *i.password).icon(icons::KEY).width(width - ui.ctx.theme.control_height - ui.spacing).max_length(MAX_TEXT);
            enter |= ui.add(if self.shown { field } else { field.password() }).submitted(ui);
            if tool(ui, if self.shown { icons::EYE_OFF } else { icons::EYE }, tr(if self.shown { "Hide" } else { "Show" })) {
                self.shown = !self.shown;
            }
        });
        ui.section(tr("Make a password"), |ui| {
            ui.setting(tr("Length"), |ui| {
                ui.label(self.mix.length.to_string());
                ui.add(Slider::new(tr("Length"), &mut self.mix.length, 12..=40).width(130.0));
            });
            ui.setting(tr("Digits"), |ui| ui.add(Toggle::new(tr("Digits"), &mut self.mix.digits).hide_label()));
            ui.setting(tr("Symbols"), |ui| ui.add(Toggle::new(tr("Symbols"), &mut self.mix.symbols).hide_label()));
            if ui.add(Button::new(tr("Make one")).icon(icons::SHUFFLE)).clicked {
                (i.password, self.shown) = (make(self.mix), true);
            }
        });
        enter |= ui.add(TextField::new(tr("Address on the web"), &mut i.site).icon(icons::GLOBE).width(width).max_length(MAX_TEXT)).submitted(ui);
        ui.add(TextField::new(tr("Note"), &mut *i.note).rows(3).width(width).max_length(MAX_NOTE));
        enter
    }
}

impl Program for Vault {
    fn header(&mut self, ui: &mut Ui) {
        self.finish(ui);
        if let Some(wait) = self.tick(uptime_ms()) {
            ui.ctx.request_repaint_after(Duration::from_millis(wait + 50));
        }
        self.keys(ui);
        let narrow = kit::is_narrow(ui);
        let State::Open(o) = &mut self.state else { return };
        o.typing = false;
        let mut lock = false;
        ui.row_right(|ui| {
            if o.form.is_none() {
                more(ui, tr("More"), 250.0, |ui| {
                    if ui.add(MenuItem::new(tr("Change the master password…")).icon(icons::LOCK)).clicked {
                        o.typed = Some(Typed::focused());
                    }
                });
                if narrow {
                    if tool(ui, icons::PLUS, tr("New entry (Ctrl+N)")) {
                        o.add(ui);
                    }
                } else if ui.add(Button::new(tr("New entry")).icon(icons::PLUS).prominent()).tooltip(ui, "Ctrl+N").clicked {
                    o.add(ui);
                }
            }
            lock = tool(ui, icons::LOCK, tr("Lock (Ctrl+L)"));
        });
        if lock {
            self.lock();
            ui.ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        let State::Open(o) = &self.state else { return self.closed(ui) };
        let (has_form, picked, is_empty) = (o.form.is_some(), o.picked.is_some(), o.items.is_empty());
        let mut all = ui.available();
        let id = ui.id();
        if let Some(e) = &self.trouble {
            let changed = self.place.changed();
            let head = ui.at(id.with("trouble"), all.shrink(12.0), |ui| {
                Banner::error(tr("Cannot save")).text(e.as_str()).action(tr(if changed { "Load it again" } else { "Try again" })).show(ui)
            });
            all.min.y = head.rect.max.y;
            if head.inner {
                if changed {
                    self.trouble = None;
                    self.look_again();
                } else {
                    self.save();
                }
                ui.ctx.request_repaint();
                return;
            }
        }
        let narrow = kit::is_narrow(ui);
        if has_form {
            ui.at(id.with("form"), all, |ui| self.form(ui));
        } else if narrow && picked {
            ui.at(id.with("page"), all, |ui| self.page(ui, true));
        } else {
            let width = if narrow || is_empty { all.width() } else { LIST };
            let list = rect(all.min.x + 8.0, all.min.y + 8.0, width - 16.0, all.height() - 8.0);
            ui.at(id.with("list"), list, |ui| self.list(ui));
            if width < all.width() {
                let r = rect(all.min.x + width, all.min.y, all.width() - width, all.height());
                ui.at(id.with("page"), r, |ui| self.page(ui, false));
            }
        }
        self.change_master(ui);
    }

    fn system_event(&mut self, _: &mut Context, e: &abi::Event) -> bool {
        // First what is due: an event after a long time must not keep the vault open.
        let now = uptime_ms();
        self.tick(now);
        match e.kind {
            ev::KEY_DOWN | ev::MOUSE_DOWN | ev::MOUSE_MOVE | ev::WHEEL => self.last = now,
            ev::FOCUS => self.look_again(),
            _ => {}
        }
        false
    }

    fn close_requested(&mut self, _: &mut Context) -> bool {
        if let State::Open(o) = &mut self.state
            && let Some(f) = o.form.as_mut().filter(|f| f.is_changed())
        {
            f.asking = true;
            return false;
        }
        let may = self.trouble.is_none() || std::mem::replace(&mut self.warned, true);
        if may {
            self.clear_clip();
        }
        may
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    App::new("Password Vault").size(860.0, 600.0).run_program(Vault::new(FILE));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vault in a folder of its own, open, with one entry.
    fn open_vault(name: &str) -> (Vault, String) {
        let folder = std::env::temp_dir().join(format!("ochre-vault-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("v").to_str().unwrap().to_owned();
        let mut v = Vault::new(&path);
        assert!(matches!(v.state, State::New));
        v.state = State::Open(Box::new(Open::new(Recipe::new().key("one"), Vec::new())));
        v.change(|all| all.push(Item { id: 1, title: "Mail".into(), password: Zeroizing::new("s3cret".into()), ..Item::default() }));
        assert!(v.trouble.is_none());
        (v, path)
    }

    fn key(v: &Vault, password: &str) -> Key {
        Recipe::of(&v.file).unwrap().key(password)
    }

    fn end(path: &str) {
        std::fs::remove_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
    }

    #[test]
    fn it_locks_itself_and_keeps_what_was_not_finished() {
        let (mut v, path) = open_vault("idle");
        let State::Open(o) = &mut v.state else { panic!() };
        o.form = Some(Form::new(o.items[0].clone()));
        o.form.as_mut().unwrap().item.user = "malee".into();
        assert_eq!(v.tick(v.last + IDLE_MS - 1), Some(1));
        assert!(matches!(v.state, State::Open(_)));
        v.tick(v.last + IDLE_MS);
        assert!(matches!(v.state, State::Locked));
        assert!(!v.draft.as_ref().unwrap().windows(5).any(|w| w == b"malee"));
        v.open(key(&v, "one"));
        let State::Open(o) = &v.state else { panic!() };
        let f = o.form.as_ref().unwrap();
        assert_eq!((f.item.user.as_str(), f.item.id, f.before.id), ("malee", 1, 1));
        end(&path);
    }

    #[test]
    fn another_master_password_locks_out_the_old_one() {
        let (mut v, path) = open_vault("change");
        assert!(v.change_key(Recipe::new().key("two")));
        v.lock();
        assert!(key(&v, "one").open(&v.file).is_none());
        v.open(key(&v, "two"));
        assert!(matches!(&v.state, State::Open(o) if o.items.len() == 1));
        end(&path);
    }

    #[test]
    fn what_another_window_wrote_stays() {
        let (mut v, path) = open_vault("other");
        std::fs::write(&path, b"of somebody else").unwrap();
        v.change(|all| all.clear());
        assert!(v.trouble.is_some() && std::fs::read(&path).unwrap() == b"of somebody else");
        // Nothing is lost when it locks now.
        v.lock();
        v.open(key(&v, "one"));
        assert!(matches!(&v.state, State::Open(o) if o.items.is_empty()) && v.trouble.is_some());
        end(&path);
    }

    #[test]
    fn a_damaged_file_is_not_touched() {
        let (mut v, path) = open_vault("damaged");
        let mut file = std::fs::read(&path).unwrap();
        file[0] ^= 1;
        std::fs::write(&path, &file).unwrap();
        v.load();
        assert!(matches!(v.state, State::Broken(_)) && std::fs::read(&path).unwrap() == file);
        end(&path);
    }

    #[test]
    fn a_master_password_is_checked() {
        let secret = |s: &str| Zeroizing::new(s.to_owned());
        let mut t = Typed { new: secret("short"), again: secret("short"), ..Typed::default() };
        assert!(t.check().is_err());
        (t.new, t.again) = (secret("สวัสดีครับผม"), secret("สวัสดีครับ"));
        assert!(t.check().is_err());
        t.again = t.new.clone();
        assert!(t.check().is_ok());
    }
}
