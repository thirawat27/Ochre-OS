//! Disk Usage: what takes the space in a folder, as a map and as a list. What is not needed can go
//! to the trash from here.

mod scan;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use ::files::names::{count, is_in, name_of, why};
use ::files::trash::{self, Trash};
use ::files::work::Control;
use abi::{ev, key};
use alovira::access::{AccessNode, Role};
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{FileDialog, Key, files, icons, kit, program_icon, waker};

use scan::{Found, Node, Watch, tiles};

/// More are drawn as one piece.
const PIECES: usize = 40;
/// How many of the largest files are listed.
const LARGEST: usize = 100;
/// Colours of the pieces, which are the same in the list.
const COLORS: [u32; 8] = [0x4f86c6, 0xd9803a, 0x5aa469, 0xb65fa8, 0xc9a227, 0x4aa3a2, 0xcf5c60, 0x7d75c9];

fn log(s: &str) {
    rt::log(&format!("usage: {s}"));
}

enum News {
    /// The scan with this number is over.
    Counted(u32, Result<Found, isize>),
    /// Something at this path went to the trash, where it has this name.
    Gone(String, Result<String, isize>),
    Back(Result<String, isize>),
}

/// A line of the list: the way to it, its size, and whether it is a folder.
#[derive(Clone)]
struct Row {
    way: Vec<String>,
    size: u64,
    files: u64,
    is_dir: bool,
}

enum Act {
    Go(Vec<String>),
    Up,
    Choose(Option<usize>),
    Open,
    Show,
    Trash,
    Undo,
    Again,
    Ask,
}

struct Usage {
    path: String,
    root: Option<Node>,
    /// The names from there to the folder that is shown.
    way: Vec<String>,
    /// Shows the largest files instead of one folder.
    flat: usize,
    rows: Vec<Row>,
    chosen: Option<usize>,
    closed: u64,
    stopped: bool,
    watch: Option<Arc<Watch>>,
    /// Number of the last scan; older ones do not count any more.
    turn: u32,
    /// Something is on its way to the trash or back.
    moves: bool,
    news: (Sender<News>, Receiver<News>),
    /// Names in the trash, the last one at the end.
    undo: Vec<String>,
    wrong: Option<(&'static str, String)>,
    reveal: bool,
    later: Option<Act>,
}

impl Usage {
    fn new(path: String) -> Self {
        let mut u = Self {
            path,
            root: None,
            way: Vec::new(),
            flat: 0,
            rows: Vec::new(),
            chosen: None,
            closed: 0,
            stopped: false,
            watch: None,
            turn: 0,
            moves: false,
            news: channel(),
            undo: Vec::new(),
            wrong: None,
            reveal: false,
            later: None,
        };
        u.scan();
        u
    }

    fn scan(&mut self) {
        if let Some(old) = &self.watch {
            old.stop.store(true, Ordering::Relaxed);
        }
        self.turn += 1;
        let turn = self.turn;
        let (watch, path, tell) = (Arc::new(Watch::default()), self.path.clone(), self.news.0.clone());
        self.watch = Some(watch.clone());
        std::thread::spawn(move || {
            _ = tell.send(News::Counted(turn, scan::scan(&path, &watch)));
            waker().wake();
        });
    }

    fn full(&self, way: &[String]) -> String {
        way.iter().fold(self.path.clone(), |p, n| rt::fs::join(&p, n))
    }

    /// Whether something can go to the trash now.
    fn movable(&self, r: &Row) -> bool {
        let path = self.full(&r.way);
        !self.moves && self.watch.is_none() && !is_in(&path, trash::FOLDER) && !is_in(trash::FOLDER, &path)
    }

    /// The name to show for a line.
    fn label<'a>(&self, r: &'a Row) -> &'a str {
        if r.is_dir && self.full(&r.way) == trash::FOLDER { tr("Trash") } else { r.way.last().map_or("", String::as_str) }
    }

    /// Makes the list again after something changed.
    fn fill(&mut self) {
        let Some(root) = &self.root else { return };
        while root.at(&self.way).is_none() {
            self.way.pop();
        }
        self.rows = if self.flat == 1 {
            root.largest(LARGEST).into_iter().map(|(way, size)| Row { way, size, files: 1, is_dir: false }).collect()
        } else {
            let kids = root.at(&self.way).map_or(&[][..], |n| &n.kids);
            let one = |k: &Node| Row { way: self.way.iter().cloned().chain([k.name.clone()]).collect(), size: k.size, files: k.files, is_dir: k.is_dir };
            kids.iter().map(one).collect()
        };
        self.chosen = None;
    }

    fn hear(&mut self, ui: &mut Ui) {
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Counted(turn, _) if turn != self.turn => {}
                News::Counted(_, Ok(f)) => {
                    log(&format!("{} in {} files in {}", f.root.size, f.root.files, self.path));
                    (self.root, self.closed, self.stopped, self.watch) = (Some(f.root), f.closed, f.stopped, None);
                    self.fill();
                }
                News::Counted(_, Err(e)) => {
                    (self.watch, self.root) = (None, None);
                    self.wrong = Some(("Cannot open this folder", format!("{}\n{}", self.path, why(e))));
                }
                News::Gone(path, Ok(id)) => {
                    self.moves = false;
                    log(&format!("moved {path} to the trash"));
                    self.undo.push(id);
                    let at = self.chosen;
                    // Another folder may be shown by now.
                    let below =
                        is_in(&path, &self.path).then(|| path[self.path.len()..].split('/').filter(|n| !n.is_empty()).map(str::to_owned).collect::<Vec<_>>());
                    if let Some((root, n)) = self.root.as_mut().zip(below).and_then(|(r, way)| r.take(&way).map(|n| (r, n))) {
                        root.throw(&self.path, n.size, n.files);
                    }
                    self.fill();
                    self.chosen = at.filter(|_| !self.rows.is_empty()).map(|i| i.min(self.rows.len() - 1));
                    ui.toast_with(icons::TRASH, tr("Moved to Trash. Empty it to get the space back."));
                }
                News::Back(Ok(path)) => {
                    self.moves = false;
                    log(&format!("put {path} back"));
                    ui.toast_with(icons::UNDO, tr("Undone"));
                    self.scan();
                }
                News::Gone(_, Err(e)) | News::Back(Err(e)) => {
                    self.moves = false;
                    self.wrong = Some(("Some of it did not work", why(e).to_owned()));
                }
            }
        }
    }

    fn act(&mut self, ui: &mut Ui, act: Act) {
        let row = self.chosen.and_then(|i| self.rows.get(i)).cloned();
        match act {
            Act::Go(way) => {
                (self.way, self.flat) = (way, 0);
                self.fill();
            }
            Act::Up if self.flat == 0 => {
                if let Some(name) = self.way.pop() {
                    self.fill();
                    self.chosen = self.rows.iter().position(|r| r.way.last() == Some(&name));
                    self.reveal = true;
                }
            }
            Act::Up => {}
            Act::Choose(i) => self.chosen = i,
            Act::Open => match row {
                Some(r) if self.full(&r.way) == trash::FOLDER => self.act(ui, Act::Show),
                Some(r) if r.is_dir => self.act(ui, Act::Go(r.way)),
                Some(r) if !files::open(&self.full(&r.way)) => self.wrong = Some(("Cannot open", self.full(&r.way))),
                _ => {}
            },
            Act::Show => {
                let path = row.map_or_else(|| self.full(&self.way), |r| self.full(&r.way));
                if rt::proc::spawn("files", &[&path]).is_err() {
                    self.wrong = Some(("Cannot start program", "files".into()));
                }
            }
            Act::Trash => {
                if let Some(r) = row.filter(|r| self.movable(r)) {
                    self.moves = true;
                    let (path, tell) = (self.full(&r.way), self.news.0.clone());
                    std::thread::spawn(move || {
                        let gone = Trash::default().put(&path, &mut Control::default());
                        _ = tell.send(News::Gone(path, gone));
                        waker().wake();
                    });
                }
            }
            Act::Undo if self.moves || self.watch.is_some() => {}
            Act::Undo => match self.undo.pop() {
                Some(id) => {
                    self.moves = true;
                    let tell = self.news.0.clone();
                    std::thread::spawn(move || {
                        _ = tell.send(News::Back(Trash::default().put_back(&id, &mut Control::default())));
                        waker().wake();
                    });
                }
                None => ui.toast(tr("Nothing to undo")),
            },
            // What moves just now would be counted twice or not at all.
            Act::Again if self.moves => {}
            Act::Again => self.scan(),
            Act::Ask => ui.ctx.choose_files(FileDialog::folder("folder").title(tr("Choose a folder")).starts_in(self.path.as_str())),
        }
        ui.ctx.request_repaint();
    }

    fn keys(&mut self, ctx: &mut Context) -> Option<Act> {
        if !ctx.has_keyboard() || self.wrong.is_some() {
            return None;
        }
        if ctx.input.take_shortcut('o') {
            return Some(Act::Ask);
        }
        if ctx.input.take_shortcut('w') {
            ctx.command(Command::Close);
        }
        if self.watch.is_some() {
            return None;
        }
        if ctx.input.take_shortcut('z') {
            return Some(Act::Undo);
        }
        if self.chosen.is_some() && ctx.take_escape() {
            return Some(Act::Choose(None));
        }
        // A button that has the focus is pressed with Enter.
        if ctx.wants_keyboard() {
            return None;
        }
        let last = self.rows.len().checked_sub(1);
        for (k, to) in [
            (Key::Down, self.chosen.map_or(0, |i| i + 1)),
            (Key::Up, self.chosen.map_or(0, |i| i.saturating_sub(1))),
            (Key::PageDown, self.chosen.unwrap_or(0) + 8),
            (Key::PageUp, self.chosen.unwrap_or(0).saturating_sub(8)),
            (Key::Home, 0),
            (Key::End, usize::MAX),
        ] {
            if ctx.input.take_key(k) {
                self.reveal = true;
                return Some(Act::Choose(last.map(|l| to.min(l))));
            }
        }
        for (k, act) in [(Key::Enter, Act::Open), (Key::Backspace, Act::Up), (Key::Delete, Act::Trash)] {
            if ctx.input.take_key(k) {
                return Some(act);
            }
        }
        None
    }

    fn color(i: usize) -> Color {
        if i < PIECES { Color::hex(COLORS[i % COLORS.len()]) } else { Color::hex(0x8a8a8a) }
    }

    /// The pieces, each as large as what it stands for.
    fn map(&self, ui: &mut Ui, area: Rect) -> Option<Act> {
        let mut act = None;
        let mut sizes: Vec<u64> = self.rows.iter().take(PIECES).map(|r| r.size).collect();
        let rest: u64 = self.rows.iter().skip(PIECES).map(|r| r.size).sum();
        // The others do not have to be smaller than the last piece, which costs a little shape.
        sizes.push(rest);
        for (i, piece) in tiles(&sizes, area).into_iter().enumerate() {
            let place = piece.shrink(1.0);
            if place.width() < 1.0 || place.height() < 1.0 {
                continue;
            }
            let row = self.rows.get(i).filter(|_| i < PIECES);
            let name = row.map_or(tr("Others"), |r| self.label(r));
            let id = ui.id().with(("piece", i));
            let r = ui.interact(id, place, Sense::Click);
            let on = row.is_some() && self.chosen == Some(i);
            let color = Self::color(i).lerp(Color::WHITE, if r.hovered { 0.14 } else { 0.0 });
            ui.painter().fill(place, Corners::Round(4.0), color);
            if let Some(node) = row.filter(|r| r.is_dir).and_then(|r| self.root.as_ref()?.at(&r.way)) {
                // What is in a folder, as far as it can be seen.
                let inner = Rect::from_min_max(vec2(place.min.x + 3.0, place.min.y + 24.0), place.max - vec2(3.0, 3.0));
                if inner.width() > 30.0 && inner.height() > 20.0 {
                    let kids: Vec<u64> = node.kids.iter().take(PIECES).map(|k| k.size).collect();
                    let whole = node.size.max(1) as f32;
                    let kept = kids.iter().sum::<u64>() as f32 / whole;
                    let part = Rect::from_min_max(inner.min, vec2(inner.min.x + inner.width() * kept, inner.max.y));
                    for t in tiles(&kids, part).into_iter().map(|t| t.shrink(0.75)).filter(|t| t.width() > 2.0 && t.height() > 2.0) {
                        ui.painter().fill(t, Corners::Round(2.0), Color::BLACK.alpha(0.13));
                    }
                }
            }
            if on {
                let ink = ui.surface.text();
                ui.painter().stroke(place.shrink(1.0), Corners::Round(4.0), 2.5, ink);
            }
            let ink = color.contrasting();
            let style = ui.ctx.theme.caption().weight(Weight::Semibold).max_lines(1);
            if place.width() > 46.0 && place.height() > 20.0 {
                let words = ui.layout_text(name, &style, Some(place.width() - 12.0));
                ui.painter().text(place.min + vec2(6.0, 4.0), &words, ink);
            }
            let size = files::size(sizes[i]);
            ui.describe(|| AccessNode::new(id, Role::ListItem, place, format!("{name}, {size}")).selected(on));
            let hint = match row.filter(|r| r.is_dir) {
                Some(r) => format!("{name} · {size} · {}", count(r.files as usize)),
                None => format!("{name} · {size}"),
            };
            let r = r.tooltip(ui, &hint);
            if row.is_some() {
                act = self.answer(ui, &r, i).or(act);
            }
        }
        act
    }

    /// What the pointer does with a piece or a line.
    fn answer(&self, ui: &mut Ui, r: &alovira::Response, i: usize) -> Option<Act> {
        let row = self.rows.get(i)?;
        let mut act = None;
        if r.double_clicked {
            act = Some(Act::Open);
        } else if r.clicked || r.secondary_clicked {
            act = Some(Act::Choose(Some(i)));
        }
        let menu = r.context_menu(ui, |ui| {
            let mut out = None;
            for (icon, name, a) in
                [(icons::FOLDER_OPEN, "Open", Act::Open), (icons::FOLDER, "Show in Files", Act::Show), (icons::TRASH, "Move to Trash", Act::Trash)]
            {
                if matches!(a, Act::Trash) && !self.movable(row) {
                    continue;
                }
                let item = MenuItem::new(tr(name)).icon(icon);
                let item = if matches!(a, Act::Trash) { item.destructive() } else { item };
                if ui.add(item).clicked {
                    out = Some(a);
                }
            }
            out
        });
        menu.flatten().or(act)
    }

    fn line(&self, ui: &mut Ui, i: usize, line: Rect) -> Option<Act> {
        let row = &self.rows[i];
        let id = ui.id().with(("line", i));
        let r = ui.interact(id, line, Sense::Click);
        let on = self.chosen == Some(i);
        let ground = line.shrink(1.0);
        let accent = ui.ctx.theme.accent;
        let fill = if on {
            accent.alpha(0.22)
        } else if r.hovered {
            ui.surface.fill().fade(0.6)
        } else {
            Color::TRANSPARENT
        };
        let corners = ui.ctx.theme.corners(8.0, ground.size());
        ui.painter().fill(ground, corners, fill);
        let (name, y) = (self.label(row), line.center().y);
        let icon = if row.is_dir { "folder" } else { files::icon(name) };
        if let Some(i) = program_icon(ui.ctx, icon, 20.0) {
            ui.painter().image(Rect::from_center_size(vec2(line.min.x + 22.0, y), Vec2::splat(20.0)), 0.0, i);
        }
        let style = ui.ctx.theme.body().max_lines(1);
        let quiet = ui.surface.secondary();
        let size = ui.layout_text(&files::size(row.size), &style, None);
        ui.painter().text(vec2(line.max.x - 12.0 - size.size.x, y - 0.5 * size.size.y), &size, quiet);
        let bar = (line.width() * 0.22).min(180.0);
        let track = rect(line.max.x - 96.0 - bar, y - 4.0, bar, 8.0);
        let all = self.rows.first().map_or(1, |r| r.size).max(1);
        let ink = ui.surface.fill();
        ui.painter().fill(track, Corners::Capsule, ink);
        let long = (bar * (row.size as f64 / all as f64) as f32).max(if row.size > 0 { 3.0 } else { 0.0 });
        ui.painter().fill(rect(track.min.x, track.min.y, long, 8.0), Corners::Capsule, Self::color(i));
        let words = if self.flat == 1 && row.way.len() > 1 { format!("{name}  ·  {}", row.way[..row.way.len() - 1].join("/")) } else { name.to_owned() };
        let words = ui.layout_text(&words, &style, Some((track.min.x - line.min.x - 52.0).max(20.0)));
        let ink = ui.surface.text();
        ui.painter().text(vec2(line.min.x + 40.0, y - 0.5 * words.size.y), &words, ink);
        ui.describe(|| AccessNode::new(id, Role::ListItem, line, format!("{name}, {}", files::size(row.size))).selected(on));
        self.answer(ui, &r, i)
    }

    /// The map above and the list below, or next to each other where there is room.
    fn show(&mut self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        let all = ui.area().shrink(12.0);
        let height = ui.ctx.theme.control_height;
        ui.at(ui.id().with("top"), rect(all.min.x, all.min.y, all.width(), height), |ui| {
            ui.row(|ui| {
                let names = [tr("Folder"), tr("Largest files")];
                let mut flat = self.flat;
                ui.add(Segmented::new(&mut flat, &names).width((all.width() * 0.5).clamp(170.0, 260.0)));
                if flat != self.flat {
                    self.flat = flat;
                    self.fill();
                }
                let node = self.root.as_ref().and_then(|r| r.at(&self.way));
                let (size, n) = if self.flat == 1 {
                    (self.rows.iter().map(|r| r.size).sum(), self.rows.len())
                } else {
                    node.map_or((0, 0), |n| (n.size, n.files as usize))
                };
                let words = format!("{} · {}", files::size(size), count(n));
                ui.row_right(|ui| {
                    ui.secondary(words);
                    if self.moves {
                        ui.spinner();
                    }
                });
            });
        });
        let mut top = all.min.y + height + 8.0;
        if self.flat == 0 {
            let names: Vec<&str> = std::iter::once(::files::names::name_of(&self.path))
                .map(|n| if n.is_empty() { "/" } else { n })
                .chain(self.way.iter().map(String::as_str))
                .collect();
            let at = ui.at(ui.id().with("way"), rect(all.min.x, top, all.width(), height), |ui| ui.breadcrumbs(&names)).inner;
            act = at.map(|i| Act::Go(self.way[..i].to_vec()));
            top += height + 6.0;
        }
        let mut hints = Vec::new();
        if self.stopped {
            hints.push(tr("Stopped before the end, so some of it is missing.").to_owned());
        }
        if self.closed > 0 {
            hints.push(format!("{}: {}", tr("Folders that could not be read"), self.closed));
        }
        if !hints.is_empty() {
            let r = ui.at(ui.id().with("hint"), rect(all.min.x, top, all.width(), 30.0), |ui| ui.caption(hints.join(" ")));
            top = r.rect.max.y + 6.0;
        }
        if self.rows.is_empty() {
            ui.at(ui.id().with("nothing"), Rect::from_min_max(vec2(all.min.x, top), all.max), |ui| {
                kit::empty(ui, icons::FOLDER_OPEN, tr("This folder is empty"), tr("Nothing takes space here."), None);
            });
            return act;
        }
        let (tall, wide) = (all.max.y - top, all.width());
        let beside = wide >= 900.0;
        let area = if beside { rect(all.min.x, top, (wide * 0.58).round(), tall) } else { rect(all.min.x, top, wide, (tall * 0.5).max(60.0)) };
        act = ui.at(ui.id().with("map"), area, |ui| self.map(ui, area)).inner.or(act);
        let from = if beside { vec2(area.max.x + 12.0, top) } else { vec2(all.min.x, area.max.y + 8.0) };
        // The list goes to the edge of the window, as it scrolls.
        let list = Rect::from_min_max(from, vec2(all.max.x, all.max.y + 12.0));
        let line = (ui.ctx.theme.body_size * 2.5).round();
        ui.at(ui.id().with(("list", self.flat, &self.way)), list, |ui| {
            ui.spacing = 0.0;
            let scroll = Scroll::vertical().id("rows").height(list.height()).insets(0.0, 80.0);
            if let Some(i) = self.chosen.filter(|_| std::mem::take(&mut self.reveal)) {
                let (now, y) = (scroll.offset(ui).y, i as f32 * line);
                let to = now.min(y).max(y + line + 70.0 - list.height()).max(0.0);
                scroll.scroll_to(ui, vec2(0.0, to));
            }
            scroll.show_rows(ui, line, self.rows.len(), |ui, range| {
                for i in range {
                    let place = ui.allocate(vec2(ui.available_width(), line));
                    if let Some(a) = self.line(ui, i, place) {
                        act = Some(a);
                    }
                }
            });
        });
        act
    }

    fn shelf(&self, ui: &mut Ui) -> Option<Act> {
        let row = self.chosen.and_then(|i| self.rows.get(i));
        let mut act = None;
        kit::shelf(ui, row.is_some(), |ui| {
            if ui.add(Button::new(tr("Open")).icon(icons::FOLDER_OPEN).plain().small()).clicked {
                act = Some(Act::Open);
            }
            if ui.add(Button::icon_only(icons::FOLDER).plain().small()).tooltip(ui, tr("Show in Files")).clicked {
                act = Some(Act::Show);
            }
            if row.is_some_and(|r| self.movable(r)) && ui.add(Button::icon_only(icons::TRASH).plain().small()).tooltip(ui, tr("Move to Trash (Del)")).clicked {
                act = Some(Act::Trash);
            }
        });
        act
    }

    fn progress(&self, ui: &mut Ui, w: &Watch) {
        let (bytes, n, at) = w.at.lock().map_or((0, 0, String::new()), |a| a.clone());
        ui.ctx.request_repaint_after(Duration::from_millis(150));
        let all = ui.area();
        let place = Rect::from_center_size(all.center(), vec2((all.width() - 32.0).min(340.0), 150.0));
        ui.at(ui.id().with("progress"), place, |ui| {
            ui.row_centered(|ui| ui.spinner());
            let lines = [format!("{} · {}", files::size(bytes), count(n as usize)), at];
            for (i, l) in lines.iter().enumerate() {
                let style = if i == 0 { ui.ctx.theme.body().weight(Weight::Semibold) } else { ui.ctx.theme.caption() };
                let words = ui.layout_text(l, &style.max_lines(1), Some(place.width()));
                let line = ui.allocate(vec2(place.width(), words.size.y));
                let ink = if i == 0 { ui.surface.text() } else { ui.surface.secondary() };
                ui.painter().text_centered(line, &words, ink, 1.0);
            }
            if ui.row_centered(|ui| ui.button(tr("Stop")).clicked).inner {
                w.stop.store(true, Ordering::Relaxed);
            }
        });
    }
}

impl Program for Usage {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            for (icon, name, act) in [
                (icons::ARROW_UP, "Up (Backspace)", Act::Up),
                (icons::REFRESH, "Count again (F5)", Act::Again),
                (icons::FOLDER_OPEN, "Choose a folder (Ctrl+O)", Act::Ask),
            ] {
                let on = match act {
                    Act::Up => self.flat == 0 && !self.way.is_empty(),
                    Act::Again => self.watch.is_none(),
                    _ => true,
                };
                if ui.enabled(on, |ui| ui.add(Button::icon_only(icon).clear().small()).tooltip(ui, tr(name)).clicked) {
                    self.later = Some(act);
                }
            }
        });
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::KEY_DOWN && e.code == key::f(5) && ctx.has_keyboard() && self.watch.is_none() {
            self.later = Some(Act::Again);
            return true;
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui);
        if let Some(path) = ui.ctx.chosen_files("folder").and_then(|p| p.into_iter().next()) {
            (self.path, self.root, self.flat) = (path.to_string_lossy().into_owned(), None, 0);
            self.rows.clear();
            self.way.clear();
            self.scan();
        }
        if let Some(a) = self.later.take().or_else(|| self.keys(ui.ctx)) {
            self.act(ui, a);
        }
        let name = name_of(&self.path);
        ui.ctx.command(Command::SetTitle(format!("{} — {}", if name.is_empty() { "/" } else { name }, tr("Disk Usage"))));

        let act = if let Some(w) = self.watch.clone() {
            self.progress(ui, &w);
            None
        } else if self.root.is_some() {
            let act = self.show(ui);
            self.shelf(ui).or(act)
        } else {
            let button = Some(tr("Choose a folder"));
            kit::empty(ui, icons::PIE_CHART, tr("Disk Usage"), tr("Choose a folder to see what takes the space in it."), button).then_some(Act::Ask)
        };
        if let Some(a) = act {
            self.act(ui, a);
        }
        if let Some((title, text)) = self.wrong.clone() {
            let mut open = true;
            if ui.alert(&mut open, tr(title), &text, &[tr("OK")]).is_some() || !open {
                self.wrong = None;
            }
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let path = rt::args().into_iter().next().filter(|p| p.starts_with('/')).unwrap_or_else(|| "/home".into());
    let path = if path.len() > 1 { path.trim_end_matches('/').to_owned() } else { path };
    App::new("Disk Usage").size(760.0, 600.0).run_program(Usage::new(path));
}
