//! Magnifier: a window that stays on top and shows what is under the pointer, enlarged, with the
//! color of the pixel in the middle.

mod lens;

use std::time::Duration;

use abi::win;
use alovira::prelude::*;
use alovira::{Command, Key, icons};
use notepad::parts::tool;

use lens::{Screen, ZOOMS, hex};

/// The system only hands out the whole screen, which is much to copy, so not at every frame.
const PAUSE: Duration = Duration::from_millis(80);

struct Magnifier {
    zoom: usize,
    /// The picture stays as it is.
    still: bool,
    screen: Option<Screen>,
    place: (i32, i32),
    taken: f64,
    image: Option<ImageId>,
    /// What the image shows, to make it again only when that changes.
    shown: Option<(f64, usize, usize, usize)>,
    wrong: Option<isize>,
}

impl Magnifier {
    /// Takes a new picture, unless the pointer is on this window: that would only show itself.
    fn look(&mut self, ctx: &mut Context) {
        let now = ctx.time();
        let wait = PAUSE.as_secs_f64() - (now - self.taken);
        if self.still {
            return;
        }
        if ctx.input.pointer.is_some() && self.screen.is_some() {
            return ctx.request_repaint_after(PAUSE);
        }
        if wait > 0.0 && self.screen.is_some() {
            return ctx.request_repaint_after(Duration::from_secs_f64(wait));
        }
        let s = rt::win::screen_info();
        let (width, height) = (s.width as usize, s.height as usize);
        let mut pixels = self.screen.take().map(|s| s.pixels).unwrap_or_default();
        pixels.resize(width * height, 0);
        self.wrong = rt::win::screen_capture(&mut pixels).err();
        self.screen = Some(Screen { width, height, pixels });
        (self.place, self.taken) = ((s.cursor_x, s.cursor_y), now);
        ctx.request_repaint_after(PAUSE);
    }

    fn color(&self) -> Option<[u8; 3]> {
        self.screen.as_ref()?.at(self.place.0, self.place.1)
    }

    fn copy(&self, ui: &mut Ui) {
        if let Some(c) = self.color() {
            ui.toast(format!("{}: {}", tr("Copied"), hex(c)));
            ui.ctx.command(Command::Copy(hex(c)));
        }
    }

    fn picture(&mut self, ui: &mut Ui, r: Rect) {
        let Some(screen) = &self.screen else { return };
        let (w, h) = (r.width().round().max(1.0) as usize, r.height().round().max(1.0) as usize);
        let zoom = ZOOMS[self.zoom];
        let now = (self.taken, w, h, zoom);
        if self.shown != Some(now) {
            let rgba = screen.enlarged(self.place, w, h, zoom);
            match self.image {
                Some(i) => _ = ui.ctx.update_image(i, w as u32, h as u32, rgba),
                None => self.image = ui.ctx.add_image(w as u32, h as u32, rgba),
            }
            self.shown = Some(now);
        }
        let Some(image) = self.image else { return };
        ui.painter().image(r, Corners::Round(0.0), image);
        // A frame around the pixel under the pointer, light and dark so that it is seen on anything.
        let side = (zoom as f32).max(6.0);
        let middle = vec2(r.min.x + (w / 2) as f32, r.min.y + (h / 2) as f32);
        let around = Rect::from_center_size(middle, Vec2::splat(side + 2.0));
        ui.painter().stroke(around, Corners::Round(0.0), 2.0, Color::hex(0x000000).alpha(0.8));
        ui.painter().stroke(around, Corners::Round(0.0), 1.0, Color::WHITE);
    }

    /// The color in the middle and where that is.
    fn foot(&mut self, ui: &mut Ui, r: Rect) {
        let id = ui.id().with("foot");
        ui.at(id, r, |ui| {
            ui.row(|ui| {
                ui.reserve(vec2(0.0, r.height()));
                let Some(c) = self.color() else {
                    ui.secondary(tr("Move the pointer over the screen"));
                    return;
                };
                let place = ui.allocate(Vec2::splat(22.0));
                let [red, green, blue] = c.map(|v| f32::from(v) / 255.0);
                let line = ui.surface.tertiary();
                ui.painter().fill(place, Corners::Round(6.0), Color::rgb(red, green, blue));
                ui.painter().stroke(place, Corners::Round(6.0), 1.0, line);
                ui.label(hex(c));
                ui.secondary(format!("{}, {}", self.place.0, self.place.1));
                ui.row_right(|ui| {
                    if ui.add(Button::icon_only(icons::COPY).clear().small()).tooltip(ui, tr("Copy the color (C)")).clicked {
                        self.copy(ui);
                    }
                });
            });
        });
    }

    fn step(&mut self, larger: bool) {
        self.zoom = if larger { (self.zoom + 1).min(ZOOMS.len() - 1) } else { self.zoom.saturating_sub(1) };
    }
}

impl Program for Magnifier {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            ui.secondary(format!("{}×", ZOOMS[self.zoom]));
            if ui.enabled(self.zoom > 0, |ui| tool(ui, icons::ZOOM_OUT, tr("Smaller (−)"))) {
                self.step(false);
            }
            if ui.enabled(self.zoom + 1 < ZOOMS.len(), |ui| tool(ui, icons::ZOOM_IN, tr("Larger (+)"))) {
                self.step(true);
            }
            let (icon, name) = if self.still { (icons::PLAY, tr("Go on (Space)")) } else { (icons::PAUSE, tr("Hold the picture (Space)")) };
            if tool(ui, icon, name) {
                self.still = !self.still;
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        let mut has = |key| ui.ctx.input.take_key(key);
        let (larger, smaller) = (has(Key::Char('+')) || has(Key::Char('=')) || has(Key::Up), has(Key::Char('-')) || has(Key::Down));
        let (copy, hold, close) = (has(Key::Char('c')), has(Key::Space), has(Key::Escape));
        if larger || smaller {
            self.step(larger);
        }
        if copy {
            self.copy(ui);
        }
        self.still ^= hold;
        if close {
            ui.ctx.command(Command::Close);
        }
        self.look(ui.ctx);
        let all = ui.area();
        let foot = 40.0;
        let picture = rect(all.min.x, all.min.y, all.width(), all.height() - foot);
        if self.wrong.is_some() {
            Banner::error(tr("The screen cannot be read")).text(tr("The system does not allow it here.")).show(ui);
            return;
        }
        self.picture(ui, picture);
        self.foot(ui, rect(all.min.x + 14.0, picture.max.y, all.width() - 28.0, foot));
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let magnifier = Magnifier { zoom: 1, still: false, screen: None, place: (0, 0), taken: 0.0, image: None, shown: None, wrong: None };
    App::new("Magnifier").size(420.0, 340.0).flags(win::TOPMOST).run_program(magnifier);
}
