//! Video: plays films, and moving pictures without sound (`video [file]`).

pub mod decode;
pub mod file;
pub mod picture;
pub mod player;
pub mod sound;

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alovira::prelude::*;
use alovira::{Command, FileDialog, Key, icons, kit, waker};

use file::Wrong;
use player::{Player, fit};

const FOLDER: &str = "/home/Videos";
const ENDINGS: [&str; 11] = ["mp4", "m4v", "mov", "webm", "mkv", "avi", "mpg", "mpeg", "m1v", "gif", "3gp"];
/// Seconds that an arrow key goes.
const STEP: f64 = 5.0;
const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
/// Name of the window that fills the screen.
const FULL: &str = "full";
/// Room at the bottom for the tools.
const TOOLS: f32 = 76.0;
/// Seconds after which the tools go away in the full window.
const REST: f64 = 2.5;

type News = (usize, Result<Player, Wrong>);

/// The picture in one of the two windows.
struct Shown {
    window: String,
    image: ImageId,
    size: (usize, usize),
}

struct Video {
    path: String,
    player: Option<Player>,
    wrong: Option<Wrong>,
    /// Number of the last file that was asked for. Older answers do not count.
    asked: usize,
    news: (Sender<News>, Receiver<News>),
    shown: Option<Shown>,
    /// A jump that waits until the one before it has shown its picture.
    wanted: Option<f64>,
    lands: bool,
    /// The file came to its end.
    over: bool,
    volume: u32,
    muted: bool,
    speed: f64,
    repeat: bool,
    full: bool,
    /// When the pointer last moved in the full window.
    moved: f64,
    title: String,
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn time(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
}

fn speed_name(speed: f64) -> String {
    format!("{speed}×")
}

/// What went wrong, for people.
fn told(e: &Wrong) -> String {
    match e {
        Wrong::Io(e) => format!("{}: {e}", tr("Cannot open the file")),
        Wrong::Unknown => tr("This is not a video, or one of a kind that is not known.").into(),
        Wrong::Damaged => tr("The file is damaged.").into(),
        Wrong::NoPictures => tr("The file has no pictures in it. Music can play sound.").into(),
        Wrong::Pictures(name) => format!("{} {name}", tr("Its pictures are of a kind that cannot be played:")),
        Wrong::TooLarge => tr("The pictures are too large.").into(),
    }
}

impl Video {
    fn new() -> Self {
        Self {
            path: String::new(),
            player: None,
            wrong: None,
            asked: 0,
            news: channel(),
            shown: None,
            wanted: None,
            lands: false,
            over: false,
            volume: 100,
            muted: false,
            speed: 1.0,
            repeat: false,
            full: false,
            moved: 0.0,
            title: String::new(),
        }
    }

    /// Plays a file as soon as it is read.
    fn open(&mut self, path: &str) {
        self.path = path.to_owned();
        self.asked += 1;
        (self.player, self.wrong, self.wanted, self.lands, self.over) = (None, None, None, false, false);
        let has_sound = rt::audio::info().present != 0;
        let (path, number, tell) = (path.to_owned(), self.asked, self.news.0.clone());
        std::thread::spawn(move || {
            _ = tell.send((number, Player::open(&path, has_sound.then_some(player::speaker))));
            waker().wake();
        });
    }

    fn choose(&self, ctx: &mut Context) {
        let usual = if std::path::Path::new(FOLDER).is_dir() { FOLDER } else { "/home" };
        let folder = std::path::Path::new(&self.path).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(usual.as_ref());
        ctx.choose_files(FileDialog::open("video").title(tr("Open")).kind(tr("Videos"), &ENDINGS).starts_in(folder));
    }

    fn hear(&mut self, ctx: &mut Context) {
        if let Some(f) = ctx.chosen_files("video").and_then(|f| f.into_iter().next()) {
            self.open(&f.to_string_lossy());
        }
        while let Ok((number, got)) = self.news.1.try_recv() {
            if number != self.asked {
                continue;
            }
            match got {
                Ok(p) => {
                    let size = p.info.pictures.as_ref().map_or((0, 0), |t| (t.width, t.height));
                    rt::log(&format!("video: playing {} ({}x{})", self.path, size.0, size.1));
                    // Such a file is short and is made to go on for ever.
                    self.repeat = self.path.to_ascii_lowercase().ends_with(".gif");
                    p.speed(self.speed);
                    p.play(true);
                    self.lands = true;
                    self.player = Some(p);
                    self.loudness(self.volume, self.muted);
                }
                Err(e) => {
                    rt::log(&format!("video: not opened: {e:?}"));
                    self.wrong = Some(e);
                }
            }
        }
        if let Some(e) = self.player.as_ref().and_then(Player::wrong) {
            self.wrong = Some(e);
            self.player = None;
        }
        if self.player.as_ref().is_some_and(Player::has_ended) {
            if self.repeat {
                self.jump(0.0);
            } else {
                rt::log("video: at the end");
                self.over = true;
                self.play(false);
            }
        }
        let title = if self.path.is_empty() { tr("Video") } else { name_of(&self.path) };
        if title != self.title && ctx.window().is_empty() {
            self.title = title.to_owned();
            ctx.command(Command::SetTitle(self.title.clone()));
        }
    }

    fn long(&self) -> f64 {
        self.player.as_ref().map_or(0.0, |p| p.info.seconds)
    }

    /// The place that is shown, or that will be.
    fn at(&self) -> f64 {
        let at = self.wanted.unwrap_or_else(|| self.player.as_ref().map_or(0.0, Player::time));
        if self.long() > 0.0 { at.min(self.long()) } else { at }
    }

    fn jump(&mut self, to: f64) {
        self.over = false;
        let to = to.max(0.0);
        self.wanted = Some(if self.long() > 0.0 { to.min(self.long()) } else { to });
    }

    fn play(&self, on: bool) {
        if let Some(p) = &self.player {
            p.play(on);
        }
    }

    fn is_playing(&self) -> bool {
        self.player.as_ref().is_some_and(Player::is_playing)
    }

    fn toggle(&mut self) {
        if self.over {
            self.jump(0.0);
        }
        self.play(!self.is_playing());
    }

    fn loudness(&mut self, volume: u32, muted: bool) {
        (self.volume, self.muted) = (volume.min(100), muted);
        if let Some(p) = &self.player {
            p.volume(if muted { 0.0 } else { self.volume as f32 / 100.0 });
        }
    }

    fn go_at(&mut self, speed: f64) {
        self.speed = speed;
        if let Some(p) = &self.player {
            p.speed(speed);
        }
    }

    /// One step slower or faster.
    fn step_speed(&mut self, by: isize) {
        let now = SPEEDS.iter().position(|s| *s == self.speed).unwrap_or(2);
        self.go_at(SPEEDS[now.saturating_add_signed(by).min(SPEEDS.len() - 1)]);
    }

    fn fill(&mut self, ctx: &mut Context, on: bool) {
        if on == self.full || on && self.player.is_none() {
            return;
        }
        self.full = on;
        self.moved = ctx.time();
        if !on {
            return alovira::close_window(FULL);
        }
        let me = rt::win::windows().into_iter().find(|w| w.id == alovira::handle(ctx)).map(|w| w.rect).unwrap_or_default();
        let screen = rt::win::screen_at(me.x + me.w / 2, me.y + me.h / 2).rect;
        let scale = ctx.pixels_per_point();
        let app = App::new("Video").size(screen.w as f32 / scale, screen.h as f32 / scale).position(screen.x, screen.y).frameless();
        app.flags(abi::win::TOPMOST | abi::win::NO_TASKBAR).open(FULL);
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() {
            return;
        }
        if ui.ctx.input.take_shortcut('o') {
            self.fill(ui.ctx, false);
            self.choose(ui.ctx);
        }
        if ui.ctx.input.modifiers.command || ui.ctx.input.modifiers.alt {
            return;
        }
        if ui.ctx.take_escape() {
            self.fill(ui.ctx, false);
        }
        if self.player.is_none() || ui.ctx.wants_keyboard() {
            return;
        }
        if ui.ctx.input.take_key(Key::Space) {
            self.toggle();
        }
        for k in ui.ctx.input.take_keys() {
            // The second letter of each is on the same key of a Thai keyboard.
            match k {
                Key::Left => self.jump(self.at() - STEP),
                Key::Right => self.jump(self.at() + STEP),
                Key::Home => self.jump(0.0),
                Key::Up => self.loudness(self.volume + 5, false),
                Key::Down => self.loudness(self.volume.saturating_sub(5), false),
                Key::Char('m' | 'ท') => self.loudness(self.volume, !self.muted),
                Key::Char('f' | 'ด') => self.fill(ui.ctx, !self.full),
                Key::Char('r' | 'พ') => self.repeat = !self.repeat,
                Key::Char('-' | 'ข') => self.step_speed(-1),
                Key::Char('=' | '+' | 'ช') => self.step_speed(1),
                _ => continue,
            }
            self.moved = ui.ctx.time();
        }
    }

    /// Takes the picture that is due, and draws the last one.
    fn screen(&mut self, ui: &mut Ui, room: Rect) {
        let Some(p) = &self.player else { return };
        let scale = ui.ctx.pixels_per_point();
        p.room((room.width() * scale).max(1.0) as usize, (room.height() * scale).max(1.0) as usize);
        let (due, next) = p.picture();
        if let Some(f) = due {
            self.lands = false;
            let old = self.shown.take_if(|s| s.window == ui.ctx.window());
            let (w, h) = (f.width as u32, f.height as u32);
            let image = match old {
                Some(s) => ui.ctx.update_image(s.image, w, h, f.pixels).then_some(s.image),
                None => ui.ctx.add_image(w, h, f.pixels),
            };
            self.shown = image.map(|image| Shown { window: ui.ctx.window().to_owned(), image, size: f.size });
        }
        if let (Some(to), false) = (self.wanted, self.lands) {
            p.seek(to);
            (self.wanted, self.lands) = (None, true);
        }
        if p.is_playing() {
            ui.ctx.request_repaint_after(next.unwrap_or(Duration::from_millis(100)));
        }
        if let Some(s) = self.shown.as_ref().filter(|s| s.window == ui.ctx.window()) {
            let (w, h) = fit(s.size, ((room.width() * scale) as usize, (room.height() * scale) as usize));
            let size = vec2(w as f32, h as f32) / scale;
            // On whole points of the screen, so that it is not drawn in another size once more.
            let at = |v: f32| (v * scale).round() / scale;
            let from = room.center() - size * 0.5;
            ui.painter().image(rect(at(from.x), at(from.y), size.x, size.y), 0.0, s.image);
        }
    }

    fn speeds(&mut self, ui: &mut Ui) {
        for s in SPEEDS {
            if ui.add(MenuItem::new(speed_name(s)).checked(s == self.speed)).clicked {
                self.go_at(s);
            }
        }
    }

    fn tools(&mut self, ui: &mut Ui, width: f32) {
        let (playing, wide) = (self.is_playing(), width >= kit::NARROW);
        let button =
            |ui: &mut Ui, icon: Icon, id: &str, tip: &str, on: bool| ui.add(Button::icon_only(icon).id(id).selected(on).plain()).tooltip(ui, tip).clicked;
        let (icon, tip) = match (playing, self.over) {
            (true, _) => (icons::PAUSE, tr("Pause")),
            (_, true) => (icons::REFRESH, tr("Play again")),
            _ => (icons::PLAY, tr("Play")),
        };
        if button(ui, icon, "play", tip, false) {
            self.toggle();
        }
        let (mut at, long) = (self.at(), self.long().max(0.1));
        ui.caption(time(at));
        let room = width - if wide { 480.0 } else { 270.0 };
        if ui.add(Slider::new(tr("Position"), &mut at, 0.0..=long).step(0.01).width(room.clamp(60.0, 560.0))).changed {
            self.jump(at);
        }
        ui.caption(time(self.long()));
        if self.player.as_ref().is_some_and(|p| p.is_heard) {
            let icon = if self.muted || self.volume == 0 { icons::SPEAKER_MUTE } else { icons::SPEAKER };
            if button(ui, icon, "mute", tr("Mute"), false) {
                self.loudness(self.volume, !self.muted);
            }
            let mut v = if self.muted { 0 } else { self.volume };
            if wide && ui.add(Slider::new(tr("Volume"), &mut v, 0..=100).width(90.0)).changed {
                self.loudness(v, false);
            }
        }
        if wide {
            MenuButton::new(speed_name(self.speed)).name(tr("Speed")).show(ui, |ui| self.speeds(ui));
        }
        let (icon, tip) = if self.full { (icons::FULL_SCREEN_EXIT, tr("Leave the full window")) } else { (icons::FULL_SCREEN, tr("Full window")) };
        if button(ui, icon, "full", tip, false) {
            self.fill(ui.ctx, !self.full);
        }
    }

    /// The picture and its tools, in either window.
    fn stage(&mut self, ui: &mut Ui) {
        let all = ui.area();
        let full = ui.ctx.window() == FULL;
        let id = ui.id().with("stage");
        if full {
            ui.painter().fill(all, 0.0, Color::BLACK);
        }
        let r = ui.interact(id, all, Sense::Click);
        if r.double_clicked {
            self.fill(ui.ctx, !self.full);
        } else if r.clicked && self.player.is_some() {
            self.toggle();
        }
        let room = if full { all } else { Rect::from_min_max(all.min + Vec2::splat(12.0), all.max - vec2(12.0, TOOLS)) };
        self.screen(ui, room);
        let now = ui.ctx.time();
        if ui.ctx.input.pointer_delta != Vec2::ZERO || ui.ctx.input.down {
            self.moved = now;
        }
        let rests = full && self.is_playing() && now - self.moved > REST;
        if full && !rests {
            ui.ctx.request_repaint_after(Duration::from_secs_f64((REST - (now - self.moved)).max(0.1)));
        }
        if self.player.is_some() {
            kit::shelf(ui, !rests, |ui| self.tools(ui, all.width()));
        } else if self.wrong.is_none() {
            ui.at(id.with("reading"), Rect::from_center_size(all.center(), vec2(24.0, 24.0)), |ui| _ = ui.spinner());
        }
    }
}

impl Program for Video {
    fn header(&mut self, ui: &mut Ui) {
        let me = RefCell::new(self);
        ui.row_right(|ui| {
            if ui.add(Button::icon_only(icons::FOLDER_OPEN)).tooltip(ui, tr("Open")).clicked {
                me.borrow().choose(ui.ctx);
            }
            if me.borrow().player.is_some() {
                MenuButton::icon_only(Icon::More).name(tr("More")).menu_width(200.0).show(ui, |ui| {
                    let mut me = me.borrow_mut();
                    if ui.add(MenuItem::new(tr("Repeat")).shortcut("R").checked(me.repeat)).clicked {
                        me.repeat = !me.repeat;
                    }
                    ui.separator();
                    me.speeds(ui);
                });
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui.ctx);
        self.keys(ui);
        let full = ui.ctx.window() == FULL;
        if full && (self.player.is_none() || !self.full) {
            return self.fill(ui.ctx, false);
        }
        if !full && self.full {
            if kit::empty(ui, icons::FULL_SCREEN, tr("The video fills the screen"), "", Some(tr("Leave the full window"))) {
                self.fill(ui.ctx, false);
            }
            return;
        }
        if let Some(e) = &self.wrong {
            if kit::empty(ui, icons::VIDEO_OFF, tr("The video cannot be played"), &told(e), Some(tr("Open another one"))) {
                self.choose(ui.ctx);
            }
        } else if self.path.is_empty() {
            let text = tr("MP4, WebM, MKV, AVI, MPEG and GIF files can be played.");
            if kit::empty(ui, icons::VIDEO, tr("No video is open"), text, Some(tr("Open"))) {
                self.choose(ui.ctx);
            }
        } else {
            self.stage(ui);
        }
    }

    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        if ctx.window() == FULL {
            self.full = false;
        } else {
            self.player = None;
        }
        true
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let mut v = Video::new();
    if let Some(path) = std::env::args().nth(1) {
        v.open(&path);
    }
    App::new("Video").size(860.0, 580.0).run_program(v);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_names_are_short() {
        assert_eq!([0.0, 61.9, 3661.0, -1.0].map(time), ["0:00", "1:01", "1:01:01", "0:00"]);
        assert_eq!(name_of("/home/Videos/ก.mp4"), "ก.mp4");
        assert_eq!(SPEEDS.map(speed_name), ["0.5×", "0.75×", "1×", "1.25×", "1.5×", "2×"]);
    }

    #[test]
    fn the_speed_stays_in_its_steps() {
        let mut v = Video::new();
        v.step_speed(1);
        assert_eq!(v.speed, 1.25);
        (0..9).for_each(|_| v.step_speed(1));
        assert_eq!(v.speed, 2.0);
        (0..9).for_each(|_| v.step_speed(-1));
        assert_eq!(v.speed, 0.5);
    }
}
