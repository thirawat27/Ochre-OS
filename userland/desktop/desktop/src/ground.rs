//! What lies behind the windows: the time, and the files on the desktop.

use std::sync::atomic::{AtomicBool, Ordering};

use ::files::trash::Trash;
use ::files::work::{self, Answer, Control, Work};
use ::files::{drops, names};
use abi::config;
use alovira::prelude::*;
use alovira::{Key, drag, files, icons, program_icon, waker};

use crate::Want;
use crate::menu::Line;
use crate::seam::text_on_picture;
use crate::state::State;

pub const FOLDER: &str = "/home/Desktop";
/// How far the time is from the side and from the bar.
pub const MARGIN: f32 = 40.0;

/// Files were put on the desktop or moved from it.
static HAS_NEWS: AtomicBool = AtomicBool::new(false);

pub struct Ground {
    /// Name, and whether it is a folder.
    files: Vec<(String, bool)>,
    selected: Option<usize>,
    /// Whether the picture is bright behind the files, and behind the time.
    bright: [bool; 2],
}

impl Ground {
    pub fn new() -> Self {
        if !rt::fs::exists(FOLDER) && std::fs::create_dir_all(FOLDER).is_err() {
            rt::println!("desktop: cannot make {FOLDER}");
        }
        Self { files: read(), selected: None, bright: brightness() }
    }

    /// The picture is another one.
    pub fn look_at_picture(&mut self) {
        self.bright = brightness();
    }

    /// Reads the folder again. Returns whether something changed.
    pub fn look(&mut self) -> bool {
        let files = read();
        let changed = files != self.files;
        if changed {
            (self.files, self.selected) = (files, None);
        }
        changed
    }

    pub fn new_folder(&mut self) {
        let name = tr("New folder").to_owned();
        let free = (1..100).map(|i| if i == 1 { name.clone() } else { format!("{name} {i}") }).find(|n| !self.files.iter().any(|f| f.0 == *n));
        if let Some(Err(e)) = free.map(|n| std::fs::create_dir(format!("{FOLDER}/{n}"))) {
            _ = rt::win::notify(tr("Cannot make a folder"), &e.to_string(), "");
        }
        self.look();
    }

    pub fn ui(&mut self, ui: &mut Ui, state: &State) -> Vec<Want> {
        if HAS_NEWS.swap(false, Ordering::AcqRel) {
            self.look();
        }
        let mut wants = Vec::new();
        let all = ui.ctx.screen();
        let id = ui.id();
        let empty = ui.interact(id.with("ground"), all, Sense::Click);
        if empty.pressed {
            self.selected = None;
        }
        let clock = clock();
        time(ui, state, all, self.bright[1], clock);
        let size = [0.0, 32.0, 48.0, 64.0][rt::config_get(config::DESK_ICONS).clamp(0, 3) as usize];
        let cell = vec2(size + 52.0, size + 56.0);
        let first = if crate::bar_is_at_top() { crate::bar_height() as f32 } else { 0.0 } + 16.0;
        // Files in columns, above the time if that is below them.
        let end = first + crate::bar_height() as f32 + if clock == LOWER_LEFT { 194.0 } else { 0.0 };
        let rows = ((all.height() - end) / cell.y).max(1.0) as usize;
        if size > 0.0 {
            self.keys(ui, rows as isize, &mut wants);
        }
        for (i, (name, is_folder)) in self.files.iter().enumerate().filter(|_| size > 0.0) {
            let at = vec2(16.0 + (i / rows) as f32 * cell.x, first + (i % rows) as f32 * cell.y);
            let place = Rect::from_min_size(at, cell);
            let r = ui.interact(id.with(name), place.shrink(2.0), ui.ctx.drag_sense());
            let on = self.selected == Some(i);
            let path = format!("{FOLDER}/{name}");
            let takes = *is_folder && ui.ctx.is_dragged_over::<drag::Files>(r.rect) && drops::effect(ui.ctx, &path).is_some();
            if takes {
                wants.extend(drops::take(ui.ctx, r.rect, &path).map(Want::Put));
            }
            let on = on || takes;
            if on || r.hovered {
                ui.painter().fill(r.rect, Corners::Round(10.0), Color::WHITE.alpha(if on { 0.26 } else { 0.12 }));
            }
            let icon = if *is_folder { "folder" } else { files::icon_of(&path) };
            if let Some(icon) = program_icon(ui.ctx, icon, size) {
                ui.painter().image(rect(place.center().x - 0.5 * size, place.min.y + 10.0, size, size), 0.0, icon);
            }
            let title =
                ui.layout_text(archive::app::stem(name).unwrap_or(name), &TextStyle::new(12.5).weight(Weight::Medium).max_lines(2), Some(cell.x - 12.0));
            let left = place.center().x - 0.5 * title.size.x;
            text_on_picture(ui, vec2(left, place.min.y + size + 14.0), &title, self.bright[0]);
            if r.pressed || r.secondary_clicked {
                self.selected = Some(i);
            }
            let far = r.pointer.is_some_and(|p| p.distance(ui.ctx.input.press_origin) > 6.0);
            if r.held && far && ui.ctx.may_lift() && ui.ctx.drag_source().is_none() {
                ui.ctx.start_drag(r.id, drag::Files(vec![path.clone()]));
            }
            if r.double_clicked {
                wants.push(open(&path, *is_folder));
            }
            if r.secondary_clicked
                && let Some(p) = r.pointer
            {
                let lines = vec![
                    Line::new(tr("Open"), open(&path, *is_folder)).icon(icons::CHEVRON_RIGHT),
                    Line::new(tr("Show in Files"), Want::Launch("/sys/apps/files".into(), vec![FOLDER.into()])).icon(icons::FOLDER),
                ];
                wants.push(Want::Menu((p.x as i32, p.y as i32), lines));
            }
        }
        wants.extend(drops::take(ui.ctx, all, FOLDER).map(Want::Put));
        if empty.secondary_clicked
            && let Some(p) = empty.pointer
        {
            let start = |app: &str, args: &[&str]| Want::Launch(format!("/sys/apps/{app}"), args.iter().map(|a| (*a).to_owned()).collect());
            let lines = vec![
                Line::new(tr("New folder"), Want::NewFolder).icon(icons::FOLDER),
                Line::new(tr("Open Files"), start("files", &[FOLDER])).icon(icons::CHEVRON_RIGHT),
                Line::new(tr("Open Terminal"), start("terminal", &[])).icon(icons::TERMINAL),
                Line::gap(),
                Line::new(tr("Personalize"), start("settings", &["look"])).icon(icons::PALETTE),
                Line::new(tr("Display settings"), start("settings", &["display"])).icon(icons::DISPLAY),
            ];
            wants.push(Want::Menu((p.x as i32, p.y as i32), lines));
        }
        wants
    }

    /// Arrows choose a file, and Enter opens it.
    fn keys(&mut self, ui: &mut Ui, rows: isize, wants: &mut Vec<Want>) {
        for (key, by) in [(Key::Down, 1), (Key::Up, -1), (Key::Right, rows), (Key::Left, -rows)] {
            if ui.ctx.input.take_key(key) && !self.files.is_empty() {
                let last = self.files.len() as isize - 1;
                self.selected = Some(self.selected.map_or(0, |s| (s as isize + by).clamp(0, last) as usize));
            }
        }
        if ui.ctx.input.take_key(Key::Enter)
            && let Some((name, is_folder)) = self.selected.and_then(|i| self.files.get(i))
        {
            wants.push(open(&format!("{FOLDER}/{name}"), *is_folder));
        }
    }
}

/// Copies or moves files that were dropped, while the desktop goes on. A name that is taken gets a
/// number: here is no place for a question.
pub fn put(work: Work) {
    std::thread::spawn(move || {
        let out = work::run(&work, &Trash::default(), &mut Control::default(), &mut |_| (Answer::KeepBoth, true));
        if let Some((path, e)) = out.errors.first() {
            let more = if out.errors.len() > 1 { format!(" … {} {}", out.errors.len() - 1, tr("more")) } else { String::new() };
            _ = rt::win::notify(tr("Not everything was copied or moved"), &format!("{}: {}{more}", names::name_of(path), names::why(*e)), "");
        }
        HAS_NEWS.store(true, Ordering::Release);
        waker().wake();
    });
}

fn open(path: &str, is_folder: bool) -> Want {
    if is_folder { Want::Launch("/sys/apps/files".into(), vec![path.into()]) } else { Want::OpenFile(path.into()) }
}

fn brightness() -> [bool; 2] {
    let picture = alovira::wallpaper();
    let clock = match clock() {
        MIDDLE => rect(0.35, 0.3, 0.3, 0.3),
        UPPER_RIGHT => rect(0.75, 0.05, 0.2, 0.15),
        _ => rect(0.05, 0.8, 0.2, 0.15),
    };
    let shade = 1.0 - rt::config_get(config::PICTURE_DIM) as f32 / 100.0;
    [rect(0.0, 0.0, 0.25, 0.7), clock].map(|part| picture.as_ref().is_some_and(|p| p.brightness(part) * shade > 0.62))
}

fn read() -> Vec<(String, bool)> {
    let mut all: Vec<(String, bool)> = rt::fs::read_dir(FOLDER).unwrap_or_default().iter().map(|d| (d.name().to_owned(), d.is_dir != 0)).collect();
    all.retain(|f| !f.0.starts_with('.'));
    all.sort_by(|a, b| (!a.1, a.0.to_lowercase()).cmp(&(!b.1, b.0.to_lowercase())));
    all
}

/// The places of [`config::DESK_CLOCK`].
pub const LOWER_LEFT: i64 = 1;
const MIDDLE: i64 = 2;
const UPPER_RIGHT: i64 = 3;

fn clock() -> i64 {
    rt::config_get(config::DESK_CLOCK)
}

/// The time and the day at a place of the screen.
pub fn time(ui: &mut Ui, state: &State, all: Rect, bright: bool, place: i64) {
    if place == 0 {
        return;
    }
    let day = state.time.day(&ui.ctx.theme.words.calendar);
    let day = ui.layout_text(&day, &TextStyle::new(20.0).weight(Weight::Semibold), None);
    let time = format!("{}:{}", state.time.hour(), state.time.minute());
    let time = ui.layout_text(&time, &TextStyle::new(88.0).weight(Weight::Bold), None);
    let bar = crate::bar_height() as f32;
    let (above, below) = if crate::bar_is_at_top() { (bar, 0.0) } else { (0.0, bar) };
    let high = day.size.y + 0.88 * time.size.y;
    // How much of the free width is before each line.
    let (share, bottom) = match place {
        MIDDLE => (0.5, all.center().y),
        UPPER_RIGHT => (1.0, all.min.y + above + 0.5 * MARGIN + high),
        _ => (0.0, all.max.y - below - MARGIN),
    };
    let x = |width: f32| all.min.x + MARGIN + share * (all.width() - 2.0 * MARGIN - width);
    text_on_picture(ui, vec2(x(day.size.x), bottom - day.size.y), &day, bright);
    // Figures have a side bearing that grows with their size.
    text_on_picture(ui, vec2(x(time.size.x) - 5.0 * (1.0 - 2.0 * share), bottom - high), &time, bright);
}
