//! PDF Viewer: shows PDF documents with hayro (`pdfview [file.pdf]`), and turns a page into a PNG
//! picture without a window (`pdfview file.pdf picture.png [page [password]]`).

mod artist;
pub mod document;
mod gallery;
mod pages;
#[cfg(test)]
mod sample;

use std::path::Path;

use alovira::prelude::*;
use alovira::{Command, FileDialog, Key, files, icons, is_thai, kit, waker};

use artist::{Artist, News, STACK};
use document::{Document, Facts, Part, Wrong};
use gallery::{Gallery, Seen};
use pages::{Layout, OWN, TOOLS, Zoom};

const FOLDER: &str = "/home/Documents";
/// Pixels for a point of the page in a picture that is made without a window: 144 to an inch.
const PICTURE_SCALE: f32 = 2.0;

/// Two languages, for words that the system does not know.
fn say(english: &'static str, thai: &'static str) -> &'static str {
    if is_thai() { thai } else { english }
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The area in which the pages scroll.
fn sheet() -> Scroll {
    Scroll::both().id("pages")
}

/// The number of a page that somebody typed, from 1. The digits may be Thai ones.
fn page_number(text: &str) -> Option<usize> {
    let digit = |c: char| c.to_digit(10).or_else(|| (c as u32).checked_sub('๐' as u32).filter(|d| *d < 10));
    let digits = text.trim().chars().map(digit).collect::<Option<Vec<u32>>>().filter(|d| !d.is_empty())?;
    digits.into_iter().try_fold(0usize, |n, d| n.checked_mul(10)?.checked_add(d as usize))
}

/// The dialog that is open.
#[derive(Default, PartialEq)]
enum Asks {
    #[default]
    Nothing,
    Password,
    Page,
    Details,
    About,
}

#[derive(Default)]
struct Viewer {
    path: String,
    /// Reads and draws the document at `path`.
    artist: Option<Artist>,
    facts: Option<Facts>,
    wrong: Option<Wrong>,
    /// Pages on which something could not be drawn were mentioned.
    warned: bool,
    gallery: Gallery,
    zoom: Zoom,
    /// The zoom that `layout` was made for.
    laid: Zoom,
    layout: Layout,
    offset: Vec2,
    /// `offset` was changed here, and not by the wheel or the scroll bars.
    moved: bool,
    page: usize,
    /// Where it was scrolled to for `page`. As long as nobody moves it, that is the page.
    went: Option<Vec2>,
    /// Where the next zoom has its middle, in the window.
    middle: Option<Vec2>,
    asks: Asks,
    /// What is typed in a dialog, and that its field gets the keyboard.
    typed: String,
    focus: bool,
    tried: bool,
    title: String,
}

impl Viewer {
    fn open(&mut self, ctx: Option<&mut Context>, path: &str, password: &str) {
        if let Some(ctx) = ctx {
            self.gallery.clear(ctx);
        }
        // The old thread ends when it has drawn its page.
        let artist = Artist::new(path, password, || waker().wake());
        let (wrong, artist) = match artist {
            Ok(a) => (None, Some(a)),
            Err(e) => (Some(Wrong::Other(e.to_string())), None),
        };
        *self = Self {
            path: path.to_owned(),
            artist,
            wrong,
            zoom: self.zoom,
            tried: !password.is_empty(),
            title: std::mem::take(&mut self.title),
            ..Self::default()
        };
    }

    fn count(&self) -> usize {
        self.facts.as_ref().map_or(0, |f| f.pages.len())
    }

    fn hear(&mut self, ctx: &mut Context) {
        if let Some(f) = ctx.chosen_files("document").and_then(|f| f.into_iter().next()) {
            self.open(Some(ctx), &f.to_string_lossy(), "");
        }
        while let Some(news) = self.artist.as_ref().and_then(|a| a.news.try_recv().ok()) {
            match news {
                News::Read(Ok(facts)) => {
                    rt::log(&format!("pdfview: {} pages", facts.pages.len()));
                    self.facts = Some(facts);
                }
                News::Read(Err(e)) => {
                    rt::log(&format!("pdfview: not opened: {e:?}"));
                    if e == Wrong::Password {
                        self.ask(Asks::Password);
                    }
                    self.wrong = Some(e);
                }
                News::Drawn(part, picture, missing) => {
                    if let Some(size) = self.facts.as_ref().and_then(|f| f.pages.get(part.page)) {
                        self.gallery.add(ctx, part, picture, *size);
                    }
                    if missing && !self.warned {
                        self.warned = true;
                        let text = say("Some pictures or letters in this document cannot be shown.", "รูปหรือตัวอักษรบางส่วนในเอกสารนี้แสดงไม่ได้");
                        alovira::toast(ctx, Some(icons::WARNING), text);
                    }
                }
            }
        }
        let title = if self.path.is_empty() { say("PDF Viewer", "โปรแกรมดู PDF") } else { name_of(&self.path) };
        if title != self.title {
            self.title = title.to_owned();
            ctx.command(Command::SetTitle(self.title.clone()));
        }
    }

    fn choose(&self, ctx: &mut Context) {
        let folder = Path::new(&self.path).parent().filter(|p| self.path.starts_with("/home/") && p.is_dir()).unwrap_or(Path::new(FOLDER));
        ctx.choose_files(FileDialog::open("document").title(tr("Open")).kind("PDF", &["pdf"]).starts_in(folder));
    }

    fn ask(&mut self, what: Asks) {
        self.asks = what;
        self.typed.clear();
        self.focus = true;
    }

    fn go(&mut self, page: usize) {
        self.page = page.min(self.count().saturating_sub(1));
        self.offset = self.layout.start(self.page, self.offset);
        (self.moved, self.went) = (true, Some(self.offset));
    }

    fn step(&mut self, by: isize) {
        self.go(self.page.saturating_add_signed(by));
    }

    fn zoom_by(&mut self, by: f32, at: Option<Vec2>) {
        self.zoom = Zoom::Own(self.layout.scale * by);
        self.middle = at;
    }

    fn move_by(&mut self, by: Vec2) {
        self.offset = self.layout.hold(self.offset + by);
        self.moved = true;
    }

    fn keys(&mut self, ui: &mut Ui, view: Vec2) {
        if !ui.ctx.has_keyboard() || self.asks != Asks::Nothing {
            return;
        }
        if ui.ctx.input.take_shortcut('o') {
            self.choose(ui.ctx);
        }
        if ui.ctx.take_escape() {
            ui.ctx.command(Command::Close);
        }
        if self.facts.is_none() {
            return;
        }
        let input = &mut ui.ctx.input;
        if input.take_shortcut('g') {
            self.ask(Asks::Page);
        }
        if input.take_shortcut('0') {
            self.zoom = Zoom::Width;
        }
        let zoom = |input: &mut alovira::input::Input, keys: &[char]| keys.iter().any(|k| input.take_shortcut(*k) || input.take_key(Key::Char(*k)));
        // The Thai letters are on the same keys.
        if zoom(input, &['=', '+', 'ช']) {
            self.zoom_by(1.25, None);
        }
        if zoom(input, &['-', 'ข']) {
            self.zoom_by(0.8, None);
        }
        if input.modifiers.command {
            if input.take_key(Key::Home) {
                self.go(0);
            }
            if input.take_key(Key::End) {
                self.go(self.count());
            }
            return;
        }
        if input.modifiers.alt {
            return;
        }
        let shift = input.modifiers.shift;
        let mut key = |a: char, b: char| input.take_key(Key::Char(a)) || input.take_key(Key::Char(b));
        let (own, width, whole, details) = (key('0', 'จ'), key('w', 'ไ'), key('f', 'ด'), key('i', 'ร'));
        if own {
            self.zoom = Zoom::Own(OWN);
        }
        if width {
            self.zoom = Zoom::Width;
        }
        if whole {
            self.zoom = Zoom::Page;
        }
        if details {
            self.ask(Asks::Details);
        }
        let screen = 0.9 * (view.y - TOOLS);
        for (k, by) in [(Key::Up, -60.0), (Key::Down, 60.0), (Key::PageUp, -screen), (Key::PageDown, screen)] {
            if input.take_key(k) {
                self.move_by(vec2(0.0, by));
            }
        }
        // Sideways where there is something, else to the next page.
        let wide = self.layout.size.x > view.x + 1.0;
        for (k, by) in [(Key::Left, -1), (Key::Right, 1)] {
            if input.take_key(k) {
                if wide { self.move_by(vec2(60.0 * by as f32, 0.0)) } else { self.step(by) }
            }
        }
        if input.take_key(Key::Home) {
            self.go(0);
        }
        if input.take_key(Key::End) {
            self.go(self.count());
        }
        // A button with the focus gets the space bar.
        if !ui.ctx.wants_keyboard() && ui.ctx.input.take_key(Key::Space) {
            self.move_by(vec2(0.0, if shift { -screen } else { screen }));
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        if ui.add(MenuItem::new(tr("Open")).icon(icons::FOLDER_OPEN).shortcut("Ctrl+O")).clicked {
            self.choose(ui.ctx);
        }
        ui.enabled(self.facts.is_some(), |ui| {
            if ui.add(MenuItem::new(say("Go to page…", "ไปที่หน้า…")).icon(icons::HASH).shortcut("Ctrl+G")).clicked {
                self.ask(Asks::Page);
            }
            ui.separator();
            if ui.add(MenuItem::new(say("Fit to width", "พอดีความกว้าง")).icon(icons::ARROWS_HORIZONTAL).shortcut("W")).clicked {
                self.zoom = Zoom::Width;
            }
            if ui.add(MenuItem::new(say("Whole page", "เต็มหน้า")).icon(icons::MAXIMIZE).shortcut("F")).clicked {
                self.zoom = Zoom::Page;
            }
            if ui.add(MenuItem::new(tr("Actual size")).icon(icons::DOCUMENT).shortcut("0")).clicked {
                self.zoom = Zoom::Own(OWN);
            }
            ui.separator();
            if ui.add(MenuItem::new(tr("Details")).icon(icons::INFO).shortcut("I")).clicked {
                self.ask(Asks::Details);
            }
        });
        if ui.add(MenuItem::new(say("Licences", "สัญญาอนุญาต")).icon(icons::COPYRIGHT)).clicked {
            self.ask(Asks::About);
        }
    }

    fn tools(&mut self, ui: &mut Ui) {
        let count = self.count();
        let button = |ui: &mut Ui, on: bool, icon: Icon, tip: &str| ui.enabled(on, |ui| ui.add(Button::icon_only(icon).plain()).tooltip(ui, tip).clicked);
        if button(ui, self.page > 0, icons::CHEVRON_LEFT, say("Previous page", "หน้าก่อนหน้า")) {
            self.step(-1);
        }
        let place = Button::new(format!("{} / {count}", (self.page + 1).min(count))).id("page").plain().width(if count > 999 { 112.0 } else { 78.0 });
        if ui.add(place).tooltip(ui, say("Go to page", "ไปที่หน้า")).clicked {
            self.ask(Asks::Page);
        }
        if button(ui, self.page + 1 < count, icons::CHEVRON_RIGHT, say("Next page", "หน้าถัดไป")) {
            self.step(1);
        }
        if button(ui, true, icons::ZOOM_OUT, tr("Zoom out")) {
            self.zoom_by(0.8, None);
        }
        let percent = Button::new(format!("{}%", (self.layout.scale / OWN * 100.0).round())).id("percent").plain().width(66.0);
        let (next, tip) = match self.zoom {
            Zoom::Width => (Zoom::Page, say("Whole page", "เต็มหน้า")),
            _ => (Zoom::Width, say("Fit to width", "พอดีความกว้าง")),
        };
        if ui.add(percent).tooltip(ui, tip).clicked {
            self.zoom = next;
        }
        if button(ui, true, icons::ZOOM_IN, tr("Zoom in")) {
            self.zoom_by(1.25, None);
        }
    }

    /// The pages, in an area that scrolls.
    fn show(&mut self, ui: &mut Ui, all: Rect) {
        let Some(facts) = &self.facts else { return };
        let id = ui.id().with("sheet");
        let r = ui.interact(id, all, Sense::Drag);
        let now = Layout::new(&facts.pages, self.zoom, all.size());
        let changed = now != self.layout;
        self.laid = self.zoom;
        if changed {
            let at = self.middle.map_or(vec2(0.5 * all.width(), 0.0), |m| m - all.min);
            let stays = self.went == Some(self.offset);
            self.offset = now.follow(&self.layout, self.offset, at);
            self.layout = now;
            // Another size of the window does not change the page.
            self.went = stays.then_some(self.offset);
        }
        self.middle = None;
        if r.held && r.delta != Vec2::ZERO {
            self.move_by(-r.delta);
        }
        if std::mem::take(&mut self.moved) {
            sheet().scroll_to(ui, self.offset);
        }
        if r.held {
            ui.ctx.set_cursor(Cursor::Grab);
        }
        if r.double_clicked {
            self.zoom = if self.zoom == Zoom::Width { Zoom::Page } else { Zoom::Width };
            ui.ctx.request_repaint();
        }
        r.context_menu(ui, |ui| self.menu(ui));

        let size = self.layout.size;
        sheet().show(ui, |ui| {
            let sheet = ui.allocate(size).min;
            if !changed {
                self.paint(ui, all, sheet);
            }
        });
        if changed {
            // Only now does the area know how large the sheet is, and how far it can go.
            sheet().scroll_to(ui, self.offset);
            ui.ctx.request_relayout();
        }
    }

    fn paint(&mut self, ui: &mut Ui, all: Rect, sheet: Vec2) {
        let Some(facts) = &self.facts else { return };
        let dots = ui.ctx.pixels_per_point();
        let l = &self.layout;
        let seen = l.seen(all.min - sheet);
        let one = |page: usize| {
            let p = l.place(page).translate(sheet);
            // Whole pixels of the screen, so that nothing is blurred.
            let min = vec2((p.min.x * dots).round() / dots, (p.min.y * dots).round() / dots);
            Seen { page, size: facts.pages[page], place: Rect::from_min_size(min, p.size()) }
        };
        let shown: Vec<Seen> = seen.clone().map(one).collect();
        let around = [Some(seen.end).filter(|p| *p < facts.pages.len()), seen.start.checked_sub(1)];
        let near: Vec<Seen> = around.into_iter().flatten().map(one).collect();
        let wanted = self.gallery.missing(&shown, &near, all, l.scale * dots, dots);
        if let Some(a) = &self.artist {
            a.ask(wanted);
        }
        let depth = if ui.ctx.theme.dark { 0.5 } else { 0.2 };
        for s in &shown {
            ui.painter().shadow(s.place, 0.0, 12.0, Color::BLACK.alpha(depth));
            ui.painter().fill(s.place, 0.0, Color::WHITE);
            let middle = s.place.intersect(all).center();
            match self.gallery.pictures(s, dots) {
                Ok(pictures) if pictures.is_empty() => {
                    ui.at(ui.id().with(("reading", s.page)), Rect::from_center_size(middle, vec2(24.0, 24.0)), |ui| _ = ui.spinner());
                }
                Ok(pictures) => pictures.into_iter().for_each(|(place, image)| ui.painter().image(place, 0.0, image)),
                Err(()) => ui.painter().icon(middle, 32.0, icons::PHOTO_OFF, Color::rgb(0.6, 0.6, 0.6)),
            }
        }
    }

    fn dialogs(&mut self, ui: &mut Ui) {
        let most = ui.area().width() - 40.0;
        let mut open = self.asks != Asks::Nothing;
        match self.asks {
            Asks::Nothing => return,
            Asks::Password => self.password(ui, &mut open, most.min(360.0)),
            Asks::Page => self.page_dialog(ui, &mut open, most.min(300.0)),
            Asks::Details => self.details(ui, &mut open, most.min(420.0)),
            Asks::About => about(ui, &mut open, most.min(560.0)),
        }
        if !open {
            self.asks = Asks::Nothing;
            self.typed.clear();
        }
    }

    fn password(&mut self, ui: &mut Ui, open: &mut bool, width: f32) {
        let mut go = false;
        let mut close = false;
        ui.modal("password", open, width, |ui| {
            ui.subheading(say("This document is protected", "เอกสารนี้มีรหัสผ่าน"));
            ui.caption(name_of(&self.path));
            let error = if self.tried && self.typed.is_empty() { tr("Wrong password") } else { "" };
            let width = ui.available_width();
            let r = ui.add(TextField::new(tr("Password"), &mut self.typed).password().icon(icons::LOCK).width(width).max_length(127).error(error));
            if std::mem::take(&mut self.focus) {
                ui.ctx.set_focus(Some(r.id));
            }
            go = r.submitted(ui);
            ui.row_right(|ui| {
                go |= ui.enabled(!self.typed.is_empty(), |ui| ui.add(Button::new(tr("Open")).prominent()).clicked);
                close = ui.add(Button::new(tr("Cancel"))).clicked;
            });
        });
        if go && !self.typed.is_empty() {
            let (path, password) = (self.path.clone(), std::mem::take(&mut self.typed));
            self.open(Some(ui.ctx), &path, &password);
        }
        *open &= !close;
    }

    fn page_dialog(&mut self, ui: &mut Ui, open: &mut bool, width: f32) {
        let count = self.count();
        let page = page_number(&self.typed).filter(|p| (1..=count).contains(p));
        let (mut go, mut close) = (false, false);
        ui.modal("page", open, width, |ui| {
            ui.subheading(say("Go to page", "ไปที่หน้า"));
            let error = if page.is_none() && !self.typed.is_empty() { format!("1 – {count}") } else { String::new() };
            let width = ui.available_width();
            let r = ui.add(TextField::new(format!("1 – {count}"), &mut self.typed).name(say("Page", "หน้า")).width(width).max_length(9).error(error));
            if std::mem::take(&mut self.focus) {
                ui.ctx.set_focus(Some(r.id));
            }
            go = r.submitted(ui);
            ui.row_right(|ui| {
                go |= ui.enabled(page.is_some(), |ui| ui.add(Button::new(tr("Go")).prominent()).clicked);
                close = ui.add(Button::new(tr("Cancel"))).clicked;
            });
        });
        if let Some(page) = page.filter(|_| go) {
            self.go(page - 1);
            close = true;
        }
        *open &= !close;
    }

    fn details(&self, ui: &mut Ui, open: &mut bool, width: f32) {
        let Some(f) = &self.facts else { return };
        let folder = Path::new(&self.path).parent().map_or(String::new(), |p| p.display().to_string());
        let (w, h) = f.pages.get(self.page).copied().unwrap_or_default();
        let mm = |points: f32| (points / 72.0 * 25.4).round();
        let rows = [
            (tr("Name"), Some(name_of(&self.path).to_owned())),
            (tr("Folder"), Some(folder)),
            (say("Title", "ชื่อเรื่อง"), f.title.clone()),
            (say("Author", "ผู้เขียน"), f.author.clone()),
            (say("Pages", "จำนวนหน้า"), Some(f.pages.len().to_string())),
            (say("Size of this page", "ขนาดของหน้านี้"), Some(format!("{} × {} {}", mm(w), mm(h), say("mm", "มม.")))),
            (tr("Size"), Some(files::size(f.bytes))),
        ];
        let height = ui.area().height() - 160.0;
        ui.modal("details", open, width, |ui| {
            ui.subheading(tr("Details"));
            let rows = rows.iter().filter_map(|(name, value)| Some((name, value.as_ref()?)));
            let show = |ui: &mut Ui| {
                for (name, value) in rows {
                    ui.caption(*name);
                    ui.label(value.as_str());
                }
            };
            // A low window scrolls them.
            if height < 340.0 { Scroll::vertical().id("rows").height(height.max(80.0)).show(ui, show) } else { show(ui) }
        });
    }
}

fn about(ui: &mut Ui, open: &mut bool, width: f32) {
    let height = (ui.area().height() - 200.0).clamp(80.0, 320.0);
    ui.modal("about", open, width, |ui| {
        ui.subheading(say("PDF Viewer", "โปรแกรมดู PDF"));
        ui.label(say("Draws with hayro 0.10.0, unchanged.", "วาดหน้าเอกสารด้วย hayro 0.10.0 โดยไม่แก้ไข"));
        let text = rt::app::file("LICENSES.txt").and_then(|f| String::from_utf8(f).ok());
        Scroll::vertical().id("licences").height(height).show(ui, |ui| ui.caption(text.as_deref().unwrap_or("LICENSES.txt: ?")));
    });
}

impl Program for Viewer {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            if ui.add(Button::icon_only(icons::FOLDER_OPEN)).tooltip(ui, tr("Open")).clicked {
                self.choose(ui.ctx);
            }
            MenuButton::icon_only(Icon::More).name(tr("More")).menu_width(250.0).show(ui, |ui| self.menu(ui));
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui.ctx);
        let all = ui.area();
        if !self.moved {
            self.offset = sheet().offset(ui);
        }
        // The wheel makes the pages larger while Ctrl is held.
        let over = ui.ctx.input.pointer.filter(|p| all.contains(*p) && ui.ctx.has_keyboard());
        let turned = ui.ctx.input.scroll.y;
        if let (Some(at), true, true) = (over, ui.ctx.input.modifiers.command, turned != 0.0) {
            ui.ctx.input.scroll = Vec2::ZERO;
            self.zoom_by(1.15f32.powf(turned / 56.0), Some(at));
        }
        self.keys(ui, all.size());
        match &self.wrong {
            Some(Wrong::Password) => {
                let title = say("This document is protected", "เอกสารนี้มีรหัสผ่าน");
                let text = say("It opens with its password.", "ใส่รหัสผ่านเพื่อเปิดเอกสาร");
                if kit::empty(ui, icons::LOCK, title, text, Some(say("Enter the password", "ใส่รหัสผ่าน"))) {
                    self.ask(Asks::Password);
                }
            }
            Some(Wrong::Other(e)) => {
                if kit::empty(ui, icons::DOCUMENT_ALERT, say("The document cannot be opened", "เปิดเอกสารไม่ได้"), e, Some(say("Open another one", "เปิดไฟล์อื่น")))
                {
                    self.choose(ui.ctx);
                }
            }
            None if self.path.is_empty() => {
                let text = say("Open a PDF file to read it.", "เปิดไฟล์ PDF เพื่ออ่าน");
                if kit::empty(ui, icons::DOCUMENT, say("No document is open", "ยังไม่ได้เปิดเอกสาร"), text, Some(tr("Open")))
                {
                    self.choose(ui.ctx);
                }
            }
            None if self.facts.is_none() => {
                ui.at(ui.id().with("reading"), Rect::from_center_size(all.center(), vec2(24.0, 24.0)), |ui| _ = ui.spinner());
            }
            None => {
                self.show(ui, all);
                if self.went != Some(self.offset) {
                    self.went = None;
                    self.page = self.layout.read(self.offset);
                }
            }
        }
        kit::shelf(ui, self.facts.is_some(), |ui| self.tools(ui));
        self.dialogs(ui);
        // A button or a dialog that comes after the pages has moved them.
        if self.facts.is_some() && (self.moved || self.zoom != self.laid) {
            ui.ctx.request_repaint();
        }
    }
}

/// `pdfview file.pdf picture.png [page [password]]`
fn convert(from: &str, to: &str, page: Option<&str>, password: &str) -> Result<String, String> {
    let wrong = |e: Wrong| match e {
        Wrong::Password => say("the document needs its password", "เอกสารนี้ต้องใช้รหัสผ่าน").to_owned(),
        Wrong::Other(e) => e,
    };
    let document = document::load(from).and_then(|data| Document::parse(data, password)).map_err(wrong)?;
    let pages = document.facts().pages;
    let count = pages.len();
    let page = page.map_or(Some(1), page_number).filter(|p| (1..=count).contains(p));
    let page = page.ok_or_else(|| format!("{} 1 – {count}", say("the pages of this document are", "เอกสารนี้มีหน้า")))?;
    let part = Part::whole(page - 1, pages[page - 1], PICTURE_SCALE);
    let drawn = document.draw(&hayro::RenderCache::new(), part);
    let (map, missing) = drawn.ok_or_else(|| say("the page cannot be drawn", "วาดหน้านี้ไม่ได้").to_owned())?;
    let png = map.into_png().map_err(|e| e.to_string())?;
    std::fs::write(to, png).map_err(|e| format!("{to}: {e}"))?;
    if missing {
        eprintln!("pdfview: {}", say("some pictures or letters are missing", "รูปหรือตัวอักษรบางส่วนขาดไป"));
    }
    Ok(format!("{to} (page {page} of {count}, {} x {})", part.width, part.height))
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() > 1 {
        let done = std::thread::Builder::new().stack_size(STACK).spawn(move || {
            let more = |n: usize| args.get(n).map(String::as_str);
            convert(&args[0], &args[1], more(2), more(3).unwrap_or_default())
        });
        match done.map_err(|e| e.to_string()).and_then(|t| t.join().map_err(|_| "crashed".to_owned())?) {
            Ok(text) => println!("pdfview: {text}"),
            Err(e) => {
                eprintln!("pdfview: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let mut v = Viewer::default();
    if let Some(path) = args.first() {
        v.open(None, path, "");
    }
    App::new(say("PDF Viewer", "โปรแกรมดู PDF")).size(900.0, 720.0).run_program(v);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_of_pages() {
        assert_eq!([page_number("12"), page_number(" ๑๒ "), page_number("0")], [Some(12), Some(12), Some(0)]);
        assert_eq!([page_number(""), page_number("-1"), page_number("1a"), page_number(&"9".repeat(40))], [None; 4]);
        assert_eq!(name_of("/home/ก.pdf"), "ก.pdf");
    }

    #[test]
    fn a_page_becomes_a_picture() {
        let at = |end: &str| std::env::temp_dir().join(format!("pdfview-{}-main.{end}", std::process::id())).to_string_lossy().into_owned();
        let (from, to) = (at("pdf"), at("png"));
        std::fs::write(&from, sample::three_pages()).unwrap();
        assert!(convert(&from, &to, Some("3"), "").unwrap().ends_with("(page 3 of 3, 800 x 600)"));
        let png = std::fs::read(&to).unwrap();
        assert_eq!((&png[1..4], &png[16..24]), (&b"PNG"[..], &[0, 0, 3, 32, 0, 0, 2, 88][..]));
        for page in ["0", "4", "x"] {
            assert!(convert(&from, &to, Some(page), "").unwrap_err().contains("1 – 3"));
        }
        let locked = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/locked.pdf");
        assert!(convert(locked, &to, None, "").unwrap_err().contains("password"));
        assert!(convert(locked, &to, None, "ochre").is_ok());
        for f in [from, to] {
            std::fs::remove_file(f).unwrap();
        }
    }
}
