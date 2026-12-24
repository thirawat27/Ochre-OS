//! Markdown Reader: shows a Markdown file laid out, with its headings at the side. Links to other
//! files open here too, and one can go back.
//!
//! `mdview FILE` opens a file; `mdview --outline FILE` prints the headings and counts the blocks.

mod doc;
mod outline;

use std::time::SystemTime;

use abi::ev;
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{FileDialog, Key, files, icons, kit};
use notepad::parts::{Row, more, tool};

use doc::{Document, Target, target};
use outline::Block;

/// Larger files are not for reading.
const MOST: u64 = 16 << 20;
/// Lines are not longer than this, to be easy to read.
const WIDTH: f32 = 760.0;

fn log(s: &str) {
    rt::log(&format!("mdview: {s}"));
}

/// Reads a file, or tells why that does not work.
fn read(path: &str) -> Result<String, String> {
    let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if m.is_dir() {
        return Err(tr("This is a folder.").into());
    }
    if m.len() > MOST {
        return Err(format!("{} {}.", tr("The file is larger than"), files::size(MOST)));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(notepad::format::read(&bytes).0)
}

fn changed(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// An open file.
struct Open {
    path: String,
    source: String,
    doc: Document,
    changed: Option<SystemTime>,
}

#[derive(Default)]
struct Find {
    open: bool,
    focus: bool,
    text: String,
    found: Vec<usize>,
    at: usize,
}

#[derive(Default)]
struct Reader {
    file: Option<Open>,
    /// Files that were open before this one, and the part that was at the top.
    before: Vec<(String, usize)>,
    /// The first part that can be seen.
    top: usize,
    /// The part to go to.
    to: Option<usize>,
    /// The heading that the list of headings has brought into view.
    shown: Option<usize>,
    find: Find,
    zoom: f32,
    trouble: Option<(String, String)>,
}

/// The keys that move a page, when nothing else has the keyboard.
fn scroll_by_keys(ui: &mut Ui, scroll: &Scroll) {
    if !ui.ctx.has_keyboard() || ui.ctx.wants_keyboard() {
        return;
    }
    let view = ui.available_height() - 40.0;
    let shift = ui.ctx.input.modifiers.shift;
    let steps = [
        (Key::Down, 48.0),
        (Key::Up, -48.0),
        (Key::PageDown, view),
        (Key::PageUp, -view),
        (Key::Space, if shift { -view } else { view }),
        (Key::Home, f32::NEG_INFINITY),
    ];
    for (key, by) in steps {
        if ui.ctx.input.take_key(key) {
            let at = scroll.offset(ui);
            scroll.scroll_to(ui, vec2(0.0, (at.y + by).max(0.0)));
        }
    }
    if ui.ctx.input.take_key(Key::End) {
        scroll.scroll_to_end(ui);
    }
}

impl Reader {
    fn new(path: Option<&String>) -> Self {
        let zoom = rt::settings::get_str("mdview.zoom").and_then(|z| z.parse::<f32>().ok()).unwrap_or(100.0);
        let mut r = Self { zoom: zoom.clamp(60.0, 250.0), ..Self::default() };
        if let Some(p) = path {
            r.open(p);
        }
        r
    }

    /// Opens a file. Returns whether that worked.
    fn open(&mut self, path: &str) -> bool {
        match read(path) {
            Ok(source) => {
                log(&format!("opened {path}: {} blocks", outline::parse(&source).len()));
                let doc = Document::new(&source);
                self.file = Some(Open { path: path.into(), doc, source, changed: changed(path) });
                (self.to, self.trouble) = (Some(0), None);
                self.search(false);
                true
            }
            Err(e) => {
                self.trouble = Some((path.into(), e));
                false
            }
        }
    }

    /// Reads the file again when another program has written it.
    fn look_again(&mut self) {
        let Some(f) = &self.file else { return };
        if changed(&f.path) != f.changed {
            let (path, top) = (f.path.clone(), self.top);
            if self.open(&path) {
                self.to = Some(top);
            }
        }
    }

    fn back(&mut self) {
        if let Some((path, top)) = self.before.pop()
            && self.open(&path)
        {
            self.to = Some(top);
        }
    }

    fn follow(&mut self, ui: &mut Ui, address: &str) {
        let Some(f) = &self.file else { return };
        let missing = tr("The link goes to something that is not there.");
        match target(&f.path, address) {
            Target::Here(name) => match f.doc.place_of(&name) {
                Some(part) => self.to = Some(part),
                None => ui.toast(missing),
            },
            Target::Markdown(path, name) => {
                let here = (f.path.clone(), self.top);
                if self.open(&path) {
                    self.before.push(here);
                    let part = self.file.as_ref().and_then(|f| f.doc.place_of(&name));
                    self.to = Some(part.unwrap_or(0));
                }
            }
            // A document from elsewhere must not start programs.
            Target::File(path) if files::kind(&path).is_some() && std::path::Path::new(&path).is_file() => {
                if !files::open(&path) {
                    ui.toast(tr("Cannot open the file"));
                }
            }
            Target::Web(address) => ui.ctx.open_url(address),
            Target::File(_) | Target::Nowhere => ui.toast(missing),
        }
    }

    fn choose(&self, ctx: &mut Context) {
        let folder = self.file.as_ref().and_then(|f| f.path.rsplit_once('/')).map_or("/home", |p| p.0);
        ctx.choose_files(FileDialog::open("open").title(tr("Open a Markdown file")).starts_in(folder).kind(tr("Text"), &["md", "markdown", "txt"]));
    }

    fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(60.0, 250.0);
        rt::settings::store("mdview.zoom", self.zoom as i64);
        self.to = Some(self.top);
    }

    /// Finds the words again, and goes to the first place below the top.
    fn search(&mut self, go: bool) {
        self.find.found = self.file.as_ref().map(|f| f.doc.find(&self.find.text)).unwrap_or_default();
        self.find.at = self.find.found.iter().position(|p| *p >= self.top).unwrap_or(0);
        if go {
            self.to = self.find.found.get(self.find.at).copied().or(self.to);
        }
    }

    fn step(&mut self, back: bool) {
        let n = self.find.found.len();
        if n > 0 {
            self.find.at = (self.find.at + if back { n - 1 } else { 1 }) % n;
            self.to = Some(self.find.found[self.find.at]);
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() {
            return;
        }
        let input = &mut ui.ctx.input;
        if input.take_shortcut('o') {
            self.choose(ui.ctx);
        } else if input.take_shortcut('f') {
            (self.find.open, self.find.focus) = (true, true);
        } else if input.take_shortcut('=') || input.take_shortcut('+') {
            self.set_zoom(self.zoom + 10.0);
        } else if input.take_shortcut('-') {
            self.set_zoom(self.zoom - 10.0);
        } else if input.take_shortcut('0') {
            self.set_zoom(100.0);
        } else if input.modifiers.alt && input.take_key(Key::Left) {
            self.back();
        } else if self.find.open && ui.ctx.take_escape() {
            self.find.open = false;
        }
    }

    fn outline(&mut self, ui: &mut Ui) {
        let Some(f) = &self.file else { return };
        ui.spacing = 2.0;
        let now = f.doc.heading_at(self.top);
        let least = f.doc.headings.iter().map(|h| h.level).min().unwrap_or(1);
        for (i, h) in f.doc.headings.iter().enumerate() {
            let row = Row { title: &h.text, depth: usize::from(h.level - least).min(4), selected: now == Some(i), ..Row::default() };
            if row.show(ui, i).tooltip(ui, &h.text).clicked {
                self.to = Some(h.part);
            }
        }
    }

    /// Keeps the heading one is at in view in the list at the side.
    fn follow_outline(&mut self, ui: &mut Ui) {
        const PITCH: f32 = 34.0;
        let now = self.file.as_ref().and_then(|f| f.doc.heading_at(self.top));
        if self.shown == now || kit::is_narrow(ui) {
            return;
        }
        self.shown = now;
        let (y, view) = (PITCH * now.unwrap_or(0) as f32, ui.area().height() - 40.0);
        // The region and the name that `kit::beside` gives it.
        ui.at(ui.id().with("side"), ui.area(), |ui| {
            let scroll = Scroll::vertical().id("side");
            let at = scroll.offset(ui).y;
            if y < at || y > at + view {
                scroll.scroll_to(ui, vec2(0.0, y - 0.4 * view));
            }
        });
    }

    fn page(&mut self, ui: &mut Ui) {
        let Some(f) = &self.file else { return };
        let mut address = None;
        let mut top = usize::MAX;
        let area = ui.area();
        let scroll = || Scroll::vertical().id("page").content_width(WIDTH).insets(16.0, 40.0);
        if let Some(to) = self.to.take() {
            scroll().scroll_to_item(ui, to);
        }
        scroll_by_keys(ui, &scroll());
        let before = (ui.ctx.theme.body_size, ui.spacing);
        ui.ctx.theme.body_size = before.0 * self.zoom / 100.0;
        ui.spacing = 0.0;
        let found = if self.find.open { self.find.found.get(self.find.at).copied() } else { None };
        let mark = ui.ctx.theme.warning.alpha(0.16);
        scroll().show_items(
            ui,
            60.0,
            f.doc.parts.len(),
            |i| i,
            |ui, i| {
                let part = &f.doc.parts[i];
                let above = if part.text.starts_with('#') && i > 0 { 14.0 } else { 5.0 };
                if found == Some(i)
                    && let Some(r) = ui.ctx.try_get::<Rect>(ui.id().with("place"))
                {
                    let here = r.translate(ui.cursor());
                    ui.painter().fill(here, Corners::Round(8.0), mark);
                }
                let from = ui.cursor();
                ui.spacing = 10.0;
                let r = ui.padded(Insets { left: 24.0, right: 24.0, top: above, bottom: 5.0 }, |ui| Markdown::new(part.text.as_str()).show(ui));
                address = address.take().or(r.inner);
                if found == Some(i) {
                    let id = ui.id().with("place");
                    let place = r.rect.translate(-from).inset(Insets { left: 12.0, right: 12.0, top: above - 4.0, bottom: 0.0 });
                    if ui.ctx.try_get::<Rect>(id) != Some(place) {
                        ui.ctx.set(id, place);
                        ui.ctx.request_relayout();
                    }
                }
                if r.rect.max.y > area.min.y + 24.0 {
                    top = top.min(i);
                }
            },
        );
        (ui.ctx.theme.body_size, ui.spacing) = before;
        if top != usize::MAX && top != self.top {
            // The outline at the side was drawn before.
            self.top = top;
            ui.ctx.request_repaint();
        }
        if let Some(a) = address {
            self.follow(ui, &a);
            ui.ctx.request_repaint();
        }
    }

    fn finder(&mut self, ui: &mut Ui) {
        if !self.find.open {
            return;
        }
        let area = ui.area();
        let width = 360.0_f32.min(area.width() - 16.0);
        let place = rect(area.max.x - width - 14.0, area.min.y + 8.0, width, ui.ctx.theme.control_height + 16.0);
        Panel::new("find", place.intersect(area)).corners(Corners::Smooth(14.0)).padding(8.0).show(ui, |ui| {
            let count = match self.find.found.len() {
                _ if self.find.text.trim().is_empty() => String::new(),
                0 => tr("None").into(),
                n => format!("{}/{n}", self.find.at + 1),
            };
            ui.row(|ui| {
                ui.spacing = 4.0;
                let small = ui.ctx.theme.control_height * 0.86;
                let room = ui.available_width() - 3.0 * (small + 4.0) - 4.0;
                let r = ui.add(TextField::new(tr("Find in page"), &mut self.find.text).suffix(count).width(room.max(90.0)).max_length(200));
                if std::mem::take(&mut self.find.focus) {
                    ui.ctx.set_focus(Some(r.id));
                }
                if r.changed {
                    self.search(true);
                } else if r.submitted(ui) {
                    self.step(ui.ctx.input.modifiers.shift);
                }
                for (icon, name, back) in [(icons::ARROW_UP, "Find previous", true), (icons::ARROW_DOWN, "Find next", false)] {
                    if ui.add(Button::icon_only(icon).clear().small()).tooltip(ui, tr(name)).clicked {
                        self.step(back);
                    }
                }
                if ui.add(Button::icon_only(icons::CLOSE).clear().small()).tooltip(ui, tr("Close")).clicked {
                    self.find.open = false;
                }
            });
        });
    }
}

impl Program for Reader {
    fn header(&mut self, ui: &mut Ui) {
        if !self.before.is_empty() && tool(ui, icons::ARROW_LEFT, tr("Back (Alt+Left)")) {
            self.back();
        }
        if kit::is_narrow(ui)
            && let Some(f) = self.file.as_ref().filter(|f| !f.doc.headings.is_empty())
        {
            let now = f.doc.heading_at(self.top);
            MenuButton::icon_only(icons::LIST).name(tr("Headings")).menu_width(280.0).show(ui, |ui| {
                for (i, h) in f.doc.headings.iter().enumerate() {
                    let label = format!("{}{}", "   ".repeat(usize::from(h.level - 1).min(4)), h.text);
                    if ui.keyed(i, |ui| ui.add(MenuItem::new(label).checked(now == Some(i))).clicked).inner {
                        self.to = Some(h.part);
                    }
                }
            });
        }
        ui.row_right(|ui| {
            if self.file.is_some() && tool(ui, icons::SEARCH, tr("Find (Ctrl+F)")) {
                (self.find.open, self.find.focus) = (!self.find.open, true);
            }
            if tool(ui, icons::FOLDER_OPEN, tr("Open (Ctrl+O)")) {
                self.choose(ui.ctx);
            }
            let Some(path) = self.file.as_ref().map(|f| f.path.clone()) else { return };
            more(ui, tr("More"), 240.0, |ui| {
                if ui.add(MenuItem::new(tr("Edit in Notepad")).icon(icons::PENCIL)).clicked && rt::proc::spawn("notepad", &[&path]).is_err() {
                    ui.toast(tr("Cannot start the app"));
                }
                if ui.add(MenuItem::new(tr("Copy everything")).icon(icons::COPY)).clicked
                    && let Some(f) = &self.file
                {
                    ui.ctx.copy_text(f.source.as_str());
                    ui.toast(tr("Copied"));
                }
                ui.separator();
                for (name, icon, keys, to) in [
                    ("Zoom in", icons::ZOOM_IN, "Ctrl++", self.zoom + 10.0),
                    ("Zoom out", icons::ZOOM_OUT, "Ctrl+-", self.zoom - 10.0),
                    ("Actual size", icons::TEXT_SIZE, "Ctrl+0", 100.0),
                ] {
                    if ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys).keep_open()).clicked {
                        self.set_zoom(to);
                    }
                }
            });
        });
    }

    fn system_event(&mut self, _ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::FOCUS {
            self.look_again();
        }
        if e.kind == ev::KEY_DOWN && e.code == abi::key::f(3) {
            self.step(e.mods & abi::mods::SHIFT != 0);
            return true;
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        if let Some(p) = ui.ctx.chosen_files("open").and_then(|f| f.into_iter().next()) {
            self.before.clear();
            self.open(&p.to_string_lossy());
        }
        self.keys(ui);
        let title = match &self.file {
            Some(f) => format!("{} — {}", f.path.rsplit('/').next().unwrap_or(&f.path), tr("Markdown Reader")),
            None => tr("Markdown Reader").into(),
        };
        ui.ctx.command(Command::SetTitle(title));

        if let Some((path, why)) = &self.trouble {
            let mut shown = true;
            let text = format!("{path}: {why}");
            ui.padded(8.0, |ui| Banner::error(tr("Cannot open the file")).text(text).dismissible(&mut shown).show(ui));
            if !shown {
                self.trouble = None;
            }
        }
        let Some(f) = &self.file else {
            if kit::empty(ui, icons::BOOK_OPEN, tr("Open a Markdown file to read it"), tr("Notes and README files end in .md."), Some(tr("Open…"))) {
                self.choose(ui.ctx);
            }
            return;
        };
        if f.doc.parts.is_empty() {
            kit::empty(ui, icons::DOCUMENT_TEXT, tr("This file is empty"), "", None);
            return;
        }
        let area = ui.available();
        ui.at(ui.id().with("all"), area, |ui| {
            if self.file.as_ref().is_some_and(|f| f.doc.headings.is_empty()) {
                self.page(ui);
            } else {
                self.follow_outline(ui);
                // Both parts need the reader, one after the other.
                let side = std::cell::RefCell::new(&mut *self);
                kit::beside(ui, |ui| side.borrow_mut().outline(ui), 0.0, |_| {}, |ui| side.borrow_mut().page(ui));
            }
        });
        self.finder(ui);
    }
}

/// Answers a command in the terminal, and writes the same to the log.
fn tell(s: &str) {
    println!("mdview: {s}");
    log(s);
}

/// Prints the headings and counts the blocks.
fn print_outline(path: &str) -> i32 {
    let Ok(source) = read(path) else {
        tell(&format!("refused: cannot read {path}"));
        return 1;
    };
    let blocks = outline::parse(&source);
    for b in &blocks {
        if let Block::Heading(level, text) = b {
            println!("{}{}", "  ".repeat(usize::from(*level) - 1), outline::plain(text));
        }
    }
    let count = |f: fn(&Block) -> bool| blocks.iter().filter(|b| f(b)).count();
    log(&format!(
        "{} headings, {} paragraphs, {} list items, {} code blocks",
        count(|b| matches!(b, Block::Heading(..))),
        count(|b| matches!(b, Block::Para(_))),
        count(|b| matches!(b, Block::Item(_))),
        count(|b| matches!(b, Block::Code(_)))
    ));
    0
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a == "--outline") {
        std::process::exit(args.get(1).map_or(2, |p| print_outline(p)));
    }
    App::new("Markdown Reader").size(860.0, 640.0).run_program(Reader::new(args.first()));
}
