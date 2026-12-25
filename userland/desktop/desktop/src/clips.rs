//! The sheet with what was copied (Win+V). It is only in the memory of this program, never on the
//! disk. Passwords are not in it.

use abi::config;
use alovira::prelude::*;
use alovira::{Key, close_window, icons};

use crate::seam::{BODY, SHEET, chosen, on_seam, one_line, text_at};
use crate::{CLIPS, Want};

/// Texts that are kept, the most of them that can be pinned, and the bytes of all together.
const MOST: usize = 40;
const MOST_PINNED: usize = 20;
const MOST_BYTES: usize = 1024 * 1024;
/// Longer ones are not kept. A program gets no more than this when it pastes, either.
pub const LONGEST: usize = 64 * 1024;
/// Programs that copy passwords. Older versions of them do not say so to the system.
const SECRETIVE: [&str; 2] = ["vault", "passgen"];

const WIDTH: f32 = 400.0;
const HEAD: f32 = 60.0;
const FOOT: f32 = 44.0;
const LINE: f32 = 58.0;
const EDGE: f32 = 20.0;

#[derive(Clone, Debug, PartialEq)]
struct Clip {
    id: u32,
    text: String,
    pinned: bool,
}

/// What was copied, the newest first.
#[derive(Default)]
struct History {
    all: Vec<Clip>,
    count: u32,
    /// The one that is on the clipboard now.
    current: Option<u32>,
}

impl History {
    fn copied(&mut self, text: String) {
        if text.is_empty() {
            // Who empties the clipboard wants the text to be gone.
            let gone = self.current.take();
            self.all.retain(|c| Some(c.id) != gone || c.pinned);
            return;
        }
        self.current = None;
        if text.trim().is_empty() || text.len() > LONGEST {
            return;
        }
        let pinned = match self.all.iter().position(|c| c.text == text) {
            Some(i) => self.all.remove(i).pinned,
            None => false,
        };
        self.count += 1;
        self.current = Some(self.count);
        self.all.insert(0, Clip { id: self.count, text, pinned });
        while self.all.len() > MOST || self.all.iter().map(|c| c.text.len()).sum::<usize>() > MOST_BYTES {
            let Some(last) = self.all.iter().rposition(|c| !c.pinned) else { break };
            self.all.remove(last);
        }
    }

    /// Pins a text, or not any more. False if there are too many.
    fn pin(&mut self, id: u32) -> bool {
        let pins = |all: &[Clip]| (all.iter().filter(|c| c.pinned).count(), all.iter().filter(|c| c.pinned).map(|c| c.text.len()).sum::<usize>());
        let (count, bytes) = pins(&self.all);
        let Some(c) = self.all.iter_mut().find(|c| c.id == id) else { return true };
        if !c.pinned && (count >= MOST_PINNED || bytes + c.text.len() > MOST_BYTES / 2) {
            return false;
        }
        c.pinned = !c.pinned;
        true
    }

    fn remove(&mut self, id: u32) {
        self.all.retain(|c| c.id != id);
    }

    /// The pinned ones first.
    fn shown(&self) -> Vec<&Clip> {
        let (mut first, rest): (Vec<_>, Vec<_>) = self.all.iter().partition(|c| c.pinned);
        first.extend(rest);
        first
    }
}

#[derive(Default)]
pub struct Clips {
    history: History,
    selected: usize,
    /// Bring the chosen one into view.
    reveal: bool,
    /// The window that gets the text.
    target: Option<u32>,
    /// No more can be pinned.
    full: bool,
}

/// What a click or a key wants.
enum Act {
    Take(u32),
    Pin(u32),
    Remove(u32),
}

fn is_on() -> bool {
    rt::config_get(config::CLIP_HISTORY) != 0
}

impl Clips {
    /// Something was copied by a program.
    pub fn copied(&mut self, secret: bool, program: Option<&str>) {
        if !is_on() {
            return;
        }
        if secret || program.is_some_and(|p| SECRETIVE.contains(&p)) {
            self.history.current = None;
            return;
        }
        // It can have become a secret since.
        if let Some(text) = rt::win::clip_shown(LONGEST) {
            self.history.copied(text);
        } else {
            self.history.current = None;
        }
    }

    pub fn locked(&mut self) {
        if rt::config_get(config::CLIP_HISTORY) == 2 {
            self.history = History::default();
        }
    }

    pub fn setting_changed(&mut self) {
        if !is_on() {
            self.history = History::default();
        }
    }

    /// Gets ready to be shown over a window. Returns the size that has room for everything.
    pub fn open(&mut self, target: Option<u32>) -> (i32, i32) {
        rt::println!("desktop: clipboard with {} texts", self.history.all.len());
        (self.selected, self.reveal, self.target, self.full) = (0, true, target, false);
        let lines = (self.history.all.len() as f32 * LINE).clamp(120.0, 8.0 * LINE);
        (WIDTH as i32, (HEAD + lines + FOOT) as i32)
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Vec<Want> {
        let mut act = None;
        on_seam(ui, SHEET, |ui| {
            let all = ui.ctx.screen();
            let (ink, faint) = (ui.surface.text(), ui.surface.secondary());
            text_at(ui, EDGE, 32.0, 200.0, tr("Clipboard"), TextStyle::new(17.0).weight(Weight::Bold), ink);
            if self.history.all.iter().any(|c| !c.pinned) {
                let l = one_line(ui, tr("Clear all"), BODY, 160.0);
                let place = rect(all.max.x - EDGE - l.size.x - 12.0, 18.0, l.size.x + 16.0, 28.0);
                let r = ui.interact(ui.id().with("clear"), place, Sense::Click).tooltip(ui, tr("Pinned ones stay"));
                chosen(ui, place, r.hovered, false);
                ui.painter().text_centered(place, &l, ink, 1.0);
                ui.describe(|| alovira::access::AccessNode::new(r.id, alovira::access::Role::Button, r.rect, tr("Clear all")));
                if r.clicked {
                    self.history.all.retain(|c| c.pinned);
                    self.selected = 0;
                }
            }
            act = self.keys(ui);
            let view = rect(0.0, HEAD, all.width(), all.height() - HEAD - FOOT);
            if self.history.all.is_empty() {
                let text = if is_on() {
                    tr("What you copy shows here, until the computer is switched off.")
                } else {
                    tr("The list is off. Settings, Account and lock, turns it on.")
                };
                let l = ui.layout_text(text, &BODY, Some(view.width() - 2.0 * EDGE));
                ui.painter().text(vec2(EDGE, view.min.y + 12.0), &l, faint);
            }
            ui.at(ui.id().with("texts"), view, |ui| {
                let list = Scroll::vertical().id("texts").height(view.height()).fade(0.0, 12.0);
                if std::mem::take(&mut self.reveal) {
                    let (top, now) = (self.selected as f32 * LINE, list.offset(ui).y);
                    if top < now {
                        list.scroll_to(ui, vec2(0.0, top));
                    } else if top + LINE > now + view.height() {
                        list.scroll_to(ui, vec2(0.0, top + LINE - view.height()));
                    }
                }
                list.show(ui, |ui| {
                    ui.spacing = 0.0;
                    let mut pointed = None;
                    for (i, c) in self.history.shown().into_iter().enumerate() {
                        let (does, hovered) = line(ui, c, i == self.selected);
                        act = act.take().or(does);
                        if hovered {
                            pointed = Some(i);
                        }
                    }
                    // Only when it moves: the arrow keys choose, too.
                    if ui.ctx.input.pointer_delta != Vec2::ZERO {
                        self.selected = pointed.unwrap_or(self.selected);
                    }
                });
            });
            let hint = if self.full { tr("No more texts can be pinned") } else { tr("Enter pastes, Space pins, Delete removes") };
            text_at(ui, EDGE, all.height() - 0.5 * FOOT, all.width() - 2.0 * EDGE, hint, BODY, faint);
        });
        match act {
            Some(Act::Take(id)) => {
                let Some(text) = self.history.all.iter().find(|c| c.id == id).map(|c| c.text.clone()) else { return Vec::new() };
                return vec![Want::Close(CLIPS), Want::Paste(text, self.target)];
            }
            Some(Act::Pin(id)) => {
                self.full = !self.history.pin(id);
                self.selected = self.history.shown().iter().position(|c| c.id == id).unwrap_or(0);
                self.reveal = true;
                ui.ctx.request_repaint();
            }
            Some(Act::Remove(id)) => {
                self.history.remove(id);
                self.selected = self.selected.min(self.history.all.len().saturating_sub(1));
                ui.ctx.request_repaint();
            }
            None => {}
        }
        Vec::new()
    }

    fn keys(&mut self, ui: &mut Ui) -> Option<Act> {
        let last = self.history.all.len().saturating_sub(1);
        let input = &mut ui.ctx.input;
        if input.take_key(Key::Escape) {
            close_window(CLIPS);
        }
        let before = self.selected;
        if input.take_key(Key::Down) {
            self.selected = (self.selected + 1).min(last);
        }
        if input.take_key(Key::Up) {
            self.selected = self.selected.saturating_sub(1);
        }
        self.reveal |= before != self.selected;
        let id = self.history.shown().get(self.selected)?.id;
        if input.take_key(Key::Enter) {
            return Some(Act::Take(id));
        }
        if input.take_key(Key::Space) {
            return Some(Act::Pin(id));
        }
        input.take_key(Key::Delete).then_some(Act::Remove(id))
    }
}

/// A text with its buttons. Returns what was clicked, and whether the pointer is on it.
fn line(ui: &mut Ui, c: &Clip, selected: bool) -> (Option<Act>, bool) {
    let r = ui.allocate_response(ui.id().with(c.id), vec2(ui.available_width(), LINE), Sense::Click);
    let at = rect(r.rect.min.x + 10.0, r.rect.min.y + 2.0, r.rect.width() - 20.0, LINE - 4.0);
    chosen(ui, at, r.hovered, selected);
    let (ink, faint, accent) = (ui.surface.text(), ui.surface.secondary(), ui.ctx.theme.accent);
    // Enough for two lines.
    let start: String = c.text.trim_start().chars().take(160).map(|c| if c == '\t' { ' ' } else { c }).collect();
    let l = ui.layout_text(&start, &BODY.max_lines(2), Some(at.width() - 20.0 - 64.0));
    ui.painter().text(vec2(at.min.x + 10.0, at.center().y - 0.5 * l.size.y), &l, ink);
    let mut act = r.clicked.then_some(Act::Take(c.id));
    let mut hovered = r.hovered;
    let title = if c.pinned { tr("Unpin") } else { tr("Pin") };
    let pin = if c.pinned { icons::PIN_OFF } else { icons::PIN };
    for (i, (icon, title, does)) in [(pin, title, Act::Pin(c.id)), (icons::CLOSE, tr("Remove"), Act::Remove(c.id))].into_iter().enumerate() {
        let place = rect(at.max.x - 64.0 + 30.0 * i as f32, at.center().y - 14.0, 28.0, 28.0);
        let b = ui.interact(ui.id().with((c.id, i)), place, Sense::Click).tooltip(ui, title);
        hovered |= b.hovered;
        if hovered || selected || b.hovered || (i == 0 && c.pinned) {
            chosen(ui, place, b.hovered, false);
            // A pinned one keeps its mark.
            let marked = i == 0 && c.pinned;
            ui.painter().icon(place.center(), 15.0, if marked && !b.hovered { icons::PIN } else { icon }, if marked { accent } else { faint });
        }
        ui.describe(|| alovira::access::AccessNode::new(b.id, alovira::access::Role::Button, b.rect, title));
        if b.clicked {
            act = Some(does);
        }
    }
    ui.describe(|| alovira::access::AccessNode::new(r.id, alovira::access::Role::Button, r.rect, start.as_str()).selected(selected));
    (act, hovered)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(texts: &[&str]) -> History {
        let mut h = History::default();
        texts.iter().for_each(|t| h.copied((*t).into()));
        h
    }

    fn texts(h: &History) -> Vec<&str> {
        h.shown().iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn the_newest_is_first_and_nothing_is_there_twice() {
        assert_eq!(texts(&with(&["a", "b", "a", "  \n", "c"])), ["c", "a", "b"]);
    }

    #[test]
    fn old_ones_go_and_pinned_ones_stay() {
        let mut h = with(&["first", "second"]);
        assert!(h.pin(h.all[1].id));
        (0..100).for_each(|i| h.copied(i.to_string()));
        assert_eq!(h.all.len(), MOST);
        assert_eq!(texts(&h)[..3], ["first", "99", "98"]);
        h.copied("first".into());
        assert_eq!(texts(&h)[..2], ["first", "99"], "it stays pinned when it is copied again");
        assert!(h.all[0].pinned);
    }

    #[test]
    fn there_is_a_limit_for_the_size() {
        let mut h = History::default();
        for i in 0..MOST {
            h.copied(format!("{i:02}{}", "x".repeat(LONGEST - 2)));
        }
        assert_eq!(h.all.len(), MOST_BYTES / LONGEST);
        h.copied("x".repeat(LONGEST + 1));
        assert_eq!(h.all.len(), MOST_BYTES / LONGEST, "too long for the list");
        let ids: Vec<u32> = h.all.iter().map(|c| c.id).collect();
        assert_eq!(ids.into_iter().filter(|id| h.pin(*id)).count(), MOST_BYTES / LONGEST / 2);
    }

    #[test]
    fn only_so_many_can_be_pinned() {
        let mut h = History::default();
        (0..MOST).for_each(|i| h.copied(i.to_string()));
        let ids: Vec<u32> = h.all.iter().map(|c| c.id).collect();
        assert_eq!(ids.iter().filter(|id| h.pin(**id)).count(), MOST_PINNED);
        assert!(h.pin(ids[0]), "one can be let go");
        assert!(h.pin(ids[MOST - 1]), "and then there is room");
    }

    #[test]
    fn an_emptied_clipboard_takes_its_text_with_it() {
        let mut h = with(&["a", "secret", ""]);
        assert_eq!(texts(&h), ["a"]);
        h.copied(String::new());
        assert_eq!(texts(&h), ["a"], "only the one that was there");
        h.copied("a".into());
        h.pin(h.all[0].id);
        h.copied(String::new());
        assert_eq!(texts(&h), ["a"], "a pinned one stays");
    }
}
