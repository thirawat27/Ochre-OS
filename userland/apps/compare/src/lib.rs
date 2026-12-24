//! Compare: two text files next to each other with what differs marked, by line and by word. Other
//! files are compared byte by byte, and folders by the files in them.

mod diff;
mod load;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use ::files::names::name_of;
use abi::{ev, key};
use alovira::access::{AccessNode, Role};
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{FileDialog, Key, files, icons, kit, waker};

use load::{Found, Row, Side, Wrong};

/// Longer lines are cut in the view, as each has to be laid out.
const LONGEST: usize = 2000;
const TAB: &str = "    ";

fn log(s: &str) {
    rt::log(&format!("compare: {s}"));
}

#[derive(Clone, Copy)]
enum Act {
    Ask(usize),
    Folders,
    Go(isize),
    Swap,
    Again,
    Copy,
    Only,
    Spaces,
    Back,
}

/// Parts of a line on each side that differ.
type Marks = Option<[Vec<Range<usize>>; 2]>;

struct Compare {
    paths: [String; 2],
    found: Option<Found>,
    rows: Vec<Row>,
    /// Where each change begins in the rows.
    starts: Vec<usize>,
    at: usize,
    beside: bool,
    only: bool,
    spaces: bool,
    /// Which files of two folders are listed: all that are not the same, or all.
    shown: Vec<usize>,
    chosen: Option<usize>,
    /// The folders that a pair of files was opened from, with the line of the list.
    from: Option<([String; 2], Found, Option<usize>)>,
    work: Option<(Arc<AtomicBool>, Receiver<Result<Found, Wrong>>)>,
    marks: HashMap<usize, Marks>,
    side: f32,
    reveal: bool,
    /// The second of two dialogs opens after the first was answered.
    first: Option<String>,
    wrong: Option<Wrong>,
    later: Option<Act>,
}

impl Compare {
    fn new(paths: [String; 2]) -> Self {
        let mut c = Self {
            paths,
            found: None,
            rows: Vec::new(),
            starts: Vec::new(),
            at: 0,
            beside: true,
            only: false,
            spaces: true,
            shown: Vec::new(),
            chosen: None,
            from: None,
            work: None,
            marks: HashMap::new(),
            side: 0.0,
            reveal: false,
            first: None,
            wrong: None,
            later: None,
        };
        c.load();
        c
    }

    fn load(&mut self) {
        self.stop();
        self.found = None;
        if self.paths.iter().any(String::is_empty) {
            return;
        }
        let (stop, (tell, news)) = (Arc::new(AtomicBool::new(false)), channel());
        self.work = Some((stop.clone(), news));
        let (paths, spaces) = (self.paths.clone(), self.spaces);
        std::thread::spawn(move || {
            _ = tell.send(load::load(&paths, spaces, &stop));
            waker().wake();
        });
    }

    /// Compares something else.
    fn start(&mut self, paths: [String; 2]) {
        self.paths = paths;
        (self.at, self.side, self.chosen) = (0, 0.0, None);
        self.load();
    }

    fn stop(&mut self) {
        if let Some((stop, _)) = self.work.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn hear(&mut self) {
        let Some(r) = self.work.as_ref().and_then(|w| w.1.try_recv().ok()) else { return };
        self.work = None;
        match r {
            Ok(f) => {
                let what = match &f {
                    Found::Texts(t) => format!("{} differences", t.ops.iter().filter(|o| !o.same).count()),
                    Found::Bytes(_, None) => "the same bytes".into(),
                    Found::Bytes(_, Some(at)) => format!("bytes differ at {at}"),
                    Found::Folders(f, _) => format!("{} of {} files differ", f.iter().filter(|f| f.1 != Side::Same).count(), f.len()),
                };
                log(&format!("{} and {}: {what}", self.paths[0], self.paths[1]));
                self.found = Some(f);
                self.fill();
                // Files that are read again stay at the same difference.
                self.at = self.at.min(self.starts.len().saturating_sub(1));
                self.reveal = true;
            }
            Err(e) => self.wrong = Some(e),
        }
    }

    /// Makes the lines of the view again.
    fn fill(&mut self) {
        self.marks.clear();
        match &self.found {
            Some(Found::Texts(t)) => {
                self.rows = load::rows(&t.ops, self.beside, self.only);
                self.starts.clear();
                for (i, r) in self.rows.iter().enumerate() {
                    if matches!(r, Row::Changed(_, _, c) if *c == self.starts.len()) {
                        self.starts.push(i);
                    }
                }
            }
            Some(Found::Folders(f, _)) => self.shown = (0..f.len()).filter(|i| !self.only || f[*i].1 != Side::Same).collect(),
            _ => {}
        }
    }

    fn act(&mut self, ui: &mut Ui, act: Act) {
        match act {
            Act::Ask(i) => {
                let title = tr(if i == 0 { "Choose the first file" } else { "Choose the second file" });
                let near = [&self.paths[i], &self.paths[1 - i]].into_iter().find(|p| !p.is_empty()).map_or("/home", |p| ::files::names::parent(p));
                ui.ctx.choose_files(FileDialog::open(["a", "b"][i]).title(title).starts_in(near));
            }
            Act::Folders => {
                self.first = None;
                ui.ctx.choose_files(FileDialog::folder("folder a").title(tr("Choose the first folder")).starts_in("/home"));
            }
            Act::Go(by) => {
                if !self.starts.is_empty() {
                    let n = self.starts.len() as isize;
                    self.at = (self.at as isize + by).rem_euclid(n) as usize;
                    self.reveal = true;
                }
            }
            Act::Swap => {
                self.paths.swap(0, 1);
                self.load();
            }
            Act::Again => self.load(),
            Act::Copy => {
                if let Some(Found::Texts(t)) = &self.found {
                    let [a, b] = [0, 1].map(|s| t.lines[s].iter().map(|r| &t.text[s][r.clone()]).collect::<Vec<_>>());
                    ui.ctx.copy_text(diff::unified([&self.paths[0], &self.paths[1]], &a, &b, &t.ops));
                    ui.toast_with(icons::COPY, tr("Copied"));
                }
            }
            Act::Only => {
                self.only ^= true;
                self.fill();
                self.reveal = true;
            }
            Act::Spaces => {
                self.spaces ^= true;
                self.load();
            }
            Act::Back => {
                if let Some((paths, found, chosen)) = self.from.take() {
                    self.stop();
                    (self.paths, self.found, self.chosen, self.reveal) = (paths, Some(found), chosen, true);
                    self.fill();
                }
            }
        }
        ui.ctx.request_repaint();
    }

    /// Opens a pair of files from the list of folders.
    fn open(&mut self, i: usize) {
        let Some(Found::Folders(f, _)) = &self.found else { return };
        let Some((name, side)) = self.shown.get(i).map(|i| &f[*i]) else { return };
        if matches!(side, Side::Left | Side::Right) {
            let path = rt::fs::join(&self.paths[usize::from(*side == Side::Right)], name);
            if !files::open(&path) {
                self.wrong = Some(("Cannot open", path));
            }
            return;
        }
        let pair = [0, 1].map(|s| rt::fs::join(&self.paths[s], name));
        if let Some(found) = self.found.take() {
            self.from = Some((std::mem::take(&mut self.paths), found, Some(i)));
            self.start(pair);
        }
    }

    fn keys(&mut self, ctx: &mut Context) -> Option<Act> {
        if !ctx.has_keyboard() || self.wrong.is_some() {
            return None;
        }
        if ctx.input.take_shortcut('w') {
            ctx.command(Command::Close);
        }
        if ctx.input.take_shortcut('o') {
            return Some(Act::Ask(0));
        }
        if self.found.is_none() {
            return None;
        }
        for (k, act) in [('d', Act::Only), ('c', Act::Copy)] {
            if ctx.input.take_shortcut(k) {
                return Some(act);
            }
        }
        if self.from.is_some() && ctx.take_escape() {
            return Some(Act::Back);
        }
        if ctx.wants_keyboard() {
            return None;
        }
        if let Some(Found::Folders(..)) = self.found {
            let last = self.shown.len().checked_sub(1)?;
            let now = self.chosen;
            for (k, to) in [
                (Key::Down, now.map_or(0, |i| i + 1)),
                (Key::Up, now.map_or(0, |i| i.saturating_sub(1))),
                (Key::PageDown, now.unwrap_or(0) + 10),
                (Key::PageUp, now.unwrap_or(0).saturating_sub(10)),
                (Key::Home, 0),
                (Key::End, last),
            ] {
                if ctx.input.take_key(k) {
                    (self.chosen, self.reveal) = (Some(to.min(last)), true);
                    ctx.request_repaint();
                }
            }
            if let Some(i) = self.chosen.filter(|_| ctx.input.take_key(Key::Enter)) {
                self.open(i);
            }
            return None;
        }
        if self.from.is_some() && ctx.input.take_key(Key::Backspace) {
            return Some(Act::Back);
        }
        for (k, act) in [('n', 1), ('p', -1)] {
            if ctx.input.take_shortcut(k) {
                return Some(Act::Go(act));
            }
        }
        for (k, by) in [(Key::Left, -60.0), (Key::Right, 60.0)] {
            if ctx.input.take_key(k) {
                self.side += by;
                ctx.request_repaint();
            }
        }
        None
    }

    /// The name of a side, with its folder if both have the same name.
    fn label(&self, i: usize) -> &str {
        let (path, name) = (&self.paths[i], name_of(&self.paths[i]));
        if name == name_of(&self.paths[1 - i]) {
            let folder = name_of(::files::names::parent(path));
            // The end of the path: the folder, a slash and the name.
            return &path[path.len() - name.len() - if folder.is_empty() { 0 } else { folder.len() + 1 }..];
        }
        name
    }

    /// The names of the two sides; a click chooses another file.
    fn names(&self, ui: &mut Ui, area: Rect, halves: bool) -> Option<Act> {
        let mut act = None;
        let width = area.width() * 0.5;
        for i in 0..2 {
            let place = rect(area.min.x + width * i as f32, area.min.y, width, area.height());
            let id = ui.id().with(("name", i));
            let r = ui.interact(id, place, Sense::Click);
            if r.hovered {
                let ink = ui.surface.fill();
                ui.painter().fill(place.shrink(2.0), Corners::Round(8.0), ink);
            }
            let sign = if halves { "" } else { ["− ", "+ "][i] };
            let style = ui.ctx.theme.body().weight(Weight::Semibold).max_lines(1);
            let words = ui.layout_text(&format!("{sign}{}", self.label(i)), &style, Some(width - 24.0));
            let ink = if halves { ui.surface.text() } else { self.ink(ui, i) };
            ui.painter().text(vec2(place.min.x + 12.0, place.center().y - 0.5 * words.size.y), &words, ink);
            ui.describe(|| AccessNode::new(id, Role::Button, place, self.paths[i].clone()));
            if r.tooltip(ui, &self.paths[i]).clicked {
                let folder = matches!(self.found, Some(Found::Folders(..)));
                act = Some(if folder { Act::Folders } else { Act::Ask(i) });
            }
        }
        act
    }

    fn ink(&self, ui: &Ui, side: usize) -> Color {
        if side == 0 { ui.ctx.theme.danger } else { ui.ctx.theme.success }
    }

    /// A line of text on one side, with its number and marks.
    fn half(&mut self, ui: &mut Ui, place: Rect, side: usize, line: usize, change: Option<(usize, bool)>, numbers: f32) {
        let Some(Found::Texts(t)) = &self.found else { return };
        let full = &t.text[side][t.lines[side][line].clone()];
        let bare = diff::bare(full);
        let cut = bare.char_indices().nth(LONGEST).map_or(bare.len(), |c| c.0);
        let style = TextStyle::new(13.0).monospace().max_lines(1);
        let color = self.ink(ui, side);
        let y = |h: f32| place.center().y - 0.5 * h;
        if change.is_some() {
            ui.painter().fill(place, Corners::Round(0.0), color.alpha(0.13));
        }
        let quiet = ui.surface.tertiary();
        let n = ui.layout_text(&(line + 1).to_string(), &TextStyle::new(11.0).monospace(), None);
        ui.painter().text(vec2(place.min.x + numbers - 8.0 - n.size.x, y(n.size.y)), &n, quiet);
        // Tabs move what comes after them, so the marks move as well.
        let mut text = bare[..cut].replace('\t', TAB);
        let moved = |i: usize| i + bare[..i].matches('\t').count() * (TAB.len() - 1);
        let same_words = change.is_some_and(|c| c.1);
        if same_words {
            // Only the end of the line differs, which nobody could see.
            text += if full.ends_with("\r\n") {
                "  CRLF"
            } else if full.ends_with('\n') {
                "  LF"
            } else {
                "  EOF"
            };
        }
        let words = ui.layout_text(&text, &style, None);
        let inner = Rect::from_min_max(vec2(place.min.x + numbers, place.min.y), place.max);
        let from = vec2(inner.min.x + 4.0 - self.side, y(words.size.y));
        let marks = change.and_then(|c| self.marks.get(&c.0)).and_then(Option::as_ref);
        let ink = ui.surface.text();
        ui.clipped(inner, |ui| {
            for m in marks.map_or(&[][..], |m| &m[side]).iter().filter(|m| m.end <= cut) {
                for r in words.selection(moved(m.start), moved(m.end)) {
                    ui.painter().fill(rect(from.x + r.min.x, place.min.y + 1.0, r.width(), place.height() - 2.0), Corners::Round(3.0), color.alpha(0.34));
                }
            }
            ui.painter().text(from, &words, ink);
        });
    }

    fn row(&mut self, ui: &mut Ui, i: usize, place: Rect, numbers: f32) {
        let row = self.rows[i];
        let (a, b, change) = match row {
            Row::Gap(n) => {
                let fill = ui.surface.fill();
                ui.painter().fill(place, Corners::Round(0.0), fill);
                let style = ui.ctx.theme.caption();
                let words = ui.layout_text(&format!("{}: {n}", tr("Same lines")), &style, None);
                let ink = ui.surface.secondary();
                ui.painter().text_centered(place, &words, ink, 1.0);
                return;
            }
            Row::Same(a, b) => (Some(a), Some(b), None),
            Row::Changed(a, b, c) => (a, b, Some(c)),
        };
        let mut only_end = false;
        if let (Some(c), Some(Found::Texts(t))) = (change, &self.found)
            && let Some((a, b)) = load::pair(&t.ops, c, a, b)
        {
            let [x, y] = [(0, a), (1, b)].map(|(s, l)| diff::bare(&t.text[s][t.lines[s][l].clone()]));
            only_end = x == y;
            self.marks.entry(i).or_insert_with(|| diff::words(x, y));
        }
        let how = change.map(|_| (i, only_end));
        let current = change.is_some_and(|c| c == self.at);
        if self.beside {
            let w = place.width() * 0.5;
            for (s, l) in [(0, a), (1, b)] {
                let half = rect(place.min.x + w * s as f32, place.min.y, w - if s == 0 { 1.0 } else { 0.0 }, place.height());
                match l {
                    Some(l) => self.half(ui, half, s, l, how, numbers),
                    None => {
                        let fill = ui.surface.fill().fade(0.5);
                        ui.painter().fill(half, Corners::Round(0.0), fill);
                    }
                }
            }
        } else if let Some(b) = b {
            self.half(ui, place, 1, b, how, numbers);
        } else if let Some(a) = a {
            self.half(ui, place, 0, a, how, numbers);
        }
        if current {
            let accent = ui.ctx.theme.accent;
            ui.painter().fill(rect(place.min.x, place.min.y, 3.0, place.height()), Corners::Capsule, accent);
        }
        ui.describe(|| {
            let Some(Found::Texts(t)) = &self.found else { return AccessNode::new(Id::new(i), Role::ListItem, place, "") };
            let of = |s: usize, l: Option<usize>| l.map_or("", |l| diff::bare(&t.text[s][t.lines[s][l].clone()]));
            let name = if change.is_none() { of(0, a).to_owned() } else { format!("− {} + {}", of(0, a), of(1, b)) };
            AccessNode::new(Id::new("compare row").with(i), Role::ListItem, place, name).selected(current)
        });
    }

    fn texts(&mut self, ui: &mut Ui, t: Rect) -> Option<Act> {
        let beside = t.width() >= 640.0;
        if beside != self.beside {
            self.beside = beside;
            self.fill();
            self.reveal = true;
        }
        let top = 38.0;
        let act = self.names(ui, rect(t.min.x, t.min.y, t.width(), top), beside);
        let mut y = t.min.y + top;
        let Some(Found::Texts(x)) = &self.found else { return act };
        if x.ops.iter().all(|o| o.same) {
            let hint = if x.text[0] == x.text[1] { tr("The files are the same.") } else { tr("Only spaces differ, and they are left out.") };
            let place = rect(t.min.x + 12.0, y, t.width() - 24.0, 26.0);
            y = ui.at(ui.id().with("same"), place, |ui| ui.secondary(hint)).rect.max.y + 6.0;
        }
        let most = x.lines.iter().map(Vec::len).max().unwrap_or(0);
        let numbers = 20.0 + 7.0 * most.max(1).to_string().len() as f32;
        // A letter is about eight points wide; a tab counts as one byte but takes four letters.
        let widest = x.widest.min(LONGEST) as f32 * 8.0 + 60.0;
        let area = Rect::from_min_max(vec2(t.min.x, y), t.max);
        let half = if self.beside { t.width() * 0.5 } else { t.width() } - numbers;
        let id = ui.id().with("sideways");
        let by = ui.ctx.wheel(id, area, true, false).x;
        self.side = (self.side - by).clamp(0.0, (widest - half).max(0.0));
        let line = 20.0;
        ui.at(ui.id().with("lines"), area, |ui| {
            ui.spacing = 0.0;
            let scroll = Scroll::vertical().id("rows").height(area.height()).insets(0.0, 12.0);
            if std::mem::take(&mut self.reveal) {
                let row = self.starts.get(self.at).copied().unwrap_or(0) as f32;
                scroll.scroll_to(ui, vec2(0.0, (row * line - area.height() * 0.3).max(0.0)));
            }
            scroll.show_rows(ui, line, self.rows.len(), |ui, range| {
                for i in range {
                    let place = ui.allocate(vec2(ui.available_width(), line));
                    self.row(ui, i, place, numbers);
                }
            });
        });
        act
    }

    fn folders(&mut self, ui: &mut Ui, t: Rect) -> Option<Act> {
        let act = self.names(ui, rect(t.min.x, t.min.y, t.width(), 38.0), true);
        let Some(Found::Folders(all, many)) = &self.found else { return act };
        let mut y = t.min.y + 38.0;
        let differ = all.iter().filter(|f| f.1 != Side::Same).count();
        let mut hint = format!("{}: {differ} / {}", tr("Files that are not the same"), all.len());
        if *many {
            hint += &format!(". {}", tr("There are too many files to show all."));
        }
        y = ui.at(ui.id().with("hint"), rect(t.min.x + 12.0, y, t.width() - 24.0, 26.0), |ui| ui.caption(hint)).rect.max.y + 6.0;
        let area = Rect::from_min_max(vec2(t.min.x, y), t.max);
        if self.shown.is_empty() {
            ui.at(ui.id().with("nothing"), area, |ui| kit::empty(ui, icons::CHECK, tr("The folders are the same."), "", None));
            return act;
        }
        let line = (ui.ctx.theme.body_size * 2.5).round();
        let (mut choose, mut open) = (None, None);
        ui.at(ui.id().with("files"), area, |ui| {
            ui.spacing = 0.0;
            let scroll = Scroll::vertical().id("rows").height(area.height()).insets(0.0, 12.0);
            if let Some(i) = self.chosen.filter(|_| self.reveal) {
                let (now, y) = (scroll.offset(ui).y, i as f32 * line);
                scroll.scroll_to(ui, vec2(0.0, now.min(y).max(y + line - area.height()).max(0.0)));
            }
            scroll.show_rows(ui, line, self.shown.len(), |ui, range| {
                for i in range {
                    let place = ui.allocate(vec2(ui.available_width(), line));
                    let (name, side) = &all[self.shown[i]];
                    let theme = &ui.ctx.theme;
                    let (word, ink) = match side {
                        Side::Left => (tr("Only left"), theme.danger),
                        Side::Right => (tr("Only right"), theme.success),
                        Side::Differs => (tr("Different"), theme.warning),
                        Side::Same => (tr("Same"), ui.surface.tertiary()),
                        Side::Closed => (tr("Cannot be read"), theme.danger),
                    };
                    let id = ui.id().with(("file", i));
                    let r = ui.interact(id, place, Sense::Click);
                    let on = self.chosen == Some(i);
                    let ground = rect(place.min.x + 6.0, place.min.y + 1.0, place.width() - 12.0, line - 2.0);
                    let fill = if on {
                        ui.ctx.theme.accent.alpha(0.22)
                    } else if r.hovered {
                        ui.surface.fill().fade(0.6)
                    } else {
                        Color::TRANSPARENT
                    };
                    ui.painter().fill(ground, Corners::Round(8.0), fill);
                    ui.painter().fill(Rect::from_center_size(vec2(ground.min.x + 14.0, ground.center().y), Vec2::splat(9.0)), Corners::Capsule, ink);
                    let style = ui.ctx.theme.body().max_lines(1);
                    let state = ui.layout_text(word, &style, None);
                    let words = ui.layout_text(name, &style, Some((ground.width() - state.size.x - 56.0).max(20.0)));
                    let (text, quiet) = (ui.surface.text(), ui.surface.secondary());
                    ui.painter().text(vec2(ground.min.x + 28.0, ground.center().y - 0.5 * words.size.y), &words, text);
                    ui.painter().text(vec2(ground.max.x - 12.0 - state.size.x, ground.center().y - 0.5 * state.size.y), &state, quiet);
                    ui.describe(|| AccessNode::new(id, Role::ListItem, place, format!("{name}, {word}")).selected(on));
                    if r.double_clicked {
                        open = Some(i);
                    } else if r.clicked {
                        choose = Some(i);
                    }
                }
            });
        });
        self.reveal = false;
        if choose.is_some() {
            self.chosen = choose;
            ui.ctx.request_repaint();
        }
        if let Some(i) = open {
            self.open(i);
        }
        act
    }

    fn bytes(&self, ui: &mut Ui, t: Rect, size: [u64; 2], first: Option<u64>) -> Option<Act> {
        let act = self.names(ui, rect(t.min.x, t.min.y, t.width(), 38.0), true);
        let sizes = if size[0] == size[1] { files::size(size[0]) } else { size.map(files::size).join(" · ") };
        let (icon, title, text) = match first {
            None => (icons::CHECK, tr("The files are the same."), sizes),
            Some(at) => (icons::DOCUMENT, tr("The files differ"), format!("{}: {at} (0x{at:x})\n{sizes}", tr("First different byte"))),
        };
        ui.at(ui.id().with("bytes"), Rect::from_min_max(vec2(t.min.x, t.min.y + 38.0), t.max), |ui| {
            kit::empty(ui, icon, title, &text, None);
        });
        act
    }

    /// Takes the answers of the dialogs.
    fn answers(&mut self, ui: &mut Ui) {
        let mut one = |name: &str| ui.ctx.chosen_files(name).and_then(|p| p.into_iter().next()).map(|p| p.to_string_lossy().into_owned());
        let (a, b, fa, fb) = (one("a"), one("b"), one("folder a"), one("folder b"));
        if a.is_some() || b.is_some() {
            // A file does not go with a folder from before.
            if matches!(self.found, Some(Found::Folders(..))) {
                self.paths = Default::default();
            }
            self.from = None;
            let both = [a, b];
            for (path, new) in self.paths.iter_mut().zip(both) {
                *path = new.unwrap_or_else(|| std::mem::take(path));
            }
            let paths = std::mem::take(&mut self.paths);
            self.start(paths);
            if let Some(i) = self.paths.iter().position(String::is_empty) {
                self.act(ui, Act::Ask(i));
            }
        }
        if let Some(p) = fa {
            ui.ctx.choose_files(FileDialog::folder("folder b").title(tr("Choose the second folder")).starts_in(::files::names::parent(&p)));
            self.first = Some(p);
        }
        if let Some((a, b)) = fb.and_then(|b| Some((self.first.take()?, b))) {
            self.from = None;
            self.start([a, b]);
        }
    }
}

impl Program for Compare {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            let texts = matches!(self.found, Some(Found::Texts(_)));
            let folders = matches!(self.found, Some(Found::Folders(..)));
            let mut act = None;
            if self.from.is_some() && ui.add(Button::icon_only(icons::ARROW_LEFT).clear().small()).tooltip(ui, tr("Back to the folders (Esc)")).clicked {
                act = Some(Act::Back);
            }
            if texts && !self.starts.is_empty() {
                ui.secondary(format!("{} / {}", self.at + 1, self.starts.len()));
                for (icon, name, a) in
                    [(icons::CHEVRON_UP, "Previous difference (Shift+F3)", Act::Go(-1)), (icons::CHEVRON_DOWN, "Next difference (F3)", Act::Go(1))]
                {
                    if ui.add(Button::icon_only(icon).clear().small()).tooltip(ui, tr(name)).clicked {
                        act = Some(a);
                    }
                }
            }
            MenuButton::icon_only(icons::MORE).name(tr("More")).menu_width(250.0).show(ui, |ui| {
                let mut ticks = texts || folders;
                for (on, item, a) in [
                    (texts || folders, MenuItem::new(tr("Only differences")).shortcut("Ctrl+D").checked(self.only), Act::Only),
                    (texts, MenuItem::new(tr("Leave out spaces")).checked(!self.spaces), Act::Spaces),
                    (texts, MenuItem::new(tr("Copy differences")).icon(icons::COPY).shortcut("Ctrl+C"), Act::Copy),
                    (self.found.is_some(), MenuItem::new(tr("Swap sides")).icon(icons::ARROWS_HORIZONTAL), Act::Swap),
                    (self.found.is_some(), MenuItem::new(tr("Read again")).icon(icons::REFRESH).shortcut("F5"), Act::Again),
                    (true, MenuItem::new(tr("Choose files")).icon(icons::DOCUMENT).shortcut("Ctrl+O"), Act::Ask(0)),
                    (true, MenuItem::new(tr("Choose folders")).icon(icons::FOLDER), Act::Folders),
                ] {
                    // What can be ticked is a group of its own.
                    if on && matches!(a, Act::Copy | Act::Swap) && std::mem::take(&mut ticks) {
                        ui.separator();
                    }
                    if on && ui.add(item).clicked {
                        act = Some(a);
                    }
                }
            });
            self.later = act.or(self.later);
        });
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind != ev::KEY_DOWN || !ctx.has_keyboard() || self.found.is_none() {
            return false;
        }
        self.later = if e.code == key::f(3) {
            Some(Act::Go(if ctx.input.modifiers.shift { -1 } else { 1 }))
        } else if e.code == key::f(5) {
            Some(Act::Again)
        } else {
            return false;
        };
        true
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear();
        self.answers(ui);
        if let Some(a) = self.later.take().or_else(|| self.keys(ui.ctx)) {
            self.act(ui, a);
        }
        let title = if self.found.is_some() { format!("{} ↔ {}", self.label(0), self.label(1)) } else { tr("Compare").to_owned() };
        ui.ctx.command(Command::SetTitle(title));
        let area = ui.area();
        let mut stop = false;
        let act = match &self.found {
            Some(Found::Texts(_)) => self.texts(ui, area),
            Some(Found::Folders(..)) => self.folders(ui, area),
            Some(Found::Bytes(size, first)) => self.bytes(ui, area, *size, *first),
            None if self.work.is_some() => {
                let place = Rect::from_center_size(area.center(), vec2((area.width() - 32.0).min(300.0), 110.0));
                ui.at(ui.id().with("work"), place, |ui| {
                    ui.row_centered(|ui| ui.spinner());
                    ui.row_centered(|ui| ui.secondary(tr("Comparing…")));
                    stop = ui.row_centered(|ui| ui.button(tr("Stop")).clicked).inner;
                });
                None
            }
            None => {
                let text = tr("Choose two files to see what is different. Two folders work as well, from the menu.");
                kit::empty(ui, icons::COLUMNS, tr("Compare"), text, Some(tr("Choose files")))
                    .then(|| Act::Ask(usize::from(!self.paths[0].is_empty() && self.paths[1].is_empty())))
            }
        };
        if stop {
            self.stop();
            self.paths = Default::default();
            self.act(ui, Act::Back);
        }
        if let Some(a) = act {
            self.act(ui, a);
        }
        if let Some((title, path)) = self.wrong.clone() {
            let mut open = true;
            if ui.alert(&mut open, tr(title), &path, &[tr("OK")]).is_some() || !open {
                self.wrong = None;
                if self.found.is_none() {
                    // A pair that cannot be read leads back to its folders, if it came from there.
                    self.paths = Default::default();
                    self.act(ui, Act::Back);
                }
            }
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let mut args = rt::args().into_iter();
    let mut next = || args.next().filter(|p| p.starts_with('/')).map(|p| if p.len() > 1 { p.trim_end_matches('/').to_owned() } else { p }).unwrap_or_default();
    App::new("Compare").size(900.0, 600.0).run_program(Compare::new([next(), next()]));
}
