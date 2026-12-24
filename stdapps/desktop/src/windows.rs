//! What Alt+Tab opens in the middle of the screen: a picture of every open window in its own shape,
//! the last used one first. A ring goes to the chosen one.

use std::collections::HashMap;

use abi::{WinInfo, win};
use alovira::prelude::*;
use alovira::{Motion, Picture, close_window, handle_of, program_icon, redraw};

use crate::seam::{SHEET, SMALL, on_seam, one_line, round, text_in};
use crate::state::State;
use crate::{WINDOWS, Want};

/// Around everything.
const EDGE: f32 = 26.0;
/// Between two pictures.
const APART: f32 = 24.0;
/// Below a picture: half of the icon, which stands on its lower edge, and the title.
const FOOT: f32 = 52.0;
const ICON: f32 = 40.0;
/// How high pictures are where there is room for that, and at least.
const HIGH: f32 = 176.0;
const LOW: f32 = 40.0;

#[derive(Default)]
pub struct Windows {
    order: Vec<u32>,
    selected: usize,
    pictures: HashMap<u32, Option<(ImageId, Vec2)>>,
    /// How high the pictures are.
    high: f32,
    /// Counts how often it was opened, so that the ring does not come from where it was last time.
    opened: u32,
}

/// The size of the picture of a window with this shape.
fn picture_size(shape: Vec2, high: f32) -> Vec2 {
    vec2((high * shape.x / shape.y.max(1.0)).clamp(0.6 * high, 2.0 * high).round(), high)
}

/// Rows of pictures, each row in the middle, and the size of all of it.
fn lay_out(shapes: &[Vec2], high: f32, widest: f32) -> (Vec<Rect>, Vec2) {
    let mut rows: Vec<(Vec<Vec2>, f32)> = Vec::new();
    for shape in shapes {
        let size = picture_size(*shape, high);
        match rows.last_mut() {
            Some((row, width)) if *width + APART + size.x <= widest => {
                *width += APART + size.x;
                row.push(size);
            }
            _ => rows.push((vec![size], size.x)),
        }
    }
    let width = rows.iter().map(|r| r.1).fold(0.0, f32::max);
    let mut places = Vec::new();
    for (i, (row, wide)) in rows.iter().enumerate() {
        let mut x = (0.5 * (width - wide)).round();
        for size in row {
            places.push(Rect::from_min_size(vec2(x, i as f32 * (high + FOOT)), *size));
            x += size.x + APART;
        }
    }
    (places, vec2(width, rows.len() as f32 * (high + FOOT)))
}

/// The largest pictures that fit in a room.
fn fit(shapes: &[Vec2], room: Vec2) -> (f32, Vec2) {
    let mut high = HIGH;
    loop {
        let size = lay_out(shapes, high, room.x).1;
        if high <= LOW || (size.x <= room.x && size.y <= room.y) {
            return (high, size);
        }
        high = (0.9 * high).round().max(LOW);
    }
}

fn shape_of(w: &WinInfo) -> Vec2 {
    vec2(w.rect.w.max(1) as f32, w.rect.h.max(1) as f32)
}

impl Windows {
    /// What the keys ask for: 1 the next one, 2 the one before, 3 go there, 0 nothing.
    pub fn step(&mut self, state: &State, code: u32) {
        let open = handle_of(WINDOWS).is_some();
        match code {
            1 | 2 => {
                if !open {
                    self.order = state.windows.iter().map(|w| w.id).collect();
                    // The images went with the last window.
                    self.pictures.clear();
                    self.selected = 0;
                    if self.order.is_empty() {
                        return;
                    }
                    rt::println!("desktop: switcher with {} windows", self.order.len());
                    self.open(state);
                }
                let n = self.order.len().max(1);
                self.selected = if code == 1 { (self.selected + 1) % n } else { (self.selected + n - 1) % n };
                redraw(WINDOWS);
            }
            3 => {
                if let Some(id) = self.order.get(self.selected).filter(|_| open || !self.order.is_empty()) {
                    _ = rt::win::wm_config(abi::wm::ACTIVATE, *id as usize);
                }
                self.order.clear();
                close_window(WINDOWS);
            }
            _ => {
                self.order.clear();
                close_window(WINDOWS);
            }
        }
    }

    fn open(&mut self, state: &State) {
        let room = crate::room();
        let shapes: Vec<Vec2> = state.windows.iter().map(shape_of).collect();
        let most = vec2((0.84 * room.w as f32).min(1240.0), 0.84 * room.h as f32) - Vec2::splat(2.0 * EDGE);
        let (high, size) = fit(&shapes, most);
        (self.high, self.opened) = (high, self.opened.wrapping_add(1));
        // The title is nearer to the edge than a picture.
        let (w, h) = ((size.x + 2.0 * EDGE) as i32, (size.y + 2.0 * EDGE - 12.0) as i32);
        let place = abi::Rect::new((room.w - w) / 2, room.y + (room.h - h) / 2, w, h);
        crate::part(tr("Windows"), place, win::TOPMOST | win::NO_FOCUS).open(WINDOWS);
    }

    pub fn ui(&mut self, ui: &mut Ui, state: &State) -> Vec<Want> {
        let mut wants = Vec::new();
        let windows: Vec<&WinInfo> = self.order.iter().filter_map(|id| state.windows.iter().find(|w| w.id == *id)).collect();
        // One that has closed meanwhile leaves no gap.
        let chosen = self.order.get(self.selected).copied();
        self.order = windows.iter().map(|w| w.id).collect();
        self.selected = self.order.iter().position(|id| Some(*id) == chosen).unwrap_or(self.selected.min(self.order.len().saturating_sub(1)));
        on_seam(ui, SHEET, |ui| {
            let all = ui.ctx.screen();
            let shapes: Vec<Vec2> = windows.iter().copied().map(shape_of).collect();
            let (places, size) = lay_out(&shapes, self.high, all.width() - 2.0 * EDGE);
            let origin = vec2((0.5 * (all.width() - size.x)).round(), EDGE);
            for (i, (w, place)) in windows.iter().zip(places).enumerate() {
                let frame = place.translate(origin);
                let cell = rect(frame.min.x, frame.min.y, frame.width(), frame.height() + FOOT - 8.0);
                let r = ui.interact(ui.id().with(w.id), cell, Sense::Click);
                self.window(ui, w, state, frame, self.selected == i, r.hovered);
                ui.describe(|| alovira::access::AccessNode::new(r.id, alovira::access::Role::Button, r.rect, w.title()));
                if r.clicked {
                    wants.push(Want::Window(abi::wm::ACTIVATE, w.id));
                    wants.push(Want::Close(WINDOWS));
                }
            }
        });
        if !wants.is_empty() {
            self.order.clear();
        }
        wants
    }

    /// A window: its picture, the icon of its program on the lower edge of that, and its title.
    fn window(&mut self, ui: &mut Ui, w: &WinInfo, state: &State, frame: Rect, selected: bool, hovered: bool) {
        let corners = Corners::Round(round(12.0));
        let minimized = w.minimized != 0;
        ui.painter().shadow(frame.translate(vec2(0.0, 4.0)), corners, 14.0, Color::BLACK.alpha(0.3));
        match self.picture(ui, w.id, frame.size()) {
            // A window with an unusual shape is cut to the frame.
            Some((image, size)) => {
                let k = (frame.width() / size.x).max(frame.height() / size.y);
                let part = vec2(frame.width() / (k * size.x), frame.height() / (k * size.y));
                let from = vec2(0.5 * (1.0 - part.x), 0.0);
                let seen = if minimized { 0.4 } else { 1.0 };
                ui.painter().faded(seen).image_part(frame, corners, image, Rect::from_min_size(from, part), Color::WHITE);
            }
            None => {
                let fill = ui.surface.fill();
                ui.painter().fill(frame, corners, fill);
            }
        }
        let ink = ui.surface.text();
        if hovered && !selected {
            ui.painter().stroke(frame.expand(3.0), Corners::Round(round(15.0)), 2.0, ink.alpha(0.35));
        }
        if selected {
            let id = ui.id().with(("ring", self.opened));
            let ring = ui.ctx.animate_rect(id, frame.expand(5.5), Motion::SNAP);
            let accent = ui.ctx.theme.accent;
            ui.painter().stroke(ring, Corners::Round(round(17.0)), 3.0, accent);
        }
        if minimized {
            let style = SMALL.weight(Weight::Semibold);
            let room = frame.width() - 24.0;
            let width = one_line(ui, tr("Minimized"), style, room).size.x + 20.0;
            let pill = Rect::from_center_size(frame.center() - vec2(0.0, 8.0), vec2(width, 24.0));
            ui.painter().fill(pill, Corners::Capsule, Color::BLACK.alpha(0.6));
            text_in(ui, pill, tr("Minimized"), style, Color::WHITE);
        }
        let size = ICON.min(0.4 * frame.height());
        let at = Rect::from_center_size(vec2(frame.center().x, frame.max.y), Vec2::splat(size));
        if let Some(icon) = program_icon(ui.ctx, w.app(), size) {
            ui.painter().image(at, 0.0, icon);
        }
        let title = if w.title().is_empty() { state.title_of(w.app()) } else { w.title().to_owned() };
        let (style, color) = if selected { (SMALL.weight(Weight::Semibold), ink) } else { (SMALL, ui.surface.secondary()) };
        // Two titles never meet between their pictures.
        let line = rect(frame.min.x - 6.0, frame.max.y + 0.5 * size + 3.0, frame.width() + 12.0, 18.0);
        text_in(ui, line, &title, style, color);
    }

    /// The window as it looked when this opened.
    fn picture(&mut self, ui: &mut Ui, id: u32, room: Vec2) -> Option<(ImageId, Vec2)> {
        let ctx = &mut *ui.ctx;
        *self.pictures.entry(id).or_insert_with(|| {
            let picture = Picture::from_window(rt::win::snapshot(id, room.x as u32, room.y as u32).ok()?);
            let size = picture.size();
            picture.upload(ctx).map(|i| (i, size))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: Vec2 = vec2(1000.0, 700.0);

    #[test]
    fn pictures_keep_the_shape_of_the_window() {
        assert_eq!(picture_size(WIDE, 140.0), vec2(200.0, 140.0));
        assert_eq!(picture_size(vec2(1.0, 900.0), 100.0).x, 60.0, "never too narrow to see");
        assert_eq!(picture_size(vec2(9000.0, 1.0), 100.0).x, 200.0);
    }

    #[test]
    fn any_number_of_windows_fits() {
        let room = vec2(1200.0, 700.0);
        for n in 1..=40 {
            let shapes = vec![WIDE; n];
            let (high, size) = fit(&shapes, room);
            assert!(size.x <= room.x && size.y <= room.y, "{n} windows need {size:?}");
            let places = lay_out(&shapes, high, room.x).0;
            assert_eq!(places.len(), n);
            for (i, a) in places.iter().enumerate() {
                assert!(a.min.x >= 0.0 && a.max.x <= size.x && a.max.y <= size.y);
                assert!(places[i + 1..].iter().all(|b| a.intersect(*b).width() <= 0.0 || a.intersect(*b).height() <= 0.0));
            }
        }
    }
}
