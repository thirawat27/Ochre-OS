//! JSON Viewer: shows JSON as rows that open and close or as text, tells where a mistake is, finds
//! names and values, tells the way to a value, and writes the text anew: easy to read, short, or
//! with its names in order.
//!
//! `json FILE` opens a file. `json --check FILE…` tells whether files are right, and
//! `json --format FILE` prints one so that it is easy to read.

pub mod parse;
mod shape;
mod tree;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime};

use abi::{ev, key, mods};
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{FileDialog, files, icons, kit, waker};
use notepad::buffer::{Buffer, Pos, Wanted, pos};
use notepad::format::{Encoding, LineEnd, read as decode, write as encode};
use notepad::parts::{more, tool};
use notepad::view::View;

use parse::{Doc, Fault};
use shape::Shape;
use tree::Tree;

/// Larger files would fill the memory.
const MOST: u64 = 64 << 20;
/// Longer texts are read in the background, and only when the user stops typing.
const QUICK: usize = 256 << 10;
/// Seconds without a change after which a long text is read.
const PAUSE: f64 = 0.4;
/// Seconds without a change after which a mistake is told. Half a word is none yet.
const PATIENCE: f64 = 0.8;
/// Most places that are found at once.
const MOST_FOUND: usize = 10_000;
/// The clipboard gives no more bytes than this.
const MOST_PASTED: usize = 64 << 10;
/// Ways to move lines in.
const INDENTS: [(&str, &str); 3] = [("2 spaces", "  "), ("4 spaces", "    "), ("Tabs", "\t")];

fn log(s: &str) {
    rt::log(&format!("json: {s}"));
}

/// What was done in the background.
enum News {
    File(String, Result<File, String>),
    /// For the text with this version.
    Read(u64, Result<Doc, Fault>),
    Written(u64, String),
    Found(Search, Vec<usize>),
}

struct File {
    buffer: Buffer,
    encoding: Encoding,
    end: LineEnd,
    stamp: Option<Stamp>,
}

/// Tells whether a file was written again.
#[derive(Clone, Copy, PartialEq)]
struct Stamp(u64, Option<SystemTime>);

fn stamp(path: &str) -> Option<Stamp> {
    std::fs::metadata(path).ok().map(|m| Stamp(m.len(), m.modified().ok()))
}

fn load(path: &str) -> Result<File, String> {
    let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if m.is_dir() {
        return Err(tr("This is a folder.").into());
    }
    if m.len() > MOST {
        return Err(format!("{} {}.", tr("The file is larger than"), files::size(MOST)));
    }
    let stamp = stamp(path);
    let (text, encoding, end) = decode(&std::fs::read(path).map_err(|e| e.to_string())?);
    Ok(File { buffer: Buffer::new(&text), encoding, end, stamp })
}

/// What waits until the changes are saved or given up.
enum Then {
    Nothing,
    Close,
    Choose,
    /// Shows this text instead.
    Show(String),
}

enum Ask {
    /// Whether to save first.
    Lose(Then),
    /// The file is no longer the one that was read.
    Replace(Then),
    /// Something that failed, and why.
    Trouble(&'static str, String),
}

/// What was looked for, in which version of the text, and whether among the values.
#[derive(Clone, Default, PartialEq)]
struct Search {
    words: Wanted,
    version: u64,
    tree: bool,
}

#[derive(Default)]
struct Find {
    open: bool,
    text: String,
    /// The field gets the keyboard.
    focus: bool,
    field: Option<Id>,
    of: Search,
    /// All that was found for it is there.
    ready: bool,
    in_text: Vec<(Pos, Pos)>,
    in_tree: Vec<usize>,
    /// Goes to the next one, or to the one before, as soon as they are found.
    step: Option<Step>,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Next,
    Back,
    /// The user still types, so the one that is chosen may stay.
    Closest,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Open,
    Save,
    SaveAs,
    Paste,
    CopyAll,
    Show(usize),
    Find,
    Next(bool),
    Format,
    Minify,
    Sort,
    Indent(usize),
    Wrap,
    OpenAll(bool),
    /// For the value that is chosen.
    CopyValue,
    CopyPath,
    CopyJson,
    InText,
    Whole,
    Inside(bool),
    /// In the text.
    Undo,
    Redo,
    Cut,
    Copy,
    PasteHere,
    SelectAll,
    InTree,
}

struct Viewer {
    buffer: Buffer,
    view: View,
    path: Option<String>,
    encoding: Encoding,
    end: LineEnd,
    stamp: Option<Stamp>,
    /// The file that is being read.
    reading: Option<String>,
    /// The version of the text that was given to be read, and when the last change was.
    given: u64,
    changed: f64,
    /// The values of the last text that was right.
    tree: Option<Tree>,
    /// Why the text of the last version is wrong.
    fault: Option<Fault>,
    /// The version that `tree` or `fault` is for.
    read: u64,
    /// 0 for the rows, 1 for the text.
    page: usize,
    find: Find,
    indent: usize,
    ask: Option<Ask>,
    /// What waits for a name.
    naming: Option<Then>,
    /// All of a value is shown.
    whole: Option<String>,
    news: (Sender<News>, Receiver<News>),
    later: Option<Action>,
    /// Height of the message about a mistake below the text.
    message: f32,
}

/// The place in the lines for one in the text that they make.
fn place_of(b: &Buffer, at: usize) -> Pos {
    let mut left = at;
    for (i, l) in b.lines().iter().enumerate() {
        if left <= l.len() {
            return b.fit(pos(i, left));
        }
        left -= l.len() + 1;
    }
    b.end()
}

fn byte_of(b: &Buffer, p: Pos) -> usize {
    b.lines()[..p.line].iter().map(|l| l.len() + 1).sum::<usize>() + p.at
}

/// Line and column as one counts them.
fn line_and_column(b: &Buffer, at: usize) -> (usize, usize) {
    let p = place_of(b, at);
    (p.line + 1, b.line(p.line)[..p.at].chars().count() + 1)
}

impl Viewer {
    fn new(path: Option<&String>) -> Self {
        let buffer = Buffer::default();
        let mut view = View::default();
        (view.numbers, view.mono) = (true, true);
        let version = buffer.version();
        let mut v = Self {
            buffer,
            view,
            path: None,
            encoding: Encoding::Utf8,
            end: LineEnd::Unix,
            stamp: None,
            reading: None,
            given: version,
            changed: 0.0,
            tree: None,
            fault: None,
            read: version,
            page: 0,
            find: Find::default(),
            indent: rt::settings::get_str("json.indent").and_then(|v| v.parse().ok()).unwrap_or(0).min(INDENTS.len() - 1),
            ask: None,
            naming: None,
            whole: None,
            news: channel(),
            later: None,
            message: 0.0,
        };
        if let Some(p) = path {
            v.open(p);
        }
        v
    }

    fn name(&self) -> &str {
        self.path.as_deref().map_or(tr("Untitled"), |p| p.rsplit('/').next().unwrap_or(p))
    }

    /// Does something that may take long, in the background if it is `large`.
    fn work(&self, large: bool, job: impl FnOnce() -> News + Send + 'static) {
        let tell = self.news.0.clone();
        if large {
            std::thread::spawn(move || {
                _ = tell.send(job());
                waker().wake();
            });
        } else {
            _ = tell.send(job());
        }
    }

    fn open(&mut self, path: &str) {
        let path = path.to_owned();
        self.reading = Some(path.clone());
        let large = std::fs::metadata(&path).is_ok_and(|m| m.len() > QUICK as u64);
        self.work(large, move || {
            let file = load(&path);
            News::File(path, file)
        });
    }

    /// Shows another text.
    fn take(&mut self, path: Option<String>, f: File) {
        (self.buffer, self.encoding, self.end, self.stamp, self.path) = (f.buffer, f.encoding, f.end, f.stamp, path);
        (self.tree, self.fault, self.find, self.whole) = (None, None, Find::default(), None);
        self.view.rewind();
        self.give();
    }

    fn is_large(&self) -> bool {
        self.buffer.lines().iter().map(|l| l.len() + 1).sum::<usize>() > QUICK
    }

    /// Has the text read.
    fn give(&mut self) {
        self.given = self.buffer.version();
        let version = self.given;
        if self.buffer.lines().iter().all(|l| l.trim().is_empty()) {
            (self.tree, self.fault, self.read) = (None, None, version);
            return;
        }
        let text = self.buffer.text("\n");
        self.work(text.len() > QUICK, move || News::Read(version, Doc::read(text)));
    }

    /// Has the text read after a change.
    fn keep_up(&mut self, ctx: &mut Context) {
        if self.given == self.buffer.version() {
            return;
        }
        let left = self.changed + PAUSE - ctx.time();
        if left > 0.0 && self.is_large() {
            ctx.request_repaint_after(Duration::from_secs_f64(left));
        } else {
            self.give();
        }
    }

    fn hear(&mut self) {
        while let Ok(news) = self.news.1.try_recv() {
            match news {
                News::File(path, file) if self.reading.as_ref() == Some(&path) => {
                    self.reading = None;
                    match file {
                        Ok(f) => self.take(Some(path), f),
                        Err(e) => {
                            log(&format!("cannot open {path}: {e}"));
                            self.ask = Some(Ask::Trouble("Cannot open file", format!("{path}\n{e}")));
                        }
                    }
                }
                News::Read(version, doc) if version == self.given => {
                    let first = self.tree.is_none() && self.fault.is_none();
                    self.read = version;
                    match doc {
                        Ok(doc) => {
                            if first {
                                log(&format!("{}: {} values", self.name(), doc.len()));
                            }
                            self.fault = None;
                            match &mut self.tree {
                                Some(t) => t.renew(doc),
                                None => self.tree = Some(Tree::new(doc)),
                            }
                        }
                        Err(f) => {
                            if first {
                                let (line, column) = line_and_column(&self.buffer, f.at);
                                log(&format!("{}:{line}:{column}: {}", self.name(), f.what));
                            }
                            self.fault = Some(f);
                        }
                    }
                }
                News::Written(version, text) if version == self.buffer.version() => {
                    self.buffer.select_all();
                    self.buffer.insert(&text);
                    self.buffer.go(Pos::default(), false);
                    self.view.rewind();
                }
                News::Found(of, found) if of == self.find.of => {
                    (self.find.in_tree, self.find.ready) = (found, true);
                }
                // Something else has been asked for since.
                _ => {}
            }
        }
    }

    /// The values, when they are those of the text as it is now.
    fn doc(&self) -> Option<Arc<Doc>> {
        let now = self.fault.is_none() && self.read == self.buffer.version();
        self.tree.as_ref().filter(|_| now).map(|t| t.doc.clone())
    }

    fn write(&mut self, ui: &mut Ui, shape: Shape) {
        let Some(doc) = self.doc() else {
            if self.fault.is_some() {
                ui.toast(tr("The mistake in the text has to be corrected first"));
            }
            return;
        };
        let version = self.buffer.version();
        self.work(self.is_large(), move || News::Written(version, shape::write(&doc, 0, shape)));
    }

    fn save(&mut self, ctx: &mut Context, sure: bool, then: Then) {
        let Some(path) = self.path.clone() else { return self.save_as(ctx, then) };
        if !sure && self.stamp.is_some() && stamp(&path).is_some_and(|s| Some(s) != self.stamp) {
            self.ask = Some(Ask::Replace(then));
            return;
        }
        let text = self.buffer.text("\n");
        // A letter that the encoding lacks is no reason to lose it: JSON is meant to be UTF-8.
        let bytes = encode(&text, self.encoding, self.end).or_else(|_| {
            self.encoding = Encoding::Utf8;
            encode(&text, self.encoding, self.end)
        });
        match std::fs::write(&path, bytes.unwrap_or_else(|_| text.into_bytes())) {
            Ok(()) => {
                self.stamp = stamp(&path);
                self.buffer.mark_saved();
                log(&format!("saved {path}"));
                self.go_on(ctx, then);
            }
            Err(e) => self.ask = Some(Ask::Trouble("Cannot save file", format!("{path}\n{e}"))),
        }
    }

    fn save_as(&mut self, ctx: &mut Context, then: Then) {
        let folder = self.path.as_deref().and_then(|p| p.rsplit_once('/')).map_or("/home/Documents", |p| p.0);
        let name = if self.path.is_some() { self.name() } else { "Untitled.json" };
        ctx.choose_files(FileDialog::save("save").title(tr("Save as…")).starts_in(folder).file_name(name).kind("JSON", &["json"]));
        self.naming = Some(then);
    }

    /// Does something that takes the text away, but asks first when changes would be lost.
    fn leave_for(&mut self, ctx: &mut Context, then: Then) {
        if self.buffer.is_modified() && !self.buffer.is_empty() {
            self.ask = Some(Ask::Lose(then));
        } else {
            self.go_on(ctx, then);
        }
    }

    fn go_on(&mut self, ctx: &mut Context, then: Then) {
        match then {
            Then::Nothing => {}
            Then::Close => {
                self.buffer.mark_saved();
                ctx.command(Command::Close);
            }
            Then::Choose => {
                let folder = self.path.as_deref().and_then(|p| p.rsplit_once('/')).map_or("/home/Documents", |p| p.0);
                ctx.choose_files(FileDialog::open("open").title(tr("Open")).starts_in(folder).kind("JSON", &["json", "geojson", "webmanifest", "txt"]));
            }
            Then::Show(text) => {
                let mut buffer = Buffer::default();
                buffer.insert(&text);
                self.take(None, File { buffer, encoding: Encoding::Utf8, end: LineEnd::Unix, stamp: None });
            }
        }
    }

    /// Shows a place in the text.
    fn go_to(&mut self, from: usize, to: usize) {
        let (from, to) = (place_of(&self.buffer, from), place_of(&self.buffer, to));
        // The caret comes to the start, so that this is what comes into view.
        self.buffer.select(to, from);
        self.page = 1;
        self.view.show_caret();
        self.view.take_focus();
    }

    fn copy(ui: &mut Ui, text: String) {
        ui.ctx.command(Command::Copy(text));
        ui.toast(tr("Copied to the clipboard"));
    }

    fn act(&mut self, ui: &mut Ui, action: Action) {
        let indent = INDENTS[self.indent].1;
        let chosen = self.tree.as_ref().and_then(|t| Some((t.doc.clone(), t.chosen?)));
        match action {
            Action::Open => self.leave_for(ui.ctx, Then::Choose),
            Action::Save => self.save(ui.ctx, false, Then::Nothing),
            Action::SaveAs => self.save_as(ui.ctx, Then::Nothing),
            Action::Paste => {
                let text = rt::win::clip_get();
                if text.trim().is_empty() {
                    ui.toast(tr("There is no text on the clipboard"));
                } else {
                    if text.len() >= MOST_PASTED {
                        ui.toast(tr("The text was too long for the clipboard, so its end is missing. Open it as a file."));
                    }
                    self.leave_for(ui.ctx, Then::Show(text));
                }
            }
            Action::CopyAll => Self::copy(ui, self.buffer.text("\n")),
            Action::Show(page) => {
                self.page = page;
                if page == 1 {
                    self.view.take_focus();
                }
            }
            Action::Find => {
                let chosen = self.buffer.selected();
                if self.page == 1 && !chosen.is_empty() && !chosen.contains('\n') && chosen.len() < 200 {
                    self.find.text = chosen;
                }
                (self.find.open, self.find.focus) = (true, true);
            }
            Action::Next(back) if self.find.open && !self.find.text.is_empty() => self.find.step = Some(if back { Step::Back } else { Step::Next }),
            Action::Next(_) => (self.find.open, self.find.focus) = (true, true),
            Action::Format => self.write(ui, Shape { indent: Some(indent), sorted: false }),
            Action::Minify => self.write(ui, Shape { indent: None, sorted: false }),
            Action::Sort => self.write(ui, Shape { indent: Some(indent), sorted: true }),
            Action::Indent(i) => {
                self.indent = i;
                rt::settings::store("json.indent", i as i64);
                self.write(ui, Shape { indent: Some(INDENTS[i].1), sorted: false });
            }
            Action::Wrap => self.view.wrap = !self.view.wrap,
            Action::OpenAll(open) => {
                if let Some(t) = &mut self.tree {
                    t.turn_all(0, open);
                }
            }
            Action::Undo => _ = self.buffer.undo(),
            Action::Redo => _ = self.buffer.redo(),
            Action::Cut => self.view.cut(ui, &mut self.buffer),
            Action::Copy => self.view.copy(ui, &self.buffer),
            Action::PasteHere => {
                self.view.wants_paste = true;
                ui.ctx.command(Command::Paste);
            }
            Action::SelectAll => self.buffer.select_all(),
            Action::InTree => {
                let at = byte_of(&self.buffer, self.buffer.caret);
                if let (Some(doc), Some(t)) = (self.doc(), &mut self.tree) {
                    t.choose(doc.at(at));
                    self.page = 0;
                }
            }
            Action::CopyValue | Action::CopyPath | Action::CopyJson | Action::InText | Action::Whole | Action::Inside(_) => {
                let Some((doc, i)) = chosen else { return };
                match action {
                    Action::CopyValue if !doc.node(i).kind.holds_others() => Self::copy(ui, doc.value(i).into_owned()),
                    Action::CopyValue | Action::CopyJson => Self::copy(ui, shape::write(&doc, i, Shape { indent: Some(indent), sorted: false })),
                    Action::CopyPath => Self::copy(ui, doc.path(i)),
                    Action::InText => {
                        let place = doc.place(i);
                        self.go_to(place.start, place.end);
                    }
                    Action::Whole => self.whole = Some(doc.value(i).into_owned()),
                    Action::Inside(open) => {
                        if let Some(t) = &mut self.tree {
                            t.turn_all(i, open);
                        }
                    }
                    _ => {}
                }
            }
        }
        if matches!(action, Action::Undo | Action::Redo | Action::Cut | Action::Copy | Action::PasteHere | Action::SelectAll) {
            self.view.take_focus();
        }
    }

    // ---- finding ----

    /// Finds everything again if the words or the text are new.
    fn search(&mut self) {
        let of = Search { words: Wanted::new(&self.find.text, false, false), version: self.read, tree: self.page == 0 };
        let of = Search { version: if of.tree { of.version } else { self.buffer.version() }, ..of };
        if self.find.of == of {
            return;
        }
        (self.find.of, self.find.ready) = (of.clone(), !of.tree);
        if !of.tree {
            self.find.in_text = self.buffer.find_all(&of.words, MOST_FOUND);
            return;
        }
        let Some(doc) = self.tree.as_ref().map(|t| t.doc.clone()) else { return self.find.in_tree.clear() };
        self.work(doc.len() > 20_000, move || {
            let found = doc.find(&of.words, MOST_FOUND);
            News::Found(of, found)
        });
    }

    /// Goes to another place that was found, and around the ends.
    fn step(&mut self, step: Step) {
        if self.page == 1 {
            let ((from, to), found) = (self.buffer.selection(), &self.find.in_text);
            let next = match step {
                Step::Back => found.iter().rev().find(|f| f.1 <= from).or(found.last()),
                Step::Closest => found.iter().find(|f| f.0 >= from).or(found.first()),
                Step::Next => found.iter().find(|f| f.0 >= to && *f != &(from, to)).or(found.first()),
            };
            if let Some((from, to)) = next.copied() {
                self.buffer.select(from, to);
                self.view.show_caret();
            }
            return;
        }
        let (Some(t), found) = (&mut self.tree, &self.find.in_tree) else { return };
        let next = match (step, t.chosen) {
            (_, None) => found.first(),
            (Step::Back, Some(c)) => found.iter().rev().find(|f| **f < c).or(found.last()),
            (Step::Closest, Some(c)) => found.iter().find(|f| **f >= c).or(found.first()),
            (Step::Next, Some(c)) => found.iter().find(|f| **f > c).or(found.first()),
        };
        if let Some(i) = next {
            t.choose(*i);
        }
    }

    /// The panel with what to find, in the upper right corner.
    fn finder(&mut self, ui: &mut Ui) {
        if !self.find.open {
            return;
        }
        self.search();
        self.hear();
        if self.find.ready
            && let Some(step) = self.find.step.take()
        {
            self.step(step);
        }
        let (n, at) = if self.page == 1 {
            let chosen = self.buffer.selection();
            (self.find.in_text.len(), self.find.in_text.iter().position(|f| *f == chosen))
        } else {
            let chosen = self.tree.as_ref().and_then(|t| t.chosen);
            (self.find.in_tree.len(), chosen.and_then(|c| self.find.in_tree.binary_search(&c).ok()))
        };
        let many = if n == MOST_FOUND { "+" } else { "" };
        let count = match (n, at) {
            _ if self.find.text.is_empty() => String::new(),
            (0, _) => tr("None").into(),
            (n, None) => format!("{n}{many}"),
            (n, Some(i)) => format!("{}/{n}{many}", i + 1),
        };
        let area = ui.area();
        let width = 360.0_f32.min(area.width() - 16.0);
        let place = rect(area.max.x - width - 8.0, area.min.y + 8.0, width, 16.0 + ui.ctx.theme.control_height);
        let (mut close, mut step) = (false, None);
        Panel::new("find", place).corners(Corners::Smooth(14.0)).padding(8.0).show(ui, |ui| {
            close = ui.ctx.take_escape();
            ui.row(|ui| {
                ui.spacing = 4.0;
                let buttons = 3.0 * (0.86 * ui.ctx.theme.control_height + 4.0);
                let hint = if self.page == 1 { tr("Find") } else { tr("Name or value") };
                let field = TextField::new(hint, &mut self.find.text).name("words").suffix(count.as_str()).max_length(200);
                let r = ui.add(field.width(ui.available_width() - buttons));
                self.find.field = Some(r.id);
                if std::mem::take(&mut self.find.focus) {
                    ui.ctx.set_focus(Some(r.id));
                }
                if r.submitted(ui) {
                    step = Some(if ui.ctx.input.modifiers.shift { Step::Back } else { Step::Next });
                } else if r.changed {
                    step = Some(Step::Closest);
                }
                for (icon, name, way) in [(icons::ARROW_UP, "Find previous", Step::Back), (icons::ARROW_DOWN, "Find next", Step::Next)] {
                    if ui.enabled(n > 0, |ui| ui.add(Button::icon_only(icon).clear().small()).tooltip(ui, tr(name)).clicked) {
                        step = Some(way);
                    }
                }
                close |= ui.add(Button::icon_only(icons::CLOSE).clear().small()).tooltip(ui, tr("Close")).clicked;
            });
        });
        if step.is_some() {
            self.find.step = step;
            ui.ctx.request_repaint();
        }
        if close {
            (self.find.open, self.find.field) = (false, None);
            ui.ctx.set_focus(None);
            if self.page == 1 {
                self.view.take_focus();
            }
        }
    }

    // ---- what is shown ----

    fn menu(&mut self, ui: &mut Ui) {
        let (empty, wrap, indent, rows) = (self.buffer.is_empty(), self.view.wrap, self.indent, self.page == 0);
        let mut chosen = None;
        more(ui, tr("More"), 260.0, |ui| {
            let mut item = |ui: &mut Ui, on: bool, name: &str, icon: Icon, keys: &str, action: Action| {
                if ui.enabled(on, |ui| ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked) {
                    chosen = Some(action);
                }
            };
            item(ui, true, "Open…", icons::FOLDER_OPEN, "Ctrl+O", Action::Open);
            item(ui, true, "Show what is on the clipboard", icons::PASTE, "", Action::Paste);
            item(ui, !empty, "Save", icons::SAVE, "Ctrl+S", Action::Save);
            item(ui, !empty, "Save as…", icons::DOWNLOAD, "Ctrl+Shift+S", Action::SaveAs);
            item(ui, !empty, "Copy everything", icons::COPY, "", Action::CopyAll);
            ui.separator();
            item(ui, !empty, "Make it easy to read", icons::INDENT_MORE, "Ctrl+Shift+F", Action::Format);
            item(ui, !empty, "Make it short", icons::COLLAPSE, "Ctrl+Shift+M", Action::Minify);
            item(ui, !empty, "Put names in order", icons::SORT, "", Action::Sort);
            for (i, (name, _)) in INDENTS.iter().enumerate() {
                if ui.add(MenuItem::new(format!("{}: {}", tr("Move lines in by"), tr(name))).checked(i == indent)).clicked {
                    chosen = Some(Action::Indent(i));
                }
            }
            ui.separator();
            if rows {
                let mut item = |ui: &mut Ui, name: &str, icon: Icon, open: bool| {
                    if ui.enabled(!empty, |ui| ui.add(MenuItem::new(tr(name)).icon(icon)).clicked) {
                        chosen = Some(Action::OpenAll(open));
                    }
                };
                item(ui, "Open all rows", icons::CHEVRONS_DOWN, true);
                item(ui, "Close all rows", icons::CHEVRONS_UP, false);
            } else if ui.add(MenuItem::new(tr("Word wrap")).checked(wrap)).clicked {
                chosen = Some(Action::Wrap);
            }
        });
        if chosen.is_some() {
            self.later = chosen;
            ui.ctx.request_repaint();
        }
    }

    /// The rows with their way above them.
    fn rows(&mut self, ui: &mut Ui) {
        if let Some(f) = self.fault {
            let (line, column) = line_and_column(&self.buffer, f.at);
            let text = format!("{} {line}, {} {column}: {}", tr("On line"), tr("column"), tr(f.what));
            if kit::empty(ui, icons::DOCUMENT_ALERT, tr("The text has a mistake"), &text, Some(tr("Show the place"))) {
                self.go_to(f.at, f.at + 1);
            }
            return;
        }
        let Some(t) = &mut self.tree else { return };
        let chosen = t.chosen.unwrap_or(0);
        let way = t.doc.way(chosen);
        let names: Vec<String> = way.iter().map(|i| t.doc.step(*i).trim_start_matches('.').to_owned()).collect();
        let bar = rect(ui.area().min.x + 14.0, ui.area().min.y, ui.area().width() - 28.0, 40.0);
        let id = ui.id().with("way");
        let clicked = ui.at(id, bar, |ui| {
            let count = format!("{} {}", t.doc.len(), tr("values"));
            let style = ui.ctx.theme.caption();
            let count = ui.layout_text(&count, &style, None);
            let ink = ui.surface.secondary();
            ui.painter().text(vec2(bar.max.x - count.size.x, bar.center().y - 0.5 * count.size.y), &count, ink);
            let room = rect(bar.min.x, bar.min.y, bar.width() - count.size.x - 16.0, bar.height());
            ui.at(id.with("names"), room, |ui| {
                ui.row(|ui| {
                    ui.reserve(vec2(0.0, bar.height()));
                    ui.breadcrumbs(&names)
                })
                .inner
            })
            .inner
        });
        if let Some(i) = clicked.inner {
            t.choose(way[i]);
        }
        let rest = rect(ui.area().min.x, bar.max.y, ui.area().width(), ui.area().height() - bar.height());
        let id = ui.id().with("rows");
        let words = if self.find.open { self.find.of.words.clone() } else { Wanted::default() };
        let (entered, menu) = ui.at(id, rest, |ui| t.show(ui, &words, if t.chosen.is_some() { 72.0 } else { 0.0 })).inner;
        if entered.is_some() {
            self.later = Some(Action::Whole);
            ui.ctx.request_repaint();
        }
        let Some(branch) = t.chosen.map(|c| t.doc.node(c).kind.holds_others()) else { return };
        let mut act = None;
        menu.context_menu(ui, |ui| {
            let mut one = |ui: &mut Ui, name: &str, icon: Icon, keys: &str, action: Action| {
                if ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked {
                    act = Some(action);
                }
            };
            one(ui, "Copy value", icons::COPY, "Ctrl+C", Action::CopyValue);
            one(ui, "Copy path", icons::ROUTE, "", Action::CopyPath);
            if !branch {
                one(ui, "Copy as JSON", icons::BRACES, "", Action::CopyJson);
            }
            ui.separator();
            one(ui, "Show in the text", icons::TEXT_CURSOR, "", Action::InText);
            if branch {
                one(ui, "Open everything in it", icons::CHEVRONS_DOWN, "", Action::Inside(true));
                one(ui, "Close everything in it", icons::CHEVRONS_UP, "", Action::Inside(false));
            } else {
                one(ui, "Show value", icons::EYE, "Enter", Action::Whole);
            }
        });
        let narrow = kit::is_narrow(ui);
        kit::shelf(ui, true, |ui| {
            for (name, icon, action) in [
                ("Copy value", icons::COPY, Action::CopyValue),
                ("Copy path", icons::ROUTE, Action::CopyPath),
                ("Show in the text", icons::TEXT_CURSOR, Action::InText),
            ] {
                let b = if narrow { Button::icon_only(icon) } else { Button::new(tr(name)).icon(icon) };
                let r = ui.add(b.small().clear());
                if narrow {
                    r.tooltip(ui, tr(name));
                }
                if r.clicked {
                    act = Some(action);
                }
            }
        });
        if act.is_some() {
            self.later = act;
            ui.ctx.request_repaint();
        }
    }

    /// The text, and below it what is wrong with it.
    fn text(&mut self, ui: &mut Ui) {
        let all = ui.area();
        let quiet = ui.ctx.time() - self.changed;
        let fault = self.fault.filter(|_| self.read == self.buffer.version());
        let told = fault.filter(|_| quiet >= PATIENCE);
        if fault.is_some() && told.is_none() {
            ui.ctx.request_repaint_after(Duration::from_secs_f64(PATIENCE - quiet));
        }
        let below = if told.is_some() { self.message + 16.0 } else { 0.0 };
        let mut marks = if self.find.open { self.find.in_text.clone() } else { Vec::new() };
        if let Some(f) = told {
            let from = place_of(&self.buffer, f.at);
            let mark = (from, self.buffer.after(from, notepad::buffer::Step::Letter, notepad::words::Dictionary::system()));
            marks.insert(marks.partition_point(|m| *m < mark), mark);
        }
        let id = ui.id();
        let version = self.buffer.version();
        let r = ui
            .at(id.with("text"), rect(all.min.x, all.min.y, all.width(), all.height() - below), |ui| self.view.show(ui, tr("Text"), &mut self.buffer, &marks))
            .inner;
        if self.buffer.version() != version {
            self.changed = ui.ctx.time();
            ui.ctx.request_repaint();
        }
        if let Some(f) = told {
            let (line, column) = line_and_column(&self.buffer, f.at);
            let mut text = tr(f.what).to_owned();
            if let Some(open) = f.open {
                text += &format!(" {} {}.", tr("It was opened in line"), line_and_column(&self.buffer, open).0);
            }
            let place = rect(all.min.x + 8.0, all.max.y - self.message - 8.0, all.width() - 16.0, self.message);
            let title = format!("{} {line}, {} {column}", tr("On line"), tr("column"));
            let shown = ui.at(id.with("mistake"), place, |ui| Banner::error(title).text(text).action(tr("Show the place")).show(ui));
            if shown.inner {
                self.go_to(f.at, f.at + 1);
            }
            if (shown.rect.height() - self.message).abs() > 0.5 {
                self.message = shown.rect.height();
                ui.ctx.request_relayout();
            }
        }
        let (undo, redo, chosen) = (self.buffer.can_undo(), self.buffer.can_redo(), self.buffer.has_selection());
        let in_tree = self.doc().is_some();
        let action = r.context_menu(ui, |ui| {
            let mut out = None;
            let items = [
                ("Undo", icons::UNDO, "Ctrl+Z", Action::Undo, undo),
                ("Redo", icons::REDO, "Ctrl+Y", Action::Redo, redo),
                ("Cut", icons::CUT, "Ctrl+X", Action::Cut, chosen),
                ("Copy", icons::COPY, "Ctrl+C", Action::Copy, chosen),
                ("Paste", icons::PASTE, "Ctrl+V", Action::PasteHere, true),
                ("Select all", icons::TEXT_CURSOR, "Ctrl+A", Action::SelectAll, true),
                ("Show in the rows", icons::NODES, "", Action::InTree, in_tree),
            ];
            for (name, icon, keys, action, on) in items {
                if ui.enabled(on, |ui| ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked) {
                    out = Some(action);
                }
            }
            out
        });
        if let Some(a) = action.flatten() {
            self.later = Some(a);
            ui.ctx.request_repaint();
        }
    }

    fn dialogs(&mut self, ui: &mut Ui) {
        if let Some(text) = &mut self.whole {
            let (mut open, mut done, mut copy) = (true, false, false);
            let width = (ui.area().width() - 32.0).min(520.0);
            let way = self.tree.as_ref().and_then(|t| Some(t.doc.path(t.chosen?))).unwrap_or_default();
            ui.modal("all of a value", &mut open, width, |ui| {
                ui.subheading(tr("Value"));
                ui.caption(way);
                let rows = (text.chars().count() / 40 + text.lines().count()).clamp(2, 10);
                ui.add(TextField::new("", text).name(tr("Value")).rows(rows).width(ui.available_width()).read_only());
                ui.row_right(|ui| {
                    copy = ui.add(Button::new(tr("Copy value")).icon(icons::COPY)).clicked;
                    done = ui.prominent_button(tr("Done")).clicked;
                });
            });
            if copy {
                Self::copy(ui, text.clone());
            }
            if !open || done || copy {
                self.whole = None;
            }
        }
        let Some(ask) = self.ask.take() else { return };
        let (cancel, mut open) = (tr("Cancel"), true);
        let answer = match &ask {
            Ask::Lose(_) => {
                let title = format!("{} {}?", tr("Do you want to save changes to"), self.name());
                ui.alert(&mut open, &title, tr("What is not saved is lost."), &[cancel, tr("Don't save"), tr("Save")])
            }
            Ask::Replace(_) => {
                let title = format!("{}: {}", tr("Another program has changed the file"), self.name());
                ui.alert(&mut open, &title, tr("Saving replaces what it wrote."), &[cancel, tr("Replace")])
            }
            Ask::Trouble(title, text) => ui.alert(&mut open, tr(title), text, &[tr("OK")]),
        };
        match (ask, answer) {
            (ask, None) if open => self.ask = Some(ask),
            (Ask::Lose(then), Some(1)) => self.go_on(ui.ctx, then),
            (Ask::Lose(then), Some(2)) => self.save(ui.ctx, false, then),
            (Ask::Replace(then), Some(1)) => self.save(ui.ctx, true, then),
            _ => {}
        }
    }

    /// Files that the user chose.
    fn chosen(&mut self, ctx: &mut Context) {
        if let Some(p) = ctx.chosen_files("open").and_then(|p| p.into_iter().next()) {
            self.open(&p.to_string_lossy());
        }
        let Some(files) = ctx.chosen_files("save") else { return };
        let then = self.naming.take().unwrap_or(Then::Nothing);
        if let Some(p) = files.first() {
            (self.path, self.stamp) = (Some(p.to_string_lossy().into_owned()), None);
            self.save(ctx, true, then);
        }
    }

    /// Whether the keyboard writes what to find.
    fn is_finding(&self, ctx: &Context) -> bool {
        self.find.field.is_some() && ctx.focus() == self.find.field
    }

    fn shortcut(&self, ctx: &mut Context) -> Option<Action> {
        if !ctx.has_keyboard() || self.whole.is_some() || self.ask.is_some() {
            return None;
        }
        let (command, shift) = (ctx.input.modifiers.command, ctx.input.modifiers.shift);
        if !command {
            return None;
        }
        // In the text and in the field to find with, these mean what is written there.
        let rows = self.page == 0 && !self.is_finding(ctx);
        let all = [
            ('o', true, Action::Open),
            ('s', true, if shift { Action::SaveAs } else { Action::Save }),
            ('f', true, if shift { Action::Format } else { Action::Find }),
            ('m', shift, Action::Minify),
            ('1', true, Action::Show(0)),
            ('2', true, Action::Show(1)),
            ('c', rows && self.tree.is_some(), if shift { Action::CopyPath } else { Action::CopyValue }),
            ('z', rows, if shift { Action::Redo } else { Action::Undo }),
            ('y', rows, Action::Redo),
        ];
        all.into_iter().find(|(k, on, _)| *on && ctx.input.take_shortcut(*k)).map(|a| a.2)
    }
}

impl Program for Viewer {
    fn header(&mut self, ui: &mut Ui) {
        // Both pages have no room side by side in a small window, and opening is in the menu too.
        let narrow = kit::is_narrow(ui);
        if !narrow {
            let mut page = self.page;
            ui.add(Segmented::new(&mut page, &[tr("Rows"), tr("Text")]).fit());
            if page != self.page {
                self.later = Some(Action::Show(page));
            }
        }
        ui.row_right(|ui| {
            if narrow {
                let (icon, name) = if self.page == 0 { (icons::TEXT, tr("Text")) } else { (icons::NODES, tr("Rows")) };
                if tool(ui, icon, name) {
                    self.later = Some(Action::Show(1 - self.page));
                }
            } else if tool(ui, icons::FOLDER_OPEN, tr("Open (Ctrl+O)")) {
                self.later = Some(Action::Open);
            }
            if tool(ui, icons::SEARCH, tr("Find (Ctrl+F)")) {
                self.later = Some(Action::Find);
            }
            self.menu(ui);
        });
    }

    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        let lost = self.buffer.is_modified() && !self.buffer.is_empty();
        if lost {
            self.ask = Some(Ask::Lose(Then::Close));
            ctx.request_repaint();
        }
        !lost
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind != ev::KEY_DOWN || !ctx.has_keyboard() {
            return false;
        }
        let plain = e.mods & (mods::CTRL | mods::ALT) == 0;
        if e.code == key::f(3) {
            self.later = Some(Action::Next(e.mods & mods::SHIFT != 0));
            return true;
        }
        if e.code == key::TAB && plain && self.page == 1 && ctx.wants_keyboard() && !self.is_finding(ctx) && !self.buffer.is_empty() {
            self.view.tab(&mut self.buffer, e.mods & mods::SHIFT != 0);
            ctx.request_repaint();
            return true;
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.chosen(ui.ctx);
        self.hear();
        if let Some(a) = self.shortcut(ui.ctx).or(self.later.take()) {
            self.act(ui, a);
        }
        if self.page == 0 && ui.ctx.has_keyboard() && !self.is_finding(ui.ctx) && ui.ctx.input.paste.take().is_some() {
            self.act(ui, Action::Paste);
        }
        self.keep_up(ui.ctx);
        self.hear();
        let mark = if self.buffer.is_modified() && !self.buffer.is_empty() { "• " } else { "" };
        let title = if self.path.is_some() || !mark.is_empty() { format!("{mark}{} — {}", self.name(), tr("JSON Viewer")) } else { tr("JSON Viewer").into() };
        ui.ctx.command(Command::SetTitle(title));

        let empty = self.buffer.is_empty();
        if self.reading.is_some() || self.page == 0 && !empty && self.tree.is_none() && self.fault.is_none() && self.given != self.read {
            let place = Rect::from_center_size(ui.area().center(), Vec2::splat(40.0));
            ui.at(ui.id().with("reading"), place, |ui| _ = ui.spinner());
        } else if self.page == 1 {
            self.text(ui);
        } else if self.tree.is_none() && self.fault.is_none() {
            let text = tr("Or press Ctrl+V to show what is on the clipboard, or write in Text.");
            if kit::empty(ui, icons::BRACES, tr("Open a JSON file"), text, Some(tr("Open…"))) {
                self.later = Some(Action::Open);
                ui.ctx.request_repaint();
            }
        } else {
            self.rows(ui);
        }
        self.finder(ui);
        self.dialogs(ui);
    }
}

/// Reads a file for the terminal.
fn told(path: &str) -> Result<Doc, String> {
    let text = load(path).map_err(|e| format!("{path}: {e}"))?.buffer.text("\n");
    let buffer = Buffer::new(&text);
    Doc::read(text).map_err(|f| {
        let (line, column) = line_and_column(&buffer, f.at);
        format!("{path}:{line}:{column}: {}", f.what)
    })
}

/// Works without a window. Returns whether all went well.
fn command(option: &str, paths: &[String]) -> bool {
    let mut good = !paths.is_empty();
    for p in paths {
        match told(p) {
            Ok(doc) if option == "--format" => println!("{}", shape::write(&doc, 0, Shape { indent: Some(INDENTS[0].1), sorted: false })),
            Ok(_) => println!("{p}: OK"),
            Err(e) => {
                println!("{e}");
                good = false;
            }
        }
    }
    if paths.is_empty() {
        println!("json [file]\njson --check file…\njson --format file…");
    }
    good
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if let Some((option, paths)) = args.split_first().filter(|(o, _)| o.starts_with("--")) {
        let known = matches!(option.as_str(), "--check" | "--format");
        std::process::exit(i32::from(!command(option, if known { paths } else { &[] })));
    }
    App::new("JSON Viewer").size(820.0, 560.0).run_program(Viewer::new(args.first()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(text: &str) -> Viewer {
        let mut v = Viewer::new(None);
        v.take(None, File { buffer: Buffer::new(text), encoding: Encoding::Utf8, end: LineEnd::Unix, stamp: None });
        v.hear();
        v
    }

    #[test]
    fn places_in_the_text_and_in_the_lines_are_the_same() {
        let b = Buffer::new("ab\nกข\n\nc");
        for at in [0, 2, 3, 6, 9, 10, 11, 12] {
            assert_eq!(byte_of(&b, place_of(&b, at)), at);
        }
        assert_eq!((line_and_column(&b, 6), line_and_column(&b, 99)), ((2, 2), (4, 2)));
    }

    #[test]
    fn a_mistake_keeps_the_rows_until_it_is_gone() {
        let mut v = with(r#"{"a":1}"#);
        assert!(v.doc().is_some());
        v.buffer.go(v.buffer.end(), false);
        v.buffer.insert("]");
        assert!(v.doc().is_none(), "the rows are of an older text");
        v.give();
        v.hear();
        assert_eq!(v.fault.map(|f| f.at), Some(7));
        assert!(v.buffer.undo());
        v.give();
        v.hear();
        assert!(v.fault.is_none() && v.doc().is_some());
    }

    #[test]
    fn finding_goes_through_the_rows_and_around() {
        let mut v = with(r#"{"a":"x","b":{"ax":1},"c":[2,"X"]}"#);
        v.find.text = "x".into();
        let mut seen = Vec::new();
        for step in [Step::Closest, Step::Closest, Step::Next, Step::Next, Step::Next, Step::Back] {
            v.search();
            v.hear();
            assert!(v.find.ready);
            v.step(step);
            let t = v.tree.as_ref().unwrap();
            seen.push(t.doc.path(t.chosen.unwrap()));
        }
        assert_eq!(seen, ["$.a", "$.a", "$.b.ax", "$.c[1]", "$.a", "$.c[1]"]);
    }

    #[test]
    fn an_answer_for_an_older_text_is_dropped() {
        let mut v = with("[1]");
        let old = v.buffer.version();
        v.buffer.insert(" ");
        _ = v.news.0.send(News::Written(old, "lost".into()));
        v.hear();
        assert_eq!(v.buffer.text("\n"), " [1]");
    }

    #[test]
    fn an_empty_text_is_no_mistake() {
        let v = with(" \n ");
        assert!(v.tree.is_none() && v.fault.is_none() && v.read == v.buffer.version());
    }
}
