//! The question whether a program may do something that concerns the whole computer. The kernel
//! decides and waits; this only shows what it asks and brings the answer back. While the window is
//! there, no other one gets the mouse or the keyboard.

use abi::{permission, win};
use alovira::prelude::*;
use alovira::{Key, apps, close_window, icons, is_thai, sound};
use rt::permission::{Asked, State, answer, asked};

use crate::seam::{SHEET, round};
use crate::{ASK, Want};

/// An answer counts once this long nothing was pressed: whoever was typing or clicking when the
/// question came did not mean it.
const QUIET: f64 = 1.0;
const EDGE: f32 = 22.0;
/// Between the text and the answers.
const GAP: f32 = 14.0;
/// Longer paths lose their middle.
const LONGEST: usize = 120;
const SHORT: usize = 60;

#[derive(Default)]
pub struct Ask {
    shown: Option<Asked>,
    /// When something was pressed last, or the question came, in the time of the window.
    pressed: Option<f64>,
    /// An answer counts now.
    is_ready: bool,
    /// How high the text was in the last frame.
    text: Option<f32>,
    /// All of it does not fit on the screen, so it only says the most important things.
    is_short: bool,
    /// How often [`Ask::check`] saw no window.
    missed: u32,
}

impl Ask {
    /// What the system says: there is a question, or (0) there is none any more.
    pub fn change(&mut self, id: u32) {
        *self = Self::default();
        close_window(ASK);
        if id == 0 {
            return;
        }
        self.shown = asked();
        if self.shown.is_some() {
            sound::play("notify");
            App::new("Permission").frameless().transparent().flags(win::ASK | win::NO_TASKBAR).open(ASK);
        }
    }

    /// The keyboard has just come to the window, such as from the lock screen.
    pub fn wait(&mut self) {
        (self.pressed, self.is_ready) = (None, false);
    }

    /// Nobody can answer when the window did not open: the program must not wait for ever.
    pub fn check(&mut self) {
        let is_missing = self.shown.is_some() && alovira::handle_of(ASK).is_none();
        // It opens a little later than it was asked for.
        self.missed = if is_missing { self.missed + 1 } else { 0 };
        if self.missed > 1 {
            rt::println!("desktop: cannot show a question");
            self.say(State::Ask);
        }
    }

    fn say(&mut self, state: State) {
        if let Some(q) = self.shown.take()
            && let Err(e) = answer(q.id, state)
        {
            rt::println!("desktop: the answer came too late: {}", abi::err::name(e));
        }
        close_window(ASK);
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Vec<Want> {
        let Some(q) = self.shown.clone() else { return Vec::new() };
        self.settle(ui);
        let all = ui.ctx.screen();
        ui.painter().fill(all, 0.0, Color::BLACK.alpha(0.5));
        let ready = self.is_ready;
        let most = all.height() - 16.0;
        // Larger text needs more room, not only more lines.
        let width = (34.0 * ui.ctx.theme.body_size).min(all.width() - 24.0);
        let buttons = ui.ctx.theme.control_height;
        let around = 2.0 * EDGE + GAP + buttons;
        let height = self.text.map_or(most, |t| (t + around).min(most));
        let place = Rect::from_center_size(all.center(), vec2(width, height)).snap(1.0);
        let inner = place.shrink(EDGE);
        let (mut said, mut text) = (None, 0.0);
        // It shows from the second frame on, when its height is known.
        ui.faded(if self.text.is_some() { 1.0 } else { 0.0 }, |ui| {
            crate::seam::solid(ui, place, round(SHEET), |ui| {
                // The answers are always in sight, whatever happens to the text.
                let above = Rect::from_min_max(inner.min, vec2(inner.max.x, inner.max.y - buttons - GAP));
                let is_short = self.is_short;
                ui.at(ui.id().with("question"), above, |ui| {
                    let mut show = |ui: &mut Ui| text = ui.column(above.width(), |ui| question(ui, &q, is_short)).rect.height();
                    if self.text.is_some_and(|t| t > above.height() + 1.0) {
                        Scroll::vertical().height(above.height()).show(ui, show);
                    } else {
                        show(ui);
                    }
                });
                let below = Rect::from_min_max(vec2(inner.min.x, inner.max.y - buttons), inner.max);
                ui.at(ui.id().with("answers"), below, |ui| said = answers(ui, ready));
            });
        });
        let text = text.ceil();
        if self.text != Some(text) {
            (self.text, self.is_short) = (Some(text), self.is_short || text + around > most);
            ui.ctx.request_repaint();
        }
        if ready && ui.ctx.take_escape() {
            said = Some(State::Refuse);
        }
        if let Some(state) = said {
            self.say(state);
        }
        Vec::new()
    }

    /// Lets the keys and clicks go that were not meant for the question.
    fn settle(&mut self, ui: &mut Ui) {
        if self.is_ready {
            return;
        }
        let now = ui.ctx.time();
        let is_pressed = ui.ctx.input.pressed || ui.ctx.input.down || !ui.ctx.input.take_keys().is_empty();
        let since = match self.pressed {
            Some(t) if !is_pressed => t,
            _ => *self.pressed.insert(now),
        };
        self.is_ready = now - since >= QUIET;
        ui.ctx.request_repaint();
    }
}

/// Says what the question is.
fn question(ui: &mut Ui, q: &Asked, is_short: bool) {
    let body = ui.ctx.theme.body_size;
    let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
    let name = apps::name_at(&q.path);
    let name = if is_thai() { name } else { format!("“{name}”") };
    let (title, reason) = words(q.kind);
    ui.spacing = 0.6 * body;
    ui.text(&title.replace("{app}", &name), &TextStyle::new(1.3 * body).weight(Weight::Semibold), ink);
    ui.text(&apps::in_one_line(&q.path, if is_short { SHORT } else { LONGEST }), &TextStyle::new(0.9 * body), faint);
    if q.changed {
        let color = ui.ctx.theme.warning;
        ui.row(|ui| {
            ui.spacing = 0.5 * body;
            let icon = ui.allocate(Vec2::splat(1.3 * body));
            ui.painter().icon(icon.center(), 1.2 * body, icons::REFRESH, color);
            let width = ui.available_width();
            ui.column(width, |ui| {
                ui.text(tr("The program has changed since you last answered, such as by an update. So you are asked again."), &TextStyle::new(body), ink);
            });
        });
    }
    ui.text(&reason.replace("{app}", &name), &TextStyle::new(body), ink);
    if !is_short {
        ui.text(tr("You can change your answer later in Settings, under Program permissions."), &TextStyle::new(0.9 * body), faint);
    }
}

/// The two answers. The one that was given.
fn answers(ui: &mut Ui, ready: bool) -> Option<State> {
    let half = ((ui.available_width() - 10.0) * 0.5).floor();
    let mut said = None;
    let refuse = ui.enabled(ready, |ui| {
        ui.row(|ui| {
            ui.spacing = 10.0;
            if ui.add(Button::new(tr("Allow")).width(half).id("allow")).clicked {
                said = Some(State::Allow);
            }
            let no = ui.add(Button::new(tr("Don't allow")).width(half).prominent().id("refuse"));
            if no.clicked {
                said = Some(State::Refuse);
            }
            no.id
        })
        .inner
    });
    // The Tab key goes on from here, to the other one.
    if ui.ctx.focus().is_none() {
        ui.ctx.set_focus(Some(refuse));
    }
    // An Enter that no button took, because the user has not moved to one with the Tab key.
    if ready && ui.ctx.input.take_key(Key::Enter) {
        said = said.or(Some(State::Refuse));
    }
    said.filter(|_| ready)
}

/// What a program wants, and what that means.
fn words(kind: usize) -> (&'static str, &'static str) {
    let (title, reason) = match kind {
        permission::SCREEN => (
            "{app} wants to take a picture of the screen",
            "The picture shows everything that is open, also what is in other programs. If you don't allow it, {app} gets no picture.",
        ),
        permission::SETTINGS => (
            "{app} wants to change settings of the computer",
            "For example the clock, the screen or the keyboard. If you don't allow it, everything stays as it is.",
        ),
        permission::POWER => (
            "{app} wants to turn the computer off or restart it",
            "What is not saved in your programs is lost then. If you don't allow it, the computer stays on.",
        ),
        permission::PROGRAMS => ("{app} wants to close other programs", "What is not saved in them is lost then. If you don't allow it, they go on."),
        permission::NOTICES => (
            "{app} wants to read and remove the notifications of other programs",
            "Messages and names can be in them. If you don't allow it, {app} does not see them.",
        ),
        permission::INPUT => (
            "{app} wants to type into other programs",
            "It can then enter text and commands wherever you are typing, as if you did. If you don't allow it, only your own keys count.",
        ),
        _ => ("{app} wants to do something that concerns the whole computer", "If you don't allow it, nothing happens."),
    };
    (tr(title), tr(reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_its_words() {
        let all: Vec<_> = (0..=permission::COUNT).map(words).collect();
        assert!(all.iter().all(|w| w.0.contains("{app}") && w.1.contains("don't allow")));
        assert!((1..all.len()).all(|i| !all[..i].contains(&all[i])));
    }
}
