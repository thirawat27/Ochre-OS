//! SVG Viewer: shows SVG drawings with resvg (`svgview [file.svg]`), and turns them into PNG
//! pictures without a window (`svgview file.svg picture.png [width]`).

mod drawing;
mod fonts;
mod view;

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::Builder;

use alovira::prelude::*;
use alovira::{Command, FileDialog, Key, files, icons, is_thai, kit, waker};

use drawing::{Drawing, MOST_SIDE, Part};
use view::View;

/// Room for drawings that are nested as deep as usvg allows.
const STACK: usize = 32 << 20;
/// Room at the bottom for the tools.
const TOOLS: f32 = 76.0;
const FOLDER: &str = "/home/Pictures";

/// Two languages, for words that the system does not know.
fn say(english: &'static str, thai: &'static str) -> &'static str {
    if is_thai() { thai } else { english }
}

enum News {
    /// Which file it was, by its number.
    Read(usize, Result<Arc<Drawing>, String>),
    Drawn(usize, Part, Option<alovira::Picture>),
    Saved(Result<(String, u32, u32), String>),
}

/// The part of a drawing that was drawn last.
struct Shown {
    part: Part,
    image: ImageId,
}

struct Viewer {
    path: String,
    /// Of the file that was asked for last. Answers for others do not count.
    number: usize,
    drawing: Option<Arc<Drawing>>,
    wrong: Option<String>,
    shown: Option<Shown>,
    /// What is being drawn.
    asked: Option<Part>,
    /// Parts that cannot be drawn are not asked for again.
    failed: Option<Part>,
    /// Drawings follow one another on one thread.
    work: Sender<(usize, Arc<Drawing>, Part)>,
    news: (Sender<News>, Receiver<News>),
    view: View,
    /// Squares behind the drawing where one can look through, else white.
    squares: bool,
    saves: bool,
    saving: bool,
    width: u32,
    about: bool,
    details: bool,
    title: String,
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Draws what is asked for, and leaves out what is out of date already.
fn draw_all(jobs: &Receiver<(usize, Arc<Drawing>, Part)>, tell: &Sender<News>) {
    while let Ok(mut job) = jobs.recv() {
        while let Ok(newer) = jobs.try_recv() {
            job = newer;
        }
        let (number, drawing, part) = job;
        if tell.send(News::Drawn(number, part, drawing.draw(part))).is_err() {
            return;
        }
        waker().wake();
    }
}

impl Viewer {
    fn new() -> Self {
        let (work, jobs) = channel();
        let news = channel();
        let tell = news.0.clone();
        let started = Builder::new().stack_size(STACK).spawn(move || draw_all(&jobs, &tell));
        Self {
            path: String::new(),
            number: 0,
            drawing: None,
            wrong: started.err().map(|e| e.to_string()),
            shown: None,
            asked: None,
            failed: None,
            work,
            news,
            view: View::default(),
            squares: true,
            saves: false,
            saving: false,
            width: 1024,
            about: false,
            details: false,
            title: String::new(),
        }
    }

    fn background(&mut self, job: impl FnOnce() -> News + Send + 'static) {
        let tell = self.news.0.clone();
        let started = Builder::new().stack_size(STACK).spawn(move || {
            _ = tell.send(job());
            waker().wake();
        });
        if let Err(e) = started {
            self.wrong = Some(e.to_string());
        }
    }

    fn open(&mut self, path: &str) {
        self.path = path.to_owned();
        self.number += 1;
        self.wrong = None;
        let (path, number) = (path.to_owned(), self.number);
        self.background(move || News::Read(number, Drawing::read(&path).map(Arc::new)));
    }

    /// The drawing that comes with the app.
    fn example(&mut self) {
        let path = "/tmp/svgview-example.svg";
        match rt::app::file("example.svg").map(|f| std::fs::write(path, f)) {
            Some(Ok(())) => self.open(path),
            Some(Err(e)) => self.wrong = Some(e.to_string()),
            None => self.wrong = Some(say("The example is missing in the app file.", "ไม่มีภาพตัวอย่างในไฟล์แอป").into()),
        }
    }

    fn hear(&mut self, ctx: &mut Context) {
        if let Some(f) = ctx.chosen_files("drawing").and_then(|f| f.into_iter().next()) {
            self.open(&f.to_string_lossy());
        }
        if let Some(f) = ctx.chosen_files("picture").and_then(|f| f.into_iter().next()) {
            self.save(f.to_string_lossy().into_owned());
        }
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Read(number, got) if number == self.number => {
                    if let Some(old) = self.shown.take() {
                        ctx.remove_image(old.image);
                    }
                    (self.view, self.asked, self.failed) = (View::default(), None, None);
                    match got {
                        Ok(d) => {
                            self.width = d.usual_width();
                            self.drawing = Some(d);
                        }
                        Err(e) => (self.drawing, self.wrong) = (None, Some(e)),
                    }
                }
                News::Drawn(number, part, picture) if number == self.number => {
                    if self.asked == Some(part) {
                        self.asked = None;
                    }
                    let image = picture.and_then(|p| p.upload(ctx));
                    match image {
                        Some(image) => {
                            if let Some(old) = self.shown.replace(Shown { part, image }) {
                                ctx.remove_image(old.image);
                            }
                        }
                        None => self.failed = Some(part),
                    }
                }
                News::Saved(done) => {
                    self.saving = false;
                    match done {
                        Ok((path, w, h)) => {
                            alovira::toast(ctx, Some(icons::CHECK), format!("{} {} ({w} × {h})", say("Saved", "บันทึกแล้ว:"), name_of(&path)));
                        }
                        Err(e) => alovira::toast(ctx, Some(icons::WARNING), e),
                    }
                }
                _ => {}
            }
        }
        let title = if self.path.is_empty() { say("SVG Viewer", "โปรแกรมดูภาพ SVG") } else { name_of(&self.path) };
        if title != self.title {
            self.title = title.to_owned();
            ctx.command(Command::SetTitle(self.title.clone()));
        }
    }

    fn choose(&self, ctx: &mut Context) {
        let folder = Path::new(&self.path).parent().filter(|p| self.path.starts_with("/home/") && p.is_dir()).unwrap_or(Path::new(FOLDER));
        ctx.choose_files(FileDialog::open("drawing").title(tr("Open")).kind("SVG", &["svg", "svgz"]).starts_in(folder));
    }

    fn save(&mut self, path: String) {
        let Some(d) = self.drawing.clone() else { return };
        self.saving = true;
        let width = self.width;
        self.background(move || News::Saved(d.save(&path, width).map(|(w, h)| (path, w, h))));
    }

    fn size(&self) -> Option<Vec2> {
        self.drawing.as_ref().map(|d| d.size()).map(|(w, h)| vec2(w, h))
    }

    /// Where the whole drawing has to fit.
    fn room(all: Rect) -> Rect {
        Rect::from_min_max(all.min + Vec2::splat(12.0), all.max - vec2(12.0, TOOLS))
    }

    fn zoom(&mut self, by: f32, at: Vec2, room: Rect) {
        if let Some(size) = self.size() {
            self.view.zoom_to(self.view.scale(size, room) * by, at, size, room);
        }
    }

    fn own_size(&mut self, at: Vec2, room: Rect) {
        if let Some(size) = self.size() {
            self.view.zoom_to(1.0, at, size, room);
        }
    }

    fn keys(&mut self, ui: &mut Ui, room: Rect) {
        if !ui.ctx.has_keyboard() || self.saves || self.about || self.details {
            return;
        }
        if ui.ctx.input.take_shortcut('o') {
            self.choose(ui.ctx);
        }
        if ui.ctx.input.take_shortcut('s') {
            self.saves = self.drawing.is_some();
        }
        if ui.ctx.input.take_shortcut('0') {
            self.view = View::default();
        }
        if ui.ctx.input.modifiers.command || ui.ctx.input.modifiers.alt {
            return;
        }
        // The second letter of each is on the same key of a Thai keyboard.
        let mut key = |a: char, b: char| ui.ctx.input.take_key(Key::Char(a)) || ui.ctx.input.take_key(Key::Char(b));
        let (more, less, own) = (key('=', 'ช') || key('+', '+'), key('-', 'ข'), key('0', 'จ'));
        let (ground, details) = (key('b', 'ิ'), key('i', 'ร'));
        if more {
            self.zoom(1.25, room.center(), room);
        }
        if less {
            self.zoom(0.8, room.center(), room);
        }
        if own {
            self.own_size(room.center(), room);
        }
        self.squares ^= ground;
        self.details |= details && self.drawing.is_some();
        for (k, by) in [(Key::Left, vec2(60.0, 0.0)), (Key::Right, vec2(-60.0, 0.0)), (Key::Up, vec2(0.0, 60.0)), (Key::Down, vec2(0.0, -60.0))] {
            if let (Some(size), true) = (self.size(), ui.ctx.input.take_key(k)) {
                self.view.move_by(by, size, room);
            }
        }
        if ui.ctx.take_escape() {
            ui.ctx.command(Command::Close);
        }
    }

    fn menu(&mut self, ui: &mut Ui, room: Rect) {
        if ui.add(MenuItem::new(tr("Open")).icon(icons::FOLDER_OPEN).shortcut("Ctrl+O")).clicked {
            self.choose(ui.ctx);
        }
        if ui.add(MenuItem::new(say("Show an example", "เปิดภาพตัวอย่าง")).icon(icons::SHAPES)).clicked {
            self.example();
        }
        ui.enabled(self.drawing.is_some(), |ui| {
            if ui.add(MenuItem::new(say("Save as PNG…", "บันทึกเป็น PNG…")).icon(icons::SAVE).shortcut("Ctrl+S")).clicked {
                self.saves = true;
            }
            ui.separator();
            if ui.add(MenuItem::new(tr("Fit")).icon(icons::MAXIMIZE).shortcut("Ctrl+0")).clicked {
                self.view = View::default();
            }
            if ui.add(MenuItem::new(tr("Actual size")).icon(icons::PHOTO).shortcut("0")).clicked {
                self.own_size(room.center(), room);
            }
            let ground = if self.squares {
                say("White background", "พื้นหลังสีขาว")
            } else {
                say("Transparent background", "พื้นหลังโปร่งใส")
            };
            if ui.add(MenuItem::new(ground).icon(icons::GRID).shortcut("B")).clicked {
                self.squares = !self.squares;
            }
            if ui.add(MenuItem::new(tr("Details")).icon(icons::INFO).shortcut("I")).clicked {
                self.details = true;
            }
        });
        ui.separator();
        if ui.add(MenuItem::new(say("About and licences", "เกี่ยวกับและสัญญาอนุญาต")).icon(icons::COPYRIGHT)).clicked
        {
            self.about = true;
        }
    }

    fn tools(&mut self, ui: &mut Ui, room: Rect) {
        let there = self.drawing.is_some();
        let button = |ui: &mut Ui, icon: Icon, tip: &str| ui.enabled(there, |ui| ui.add(Button::icon_only(icon).plain()).tooltip(ui, tip).clicked);
        if button(ui, icons::ZOOM_OUT, tr("Zoom out")) {
            self.zoom(0.8, room.center(), room);
        }
        let scale = self.size().map_or(1.0, |s| self.view.scale(s, room));
        let fit = self.view.is_fit();
        let percent = Button::new(format!("{}%", (scale * 100.0).round().max(1.0))).id("percent").plain().width(74.0);
        if ui.enabled(there, |ui| ui.add(percent).tooltip(ui, if fit { tr("Actual size") } else { tr("Fit") }).clicked) {
            if fit { self.own_size(room.center(), room) } else { self.view = View::default() }
        }
        if button(ui, icons::ZOOM_IN, tr("Zoom in")) {
            self.zoom(1.25, room.center(), room);
        }
        if button(ui, icons::SAVE, say("Save as PNG", "บันทึกเป็น PNG")) {
            self.saves = true;
        }
    }

    /// Draws what is in the window, sharp at every size: when the last picture is another part, it
    /// is shown until the right one is there.
    fn show(&mut self, ui: &mut Ui, all: Rect, room: Rect) {
        let (Some(d), Some(size)) = (self.drawing.clone(), self.size()) else { return };
        let place = self.view.place(size, room);
        let seen = place.intersect(all);
        if seen.is_empty() {
            return;
        }
        let white = Color::WHITE;
        let depth = if ui.ctx.theme.dark { 0.5 } else { 0.2 };
        ui.painter().shadow(place, 0.0, 16.0, Color::BLACK.alpha(depth));
        ui.painter().fill(seen, 0.0, white);
        if self.squares {
            const SIDE: f32 = 12.0;
            let first = |from: f32, seen: f32| ((seen - from) / SIDE).floor() as i32;
            for y in first(place.min.y, seen.min.y)..=first(place.min.y, seen.max.y) {
                for x in first(place.min.x, seen.min.x)..=first(place.min.x, seen.max.x) {
                    let square = rect(place.min.x + x as f32 * SIDE, place.min.y + y as f32 * SIDE, SIDE, SIDE).intersect(seen);
                    if (x + y) % 2 != 0 {
                        ui.painter().fill(square, 0.0, Color::rgb(0.88, 0.88, 0.88));
                    }
                }
            }
        }
        // Whole pixels of the screen, so that nothing is blurred.
        let dots = ui.ctx.pixels_per_point();
        let scale = self.view.scale(size, room);
        let wanted = Part {
            x: (seen.min.x - place.min.x) / scale,
            y: (seen.min.y - place.min.y) / scale,
            scale: scale * dots,
            width: (seen.width() * dots).ceil() as u32,
            height: (seen.height() * dots).ceil() as u32,
        };
        if let Some(s) = &self.shown {
            let p = s.part;
            let now = rect(place.min.x + p.x * scale, place.min.y + p.y * scale, p.width as f32 / p.scale * scale, p.height as f32 / p.scale * scale);
            ui.painter().image(now, 0.0, s.image);
        }
        let is_shown = self.shown.as_ref().is_some_and(|s| s.part == wanted);
        if !is_shown && self.asked.is_none() && self.failed != Some(wanted) {
            self.asked = Some(wanted);
            _ = self.work.send((self.number, d, wanted));
        }
    }

    fn save_window(&mut self, ui: &mut Ui) {
        let Some(d) = self.drawing.clone() else { return };
        let mut open = self.saves;
        let (mut go, mut close) = (false, false);
        ui.modal("save", &mut open, (ui.area().width() - 40.0).min(340.0), |ui| {
            ui.subheading(say("Save as PNG", "บันทึกเป็น PNG"));
            ui.caption(say("Width in pixels", "ความกว้างเป็นพิกเซล"));
            ui.add(NumberField::new(say("Width", "ความกว้าง"), &mut self.width).range(1..=MOST_SIDE));
            let (w, h) = d.picture_size(self.width);
            let fits = h <= MOST_SIDE;
            if fits {
                ui.secondary(format!("{w} × {h}"));
            } else {
                ui.secondary(format!("{w} × {h} – {}", say("too high", "สูงเกินไป")));
            }
            ui.row_right(|ui| {
                go = ui.enabled(fits, |ui| ui.add(Button::new(tr("Save")).prominent()).clicked);
                close = ui.add(Button::new(tr("Cancel"))).clicked;
            });
        });
        self.saves = open && !go && !close;
        if go {
            let name = name_of(&self.path);
            let name = name.rsplit_once('.').map_or(name, |n| n.0);
            let folder = Path::new(&self.path).parent().filter(|p| self.path.starts_with("/home/") && p.is_dir()).unwrap_or(Path::new(FOLDER));
            let ask = FileDialog::save("picture").title(say("Save as PNG", "บันทึกเป็น PNG")).kind("PNG", &["png"]);
            ui.ctx.choose_files(ask.starts_in(folder).file_name(format!("{name}.png")));
        }
    }

    fn windows(&mut self, ui: &mut Ui) {
        self.save_window(ui);
        let width = ui.area().width() - 40.0;
        if let Some(d) = self.drawing.clone() {
            let (w, h) = d.size();
            let folder = Path::new(&self.path).parent().map_or(String::new(), |p| p.display().to_string());
            let rows = [("Name", name_of(&self.path).to_owned()), ("Folder", folder), ("Dimensions", format!("{w} × {h}")), ("Size", files::size(d.bytes))];
            ui.modal("details", &mut self.details, width.min(400.0), |ui| {
                ui.subheading(tr("Details"));
                for (name, value) in rows {
                    ui.caption(tr(name));
                    ui.label(value);
                }
            });
        }
        let height = (ui.area().height() - 200.0).clamp(80.0, 320.0);
        ui.modal("about", &mut self.about, width.min(560.0), |ui| {
            ui.subheading(say("SVG Viewer", "โปรแกรมดูภาพ SVG"));
            ui.label(say("Draws with resvg 0.51.0 by the Resvg Authors, unchanged.", "วาดภาพด้วย resvg 0.51.0 ของ Resvg Authors โดยไม่แก้ไข"));
            let text = rt::app::file("LICENSES.txt").and_then(|f| String::from_utf8(f).ok());
            Scroll::vertical().id("licences").height(height).show(ui, |ui| ui.caption(text.as_deref().unwrap_or("LICENSES.txt: ?")));
        });
    }
}

impl Program for Viewer {
    fn header(&mut self, ui: &mut Ui) {
        let room = Self::room(ui.ctx.screen());
        ui.row_right(|ui| {
            if ui.add(Button::icon_only(icons::FOLDER_OPEN)).tooltip(ui, tr("Open")).clicked {
                self.choose(ui.ctx);
            }
            MenuButton::icon_only(Icon::More).name(tr("More")).menu_width(250.0).show(ui, |ui| self.menu(ui, room));
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui.ctx);
        let all = ui.area();
        let room = Self::room(all);
        self.keys(ui, room);
        if let Some(e) = self.wrong.clone() {
            if kit::empty(ui, icons::PHOTO_OFF, tr("The picture cannot be shown"), &format!("{}\n{e}", name_of(&self.path)), Some(tr("Open another one"))) {
                self.choose(ui.ctx);
            }
        } else if self.path.is_empty() {
            let text = say("Open an SVG file. It stays sharp however close you look.", "เปิดไฟล์ SVG ภาพจะคมชัดเสมอไม่ว่าจะขยายเท่าใด");
            if kit::empty(ui, icons::SHAPES, say("No drawing is open", "ยังไม่ได้เปิดภาพ"), text, Some(tr("Open"))) {
                self.choose(ui.ctx);
            }
        } else {
            let id = ui.id().with("drawing");
            let r = ui.interact(id, all, Sense::Drag);
            if let Some(size) = self.size() {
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
            self.show(ui, all, room);
            if self.shown.is_none() && self.failed.is_none() {
                ui.at(id.with("reading"), Rect::from_center_size(all.center(), vec2(24.0, 24.0)), |ui| _ = ui.spinner());
            }
        }
        kit::shelf(ui, self.drawing.is_some() && self.wrong.is_none(), |ui| self.tools(ui, room));
        self.windows(ui);
    }
}

/// `svgview file.svg picture.png [width]`
fn convert(from: &str, to: &str, width: Option<&str>) -> Result<(u32, u32), String> {
    let drawing = Drawing::read(from)?;
    let width = match width {
        Some(w) => w.parse().map_err(|_| format!("{w}: {}", say("the width is a number of pixels", "ความกว้างต้องเป็นจำนวนพิกเซล")))?,
        None => drawing.usual_width(),
    };
    drawing.save(to, width)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [from, to, rest @ ..] = args.as_slice() {
        let (job, name) = ((from.clone(), to.clone(), rest.first().cloned()), to.clone());
        let done = Builder::new().stack_size(STACK).spawn(move || convert(&job.0, &job.1, job.2.as_deref()));
        let done = done.map_err(|e| e.to_string()).and_then(|t| t.join().map_err(|_| "crashed".to_owned())?);
        return match done {
            Ok((w, h)) => {
                println!("svgview: {name} ({w} x {h})");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("svgview: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let mut v = Viewer::new();
    if let Some(path) = args.first() {
        v.open(path);
    }
    App::new(say("SVG Viewer", "โปรแกรมดูภาพ SVG")).size(900.0, 660.0).run_program(v);
    ExitCode::SUCCESS
}
