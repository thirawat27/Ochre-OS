//! Player: plays MP3, AAC, ALAC, FLAC, Vorbis and WAV files with Symphonia, Opus with
//! `opuscule`, and tracker music with xmrsplayer (`player [song]`). Without a window it turns a
//! song into a WAV file (`player song out.wav`).

mod deck;
mod head;
mod opus;
mod order;
mod song;
#[cfg(test)]
mod sounds;

use std::cell::RefCell;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alovira::prelude::*;
use alovira::{Command, FileDialog, Key, icons, is_thai, kit, waker};

use deck::{Deck, News};
use order::{Repeat, following, mixed};
use song::{About, RECORDINGS, TRACKERS, name_of, songs_in};

const FOLDER: &str = "/home/Music";
/// Seconds that an arrow key goes.
const STEP: f64 = 5.0;
/// Pictures of albums are kept this large.
const COVER: u32 = 512;

/// Two languages, for words that the system does not know.
fn say(english: &'static str, thai: &'static str) -> &'static str {
    if is_thai() { thai } else { english }
}

struct Player {
    songs: Vec<String>,
    /// Places in `songs`, in the order they are played.
    order: Vec<usize>,
    shuffle: bool,
    repeat: Repeat,
    volume: u32,
    muted: bool,
    search: String,
    /// The file that plays.
    path: String,
    about: Option<About>,
    cover: Option<(ImageId, Vec2)>,
    wrong: Option<String>,
    no_sound: bool,
    /// Where the slider is while somebody holds it.
    held: Option<f64>,
    licences: bool,
    title: String,
    deck: Deck,
    lists: (Sender<Vec<String>>, Receiver<Vec<String>>),
}

fn time(seconds: f64) -> String {
    let s = seconds as u64;
    if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
}

fn choose(ctx: &mut Context) {
    let all: Vec<&str> = RECORDINGS.iter().chain(&TRACKERS).copied().collect();
    ctx.choose_files(FileDialog::open("song").title(tr("Open")).kind(say("Music", "เพลง"), &all).starts_in(FOLDER));
}

impl Player {
    fn new() -> Self {
        Self {
            songs: Vec::new(),
            order: Vec::new(),
            shuffle: false,
            repeat: Repeat::Off,
            volume: 100,
            muted: false,
            search: String::new(),
            path: String::new(),
            about: None,
            cover: None,
            wrong: None,
            no_sound: false,
            held: None,
            licences: false,
            title: String::new(),
            deck: Deck::new(),
            lists: channel(),
        }
    }

    fn list(&self, folder: &Path) {
        let (folder, tell) = (folder.to_owned(), self.lists.0.clone());
        std::thread::spawn(move || {
            _ = tell.send(songs_in(&folder));
            waker().wake();
        });
    }

    fn start(&mut self, path: &str) {
        self.path = path.to_owned();
        (self.about, self.wrong, self.held, self.no_sound) = (None, None, None, false);
        self.deck.open(path);
    }

    fn open(&mut self, path: &str) {
        self.start(path);
        self.list(Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
    }

    fn place(&self) -> Option<usize> {
        self.songs.iter().position(|s| *s == self.path)
    }

    fn arrange(&mut self) {
        let now = self.place().unwrap_or(usize::MAX);
        self.order = if self.shuffle { mixed(self.songs.len(), now, rt::time::uptime_ns()) } else { (0..self.songs.len()).collect() };
    }

    fn go(&mut self, by: isize, ended: bool) {
        let place = self.place().and_then(|p| self.order.iter().position(|o| *o == p));
        let next = match place {
            Some(p) => following(p, by, self.order.len(), self.repeat, ended),
            // A song that is in no list repeats alone.
            None if ended && self.repeat != Repeat::Off => return self.start(&self.path.clone()),
            None => (!self.order.is_empty() && !ended).then_some(0),
        };
        if let Some(path) = next.and_then(|n| self.songs.get(self.order[n])).cloned() {
            self.start(&path);
        }
    }

    fn toggle(&mut self) {
        if self.path.is_empty() {
            self.go(0, false);
        } else if self.wrong.is_none() {
            self.no_sound = false;
            self.deck.play(!self.deck.is_playing());
        }
    }

    fn back(&mut self) {
        // First to the start of this one.
        if self.deck.at() > 3.0 { self.deck.seek(0.0) } else { self.go(-1, false) }
    }

    fn skip(&mut self, by: f64) {
        if let Some(a) = &self.about {
            let to = (self.deck.at() + by).max(0.0);
            self.deck.seek(a.seconds.map_or(to, |s| to.min(s)));
        }
    }

    fn loudness(&mut self, volume: u32) {
        (self.volume, self.muted) = (volume.min(100), false);
        self.deck.volume(self.volume);
    }

    fn mute(&mut self) {
        self.muted = !self.muted;
        self.deck.volume(if self.muted { 0 } else { self.volume });
    }

    fn drop_cover(&mut self, ctx: &mut Context) {
        if let Some((old, _)) = self.cover.take() {
            ctx.remove_image(old);
        }
    }

    fn hear(&mut self, ctx: &mut Context) {
        if let Some(f) = ctx.chosen_files("song").and_then(|f| f.into_iter().next()) {
            self.open(&f.to_string_lossy());
        }
        while let Ok(songs) = self.lists.1.try_recv() {
            self.songs = songs;
            self.arrange();
        }
        while let Ok(n) = self.deck.news.try_recv() {
            match n {
                News::Opened(number, about) if number == self.deck.number => {
                    self.drop_cover(ctx);
                    if let Some(p) = about.cover.as_deref().and_then(alovira::decode) {
                        let p = p.smaller(COVER);
                        let size = p.size();
                        self.cover = p.upload(ctx).map(|i| (i, size));
                    }
                    self.about = Some(About { cover: None, ..about });
                }
                News::Failed(number, e) if number == self.deck.number => {
                    self.drop_cover(ctx);
                    self.wrong = Some(e);
                }
                News::Ended(number) if number == self.deck.number => self.go(1, true),
                News::NoSound => self.no_sound = true,
                _ => {}
            }
        }
        let title = if self.path.is_empty() { say("Player", "เครื่องเล่นเพลง").to_owned() } else { self.name() };
        if title != self.title {
            ctx.command(Command::SetTitle(title.clone()));
            self.title = title;
        }
    }

    fn name(&self) -> String {
        self.about.as_ref().and_then(|a| a.title.clone()).unwrap_or_else(|| name_of(&self.path).to_owned())
    }

    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx.input.take_shortcut('o') {
            choose(ui.ctx);
        }
        if ui.ctx.wants_keyboard() || self.licences {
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
                Key::Home => self.deck.seek(0.0),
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
        let shown: Vec<usize> = (0..self.songs.len()).filter(|i| words.is_empty() || name_of(&self.songs[*i]).to_lowercase().contains(&words)).collect();
        let mut chosen = shown.first().copied().filter(|_| field.submitted(ui));
        if shown.is_empty() {
            ui.secondary(if self.songs.is_empty() {
                say("No music in this folder.", "ไม่มีเพลงในโฟลเดอร์นี้")
            } else {
                tr("Nothing found")
            });
        }
        ui.spacing = 2.0;
        let seen = ui.clip();
        for i in shown {
            let path = &self.songs[i];
            let is_now = *path == self.path;
            let id = ui.name(("song", path));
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
            let fill = if r.hovered { ui.surface.fill() } else { Color::TRANSPARENT };
            ui.painter().fill(r.rect, Corners::Round(8.0), fill);
            ui.focus_ring(id, r.rect, 8.0);
            let mut left = r.rect.min.x + 10.0;
            if is_now {
                ui.painter().icon(vec2(left + 7.0, r.rect.center().y), 14.0, icons::MUSIC, ink);
                left += 20.0;
            }
            let style = ui.ctx.theme.body().max_lines(1).weight(if is_now { Weight::Semibold } else { Weight::Regular });
            // The same song may be there in several kinds.
            let small = ui.ctx.theme.caption();
            let kind = ui.layout_text(&path.rsplit('.').next().unwrap_or("").to_uppercase(), &small, None);
            let right = r.rect.max.x - 10.0 - kind.size.x;
            let faint = ui.surface.tertiary();
            ui.painter().text(vec2(right, r.rect.center().y - 0.5 * kind.size.y), &kind, faint);
            let name = ui.layout_text(name_of(path), &style, Some((right - 8.0 - left).max(20.0)));
            ui.painter().text(vec2(left, r.rect.center().y - 0.5 * name.size.y), &name, ink);
        }
        if let Some(i) = chosen {
            let path = self.songs[i].clone();
            self.start(&path);
        }
    }

    fn nothing(&mut self, ui: &mut Ui) {
        let is_empty = self.songs.is_empty();
        let (text, button) = if is_empty {
            (
                say(
                    "Put MP3, M4A, FLAC, Opus, Ogg, WAV or tracker files into the Music folder, or open one from another place.",
                    "วางไฟล์ MP3, M4A, FLAC, Opus, Ogg, WAV หรือเพลงแทร็กเกอร์ในโฟลเดอร์ Music หรือเปิดจากที่อื่น",
                ),
                tr("Open"),
            )
        } else {
            (tr("Choose a song from the list, or play them all."), tr("Play all"))
        };
        if kit::empty(ui, icons::MUSIC, tr("Nothing is playing"), text, Some(button)) {
            if is_empty { choose(ui.ctx) } else { self.go(0, false) }
        }
    }

    fn picture(&self, ui: &mut Ui, side: f32) {
        let id = ui.id().with("cover");
        let area = ui.allocate_response(id, vec2(ui.available_width(), side), Sense::Hover).rect;
        let place = Rect::from_center_size(area.center(), vec2(side, side));
        match self.cover {
            Some((image, size)) => {
                // Covers that are not square show their middle.
                let part = vec2((size.y / size.x).min(1.0), (size.x / size.y).min(1.0));
                let part = Rect::from_center_size(vec2(0.5, 0.5), part);
                ui.painter().image_part(place, Corners::Round(12.0), image, part, Color::WHITE);
            }
            None => {
                let (fill, ink) = (ui.surface.fill(), ui.surface.tertiary());
                ui.painter().fill(place, Corners::Round(12.0), fill);
                ui.painter().icon(place.center(), 0.4 * side, icons::MUSIC, ink);
            }
        }
    }

    /// Where the song is, and a slider to go elsewhere.
    fn line(&mut self, ui: &mut Ui) {
        let all = self.about.as_ref().and_then(|a| a.seconds).unwrap_or(0.0);
        let mut at = self.held.unwrap_or_else(|| self.deck.at()).min(all);
        ui.enabled(all > 0.0, |ui| {
            let r = ui.add(Slider::new(say("Position", "ตำแหน่ง"), &mut at, 0.0..=all.max(0.001)).width(ui.available_width()));
            if r.changed {
                self.held = Some(at);
            }
            // Only when it is let go: every jump is heard.
            if !r.held
                && let Some(to) = self.held.take()
            {
                self.deck.seek(to);
            }
        });
        let now = if all > 0.0 { at } else { self.deck.at() };
        ui.row(|ui| {
            ui.caption(time(now));
            ui.row_right(|ui| ui.caption(if all > 0.0 { time(all) } else { "–".into() }));
        });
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
            let playing = self.deck.is_playing();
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
        if self.path.is_empty() {
            return self.nothing(ui);
        }
        let room = ui.available_height();
        ui.padded(24.0, |ui| {
            if let Some(e) = &self.wrong {
                Banner::error(tr("Cannot play this file")).text(e.as_str()).show(ui);
            } else if self.no_sound {
                Banner::error(tr("No audio device found")).show(ui);
            }
            self.picture(ui, if narrow { 120.0 } else { (room - 330.0).clamp(80.0, 260.0) });
            let style = ui.ctx.theme.title().max_lines(1);
            let ink = ui.surface.text();
            ui.text(&self.name(), &style, ink);
            let a = self.about.clone().unwrap_or_default();
            let people: Vec<String> = [a.artist, a.album].into_iter().flatten().collect();
            if !people.is_empty() {
                ui.label(people.join(" – "));
            }
            let loads = self.about.is_none() && self.wrong.is_none();
            ui.secondary(if loads { tr("Loading…").to_owned() } else { a.detail });
            self.line(ui);
            self.controls(ui);
        });
    }

    fn about(&mut self, ui: &mut Ui) {
        let all = ui.area();
        ui.modal("licences", &mut self.licences, (all.width() - 40.0).min(560.0), |ui| {
            ui.subheading(say("Player", "เครื่องเล่นเพลง"));
            ui.label(say(
                "Decodes with Symphonia 0.6.1, opuscule 0.2.2 and xmrsplayer 0.15.0, unchanged.",
                "ถอดรหัสเพลงด้วย Symphonia 0.6.1, opuscule 0.2.2 และ xmrsplayer 0.15.0 โดยไม่แก้ไข",
            ));
            let text = rt::app::file("LICENSES.txt").and_then(|f| String::from_utf8(f).ok());
            Scroll::vertical()
                .id("text")
                .height((all.height() - 200.0).clamp(80.0, 320.0))
                .show(ui, |ui| ui.caption(text.as_deref().unwrap_or("LICENSES.txt: ?")));
        });
    }
}

impl Program for Player {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            if ui.add(Button::icon_only(icons::FOLDER_OPEN)).tooltip(ui, tr("Open")).clicked {
                choose(ui.ctx);
            }
            let tip = say("About and licences", "เกี่ยวกับและสัญญาอนุญาต");
            if ui.add(Button::icon_only(icons::INFO)).tooltip(ui, tip).clicked {
                self.licences = true;
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui.ctx);
        self.keys(ui);
        if self.deck.is_playing() {
            ui.ctx.request_repaint_after(Duration::from_millis(200));
        }
        if kit::is_narrow(ui) {
            Scroll::vertical().show(ui, |ui| {
                self.playing(ui, true);
                ui.padded(16.0, |ui| self.songs(ui));
            });
        } else {
            let me = RefCell::new(&mut *self);
            kit::beside(
                ui,
                |ui| me.borrow_mut().songs(ui),
                0.0,
                |_| {},
                |ui| Scroll::vertical().id("playing").show(ui, |ui| me.borrow_mut().playing(ui, false)),
            );
        }
        self.about(ui);
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    deck::survive_panics();
    if let [from, to] = args.as_slice() {
        let name = from.clone();
        deck::at_panic(move || {
            eprintln!("player: {name}: {}", song::damaged());
            std::process::exit(1);
        });
        return match song::convert(from, to) {
            Ok((a, frames, most)) => {
                println!("player: {to} ({}, {:.2} s, peak {most})", a.detail, frames as f64 / f64::from(a.rate));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("player: {from}: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let mut p = Player::new();
    match args.first() {
        Some(path) => p.open(path),
        None => p.list(Path::new(FOLDER)),
    }
    App::new(say("Player", "เครื่องเล่นเพลง")).size(760.0, 520.0).run_program(p);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short() {
        assert_eq!([0.0, 61.9, 3661.0].map(time), ["0:00", "1:01", "1:01:01"]);
    }
}
