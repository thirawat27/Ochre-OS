//! Hex Viewer: the bytes of a file of any size, with their text and the numbers they can mean.
//! It never changes a file.
//!
//! `hexview --dump FILE OFFSET LENGTH` prints rows instead of opening a window.

mod data;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use abi::ev;
use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Command, Context, FileDialog, Key, files, icons, kit, waker};
use notepad::parts::{more, search, tool};

use data::{Query, Source, find, hex, query, row, text, values};

const ROW: f32 = 21.0;
const LETTERS: f32 = 13.0;
const BAR: f32 = 16.0;
/// From this width on the values have their place at the side.
const ROOMY: f32 = 880.0;
/// The most bytes that go to the clipboard at once.
const MOST_COPIED: u64 = 1 << 20;

fn log(s: &str) {
    rt::log(&format!("hexview: {s}"));
}

struct Search {
    stop: Arc<AtomicBool>,
    len: u64,
    result: Receiver<std::io::Result<Option<u64>>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Open {
    path: String,
    source: Source,
    /// The first row that is seen, and what the wheel has left over.
    top: u64,
    rest: f32,
    columns: u64,
    /// Rows that fit in the window.
    rows: u64,
    caret: u64,
    /// The other end of the selection. Both ends belong to it.
    anchor: u64,
    /// Where the thumb of the bar is held.
    grab: Option<f32>,
}

impl Open {
    fn last(&self) -> u64 {
        self.source.size.saturating_sub(1)
    }

    fn selection(&self) -> (u64, u64) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn all_rows(&self) -> u64 {
        self.source.size.div_ceil(self.columns)
    }

    fn scroll_to(&mut self, top: u64) {
        self.top = top.min(self.all_rows().saturating_sub(self.rows));
    }

    fn go(&mut self, to: u64, extend: bool) {
        self.caret = to.min(self.last());
        if !extend {
            self.anchor = self.caret;
        }
        let r = self.caret / self.columns;
        if r < self.top {
            self.scroll_to(r);
        } else if r >= self.top + self.rows {
            self.scroll_to((r + 1).saturating_sub(self.rows));
        }
    }

    /// Goes to a place that may be far away, and shows some of what comes before it.
    fn jump(&mut self, from: u64, to: u64) {
        let r = from / self.columns;
        if r < self.top || r >= self.top + self.rows {
            self.scroll_to(r.saturating_sub(self.rows / 3));
        }
        self.go(to, false);
        self.anchor = from;
    }

    fn keys(&mut self, ui: &mut Ui) {
        let m = ui.ctx.input.modifiers;
        let (c, columns) = (self.caret, self.columns);
        let page = self.rows.saturating_sub(1).max(1) * columns;
        for (key, to) in [
            (Key::Left, c.saturating_sub(1)),
            (Key::Right, c + 1),
            (Key::Up, if c >= columns { c - columns } else { c }),
            (Key::Down, if c + columns <= self.last() { c + columns } else { c }),
            (Key::PageUp, c.saturating_sub(page)),
            (Key::PageDown, c + page),
            (Key::Home, if m.ctrl { 0 } else { c - c % columns }),
            (Key::End, if m.ctrl { self.last() } else { c - c % columns + columns - 1 }),
        ] {
            if ui.ctx.input.take_key(key) {
                self.go(to, m.shift);
                return;
            }
        }
    }

    /// Shows the rows in the room that is left. Returns what went wrong while reading.
    fn show(&mut self, ui: &mut Ui, focus: bool) -> (Response, Option<std::io::Error>) {
        let area = ui.area();
        let id = ui.name("bytes");
        let mut r = ui.interact(id, area, Sense::Drag);
        ui.focusable(&r);
        ui.advance_to(area.max, area.max);
        if r.pressed || r.secondary_clicked || focus {
            ui.ctx.set_focus(Some(id));
            r.focused = true;
        }

        let style = TextStyle::new(LETTERS).monospace();
        let cell = ui.layout_text(&"0".repeat(64), &style, None).size.x / 64.0;
        // Offsets get longer in a very big file.
        let digits = format!("{:08x}", self.last()).len();
        let room = area.width() - BAR - 14.0;
        let need = |columns: usize| (digits + 2 + columns * 3 + columns / 8 + 1 + columns) as f32 * cell;
        let columns = [32, 24, 16].into_iter().find(|c| room >= need(*c)).unwrap_or(8);
        let seen = (self.top..self.top + self.rows).contains(&(self.caret / self.columns));
        let resized = self.columns != columns as u64;
        if resized {
            let first = self.top * self.columns;
            self.columns = columns as u64;
            self.top = first / self.columns;
        }
        let rows = ((area.height() - 12.0) / ROW).floor().max(1.0) as u64;
        if resized || self.rows != rows {
            self.rows = rows;
            // The caret stays in view when the window gets another size.
            if seen {
                let r = self.caret / self.columns;
                self.top = self.top.clamp((r + 1).saturating_sub(rows), r);
            }
        }
        self.scroll_to(self.top);

        let left = area.min.x + 14.0;
        let hex_x = left + (digits + 2) as f32 * cell;
        let text_x = hex_x + (columns * 3 + columns / 8) as f32 * cell;
        let y0 = area.min.y + 6.0;
        let hex_at = |c: usize| hex_x + (c * 3 + c / 8) as f32 * cell;

        let wheel = ui.ctx.wheel(id, area.intersect(ui.clip()), false, true).y;
        if wheel != 0.0 {
            self.rest -= wheel / ROW;
            let by = self.rest.trunc();
            self.rest -= by;
            self.scroll_to(if by < 0.0 { self.top.saturating_sub(-by as u64) } else { self.top + by as u64 });
            ui.ctx.request_repaint();
        }
        self.bar(ui, id, area);

        if let Some(p) = r.pointer.filter(|p| r.secondary_clicked || r.held && (r.pressed || r.delta != Vec2::ZERO) && p.x < area.max.x) {
            let line = ((p.y - y0) / ROW).floor().clamp(-1.0, self.rows as f32) as i64;
            let column = if p.x >= text_x - 0.5 * cell {
                ((p.x - text_x) / cell) as usize
            } else {
                (0..columns).rev().find(|c| p.x >= hex_at(*c) - 0.5 * cell).unwrap_or(0)
            };
            let to = (self.top.saturating_add_signed(line)) * self.columns + column.min(columns - 1) as u64;
            let (from, end) = self.selection();
            // The menu is for the selection, when it was clicked in it.
            if !(r.secondary_clicked && (from..=end).contains(&to)) {
                self.go(to, r.held && !r.pressed || ui.ctx.input.modifiers.shift);
            }
        }
        if r.focused && ui.ctx.has_keyboard() {
            self.keys(ui);
        }

        let mut trouble = None;
        let data = self.source.read(self.top * self.columns, self.rows as usize * columns).unwrap_or_else(|e| {
            trouble = Some(e);
            Vec::new()
        });
        let (from, to) = self.selection();
        let (s, accent) = (ui.surface, ui.ctx.theme.accent);
        let mark = accent.alpha(if r.focused { 0.34 } else { 0.2 });
        for (i, bytes) in data.chunks(columns).enumerate() {
            let (at, y) = ((self.top + i as u64) * self.columns, y0 + ROW * i as f32);
            let offset = ui.layout_text(&format!("{at:0digits$x}"), &style, None);
            let codes = ui.layout_text(&hex(bytes, columns), &style, None);
            let letters = ui.layout_text(&text(bytes), &style, None);
            let mut p = ui.painter();
            let end = at + bytes.len() as u64 - 1;
            if from <= end && to >= at {
                let (a, b) = ((from.max(at) - at) as usize, (to.min(end) - at) as usize);
                let (pad, low) = (0.3 * cell, y + 1.0);
                p.fill(rect(hex_at(a) - pad, low, hex_at(b) + 2.0 * cell - hex_at(a) + 2.0 * pad, ROW - 2.0), Corners::Round(4.0), mark);
                p.fill(rect(text_x + a as f32 * cell, low, (b - a + 1) as f32 * cell, ROW - 2.0), Corners::Round(3.0), mark);
            }
            if (at..=end).contains(&self.caret) {
                let c = (self.caret - at) as usize;
                p.fill(rect(hex_at(c), y + ROW - 3.0, 2.0 * cell, 2.0), Corners::Capsule, accent);
                p.fill(rect(text_x + c as f32 * cell, y + ROW - 3.0, cell, 2.0), Corners::Capsule, accent);
            }
            let y = y + 0.5 * (ROW - offset.size.y);
            p.text(vec2(left, y), &offset, s.secondary());
            p.text(vec2(hex_x, y), &codes, s.text());
            p.text(vec2(text_x, y), &letters, s.text());
        }
        let caret = self.caret;
        ui.describe(|| AccessNode::new(id, Role::MultilineTextInput, area, tr("Hex Viewer")).value(format!("0x{caret:x}")));
        (r, trouble)
    }

    fn bar(&mut self, ui: &mut Ui, id: Id, area: Rect) {
        let (all, last) = (self.all_rows(), self.all_rows().saturating_sub(self.rows));
        if last == 0 {
            self.grab = None;
            return;
        }
        let track = area.height() - 12.0;
        let length = (track * (self.rows as f64 / all as f64) as f32).clamp(28.0_f32.min(track), track);
        let place = |top: u64| area.min.y + 6.0 + (track - length) * (top as f64 / last as f64) as f32;
        let now = place(self.top);
        let r = ui.interact(id.with("bar"), rect(area.max.x - BAR, area.min.y, BAR, area.height()), Sense::Drag);
        if r.pressed {
            let y = r.pointer.map_or(now, |p| p.y);
            self.grab = Some(if (now..now + length).contains(&y) { y - now } else { 0.5 * length });
        } else if !r.held {
            self.grab = None;
        }
        if let (Some(grab), Some(p)) = (self.grab, r.pointer.filter(|_| r.held && (r.pressed || r.delta.y != 0.0))) {
            let t = f64::from((p.y - grab - area.min.y - 6.0) / (track - length).max(1.0)).clamp(0.0, 1.0);
            self.top = (t * last as f64).round() as u64;
        }
        let ink = if r.hovered || r.held { ui.surface.secondary() } else { ui.surface.tertiary() };
        let thumb = rect(area.max.x - 10.0, place(self.top), 7.0, length);
        ui.painter().fill(thumb, Corners::Capsule, ink);
    }
}

struct Viewer {
    open: Option<Open>,
    /// What went wrong: a title and more about it.
    trouble: Option<(&'static str, String)>,
    query: String,
    focus_query: bool,
    focus_bytes: bool,
    search: Option<Search>,
    /// What the last search has selected.
    hit: Option<(u64, u64)>,
    big: bool,
}

impl Viewer {
    fn new(path: Option<&String>) -> Self {
        let mut v = Self { open: None, trouble: None, query: String::new(), focus_query: false, focus_bytes: true, search: None, hit: None, big: false };
        if let Some(p) = path {
            v.load(p);
        }
        v
    }

    fn load(&mut self, path: &str) {
        (self.search, self.hit) = (None, None);
        match Source::open(path) {
            Ok(source) => {
                log(&format!("opened {path} ({} bytes)", source.size));
                self.open = Some(Open { path: path.into(), source, top: 0, rest: 0.0, columns: 16, rows: 1, caret: 0, anchor: 0, grab: None });
                (self.trouble, self.focus_bytes) = (None, true);
            }
            Err(e) => {
                log(&format!("refused: {path}: {e}"));
                self.trouble = Some(("Cannot open the file", format!("{path}: {e}")));
            }
        }
    }

    /// Reads the file again, which another program may have changed.
    fn refresh(&mut self) {
        if let Some(o) = &mut self.open
            && let Ok(source) = Source::open(&o.path)
        {
            o.source = source;
            (o.caret, o.anchor) = (o.caret.min(o.last()), o.anchor.min(o.last()));
        }
    }

    fn choose(&self, ctx: &mut Context) {
        let folder = self.open.as_ref().and_then(|f| f.path.rsplit_once('/')).map_or("/home", |p| if p.0.is_empty() { "/" } else { p.0 });
        ctx.choose_files(FileDialog::open("open").title(tr("Open a file")).starts_in(folder));
    }

    fn look(&mut self, back: bool) {
        let Some(o) = &mut self.open else { return };
        self.trouble = None;
        self.search = None;
        match query(&self.query) {
            None if self.query.is_empty() => {}
            None => {
                log(&format!("refused: {:?}", self.query));
                self.trouble = Some(("Not hex digits", self.query.clone()));
            }
            Some(Query::Offset(at)) if at >= o.source.size => {
                log(&format!("refused: past the end: 0x{at:x}"));
                self.trouble = Some(("Past the end of the file", format!("0x{at:x}")));
            }
            Some(Query::Offset(at)) => o.jump(at, at),
            Some(Query::Bytes(what)) => {
                let (from, _) = o.selection();
                // The first search may find what is at the caret, the next one goes on.
                let from = if self.hit == Some(o.selection()) && !back { from + 1 } else { from };
                let (path, size, len) = (o.path.clone(), o.source.size, what.len() as u64);
                let (tell, result) = channel();
                let stop = Arc::new(AtomicBool::new(false));
                let watch = stop.clone();
                std::thread::spawn(move || {
                    _ = tell.send(std::fs::File::open(path).and_then(|mut f| find(&mut f, size, &what, from, back, &watch)));
                    waker().wake();
                });
                self.search = Some(Search { stop, len, result });
            }
        }
    }

    fn take_result(&mut self) {
        let Some(s) = &self.search else { return };
        let Ok(result) = s.result.try_recv() else { return };
        let len = s.len;
        self.search = None;
        match (result, &mut self.open) {
            (Ok(Some(at)), Some(o)) => {
                log(&format!("found {len} bytes at 0x{at:x}"));
                o.jump(at, at + len - 1);
                self.hit = Some(o.selection());
            }
            (Ok(_), _) => {
                log("refused: not found");
                self.trouble = Some(("Not found", self.query.clone()));
            }
            (Err(e), _) => self.trouble = Some(("Cannot read the file", e.to_string())),
        }
    }

    fn copy(&mut self, ui: &mut Ui, as_text: bool) {
        let Some(o) = &mut self.open else { return };
        let (from, to) = o.selection();
        if o.source.size == 0 {
            return;
        }
        if to - from >= MOST_COPIED {
            ui.toast(tr("Too much to copy at once (at most 1 MiB)"));
            return;
        }
        match o.source.read(from, (to - from + 1) as usize) {
            Ok(b) => {
                let copied =
                    if as_text { String::from_utf8_lossy(&b).replace('\0', "") } else { b.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ") };
                ui.ctx.copy_text(copied);
                ui.toast(tr("Copied"));
            }
            Err(e) => self.trouble = Some(("Cannot read the file", e.to_string())),
        }
    }

    fn copy_items(&mut self, ui: &mut Ui) {
        for (name, keys, as_text) in [("Copy hex", "Ctrl+C", false), ("Copy text", "Ctrl+Shift+C", true)] {
            if ui.add(MenuItem::new(tr(name)).shortcut(keys)).clicked {
                self.copy(ui, as_text);
            }
        }
        if ui.add(MenuItem::new(tr("Select all")).shortcut("Ctrl+A")).clicked {
            self.select_all();
        }
    }

    fn select_all(&mut self) {
        if let Some(o) = &mut self.open {
            (o.anchor, o.caret) = (0, o.last());
        }
    }

    fn values(&mut self, ui: &mut Ui) {
        let Some(o) = &mut self.open else { return };
        let bytes = o.source.read(o.selection().0, 8).unwrap_or_default();
        let mut order = usize::from(self.big);
        ui.add(Segmented::new(&mut order, &[tr("Little endian"), tr("Big endian")]));
        self.big = order == 1;
        ui.space(6.0);
        for (name, value) in values(&bytes, self.big) {
            ui.keyed(name, |ui| {
                ui.spacing = 1.0;
                ui.caption(tr(name));
                ui.label(value);
            });
            ui.space(5.0);
        }
    }

    fn finder(&mut self, ui: &mut Ui, width: f32) {
        search(ui, tr("Find text, 0x bytes or @offset"), &mut self.query, &mut self.focus_query, width);
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() {
            return;
        }
        let shift = ui.ctx.input.modifiers.shift;
        let input = &mut ui.ctx.input;
        if input.take_shortcut('f') || input.take_shortcut('g') {
            self.focus_query = true;
        } else if input.take_shortcut('o') {
            self.choose(ui.ctx);
        } else if ui.ctx.wants_keyboard() && !self.query.is_empty() && ui.ctx.input.take_key(Key::Enter) {
            self.look(shift);
        }
    }

    fn status(&self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (from, to) = o.selection();
        let place = if from == to { format!("0x{from:x} ({from})") } else { format!("0x{from:x} – 0x{to:x} · {} {}", to - from + 1, tr("bytes")) };
        ui.padded(Insets { left: 14.0, right: 14.0, top: 2.0, bottom: 8.0 }, |ui| {
            ui.row(|ui| {
                ui.caption(place);
                ui.row_right(|ui| ui.caption(if self.search.is_some() { tr("Searching…").into() } else { files::size(o.source.size) }));
            });
        });
    }

    fn bytes(&mut self, ui: &mut Ui) {
        let area = ui.area();
        const FOOT: f32 = 26.0;
        let upper = Rect::from_min_size(area.min, vec2(area.width(), (area.height() - FOOT).max(ROW)));
        let focus = std::mem::take(&mut self.focus_bytes);
        let shown = ui.at(ui.id().with("rows"), upper, |ui| self.open.as_mut().map(|o| o.show(ui, focus)));
        if let Some((r, trouble)) = shown.inner {
            if let Some(e) = trouble {
                self.trouble = Some(("Cannot read the file", e.to_string()));
            }
            if r.focused && ui.ctx.has_keyboard() {
                let shift = ui.ctx.input.modifiers.shift;
                if ui.ctx.input.take_shortcut('c') {
                    self.copy(ui, shift);
                } else if ui.ctx.input.take_shortcut('a') {
                    self.select_all();
                }
            }
            r.context_menu(ui, |ui| self.copy_items(ui));
        }
        let foot = rect(area.min.x, upper.max.y, area.width(), FOOT);
        ui.at(ui.id().with("foot"), foot, |ui| self.status(ui));
    }
}

impl Program for Viewer {
    fn header(&mut self, ui: &mut Ui) {
        self.keys(ui);
        let (roomy, narrow) = (ui.ctx.screen().width() >= ROOMY, kit::is_narrow(ui));
        ui.row_right(|ui| {
            if self.open.is_some() {
                more(ui, tr("More"), 240.0, |ui| self.copy_items(ui));
            }
            if tool(ui, icons::FOLDER_OPEN, tr("Open (Ctrl+O)")) {
                self.choose(ui.ctx);
            }
            if self.open.is_none() {
                return;
            }
            if !roomy {
                MenuButton::icon_only(icons::INFO).name(tr("Values")).menu_width(260.0).show(ui, |ui| self.values(ui));
            }
            if !narrow {
                self.finder(ui, 270.0);
            }
        });
    }

    fn system_event(&mut self, _ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::FOCUS {
            self.refresh();
        }
        if e.kind == ev::KEY_DOWN && e.code == abi::key::f(3) {
            self.look(e.mods & abi::mods::SHIFT != 0);
            return true;
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        if let Some(p) = ui.ctx.chosen_files("open").and_then(|f| f.into_iter().next()) {
            self.load(&p.to_string_lossy());
        }
        self.take_result();
        let title = match &self.open {
            Some(o) => format!("{} — {}", o.path.rsplit('/').next().unwrap_or(&o.path), tr("Hex Viewer")),
            None => tr("Hex Viewer").into(),
        };
        ui.ctx.command(Command::SetTitle(title));
        if self.open.is_some() && kit::is_narrow(ui) {
            let width = ui.available_width() - 24.0;
            ui.padded(Insets { left: 12.0, right: 12.0, top: 2.0, bottom: 4.0 }, |ui| self.finder(ui, width));
        }
        if let Some((title, more)) = &self.trouble {
            let mut shown = true;
            ui.padded(8.0, |ui| Banner::error(tr(title)).text(more.as_str()).dismissible(&mut shown).show(ui));
            if !shown {
                self.trouble = None;
            }
        }
        let Some(o) = &self.open else {
            if kit::empty(ui, icons::SEARCH, tr("Open a file to look inside it"), "", Some(tr("Open…"))) {
                self.choose(ui.ctx);
            }
            return;
        };
        if o.source.size == 0 {
            kit::empty(ui, icons::DOCUMENT_TEXT, tr("This file is empty"), "", None);
            return;
        }
        let area = ui.available();
        if ui.ctx.screen().width() < ROOMY {
            ui.at(ui.id().with("main"), area, |ui| self.bytes(ui));
            return;
        }
        const SIDE: f32 = 264.0;
        let main = Rect::from_min_size(area.min, vec2(area.width() - SIDE, area.height()));
        ui.at(ui.id().with("main"), main, |ui| self.bytes(ui));
        ui.at(ui.id().with("values"), rect(main.max.x, area.min.y, SIDE, area.height()), |ui| {
            Scroll::vertical().id("values").insets(14.0, 14.0).show(ui, |ui| self.values(ui));
        });
    }
}

fn dump(args: &[String]) -> i32 {
    let number = |i: usize| args.get(i).and_then(|s| s.parse::<u64>().ok());
    let (Some(path), Some(from), Some(len)) = (args.get(1), number(2), number(3)) else {
        println!("usage: hexview --dump FILE OFFSET LEN");
        return 2;
    };
    let mut source = match Source::open(path) {
        Ok(s) => s,
        Err(e) => {
            println!("hexview: {path}: {e}");
            log(&format!("refused: {path}: {e}"));
            return 1;
        }
    };
    let end = from.saturating_add(len).min(source.size);
    let mut at = from / 16 * 16;
    while at < end {
        match source.read(at, 16) {
            Ok(b) if !b.is_empty() => println!("{}", row(at, &b)),
            _ => {
                println!("hexview: {path}: cannot read at {at}");
                log(&format!("refused: {path}: cannot read at {at}"));
                return 1;
            }
        }
        at += 16;
    }
    log(&format!("dumped {} of {} bytes", len.min(source.size.saturating_sub(from)), source.size));
    0
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a == "--dump") {
        std::process::exit(dump(&args));
    }
    App::new("Hex Viewer").size(920.0, 620.0).run_program(Viewer::new(args.first()));
}
