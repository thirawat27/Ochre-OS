//! Fonts: those of the system and any `.ttf` or `.otf` file, in Latin and Thai at several sizes, and
//! the characters that they have.
//!
//! `fonts FILE` opens a file. From a terminal: `fonts --list`, `fonts --info FILE`.

mod face;

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

use alovira::prelude::*;
use alovira::{FileDialog, ImageId, icons, kit};
use notepad::parts::tool;

use face::{BLOCKS, Info, MOST_BYTES, Pen};

const FOLDER: &str = "/sys/fonts";
const SIZES: [f32; 6] = [12.0, 16.0, 22.0, 32.0, 48.0, 72.0];
const LATIN: &str = "The quick brown fox jumps over the lazy dog 0123456789";
const THAI: &str = "น้ำใสใต้ต้นไม้ใหญ่ ปู่ย่าเที่ยวชมนกน้อยร้องเพลง ๐๑๒๓๔๕๖๗๘๙";
const CELL: f32 = 46.0;
/// Pictures that are kept.
const MOST_PICTURES: usize = 120;

const PREVIEW: usize = 0;
const CHARACTERS: usize = 1;

fn log(s: &str) {
    rt::log(&format!("fonts: {s}"));
}

fn load(path: &str) -> Result<(Info, Vec<u8>), String> {
    let wrong = || tr("This is not a font that Ochre can use. TTF and OTF files work.").to_owned();
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MOST_BYTES {
        return Err(tr("The file is too large.").into());
    }
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let info = Info::read(&data).filter(|i| !i.chars.is_empty()).ok_or_else(wrong)?;
    Ok((info, data))
}

struct Loaded {
    info: Info,
    pen: Pen,
    blocks: Vec<usize>,
}

/// `NotoSans-Bold` for `/sys/fonts/NotoSans-Bold.ttf`
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |n| n.0)
}

fn system_fonts() -> Vec<String> {
    let files = std::fs::read_dir(FOLDER).into_iter().flatten().flatten().map(|f| f.path().to_string_lossy().replace('\\', "/"));
    let mut all: Vec<String> = files.filter(|p| p.ends_with(".ttf") || p.ends_with(".otf")).collect();
    all.sort();
    all
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum What {
    Text(String, u32, u32),
    Row(Vec<char>),
    One(char),
}

struct Fonts {
    files: Vec<String>,
    picked: usize,
    page: usize,
    now: Option<Result<Loaded, String>>,
    coming: Option<Receiver<Result<Loaded, String>>>,
    own: String,
    /// In the list of the blocks that the font has; 0 is all of them.
    block: usize,
    chosen: Option<char>,
    pictures: HashMap<What, (ImageId, Vec2, u64)>,
    scale: f32,
}

impl Fonts {
    fn new(file: Option<&String>) -> Self {
        let mut f = Self {
            files: system_fonts(),
            picked: 0,
            page: PREVIEW,
            now: None,
            coming: None,
            own: String::new(),
            block: 0,
            chosen: None,
            pictures: HashMap::new(),
            scale: 0.0,
        };
        log(&format!("{} fonts of the system", f.files.len()));
        // The font of the system comes first, not the bold one that the alphabet puts there.
        f.picked = f.files.iter().position(|p| stem(p) == "NotoSans-Regular").unwrap_or(0);
        match file {
            Some(path) => f.open(path),
            None => f.start(),
        }
        f
    }

    fn open(&mut self, path: &str) {
        self.picked = self.files.iter().position(|p| p == path).unwrap_or_else(|| {
            self.files.push(path.to_owned());
            self.files.len() - 1
        });
        self.start();
    }

    fn start(&mut self) {
        let Some(path) = self.files.get(self.picked).cloned() else { return };
        let (to, news) = channel();
        let wake = alovira::waker();
        std::thread::spawn(move || {
            let new = load(&path).and_then(|(info, data)| {
                let pen = Pen::new(data).ok_or_else(|| tr("This is not a font that Ochre can use. TTF and OTF files work.").to_owned())?;
                Ok(Loaded { blocks: info.blocks(), info, pen })
            });
            _ = to.send(new);
            wake.wake();
        });
        (self.coming, self.block, self.chosen) = (Some(news), 0, None);
    }

    fn forget(&mut self, ui: &mut Ui) {
        for (_, (id, ..)) in self.pictures.drain() {
            ui.ctx.remove_image(id);
        }
    }

    fn news(&mut self, ui: &mut Ui) {
        if let Some(new) = self.coming.as_ref().and_then(|c| c.try_recv().ok()) {
            if let Ok(l) = &new {
                log(&format!("showing a font with {} characters", l.info.chars.len()));
            }
            self.forget(ui);
            (self.now, self.coming) = (Some(new), None);
        }
        let scale = ui.ctx.pixels_per_point();
        if self.scale != scale {
            self.forget(ui);
            self.scale = scale;
        }
        if self.pictures.len() > MOST_PICTURES {
            let frame = ui.ctx.frame();
            self.pictures.retain(|_, (id, _, seen)| {
                let keep = *seen + 1 >= frame;
                if !keep {
                    ui.ctx.remove_image(*id);
                }
                keep
            });
        }
    }

    /// A picture of something in this font, and its size in points.
    fn picture(&mut self, ui: &mut Ui, what: What) -> Option<(ImageId, Vec2)> {
        let frame = ui.ctx.frame();
        if let Some((id, size, seen)) = self.pictures.get_mut(&what) {
            *seen = frame;
            return Some((*id, *size));
        }
        let Some(Ok(l)) = &mut self.now else { return None };
        let d = match &what {
            What::Text(text, size, width) => l.pen.text(text, *size as f32, *width as f32, self.scale),
            What::Row(chars) => l.pen.cells(chars, CELL, 24.0, self.scale),
            What::One(c) => l.pen.cells(&[*c], 132.0, 84.0, self.scale),
        };
        let size = vec2(d.width as f32, d.height as f32) / self.scale;
        let id = ui.ctx.add_image(d.width, d.height, d.rgba)?;
        self.pictures.insert(what, (id, size, frame));
        Some((id, size))
    }

    /// Shows text in this font.
    fn sample(&mut self, ui: &mut Ui, text: &str, size: f32) {
        let width = ui.available_width().floor().max(40.0);
        let Some((id, area)) = self.picture(ui, What::Text(text.to_owned(), size as u32, width as u32)) else { return };
        let pad = Pen::pad(size);
        let r = ui.allocate(vec2(width, area.y - 2.0 * pad));
        let ink = ui.surface.text();
        draw(ui, vec2(r.min.x - pad, r.min.y - pad), area, id, ink);
        ui.describe(|| alovira::access::AccessNode::new(ui_id(size, text), alovira::access::Role::Label, r, text));
    }

    fn preview(&mut self, ui: &mut Ui) {
        let Some(Ok(l)) = &self.now else { return };
        let title = Some(l.info.title()).filter(|t| !t.is_empty()).unwrap_or_else(|| stem(&self.files[self.picked]).to_owned());
        let (latin, thai) = (l.info.has("Aafg"), l.info.has("กขฮ"));
        let facts = format!(
            "{} {}  ·  {} {}{}",
            grouped(l.info.chars.len()),
            tr("characters"),
            grouped(l.info.glyphs.into()),
            tr("shapes"),
            if l.info.mono { format!("  ·  {}", tr("all of the same width")) } else { String::new() }
        );
        let narrow = kit::is_narrow(ui);
        Scroll::vertical().id(("preview", self.picked)).show(ui, |ui| {
            ui.padded(if narrow { 14.0 } else { 24.0 }, |ui| {
                ui.spacing = 6.0;
                ui.heading(title);
                ui.secondary(facts);
                ui.space(8.0);
                let width = ui.available_width().min(kit::PAGE);
                ui.add(TextField::new(tr("Type your own words"), &mut self.own).width(width).max_length(200));
                ui.space(8.0);
                let own = self.own.trim().to_owned();
                let mut samples: Vec<&str> = Vec::new();
                if own.is_empty() {
                    samples.extend(latin.then_some(LATIN));
                    samples.extend(thai.then_some(THAI));
                } else {
                    samples.push(&own);
                }
                let first: String;
                if samples.is_empty() {
                    let Some(Ok(l)) = &self.now else { return };
                    first = l.info.chars.iter().filter(|c| c.is_alphanumeric()).take(40).collect();
                    samples.push(&first);
                }
                if !thai && own.is_empty() {
                    ui.secondary(tr("This font has no Thai letters. Programs take them from another font."));
                    ui.space(6.0);
                }
                if !own.is_empty() && matches!(&self.now, Some(Ok(l)) if !l.info.has(&own)) {
                    ui.secondary(tr("Some of these characters are not in this font."));
                    ui.space(6.0);
                }
                for size in SIZES {
                    ui.caption(format!("{size}"));
                    for text in &samples {
                        self.sample(ui, text, size);
                    }
                    ui.space(10.0);
                }
            });
        });
    }

    fn characters(&mut self, ui: &mut Ui) {
        let Some(Ok(l)) = &self.now else { return };
        let mut names = vec![format!("{} ({})", tr("All characters"), grouped(l.info.chars.len()))];
        names.extend(l.blocks.iter().map(|b| format!("{} ({})", tr(BLOCKS[*b].0), l.info.block(*b).len())));
        let all = ui.available().shrink(12.0);
        let id = ui.id();
        let top = rect(all.min.x, all.min.y, all.width(), 36.0);
        ui.at(id.with("block"), top, |ui| {
            let width = ui.available_width().min(300.0);
            if ui.combo_sized(tr("Kind of characters"), &mut self.block, &names, width) {
                self.chosen = None;
            }
        });
        let Some(Ok(l)) = &self.now else { return };
        let which = self.block.checked_sub(1).and_then(|b| l.blocks.get(b)).copied().unwrap_or(usize::MAX);
        let chars: Vec<char> = l.info.block(which).iter().copied().filter(|c| !c.is_whitespace()).collect();
        // The large picture stands at the side, or below in a narrow window.
        let (mut grid, mut large) = (all, None);
        grid.min.y += 46.0;
        if self.chosen.is_some() {
            if all.width() > 560.0 {
                grid.max.x -= 190.0;
                large = Some(rect(grid.max.x + 10.0, grid.min.y, 180.0, 262.0));
            } else {
                grid.max.y -= 150.0;
                large = Some(rect(grid.min.x, grid.max.y + 6.0, grid.width(), 144.0));
            }
        }
        let columns = ((grid.width() - 10.0) / CELL).floor().max(1.0) as usize;
        let rows = chars.len().div_ceil(columns);
        // The keyboard goes through the characters, too.
        let here = self.chosen.and_then(|c| chars.binary_search(&c).ok());
        let mut to = None;
        if ui.ctx.has_keyboard() {
            use alovira::Key::{Down, Left, Right, Up};
            for (key, by) in [(Left, -1), (Right, 1), (Up, -(columns as isize)), (Down, columns as isize)] {
                if ui.ctx.input.take_key(key) {
                    to = Some(here.map_or(0, |i| i.saturating_add_signed(by).min(chars.len().saturating_sub(1))));
                }
            }
            if here.is_some() && ui.ctx.take_escape() {
                self.chosen = None;
            }
        }
        ui.at(id.with("grid"), grid, |ui| {
            ui.spacing = 0.0;
            let scroll = Scroll::vertical().id(("chars", self.picked, self.block));
            if let Some(i) = to {
                self.chosen = chars.get(i).copied();
                let (top, y) = ((i / columns) as f32 * CELL, scroll.offset(ui).y);
                if top < y || top + CELL > y + grid.height() {
                    scroll.scroll_to(ui, vec2(0.0, (top - 0.4 * grid.height()).max(0.0)));
                }
            }
            scroll.show_rows(ui, CELL, rows, |ui, shown| {
                for row in shown {
                    self.row(ui, row, &chars[row * columns..((row + 1) * columns).min(chars.len())]);
                }
            });
        });
        if let (Some(r), Some(c)) = (large, self.chosen) {
            ui.at(id.with("large"), r, |ui| self.large(ui, c, r));
        }
    }

    fn row(&mut self, ui: &mut Ui, row: usize, part: &[char]) {
        let id = ui.id().with(("row", row));
        let r = ui.allocate(vec2(CELL * part.len() as f32, CELL));
        let s = ui.surface;
        for (i, c) in part.iter().enumerate() {
            let cell = rect(r.min.x + CELL * i as f32, r.min.y, CELL, CELL);
            let at = ui.interact(id.with(i), cell, Sense::Press);
            if at.clicked {
                self.chosen = Some(*c);
                ui.ctx.request_repaint();
            }
            if self.chosen == Some(*c) || at.hovered {
                ui.painter().fill(cell.shrink(2.0), Corners::Round(8.0), if self.chosen == Some(*c) { s.strong_fill() } else { s.fill() });
            }
        }
        if let Some((image, size)) = self.picture(ui, What::Row(part.to_vec())) {
            draw(ui, r.min, size, image, s.text());
        }
    }

    fn large(&mut self, ui: &mut Ui, c: char, r: Rect) {
        let s = ui.surface;
        ui.painter().fill(r, Corners::Round(10.0), s.fill());
        if let Some((image, size)) = self.picture(ui, What::One(c)) {
            let x = if r.width() > 200.0 { r.min.x + 4.0 } else { r.center().x - 0.5 * size.x };
            draw(ui, vec2(x, r.min.y + 4.0), size, image, s.text());
        }
        let rest = if r.width() > 200.0 {
            rect(r.min.x + 148.0, r.min.y + 24.0, r.width() - 156.0, 116.0)
        } else {
            rect(r.min.x + 12.0, r.min.y + 142.0, 156.0, 116.0)
        };
        ui.at(ui.id().with("words"), rest, |ui| {
            ui.spacing = 6.0;
            let code = u32::from(c);
            ui.strong(format!("U+{code:04X}"));
            if let Some(b) = BLOCKS.iter().find(|b| (b.1..=b.2).contains(&code)) {
                ui.secondary(tr(b.0));
            }
            if ui.add(Button::new(tr("Copy")).icon(icons::COPY).small()).clicked {
                ui.ctx.copy_text(c.to_string());
                ui.toast_with(icons::CHECK, tr("Copied to the clipboard"));
            }
        });
    }

    fn about(&mut self, ui: &mut Ui) {
        let Some(Ok(l)) = &self.now else { return };
        let path = &self.files[self.picked];
        kit::page(ui, "about", &l.info.title(), |ui| {
            let file = [("File", path.clone())];
            for (name, text) in file.iter().chain(&l.info.facts) {
                ui.keyed(name, |ui| {
                    ui.spacing = 2.0;
                    ui.caption(tr(name));
                    ui.label(text.as_str());
                });
            }
        });
    }

    fn rows(&self) -> Vec<(Icon, String)> {
        self.files.iter().map(|f| (if f.starts_with(FOLDER) { icons::TEXT } else { icons::DOCUMENT }, stem(f).to_owned())).collect()
    }

    fn pick(&mut self, new: usize) {
        if new != self.picked {
            self.picked = new;
            self.start();
        }
    }
}

fn ui_id(size: f32, text: &str) -> alovira::Id {
    alovira::Id::new(("sample", size as u32, text))
}

/// Puts a picture on whole pixels, so that it stays sharp.
fn draw(ui: &mut Ui, at: Vec2, size: Vec2, image: ImageId, ink: Color) {
    let scale = ui.ctx.pixels_per_point();
    let whole = |v: f32| (v * scale).round() / scale;
    let r = rect(whole(at.x), whole(at.y), size.x, size.y);
    ui.painter().image_part(r, Corners::Round(0.0), image, rect(0.0, 0.0, 1.0, 1.0), ink);
}

/// `65,535`
fn grouped(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Program for Fonts {
    fn header(&mut self, ui: &mut Ui) {
        let mut picked = self.picked;
        kit::sections_menu(ui, &mut picked, &self.rows());
        self.pick(picked);
        let narrow = kit::is_narrow(ui);
        ui.row_right(|ui| {
            let open = if narrow {
                tool(ui, icons::FOLDER_OPEN, tr("Open a font file (Ctrl+O)"))
            } else {
                ui.add(Button::new(tr("Open…")).icon(icons::FOLDER_OPEN)).tooltip(ui, "Ctrl+O").clicked
            };
            if open || ui.ctx.has_keyboard() && ui.ctx.input.take_shortcut('o') {
                ui.ctx.choose_files(FileDialog::open("font").title(tr("Open a font file")).kind(tr("Fonts"), &["ttf", "otf"]).starts_in("/home"));
            }
            ui.segmented(&mut self.page, &[tr("Preview"), tr("Characters"), tr("About")]);
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.news(ui);
        if let Some(path) = ui.ctx.chosen_files("font").and_then(|f| f.into_iter().next()) {
            self.open(&path.to_string_lossy());
        }
        let mut picked = self.picked;
        let rows = self.rows();
        kit::sections(ui, &mut picked, &rows, |ui, _| match &self.now {
            None => {
                if self.files.is_empty() {
                    kit::empty(ui, icons::TEXT, tr("No fonts"), tr("Open a font file to see it."), None);
                }
            }
            Some(Err(e)) => {
                let (name, e) = (stem(&self.files[self.picked]).to_owned(), e.clone());
                kit::empty(ui, icons::DOCUMENT_ALERT, &name, &e, None);
            }
            Some(Ok(_)) => match self.page {
                PREVIEW => self.preview(ui),
                CHARACTERS => self.characters(ui),
                _ => self.about(ui),
            },
        });
        self.pick(picked);
    }
}

fn command(args: &[String]) -> i32 {
    let one = |path: &str| match load(path) {
        Ok((i, _)) => {
            let thai = if i.has("กขฮ") { "with" } else { "without" };
            println!("fonts: {}: {} characters, {} shapes, {thai} Thai", i.title(), i.chars.len(), i.glyphs);
            log(&format!("{}: {} characters, {thai} Thai", i.title(), i.chars.len()));
            true
        }
        Err(e) => {
            println!("fonts: refused {path}: {e}");
            log(&format!("refused {path}"));
            false
        }
    };
    let good = match args {
        [a] if a == "--list" => system_fonts().iter().filter(|f| !one(f)).count() == 0,
        [a, file] if a == "--info" => one(file),
        _ => {
            println!("usage: fonts [FILE | --list | --info FILE]");
            return 2;
        }
    };
    i32::from(!good)
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a.starts_with("--")) {
        std::process::exit(command(&args));
    }
    App::new("Fonts").size(900.0, 640.0).run_program(Fonts::new(args.first()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_numbers() {
        assert_eq!((stem("/sys/fonts/NotoSans-Bold.ttf"), stem("a.b.otf"), stem("x")), ("NotoSans-Bold", "a.b", "x"));
        assert_eq!((grouped(7), grouped(1234), grouped(65535000)), ("7".into(), "1,234".into(), "65,535,000".into()));
    }
}
