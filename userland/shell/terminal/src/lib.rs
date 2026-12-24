//! Terminal: runs commands and shows what they write.
//!
//! The parts: `lang` reads what is typed, `shell` runs it in a thread of its own, `builtins` has the
//! commands that are a part of the terminal, `screen` keeps what programs write, `prompt` and `view`
//! draw it, and `tab` puts all of that together for one terminal.
//!
//! Two more programs use them without a window: `tty` is `sh`, the shell for a terminal that is
//! already there, and `console` is the terminal of the text mode, right on the screen.

mod builtins;
mod complete;
pub mod console;
mod edit;
mod keys;
mod lang;
mod prompt;
mod screen;
mod shell;
mod tab;
pub mod tty;
mod view;
mod words;

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

use abi::{ev, key, mods};
use alovira::prelude::*;
use alovira::{icons, kit};

use shell::{lock, read_history};
use tab::{Tab, Wish};

/// Size of the text when nothing was chosen, and how far it goes.
const USUAL_TEXT: f32 = 13.5;
const SMALLEST: f32 = 8.0;
const LARGEST: f32 = 32.0;
/// More terminals at the same time are a mistake.
const MOST_TABS: usize = 24;
/// Where the settings keep the size of the text.
const SIZE_KEY: &str = "terminal.text_size";

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--do") {
        std::process::exit(shell::alone(&args[1..]));
    }
    // Files opens scripts with this.
    if let [run, file] = &args[..]
        && run == "--run"
    {
        let file = shell::normal(file);
        let (folder, name) = file.rsplit_once('/').unwrap_or(("", &file));
        let program = Terminal::new(if folder.is_empty() { "/".into() } else { folder.into() });
        program.tabs[0].session.enter(format!("basic {}", lang::quote(&format!("./{name}"))));
        return App::new("Terminal").size(780.0, 480.0).run_program(program);
    }
    let folder = args.first().filter(|a| !a.is_empty()).map(|a| shell::normal(a)).filter(|p| rt::fs::stat(p).is_ok_and(|s| s.is_dir != 0));
    let program = Terminal::new(folder.unwrap_or_else(|| "/home".into()));
    App::new("Terminal").size(780.0, 480.0).run_program(program);
}

struct Terminal {
    tabs: Vec<Tab>,
    now: usize,
    next_id: u64,
    history: Arc<Mutex<Vec<String>>>,
    text: f32,
    find: Option<Find>,
    /// The list of lines typed before is shown.
    recalls: bool,
    /// A menu of the title bar is open.
    menu_open: bool,
    /// The tab that was in view last.
    shown: Option<u64>,
}

#[derive(Default)]
struct Find {
    text: String,
    field: Option<Id>,
    /// It gets the keyboard with the next frame.
    fresh: bool,
}

impl Terminal {
    fn new(folder: String) -> Self {
        let history = Arc::new(Mutex::new(read_history()));
        let text = rt::settings::get_str(SIZE_KEY).and_then(|s| s.parse().ok()).filter(|s: &f32| s.is_finite()).unwrap_or(USUAL_TEXT);
        let mut t = Self {
            tabs: Vec::new(),
            now: 0,
            next_id: 0,
            history,
            text: text.clamp(SMALLEST, LARGEST),
            find: None,
            recalls: false,
            menu_open: false,
            shown: None,
        };
        t.open(&folder);
        t.greet();
        t
    }

    fn open(&mut self, folder: &str) {
        if self.tabs.len() >= MOST_TABS {
            return;
        }
        let tab = Tab::new(self.next_id, folder, self.history.clone());
        self.next_id += 1;
        tab.session.start();
        self.now = (self.now + 1).min(self.tabs.len());
        self.tabs.insert(self.now, tab);
        self.close_find();
    }

    fn greet(&self) {
        let i = rt::sysinfo();
        let arch = if i.arch == 1 { "x86_64" } else { "AArch64" };
        let s = &self.tabs[0].session;
        s.print(&format!("Ochre OS {} — {arch} · {} CPUs · {} MB RAM\n", abi::VERSION.trim_start_matches("Ochre "), i.ncpu, i.total_mem >> 20), shell::DIM);
        s.print("Type 'help' to see what you can do, or press Tab.\n", shell::DIM);
    }

    fn close(&mut self, i: usize) {
        self.tabs[i].session.close();
        if self.tabs.len() == 1 {
            std::process::exit(0);
        }
        self.tabs.remove(i);
        if self.now > i || self.now == self.tabs.len() {
            self.now -= 1;
        }
        self.close_find();
    }

    fn go_to(&mut self, i: usize) {
        if i != self.now {
            self.now = i;
            self.close_find();
        }
    }

    fn close_find(&mut self) {
        self.find = None;
        self.tabs.iter_mut().for_each(Tab::end_finding);
    }

    fn do_wish(&mut self, w: Wish) {
        match w {
            Wish::NewTab => {
                let folder = lock(&self.tabs[self.now].session.shell).folder.clone();
                self.open(&folder);
            }
            Wish::Find => self.find.get_or_insert_default().fresh = true,
        }
    }

    fn set_text(&mut self, size: f32) {
        self.text = size.clamp(SMALLEST, LARGEST);
        let _ = rt::settings::store_str(SIZE_KEY, &self.text.to_string());
    }

    /// Keys of the window itself. They work also while a program gets all others.
    fn window_key(&mut self, e: &abi::Event) -> bool {
        let held = |m: u16| e.mods & m != 0;
        if !held(mods::CTRL) || held(mods::ALT) {
            return false;
        }
        let shift = held(mods::SHIFT);
        let n = self.tabs.len();
        match e.code {
            key::EQUAL | key::KP_PLUS => self.set_text(self.text + 1.0),
            key::MINUS | key::KP_MINUS => self.set_text(self.text - 1.0),
            key::N0 | key::KP_0 => self.set_text(USUAL_TEXT),
            key::TAB => self.go_to((self.now + if shift { n - 1 } else { 1 }) % n),
            c if shift && c == key::letter(b't') => self.do_wish(Wish::NewTab),
            c if shift && c == key::letter(b'f') => self.do_wish(Wish::Find),
            c if shift && c == key::letter(b'w') => self.close(self.now),
            c if (key::N1..key::N0).contains(&c) => {
                let i = (c - key::N1) as usize;
                if i < n {
                    self.go_to(i);
                }
            }
            _ => return false,
        }
        true
    }

    // ---- Title bar ----

    fn strip(&mut self, ui: &mut Ui, room: f32) {
        let (mut to, mut away, mut place) = (None, None, (0.0, 0.0));
        let height = ui.ctx.theme.control_height;
        let strip = || Scroll::horizontal().id("tabs").width(room).height(height).fade_sides(12.0, 12.0);
        strip().show(ui, |ui| {
            ui.spacing = 4.0;
            let start = ui.cursor().x;
            for (i, t) in self.tabs.iter().enumerate() {
                ui.keyed(t.id, |ui| {
                    let r = ui.add(Chip::new(t.label()).selected(i == self.now).removable());
                    if r.changed {
                        away = Some(i);
                    } else if r.clicked {
                        to = Some(i);
                    }
                    if i == self.now {
                        place = (r.rect.min.x - start, r.rect.max.x - start);
                    }
                });
            }
        });
        // The tab that is new in front comes into view.
        if self.shown != Some(self.tabs[self.now].id) {
            self.shown = Some(self.tabs[self.now].id);
            let at = strip().offset(ui).x;
            let x = at.min(place.0 - 16.0).max(place.1 + 16.0 - room);
            if x != at {
                strip().scroll_to(ui, vec2(x, 0.0));
            }
        }
        if let Some(i) = away {
            self.close(i);
        } else if let Some(i) = to {
            self.go_to(i);
        }
    }

    /// The tabs in a menu, where there is no room for them.
    fn strip_menu(&mut self, ui: &mut Ui) {
        let label = format!("{}/{}", self.now + 1, self.tabs.len());
        let to = MenuButton::new(label).name(tr("Tabs")).menu_width(240.0).show(ui, |ui| {
            let mut to = None;
            for (i, t) in self.tabs.iter().enumerate() {
                if ui.keyed(t.id, |ui| ui.add(MenuItem::new(t.label()).checked(i == self.now)).clicked).inner {
                    to = Some((i, false));
                }
            }
            ui.separator();
            if ui.add(MenuItem::new(tr("Close tab")).icon(icons::CLOSE).shortcut("Ctrl+Shift+W")).clicked {
                to = Some((self.now, true));
            }
            to
        });
        self.menu_open |= to.is_some();
        match to.flatten() {
            Some((i, true)) => self.close(i),
            Some((i, false)) => self.go_to(i),
            None => {}
        }
    }

    // ---- Panels ----

    fn finder(&mut self, ui: &mut Ui) {
        let tab = &mut self.tabs[self.now];
        let Some(find) = &mut self.find else { return };
        tab.find(&find.text);
        let area = ui.area();
        let width = 360.0_f32.min(area.width() - 16.0);
        let place = rect(area.max.x - width - 12.0, area.min.y + 8.0, width, 16.0 + ui.ctx.theme.control_height);
        let count = match tab.found.all.len() {
            _ if find.text.is_empty() => String::new(),
            0 => tr("None").into(),
            n => format!("{}/{n}", tab.found.at + 1),
        };
        let (mut step, mut close) = (None, false);
        Panel::new("find", place).corners(Corners::Smooth(14.0)).padding(8.0).show(ui, |ui| {
            close = ui.ctx.take_escape();
            let small = ui.ctx.theme.control_height * 0.86;
            ui.row(|ui| {
                ui.spacing = 4.0;
                let field = TextField::new(tr("Find"), &mut find.text).suffix(count.as_str()).max_length(200);
                let r = ui.add(field.width((ui.available_width() - 3.0 * (small + 4.0)).max(90.0)));
                find.field = Some(r.id);
                if std::mem::take(&mut find.fresh) {
                    ui.ctx.set_focus(Some(r.id));
                }
                if r.submitted(ui) {
                    // The newest are the last ones, so Enter goes up.
                    step = Some(!ui.ctx.input.modifiers.shift);
                }
                for (icon, name, back) in [(icons::ARROW_UP, "Find previous", true), (icons::ARROW_DOWN, "Find next", false)] {
                    if ui.add(Button::icon_only(icon).clear().small()).tooltip(ui, tr(name)).clicked {
                        step = Some(back);
                    }
                }
                close |= ui.add(Button::icon_only(icons::CLOSE).clear().small()).tooltip(ui, tr("Close")).clicked;
            });
        });
        if let Some(back) = step {
            tab.find_next(back);
            ui.ctx.request_repaint();
        }
        if close {
            self.close_find();
            ui.ctx.set_focus(None);
        }
    }

    /// Lines typed before, to choose from.
    fn recall(&mut self, ui: &mut Ui) {
        if !self.recalls {
            return;
        }
        let mut lines: Vec<String> = Vec::new();
        let mut known = std::collections::HashSet::new();
        for l in lock(&self.history).iter().rev() {
            if known.insert(l.clone()) {
                lines.push(l.clone());
            }
        }
        let items: Vec<PaletteItem> = lines.iter().map(|l| PaletteItem::new(l.as_str()).icon(icons::HISTORY)).collect();
        let palette = CommandPalette::new(tr("Find a line you typed before")).empty(tr("No line has these words"));
        if let Some(i) = palette.show(ui, &mut self.recalls, &items) {
            self.tabs[self.now].line.set(&lines[i]);
        }
    }
}

impl Program for Terminal {
    fn header(&mut self, ui: &mut Ui) {
        self.menu_open = false;
        let icons_room = 2.0 * (ui.ctx.theme.control_height + 6.0);
        if self.tabs.len() > 1 {
            if kit::is_narrow(ui) {
                self.strip_menu(ui);
            } else {
                let room = (ui.available_width() - icons_room - 12.0).max(60.0);
                self.strip(ui, room);
            }
        }
        ui.row_right(|ui| {
            for (icon, name, wish) in [(icons::PLUS, "New tab (Ctrl+T)", Wish::NewTab), (icons::SEARCH, "Find (Ctrl+F)", Wish::Find)] {
                if ui.add(Button::icon_only(icon)).tooltip(ui, tr(name)).clicked {
                    self.do_wish(wish);
                }
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        // `exit` ends a terminal, the last one ends the program.
        while let Some(i) = self.tabs.iter().position(|t| t.session.exit.load(Relaxed) && !t.session.is_running()) {
            self.close(i);
        }
        let own_field = self.find.as_ref().and_then(|f| f.field);
        let typing_elsewhere = self.recalls || own_field.is_some() && ui.ctx.focus() == own_field;
        let here = ui.ctx.input.focused && !typing_elsewhere;
        let id = ui.id().with(("tab", self.tabs[self.now].id));
        let area = ui.area();
        let wish = ui.at(id, area, |ui| self.tabs[self.now].ui(ui, self.text, here)).inner;
        self.finder(ui);
        self.recall(ui);
        if let Some(w) = wish {
            self.do_wish(w);
            ui.ctx.request_repaint();
        }
        // A button that was clicked gives the keyboard back.
        let open = self.recalls || self.menu_open || self.tabs[self.now].menu_open || self.find.as_ref().is_some_and(|f| f.fresh || f.field.is_none());
        if !open && ui.ctx.focus().is_some() && ui.ctx.focus() != self.find.as_ref().and_then(|f| f.field) && !ui.ctx.input.down {
            ui.ctx.set_focus(None);
        }
        // The clock of the prompt goes on.
        let (.., seconds) = rt::time::civil(rt::time::local_secs());
        if !self.tabs[self.now].session.is_running() {
            ui.ctx.request_repaint_after(std::time::Duration::from_secs(u64::from(60 - seconds.min(59))));
        }
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind != ev::KEY_DOWN || e.mods & mods::GUI != 0 {
            return false;
        }
        if self.window_key(e) {
            return true;
        }
        let in_field = self.find.as_ref().is_some_and(|f| f.fresh || f.field.is_some() && ctx.focus() == f.field);
        if in_field || self.recalls || self.menu_open || self.tabs[self.now].menu_open {
            return false;
        }
        if e.code == key::ESCAPE && self.find.is_some() {
            self.close_find();
            return true;
        }
        let raw = self.tabs[self.now].session.keys() == shell::Keys::Raw;
        if !raw && e.mods & (mods::CTRL | mods::ALT) == mods::CTRL && e.code == key::letter(b'r') {
            self.recalls = true;
            return true;
        }
        if !raw && e.code == key::F1 && e.mods == 0 {
            alovira::open_help();
            return true;
        }
        if let Some(w) = self.tabs[self.now].key(ctx, e) {
            self.do_wish(w);
        }
        true
    }

    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        self.tabs.iter().for_each(|t| t.session.close());
        true
    }
}
