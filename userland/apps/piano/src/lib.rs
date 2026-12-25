//! Piano: keys for the pointer and the keyboard, three sounds, and a recorder.

mod keys;
mod player;
mod synth;

use std::collections::HashMap;
use std::sync::Arc;

use abi::{ev, mods};
use alovira::prelude::*;
use alovira::{Command, FileDialog, Key, icons, kit};
use notepad::parts::tool;

use keys::Board;
use player::{Order, Player};
use synth::{Event, HIGHEST, LOWEST, SOUNDS, wav};

/// An hour, or this many keys, is enough for one recording.
const LONGEST: u32 = 3_600_000;
const MOST_EVENTS: usize = 200_000;

fn log(s: &str) {
    rt::log(&format!("piano: {s}"));
}

struct Recording {
    events: Vec<Event>,
    /// When it began, while it goes on.
    since: Option<u64>,
    saved: bool,
}

struct Piano {
    player: Player,
    volume: f32,
    sound: usize,
    /// The lowest C that is shown, as an octave from [`LOWEST`].
    octave: usize,
    /// Which note each key of the keyboard began, so that the same one ends.
    typed: HashMap<u32, u8>,
    pointed: Option<u8>,
    recording: Recording,
    /// A new recording would replace one that is not saved, or the window is about to close.
    ask: Option<Ask>,
    trouble: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Record,
    Close,
}

impl Piano {
    fn new() -> Self {
        let volume = rt::settings::get_str("piano.volume").and_then(|v| v.parse::<f32>().ok()).map_or(0.7, |v| (v / 100.0).clamp(0.0, 1.0));
        Self {
            player: Player::new(volume),
            volume,
            sound: 0,
            octave: 1,
            typed: HashMap::new(),
            pointed: None,
            recording: Recording { events: Vec::new(), since: None, saved: true },
            ask: None,
            trouble: None,
        }
    }

    fn press(&mut self, note: u8) {
        self.note(note, true);
        self.player.order(Order::Press(note));
    }

    fn release(&mut self, note: u8) {
        // Another finger may still be on it.
        if self.pointed != Some(note) && !self.typed.values().any(|n| *n == note) {
            self.note(note, false);
            self.player.order(Order::Release(note));
        }
    }

    fn note(&mut self, note: u8, down: bool) {
        let Some(since) = self.recording.since else { return };
        let at = (rt::time::uptime_ms() - since).min(LONGEST.into()) as u32;
        // The time runs from the first note, not from the click on the button.
        if self.recording.events.is_empty() {
            if !down {
                return;
            }
            self.recording.since = Some(since + u64::from(at));
            self.recording.events.push(Event { at: 0, note, down });
            return;
        }
        self.recording.events.push(Event { at, note, down });
        if at == LONGEST || self.recording.events.len() == MOST_EVENTS {
            self.recording.since = None;
        }
    }

    fn let_go(&mut self) {
        let held: Vec<u8> = self.typed.drain().map(|k| k.1).chain(self.pointed.take()).collect();
        held.into_iter().for_each(|n| self.note(n, false));
        self.player.order(Order::ReleaseAll);
    }

    fn record(&mut self, sure: bool) {
        if self.recording.since.is_some() {
            self.let_go();
            self.recording.since = None;
            self.recording.saved = self.recording.events.is_empty();
        } else if !sure && !self.recording.saved {
            self.ask = Some(Ask::Record);
        } else {
            self.player.order(Order::Stop);
            self.recording = Recording { events: Vec::new(), since: Some(rt::time::uptime_ms()), saved: true };
        }
    }

    fn play(&mut self) {
        if self.player.playing().is_some() {
            self.player.order(Order::Stop);
        } else if self.recording.since.is_none() && !self.recording.events.is_empty() {
            self.player.order(Order::Play(self.recording.events.clone().into()));
        }
    }

    fn save_as(&self, ctx: &mut Context) {
        if self.recording.since.is_none() && !self.recording.events.is_empty() {
            let folder = if std::path::Path::new("/home/Music").is_dir() { "/home/Music" } else { "/home" };
            ctx.choose_files(FileDialog::save("wav").title(tr("Save as…")).starts_in(folder).file_name("piano.wav").kind("WAV", &["wav"]));
        }
    }

    fn save(&mut self, ui: &mut Ui, path: &str) {
        let events: Arc<[Event]> = self.recording.events.clone().into();
        match std::fs::write(path, wav(events, SOUNDS[self.sound].1)) {
            Ok(()) => {
                self.recording.saved = true;
                log(&format!("saved {path}"));
                ui.toast(format!("{}: {path}", tr("Saved")));
            }
            Err(e) => {
                log(&format!("cannot save {path}: {e}"));
                self.trouble = Some(format!("{path}\n{e}"));
            }
        }
    }

    fn tools(&mut self, ui: &mut Ui) {
        let narrow = kit::is_narrow(ui);
        let width = ui.available_width();
        let names = SOUNDS.map(|s| tr(s.0));
        let mut sound = self.sound;
        let height = ui.ctx.theme.control_height;
        let mut volume = self.volume;
        let sounds = |ui: &mut Ui, sound: &mut usize, width: f32| _ = ui.add(Segmented::new(sound, &names).width(width));
        let mut settled = false;
        let mut loud = |ui: &mut Ui, volume: &mut f32, width: f32| {
            ui.row(|ui| {
                let r = ui.allocate(Vec2::splat(height));
                let ink = ui.surface.secondary();
                ui.painter().icon(r.center(), 18.0, icons::SPEAKER, ink);
                let r = ui.add(Slider::new(tr("Volume"), volume, 0.0..=1.0).width(width - height - 8.0));
                settled = r.released || r.changed && !r.held;
            });
        };
        if narrow {
            sounds(ui, &mut sound, width);
            loud(ui, &mut volume, width);
        } else {
            ui.row(|ui| {
                sounds(ui, &mut sound, 280.0);
                ui.space(12.0);
                loud(ui, &mut volume, 220.0);
            });
        }
        if sound != self.sound {
            self.sound = sound;
            self.player.order(Order::Sound(SOUNDS[sound].1));
        }
        if volume != self.volume {
            self.volume = volume;
            self.player.volume(volume);
        }
        // Not at every step of the way there.
        if settled {
            rt::settings::store("piano.volume", (volume * 100.0).round() as i64);
        }
    }

    /// The recorder: what it does now, and its buttons.
    fn recorder(&mut self, ui: &mut Ui) {
        let (recording, playing) = (self.recording.since.is_some(), self.player.playing().is_some());
        let some = !self.recording.events.is_empty();
        ui.row(|ui| {
            let (icon, name) = if recording { (icons::STOP, tr("Stop")) } else { (icons::RECORD_SOLID, tr("Record")) };
            if ui.add(Button::new(name).icon(icon)).tooltip(ui, "Ctrl+R").clicked {
                self.record(false);
            }
            let (icon, name) = if playing { (icons::STOP, tr("Stop")) } else { (icons::PLAY, tr("Play")) };
            if ui.enabled(some && !recording, |ui| ui.add(Button::new(name).icon(icon)).tooltip(ui, "Enter").clicked) {
                self.play();
            }
            if ui.enabled(some && !recording, |ui| ui.add(Button::icon_only(icons::DOWNLOAD)).tooltip(ui, tr("Save the recording (Ctrl+S)")).clicked) {
                self.save_as(ui.ctx);
            }
            let last = self.recording.events.last().map_or(0, |e| e.at);
            let ms = self.recording.since.filter(|_| some).map_or(u64::from(last), |s| rt::time::uptime_ms() - s);
            let time = format!("{}:{:02}", ms / 60_000, ms / 1000 % 60);
            if recording {
                let text = if some { time } else { tr("Play the first note").to_owned() };
                ui.secondary(text);
                ui.ctx.request_repaint_after(std::time::Duration::from_millis(200));
            } else if some {
                ui.secondary(time);
            }
        });
    }

    fn dialogs(&mut self, ui: &mut Ui) {
        if let Some(ask) = self.ask {
            let mut open = true;
            let answer = ui.alert(&mut open, tr("The recording is not saved"), tr("It is lost if you go on."), &[tr("Cancel"), tr("Go on")]);
            if answer.is_some() || !open {
                self.ask = None;
            }
            match (answer, ask) {
                (Some(1), Ask::Record) => self.record(true),
                (Some(1), Ask::Close) => {
                    self.recording.saved = true;
                    ui.ctx.command(Command::Close);
                }
                _ => {}
            }
        }
        if let Some(text) = self.trouble.take() {
            let mut open = true;
            if ui.alert(&mut open, tr("Cannot save file"), &text, &[tr("OK")]).is_none() && open {
                self.trouble = Some(text);
            }
        }
    }
}

impl Program for Piano {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            if ui.enabled(self.octave > 0, |ui| tool(ui, icons::CHEVRON_LEFT, tr("Lower (Left arrow)"))) {
                self.octave -= 1;
            }
            if ui.enabled(self.octave < 4, |ui| tool(ui, icons::CHEVRON_RIGHT, tr("Higher (Right arrow)"))) {
                self.octave += 1;
            }
        });
    }

    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        if self.recording.since.is_some() {
            self.record(false);
        }
        if !self.recording.saved {
            self.ask = Some(Ask::Close);
            ctx.request_repaint();
        }
        self.recording.saved
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        // Letting go counts wherever the focus is now, or the note would never end.
        if e.kind == ev::KEY_UP {
            let Some(note) = self.typed.remove(&e.code) else { return false };
            self.release(note);
            ctx.request_repaint();
            return true;
        }
        let busy = self.ask.is_some() || self.trouble.is_some() || !ctx.has_keyboard();
        if e.kind != ev::KEY_DOWN || busy || e.mods & (mods::CTRL | mods::ALT) != 0 {
            return false;
        }
        // The place of a key counts, whatever is written on it in this language.
        let Some(above) = keys::typed(e.code) else { return false };
        let note = LOWEST + 12 * self.octave as u8 + above;
        // A key that stays down is sent again and again.
        if note <= HIGHEST && !self.typed.contains_key(&e.code) {
            self.typed.insert(e.code, note);
            self.press(note);
            ctx.request_repaint();
        }
        true
    }

    fn ui(&mut self, ui: &mut Ui) {
        if let Some(p) = ui.ctx.chosen_files("wav").and_then(|p| p.into_iter().next()) {
            self.save(ui, &p.to_string_lossy());
        }
        if !ui.ctx.has_keyboard() && !self.typed.is_empty() {
            self.let_go();
        }
        if self.ask.is_none() && self.trouble.is_none() {
            let input = &mut ui.ctx.input;
            if input.take_shortcut('r') {
                self.record(false);
            }
            if input.take_shortcut('s') {
                self.save_as(ui.ctx);
            }
            if ui.ctx.focus().is_none() {
                if ui.ctx.input.take_key(Key::Enter) {
                    self.play();
                }
                if ui.ctx.input.take_key(Key::Left) {
                    self.octave = self.octave.saturating_sub(1);
                }
                if ui.ctx.input.take_key(Key::Right) {
                    self.octave = (self.octave + 1).min(4);
                }
            }
        }
        let (all, id) = (ui.area(), ui.id());
        let height: f32 = ui.ctx.try_get(id.with("height")).unwrap_or(100.0);
        let top = ui.at(id.with("top"), rect(all.min.x + 16.0, all.min.y + 8.0, all.width() - 32.0, height), |ui| {
            ui.spacing = 10.0;
            self.tools(ui);
            self.recorder(ui);
            if self.player.is_silent() {
                ui.caption(tr("There is no sound: the computer has no sound card that works."));
            }
        });
        if (top.rect.height() - height).abs() > 0.5 {
            ui.ctx.set(id.with("height"), top.rect.height());
            ui.ctx.request_relayout();
        }
        let y = all.min.y + height + 24.0;
        // Keys that are much longer than wide look odd, and so does a thin strip.
        let room = rect(all.min.x + 16.0, y, all.width() - 32.0, (all.max.y - y - 16.0).clamp(80.0, 340.0));
        let board = Board::new(room, &mut self.octave);
        let hit = ui.interact(id.with("keys"), room, Sense::Drag);
        let under = hit.pointer.or(ui.ctx.input.pointer).filter(|_| hit.held).and_then(|p| board.key_at(p));
        if under != self.pointed {
            let old = std::mem::replace(&mut self.pointed, under);
            if let Some(n) = old {
                self.release(n);
            }
            if let Some(n) = under {
                self.press(n);
            }
        }
        let own = self.typed.values().chain(&self.pointed).fold(0u64, |v, n| v | 1 << (n - LOWEST));
        board.draw(ui, own | self.player.playing().unwrap_or(0), LOWEST + 12 * self.octave as u8);
        self.dialogs(ui);
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    App::new("Piano").size(900.0, 420.0).run_program(Piano::new());
}
