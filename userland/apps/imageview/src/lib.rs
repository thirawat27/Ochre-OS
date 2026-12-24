//! Photos: shows pictures and those next to them in the folder (`imageview [file]`).

mod view;

use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alovira::prelude::*;
use alovira::{Command, FileDialog, Key, files, icons, kit, waker};

use view::View;

const ENDINGS: [&str; 5] = ["png", "bmp", "jpg", "jpeg", "gif"];
/// Larger files are not read.
const MOST_BYTES: u64 = 256 << 20;
/// Pictures with longer sides are shown from a smaller copy, which is quick to draw.
const MOST_SIDE: u32 = 4096;
/// Seconds that a slideshow stays at a picture.
const STAY: f64 = 5.0;
/// Room at the bottom for the tools.
const TOOLS: f32 = 76.0;

/// A picture that was read.
struct Read {
    /// Its own size, not that of the copy that is shown.
    size: Vec2,
    copy: alovira::Picture,
    bytes: u64,
    changed: u64,
}

struct Shown {
    read: Read,
    image: ImageId,
}

type News = (usize, Result<Read, String>);

struct Photos {
    path: String,
    all: Vec<String>,
    shown: Option<Shown>,
    wrong: Option<String>,
    /// Number of the last picture that was asked for. Older answers do not count.
    asked: usize,
    reading: bool,
    news: (Sender<News>, Receiver<News>),
    view: View,
    /// When the slideshow goes on.
    slides: Option<f64>,
    details: bool,
    title: String,
}

fn read(path: &str) -> Result<Read, String> {
    let stat = rt::fs::stat(path).map_err(|e| format!("{}: {}", tr("Cannot read the picture"), abi::err::name(e)))?;
    if stat.size > MOST_BYTES {
        return Err(tr("The picture is too large.").into());
    }
    let file = std::fs::read(path).map_err(|e| format!("{}: {e}", tr("Cannot read the picture")))?;
    let i = image::decode(&file).map_err(|e| match e {
        image::Error::TooLarge => tr("The picture is too large."),
        _ => tr("Unsupported or damaged image"),
    })?;
    let size = vec2(i.width as f32, i.height as f32);
    let small = i.width.max(i.height) as f32 / MOST_SIDE as f32;
    let i = if small > 1.0 { i.scaled(((size.x / small) as u32).max(1), ((size.y / small) as u32).max(1)) } else { i };
    let clear = i.pixels.iter().any(|p| p >> 24 != 255);
    let cell = (i.width.max(i.height) / 80).max(4);
    let mut rgba = Vec::with_capacity(i.pixels.len() * 4);
    for (n, p) in i.pixels.iter().enumerate() {
        let [a, r, g, b] = p.to_be_bytes();
        if clear {
            // Squares show where one can look through.
            let (x, y) = (n as u32 % i.width / cell, n as u32 / i.width / cell);
            let ground = if (x + y) % 2 == 0 { 255u32 } else { 214 };
            let mix = |v: u8| ((u32::from(v) * u32::from(a) + ground * (255 - u32::from(a))) / 255) as u8;
            rgba.extend([mix(r), mix(g), mix(b), 255]);
        } else {
            rgba.extend([r, g, b, 255]);
        }
    }
    Ok(Read { size, copy: alovira::Picture { width: i.width, height: i.height, rgba }, bytes: stat.size, changed: stat.mtime })
}

/// Local time for one of the clock of the computer.
fn local(time: u64) -> u64 {
    time.saturating_add_signed(rt::config_get(abi::config::TZ_OFFSET) * 60)
}

fn is_picture(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| ENDINGS.iter().any(|w| w.eq_ignore_ascii_case(e)))
}

/// The pictures in the folder of one, by name.
fn neighbors(path: &str) -> Vec<String> {
    let folder = Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let files = files.filter(|e| e.file_type().is_ok_and(|t| !t.is_dir())).filter_map(|e| e.file_name().into_string().ok());
    let mut all: Vec<String> = files.filter(|n| is_picture(n)).map(|n| format!("{}/{n}", folder.display()).replace("//", "/")).collect();
    all.sort_by_key(|p| p.to_lowercase());
    all
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Photos {
    fn open(&mut self, path: &str) {
        self.path = path.to_owned();
        self.asked += 1;
        self.reading = true;
        let (path, number, tell) = (path.to_owned(), self.asked, self.news.0.clone());
        std::thread::spawn(move || {
            _ = tell.send((number, read(&path)));
            waker().wake();
        });
    }

    fn go(&mut self, by: isize) {
        self.all = neighbors(&self.path);
        if self.all.len() > 1 {
            let now = self.all.iter().position(|p| *p == self.path).unwrap_or(0);
            let next = self.all[view::step(now, by, self.all.len())].clone();
            self.open(&next);
        }
        if self.slides.is_some() {
            self.slides = Some(f64::INFINITY);
        }
    }

    fn hear(&mut self, ctx: &mut Context) {
        while let Ok((number, got)) = self.news.1.try_recv() {
            if number != self.asked {
                continue;
            }
            if let Some(old) = self.shown.take().map(|s| s.image) {
                ctx.remove_image(old);
            }
            self.reading = false;
            self.view = View::default();
            self.wrong = None;
            match got {
                Ok(read) => {
                    let c = &read.copy;
                    let image = ctx.add_image(c.width, c.height, c.rgba.clone());
                    if image.is_none() {
                        self.wrong = Some(tr("The picture is too large.").into());
                    }
                    self.shown = image.map(|image| Shown { read, image });
                }
                Err(e) => self.wrong = Some(e),
            }
            self.all = neighbors(&self.path);
            if self.slides.is_some() {
                self.slides = Some(ctx.time() + STAY);
            }
        }
        let title = match (&self.shown, self.path.is_empty()) {
            (_, true) => tr("Photos").to_owned(),
            (Some(s), _) => format!("{} ({}×{})", name_of(&self.path), s.read.size.x, s.read.size.y),
            _ => name_of(&self.path).to_owned(),
        };
        if title != self.title {
            ctx.command(Command::SetTitle(title.clone()));
            self.title = title;
        }
    }

    fn turn(&mut self, ctx: &mut Context, times: usize) {
        let Some(s) = &mut self.shown else { return };
        for _ in 0..times {
            let c = &mut s.read.copy;
            c.rgba = view::turned(c.width, c.height, &c.rgba);
            (c.width, c.height) = (c.height, c.width);
            s.read.size = vec2(s.read.size.y, s.read.size.x);
        }
        let c = &s.read.copy;
        ctx.update_image(s.image, c.width, c.height, c.rgba.clone());
        self.view = View::default();
    }

    fn choose(&self, ctx: &mut Context) {
        let folder = Path::new(&self.path).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("/home/Pictures"));
        ctx.choose_files(FileDialog::open("picture").title(tr("Open")).kind(tr("Pictures"), &ENDINGS).starts_in(folder));
    }

    fn slideshow(&mut self, ctx: &Context) {
        self.slides = if self.slides.is_some() { None } else { Some(ctx.time() + STAY) };
        self.view = View::default();
    }

    fn wallpaper(&self, ui: &mut Ui) {
        // The same place as in Settings, and the number for a picture of the user.
        let done = std::fs::copy(&self.path, "/home/wallpaper.png").map_err(|e| e.to_string());
        let done = done.and_then(|_| rt::settings::set("wallpaper", 100).map_err(|e| abi::err::name(e).to_string()));
        match done {
            Ok(()) => ui.toast_with(icons::CHECK, tr("The picture is now behind the desktop")),
            Err(e) => ui.toast_with(icons::WARNING, format!("{}: {e}", tr("Cannot keep the picture"))),
        }
    }

    /// Where the whole picture has to fit.
    fn room(&self, all: Rect) -> Rect {
        if self.slides.is_some() { all } else { Rect::from_min_max(all.min + Vec2::splat(12.0), all.max - vec2(12.0, TOOLS)) }
    }

    fn zoom(&mut self, by: f32, at: Vec2, room: Rect) {
        if let Some(s) = &self.shown {
            let size = s.read.size;
            self.view.zoom_to(self.view.scale(size, room) * by, at, size, room);
        }
    }

    fn own_size(&mut self, at: Vec2, room: Rect) {
        if let Some(s) = &self.shown {
            self.view.zoom_to(1.0, at, s.read.size, room);
        }
    }

    fn keys(&mut self, ui: &mut Ui, room: Rect) {
        if !ui.ctx.has_keyboard() {
            return;
        }
        if ui.ctx.input.take_shortcut('o') {
            self.choose(ui.ctx);
        }
        if ui.ctx.input.take_shortcut('0') {
            self.view = View::default();
        }
        if ui.ctx.input.modifiers.command || ui.ctx.input.modifiers.alt {
            return;
        }
        let taken = ui.ctx.wants_keyboard();
        for k in [Key::Left, Key::PageUp, Key::Right, Key::PageDown] {
            if ui.ctx.input.take_key(k) {
                self.go(if matches!(k, Key::Left | Key::PageUp) { -1 } else { 1 });
            }
        }
        if !taken && ui.ctx.input.take_key(Key::Space) {
            self.go(1);
        }
        // The second letter of each is on the same key of a Thai keyboard.
        let mut key = |a: char, b: char| ui.ctx.input.take_key(Key::Char(a)) || ui.ctx.input.take_key(Key::Char(b));
        let (more, less, own) = (key('=', 'ช') || key('+', '+'), key('-', 'ข'), key('0', 'จ'));
        let (turn, slides, details) = (key('r', 'พ'), key('s', 'ห'), key('i', 'ร'));
        if more {
            self.zoom(1.25, room.center(), room);
        }
        if less {
            self.zoom(0.8, room.center(), room);
        }
        if own {
            self.own_size(room.center(), room);
        }
        if turn {
            self.turn(ui.ctx, 1);
        }
        if slides && self.all.len() > 1 {
            self.slideshow(ui.ctx);
        }
        self.details |= details && self.shown.is_some();
        if ui.ctx.take_escape() {
            if self.slides.take().is_none() {
                ui.ctx.command(Command::Close);
            }
        }
    }

    /// What can be done with the picture. Both menus have it.
    fn menu(&mut self, ui: &mut Ui, room: Rect) {
        let there = self.shown.is_some();
        if ui.add(MenuItem::new(tr("Open")).icon(icons::FOLDER_OPEN).shortcut("Ctrl+O")).clicked {
            self.choose(ui.ctx);
        }
        ui.enabled(there, |ui| {
            if ui.add(MenuItem::new(tr("Fit")).icon(icons::MAXIMIZE).shortcut("Ctrl+0")).clicked {
                self.view = View::default();
            }
            if ui.add(MenuItem::new(tr("Actual size")).icon(icons::PHOTO).shortcut("0")).clicked {
                self.own_size(room.center(), room);
            }
            if ui.add(MenuItem::new(tr("Rotate")).icon(icons::REFRESH).shortcut("R")).clicked {
                self.turn(ui.ctx, 1);
            }
            if ui.add(MenuItem::new(tr("Rotate left")).icon(icons::ROTATE_LEFT)).clicked {
                self.turn(ui.ctx, 3);
            }
            ui.separator();
            if ui.add(MenuItem::new(tr("Use as wallpaper")).icon(icons::DISPLAY)).clicked {
                self.wallpaper(ui);
            }
            if ui.add(MenuItem::new(tr("Details")).icon(icons::INFO).shortcut("I")).clicked {
                self.details = true;
            }
        });
    }

    fn tools(&mut self, ui: &mut Ui, room: Rect) {
        let several = self.all.len() > 1;
        let button = |ui: &mut Ui, on: bool, icon: Icon, tip: &str| ui.enabled(on, |ui| ui.add(Button::icon_only(icon).plain()).tooltip(ui, tip).clicked);
        if button(ui, several, icons::CHEVRON_LEFT, tr("Previous")) {
            self.go(-1);
        }
        let there = self.shown.is_some();
        if button(ui, there, icons::ZOOM_OUT, tr("Zoom out")) {
            self.zoom(0.8, room.center(), room);
        }
        let scale = self.shown.as_ref().map_or(1.0, |s| self.view.scale(s.read.size, room));
        let fit = self.view.is_fit();
        let percent = Button::new(format!("{}%", (scale * 100.0).round().max(1.0))).id("percent").plain().width(62.0);
        if ui.enabled(there, |ui| ui.add(percent).tooltip(ui, if fit { tr("Actual size") } else { tr("Fit") }).clicked) {
            if fit { self.own_size(room.center(), room) } else { self.view = View::default() }
        }
        if button(ui, there, icons::ZOOM_IN, tr("Zoom in")) {
            self.zoom(1.25, room.center(), room);
        }
        if button(ui, there, icons::REFRESH, tr("Rotate")) {
            self.turn(ui.ctx, 1);
        }
        if button(ui, several, icons::CHEVRON_RIGHT, tr("Next")) {
            self.go(1);
        }
    }

    fn about(&mut self, ui: &mut Ui) {
        let Some(s) = &self.shown else { return };
        let year = ui.ctx.theme.words.calendar.year_offset;
        let (y, m, d, h, min, _) = rt::time::civil(local(s.read.changed));
        let folder = Path::new(&self.path).parent().map_or(String::new(), |p| p.display().to_string());
        let rows = [
            ("Name", name_of(&self.path).to_owned()),
            ("Folder", folder),
            ("Dimensions", format!("{} × {}", s.read.size.x, s.read.size.y)),
            ("Size", files::size(s.read.bytes)),
            ("Modified", format!("{d:02}/{m:02}/{} {h:02}:{min:02}", y + year)),
        ];
        let width = (ui.area().width() - 40.0).min(400.0);
        let mut open = self.details;
        ui.modal("details", &mut open, width, |ui| {
            ui.subheading(tr("Details"));
            for (name, value) in rows {
                ui.caption(tr(name));
                ui.label(value);
            }
        });
        self.details = open;
    }
}

impl Program for Photos {
    fn header(&mut self, ui: &mut Ui) {
        if self.all.len() > 1 && !kit::is_narrow(ui) {
            let now = self.all.iter().position(|p| *p == self.path).unwrap_or(0);
            ui.secondary(format!("{} / {}", now + 1, self.all.len()));
        }
        let room = self.room(ui.ctx.screen());
        ui.row_right(|ui| {
            if self.all.len() > 1 {
                let (icon, tip) = if self.slides.is_some() { (icons::PAUSE, tr("Stop the slideshow")) } else { (icons::PLAY, tr("Slideshow")) };
                if ui.add(Button::icon_only(icon).id("slides")).tooltip(ui, tip).clicked {
                    self.slideshow(ui.ctx);
                }
            }
            if ui.add(Button::icon_only(icons::FOLDER_OPEN)).tooltip(ui, tr("Open")).clicked {
                self.choose(ui.ctx);
            }
            MenuButton::icon_only(Icon::More).name(tr("More")).menu_width(230.0).show(ui, |ui| self.menu(ui, room));
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if let Some(file) = ui.ctx.chosen_files("picture").and_then(|f| f.into_iter().next()) {
            self.open(&file.to_string_lossy());
        }
        self.hear(ui.ctx);
        let all = ui.area();
        let room = self.room(all);
        self.keys(ui, room);
        if let Some(at) = self.slides {
            let left = at - ui.ctx.time();
            if left <= 0.0 {
                self.go(1);
            } else if left.is_finite() {
                ui.ctx.request_repaint_after(Duration::from_secs_f64(left));
            }
        }
        if self.path.is_empty() {
            if kit::empty(ui, icons::PHOTO, tr("No picture is open"), tr("Open one to see it, and the others in its folder."), Some(tr("Open"))) {
                self.choose(ui.ctx);
            }
            return;
        }
        let id = ui.id().with("picture");
        let r = ui.interact(id, all, Sense::Drag);
        if let Some(s) = &self.shown {
            let size = s.read.size;
            if r.held && r.delta != Vec2::ZERO {
                self.view.move_by(r.delta, size, room);
            }
            if !self.view.is_fit() {
                ui.ctx.set_cursor(Cursor::Grab);
            }
            let turned = ui.ctx.wheel(id, all, false, true).y;
            let at = r.pointer.unwrap_or(room.center());
            if turned != 0.0 {
                self.zoom(1.15f32.powf(turned / 56.0), at, room);
            }
            if r.double_clicked {
                if self.view.is_fit() { self.own_size(at, room) } else { self.view = View::default() }
            }
        }
        r.context_menu(ui, |ui| self.menu(ui, room));
        if let Some(Shown { read, image }) = &self.shown {
            let place = self.view.place(read.size, room).snap(ui.ctx.pixels_per_point());
            let dark = ui.ctx.theme.dark;
            ui.painter().shadow(place, 0.0, 16.0, Color::BLACK.alpha(if dark { 0.5 } else { 0.2 }));
            ui.painter().image(place, 0.0, *image);
        }
        if let Some(e) = &self.wrong {
            let text = format!("{}\n{e}", name_of(&self.path));
            if kit::empty(ui, icons::PHOTO_OFF, tr("The picture cannot be shown"), &text, Some(tr("Open another one"))) {
                self.choose(ui.ctx);
            }
        }
        if self.reading && self.shown.is_none() && self.wrong.is_none() {
            ui.at(id.with("reading"), Rect::from_center_size(all.center(), vec2(24.0, 24.0)), |ui| _ = ui.spinner());
        }
        kit::shelf(ui, self.slides.is_none(), |ui| self.tools(ui, room));
        self.about(ui);
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let mut p = Photos {
        path: String::new(),
        all: Vec::new(),
        shown: None,
        wrong: None,
        asked: 0,
        reading: false,
        news: channel(),
        view: View::default(),
        slides: None,
        details: false,
        title: String::new(),
    };
    if let Some(path) = std::env::args().nth(1) {
        p.open(&path);
    }
    App::new("Photos").size(980.0, 680.0).run_program(p);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_known_by_their_ending() {
        assert!(is_picture("A.PNG") && is_picture("a.b.jpeg"));
        assert!(!is_picture("png") && !is_picture("a.txt"));
        assert_eq!(name_of("/home/ก.png"), "ก.png");
    }
}
