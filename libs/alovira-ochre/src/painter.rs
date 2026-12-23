//! Draws the frames of a window: with the processor, or on the graphics card if that is wanted and
//! there is a good one. Whoever draws, the window looks the same.

use std::collections::HashMap;

use alovira_core::context::{Command, FrameOutput, Viewport};
use alovira_core::{Context, TextEngine};
use alovira_soft::{Area, Renderer};

use crate::pixels::{pack_row, pack_row_rgba};

#[cfg(target_os = "ochre")]
use crate::card::Drawn;

/// There is no such card outside of Ochre.
#[cfg(not(target_os = "ochre"))]
use nowhere::Drawn;

/// The pixels of a window, row by row.
pub struct Target<'a> {
    pub pixels: &'a mut [u64],
    pub stride: usize,
}

impl Target<'_> {
    /// The part of an area that is there: the window may be smaller than the picture for a moment.
    fn part(&self, a: Area) -> Option<Area> {
        let rows = self.pixels.len().checked_div(self.stride).unwrap_or(0);
        let a = a.intersect(&Area::new(0, 0, self.stride as i32, rows as i32));
        (!a.is_empty()).then_some(a)
    }

    fn row(&mut self, a: Area, y: usize) -> &mut [u64] {
        &mut self.pixels[y * self.stride..][a.x0 as usize..a.x1 as usize]
    }
}

pub struct Painter {
    soft: Renderer,
    card: Option<Drawn>,
    /// What lies behind the window shines through.
    clear: bool,
    /// The card has failed in this window.
    failed: bool,
    /// The images, for whoever draws next. Nobody does without a card.
    images: HashMap<u64, Command>,
}

impl Painter {
    pub fn new(clear: bool) -> Self {
        Self { soft: Renderer::new(), card: None, clear, failed: false, images: HashMap::new() }
    }

    /// Takes images. Returns whether the command was for the painter.
    pub fn apply(&mut self, c: &Command) -> bool {
        let own = match &mut self.card {
            Some(card) => {
                card.apply(c);
                matches!(c, Command::UploadImage { .. } | Command::RemoveImage(_))
            }
            None => self.soft.apply(c),
        };
        if own && !self.failed {
            self.keep(c);
        }
        own
    }

    fn keep(&mut self, c: &Command) {
        match c {
            Command::UploadImage { id, .. } => _ = self.images.insert(id.value(), c.clone()),
            Command::RemoveImage(id) => _ = self.images.remove(&id.value()),
            _ => {}
        }
    }

    /// Only the processor draws from here on.
    fn give_up(&mut self) {
        (self.card, self.failed, self.images) = (None, true, HashMap::new());
    }

    /// Paints everything the next time.
    pub fn forget(&mut self) {
        self.soft.forget();
        if let Some(card) = &mut self.card {
            card.forget();
        }
    }

    /// Paints a frame and copies what has changed into the window. Returns those parts.
    pub fn render(&mut self, view: Viewport, out: &FrameOutput, text: &mut TextEngine, to: &mut Target<'_>) -> Vec<Area> {
        if self.card.is_none() && !self.failed {
            if let Some(mut card) = Drawn::start(self.clear) {
                self.images.values().for_each(|c| card.apply(c));
                (self.card, self.soft) = (Some(card), Renderer::new());
            } else if !Drawn::may_come() {
                self.give_up();
            }
        }
        if let Some(card) = &mut self.card {
            match card.render(view, out, text) {
                Ok(Some(area)) => {
                    let Some(a) = to.part(area) else { return Vec::new() };
                    for y in a.y0 as usize..a.y1 as usize {
                        pack_row_rgba(card.row(y, a.x0 as usize..a.x1 as usize), to.row(a, y));
                    }
                    return vec![a];
                }
                Ok(None) => return Vec::new(),
                Err(e) => {
                    rt::println!("alovira: the processor draws from here on, {e}");
                    self.images.values().for_each(|c| _ = self.soft.apply(c));
                    self.give_up();
                }
            }
        }
        let areas: Vec<Area> = self.soft.render(view, out, text).into_iter().filter_map(|a| to.part(a)).collect();
        let from = self.soft.surface();
        for a in &areas {
            for y in a.y0 as usize..a.y1 as usize {
                pack_row(&from.data[y * from.width..][a.x0 as usize..a.x1 as usize], to.row(*a, y));
            }
        }
        areas
    }

    /// Tells the context what lies behind its glass. Returns whether that asks for another frame.
    pub fn hand_measurements(&mut self, ctx: &mut Context) -> bool {
        match &mut self.card {
            Some(card) => card.hand_measurements(ctx),
            None => self.soft.hand_measurements(ctx),
        }
    }
}

#[cfg(not(target_os = "ochre"))]
mod nowhere {
    use super::*;

    pub enum Drawn {}

    impl Drawn {
        pub fn start(_: bool) -> Option<Self> {
            None
        }

        pub fn may_come() -> bool {
            false
        }

        pub fn apply(&mut self, _: &Command) {
            match *self {}
        }

        pub fn forget(&mut self) {
            match *self {}
        }

        pub fn render(&mut self, _: Viewport, _: &FrameOutput, _: &mut TextEngine) -> Result<Option<Area>, String> {
            match *self {}
        }

        pub fn row(&self, _: usize, _: std::ops::Range<usize>) -> &[u8] {
            match *self {}
        }

        pub fn hand_measurements(&mut self, _: &mut Context) -> bool {
            match *self {}
        }
    }
}
