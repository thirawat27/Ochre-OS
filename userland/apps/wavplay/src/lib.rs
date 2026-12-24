//! Music: plays the WAV files of a folder (`wavplay [file]`).

mod player;
mod wav;

use std::cell::RefCell;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alovira::prelude::*;
use alovira::{FileDialog, Key, icons, kit, waker};

use player::{Player, Repeat, following, mixed};
use wav::Wav;

const FOLDER: &str = "/home/Music";
/// Larger files are not read.
const MOST_BYTES: u64 = 1 << 30;
/// Seconds that an arrow key goes.
const STEP: f64 = 5.0;

#[derive(Clone)]
struct Song {
    path: String,
    seconds: Option<u64>,
}

struct Now {
    path: String,
    wav: Option<Arc<Wav>>,
    picture: Vec<f32>,
}

enum News {
    /// The songs next to a file.
    Songs(Vec<Song>),
    Loaded(String, Result<(Arc<Wav>, Vec<f32>), String>),
}

struct Music {
    songs: Vec<Song>,
    /// Places in `songs`, in the order they are played.
    order: Vec<usize>,
    shuffle: bool,
    repeat: Repeat,
    volume: u32,
    muted: bool,
    search: String,
    now: Option<Now>,
    wrong: Option<String>,
    player: Player,
    has_sound: bool,
    news: (Sender<News>, Receiver<News>),
}

fn name_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |n| n.0)
}

fn is_song(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case("wav"))
}

fn time(seconds: u64) -> String {
    if seconds < 3600 { format!("{}:{:02}", seconds / 60, seconds % 60) } else { format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60) }
}

fn songs_in(folder: &Path) -> Vec<Song> {
    let one = |e: std::fs::DirEntry| {
        let name = e.file_name().into_string().ok().filter(|n| is_song(n))?;
        let path = format!("{}/{name}", folder.display()).replace("//", "/");
        let mut first = Vec::new();
        // The head is in front, unless somebody put a lot before it.
        let read = std::fs::File::open(&path).and_then(|f| f.take(4096).read_to_end(&mut first));
        let size = e.metadata().map_or(0, |m| m.len());
        Some(Song { seconds: read.ok().and_then(|_| wav::seconds(&first, size)), path })
    };
    let mut all: Vec<Song> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(one).collect();
    all.sort_by_key(|s| s.path.to_lowercase());
    all
}

fn load(path: &str) -> Result<(Arc<Wav>, Vec<f32>), String> {
    let wrong = |e: &dyn std::fmt::Display| format!("{}: {e}", tr("Cannot open the file"));
    if rt::fs::stat(path).map_err(|e| wrong(&abi::err::name(e)))?.size > MOST_BYTES {
        return Err(tr("The file is too large.").into());
    }
    let wav = Wav::parse(std::fs::read(path).map_err(|e| wrong(&e))?).map_err(tr)?;
    let picture = wav.picture();
    Ok((Arc::new(wav), picture))
}

impl Music {
    fn new() -> Self {
        Self {
            songs: Vec::new(),
            order: Vec::new(),
            shuffle: false,
            repeat: Repeat::Off,
            volume: 100,
            muted: false,
            search: String::new(),
            now: None,
            wrong: None,
            player: Player::new(),
            has_sound: rt::audio::info().present != 0,
            news: channel(),
        }
    }

    fn work(&self, job: impl FnOnce() -> News + Send + 'static) {
        let tell = self.news.0.clone();
        std::thread::spawn(move || {
            _ = tell.send(job());
            waker().wake();
        });
    }

    fn list(&self, folder: &Path) {
        let folder = folder.to_owned();
        self.work(move || News::Songs(songs_in(&folder)));
    }

    /// Plays a file as soon as it is read.
    fn start(&mut self, path: &str) {
        // It is being read already.
        if self.wrong.is_none() && self.now.as_ref().is_some_and(|n| n.path == path && n.wav.is_none()) {
            return;
        }
        self.player.load(None);
        self.wrong = None;
        self.now = Some(Now { path: path.to_owned(), wav: None, picture: Vec::new() });
        let path = path.to_owned();
        self.work(move || {
            let got = load(&path);
            News::Loaded(path, got)
        });
    }

    fn open(&mut self, path: &str) {
        self.start(path);
        self.list(Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
    }

    fn arrange(&mut self) {
        let now = self.place().unwrap_or(usize::MAX);
        self.order = if self.shuffle { mixed(self.songs.len(), now, rt::time::uptime_ns()) } else { (0..self.songs.len()).collect() };
    }

    /// Where the file that plays is in the list.
    fn place(&self) -> Option<usize> {
        let now = self.now.as_ref()?;
        self.songs.iter().position(|s| s.path == now.path)
    }

    fn go(&mut self, by: isize, ended: bool) {
        let place = self.place().and_then(|p| self.order.iter().position(|o| *o == p));
        let next = match place {
            Some(p) => following(p, by, self.order.len(), self.repeat, ended),
            None => (!self.order.is_empty()).then_some(0),
        };
        if let Some(s) = next.and_then(|n| self.songs.get(self.order[n])) {
            let path = s.path.clone();
            self.start(&path);
        }
    }

    fn toggle(&mut self) {
        match &self.now {
            Some(Now { wav: Some(_), .. }) => self.player.play(!self.player.is_playing()),
            Some(_) => {}
            None => self.go(0, false),
        }
    }

    fn stop(&mut self) {
        self.player.play(false);
        self.player.seek(0);
    }

    fn back(&mut self) {
        // First to the start of this one.
        let late = self.wav().is_some_and(|w| self.player.at() as f64 / f64::from(w.rate) > 3.0);
        if late { self.player.seek(0) } else { self.go(-1, false) }
    }

    fn wav(&self) -> Option<&Arc<Wav>> {
        self.now.as_ref()?.wav.as_ref()
    }

    fn skip(&mut self, seconds: f64) {
        if let Some(w) = self.wav() {
            let at = self.player.at() as f64 + seconds * f64::from(w.rate);
            self.player.seek((at.max(0.0) as usize).min(w.frames()));
        }
    }

    fn loudness(&mut self, volume: u32) {
        (self.volume, self.muted) = (volume.min(100), false);
        self.player.volume(self.volume);
    }

    fn mute(&mut self) {
        self.muted = !self.muted;
        self.player.volume(if self.muted { 0 } else { self.volume });
    }

    fn hear(&mut self, ctx: &mut Context) {
        if let Some(f) = ctx.chosen_files("song").and_then(|f| f.into_iter().next()) {
            self.open(&f.to_string_lossy());
        }
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Songs(s) => {
                    self.songs = s;
                    self.arrange();
                }
                News::Loaded(path, got) => {
                    let Some(now) = self.now.as_mut().filter(|n| n.path == path) else { continue };
                    match got {
                        Ok((wav, picture)) => {
                            (now.wav, now.picture) = (Some(wav.clone()), picture);
                            self.player.load(Some(wav));
                            self.player.play(true);
                        }
                        Err(e) => self.wrong = Some(e),
                    }
                }
            }
        }
        if self.player.take_end() {
            self.go(1, true);
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx.input.take_shortcut('o') {
            choose(ui.ctx);
        }
        if ui.ctx.wants_keyboard() {
            return;
        }
        if ui.ctx.input.take_key(Key::Space) {
            self.toggle();
        }
        for k in ui.ctx.input.take_keys() {
            match k {
                Key::Left => self.skip(-STEP),
                Key::Right => self.skip(STEP),
                Key::Up => self.loudness(self.volume + 5),
                Key::Down => self.loudness(self.volume.saturating_sub(5)),
                Key::PageUp => self.back(),
                Key::PageDown => self.go(1, false),
                Key::Home => self.player.seek(0),
                Key::Char('s' | 'ห') => self.stop(),
                Key::Char('m' | 'ท') => self.mute(),
                _ => {}
            }
        }
    }

    /// The songs, with a field to find one.
    fn songs(&mut self, ui: &mut Ui) {
        let field = ui.add(TextField::new(tr("Search songs"), &mut self.search).search());
        if ui.ctx.input.take_shortcut('f') {
            ui.ctx.set_focus(Some(field.id));
        }
        let words = self.search.to_lowercase();
        let shown: Vec<usize> = (0..self.songs.len()).filter(|i| words.is_empty() || name_of(&self.songs[*i].path).to_lowercase().contains(&words)).collect();
        let mut chosen = shown.first().copied().filter(|_| field.submitted(ui));
        if shown.is_empty() {
            ui.secondary(if self.songs.is_empty() { tr("No WAV files in this folder.") } else { tr("Nothing found") });
        }
        ui.spacing = 2.0;
        let seen = ui.clip();
        for i in shown {
            let s = &self.songs[i];
            let is_now = self.now.as_ref().is_some_and(|n| n.path == s.path);
            let id = ui.name(("song", &s.path));
            let r = ui.allocate_response(id, vec2(ui.available_width(), 34.0), Sense::Click);
            ui.focusable(&r);
            if r.clicked {
                chosen = Some(i);
            }
            // There may be thousands.
            if r.rect.max.y < seen.min.y || r.rect.min.y > seen.max.y {
                continue;
            }
            let ink = if is_now { ui.ctx.theme.accent } else { ui.surface.text() };
            let (fill, faint) = (if r.hovered { ui.surface.fill() } else { Color::TRANSPARENT }, ui.surface.secondary());
            ui.painter().fill(r.rect, Corners::Round(8.0), fill);
            ui.focus_ring(id, r.rect, 8.0);
            let long = ui.layout_text(&s.seconds.map_or("–".into(), time), &TextStyle::new(11.5), None);
            let mut left = r.rect.min.x + 10.0;
            if is_now {
                ui.painter().icon(vec2(left + 7.0, r.rect.center().y), 14.0, icons::MUSIC, ink);
                left += 20.0;
            }
            let end = r.rect.max.x - 10.0 - long.size.x;
            let style = ui.ctx.theme.body().max_lines(1).weight(if is_now { Weight::Semibold } else { Weight::Regular });
            let name = ui.layout_text(name_of(&s.path), &style, Some((end - 8.0 - left).max(20.0)));
            ui.painter().text(vec2(left, r.rect.center().y - 0.5 * name.size.y), &name, ink);
            ui.painter().text(vec2(end, r.rect.center().y - 0.5 * long.size.y), &long, faint);
        }
        if let Some(i) = chosen {
            let path = self.songs[i].path.clone();
            self.start(&path);
        }
    }

    /// The picture of the sound. A click goes to that place.
    fn wave(&mut self, ui: &mut Ui, height: f32) {
        let id = ui.id().with("wave");
        let r = ui.allocate_response(id, vec2(ui.available_width(), height), Sense::Drag);
        let Some(now) = &self.now else { return };
        let all = now.wav.as_ref().map_or(0, |w| w.frames());
        if let (true, Some(p)) = (r.held && all > 0, r.pointer) {
            let part = ((p.x - r.rect.min.x) / r.rect.width()).clamp(0.0, 1.0);
            self.player.seek((part * all as f32) as usize);
        }
        if r.hovered && all > 0 {
            ui.ctx.set_cursor(Cursor::Hand);
        }
        let done = self.player.at() as f32 / all.max(1) as f32;
        let (accent, rest) = (ui.ctx.theme.accent, ui.surface.strong_fill());
        // A quiet file fills the height as well.
        let most = now.picture.iter().copied().fold(0.01, f32::max);
        let count = ((r.rect.width() / 5.0) as usize).clamp(1, wav::BARS);
        let step = r.rect.width() / count as f32;
        for i in 0..count {
            let (a, b) = (i * wav::BARS / count, ((i + 1) * wav::BARS / count).max(i * wav::BARS / count + 1));
            let loud = now.picture.get(a..b).map_or(0.0, |p| p.iter().copied().fold(0.0, f32::max));
            let h = (loud / most * height).max(3.0);
            let bar = rect(r.rect.min.x + i as f32 * step + 1.0, r.rect.center().y - 0.5 * h, step - 2.0, h);
            let ink = if (i as f32 + 0.5) / count as f32 <= done && all > 0 { accent } else { rest };
            ui.painter().fill(bar, Corners::Round(1.5), ink);
        }
    }

    fn nothing(&mut self, ui: &mut Ui) {
        let (text, button) = if self.songs.is_empty() {
            (tr("Put WAV files into the Music folder, or open one from another place."), tr("Open"))
        } else {
            (tr("Choose a song from the list, or play them all."), tr("Play all"))
        };
        if kit::empty(ui, icons::MUSIC, tr("Nothing is playing"), text, Some(button)) {
            if self.songs.is_empty() { choose(ui.ctx) } else { self.go(0, false) }
        }
    }

    fn controls(&mut self, ui: &mut Ui) {
        ui.row_centered(|ui| {
            let button = |ui: &mut Ui, icon: Icon, tip: &str, on: bool| ui.add(Button::icon_only(icon).id(tip).selected(on).plain()).tooltip(ui, tip).clicked;
            if button(ui, icons::SHUFFLE, tr("Shuffle"), self.shuffle) {
                self.shuffle = !self.shuffle;
                self.arrange();
            }
            if button(ui, icons::SKIP_PREVIOUS, tr("Previous"), false) {
                self.back();
            }
            let playing = self.player.is_playing();
            let play = Button::icon_only(if playing { icons::PAUSE } else { icons::PLAY }).id("play").prominent().large();
            if ui.add(play).tooltip(ui, if playing { tr("Pause") } else { tr("Play") }).clicked {
                self.toggle();
            }
            if button(ui, icons::SKIP_NEXT, tr("Next"), false) {
                self.go(1, false);
            }
            let tip = match self.repeat {
                Repeat::Off => tr("Repeat: off"),
                Repeat::All => tr("Repeat: all"),
                Repeat::One => tr("Repeat: this one"),
            };
            if ui.add(Button::icon_only(icons::REPEAT).id("repeat").selected(self.repeat != Repeat::Off).plain()).tooltip(ui, tip).clicked {
                self.repeat = self.repeat.next();
            }
            if self.repeat == Repeat::One {
                ui.badge("1");
            }
        });
        ui.row_centered(|ui| {
            if ui.add(Button::icon_only(icons::STOP).plain().small()).tooltip(ui, tr("Stop")).clicked {
                self.stop();
            }
            let icon = if self.muted || self.volume == 0 { icons::SPEAKER_MUTE } else { icons::SPEAKER };
            if ui.add(Button::icon_only(icon).id("mute").plain().small()).tooltip(ui, tr("Mute")).clicked {
                self.mute();
            }
            let mut v = if self.muted { 0 } else { self.volume };
            if ui.add(Slider::new(tr("Volume"), &mut v, 0..=100).width(150.0)).changed {
                self.loudness(v);
            }
        });
    }

    fn playing(&mut self, ui: &mut Ui, narrow: bool) {
        let Some(now) = &self.now else { return self.nothing(ui) };
        let title = name_of(&now.path).to_owned();
        let detail = now.wav.as_ref().map(|w| format!("{} Hz · {}", w.rate, if w.channels == 2 { tr("Stereo") } else { tr("Mono") }));
        let room = ui.available_height();
        ui.padded(24.0, |ui| {
            if !narrow {
                ui.space(((room - 380.0) * 0.4).max(0.0));
            }
            let failed = self.player.has_failed();
            if let Some(e) = &self.wrong {
                Banner::error(tr("Cannot play this file")).text(e.as_str()).show(ui);
            } else if !self.has_sound || failed {
                Banner::error(tr("No audio device found")).show(ui);
            }
            let style = ui.ctx.theme.title().max_lines(2);
            let ink = ui.surface.text();
            ui.text(&title, &style, ink);
            ui.secondary(detail.unwrap_or_else(|| if self.wrong.is_none() { tr("Loading…").into() } else { String::new() }));
            self.wave(ui, if narrow { 56.0 } else { (room - 260.0).clamp(56.0, 160.0) });
            let (at, all) = self.wav().map_or((0.0, 0.0), |w| (self.player.at() as f64 / f64::from(w.rate), w.seconds()));
            ui.row(|ui| {
                ui.caption(time(at as u64));
                ui.row_right(|ui| ui.caption(time(all as u64)));
            });
            self.controls(ui);
        });
    }
}

fn choose(ctx: &mut Context) {
    ctx.choose_files(FileDialog::open("song").title(tr("Open")).kind("WAV", &["wav"]).starts_in(FOLDER));
}

impl Program for Music {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            if ui.add(Button::icon_only(icons::FOLDER_OPEN)).tooltip(ui, tr("Open")).clicked {
                choose(ui.ctx);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui.ctx);
        self.keys(ui);
        if self.player.is_playing() {
            ui.ctx.request_repaint_after(Duration::from_millis(100));
        }
        if kit::is_narrow(ui) {
            Scroll::vertical().show(ui, |ui| {
                self.playing(ui, true);
                ui.padded(16.0, |ui| self.songs(ui));
            });
        } else {
            let me = RefCell::new(self);
            kit::beside(ui, |ui| me.borrow_mut().songs(ui), 0.0, |_| {}, |ui| me.borrow_mut().playing(ui, false));
        }
    }

    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        self.player.play(false);
        true
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let mut m = Music::new();
    match std::env::args().nth(1) {
        Some(p) => m.open(&p),
        None => m.list(Path::new(FOLDER)),
    }
    App::new("Music").size(760.0, 460.0).run_program(m);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_times_are_short() {
        assert_eq!((name_of("/home/Music/a.b.wav"), name_of("x")), ("a.b", "x"));
        assert!(is_song("A.WAV") && !is_song("wav"));
        assert_eq!([0, 61, 3661].map(time), ["0:00", "1:01", "1:01:01"]);
    }
}
