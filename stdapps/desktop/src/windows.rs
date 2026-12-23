//! The sheet that Alt+Tab opens: the open windows, the last used one first.

use std::collections::HashMap;

use abi::win;
use alovira::prelude::*;
use alovira::{Picture, close_window, handle_of, program_icon, redraw};

use crate::seam::{SMALL, STRONG, chosen, edges, on_seam, text_at};
use crate::state::State;
use crate::{Side, WINDOWS, Want};

const CELL: Vec2 = vec2(232.0, 206.0);
const THUMB: Vec2 = vec2(208.0, 130.0);
const EDGE: f32 = 12.0;

#[derive(Default)]
pub struct Windows {
    order: Vec<u32>,
    selected: usize,
    pictures: HashMap<u32, Option<(ImageId, Vec2)>>,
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
                    let size = vec2(self.order.len() as f32 * CELL.x, CELL.y) + Vec2::splat(2.0 * EDGE);
                    crate::open_sheet(WINDOWS, tr("Windows"), Side::Middle, (size.x as i32, size.y as i32), win::NO_FOCUS);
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

    pub fn ui(&mut self, ui: &mut Ui, state: &State) -> Vec<Want> {
        let mut wants = Vec::new();
        on_seam(ui, 0.0, |ui| {
            edges(ui);
            let all = ui.ctx.screen();
            let list = Scroll::horizontal().id("windows").width(all.width());
            let now = list.offset(ui).x;
            let (left, right) = (self.selected as f32 * CELL.x, (self.selected + 1) as f32 * CELL.x + 2.0 * EDGE);
            if left < now {
                list.scroll_to(ui, vec2(left, 0.0));
            } else if right > now + all.width() {
                list.scroll_to(ui, vec2(right - all.width(), 0.0));
            }
            list.show(ui, |ui| {
                let origin = ui.cursor() + Vec2::splat(EDGE);
                ui.reserve(vec2(self.order.len() as f32 * CELL.x + 2.0 * EDGE, CELL.y + 2.0 * EDGE));
                for (i, id) in self.order.clone().into_iter().enumerate() {
                    let Some(w) = state.windows.iter().find(|w| w.id == id) else { continue };
                    let cell = Rect::from_min_size(origin + vec2(i as f32 * CELL.x, 0.0), CELL).shrink(2.0);
                    let r = ui.interact(ui.id().with(id), cell, Sense::Click);
                    chosen(ui, cell, r.hovered, self.selected == i);
                    self.thumb(ui, id, rect(cell.center().x - 0.5 * THUMB.x, cell.min.y + 10.0, THUMB.x, THUMB.y));
                    let (x, y) = (cell.min.x + 10.0, cell.min.y + THUMB.y + 20.0);
                    if let Some(icon) = program_icon(ui.ctx, w.app(), 28.0) {
                        ui.painter().image(rect(x, y + 4.0, 28.0, 28.0), 0.0, icon);
                    }
                    let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
                    let room = cell.max.x - x - 48.0;
                    text_at(ui, x + 38.0, y + 9.0, room, w.title(), STRONG, ink);
                    let program = if w.minimized != 0 { tr("Minimized").to_owned() } else { state.title_of(w.app()) };
                    text_at(ui, x + 38.0, y + 28.0, room, &program, SMALL, faint);
                    if r.clicked {
                        wants.push(Want::Window(abi::wm::ACTIVATE, id));
                        wants.push(Want::Close(WINDOWS));
                    }
                }
            });
        });
        if !wants.is_empty() {
            self.order.clear();
        }
        wants
    }

    /// The window as it looked when the sheet opened.
    fn thumb(&mut self, ui: &mut Ui, id: u32, frame: Rect) {
        let ctx = &mut *ui.ctx;
        let picture = *self.pictures.entry(id).or_insert_with(|| {
            let picture = Picture::from_window(rt::win::snapshot(id, THUMB.x as u32, THUMB.y as u32).ok()?);
            let size = picture.size();
            picture.upload(ctx).map(|i| (i, size))
        });
        match picture {
            Some((image, size)) => ui.painter().image(Rect::from_center_size(frame.center(), size), 6.0, image),
            None => {
                let fill = ui.surface.fill();
                ui.painter().fill(frame, Corners::Round(6.0), fill);
            }
        }
    }
}
