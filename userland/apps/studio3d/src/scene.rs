//! The models, and how a picture of one is drawn without a graphics card.

use gfx::g3d::{self, Mat4, Material, Mesh, PI, Renderer, sincos, v3};
use gfx::{Canvas, Px, color};

pub const MODELS: [&str; 4] = ["Torus knot", "Ochre emblem", "Planet", "Cubes"];
/// This one has its own colors, and turns in itself.
pub const CUBES: usize = 3;
pub const NEAR: f32 = 3.0;
pub const FAR: f32 = 14.0;
/// Pictures are not drawn larger than this, only shown larger.
const MOST: i32 = 1280;

/// A part of a model: its place, and its color if the user does not choose it.
type Piece = (Mesh, Mat4, Option<u32>);

pub fn build(model: usize) -> Vec<Piece> {
    match model {
        0 => vec![(Mesh::torus_knot(2.0, 3.0, 1.55, 0.32, 220, 18), Mat4::IDENTITY, None)],
        // A ring with a sun.
        1 => vec![(Mesh::torus(1.25, 0.24, 36), Mat4::rotate_x(PI / 2.0), None), (Mesh::sphere(0.55, 24), Mat4::translate(0.62, 0.62, 0.0), Some(0xffc864))],
        // With a ring and a moon.
        2 => vec![
            (Mesh::sphere(1.0, 30), Mat4::IDENTITY, None),
            (Mesh::torus(1.75, 0.06, 40), Mat4::rotate_z(0.35).mul(&Mat4::scale(1.0, 0.25, 1.0)), Some(0xe6d2b4)),
            (Mesh::sphere(0.28, 16), Mat4::translate(2.4, 0.6, -0.4), Some(0xc8ccd4)),
        ],
        _ => {
            let colors = [0xd9822b, 0x0f9d9a, 0x5b5bd6, 0xd6457a, 0x5b9a3c, 0xf2c14e];
            let all = (0..27).map(|i| [i / 9 - 1, i / 3 % 3 - 1, i % 3 - 1]);
            all.filter(|p| p.iter().sum::<i32>() % 2 == 0)
                .zip(colors.into_iter().cycle())
                .map(|([x, y, z], c)| (Mesh::cube(0.72), Mat4::translate(x as f32 * 0.85, y as f32 * 0.85, z as f32 * 0.85), Some(c)))
                .collect()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self { yaw: 0.6, pitch: 0.35, far: 6.5 }
    }
}

impl Camera {
    pub fn turn(&mut self, x: f32, y: f32) {
        self.yaw = (self.yaw + x) % (2.0 * PI);
        self.pitch = (self.pitch + y).clamp(-1.4, 1.4);
    }

    pub fn go(&mut self, by: f32) {
        self.far = (self.far + by).clamp(NEAR, FAR);
    }
}

/// What a picture depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub model: usize,
    pub camera: Camera,
    /// How far the cubes have turned.
    pub turned: f32,
    pub color: u32,
    pub dark: bool,
    pub size: (i32, i32),
    /// Four points for each pixel, for smooth edges.
    pub fine: bool,
}

pub struct Studio {
    renderer: Renderer,
    pieces: Vec<Piece>,
    model: usize,
    ground: Vec<Px>,
    ground_of: (i32, i32, bool),
    points: Vec<Px>,
}

/// The size to draw for a place on the screen.
pub fn size_for(w: f32, h: f32) -> (i32, i32) {
    let k = (MOST as f32 / w.max(h)).min(1.0);
    (((w * k) as i32).max(1), ((h * k) as i32).max(1))
}

impl Studio {
    pub fn new() -> Self {
        Self { renderer: Renderer::new(1, 1), pieces: build(0), model: 0, ground: Vec::new(), ground_of: (0, 0, false), points: Vec::new() }
    }

    /// Triangles of the last picture.
    pub fn triangles(&self) -> u32 {
        self.renderer.triangles
    }

    /// Draws a picture as RGBA.
    pub fn draw(&mut self, s: &Shot) -> Vec<u8> {
        let k = if s.fine { 2 } else { 1 };
        let (w, h) = (s.size.0 * k, s.size.1 * k);
        if self.model != s.model {
            (self.model, self.pieces) = (s.model, build(s.model));
        }
        if self.ground_of != (w, h, s.dark) {
            self.ground = ground(w, h, s.dark);
            self.ground_of = (w, h, s.dark);
            self.renderer.resize(w, h);
        }
        self.points.clone_from(&self.ground);
        let r = &mut self.renderer;
        r.clear_depth();
        let ((sy, cy), (sp, cp), far) = (sincos(s.camera.yaw), sincos(s.camera.pitch), s.camera.far);
        r.view = Mat4::look_at(v3(far * cp * sy, far * sp, far * cp * cy), v3(0.0, 0.0, 0.0), v3(0.0, 1.0, 0.0));
        let mut c = Canvas::new(&mut self.points, w, h, w);
        shadow(&mut c, w / 2, h * 80 / 100, (w as f32 * 2.56 / far) as i32, (h as f32 * 0.4 / far) as i32);
        let turn = Mat4::rotate_y(if s.model == CUBES { s.turned } else { 0.0 });
        for (mesh, place, own) in &self.pieces {
            let mut m = Material::new(own.unwrap_or(s.color));
            if own.is_some() && s.model == 1 {
                (m.specular, m.rim) = (0.9, 0.2);
            }
            r.draw(&mut c, 0, 0, mesh, &turn.mul(place), &m);
        }
        let mut rgba = Vec::with_capacity((s.size.0 * s.size.1 * 4) as usize);
        for y in 0..s.size.1 {
            for x in 0..s.size.0 {
                let at = |i: i32| self.points[((y * k + i / 2) * w + x * k + i % 2) as usize];
                let p = if s.fine { middle([at(0), at(1), at(2), at(3)]) } else { at(0) };
                let c = gfx::dither(p, x as usize, y as usize);
                rgba.extend([(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]);
            }
        }
        rgba
    }
}

/// The middle of four colors.
fn middle(p: [Px; 4]) -> Px {
    let part = |f: fn(Px) -> u32| (p.iter().map(|p| f(*p)).sum::<u32>() / 4) as u16;
    color::rgba16(part(color::r), part(color::g), part(color::b), 0xffff)
}

/// What is behind the model, with a soft light in the middle.
fn ground(w: i32, h: i32, dark: bool) -> Vec<Px> {
    let (top, bottom, light, most) = if dark { (0x1c2030, 0x07080c, 0x4a5a8a, 0.27) } else { (0xf4f1ec, 0xc9ced8, 0xffffff, 0.55) };
    let (top, bottom, light) = (color::hex(top), color::hex(bottom), color::hex(light));
    let (x0, y0, r) = (w as f32 * 0.5, h as f32 * 0.45, h as f32 * 0.56);
    let mut all = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let row = color::mix(top, bottom, (65535 * i64::from(y) / i64::from(h)) as u32);
        for x in 0..w {
            let far = (x as f32 - x0).hypot(y as f32 - y0) / r;
            // It ends flat, so that no edge is seen.
            let k = (1.0 - far).max(0.0);
            all.push(color::mix(row, light, (k * k * (3.0 - 2.0 * k) * most * 65535.0) as u32));
        }
    }
    all
}

/// The shadow on the floor below the model.
fn shadow(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
    for k in 1..=24 {
        let (w, h) = (w * k / 24, h * k / 24);
        c.ellipse(abi::Rect::new(x - w, y - h, 2 * w, 2 * h), color::alpha16(color::BLACK, 900), true);
    }
}

/// How far something turns by itself in some seconds.
pub fn spin(seconds: f32) -> f32 {
    // After a pause of the computer it goes on where it was.
    g3d::clamp01(seconds) * 0.6
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(model: usize) -> Shot {
        Shot { model, camera: Camera::default(), turned: 0.0, color: 0xd9822b, dark: true, size: (120, 80), fine: false }
    }

    #[test]
    fn every_model_is_seen() {
        let mut s = Studio::new();
        for m in 0..MODELS.len() {
            let p = s.draw(&shot(m));
            assert_eq!(p.len(), 120 * 80 * 4);
            assert!(s.triangles() > 50, "{m}");
            let bright = p.chunks(4).filter(|p| p[0] > 90 || p[1] > 90 || p[2] > 90).count();
            assert!(bright > 200, "{m}: {bright}");
        }
        assert_eq!(build(CUBES).len(), 13);
    }

    #[test]
    fn a_fine_picture_has_the_same_size_and_more_steps() {
        let mut s = Studio::new();
        let coarse = s.draw(&shot(0));
        let fine = s.draw(&Shot { fine: true, ..shot(0) });
        assert_eq!(fine.len(), coarse.len());
        assert_ne!(fine, coarse);
        assert_eq!(middle([color::hex(0), color::hex(0), color::hex(0xffffff), color::hex(0xffffff)]), color::rgba16(0x7fff, 0x7fff, 0x7fff, 0xffff));
    }

    #[test]
    fn the_camera_stays_outside_and_upright() {
        let mut c = Camera::default();
        c.go(-100.0);
        c.turn(100.0, 100.0);
        assert!(c.far == NEAR && c.pitch == 1.4 && c.yaw.abs() < 7.0);
        c.go(100.0);
        assert_eq!(c.far, FAR);
        assert_eq!((size_for(0.0, 0.0), size_for(2560.0, 1280.0)), ((1, 1), (1280, 640)));
    }
}
