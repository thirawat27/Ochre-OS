//! Drawing on the graphics card with the renderer of Alovira.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use alovira_core::context::{Command, FrameOutput, Viewport};
use alovira_core::{Context, TextEngine};
use alovira_soft::Area;
use alovira_virgl::{Card, Screen};
use alovira_wgpu::Renderer;

use crate::pixels::changed;

/// The card that all windows of the program share.
enum Shared {
    Untried,
    /// Another thread opens it and prepares the shaders. Until then the processor draws, so that
    /// windows do not open later.
    Coming(Receiver<Result<Card, String>>),
    Here(Card),
    /// There is none, or it is not wanted.
    None,
}

thread_local! {
    static CARD: RefCell<Shared> = const { RefCell::new(Shared::Untried) };
}

/// Only if the user has chosen it, or with `OCHRE_DRAW=gpu`: the whole picture has to come back from the card, and most of the
/// time the processor has painted the little that changed long before.
fn wanted() -> bool {
    match std::env::var("OCHRE_DRAW").as_deref() {
        Ok(way) => way == "gpu",
        Err(_) => rt::config_get(abi::config::DRAW_ON_CARD) == 1,
    }
}

fn open() -> Shared {
    let (send, receive) = channel();
    let wake = crate::waker();
    let work = move || {
        let card = Card::open();
        if let Ok(c) = &card {
            // The card keeps the shaders for the renderers of the windows.
            drop(Renderer::new(&c.device, &c.queue, Screen::FORMAT));
        }
        if send.send(card).is_ok() {
            wake.wake();
        }
    };
    match std::thread::Builder::new().name("card".into()).spawn(work) {
        Ok(_) => Shared::Coming(receive),
        Err(_) => Shared::None,
    }
}

/// The card, once it is there.
fn card() -> Option<Card> {
    CARD.with_borrow_mut(|c| {
        match c {
            Shared::Untried => *c = if wanted() { open() } else { Shared::None },
            Shared::Coming(r) => match r.try_recv() {
                Ok(Ok(card)) => *c = Shared::Here(card),
                Ok(Err(e)) => {
                    rt::println!("alovira: the processor draws, {e}");
                    *c = Shared::None;
                }
                Err(TryRecvError::Disconnected) => *c = Shared::None,
                Err(TryRecvError::Empty) => {}
            },
            _ => {}
        }
        match c {
            Shared::Here(card) if card.error().is_none() => Some(card.clone()),
            _ => None,
        }
    })
}

/// A window that the card draws.
pub struct Drawn {
    card: Card,
    renderer: Renderer,
    screen: Option<Screen>,
    /// The picture that is in the window.
    last: Vec<u8>,
}

impl Drawn {
    /// `clear`: what lies behind the window shines through.
    pub fn start(clear: bool) -> Option<Self> {
        let card = card()?;
        let make = if clear { Renderer::see_through } else { Renderer::new };
        let renderer = make(&card.device, &card.queue, Screen::FORMAT);
        Some(Self { card, renderer, screen: None, last: Vec::new() })
    }

    /// Whether there may still be a card to draw with.
    pub fn may_come() -> bool {
        CARD.with_borrow(|c| match c {
            Shared::Untried | Shared::Coming(_) => true,
            Shared::Here(card) => card.error().is_none(),
            Shared::None => false,
        })
    }

    pub fn apply(&mut self, c: &Command) {
        self.renderer.apply(c);
    }

    pub fn forget(&mut self) {
        // A new picture is all new.
        self.screen = None;
        self.renderer.full_redraw = true;
    }

    /// Draws a frame. Returns the part that has changed.
    pub fn render(&mut self, view: Viewport, out: &FrameOutput, text: &mut TextEngine) -> Result<Option<Area>, String> {
        let side = |v: f32| ((v * view.pixels_per_point).round() as u32).max(1);
        let size = (side(view.size.x), side(view.size.y));
        if self.screen.as_ref().is_none_or(|s| s.size() != size) {
            self.screen = None;
            self.screen = Some(Screen::new(&self.card, size)?);
            self.last.clear();
        }
        let Some(screen) = &mut self.screen else { return Ok(None) };
        let differs = self.renderer.prepare(view, out, text);
        self.renderer.full_redraw = false;
        if !differs {
            return self.card.error().map_or(Ok(None), |e| Err(e.to_owned()));
        }
        self.renderer.draw(&screen.view);
        Ok(changed(screen.read()?, &mut self.last, size.0 as usize))
    }

    /// Pixels of the last frame, four bytes each.
    pub fn row(&self, y: usize, x: Range<usize>) -> &[u8] {
        let width = self.screen.as_ref().map_or(0, |s| s.size().0 as usize);
        &self.last[(y * width + x.start) * 4..(y * width + x.end) * 4]
    }

    pub fn hand_measurements(&mut self, ctx: &mut Context) -> bool {
        let mut again = false;
        self.renderer.take_measurements(|id, m| again |= ctx.set_measurement(id, m));
        again | self.renderer.needs_another_frame()
    }
}
