//! Dragging from one program to another. Only the window server knows which window is under the
//! pointer, so it carries what is dragged. That window learns the kind of it and says whether it
//! takes it; the data goes there when the button comes up, and never before. The rules are in
//! [`gfx::carry`].

use gfx::carry::{Carry, End};

use super::*;

/// Size of the letters on the label, and the space around them.
const TEXT: f32 = 13.0;
const PAD: i32 = 10;
/// How far its shadow reaches.
const AROUND: i32 = 14;

pub struct Carried {
    carry: Carry,
    /// The label next to the pointer, and how long that is.
    label: String,
    width: i32,
    /// Where it was painted.
    plate: Rect,
}

impl<H: Host> Wm<H> {
    /// Begins it, for the window that holds the pressed button.
    pub fn carry(&mut self, pid: u32, window: u32, kind: u32, data: String) -> Result<(), isize> {
        self.get_owned(window, pid)?;
        if self.only().is_some() || self.buttons & abi::button::LEFT == 0 || self.capture != Some(window) {
            return Err(-err::EACCES);
        }
        if self.carried.is_some() || self.drag.is_some() {
            return Err(-err::EBUSY);
        }
        self.dropped = None;
        self.carried = Some(Carried { carry: Carry::new(window, kind, data), label: String::new(), width: 0, plate: Rect::default() });
        log!(self.host, "wm: drag from {}", window);
        self.write_label();
        // The pointer may have left the window already.
        self.look_under_carried();
        Ok(())
    }

    /// `DRAG_TAKE`: what was dropped on a window, for somebody with room for `room` bytes. Without
    /// enough room it stays, and the answer is how much there is.
    pub fn take_dropped(&mut self, window: u32, pid: u32, room: usize) -> Result<Answer, isize> {
        self.get_owned(window, pid)?;
        let len = self.dropped.as_ref().filter(|d| d.0 == window).ok_or(-err::ENOENT)?.1.len();
        Ok(match self.dropped.take_if(|_| len <= room) {
            Some((_, data)) => Answer::Bytes(data.into_bytes()),
            None => Answer::Value(len as isize),
        })
    }

    /// A window says what it would do with it. Too late is no mistake: the pointer may have moved on.
    pub fn carry_answer(&mut self, window: u32, effect: u32) -> Result<(), isize> {
        if effect > abi::drag::TAKE {
            return Err(-err::EINVAL);
        }
        if self.carried.as_mut().is_some_and(|c| c.carry.say(window, effect)) {
            self.write_label();
            self.update_shape();
        }
        Ok(())
    }

    /// The pointer moved. Returns whether another window than the one it comes from is told; that
    /// one goes on as with any press.
    pub fn carry_to(&mut self, x: i32, y: i32) -> bool {
        if self.carried.is_none() || self.ends_for_question() {
            return false;
        }
        let under = self.window_at(x, y);
        self.carry_over(under);
        self.place_label();
        let Some(c) = &self.carried else { return false };
        if c.carry.is_inside() {
            return false;
        }
        self.tell_carried(ev::DRAG_OVER);
        true
    }

    /// A window may have opened or closed under a pointer that rests.
    pub fn look_under_carried(&mut self) {
        if self.carried.is_some() && !self.ends_for_question() {
            let under = self.window_at(self.cx, self.cy);
            if self.carry_over(under) {
                self.tell_carried(ev::DRAG_OVER);
            }
        }
    }

    /// Something else changed, such as the keys that are held.
    pub fn carry_again(&mut self) {
        self.tell_carried(ev::DRAG_OVER);
    }

    /// Tells the windows that it leaves. Returns whether it is over another one now.
    pub(crate) fn carry_over(&mut self, under: Option<u32>) -> bool {
        let Some(c) = self.carried.as_mut() else { return false };
        let (from, was_inside) = (c.carry.from, c.carry.is_inside());
        let had = c.carry.effect();
        let before = c.carry.over();
        let left = c.carry.go(under);
        let (inside, over) = (c.carry.is_inside(), c.carry.over());
        if let Some(left) = left {
            self.send(left, Event { kind: ev::DRAG_LEAVE, ..Default::default() });
        }
        if was_inside && !inside {
            self.send(from, Event { kind: ev::MOUSE_LEAVE, ..Default::default() });
            self.hover_win = None;
        }
        if had != abi::drag::NOTHING && before != over {
            self.write_label();
        }
        over != before
    }

    /// An event for the window under the pointer, if that is another one.
    pub(crate) fn tell_carried(&self, kind: u16) {
        let Some(c) = &self.carried else { return };
        if let Some(id) = c.carry.over() {
            self.send(id, self.carry_event(id, kind, c.carry.kind));
        }
    }

    pub(crate) fn carry_event(&self, id: u32, kind: u16, code: u32) -> Event {
        let c = self.get(id).map(|w| w.client()).unwrap_or_default();
        Event { kind, code, x: self.cx - c.x, y: self.cy - c.y, mods: self.host.modifiers(), ..Default::default() }
    }

    /// The button came up. Returns whether that is all: over the window that it comes from it is
    /// an ordinary release.
    pub fn let_go(&mut self) -> bool {
        if self.ends_for_question() {
            return true;
        }
        let Some(Carried { carry, plate, .. }) = self.carried.take() else { return false };
        self.add_damage(plate);
        let (from, kind) = (carry.from, carry.kind);
        let end = |effect| Event { kind: ev::DRAG_END, code: effect, ..Default::default() };
        match carry.let_go(self.window_at(self.cx, self.cy)) {
            End::Inside => return false,
            End::Nothing(over) => {
                if let Some(over) = over {
                    self.send(over, Event { kind: ev::DRAG_LEAVE, ..Default::default() });
                }
                self.send(from, end(abi::drag::NOTHING));
            }
            End::Drop { window, effect, data } => {
                log!(self.host, "wm: dropped {} bytes on {}", data.len(), window);
                self.dropped = Some((window, data));
                self.send(from, end(effect.unwrap_or(abi::drag::TAKE)));
                // Who took it is worked with next.
                let flags = self.get(window).map_or(0, |w| w.flags);
                if effect.is_some() && flags & win::NO_FOCUS == 0 {
                    if flags & win::DESKTOP == 0 {
                        self.raise(window);
                    }
                    self.set_focus(Some(window));
                }
                self.send(window, self.carry_event(window, ev::DROP, kind));
                self.hover_win = Some(window);
            }
        }
        self.capture = None;
        true
    }

    /// Nothing is carried to the lock screen or to a question of the system, whenever that came up.
    pub(crate) fn ends_for_question(&mut self) -> bool {
        let ends = self.carried.is_some() && self.only().is_some();
        if ends {
            self.end_carry();
        }
        ends
    }

    /// Ends it without a drop.
    pub fn end_carry(&mut self) {
        let Some(c) = self.carried.take() else { return };
        self.add_damage(c.plate);
        if let Some(over) = c.carry.over() {
            self.send(over, Event { kind: ev::DRAG_LEAVE, ..Default::default() });
        }
        self.send(c.carry.from, Event { kind: ev::DRAG_END, code: abi::drag::NOTHING, ..Default::default() });
        self.capture = None;
        log!(self.host, "wm: drag ended");
    }

    /// A window is gone.
    pub fn carry_lost(&mut self, id: u32) {
        if self.dropped.as_ref().is_some_and(|d| d.0 == id) {
            self.dropped = None;
        }
        if self.carried.as_ref().is_some_and(|c| c.carry.from == id) {
            self.end_carry();
        } else {
            self.look_under_carried();
        }
    }

    /// The shape of the pointer over another window: whether that takes it.
    pub fn carried_shape(&self) -> Option<u32> {
        let c = self.carried.as_ref().filter(|c| !c.carry.is_inside())?;
        Some(if c.carry.effect() == abi::drag::NOTHING { abi::cursor::NOT_ALLOWED } else { abi::cursor::ARROW })
    }

    pub(crate) fn write_label(&mut self) {
        let thai = self.lang == 1;
        let Some(c) = self.carried.as_mut() else { return };
        c.label = c.carry.label(thai);
        c.width = self.fonts.measure(&c.label, TEXT, text::Style::Regular);
        self.place_label();
    }

    /// Below the pointer, or on its other side where the screen ends.
    pub(crate) fn place_label(&mut self) {
        let (cx, cy) = (self.cx, self.cy);
        let times = self.pointer_scale();
        let screen = self.places[screens::at(&self.places, cx, cy)];
        let height = self.fonts.line_metrics(TEXT).2 + PAD;
        let Some(c) = self.carried.as_mut() else { return };
        let (w, h) = (c.width + 2 * PAD, height);
        let x = if cx + 16 * times + w > screen.right() { cx - 8 - w } else { cx + 16 * times };
        let y = if cy + 20 * times + h > screen.bottom() { cy - 8 - h } else { cy + 20 * times };
        // Text of nothing but spaces has no label.
        let new = if c.label.is_empty() { Rect::default() } else { Rect::new(x - AROUND, y - AROUND, w + 2 * AROUND, h + 2 * AROUND) };
        let old = core::mem::replace(&mut c.plate, new);
        if old != new {
            self.add_damage(old);
        }
        self.add_damage(new);
    }

    /// Draws the label on the screen that begins at `at`.
    pub fn draw_carried(&mut self, c: &mut gfx::Canvas, at: (i32, i32)) {
        let Some(carried) = self.carried.as_ref().filter(|k| !k.plate.is_empty()) else { return };
        let r = carried.plate.offset(-at.0, -at.1);
        let r = Rect::new(r.x + AROUND, r.y + AROUND, r.w - 2 * AROUND, r.h - 2 * AROUND);
        let (plate, ink) = if self.dark { (color::rgb(44, 44, 48), color::rgb(240, 240, 244)) } else { (color::rgb(250, 250, 252), color::rgb(28, 28, 32)) };
        c.shadow(r, 8, 10, 3, color::alpha(color::BLACK, 70));
        c.round_rect(r, 8, plate);
        c.round_rect_outline(r, 8, color::alpha(self.accent, 200));
        self.fonts.draw(c, r.x + PAD, r.y + PAD / 2, &carried.label, TEXT, text::Style::Regular, ink);
    }
}
