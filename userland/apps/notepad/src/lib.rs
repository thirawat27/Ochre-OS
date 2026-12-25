//! Notepad: plain text in tabs, with find and replace, undo, line numbers and zoom. A file keeps
//! its encoding and its line ends. Other programs show and edit text with [`view`] too, and use
//! [`words`] and [`parts`].

pub mod buffer;
mod file;
pub mod format;
pub mod parts;
pub mod print;
pub mod spell;
pub mod view;
pub mod words;

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use abi::{ev, key, mods};
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{FileDialog, Response, choose_all, drag, files, icons, is_thai, kit, waker};

use buffer::{Buffer, Pos, Wanted, pos};
use file::{File, Stamp};
use format::{Encoding, LineEnd};
use spell::Spell;
use view::View;

/// Where new files go.
const FOLDER: &str = "/home/Documents";
/// Files up to this size are read at once, larger ones in the background.
const QUICK: u64 = 1 << 20;
/// Most places that are marked while searching.
const MOST_FOUND: usize = 10_000;
/// Most files that are opened when they are dropped at once.
const AT_ONCE: usize = 12;
/// Whether to check the spelling of texts and of source code: the settings, and what they are at first.
const SPELLING: [(&str, i64); 2] = [("notepad.spelling", 1), ("notepad.spelling_code", 0)];
/// Seconds that the menu of a wrong word waits for suggestions. After that it opens without them.
const WAIT: f64 = 0.4;

/// A text that is open.
struct Tab {
    id: u64,
    buffer: Buffer,
    view: View,
    path: Option<String>,
    encoding: Encoding,
    end: LineEnd,
    /// The file as it was last read or written.
    stamp: Option<Stamp>,
    /// Another program has written the file since, and there are changes here.
    stale: bool,
    /// It is still being read.
    reading: bool,
}

impl Tab {
    fn new(id: u64) -> Self {
        Self {
            id,
            buffer: Buffer::default(),
            view: View::default(),
            path: None,
            encoding: Encoding::Utf8,
            end: LineEnd::Unix,
            stamp: None,
            stale: false,
            reading: false,
        }
    }

    fn name(&self) -> &str {
        self.path.as_deref().map_or(tr("Untitled"), |p| p.rsplit('/').next().unwrap_or(p))
    }

    /// The name with a dot in front of it while there are changes to save.
    fn label(&self) -> String {
        format!("{}{}", if self.buffer.is_modified() { "• " } else { "" }, self.name())
    }

    /// Whether it is source code, which has a switch of its own for the spelling.
    fn is_code(&self) -> bool {
        self.path.as_deref().is_some_and(spell::is_code)
    }

    fn is_untouched(&self) -> bool {
        self.path.is_none() && self.buffer.is_empty() && !self.buffer.is_modified()
    }

    fn take(&mut self, f: File) {
        (self.buffer, self.encoding, self.end, self.stamp) = (f.buffer, f.encoding, f.end, f.stamp);
        (self.stale, self.reading) = (false, false);
        self.view.rewind();
    }
}

/// A question that has to be answered first.
enum Ask {
    /// Whether to save before a tab closes.
    Close(u64),
    /// The encoding of the file does not have this letter.
    Letter(u64, char),
    /// The file is no longer the one that was read.
    Replace(u64),
    /// Something that failed, and why.
    Trouble(&'static str, String),
}

#[derive(Default)]
struct Find {
    open: bool,
    text: String,
    new: String,
    exact: bool,
    whole: bool,
    replaces: bool,
    /// The field gets the keyboard.
    focus: bool,
    /// What was found, for which text of which tab.
    found: Vec<(Pos, Pos)>,
    of: Option<(Wanted, u64, u64)>,
}

/// The menu for the text.
#[derive(Default)]
struct TextMenu {
    /// The wrong word that it is about.
    word: Option<(Pos, Pos, String)>,
    /// The click that opens it, and since when it waits.
    waits: Option<(Response, f64)>,
}

/// What was chosen in it.
enum Chosen {
    Act(Action),
    /// Something else for the wrong word.
    Fix(String),
    Add,
    Ignore,
}

/// What was read in the background, by the number of the tab.
type News = (u64, Result<File, String>);

struct Notepad {
    tabs: Vec<Tab>,
    now: usize,
    ids: u64,
    find: Find,
    /// The dialog to go to a line is open, with what was typed.
    go: (bool, String),
    details: bool,
    /// Words and letters of the text, counted when that dialog opens.
    counted: (usize, usize),
    asks: Option<Ask>,
    /// The tab that waits for a name.
    naming: Option<u64>,
    /// Tabs to close when they are saved.
    leaving: Vec<u64>,
    /// The window closes after the last question.
    closing: bool,
    wrap: bool,
    numbers: bool,
    mono: bool,
    /// Whether to check the spelling of texts, and of source code.
    spelling: [bool; 2],
    spell: Option<Spell>,
    text_menu: TextMenu,
    print: print::Sheet,
    size: f32,
    news: (Sender<News>, Receiver<News>),
    later: Option<Action>,
    /// The tab that the strip of tabs has brought into view.
    shown: Option<u64>,
}

/// What a menu or a key asks for.
#[derive(Clone, Copy, PartialEq)]
enum Action {
    New,
    Open,
    Save,
    SaveAs,
    Print,
    CloseTab,
    Turn(bool),
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
    Find,
    Replace,
    Next(bool),
    Go,
    Details,
    Now,
    Wrap,
    Numbers,
    Mono,
    Spelling,
    Zoom(i32),
    Tab(bool),
}

/// The time and the day as one writes them.
fn time_and_date() -> String {
    let (y, mo, d, h, mi, _) = rt::time::civil(rt::time::local_secs());
    let year = if is_thai() && rt::config_get(abi::config::ERA_CE) != 1 { y + 543 } else { y };
    format!("{h:02}:{mi:02} {d}/{mo}/{year}")
}

/// Words and letters of a text.
fn count(b: &Buffer) -> (usize, usize) {
    let dictionary = words::Dictionary::system();
    let of_line = |l: &String| l.split_whitespace().map(|w| 1 + words::breaks(w, dictionary).len()).sum::<usize>();
    (b.lines().iter().map(of_line).sum(), b.lines().iter().map(|l| l.chars().count() + 1).sum::<usize>() - 1)
}

fn setting(name: &str, usual: i64) -> i64 {
    rt::settings::get_str(name).and_then(|v| v.parse().ok()).unwrap_or(usual)
}

impl Notepad {
    fn new(paths: &[String]) -> Self {
        let mut n = Self {
            tabs: vec![Tab::new(0)],
            now: 0,
            ids: 0,
            find: Find::default(),
            go: (false, String::new()),
            details: false,
            counted: (0, 0),
            asks: None,
            naming: None,
            leaving: Vec::new(),
            closing: false,
            wrap: setting("notepad.wrap", 1) != 0,
            numbers: setting("notepad.numbers", 0) != 0,
            mono: setting("notepad.mono", 0) != 0,
            spelling: SPELLING.map(|(name, usual)| setting(name, usual) != 0),
            spell: Some(Spell::default()),
            text_menu: TextMenu::default(),
            print: print::Sheet::default(),
            size: (setting("notepad.size", view::SIZE as i64) as f32).clamp(8.0, 48.0),
            news: channel(),
            later: None,
            shown: None,
        };
        for p in paths {
            n.open(p);
        }
        n.tab().view.take_focus();
        n
    }

    fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.now]
    }

    fn place_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn go_to(&mut self, tab: usize) {
        self.now = tab.min(self.tabs.len() - 1);
        self.tab().view.take_focus();
    }

    fn add(&mut self) -> &mut Tab {
        if !self.tabs[self.now].is_untouched() {
            self.ids += 1;
            self.tabs.push(Tab::new(self.ids));
            self.now = self.tabs.len() - 1;
        }
        let tab = self.tab();
        tab.view.take_focus();
        tab
    }

    fn open(&mut self, path: &str) {
        if let Some(i) = self.tabs.iter().position(|t| t.path.as_deref() == Some(path)) {
            self.go_to(i);
            return;
        }
        match std::fs::metadata(path) {
            Ok(m) if m.len() > QUICK && m.is_file() => {
                let tab = self.add();
                (tab.path, tab.reading) = (Some(path.into()), true);
                let (id, path, tell) = (tab.id, path.to_owned(), self.news.0.clone());
                std::thread::spawn(move || {
                    _ = tell.send((id, File::read(&path)));
                    waker().wake();
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A new file with this name, which exists once it is saved.
                let tab = self.add();
                tab.path = Some(path.into());
                tab.buffer.mark_unsaved();
            }
            _ => match File::read(path) {
                Ok(f) => {
                    let tab = self.add();
                    tab.path = Some(path.into());
                    tab.take(f);
                }
                Err(e) => self.asks = Some(Ask::Trouble("Cannot open file", format!("{path}\n{e}"))),
            },
        }
    }

    /// Reads the file of a tab again.
    fn again(&mut self, i: usize) {
        let tab = &mut self.tabs[i];
        let Some(path) = &tab.path else { return };
        match File::read(path) {
            Ok(f) => {
                let caret = tab.buffer.caret;
                tab.take(f);
                tab.buffer.go(caret, false);
                tab.view.show_caret();
            }
            Err(e) => self.asks = Some(Ask::Trouble("Cannot open file", format!("{path}\n{e}"))),
        }
    }

    /// Writes a tab to its file, or asks for a name. `sure` when the user wants to replace what
    /// another program wrote.
    fn save(&mut self, ctx: &mut Context, i: usize, sure: bool) {
        let tab = &mut self.tabs[i];
        let Some(path) = tab.path.clone() else { return self.save_as(ctx, i) };
        if !sure && tab.stamp.is_some() && Stamp::of(&path).is_some_and(|s| Some(s) != tab.stamp) {
            self.asks = Some(Ask::Replace(tab.id));
            return;
        }
        match file::write(&path, &tab.buffer, tab.encoding, tab.end) {
            Ok(stamp) => {
                (tab.stamp, tab.stale) = (stamp, false);
                tab.buffer.mark_saved();
                let id = tab.id;
                if self.leaving.contains(&id) {
                    self.close(id);
                }
            }
            Err(file::Wrong::Letter(c)) => self.asks = Some(Ask::Letter(tab.id, c)),
            Err(file::Wrong::Disk(e)) => self.asks = Some(Ask::Trouble("Cannot save file", format!("{path}\n{e}"))),
        }
        if self.asks.is_some() {
            self.stay();
        }
    }

    /// Something went wrong, so nothing closes.
    fn stay(&mut self) {
        if !matches!(self.asks, Some(Ask::Letter(..) | Ask::Replace(_))) {
            self.leaving.clear();
            self.closing = false;
        }
    }

    fn save_as(&mut self, ctx: &mut Context, i: usize) {
        let tab = &self.tabs[i];
        let (folder, name) = match &tab.path {
            Some(p) => (p.rsplit_once('/').map_or("/", |p| p.0), tab.name()),
            None => (FOLDER, "Untitled.txt"),
        };
        ctx.choose_files(FileDialog::save("save").title(tr("Save as…")).starts_in(folder).file_name(name));
        self.naming = Some(tab.id);
    }

    /// Closes a tab without asking.
    fn close(&mut self, id: u64) {
        self.leaving.retain(|l| *l != id);
        let Some(i) = self.place_of(id) else { return };
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            self.ids += 1;
            self.tabs.push(Tab::new(self.ids));
        }
        self.go_to(self.now - usize::from(i < self.now || self.now >= self.tabs.len()));
    }

    /// Closes a tab, and asks first when something would be lost.
    fn ask_to_close(&mut self, i: usize) {
        let (id, modified) = (self.tabs[i].id, self.tabs[i].buffer.is_modified());
        if modified {
            self.now = i;
            self.asks = Some(Ask::Close(id));
        } else {
            self.close(id);
        }
    }

    /// Goes on with closing the window, one question after the other.
    fn leave(&mut self, ctx: &mut Context) {
        if !self.closing || self.asks.is_some() || self.naming.is_some() {
            return;
        }
        match self.tabs.iter().position(|t| t.buffer.is_modified()) {
            Some(i) => self.ask_to_close(i),
            None => ctx.command(Command::Close),
        }
    }

    fn hear(&mut self) {
        while let Ok((id, file)) = self.news.1.try_recv() {
            let Some(i) = self.place_of(id) else { continue };
            match file {
                Ok(f) => {
                    self.tabs[i].take(f);
                    self.tabs[i].view.take_focus();
                }
                Err(e) => {
                    let path = self.tabs[i].path.clone().unwrap_or_default();
                    self.close(id);
                    self.asks = Some(Ask::Trouble("Cannot open file", format!("{path}\n{e}")));
                }
            }
        }
    }

    /// Looks whether other programs have written the files.
    fn compare(&mut self) {
        for i in 0..self.tabs.len() {
            let tab = &mut self.tabs[i];
            let Some(now) = tab.path.as_deref().filter(|_| !tab.reading && tab.stamp.is_some()).and_then(Stamp::of) else { continue };
            if Some(now) == tab.stamp {
                continue;
            }
            if tab.buffer.is_modified() {
                tab.stale = true;
            } else {
                self.again(i);
            }
        }
    }

    fn toggle(on: &mut bool, name: &str) {
        *on = !*on;
        rt::settings::store(name, i64::from(*on));
    }

    fn act(&mut self, ui: &mut Ui, action: Action) {
        let now = self.now;
        let alone = self.tabs.len() == 1 && self.tabs[0].is_untouched();
        let Tab { view, buffer, .. } = &mut self.tabs[now];
        let mut edited = false;
        match action {
            Action::New => _ = self.add(),
            Action::Open => {
                let folder = self.tab().path.as_deref().and_then(|p| Some(p.rsplit_once('/')?.0.to_owned())).unwrap_or_else(|| FOLDER.into());
                let kinds = ["txt", "md", "ini", "rs", "log", "csv", "conf", "cfg", "json", "toml", "sh", "c", "h", "xml", "html"];
                ui.ctx.choose_files(FileDialog::open_many("open").title(tr("Open")).starts_in(folder).kind(tr("Text"), &kinds));
            }
            Action::Save => self.save(ui.ctx, now, false),
            Action::SaveAs => self.save_as(ui.ctx, now),
            Action::CloseTab if alone => ui.ctx.command(Command::Close),
            Action::CloseTab => self.ask_to_close(now),
            Action::Turn(back) => {
                let n = self.tabs.len();
                self.go_to((now + if back { n - 1 } else { 1 }) % n);
            }
            Action::Undo => edited = buffer.undo(),
            Action::Redo => edited = buffer.redo(),
            Action::Cut => view.cut(ui, buffer),
            Action::Copy => view.copy(ui, buffer),
            Action::Paste => {
                view.wants_paste = true;
                ui.ctx.command(Command::Paste);
            }
            Action::Delete if buffer.has_selection() => {
                buffer.insert("");
                edited = true;
            }
            Action::Delete => {}
            Action::SelectAll => buffer.select_all(),
            Action::Find | Action::Replace => {
                let chosen = buffer.selected();
                if !chosen.is_empty() && !chosen.contains('\n') && chosen.len() < 200 {
                    self.find.text = chosen;
                }
                self.find.replaces |= action == Action::Replace;
                (self.find.open, self.find.focus) = (true, true);
                return;
            }
            Action::Next(_) if self.find.text.is_empty() => (self.find.open, self.find.focus) = (true, true),
            Action::Next(back) => self.next(back, false),
            Action::Go => self.go = (true, String::new()),
            Action::Print => {
                let kind = if self.mono { print::Kind::Code } else { print::Kind::Plain };
                let text = print::Text { title: self.tabs[now].name().to_owned(), text: self.tabs[now].buffer.text("\n"), kind };
                self.print.open(text);
                return;
            }
            Action::Details => (self.details, self.counted) = (true, count(buffer)),
            Action::Now => {
                buffer.insert(&time_and_date());
                edited = true;
            }
            Action::Wrap => Self::toggle(&mut self.wrap, "notepad.wrap"),
            Action::Numbers => Self::toggle(&mut self.numbers, "notepad.numbers"),
            Action::Mono => Self::toggle(&mut self.mono, "notepad.mono"),
            Action::Spelling => {
                let code = usize::from(self.tabs[now].is_code());
                Self::toggle(&mut self.spelling[code], SPELLING[code].0);
            }
            Action::Zoom(0) => view.size = view::SIZE,
            Action::Zoom(by) => view.zoom(by as f32),
            Action::Tab(back) => view.tab(buffer, back),
        }
        if edited {
            self.tab().view.show_caret();
        }
        if matches!(action, Action::Zoom(_)) {
            self.size = self.tab().view.size;
            rt::settings::store("notepad.size", self.size as i64);
        }
        if !matches!(action, Action::Go | Action::Details | Action::Next(_)) {
            self.tab().view.take_focus();
        }
    }

    /// Selects the next place that was found, or the one before. While the user types, what is
    /// selected may stay.
    fn next(&mut self, back: bool, typing: bool) {
        self.search();
        let tab = &mut self.tabs[self.now];
        let (from, to) = tab.buffer.selection();
        let found = &self.find.found;
        let to_show = match (back, typing) {
            (true, _) => found.iter().rev().find(|f| f.1 <= from).or(found.last()),
            (_, true) => found.iter().find(|f| f.0 >= from).or(found.first()),
            _ => found.iter().find(|f| f.0 >= to && *f != &(from, to)).or(found.first()),
        };
        if let Some((from, to)) = to_show.copied() {
            tab.buffer.select(from, to);
            tab.view.show_caret();
        }
    }

    /// Finds all places again if the text or the words are new.
    fn search(&mut self) {
        let tab = &self.tabs[self.now];
        let of = Some((Wanted::new(&self.find.text, self.find.exact, self.find.whole), tab.id, tab.buffer.version()));
        if self.find.of != of {
            self.find.found = of.as_ref().map(|o| tab.buffer.find_all(&o.0, MOST_FOUND)).unwrap_or_default();
            self.find.of = of;
        }
    }

    fn shortcut(ctx: &mut Context) -> Option<Action> {
        if !ctx.has_keyboard() || !ctx.input.modifiers.command {
            return None;
        }
        let shift = ctx.input.modifiers.shift;
        let all = [
            ('n', Action::New),
            ('t', Action::New),
            ('o', Action::Open),
            ('s', if shift { Action::SaveAs } else { Action::Save }),
            ('p', Action::Print),
            ('w', Action::CloseTab),
            ('f', Action::Find),
            ('h', Action::Replace),
            ('g', Action::Go),
            ('l', Action::Go),
            ('=', Action::Zoom(1)),
            ('+', Action::Zoom(1)),
            ('-', Action::Zoom(-1)),
            ('0', Action::Zoom(0)),
        ];
        all.into_iter().find(|(k, _)| ctx.input.take_shortcut(*k)).map(|a| a.1)
    }

    /// The menu with everything.
    fn menu(&mut self, ui: &mut Ui) {
        let mut chosen = None;
        let on = [(Action::Wrap, self.wrap), (Action::Numbers, self.numbers), (Action::Mono, self.mono), (Action::Spelling, self.checks(self.now))];
        MenuButton::icon_only(icons::MORE).name(tr("More")).menu_width(250.0).show(ui, |ui| {
            let groups: [&[(&str, Icon, &str, Action)]; 4] = [
                &[
                    ("New tab", icons::PLUS, "Ctrl+N", Action::New),
                    ("Open…", icons::FOLDER_OPEN, "Ctrl+O", Action::Open),
                    ("Save", icons::SAVE, "Ctrl+S", Action::Save),
                    ("Save as…", icons::DOWNLOAD, "Ctrl+Shift+S", Action::SaveAs),
                    ("Print…", icons::PRINT, "Ctrl+P", Action::Print),
                    ("Close tab", icons::CLOSE, "Ctrl+W", Action::CloseTab),
                ],
                &[
                    ("Find and replace", icons::SEARCH, "Ctrl+F", Action::Replace),
                    ("Go to line…", icons::ARROW_TO_RIGHT, "Ctrl+G", Action::Go),
                    ("Time/Date", icons::CLOCK, "F5", Action::Now),
                ],
                &[
                    ("Word wrap", icons::TURN_DOWN_LEFT, "", Action::Wrap),
                    ("Line numbers", icons::NUMBERED_LIST, "", Action::Numbers),
                    ("Equal letter widths", icons::CODE, "", Action::Mono),
                    ("Check spelling", icons::TEXT, "", Action::Spelling),
                ],
                &[
                    ("Zoom in", icons::ZOOM_IN, "Ctrl++", Action::Zoom(1)),
                    ("Zoom out", icons::ZOOM_OUT, "Ctrl+-", Action::Zoom(-1)),
                    ("About this text…", icons::INFO, "", Action::Details),
                ],
            ];
            for (i, group) in groups.into_iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                for (name, icon, keys, action) in group {
                    let mut item = MenuItem::new(tr(name)).icon(*icon).shortcut(*keys);
                    if let Some((_, on)) = on.iter().find(|o| o.0 == *action) {
                        item = item.checked(*on);
                    }
                    if matches!(action, Action::Zoom(_)) {
                        item = item.keep_open();
                    }
                    if ui.add(item).clicked {
                        chosen = Some(*action);
                    }
                }
            }
        });
        if chosen.is_some() {
            self.later = chosen;
            ui.ctx.request_repaint();
        }
    }

    /// The tabs side by side.
    fn tab_strip(&mut self, ui: &mut Ui, room: f32) {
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
            self.ask_to_close(i);
        } else if let Some(i) = to {
            self.go_to(i);
        }
    }

    /// The tabs in a menu, where there is no room for them.
    fn tab_menu(&mut self, ui: &mut Ui) {
        let label = format!("{}/{}", self.now + 1, self.tabs.len());
        let to = MenuButton::new(label).name(tr("Tabs")).menu_width(240.0).show(ui, |ui| {
            let mut to = None;
            for (i, t) in self.tabs.iter().enumerate() {
                if ui.keyed(t.id, |ui| ui.add(MenuItem::new(t.label()).checked(i == self.now)).clicked).inner {
                    to = Some(i);
                }
            }
            to
        });
        if let Some(i) = to.flatten() {
            self.go_to(i);
        }
    }

    /// Whether the spelling of a tab is checked.
    fn checks(&self, tab: usize) -> bool {
        self.spelling[usize::from(self.tabs[tab].is_code())]
    }

    /// Takes in what is known about words, and lets the dictionary go when no tab needs it.
    fn hear_spelling(&mut self, ui: &mut Ui) {
        let used = (0..self.tabs.len()).any(|i| self.checks(i));
        let Some(spell) = &mut self.spell else { return };
        if let Some((what, why)) = spell.hear() {
            ui.toast(format!("{}: {why}", tr(what)));
        }
        if !used {
            spell.stop();
        }
    }

    /// The wrong word at the caret, or the one that is selected.
    fn wrong_word(&mut self) -> Option<(Pos, Pos, String)> {
        if !self.checks(self.now) {
            return None;
        }
        let b = &self.tabs[self.now].buffer;
        let (from, to) = b.selection();
        let line = b.line(from.line);
        let (a, z) = self.spell.as_mut()?.wrong_at(line, from.at)?;
        let word = (pos(from.line, a), pos(from.line, z), line[a..z].to_owned());
        (from == to || (from, to) == (word.0, word.1)).then_some(word)
    }

    /// The response that the menu belongs to. There is none while a click on a wrong word waits for
    /// suggestions, so that nothing moves below the pointer once the menu is there.
    fn wait_for_words(&mut self, ui: &mut Ui, r: Response) -> Option<Response> {
        let now = ui.ctx.time();
        if r.secondary_clicked {
            (self.text_menu.word, self.text_menu.waits) = (self.wrong_word(), None);
            if let (Some((_, _, word)), Some(spell)) = (&self.text_menu.word, &mut self.spell) {
                spell.look_up(word);
                self.text_menu.waits = Some((r, now));
            }
        }
        let Some((click, since)) = self.text_menu.waits else { return Some(r) };
        // It counts as open already, or the system would show its own menu for text fields.
        ui.ctx.set_open(r.id.with("context menu"), !r.pressed);
        if r.pressed {
            self.text_menu.waits = None;
        } else if self.suggestions().is_some() || now - since >= WAIT {
            self.text_menu.waits = None;
            return Some(click);
        } else {
            ui.ctx.request_repaint_after(Duration::from_secs_f64((WAIT - (now - since)).max(0.001)));
        }
        None
    }

    fn suggestions(&self) -> Option<Vec<String>> {
        self.spell.as_ref()?.suggestions(&self.text_menu.word.as_ref()?.2)
    }

    /// Does something about the wrong word of the menu.
    fn fix(&mut self, chosen: Chosen) {
        let (Some((from, to, word)), Some(spell)) = (self.text_menu.word.clone(), &mut self.spell) else { return };
        match chosen {
            Chosen::Fix(new) => {
                let Tab { view, buffer, .. } = &mut self.tabs[self.now];
                // The text may have changed since.
                if buffer.fit(to) == to && buffer.fit(from) == from && buffer.between(from, to) == word {
                    buffer.replace(from, to, &new);
                    view.show_caret();
                }
            }
            Chosen::Add => spell.add(&word),
            Chosen::Ignore => spell.ignore(&word),
            Chosen::Act(_) => {}
        }
        self.tab().view.take_focus();
    }

    /// The menu for the text.
    fn text_menu(&mut self, ui: &mut Ui, r: Response) -> Option<Chosen> {
        let r = self.wait_for_words(ui, r)?;
        let suggested = self.suggestions();
        let b = &self.tabs[self.now].buffer;
        let (undo, redo, chosen) = (b.can_undo(), b.can_redo(), b.has_selection());
        r.context_menu(ui, |ui| {
            let mut out = None;
            if self.text_menu.word.is_some() {
                for (i, word) in suggested.iter().flatten().enumerate() {
                    if ui.keyed(("suggestion", i), |ui| ui.add(MenuItem::new(word.as_str())).clicked).inner {
                        out = Some(Chosen::Fix(word.clone()));
                    }
                }
                if suggested.as_ref().is_none_or(Vec::is_empty) {
                    let label = if suggested.is_some() { "No suggestions" } else { "Looking for words…" };
                    ui.enabled(false, |ui| _ = ui.add(MenuItem::new(tr(label))));
                }
                ui.separator();
                for (name, icon, what) in [("Add to dictionary", icons::BOOK_PLUS, Chosen::Add), ("Ignore", icons::EYE_OFF, Chosen::Ignore)] {
                    if ui.add(MenuItem::new(tr(name)).icon(icon)).clicked {
                        out = Some(what);
                    }
                }
                ui.separator();
            }
            let items = [
                ("Undo", icons::UNDO, "Ctrl+Z", Action::Undo, undo),
                ("Redo", icons::REDO, "Ctrl+Y", Action::Redo, redo),
                ("Cut", icons::CUT, "Ctrl+X", Action::Cut, chosen),
                ("Copy", icons::COPY, "Ctrl+C", Action::Copy, chosen),
                ("Paste", icons::PASTE, "Ctrl+V", Action::Paste, true),
                ("Delete", icons::TRASH, "Del", Action::Delete, chosen),
                ("Select all", icons::TEXT_CURSOR, "Ctrl+A", Action::SelectAll, true),
            ];
            for (name, icon, keys, action, on) in items {
                if ui.enabled(on, |ui| ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked) {
                    out = Some(Chosen::Act(action));
                }
            }
            out
        })
        .flatten()
    }

    /// The panel with what to find, in the upper right corner of the text.
    fn finder(&mut self, ui: &mut Ui) {
        if !self.find.open {
            return;
        }
        self.search();
        let area = ui.area();
        let width = 400.0_f32.min(area.width() - 16.0);
        let height = ui.ctx.theme.control_height;
        let tall = 16.0 + height + if self.find.replaces { height + 8.0 } else { 0.0 };
        let place = rect(area.max.x - width - 8.0, area.min.y + 8.0, width, tall);
        let chosen = self.tabs[self.now].buffer.selection();
        let at = self.find.found.iter().position(|f| *f == chosen);
        let count = match (self.find.found.len(), at) {
            _ if self.find.text.is_empty() => String::new(),
            (0, _) => tr("None").into(),
            (n, None) => format!("{n}{}", if n == MOST_FOUND { "+" } else { "" }),
            (n, Some(i)) => format!("{}/{n}{}", i + 1, if n == MOST_FOUND { "+" } else { "" }),
        };
        let mut step = None;
        let mut close = false;
        Panel::new("find", place).corners(Corners::Smooth(14.0)).padding(8.0).show(ui, |ui| {
            close = ui.ctx.take_escape();
            let room = ui.available_width();
            let small = ui.ctx.theme.control_height * 0.86;
            ui.row(|ui| {
                ui.spacing = 4.0;
                if ui
                    .add(Button::icon_only(if self.find.replaces { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }).clear().small().id("more"))
                    .tooltip(ui, tr("Replace"))
                    .clicked
                {
                    self.find.replaces = !self.find.replaces;
                }
                let field = TextField::new(tr("Find"), &mut self.find.text).suffix(count.as_str()).max_length(200);
                let r = ui.add(field.width((room - 6.0 * (small + 4.0)).max(90.0)));
                if std::mem::take(&mut self.find.focus) {
                    choose_all(ui.ctx, r.id);
                }
                if r.submitted(ui) {
                    step = Some(ui.ctx.input.modifiers.shift);
                } else if r.changed {
                    step = Some(false);
                }
                let typing = r.changed;
                if let Some(back) = step {
                    self.next(back, typing);
                }
                for (icon, name, back) in [(icons::ARROW_UP, "Find previous", true), (icons::ARROW_DOWN, "Find next", false)] {
                    if ui.add(Button::icon_only(icon).clear().small()).tooltip(ui, tr(name)).clicked {
                        self.next(back, false);
                    }
                }
                for (label, name, on) in [("Aa", "Match case", &mut self.find.exact), ("“ ”", "Whole words", &mut self.find.whole)] {
                    if ui.add(Button::new(label).clear().small().selected(*on).width(small)).tooltip(ui, tr(name)).clicked {
                        *on = !*on;
                    }
                }
                close |= ui.add(Button::icon_only(icons::CLOSE).clear().small()).tooltip(ui, tr("Close")).clicked;
            });
            if self.find.replaces {
                ui.row(|ui| {
                    ui.spacing = 4.0;
                    ui.space(small);
                    let labels = [tr("Replace"), tr("All")];
                    let style = ui.ctx.theme.body();
                    let wide: f32 = labels.iter().map(|l| ui.layout_text(l, &style, None).size.x + 30.0).sum();
                    let r = ui.add(TextField::new(tr("Replace with"), &mut self.find.new).width((ui.available_width() - wide - 8.0).max(80.0)));
                    let one = r.submitted(ui) | ui.add(Button::new(labels[0]).small()).clicked;
                    let all = ui.add(Button::new(labels[1]).small()).clicked;
                    if one {
                        self.replace();
                    } else if all {
                        self.replace_all(ui);
                    }
                });
            }
        });
        if close {
            self.find.open = false;
            self.tab().view.take_focus();
        }
    }

    /// Replaces what is selected if it was found, and goes to the next one.
    fn replace(&mut self) {
        self.search();
        let tab = &mut self.tabs[self.now];
        if self.find.found.contains(&tab.buffer.selection()) {
            tab.buffer.insert(&self.find.new);
        }
        self.next(false, false);
    }

    fn replace_all(&mut self, ui: &mut Ui) {
        let what = Wanted::new(&self.find.text, self.find.exact, self.find.whole);
        let n = self.tabs[self.now].buffer.replace_all(&what, &self.find.new);
        self.tab().view.show_caret();
        ui.toast(format!("{}: {n}", tr("Replaced")));
    }

    fn dialogs(&mut self, ui: &mut Ui) {
        let (mut open, mut typed) = std::mem::take(&mut self.go);
        let lines = self.tabs[self.now].buffer.lines().len();
        ui.modal("go to line", &mut open, 300.0, |ui| {
            ui.subheading(tr("Go to line"));
            let r = ui.add(TextField::new(format!("1 – {lines}"), &mut typed).name("line").accept(|c| c.is_ascii_digit()).max_length(9));
            if r.id != ui.ctx.focus().unwrap_or(r.id.with("none")) && typed.is_empty() {
                ui.ctx.set_focus(Some(r.id));
            }
            let entered = r.submitted(ui);
            ui.row_right(|ui| {
                let cancel = ui.button(tr("Cancel")).clicked;
                let go = ui.prominent_button(tr("Go")).clicked || entered;
                if let Some(line) = typed.parse::<usize>().ok().filter(|_| go) {
                    let tab = self.tab();
                    tab.buffer.go(pos(line.clamp(1, lines) - 1, 0), false);
                    tab.view.show_caret();
                    tab.view.take_focus();
                }
                if cancel || go {
                    ui.close_popover();
                    typed.push('\0');
                }
            });
        });
        // Whoever pressed a button is done.
        self.go = if typed.ends_with('\0') { (false, String::new()) } else { (open, typed) };

        let mut open = self.details;
        ui.modal("about the text", &mut open, 380.0, |ui| {
            let tab = &mut self.tabs[self.now];
            ui.subheading(tab.name());
            if let Some(path) = &tab.path {
                ui.caption(path.as_str());
            }
            let (words, letters) = self.counted;
            for (name, value) in [("Lines", lines), ("Words", words), ("Characters", letters)] {
                ui.setting(tr(name), |ui| ui.secondary(value.to_string()));
            }
            let mut encoding = Encoding::ALL.iter().position(|e| e.0 == tab.encoding).unwrap_or(0);
            ui.setting(tr("Encoding"), |ui| {
                if ui.combo_sized(tr("Encoding"), &mut encoding, &Encoding::ALL.map(|e| e.1), 150.0) {
                    tab.encoding = Encoding::ALL[encoding].0;
                    tab.buffer.mark_unsaved();
                }
            });
            let mut end = LineEnd::ALL.iter().position(|e| e.0 == tab.end).unwrap_or(0);
            ui.setting(tr("Line ends"), |ui| {
                if ui.combo_sized(tr("Line ends"), &mut end, &["LF (Unix)", "CRLF (Windows)", "CR (Mac)"], 150.0) {
                    tab.end = LineEnd::ALL[end].0;
                    tab.buffer.mark_unsaved();
                }
            });
            if ui.row_right(|ui| ui.prominent_button(tr("Done")).clicked).inner {
                self.details = false;
            }
        });
        self.details &= open;
        self.questions(ui);
    }

    fn questions(&mut self, ui: &mut Ui) {
        let Some(asks) = self.asks.take() else { return };
        let name = |id: u64| self.place_of(id).map_or(String::new(), |i| self.tabs[i].name().to_owned());
        let (cancel, mut open) = (tr("Cancel"), true);
        let answer = match &asks {
            Ask::Close(id) => {
                let title = format!("{} {}?", tr("Do you want to save changes to"), name(*id));
                ui.alert(&mut open, &title, tr("What is not saved is lost."), &[cancel, tr("Don't save"), tr("Save")])
            }
            Ask::Letter(_, c) => {
                let text = format!("“{c}” – {}", tr("The encoding of this file does not have this letter. UTF-8 has all of them."));
                ui.alert(&mut open, tr("Save as UTF-8?"), &text, &[cancel, tr("Save as UTF-8")])
            }
            Ask::Replace(id) => {
                let title = format!("{}: {}", tr("Another program has changed the file"), name(*id));
                ui.alert(&mut open, &title, tr("Saving replaces what it wrote."), &[cancel, tr("Replace")])
            }
            Ask::Trouble(title, text) => ui.alert(&mut open, tr(title), text, &[tr("OK")]),
        };
        let Some(answer) = answer else {
            if open {
                self.asks = Some(asks);
            } else {
                self.stop_leaving();
            }
            return;
        };
        match (asks, answer) {
            (Ask::Close(id), 1) => self.close(id),
            (Ask::Close(id), 2) => {
                self.leaving.push(id);
                if let Some(i) = self.place_of(id) {
                    self.save(ui.ctx, i, false);
                }
            }
            (Ask::Letter(id, _), 1) => {
                if let Some(i) = self.place_of(id) {
                    self.tabs[i].encoding = Encoding::Utf8;
                    self.save(ui.ctx, i, true);
                }
            }
            (Ask::Replace(id), 1) => {
                if let Some(i) = self.place_of(id) {
                    self.save(ui.ctx, i, true);
                }
            }
            _ => self.stop_leaving(),
        }
        self.tab().view.take_focus();
        ui.ctx.request_repaint();
    }

    fn stop_leaving(&mut self) {
        self.leaving.clear();
        self.closing = false;
        self.tab().view.take_focus();
    }

    /// Files that the user chose.
    fn chosen(&mut self, ctx: &mut Context) {
        for path in ctx.chosen_files("open").unwrap_or_default() {
            self.open(&path.to_string_lossy());
        }
        let Some(path) = ctx.chosen_files("save") else { return };
        let i = self.naming.take().and_then(|id| self.place_of(id));
        match (i, path.first()) {
            (Some(i), Some(path)) => {
                (self.tabs[i].path, self.tabs[i].stamp) = (Some(path.to_string_lossy().into_owned()), None);
                self.save(ctx, i, true);
            }
            _ => self.stop_leaving(),
        }
        self.tab().view.take_focus();
    }

    /// What the window is called. With tabs, their names are in the header already, except where
    /// there is no room for them.
    fn title(&self, narrow: bool) -> String {
        match self.tabs.len() {
            1 => format!("{} — {}", self.tabs[0].label(), tr("Notepad")),
            _ if narrow => self.tabs[self.now].label(),
            _ => tr("Notepad").into(),
        }
    }
}

impl Program for Notepad {
    fn header(&mut self, ui: &mut Ui) {
        let caret = self.tab().buffer.caret;
        let b = &self.tabs[self.now].buffer;
        let column = b.line(caret.line)[..caret.at].chars().count() + 1;
        let place = format!("{} {}, {} {column}", tr("Ln"), caret.line + 1, tr("Col"));
        let style = ui.ctx.theme.body();
        let wide = if kit::is_narrow(ui) { 0.0 } else { ui.layout_text(&place, &style, None).size.x.max(70.0) + 40.0 };
        let icons = 3.0 * (ui.ctx.theme.control_height + 6.0);
        if self.tabs.len() > 1 {
            if kit::is_narrow(ui) {
                self.tab_menu(ui);
            } else {
                let room = (ui.available_width() - wide - icons - 12.0).max(60.0);
                self.tab_strip(ui, room);
            }
        }
        ui.row_right(|ui| {
            if wide > 0.0 && ui.add(Button::new(place).id("place").width(wide)).tooltip(ui, tr("Go to line (Ctrl+G)")).clicked {
                self.later = Some(Action::Go);
            }
            for (icon, name, action) in [(icons::PLUS, "New tab (Ctrl+N)", Action::New), (icons::SEARCH, "Find (Ctrl+F)", Action::Find)] {
                if ui.add(Button::icon_only(icon)).tooltip(ui, tr(name)).clicked {
                    self.later = Some(action);
                }
            }
            self.menu(ui);
        });
    }

    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        self.closing = self.tabs.iter().any(|t| t.buffer.is_modified());
        if self.closing {
            ctx.request_repaint();
        }
        !self.closing
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::FOCUS {
            self.compare();
        }
        if e.kind != ev::KEY_DOWN || !ctx.has_keyboard() {
            return false;
        }
        let (ctrl, shift) = (e.mods & mods::CTRL != 0, e.mods & mods::SHIFT != 0);
        let writes = !self.find.open && !self.go.0 && !self.details && !self.print.is_open() && self.asks.is_none() && ctx.wants_keyboard();
        self.later = Some(match e.code {
            key::TAB if ctrl => Action::Turn(shift),
            key::TAB if writes && e.mods & mods::ALT == 0 => Action::Tab(shift),
            c if c == key::f(3) => Action::Next(shift),
            c if c == key::f(5) => Action::Now,
            _ => return false,
        });
        true
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear();
        self.hear_spelling(ui);
        self.chosen(ui.ctx);
        if let Some(a) = Self::shortcut(ui.ctx).or(self.later.take()) {
            self.act(ui, a);
        }
        let all = ui.ctx.screen();
        if self.asks.is_none()
            && let Some(drag::Files(paths)) = drag::take(ui.ctx, all, drag::Effect::Take)
        {
            paths.iter().take(AT_ONCE).for_each(|p| self.open(p));
        }
        let title = self.title(kit::is_narrow(ui));
        ui.ctx.command(Command::SetTitle(title));

        let tab = &mut self.tabs[self.now];
        if tab.reading {
            let place = Rect::from_center_size(ui.area().center(), vec2(40.0, 40.0));
            ui.at(ui.id().with("reading"), place, |ui| _ = ui.spinner());
        } else {
            let mut again = false;
            if tab.stale {
                again = ui
                    .padded(8.0, |ui| {
                        Banner::warning(tr("Another program has changed the file")).action(tr("Read it again")).dismissible(&mut tab.stale).show(ui)
                    })
                    .inner;
            }
            (tab.view.wrap, tab.view.numbers, tab.view.mono, tab.view.size) = (self.wrap, self.numbers, self.mono, self.size);
            let found = if self.find.open { std::mem::take(&mut self.find.found) } else { Vec::new() };
            if self.spelling[usize::from(tab.is_code())] {
                tab.view.spell = self.spell.take();
            }
            let r = ui.keyed(tab.id, |ui| tab.view.show(ui, tr("Text"), &mut tab.buffer, &found)).inner;
            self.size = tab.view.size;
            if let Some(mut spell) = tab.view.spell.take() {
                spell.ask();
                self.spell = Some(spell);
            }
            if self.find.open {
                self.find.found = found;
            }
            if again {
                self.again(self.now);
            }
            if let Some(chosen) = self.text_menu(ui, r) {
                match chosen {
                    Chosen::Act(a) => self.later = Some(a),
                    chosen => self.fix(chosen),
                }
                ui.ctx.request_repaint();
            }
        }
        self.finder(ui);
        self.dialogs(ui);
        let printed = self.print.is_open();
        self.print.show(ui);
        if printed && !self.print.is_open() {
            self.tab().view.take_focus();
        }
        self.leave(ui.ctx);
    }
}

pub fn main() {
    App::new("Notepad").size(760.0, 520.0).run_program(Notepad::new(&rt::args()));
}

/// How large a file may be, for messages.
fn limit() -> String {
    files::size(file::MOST)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(names: &[&str]) -> Notepad {
        let mut n = Notepad::new(&[]);
        for name in names {
            let tab = n.add();
            tab.path = Some((*name).into());
        }
        n
    }

    #[test]
    fn an_untouched_tab_makes_room_for_a_file() {
        let mut n = with(&["/a", "/b"]);
        assert_eq!((n.tabs.len(), n.now), (2, 1));
        n.open("/a");
        assert_eq!((n.tabs.len(), n.now), (2, 0), "an open file is not opened twice");
    }

    #[test]
    fn closing_goes_to_the_tab_next_to_it() {
        let mut n = with(&["/a", "/b", "/c"]);
        n.go_to(1);
        n.close(n.tabs[1].id);
        assert_eq!(n.tab().name(), "c");
        n.close(n.tabs[1].id);
        assert_eq!(n.tab().name(), "a");
        n.close(n.tabs[0].id);
        assert!(n.tab().is_untouched());
    }

    #[test]
    fn asks_only_for_what_would_be_lost() {
        let mut n = with(&["/a", "/b"]);
        n.tab().buffer.insert("x");
        n.ask_to_close(0);
        assert!(n.asks.is_none() && n.tabs.len() == 1);
        n.ask_to_close(0);
        assert!(matches!(n.asks, Some(Ask::Close(_))) && n.tabs.len() == 1);
    }

    #[test]
    fn finding_goes_around() {
        let mut n = with(&["/a"]);
        n.tab().buffer.insert("ab ab\nab");
        n.tab().buffer.go(pos(0, 1), false);
        n.find.text = "AB".into();
        let mut seen = Vec::new();
        for back in [false, false, false, true] {
            n.next(back, false);
            seen.push(n.tab().buffer.selection().0);
        }
        assert_eq!(seen, [pos(0, 3), pos(1, 0), pos(0, 0), pos(1, 0)]);
        n.find.new = "x".into();
        n.replace();
        assert_eq!(n.tab().buffer.text("\n"), "ab ab\nx");
        assert_eq!(n.tab().buffer.selection(), (pos(0, 0), pos(0, 2)));
    }
}
