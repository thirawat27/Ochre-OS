//! Screen Recorder: films the screen, or a part of it, into /home/Videos as Motion JPEG in AVI.
//!
//! From a terminal: `recorder --record SECONDS [FILE] [--rate N] [--half]`, `recorder --info FILE`.

mod avi;
mod jpeg;
mod record;

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use abi::{Rect as Area, ScreenPlace, win};
use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Command, Key, Picture, files, icons, kit};

use notepad::parts::tool;
use record::{Done, Plan, Shared, Source};

const FOLDER: &str = "/home/Videos";
/// Pictures in a second.
const RATES: [u32; 4] = [5, 10, 15, 25];
/// Minutes.
const LIMITS: [u32; 4] = [1, 5, 15, 60];
const WAITS: [u64; 4] = [0, 3, 5, 10];
/// What stays free on the disk.
const ROOM: u64 = 64 << 20;
/// So many screens have a button of their own.
const SCREENS: usize = 3;
const PANEL: (i32, i32) = (344, 60);

fn log(s: &str) {
    rt::log(&format!("recorder: {s}"));
}

/// The screen as the user sees it.
struct Screen {
    area: Area,
    /// The arrow, for computers where the graphics card draws it: then it is in no picture.
    arrow: Option<image::Image>,
    /// The disk with this folder has to have room.
    folder: String,
}

impl Screen {
    fn new(area: Area, folder: &str) -> Self {
        let arrow = std::fs::read("/sys/icons/cursor-32.png").ok().and_then(|f| image::decode(&f).ok());
        Self { area, arrow, folder: folder.to_owned() }
    }
}

impl Source for Screen {
    fn take(&mut self, pixels: &mut [u64]) -> Result<(), String> {
        rt::win::screen_part(self.area, pixels).map_err(|e| match -e {
            abi::err::EPERM => tr("This program may not take pictures of the screen.").to_owned(),
            abi::err::EINVAL => tr("The size of the screen has changed.").to_owned(),
            _ => format!("{} ({})", tr("The screen cannot be read."), abi::err::name(e)),
        })?;
        let s = rt::win::screen_info();
        if s.flags & 1 != 0
            && let Some(a) = &self.arrow
        {
            // The tip of the arrow is not in the corner of its picture.
            put(pixels, self.area, a, (s.cursor_x - 5, s.cursor_y - 3));
        }
        Ok(())
    }

    fn has_room(&mut self) -> bool {
        // What does not say how much is free will say when it is full.
        rt::fs::space(&self.folder).map_or(true, |s| s.free > ROOM)
    }
}

/// Draws a small picture over the pixels of a part of the desktop.
fn put(pixels: &mut [u64], area: Area, small: &image::Image, at: (i32, i32)) {
    for (i, p) in small.pixels.iter().enumerate() {
        let (x, y) = (at.0 + (i as u32 % small.width) as i32, at.1 + (i as u32 / small.width) as i32);
        let a = u64::from(p >> 24);
        if a == 0 || !area.contains(x, y) {
            continue;
        }
        let to = &mut pixels[((y - area.y) * area.w + x - area.x) as usize];
        *to = [(32, 16), (16, 8), (0, 0)].iter().fold(*to & 0xffff << 48, |all, (high, low)| {
            let (new, old) = (u64::from(p >> low & 0xff) * 257, *to >> high & 0xffff);
            all | ((new * a + old * (255 - a)) / 255) << high
        });
    }
}

/// A new file with the time as its name.
fn new_file() -> std::io::Result<(String, File)> {
    std::fs::create_dir_all(FOLDER)?;
    let (y, mo, d, h, mi, s) = rt::time::civil(rt::time::local_secs());
    let name = format!("{FOLDER}/Recording {y}-{mo:02}-{d:02} {h:02}{mi:02}{s:02}");
    let mut n = 1;
    loop {
        let path = if n == 1 { format!("{name}.avi") } else { format!("{name} ({n}).avi") };
        match File::create_new(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            other => return other.map(|f| (path, f)),
        }
    }
}

/// Records into a file, which goes away again if nothing came into it.
fn record_file(path: String, file: File, plan: &Plan, mut screen: Screen, shared: &Shared) -> Result<Option<Done>, String> {
    log(&format!("{} x {}, {} pictures in a second", plan.width, plan.height, plan.rate));
    let r = record::record(BufWriter::with_capacity(1 << 18, file), plan, &mut screen, shared).and_then(|r| {
        let Some((done, out)) = r else { return Ok(None) };
        out.get_ref().sync_all().map_err(|e| e.to_string())?;
        Ok(Some(Done { path: path.clone(), ..done }))
    });
    match &r {
        Ok(Some(d)) => log(&format!("saved {} ({} pictures, {} KB)", d.path, d.pictures, d.size / 1024)),
        Ok(None) => _ = std::fs::remove_file(&path),
        Err(e) => {
            _ = std::fs::remove_file(&path);
            log(&format!("failed: {e}"));
        }
    }
    r
}

/// Minutes and seconds.
fn clock(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

/// What the user chose in the first window.
#[derive(Clone, Copy)]
struct Wish {
    /// Among the screens; the one after them is an area.
    part: usize,
    rate: usize,
    half: usize,
    limit: usize,
    wait: usize,
}

/// A screen or an area, to choose what is filmed.
fn part_tile(ui: &mut Ui, icon: Icon, name: &str, on: bool) -> bool {
    let id = ui.name(("part", name));
    let r = ui.allocate_response(id, vec2(ui.available_width(), 80.0), Sense::Click);
    ui.focusable(&r);
    kit::plate(ui, r.rect, 14.0);
    let round = ui.ctx.theme.corners(14.0, r.rect.size());
    let (accent, text, quiet, hover) = (ui.ctx.theme.accent, ui.surface.text(), ui.surface.secondary(), ui.surface.fill());
    if on {
        ui.painter().fill(r.rect, round, accent.alpha(0.12));
        ui.painter().stroke(r.rect, round, 2.0, accent);
    } else if r.hovered {
        ui.painter().fill(r.rect, round, hover.fade(0.6));
    }
    let style = ui.ctx.theme.body().weight(if on { Weight::Semibold } else { Weight::Regular }).max_lines(1);
    let l = ui.layout_text(name, &style, Some((r.rect.width() - 12.0).max(20.0)));
    let x = r.rect.center().x;
    ui.painter().icon(vec2(x, r.rect.min.y + 28.0), 26.0, icon, if on { accent } else { quiet });
    ui.painter().text(vec2(x - 0.5 * l.size.x, r.rect.min.y + 48.0), &l, text);
    ui.focus_ring(id, r.rect, round);
    ui.describe(|| AccessNode::new(id, Role::Button, r.rect, name).selected(on));
    r.clicked
}

/// Asks how to record. Nothing when the user closes the window.
fn choose(mut w: Wish, wrong: Option<&str>) -> Option<Wish> {
    let mut chosen = None;
    let count = rt::win::screens().len().clamp(1, SCREENS);
    let mut parts: Vec<String> = (1..=count).map(|n| if count == 1 { tr("Whole screen").to_owned() } else { format!("{} {n}", tr("Screen")) }).collect();
    parts.push(tr("Area").into());
    w.part = w.part.min(count);
    let height = if wrong.is_some() { 520.0 } else { 436.0 };
    App::new("Screen Recorder").size(540.0, height).fixed_size().run(|ui| {
        ui.padded(20.0, |ui| {
            let width = ui.available_width();
            if let Some(text) = wrong {
                Banner::error(tr("Nothing was recorded")).text(text).show(ui);
                ui.space(4.0);
            }
            kit::headline(ui, tr("What to record"));
            ui.grid(parts.len(), 10.0, |ui, i| {
                if part_tile(ui, if i < count { icons::DISPLAY } else { icons::CROP }, &parts[i], w.part == i) {
                    w.part = i;
                }
            });
            ui.space(4.0);
            kit::card(ui, |ui| {
                ui.spacing = 9.0;
                let mut ask = |title: &str, now: &mut usize, names: &[String]| {
                    ui.row(|ui| {
                        let room = ui.available_width();
                        ui.column(0.42 * room, |ui| ui.label(title));
                        ui.row_right(|ui| ui.add(Segmented::new(now, names).width(0.56 * room)));
                    });
                };
                ask(tr("Pictures in a second"), &mut w.rate, &RATES.map(|r| r.to_string()));
                ask(tr("Size of the picture"), &mut w.half, &[tr("Full").to_owned(), tr("Half").to_owned()]);
                ask(tr("Ends by itself after"), &mut w.limit, &LIMITS.map(|m| format!("{m} {}", tr("min"))));
                ask(tr("Wait before it starts"), &mut w.wait, &WAITS.map(|d| if d == 0 { tr("No wait").to_owned() } else { format!("{d} {}", tr("sec")) }));
            });
            ui.space(4.0);
            let go = ui.add(Button::new(tr("Record")).icon(icons::RECORD_SOLID).prominent().large().width(width)).clicked;
            ui.space(2.0);
            ui.caption(tr("The film goes to the folder Videos. It has no sound."));
            if go || ui.ctx.input.take_key(Key::Enter) {
                chosen = Some(w);
                ui.ctx.command(Command::Close);
            }
            if ui.ctx.take_escape() {
                ui.ctx.command(Command::Close);
            }
        });
    });
    chosen
}

/// Lets the user draw the area on the screens. Nothing if they gave up.
fn pick() -> Result<Option<Area>, String> {
    let all = rt::win::screens().iter().fold(Area::default(), |all, s| all.union(&s.rect));
    let mut pixels = vec![0; (all.w * all.h) as usize];
    Screen { area: all, arrow: None, folder: String::new() }.take(&mut pixels)?;
    // Nothing lies behind the screen.
    pixels.iter_mut().for_each(|p| *p |= 0xffff << 48);
    let picture = Picture::from_window((all.w as u32, all.h as u32, pixels));
    Ok(shot::pick::pick(&mut Some(picture), (all.x, all.y), None).map(|r| r.offset(all.x, all.y)))
}

/// Where the panel is in no picture, if there is such a place.
fn place(area: Area, screens: &[ScreenPlace]) -> (i32, i32) {
    const GAP: i32 = 12;
    let corners = |s: &ScreenPlace| {
        let (left, top) = (s.room.x + GAP, s.room.y + GAP);
        let (right, bottom) = (s.room.right() - PANEL.0 - GAP, s.room.bottom() - PANEL.1 - GAP);
        [(right, bottom), (left, bottom), (right, top), (left, top)]
    };
    let all: Vec<(i32, i32)> = screens.iter().flat_map(corners).collect();
    let free = all.iter().find(|p| Area::new(p.0, p.1, PANEL.0, PANEL.1).intersect(&area).is_empty());
    free.or(all.first()).copied().unwrap_or_default()
}

/// The small window that stays while it records.
fn panel(at: (i32, i32), limit: Duration, shared: &Shared) {
    App::new("Screen Recorder").size(PANEL.0 as f32, PANEL.1 as f32).position(at.0, at.1).frameless().transparent().flags(win::TOPMOST).run(|ui| {
        let all = ui.area();
        // As the notice of a screenshot is.
        let ground = Color::hex(if ui.ctx.theme.dark { 0x1b1b20 } else { 0xf5f5f8 });
        ui.painter().fill(all, Corners::Round(14.0), ground);
        // It can be moved out of the way.
        if ui.interact(ui.id().with("ground"), all, Sense::Press).pressed {
            ui.ctx.command(Command::DragWindow);
        }
        ui.ctx.request_repaint_after(Duration::from_millis(200));
        let (paused, wait) = (shared.paused.load(Relaxed), shared.wait.load(Relaxed));
        let runs = !paused && wait == 0;
        let ink = if runs { ui.ctx.theme.danger } else { ui.surface.tertiary() };
        ui.painter().fill(Rect::from_center_size(vec2(24.0, all.center().y), Vec2::splat(12.0)), Corners::Round(6.0), ink);
        ui.at(ui.id().with("text"), rect(42.0, 10.0, 190.0, 42.0), |ui| {
            ui.spacing = 1.0;
            if wait > 0 {
                ui.strong(format!("{} {}", tr("Starts in"), wait.div_ceil(1000)));
            } else {
                ui.strong(format!("{} / {}", clock(shared.lasts.load(Relaxed)), clock(limit.as_millis() as u64)));
            }
            let size = files::size(shared.size.load(Relaxed));
            ui.caption(if paused { format!("{}  ·  {size}", tr("Paused")) } else { size });
        });
        let mut stops = ui.ctx.take_escape() || shared.end.lock().is_ok_and(|e| e.is_some());
        ui.at(ui.id().with("buttons"), rect(232.0, 12.0, 102.0, 36.0), |ui| {
            ui.row_right(|ui| {
                // Their names have no room in so small a window.
                if ui.add(Button::icon_only(if paused { icons::PLAY } else { icons::PAUSE })).clicked {
                    shared.paused.store(!paused, Relaxed);
                }
                stops |= ui.add(Button::icon_only(icons::STOP).prominent()).clicked;
            });
        });
        if stops {
            ui.ctx.command(Command::Close);
        }
    });
}

/// The first picture of a film.
fn first_picture(path: &str) -> Option<Picture> {
    let mut f = File::open(path).ok()?;
    let (at, size) = *avi::read(&mut f).ok()?.pictures.first()?;
    let p = image::decode(&part(&mut f, at, size).ok()?).ok()?;
    let wide = |p: &u32| [24, 16, 8, 0].iter().fold(0u64, |all, s| (all << 16) | (u64::from(p >> s & 0xff) * 257));
    Some(Picture::from_window((p.width, p.height, p.pixels.iter().map(wide).collect())).smaller(840))
}

fn part(f: &mut File, at: u64, size: u32) -> std::io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(at))?;
    let mut data = Vec::new();
    f.take(size.into()).read_to_end(&mut data)?;
    Ok(data)
}

/// Shows what became of it. Returns whether to record another one.
fn show(done: &Done) -> bool {
    const SHOWN: Vec2 = vec2(420.0, 236.0);
    let (mut again, mut deletes) = (false, false);
    let mut picture = first_picture(&done.path);
    let shape = picture.as_ref().map_or(SHOWN, Picture::size);
    let shape = shape * (SHOWN.x / shape.x).min(SHOWN.y / shape.y);
    let mut image = None;
    let mut wrong: Option<String> = None;
    let height = if done.early.is_some() { 482.0 } else { 398.0 };
    App::new("Screen Recorder").size(460.0, height).fixed_size().run(|ui| {
        if let Some(p) = picture.take() {
            image = p.upload(ui.ctx);
        }
        ui.padded(20.0, |ui| {
            let place = ui.allocate(SHOWN);
            let ground = ui.surface.text().alpha(0.06);
            ui.painter().fill(place, Corners::Round(8.0), ground);
            if let Some(i) = image {
                ui.painter().image(Rect::from_center_size(place.center(), shape), 6.0, i);
            }
            ui.space(6.0);
            ui.strong(tr("Recording saved"));
            ui.caption(done.path.rsplit('/').next().unwrap_or(&done.path));
            ui.caption(format!("{}  ·  {}", clock(done.lasts.as_millis() as u64), files::size(done.size)));
            if let Some(text) = &done.early {
                ui.space(4.0);
                Banner::warning(tr("It ended early")).text(text.as_str()).show(ui);
            }
            if let Some(text) = &wrong {
                ui.caption(text.as_str());
            }
        });
        let all = ui.area();
        ui.at(ui.id().with("buttons"), rect(20.0, all.max.y - 56.0, all.width() - 40.0, 36.0), |ui| {
            ui.row_right(|ui| {
                if tool(ui, icons::TRASH, tr("Delete")) {
                    deletes = true;
                }
                if tool(ui, icons::FOLDER, tr("Show in Files")) {
                    _ = files::start("files", &[FOLDER]);
                }
                again = ui.add(Button::new(tr("New recording"))).clicked;
                if files::program_for(&done.path).is_some() && ui.add(Button::new(tr("Play")).icon(icons::PLAY).prominent()).clicked && !files::open(&done.path)
                {
                    wrong = Some(tr("It cannot be opened.").into());
                }
            });
        });
        let title = tr("Delete this recording?");
        if ui.alert(&mut deletes, title, tr("The file is gone for good."), &[tr("Cancel"), tr("Delete")]) == Some(1) {
            match std::fs::remove_file(&done.path) {
                Ok(()) => {
                    log("deleted");
                    ui.ctx.command(Command::Close);
                }
                Err(e) => wrong = Some(e.to_string()),
            }
        }
        if again || ui.ctx.take_escape() {
            ui.ctx.command(Command::Close);
        }
    });
    again
}

/// Records with the panel on the screen. Nothing if the user gave up before it began.
fn session(w: &Wish) -> Result<Option<Done>, String> {
    let screens = rt::win::screens();
    // The window before has to be gone.
    std::thread::sleep(Duration::from_millis(400));
    let area = match screens.iter().take(SCREENS).nth(w.part) {
        Some(s) => s.rect,
        None => match pick()? {
            Some(a) => a,
            None => return Ok(None),
        },
    };
    let mut screen = Screen::new(area, FOLDER);
    // The system asks the user now if it has to, and not when the film runs.
    screen.take(&mut vec![0; (area.w * area.h) as usize])?;
    let plan = Plan {
        width: area.w as usize,
        height: area.h as usize,
        rate: RATES[w.rate],
        half: w.half == 1,
        wait: Duration::from_secs(WAITS[w.wait]),
        limit: Duration::from_secs(u64::from(LIMITS[w.limit]) * 60),
    };
    let (path, file) = new_file().map_err(|e| format!("{} ({e})", tr("The recording cannot be written.")))?;
    let shared = Arc::new(Shared::default());
    shared.wait.store(plan.wait.as_millis() as u64, Relaxed);
    let thread = std::thread::spawn({
        let shared = shared.clone();
        move || {
            let r = record_file(path, file, &plan, screen, &shared);
            if let Ok(mut end) = shared.end.lock() {
                *end = Some(r);
            }
        }
    });
    panel(place(area, &screens), plan.limit, &shared);
    shared.stop.store(true, Relaxed);
    let end = thread.join().ok().and_then(|()| shared.end.lock().ok()?.take());
    end.unwrap_or_else(|| Err(tr("The recording cannot be written.").into()))
}

/// Reads all pictures of a film.
fn info(path: &str) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let film = avi::read(&mut f).map_err(|e| e.to_string())?;
    let mut whole = 0;
    for (at, size) in film.pictures.iter().filter(|p| p.1 > 0) {
        let p = image::decode(&part(&mut f, *at, *size).map_err(|e| e.to_string())?).map_err(|e| format!("{e:?}"))?;
        if (p.width, p.height) != (film.width, film.height) {
            return Err("a picture has another size".into());
        }
        whole += 1;
    }
    let count = film.pictures.len();
    Ok(format!("{} x {}, {count} pictures at {} a second, {whole} different ones, all are good", film.width, film.height, film.rate))
}

/// The commands for a terminal.
fn command(args: &[String]) -> i32 {
    const USAGE: &str = "usage: recorder [--record SECONDS [FILE] [--rate N] [--half] | --info FILE]";
    let mut rest = args[1..].iter();
    if args[0] == "--info" && args.len() == 2 {
        let r = info(&args[1]);
        let (Ok(text) | Err(text)) = &r;
        println!("recorder: {}: {text}", args[1]);
        return i32::from(r.is_err());
    }
    let seconds = rest.next().and_then(|s| s.parse::<u64>().ok()).filter(|s| (1..=3600).contains(s));
    let (Some(seconds), "--record") = (seconds, args[0].as_str()) else {
        println!("{USAGE}");
        return 2;
    };
    let (mut path, mut rate, mut half) = (None, 10, false);
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--half" => half = true,
            "--rate" => match rest.next().and_then(|n| n.parse().ok()).filter(|n| (1..=30).contains(n)) {
                Some(n) => rate = n,
                None => {
                    println!("{USAGE}");
                    return 2;
                }
            },
            a if !a.starts_with('-') && path.is_none() => path = Some(a.to_owned()),
            _ => {
                println!("{USAGE}");
                return 2;
            }
        }
    }
    let Some(area) = rt::win::screens().first().map(|s| s.rect) else {
        println!("recorder: there is no screen");
        return 1;
    };
    // A file that is there already is not lost.
    let file = match path {
        Some(p) => File::create_new(&p).map(|f| (p, f)),
        None => new_file(),
    };
    let r = file.map_err(|e| e.to_string()).and_then(|(path, file)| {
        let plan = Plan { width: area.w as usize, height: area.h as usize, rate, half, wait: Duration::ZERO, limit: Duration::from_secs(seconds) };
        let folder = path.rsplit_once('/').map_or(".", |(f, _)| if f.is_empty() { "/" } else { f }).to_owned();
        record_file(path, file, &plan, Screen::new(area, &folder), &Shared::default())
    });
    match r {
        Ok(None) => 0,
        Ok(Some(d)) => {
            let early = d.early.map(|e| format!(": {e}")).unwrap_or_default();
            println!("recorder: {} pictures in {}, {}{early}", d.pictures, d.path, files::size(d.size));
            0
        }
        Err(e) => {
            println!("recorder: {e}");
            1
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(command(&args));
    }
    let mut wish = Wish { part: 0, rate: 1, half: 0, limit: 1, wait: 1 };
    let mut wrong: Option<String> = None;
    while let Some(w) = choose(wish, wrong.take().as_deref()) {
        wish = w;
        match session(&w) {
            Ok(Some(done)) if show(&done) => {}
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(e) => wrong = Some(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_stands_outside_of_the_area() {
        let one = |x| ScreenPlace { output: 0, main: 1, rect: Area::new(x, 0, 1280, 800), room: Area::new(x, 0, 1280, 744) };
        let whole = place(one(0).rect, &[one(0)]);
        assert_eq!(whole, (1280 - PANEL.0 - 12, 744 - PANEL.1 - 12));
        // The lower right corner is in the picture, the lower left one is not.
        assert_eq!(place(Area::new(900, 600, 380, 200), &[one(0)]).0, 12);
        // Another screen is free.
        assert!(place(one(0).rect, &[one(0), one(1280)]).0 > 1280);
        assert_eq!(place(one(0).rect, &[]), (0, 0));
    }

    #[test]
    fn the_arrow_is_drawn_where_it_can_be_seen() {
        let small = image::Image { width: 2, height: 1, pixels: vec![0xffff_0000, 0x0000_ff00] };
        let mut pixels = [0xffff << 48; 4];
        let area = Area::new(10, 10, 2, 2);
        put(&mut pixels, area, &small, (11, 11));
        assert_eq!(pixels, [0xffff << 48, 0xffff << 48, 0xffff << 48, 0xffff_ffff << 32]);
        // Beyond the edges.
        for at in [(9, 10), (-5, -5), (100, 100), (11, 9)] {
            put(&mut pixels, area, &small, at);
        }
        let half = image::Image { width: 1, height: 1, pixels: vec![0x8000_0000] };
        put(&mut pixels, area, &half, (11, 11));
        assert_eq!(pixels[3] >> 40 & 0xff, 0x7f);
    }

    #[test]
    fn times_are_short() {
        assert_eq!([0, 59_999, 60_000, 3_600_000].map(clock), ["0:00", "0:59", "1:00", "60:00"]);
    }
}
