//! Archives: looks into archives (zip, tar with gzip, xz or zstd, 7z), takes files out of them and makes new ones.
//!
//! From a terminal: `archives --list FILE`, `--extract FILE [DIR]`, `--create OUT FOLDER`. Files
//! starts it with `--new PATHS…` to pack what is chosen there.

mod ops;

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use abi::ev;
use alovira::context::Command;
use alovira::prelude::*;
use alovira::{FileDialog, files, icons, kit, program_icon, waker};

use ops::{Extracted, Item, Watch, parent};

/// What can be opened. The first ones can be made as well.
const ENDINGS: [&str; 9] = ["zip", "tar", "gz", "tgz", "xz", "txz", "zst", "tzst", "7z"];
const MADE: usize = 4;

fn log(s: &str) {
    rt::log(&format!("archives: {s}"));
}

/// Something in the folder of the archive that is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    /// The whole name in the archive.
    path: String,
    is_dir: bool,
    size: u64,
    /// How many files are in it, for a folder.
    files: usize,
    special: bool,
}

/// What lies right in a folder of the archive, folders first. Some archives do not list the
/// folders, so those are made up from the names in them.
fn rows_in(items: &[Item], folder: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut known = std::collections::HashMap::new();
    for i in items {
        let Some(rest) = (if folder.is_empty() { Some(i.name.as_str()) } else { i.name.strip_prefix(folder).and_then(|r| r.strip_prefix('/')) }) else {
            continue;
        };
        let (first, below) = rest.split_once('/').map_or((rest, false), |p| (p.0, true));
        if first.is_empty() {
            continue;
        }
        let path = if folder.is_empty() { first.to_owned() } else { format!("{folder}/{first}") };
        let at = *known.entry(path.clone()).or_insert_with(|| {
            rows.push(Row { path, is_dir: below || i.is_dir, size: 0, files: 0, special: i.special && !below });
            rows.len() - 1
        });
        rows[at].is_dir |= below;
        rows[at].size += i.size;
        rows[at].files += usize::from(!i.is_dir);
    }
    rows.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase())));
    rows
}

fn count(files: usize) -> String {
    if files == 1 { tr("1 file").into() } else { tr("{n} files").replace("{n}", &files.to_string()) }
}

/// Files and bytes in an archive, and how small it made them.
fn about(path: &str, items: &[Item]) -> String {
    let (files, size) = items.iter().filter(|i| !i.is_dir).fold((0, 0u64), |a, i| (a.0 + 1, a.1.saturating_add(i.size)));
    let all = format!("{}  ·  {}", count(files), files::size(size));
    match std::fs::metadata(path) {
        Ok(m) if m.len() < size => format!("{all}  ·  {}", tr("{size} packed").replace("{size}", &files::size(m.len()))),
        _ => all,
    }
}

enum News {
    Listed(String, Result<Vec<Item>, String>),
    Took(String, Result<Extracted, String>),
    Made(String, Result<usize, String>),
}

#[derive(Default)]
struct Opened {
    path: String,
    /// How much is in it, for the head of the window.
    about: String,
    items: Vec<Item>,
    folder: String,
    rows: Vec<Row>,
    chosen: BTreeSet<String>,
}

struct Archives {
    open: Option<Opened>,
    /// What went wrong, until the user has seen it.
    wrong: Option<String>,
    news: (Sender<News>, Receiver<News>),
    /// Work that runs, and what it is.
    busy: Option<(Arc<Watch>, &'static str)>,
    /// What will be packed, while the user gives a name.
    packs: Vec<String>,
    /// The folder that was filled last.
    made: Arc<Mutex<Option<String>>>,
    start: Vec<String>,
}

impl Archives {
    fn new(args: Vec<String>) -> Self {
        Self { open: None, wrong: None, news: channel(), busy: None, packs: Vec::new(), made: Arc::default(), start: args }
    }

    fn run(&mut self, what: &'static str, work: impl FnOnce(&Watch) -> News + Send + 'static) {
        let (watch, tell) = (Arc::new(Watch::default()), self.news.0.clone());
        self.busy = Some((watch.clone(), what));
        std::thread::spawn(move || {
            _ = tell.send(work(&watch));
            waker().wake();
        });
    }

    fn load(&mut self, path: String) {
        self.run("Opening", move |_| {
            let list = ops::list(&path);
            News::Listed(path, list)
        });
    }

    fn extract(&mut self, into: Option<String>) {
        let Some(o) = &self.open else { return };
        let (path, only) = (o.path.clone(), o.chosen.iter().cloned().collect::<Vec<_>>());
        self.run("Extracting", move |w| {
            let done = ops::extract(&path, into.as_deref(), &only, w);
            News::Took(path, done)
        });
    }

    /// Asks for the name of the new archive.
    fn ask_name(&mut self, ctx: &mut Context, paths: Vec<String>) {
        let Some(first) = paths.first() else { return };
        let name = first.trim_end_matches('/').rsplit('/').next().unwrap_or("archive");
        let folder = parent(first);
        let free = ops::fresh(&folder, if paths.len() == 1 { name } else { tr("Archive") }, ".zip");
        let file = free.rsplit('/').next().unwrap_or("archive.zip");
        ctx.choose_files(FileDialog::save("name").title(tr("New archive")).kind(tr("Archives"), &ENDINGS[..MADE]).starts_in(folder).file_name(file));
        self.packs = paths;
    }

    fn hear(&mut self, ui: &mut Ui) {
        while let Ok(news) = self.news.1.try_recv() {
            self.busy = None;
            match news {
                News::Listed(path, Ok(items)) => {
                    log(&format!("opened {path}, {} entries", items.len()));
                    self.open = Some(Opened { about: about(&path, &items), rows: rows_in(&items, ""), path, items, ..Opened::default() });
                }
                News::Took(_, Ok(x)) => {
                    log(&format!("extracted {} files to {} ({} skipped)", x.files, x.dir, x.skipped));
                    if x.skipped > 0 {
                        self.wrong = Some(format!("{} {}", x.skipped, tr("links or devices were left out.")));
                    }
                    if let Ok(mut m) = self.made.lock() {
                        *m = Some(x.dir);
                    }
                }
                News::Made(out, Ok(n)) => {
                    log(&format!("created {out} with {n} files"));
                    ui.toast_with(icons::CHECK, tr("The archive is ready"));
                    self.load(out);
                }
                News::Listed(path, Err(e)) | News::Took(path, Err(e)) => {
                    log(&format!("refused {path}: {e}"));
                    self.wrong = Some(tr(&e).to_owned());
                }
                News::Made(out, Err(e)) => {
                    log(&format!("refused to create {out}: {e}"));
                    self.wrong = Some(tr(&e).to_owned());
                }
            }
        }
    }

    /// What the user picked in the dialogs.
    fn chosen(&mut self, ctx: &mut Context) {
        let mut get = |name: &str| ctx.chosen_files(name).map(|all| all.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>());
        let first = |v: Option<Vec<String>>| v.and_then(|v| v.into_iter().next());
        let (open, to, name) = (first(get("open")), first(get("to")), get("name"));
        let packs = get("files").or_else(|| get("folder")).filter(|p| !p.is_empty());
        if let Some(path) = open {
            self.load(path);
        }
        if let Some(to) = to {
            self.extract(Some(to));
        }
        if let Some(paths) = packs {
            self.ask_name(ctx, paths);
        }
        if let Some(out) = first(name) {
            let paths = std::mem::take(&mut self.packs);
            self.run("Packing", move |w| {
                let made = ops::pack(&paths, &out, w);
                News::Made(out, made)
            });
        }
    }

    fn ask_open(ctx: &mut Context) {
        ctx.choose_files(FileDialog::open("open").title(tr("Open archive")).kind(tr("Archives"), &ENDINGS).starts_in("/home"));
    }

    fn go(&mut self, folder: String) {
        if let Some(o) = &mut self.open {
            o.rows = rows_in(&o.items, &folder);
            o.folder = folder;
            o.chosen.clear();
        }
    }

    fn keys(&mut self, ctx: &mut Context) {
        if !ctx.has_keyboard() || self.busy.is_some() || self.wrong.is_some() {
            return;
        }
        if ctx.input.take_shortcut('o') {
            Self::ask_open(ctx);
        }
        if ctx.input.take_shortcut('w') {
            ctx.command(Command::Close);
        }
        let Some(o) = &mut self.open else { return };
        if ctx.input.take_shortcut('a') {
            o.chosen = o.rows.iter().map(|r| r.path.clone()).collect();
        }
        if !o.chosen.is_empty() && ctx.take_escape() {
            o.chosen.clear();
        }
        let e = ctx.input.take_shortcut('e');
        let up = if ctx.input.take_key(alovira::Key::Backspace) && !o.folder.is_empty() {
            Some(o.folder.rsplit_once('/').map_or(String::new(), |p| p.0.to_owned()))
        } else {
            None
        };
        if e {
            o.chosen.clear();
            self.extract(None);
        }
        if let Some(up) = up {
            self.go(up);
        }
    }

    /// What the archive is, and the way to get everything out of it. Returns whether that is wanted.
    fn summary(&self, ui: &mut Ui) -> bool {
        let Some(o) = &self.open else { return false };
        let name = o.path.rsplit('/').next().unwrap_or_default();
        let label = tr("Extract all");
        let button = ui.layout_text(label, &TextStyle::new(14.0).weight(Weight::Semibold), None).size.x + 60.0;
        let mut wants = false;
        ui.row(|ui| {
            ui.spacing = 12.0;
            let place = ui.allocate(Vec2::splat(40.0));
            kit::badge(ui, place.center(), 40.0, icons::ARCHIVE, kit::CLAY);
            let room = (ui.available_width() - button - 12.0).max(60.0);
            ui.column(room, |ui| {
                ui.spacing = 2.0;
                let (title, small) = (ui.ctx.theme.body().weight(Weight::Bold).max_lines(1), ui.ctx.theme.caption().max_lines(2));
                let (ink, quiet) = (ui.surface.text(), ui.surface.secondary());
                ui.text(name, &title, ink);
                ui.text(&o.about, &small, quiet);
            });
            ui.row_right(|ui| {
                wants = ui.add(Button::new(label).icon(icons::FOLDER_OPEN).prominent().id("all")).tooltip(ui, tr("Extract all (Ctrl+E)")).clicked;
            });
        });
        wants
    }

    /// The way to the folder that is shown, and what is in it.
    fn list(&mut self, ui: &mut Ui) {
        let mut head = ui.available().shrink(12.0);
        let top = ui.at(ui.id().with("summary"), head, |ui| self.summary(ui));
        head.min.y = top.rect.max.y + 10.0;
        if top.inner {
            if let Some(o) = &mut self.open {
                o.chosen.clear();
            }
            return self.extract(None);
        }
        let Some(o) = &mut self.open else { return };
        let name = o.path.rsplit('/').next().unwrap_or_default();
        let mut go = None;
        ui.at(ui.id().with("list"), head, |ui| {
            let names: Vec<&str> = std::iter::once(name).chain(o.folder.split('/').filter(|p| !p.is_empty())).collect();
            if let Some(i) = ui.breadcrumbs(&names) {
                go = Some(names[1..=i].join("/"));
            }
            if o.rows.is_empty() {
                kit::empty(ui, icons::ARCHIVE, tr("Nothing in here"), tr("This folder of the archive is empty."), None);
                return;
            }
            let height = (ui.ctx.theme.body_size * 2.6).round();
            Scroll::vertical().id(("rows", &o.path, &o.folder)).insets(0.0, 76.0).show_rows(ui, height, o.rows.len(), |ui, range| {
                ui.spacing = 0.0;
                for r in &o.rows[range] {
                    let line = ui.allocate(vec2(ui.available_width(), height));
                    if let Some(to) = row(ui, line, r, &mut o.chosen) {
                        go = Some(to);
                    }
                }
            });
        });
        if let Some(to) = go {
            self.go(to);
            ui.ctx.request_repaint();
        }
    }

    fn shelf(&mut self, ui: &mut Ui) {
        let Some(o) = &mut self.open else { return };
        let (n, folder) = (o.chosen.len(), parent(&o.path));
        let (mut here, mut to, mut none) = (false, false, false);
        kit::shelf(ui, n > 0 && self.busy.is_none(), |ui| {
            ui.space(6.0);
            ui.secondary(format!("{n}"));
            here = ui.add(Button::new(tr("Extract")).icon(icons::FOLDER_OPEN).plain().small()).clicked;
            to = ui.add(Button::new(tr("Extract to…")).plain().small()).clicked;
            none = ui.add(Button::icon_only(icons::CLOSE).plain().small()).tooltip(ui, tr("Choose none")).clicked;
        });
        if none {
            o.chosen.clear();
        } else if here {
            self.extract(None);
        } else if to {
            ui.ctx.choose_files(FileDialog::folder("to").title(tr("Extract to…")).starts_in(folder));
        }
    }
}

/// One line of the list. A click chooses a file and goes into a folder, and the box chooses both.
fn row(ui: &mut Ui, line: Rect, r: &Row, chosen: &mut BTreeSet<String>) -> Option<String> {
    let id = ui.id().with(("row", &r.path));
    let whole = ui.interact(id, line, Sense::Click);
    let box_at = Rect::from_center_size(vec2(line.min.x + 20.0, line.center().y), Vec2::splat(18.0));
    let tick = ui.interact(id.with("box"), box_at.expand2(vec2(9.0, 7.0)), Sense::Click);
    ui.focusable(&whole);
    let on = chosen.contains(&r.path);
    let accent = ui.ctx.theme.accent;
    let ground = line.shrink(1.0);
    let corners = ui.ctx.theme.corners(8.0, ground.size());
    let fill = if on {
        accent.alpha(0.2)
    } else if whole.hovered || tick.hovered {
        ui.surface.fill().fade(0.6)
    } else {
        Color::TRANSPARENT
    };
    ui.painter().fill(ground, corners, fill);
    if on {
        ui.painter().fill(box_at, Corners::Round(5.0), accent);
        ui.painter().icon(box_at.center(), 13.0, icons::CHECK, accent.contrasting());
    } else {
        let edge = ui.surface.tertiary();
        ui.painter().stroke(box_at, Corners::Round(5.0), 1.0, edge);
    }
    let name = r.path.rsplit('/').next().unwrap_or(&r.path);
    let icon = if r.is_dir { "folder" } else { files::icon(name) };
    if let Some(i) = program_icon(ui.ctx, icon, 20.0) {
        ui.painter().image(Rect::from_center_size(vec2(line.min.x + 50.0, line.center().y), Vec2::splat(20.0)), 0.0, i);
    }
    let style = ui.ctx.theme.body().max_lines(1);
    let (ink, quiet) = (ui.surface.text(), ui.surface.secondary());
    let size = match () {
        () if r.special => tr("link").to_owned(),
        // The number of files goes first when there is little room.
        () if r.is_dir && line.width() > 380.0 => format!("{}  ·  {}", count(r.files), files::size(r.size)),
        () => files::size(r.size),
    };
    let size = ui.layout_text(&size, &style, None);
    ui.painter().text(vec2(line.max.x - 12.0 - size.size.x, line.center().y - 0.5 * size.size.y), &size, quiet);
    let words = ui.layout_text(name, &style, Some((line.width() - 98.0 - size.size.x).max(20.0)));
    ui.painter().text(vec2(line.min.x + 68.0, line.center().y - 0.5 * words.size.y), &words, ink);
    ui.focus_ring(id, ground, 8.0);
    ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::ListItem, line, name).selected(on));
    if whole.clicked && r.is_dir {
        return Some(r.path.clone());
    }
    if (whole.clicked || tick.clicked) && !chosen.remove(&r.path) {
        chosen.insert(r.path.clone());
    }
    None
}

impl Program for Archives {
    fn header(&mut self, ui: &mut Ui) {
        let free = self.busy.is_none();
        let (mut open, mut pack) = (false, None);
        ui.row_right(|ui| {
            ui.enabled(free, |ui| {
                open = ui.add(Button::icon_only(icons::FOLDER_OPEN).clear().small()).tooltip(ui, tr("Open archive (Ctrl+O)")).clicked;
                MenuButton::icon_only(icons::PLUS).name(tr("New archive")).menu_width(220.0).show(ui, |ui| {
                    if ui.add(MenuItem::new(tr("Pack a folder…")).icon(icons::FOLDER)).clicked {
                        pack = Some(FileDialog::folder("folder").title(tr("Pack a folder…")));
                    }
                    if ui.add(MenuItem::new(tr("Pack files…")).icon(icons::DOCUMENTS)).clicked {
                        pack = Some(FileDialog::open_many("files").title(tr("Pack files…")));
                    }
                });
            });
        });
        if open {
            Self::ask_open(ui.ctx);
        } else if let Some(d) = pack {
            ui.ctx.choose_files(d.starts_in("/home/Documents"));
        }
    }

    fn system_event(&mut self, _: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::CLOSE
            && let Some((w, _)) = &self.busy
        {
            w.stop.store(true, Ordering::Relaxed);
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        let start = std::mem::take(&mut self.start);
        match start.first().map(String::as_str) {
            Some("--new") => self.ask_name(ui.ctx, start[1..].to_vec()),
            Some(path) => self.load(path.to_owned()),
            None => {}
        }
        self.hear(ui);
        self.chosen(ui.ctx);
        self.keys(ui.ctx);
        let title =
            self.open.as_ref().map_or_else(|| tr("Archives").to_owned(), |o| format!("{} — {}", o.path.rsplit('/').next().unwrap_or_default(), tr("Archives")));
        ui.ctx.command(Command::SetTitle(title));

        let made = self.made.lock().ok().and_then(|m| m.clone());
        if let Some(dir) = made {
            let mut stays = true;
            let text = format!("{} {dir}", tr("Extracted to"));
            let shown = ui.padded(8.0, |ui| Banner::success(text).action(tr("Show in Files")).dismissible(&mut stays).show(ui)).inner;
            if shown {
                _ = rt::proc::spawn("files", &[&dir]);
            }
            if (shown || !stays)
                && let Ok(mut m) = self.made.lock()
            {
                *m = None;
            }
        }
        if let Some((w, what)) = &self.busy {
            let (part, all) = (w.part(), ui.area());
            let place = Rect::from_center_size(all.center(), vec2(260.0, 110.0));
            ui.ctx.request_repaint_after(std::time::Duration::from_millis(100));
            ui.at(ui.id().with("busy"), place, |ui| {
                ui.secondary(format!("{}…", tr(what)));
                ui.progress(part);
                if *what != "Opening" && ui.button(tr("Stop")).clicked {
                    w.stop.store(true, Ordering::Relaxed);
                }
            });
        } else if self.open.is_some() {
            self.list(ui);
            self.shelf(ui);
        } else if kit::empty(
            ui,
            icons::ARCHIVE,
            tr("No archive is open"),
            tr("Open an archive (zip, tar, 7z and others) to look inside, or pack files into a new one with the plus."),
            Some(tr("Open archive")),
        ) {
            Self::ask_open(ui.ctx);
        }
        if let Some(text) = self.wrong.clone() {
            let mut open = true;
            if ui.alert(&mut open, tr("Archives"), &text, &[tr("OK")]).is_some() || !open {
                self.wrong = None;
            }
        }
    }
}

/// The commands for a terminal. Returns the exit code.
fn command(args: &[String]) -> i32 {
    let arg = |i: usize| args.get(i).map(String::as_str);
    let refused = |f: &str, e: &str| {
        println!("archives: {e}");
        log(&format!("refused {f}: {e}"));
        1
    };
    match (arg(0), arg(1)) {
        (Some("--list"), Some(f)) => match ops::list(f) {
            Ok(list) => {
                for e in &list {
                    println!("{}\t{}{}", e.size, e.name, if e.is_dir { "/" } else { "" });
                }
                log(&format!("listed {} entries of {f}", list.len()));
                0
            }
            Err(e) => refused(f, &e),
        },
        (Some("--extract"), Some(f)) => match ops::extract(f, arg(2), &[], &Watch::default()) {
            Ok(x) => {
                println!("archives: {} files to {}", x.files, x.dir);
                log(&format!("extracted {} files to {} ({} skipped)", x.files, x.dir, x.skipped));
                0
            }
            Err(e) => refused(f, &e),
        },
        (Some("--create"), Some(out)) if args.len() > 2 => match ops::create(&args[2], out) {
            Ok(n) => {
                println!("archives: {n} files in {out}");
                log(&format!("created {out} with {n} files"));
                0
            }
            Err(e) => {
                println!("archives: {e}");
                log(&format!("refused to create {out}: {e}"));
                1
            }
        },
        _ => {
            println!("usage: archives [FILE] | --list FILE | --extract FILE [DIR] | --create OUT.zip|.tar|.tar.gz FOLDER");
            2
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a.starts_with("--") && a != "--new") {
        std::process::exit(command(&args));
    }
    App::new("Archives").size(720.0, 500.0).run_program(Archives::new(args));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_known_even_if_they_are_not_listed() {
        let item = |name: &str, size| Item { name: name.into(), is_dir: false, size, special: false };
        let items = [item("a/b/c.txt", 3), item("z.txt", 1), item("a/d.txt", 4)];
        let names = |f: &str| rows_in(&items, f).into_iter().map(|r| (r.path, r.is_dir, r.size)).collect::<Vec<_>>();
        assert_eq!(names(""), [("a".into(), true, 7), ("z.txt".into(), false, 1)]);
        assert_eq!(names("a"), [("a/b".into(), true, 3), ("a/d.txt".into(), false, 4)]);
        assert_eq!(rows_in(&items, "").iter().map(|r| r.files).collect::<Vec<_>>(), [2, 1]);
        assert!(names("a/b/c.txt").is_empty() && names("no").is_empty());
    }
}
