//! Files: folders, and everything that is done with what is in them.
//!
//! [`trash`] is for all programs that delete something, and [`work`] copies and moves without ever
//! writing over a file.

mod details;
mod find;
mod folder;
mod jobs;
mod look;
pub mod names;
mod show;
mod side;
pub mod trash;
mod view;
pub mod work;

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use abi::{button, ev, key, mods};
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{Key, files, handle, waker};
use rt::fs;

use details::Details;
use find::Search;
use folder::{Choice, Entry, NAME, TIME};
use jobs::Job;
use look::Looks;
use names::{is_in, name_of, parent, why};
use side::Side;
use trash::Trash;
use view::{Did, Rename, View};
use work::{Step, Work, exists};

/// Tells other windows of Files that the paths on the clipboard are to be moved, not copied. It
/// holds the same text as the clipboard, so it means nothing once something else is copied.
const CUT: &str = "/tmp/.files-cut";
/// Most files that are opened at once.
const AT_ONCE: usize = 12;
/// Most changes that can be undone.
const UNDO: usize = 100;

/// What a menu, a button or a key asks for.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    Go(String),
    Back,
    Forward,
    Up,
    Refresh,
    TypePath,
    Find,
    Open,
    OpenWith(&'static str),
    OpenTab,
    ShowFolder,
    Look,
    Cut,
    Copy,
    CopyPath,
    Paste,
    Duplicate,
    Rename,
    Trash,
    /// For good, after a question.
    Delete,
    PutBack,
    EmptyTrash,
    NewFolder,
    NewText,
    Pack,
    Space,
    Compare,
    Terminal,
    Properties,
    SelectAll,
    Invert,
    Undo,
    Redo,
    Grid(bool),
    Sort(Sort),
    Hidden,
    Preview,
    NewTab,
    CloseTab,
    Turn(bool),
    NewWindow,
}

/// A question or a message that has to be answered first.
enum Ask {
    Trouble(String, String),
    /// Whether to delete these for good. The names in the trash, or paths.
    Delete {
        paths: Vec<String>,
        trashed: bool,
    },
    Empty,
}

/// The search in a folder.
struct Finder {
    text: String,
    /// Also looks into files.
    contents: bool,
    run: Option<Search>,
    /// What was looked for last.
    of: (String, bool),
    /// When somebody typed last.
    typed: f64,
    focus: bool,
}

struct Tab {
    id: u64,
    path: String,
    back: Vec<String>,
    forward: Vec<String>,
    /// What is shown: the folder, or what was found.
    entries: Vec<Entry>,
    choice: Choice,
    view: View,
    wrong: Option<isize>,
    /// Counts how often it was read, so that an old answer is not taken for a new one.
    turn: u64,
    /// Nothing was read yet.
    fresh: bool,
    /// Paths to choose when they are there, and whether the name is to be written.
    next: Option<(Vec<String>, bool)>,
    find: Option<Finder>,
}

impl Tab {
    fn new(id: u64, path: &str) -> Self {
        Self {
            id,
            path: path.into(),
            back: Vec::new(),
            forward: Vec::new(),
            entries: Vec::new(),
            choice: Choice::default(),
            view: View::with_keyboard(),
            wrong: None,
            turn: 0,
            fresh: true,
            next: None,
            find: None,
        }
    }

    fn is_trash(&self) -> bool {
        self.path == trash::FOLDER
    }

    fn chosen(&self) -> Vec<Entry> {
        self.choice.of(&self.entries).into_iter().cloned().collect()
    }
}

struct News {
    tab: u64,
    turn: u64,
    entries: Result<Vec<Entry>, isize>,
}

struct Main {
    tabs: Vec<Tab>,
    now: usize,
    ids: u64,
    news: (Sender<News>, Receiver<News>),
    jobs: Vec<Job>,
    undo: Vec<Vec<Step>>,
    redo: Vec<Vec<Step>>,
    looks: Looks,
    details: Option<Details>,
    asks: Option<Ask>,
    /// The path is being typed. The number counts the first frames.
    typing: Option<(String, u8)>,
    /// The larger preview is open.
    large: bool,
    /// Where the menu was opened, and whether it is for files.
    menu: (Vec2, bool),
    /// Other programs that open the chosen file, looked up when the menu opens.
    others: Vec<&'static str>,
    cut: HashSet<String>,
    grid: bool,
    sort: Sort,
    hidden: bool,
    preview: bool,
    title: String,
    /// What was done, to be shown for a while.
    says: Vec<(Icon, String)>,
    later: Vec<Act>,
}

struct Files {
    side: Side,
    main: Main,
}

fn setting(name: &str, usual: i64) -> i64 {
    rt::settings::get_str(name).and_then(|v| v.parse().ok()).unwrap_or(usual)
}

fn store(name: &str, value: i64) {
    rt::settings::store(name, value);
}

/// The paths in a text, if it holds nothing else.
fn paths_in(text: &str) -> Option<Vec<String>> {
    let all: Vec<String> = text.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
    (!all.is_empty() && all.len() <= 10_000 && all.iter().all(|p| p.starts_with('/') && p != "/" && exists(p))).then_some(all)
}

impl Main {
    fn new(start: Option<&str>) -> Self {
        let sort = setting("files.sort", 0).clamp(0, 7) as usize;
        let mut m = Self {
            tabs: vec![Tab::new(0, "/home")],
            now: 0,
            ids: 0,
            news: channel(),
            jobs: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            looks: Looks::default(),
            details: None,
            asks: None,
            typing: None,
            large: false,
            menu: (Vec2::ZERO, false),
            others: Vec::new(),
            cut: HashSet::new(),
            grid: setting("files.grid", 0) != 0,
            sort: Sort { column: sort / 2, descending: sort % 2 == 1 },
            hidden: setting("files.hidden", 0) != 0,
            preview: setting("files.preview", 0) != 0,
            title: String::new(),
            says: Vec::new(),
            later: Vec::new(),
        };
        match start.map(|p| names::tidy(p, "/home")) {
            Some(path) => m.show_path(&path),
            None => m.read(0),
        }
        m
    }

    fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.now]
    }

    /// Goes to a folder, or to the folder of a file with that file chosen.
    fn show_path(&mut self, path: &str) {
        if fs::lstat(path).is_ok_and(|s| s.is_dir == 0) && !fs::stat(path).is_ok_and(|s| s.is_dir != 0) {
            self.go(parent(path));
            self.tab().next = Some((vec![path.into()], false));
            self.hear_folders(Duration::ZERO);
        } else {
            self.go(path);
        }
    }

    fn go(&mut self, path: &str) {
        let tab = self.tab();
        if tab.path != path {
            let old = std::mem::replace(&mut tab.path, path.into());
            tab.back.push(old);
            tab.forward.clear();
        }
        self.arrive();
    }

    /// Shows the folder that the tab is at by now.
    fn arrive(&mut self) {
        let now = self.now;
        let tab = self.tab();
        tab.choice.clear();
        tab.entries.clear();
        (tab.find, tab.view, tab.fresh, tab.next, tab.wrong) = (None, View::with_keyboard(), true, None, None);
        self.typing = None;
        self.read(now);
        // Most folders are there at once, without a flash of nothing.
        self.hear_folders(Duration::from_millis(30));
    }

    /// Goes one step back or forward.
    fn step(&mut self, back: bool) {
        let tab = self.tab();
        let from = if back { &mut tab.back } else { &mut tab.forward };
        let Some(path) = from.pop() else { return };
        let old = std::mem::replace(&mut tab.path, path);
        let to = if back { &mut tab.forward } else { &mut tab.back };
        to.push(old.clone());
        self.arrive();
        self.choose(vec![old], false);
    }

    /// Reads the folder of a tab in a thread.
    fn read(&mut self, i: usize) {
        let hidden = self.hidden;
        let sort = self.sort;
        let tab = &mut self.tabs[i];
        tab.turn += 1;
        let (id, turn, path, tell) = (tab.id, tab.turn, tab.path.clone(), self.news.0.clone());
        std::thread::spawn(move || {
            let entries = folder::read(&path).map(|mut all| {
                all.retain(|e| hidden || !e.is_hidden() || e.trashed.is_some());
                folder::sort(&mut all, sort);
                all
            });
            _ = tell.send(News { tab: id, turn, entries });
            waker().wake();
        });
    }

    /// Reads all folders again that are shown.
    fn refresh(&mut self) {
        (0..self.tabs.len()).for_each(|i| self.read(i));
        self.hear_folders(Duration::from_millis(30));
    }

    /// Takes what the threads have read. Waits a little for the tab that is shown.
    fn hear_folders(&mut self, wait: Duration) {
        let mut next = self.news.1.recv_timeout(wait).ok();
        while let Some(n) = next {
            next = self.news.1.try_recv().ok();
            let Some(i) = self.tabs.iter().position(|t| t.id == n.tab && t.turn == n.turn) else { continue };
            let tab = &mut self.tabs[i];
            match n.entries {
                // What was found stays on the screen while somebody looks for something.
                Ok(_) if tab.find.is_some() => tab.fresh = false,
                Ok(all) => {
                    tab.choice.keep(&all, &tab.entries);
                    (tab.entries, tab.wrong, tab.fresh) = (all, None, false);
                    Self::choose_next(tab);
                }
                Err(e) if !tab.fresh && (e == -abi::err::ENOENT || e == -abi::err::ENOTDIR) => {
                    // Somebody deleted it, or pulled the stick out.
                    let mut up = parent(&tab.path).to_owned();
                    while up != "/" && !fs::stat(&up).is_ok_and(|s| s.is_dir != 0) {
                        up = parent(&up).to_owned();
                    }
                    tab.path = if up == "/" { "/home".into() } else { up };
                    tab.fresh = true;
                    self.read(i);
                }
                Err(e) => {
                    tab.entries.clear();
                    (tab.wrong, tab.fresh) = (Some(e), false);
                }
            }
        }
    }

    /// Chooses paths once they are there.
    fn choose(&mut self, paths: Vec<String>, rename: bool) {
        let tab = self.tab();
        tab.next = Some((paths, rename));
        if !tab.fresh {
            Self::choose_next(tab);
        }
    }

    fn choose_next(tab: &mut Tab) {
        let Some((paths, rename)) = tab.next.take() else { return };
        if !tab.entries.iter().any(|e| paths.contains(&e.path)) {
            return;
        }
        tab.choice.set(&tab.entries, paths);
        tab.view.reveal = true;
        if rename && let Some(e) = tab.choice.at.and_then(|i| tab.entries.get(i)) {
            tab.view.rename = Some(Rename::new(e));
        }
    }

    fn trouble(&mut self, title: &str, text: impl Into<String>) {
        self.asks = Some(Ask::Trouble(tr(title).into(), text.into()));
    }

    fn start(&mut self, work: Work) {
        self.begin(work, None);
    }

    fn begin(&mut self, work: Work, again: Option<bool>) {
        self.ids += 1;
        self.jobs.push(Job::new(self.ids, work, again));
        // Renaming is done before anybody can see that it was work.
        self.hear_jobs(Duration::from_millis(40));
    }

    fn hear_jobs(&mut self, wait: Duration) {
        let mut changed = false;
        let mut i = 0;
        while i < self.jobs.len() {
            let Some(out) = self.jobs[i].hear(wait) else {
                i += 1;
                continue;
            };
            let job = self.jobs.remove(i);
            changed = true;
            self.says.extend(job.summary(&out));
            if !out.errors.is_empty() {
                self.trouble("Some of it did not work", jobs::errors(&out));
            }
            rt::log(&format!("files: {} done, {} failed", out.count, out.errors.len()));
            let new: Vec<String> =
                out.steps.iter().filter_map(|s| if let Step::Moved { to: p, .. } | Step::Placed(p) = s { Some(p.clone()) } else { None }).collect();
            if !new.is_empty() {
                self.tab().next = Some((new, false));
            }
            if !out.steps.is_empty() {
                self.remember(out.steps, job.again);
            }
        }
        if changed {
            self.refresh();
        }
    }

    /// Keeps the steps, so that they can be taken back.
    fn remember(&mut self, steps: Vec<Step>, again: Option<bool>) {
        match again {
            Some(true) => self.redo.push(steps),
            _ => {
                self.undo.push(steps);
                if self.undo.len() > UNDO {
                    self.undo.remove(0);
                }
                if again.is_none() {
                    self.redo.clear();
                }
            }
        }
    }

    /// Gives something another name.
    fn rename(&mut self, path: &str, name: &str) {
        let name = name.trim();
        if name == name_of(path) {
            return;
        }
        if let Some(fault) = names::fault(name) {
            return self.trouble("Cannot rename", tr(fault));
        }
        let to = fs::join(parent(path), name);
        let taken = self.tab().entries.iter().any(|e| e.path == to);
        // A disk that knows no capitals finds the file itself.
        let same = !taken && name.to_lowercase() == name_of(path).to_lowercase();
        if exists(&to) && !same {
            return self.trouble("Cannot rename", format!("{}: {name}", tr("There is already something with this name")));
        }
        let done = if same {
            let between = fs::join(parent(path), &names::free_name(".renaming", false, |n| exists(&fs::join(parent(path), n))));
            fs::rename(path, &between).and_then(|()| fs::rename(&between, &to).inspect_err(|_| _ = fs::rename(&between, path)))
        } else {
            fs::rename(path, &to)
        };
        match done {
            Ok(()) => {
                self.remember(vec![Step::Moved { from: path.into(), to: to.clone() }], None);
                self.tab().next = Some((vec![to], false));
                self.refresh();
            }
            Err(e) => self.trouble("Cannot rename", why(e)),
        }
    }

    /// Makes a folder or a text, whose name can be written at once.
    fn make(&mut self, is_dir: bool) {
        let folder = self.tab().path.clone();
        let usual = if is_dir { tr("New folder").to_owned() } else { format!("{}.txt", tr("New text")) };
        let path = fs::join(&folder, &names::free_name(&usual, is_dir, |n| exists(&fs::join(&folder, n))));
        let made = if is_dir { fs::mkdir(&path) } else { fs::write(&path, b"") };
        match made {
            Ok(()) => {
                rt::log(&format!("files: made {path}"));
                self.remember(vec![Step::Placed(path.clone())], None);
                self.tab().next = Some((vec![path], true));
                self.refresh();
            }
            Err(e) => self.trouble(if is_dir { "Cannot make a folder" } else { "Cannot make a file" }, why(e)),
        }
    }

    fn put_on_clipboard(&mut self, cut: bool) {
        let paths: Vec<String> = self.tab().chosen().into_iter().map(|e| e.path).collect();
        if paths.is_empty() {
            return;
        }
        let text = paths.join("\n");
        rt::win::clip_set(&text);
        if cut {
            _ = fs::write(CUT, text.as_bytes());
        } else {
            _ = fs::remove(CUT);
        }
        self.cut = if cut { paths.into_iter().collect() } else { HashSet::new() };
    }

    fn paste(&mut self, ui: &mut Ui, text: &str) {
        let tab = self.tab();
        if tab.is_trash() || tab.wrong.is_some() {
            return;
        }
        let to = tab.path.clone();
        let Some(from) = paths_in(text) else {
            ui.toast(tr("There are no files on the clipboard"));
            return;
        };
        if fs::read_to_string(CUT).is_ok_and(|c| c == text) {
            _ = fs::remove(CUT);
            self.cut.clear();
            self.start(Work::Move { from, to });
        } else {
            self.start(Work::Copy { from, to });
        }
    }

    /// Files were let go over a folder.
    fn drop(&mut self, ctx: &mut Context, from: Vec<String>, to: String) {
        let from: Vec<String> = from.into_iter().filter(|p| !is_in(&to, p)).collect();
        if to == trash::FOLDER {
            let from: Vec<String> = from.into_iter().filter(|p| !Trash::default().holds(p)).collect();
            if !from.is_empty() {
                self.start(Work::Trash(from));
            }
            return;
        }
        let copies = self.drops_copy(ctx, &from, &to);
        if from.is_empty() || (!copies && from.iter().all(|p| parent(p) == to)) {
            return;
        }
        self.start(if copies { Work::Copy { from, to } } else { Work::Move { from, to } });
    }

    /// To another disk files are copied, and moved within one, unless Ctrl is held.
    fn drops_copy(&self, ctx: &Context, from: &[String], to: &str) -> bool {
        ctx.input.modifiers.ctrl || from.iter().any(|p| !side::same_disk(p, to))
    }

    fn open(&mut self, all: &[Entry]) {
        let trashed = all.iter().any(|e| e.trashed.is_some());
        match all {
            [] => {}
            _ if trashed => self.large = true,
            [one] if one.is_dir => self.go(&one.path),
            all => {
                let failed: Vec<&str> = all.iter().filter(|e| !e.is_dir).take(AT_ONCE).filter(|e| !files::open(&e.path)).map(|e| e.name.as_str()).collect();
                if !failed.is_empty() {
                    self.trouble("Cannot open", failed.join("\n"));
                }
            }
        }
    }

    fn add_tab(&mut self, path: &str) {
        self.ids += 1;
        self.tabs.insert(self.now + 1, Tab::new(self.ids, path));
        self.now += 1;
        self.arrive();
    }

    fn close_tab(&mut self, i: usize) {
        self.tabs.remove(i);
        if i < self.now || self.now >= self.tabs.len() {
            self.now -= 1;
        }
        self.tab().view.focus = true;
        self.typing = None;
    }

    fn spawn(&mut self, program: &str, args: &[&str]) {
        if alovira::files::start(program, args).is_err() {
            self.trouble("Cannot start program", program);
        }
    }

    fn sort_all(&mut self) {
        let sort = self.sort;
        for tab in &mut self.tabs {
            let marked = std::mem::take(&mut tab.choice.marked);
            folder::sort(&mut tab.entries, sort);
            tab.choice.set(&tab.entries, marked);
            tab.view.reveal = true;
        }
    }

    fn act(&mut self, ui: &mut Ui, act: Act) {
        let chosen = self.tab().chosen();
        let paths = || chosen.iter().map(|e| e.path.clone()).collect::<Vec<_>>();
        let trashed: Vec<String> = chosen.iter().filter_map(|e| e.trashed.clone()).collect();
        let (path, in_trash) = (self.tab().path.clone(), self.tab().is_trash());
        let one = if let [one] = chosen.as_slice() { Some(one) } else { None };
        match act {
            Act::Go(p) => self.go(&p),
            Act::Back => self.step(true),
            Act::Forward => self.step(false),
            Act::Up if in_trash => self.go("/home"),
            Act::Up => {
                let up = parent(&path).to_owned();
                if up != path {
                    self.go(&up);
                    self.choose(vec![path], false);
                }
            }
            Act::Refresh => self.refresh(),
            Act::TypePath => self.typing = Some((path, 0)),
            Act::Find => {
                if in_trash {
                    return;
                }
                self.typing = None;
                let tab = self.tab();
                match &mut tab.find {
                    Some(f) => f.focus = true,
                    None => tab.find = Some(Finder { text: String::new(), contents: false, run: None, of: (String::new(), false), typed: 0.0, focus: true }),
                }
            }
            Act::Open => self.open(&chosen),
            Act::OpenWith(program) => chosen.iter().filter(|e| !e.is_dir).take(AT_ONCE).for_each(|e| self.spawn(program, &[&e.path])),
            Act::OpenTab => {
                for e in chosen.iter().filter(|e| e.is_dir && e.trashed.is_none()).take(AT_ONCE) {
                    self.add_tab(&e.path);
                }
            }
            Act::ShowFolder => {
                if let Some(e) = one {
                    self.go(parent(&e.path));
                    self.choose(vec![e.path.clone()], false);
                }
            }
            Act::Look => self.large = !chosen.is_empty(),
            Act::Cut if !in_trash => self.put_on_clipboard(true),
            Act::Copy => self.put_on_clipboard(false),
            Act::CopyPath => {
                let text = if chosen.is_empty() { path } else { paths().join("\n") };
                _ = fs::remove(CUT);
                rt::win::clip_set(&text);
                ui.toast(tr("Copied"));
            }
            Act::Paste => self.paste(ui, &rt::win::clip_get()),
            Act::Duplicate if !in_trash && !chosen.is_empty() => self.start(Work::Duplicate(paths())),
            Act::Rename if !in_trash => {
                let tab = self.tab();
                if let Some(e) = tab.choice.at.and_then(|i| tab.entries.get(i)).filter(|e| tab.choice.has(e)).or(one) {
                    tab.view.rename = Some(Rename::new(e));
                    tab.view.reveal = true;
                }
            }
            Act::Trash | Act::Delete if chosen.is_empty() => {}
            Act::Trash if !in_trash => self.start(Work::Trash(paths())),
            Act::Trash | Act::Delete if in_trash => self.asks = Some(Ask::Delete { paths: trashed, trashed: true }),
            Act::Delete => self.asks = Some(Ask::Delete { paths: paths(), trashed: false }),
            Act::PutBack if !trashed.is_empty() => self.start(Work::PutBack(trashed)),
            Act::EmptyTrash => self.asks = Some(Ask::Empty),
            Act::NewFolder | Act::NewText if in_trash || self.tab().wrong.is_some() || self.tab().find.is_some() => {}
            Act::NewFolder => self.make(true),
            Act::NewText => self.make(false),
            Act::Pack if !chosen.is_empty() => {
                let paths = paths();
                let args: Vec<&str> = std::iter::once("--new").chain(paths.iter().map(String::as_str)).collect();
                self.spawn("archives", &args);
            }
            Act::Space => {
                let of = one.filter(|e| e.is_dir).map_or(path, |e| e.path.clone());
                self.spawn("usage", &[&of]);
            }
            Act::Compare => {
                if let [a, b] = chosen.as_slice() {
                    self.spawn("compare", &[&a.path, &b.path]);
                }
            }
            Act::Terminal => {
                let of = one.filter(|e| e.is_dir).map_or(path, |e| e.path.clone());
                self.spawn("terminal", &[&of]);
            }
            Act::Properties => {
                let of = if chosen.is_empty() {
                    let s = fs::stat(&path).unwrap_or_default();
                    vec![Entry { name: side::title(&path).into(), path, is_dir: true, time: s.mtime, ..Entry::default() }]
                } else {
                    chosen
                };
                self.details = Some(Details::new(of));
            }
            Act::SelectAll | Act::Invert => {
                let tab = self.tab();
                if act == Act::SelectAll { tab.choice.everything(&tab.entries) } else { tab.choice.invert(&tab.entries) }
            }
            Act::Undo | Act::Redo => {
                let back = act == Act::Undo;
                match if back { self.undo.pop() } else { self.redo.pop() } {
                    Some(steps) => self.begin(Work::Undo(steps), Some(back)),
                    None => ui.toast(tr(if back { "Nothing to undo" } else { "Nothing to redo" })),
                }
            }
            Act::Grid(on) => {
                self.grid = on;
                self.tab().view.reveal = true;
                store("files.grid", i64::from(on));
            }
            Act::Sort(sort) => {
                self.sort = sort;
                self.sort_all();
                store("files.sort", (sort.column * 2 + usize::from(sort.descending)) as i64);
            }
            Act::Hidden => {
                self.hidden = !self.hidden;
                store("files.hidden", i64::from(self.hidden));
                self.refresh();
            }
            Act::Preview => {
                self.preview = !self.preview;
                store("files.preview", i64::from(self.preview));
            }
            Act::NewTab => self.add_tab(&path),
            Act::CloseTab if self.tabs.len() > 1 => self.close_tab(self.now),
            Act::CloseTab => ui.ctx.command(Command::Close),
            Act::Turn(back) => {
                let n = self.tabs.len();
                self.now = (self.now + if back { n - 1 } else { 1 }) % n;
                self.tab().view.focus = true;
                self.typing = None;
            }
            Act::NewWindow => self.spawn("files", &[&path]),
            _ => {}
        }
        ui.ctx.request_repaint();
    }

    /// Whether a dialog or a menu gets the keys first.
    fn is_busy(&self, ctx: &Context) -> bool {
        self.asks.is_some() || self.details.is_some() || self.large || ctx.is_open(Self::menu_id()) || self.jobs.iter().any(|j| j.asks.is_some())
    }

    fn menu_id() -> Id {
        Id::new("files menu")
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() || self.is_busy(ui.ctx) {
            return;
        }
        let m = ui.ctx.input.modifiers;
        // A field that is written in keeps its own keys.
        let view = self.tab().view.id;
        let writes = self.tab().view.rename.is_some() || ui.ctx.focus().is_some_and(|f| Some(f) != view);
        if m.command && !m.alt {
            let anywhere = [('f', Act::Find), ('l', Act::TypePath), ('t', Act::NewTab), ('w', Act::CloseTab), ('h', Act::Hidden)];
            let listed = [
                ('a', Act::SelectAll),
                ('c', if m.shift { Act::CopyPath } else { Act::Copy }),
                ('x', Act::Cut),
                ('d', Act::Duplicate),
                ('z', if m.shift { Act::Redo } else { Act::Undo }),
                ('y', Act::Redo),
                ('n', if m.shift { Act::NewFolder } else { Act::NewWindow }),
                ('i', Act::Invert),
                ('1', Act::Grid(false)),
                ('2', Act::Grid(true)),
            ];
            let own = if writes { &[][..] } else { &listed[..] };
            for (c, act) in anywhere.iter().chain(own) {
                if ui.ctx.input.take_shortcut(*c) {
                    self.later.push(act.clone());
                }
            }
        }
        if writes {
            return;
        }
        if let Some(text) = ui.ctx.input.paste.take() {
            self.paste(ui, &text);
        }
        if m.alt {
            for (k, act) in [(Key::Left, Act::Back), (Key::Right, Act::Forward), (Key::Up, Act::Up), (Key::Enter, Act::Properties)] {
                if ui.ctx.input.take_key(k) {
                    self.later.push(act);
                }
            }
        }
        if ui.ctx.input.take_key(Key::Backspace) {
            self.later.push(Act::Up);
        }
        if ui.ctx.input.take_key(Key::Delete) {
            self.later.push(if m.shift { Act::Delete } else { Act::Trash });
        }
    }

    /// Starts to look for something as soon as nobody types any more.
    fn search(&mut self, ctx: &mut Context) {
        const PAUSE: f64 = 0.25;
        let (hidden, sort, now) = (self.hidden, self.sort, ctx.time());
        let i = self.now;
        let tab = &mut self.tabs[i];
        let Some(f) = &mut tab.find else { return };
        let of = (f.text.trim().to_owned(), f.contents);
        if of != f.of {
            if now - f.typed < PAUSE {
                ctx.request_repaint_after(Duration::from_secs_f64(PAUSE - (now - f.typed)));
                return;
            }
            f.run = (!of.0.is_empty()).then(|| Search::new(&tab.path, &of.0, of.1, hidden));
            f.of = of;
            tab.entries.clear();
            tab.choice.clear();
            tab.wrong = None;
            if f.run.is_none() {
                self.stop_search(false);
            }
            return;
        }
        if let Some(run) = &mut f.run
            && run.take(&mut tab.entries)
            && !run.runs
        {
            let marked = std::mem::take(&mut tab.choice.marked);
            folder::sort(&mut tab.entries, sort);
            tab.choice.set(&tab.entries, marked);
        }
    }

    /// Shows the folder again. `closes` also takes the field away.
    fn stop_search(&mut self, closes: bool) {
        let now = self.now;
        let tab = self.tab();
        let kept = if closes { None } else { tab.find.take() };
        tab.find = None;
        tab.choice.clear();
        tab.view.focus = closes;
        self.read(now);
        self.hear_folders(Duration::from_millis(30));
        self.tab().find = kept;
    }

    fn did(&mut self, ui: &mut Ui, did: Did) {
        let entry = |m: &Self, i: usize| m.tabs[m.now].entries.get(i).cloned();
        match did {
            Did::Open(i) => {
                let all = self.tab().chosen();
                let Some(e) = entry(self, i) else { return };
                if all.len() > 1 && !e.is_dir && all.contains(&e) { self.open(&all) } else { self.open(&[e]) }
            }
            Did::OpenTab(i) => {
                if let Some(e) = entry(self, i).filter(|e| e.is_dir && e.trashed.is_none()) {
                    self.add_tab(&e.path);
                }
            }
            Did::Menu(at, on_files) => {
                self.menu = (at, on_files);
                self.others = if on_files { show::others_for(&self.tab().chosen()) } else { Vec::new() };
                ui.ctx.set_open(Self::menu_id(), true);
            }
            Did::Drop(paths, onto) => {
                let to = onto.and_then(|i| entry(self, i)).map(|e| e.path);
                if to.is_none() && self.tab().find.is_some() {
                    return;
                }
                let to = to.unwrap_or_else(|| self.tab().path.clone());
                self.drop(ui.ctx, paths, to);
            }
            Did::Renamed(path, name) => self.rename(&path, &name),
            Did::Sort(sort) => self.act(ui, Act::Sort(sort)),
            Did::Look => self.act(ui, Act::Look),
        }
        ui.ctx.request_repaint();
    }

    fn system(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        match e.kind {
            ev::FOCUS | ev::SETTINGS_CHANGED | ev::APPS_CHANGED => {
                if !self.tabs.iter().any(|t| t.view.rename.is_some()) {
                    self.refresh();
                }
            }
            ev::MOUSE_DOWN if e.code == button::MIDDLE => self.tab().view.middle = true,
            ev::KEY_DOWN if ctx.has_keyboard() && !self.is_busy(ctx) => {
                let writes = self.tab().view.rename.is_some();
                self.later.push(match e.code {
                    key::TAB if e.mods & mods::CTRL != 0 => Act::Turn(e.mods & mods::SHIFT != 0),
                    c if c == key::f(2) && !writes => Act::Rename,
                    c if c == key::f(5) && !writes => Act::Refresh,
                    _ => return false,
                });
                return true;
            }
            _ => {}
        }
        false
    }
}

impl Program for Files {
    fn header(&mut self, ui: &mut Ui) {
        if let Some(path) = self.side.menu(ui) {
            self.main.later.push(Act::Go(path));
        }
        self.main.header(ui);
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if matches!(e.kind, ev::FOCUS | ev::SETTINGS_CHANGED | ev::APPS_CHANGED) {
            self.side.look();
        }
        self.main.system(ctx, e)
    }

    fn ui(&mut self, ui: &mut Ui) {
        let m = &mut self.main;
        self.side.hear();
        m.looks.hear(ui.ctx);
        m.hear_folders(Duration::ZERO);
        m.hear_jobs(Duration::ZERO);
        m.search(ui.ctx);
        m.keys(ui);
        for act in std::mem::take(&mut m.later) {
            m.act(ui, act);
        }
        for (icon, text) in std::mem::take(&mut m.says) {
            ui.toast_with(icon, text);
        }
        let title = format!("{} — {}", side::title(&m.tab().path), tr("Files"));
        if title != m.title {
            rt::win::set_title(handle(ui.ctx), &title);
            m.title = title;
        }

        let path = m.tab().path.clone();
        let (mut go, mut drop) = (None, None);
        alovira::kit::beside(ui, |ui| (go, drop) = self.side.show(ui, &path), 0.0, |_| {}, |ui| m.content(ui));
        if let Some(path) = go {
            m.act(ui, Act::Go(path));
        }
        if let Some((from, to)) = drop {
            m.drop(ui.ctx, from, to);
        }
        m.menu(ui);
        m.dialogs(ui);
        let copies = ui.ctx.dragged::<view::Carried>().cloned().is_some_and(|c| m.drops_copy(ui.ctx, &c.0, &path));
        view::ghost(ui, copies);
    }
}

/// The ways to sort, as menus show them.
const SORTS: [(&str, usize); 4] = [("Name", NAME), ("Changed", TIME), ("Size", folder::SIZE), ("Kind", folder::KIND)];

pub fn main() {
    let args = rt::args();
    let start = args.first().filter(|a| !a.is_empty()).map(String::as_str);
    App::new("Files").size(920.0, 580.0).run_program(Files { side: Side::new(), main: Main::new(start) });
}
