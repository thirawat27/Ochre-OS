//! 3D Studio: models that are drawn without a graphics card, to be turned and colored.

mod scene;

use std::cell::RefCell;
use std::time::Duration;

use alovira::prelude::*;
use alovira::{Key, icons, kit};

use scene::{CUBES, Camera, FAR, MODELS, NEAR, Shot, Studio, size_for, spin};

const COLORS: [u32; 8] = [0xd9822b, 0x0f9d9a, 0x5b5bd6, 0xd6457a, 0x5b9a3c, 0xe8e8ec, 0x2b2f38, 0xc0a062];
/// Between two pictures while the model turns.
const FRAME: Duration = Duration::from_millis(33);

struct App3d {
    studio: Studio,
    model: usize,
    camera: Camera,
    turned: f32,
    color: Color,
    turns: bool,
    /// When the model was turned last.
    last: Option<f64>,
    /// What the picture shows.
    shown: Option<Shot>,
    picture: Option<ImageId>,
    /// Pictures in a second, and milliseconds for one.
    speed: (f32, u64),
}

impl App3d {
    fn new() -> Self {
        Self {
            studio: Studio::new(),
            model: 0,
            camera: Camera::default(),
            turned: 0.0,
            color: Color::hex(COLORS[0]),
            turns: true,
            last: None,
            shown: None,
            picture: None,
            speed: (0.0, 0),
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx.wants_keyboard() {
            return;
        }
        if ui.ctx.input.take_key(Key::Space) {
            self.turns = !self.turns;
        }
        for k in ui.ctx.input.take_keys() {
            match k {
                Key::Left => self.camera.turn(-0.15, 0.0),
                Key::Right => self.camera.turn(0.15, 0.0),
                Key::Up => self.camera.turn(0.0, -0.1),
                Key::Down => self.camera.turn(0.0, 0.1),
                Key::Char('+' | '=') => self.camera.go(-0.5),
                Key::Char('-') => self.camera.go(0.5),
                Key::Home => self.camera = Camera::default(),
                Key::Char(c @ '1'..='4') => self.model = c as usize - '1' as usize,
                _ => {}
            }
        }
    }

    fn side(&mut self, ui: &mut Ui) {
        ui.strong(tr("Model"));
        let mut now = self.model;
        ui.nav_list(&mut now, &MODELS.map(|m| (icons::CUBE, tr(m))));
        self.model = now;
        ui.space(6.0);
        ui.strong(tr("Distance"));
        ui.add(Slider::new(tr("Distance"), &mut self.camera.far, NEAR..=FAR));
        ui.space(6.0);
        ui.strong(tr("Material"));
        if self.model == CUBES {
            ui.caption(tr("The cubes have their own colours."));
        } else {
            ui.setting(tr("Colour"), |ui| self.material(ui));
        }
        ui.space(6.0);
        let (fps, ms) = self.speed;
        if self.turns {
            ui.caption(format!("{fps:.0} fps · {ms} ms / {}", tr("frame")));
        }
        ui.caption(format!("{} {}", self.studio.triangles(), tr("triangles")));
        if let Some(s) = self.shown {
            ui.caption(format!("{} × {} · 64-bit", s.size.0, s.size.1));
        }
    }

    fn material(&mut self, ui: &mut Ui) {
        ui.add(ColorPicker::new(tr("Material"), &mut self.color).palette(&COLORS.map(Color::hex)).hex_field());
    }

    fn view(&mut self, ui: &mut Ui) {
        let all = ui.area();
        let id = ui.id().with("view");
        let r = ui.interact(id, all, Sense::Drag);
        if r.held {
            self.camera.turn(r.delta.x * 0.01, r.delta.y * 0.01);
        }
        if r.hovered || r.held {
            ui.ctx.set_cursor(Cursor::Grab);
        }
        if r.double_clicked {
            self.camera = Camera::default();
        }
        let wheel = ui.ctx.wheel(id, all, false, true).y;
        self.camera.go(-wheel / 56.0 * 0.4);

        let now = ui.ctx.time();
        if self.turns {
            let gone = self.last.map_or(0.0, |l| (now - l) as f32);
            if gone > 0.0 {
                self.speed.0 = self.speed.0 * 0.85 + 0.15 / gone;
            }
            if !r.held {
                self.camera.turn(spin(gone), 0.0);
            }
            self.turned = (self.turned + spin(gone) * 0.67) % std::f32::consts::TAU;
            ui.ctx.request_repaint_after(FRAME);
        }
        self.last = self.turns.then_some(now);

        let k = ui.ctx.pixels_per_point();
        let part = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        let shot = Shot {
            model: self.model,
            camera: self.camera,
            turned: self.turned,
            color: part(self.color.r) << 16 | part(self.color.g) << 8 | part(self.color.b),
            dark: ui.ctx.theme.dark,
            size: size_for(all.width() * k, all.height() * k),
            // There is time for it only when nothing moves.
            fine: !self.turns && !r.held,
        };
        if self.shown != Some(shot) {
            let begin = rt::time::uptime_ms();
            let rgba = self.studio.draw(&shot);
            self.speed.1 = rt::time::uptime_ms() - begin;
            let (w, h) = (shot.size.0 as u32, shot.size.1 as u32);
            match self.picture.filter(|_| self.shown.is_some_and(|s| s.size == shot.size)) {
                Some(p) => _ = ui.ctx.update_image(p, w, h, rgba),
                None => {
                    if let Some(old) = self.picture.take() {
                        ui.ctx.remove_image(old);
                    }
                    self.picture = ui.ctx.add_image(w, h, rgba);
                }
            }
            self.shown = Some(shot);
        }
        if let Some(p) = self.picture {
            ui.painter().image(all, 0.0, p);
        }
        kit::shelf(ui, ui.ctx.screen().width() < kit::NARROW, |ui| {
            MenuButton::new(tr(MODELS[self.model])).show(ui, |ui| {
                for (i, name) in MODELS.into_iter().enumerate() {
                    if ui.add(MenuItem::new(tr(name)).checked(self.model == i)).clicked {
                        self.model = i;
                    }
                }
            });
            if self.model != CUBES {
                self.material(ui);
            }
        });
    }
}

impl Program for App3d {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            let reset = ui.add(Button::icon_only(icons::REFRESH).id("reset"));
            if reset.tooltip(ui, tr("Reset view")).clicked {
                self.camera = Camera::default();
            }
            let (icon, tip) = if self.turns { (icons::PAUSE, tr("Pause rotation")) } else { (icons::PLAY, tr("Rotate")) };
            if ui.add(Button::icon_only(icon).id("turn")).tooltip(ui, tip).clicked {
                self.turns = !self.turns;
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        let me = RefCell::new(self);
        kit::beside(ui, |ui| me.borrow_mut().side(ui), 0.0, |_| {}, |ui| me.borrow_mut().view(ui));
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    App::new("3D Studio").size(1000.0, 640.0).run_program(App3d::new());
}
