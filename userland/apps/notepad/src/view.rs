//! Shows a [`Buffer`] and lets the user write in it. Only the lines that can be seen are laid out,
//! so a file of any length scrolls and takes letters as quickly as a short one.
//!
//! What scrolls away is counted in lines and not in points: how high a wrapped line is would only
//! be known by laying out all of them.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use alovira::access::{AccessNode, Role};
use alovira::drag::{self, Effect};
use alovira::paint::Painter;
use alovira::prelude::*;
use alovira::text::TextLayout;
use alovira::{Key, Response};

use crate::buffer::{Buffer, Pos, Step, pos};
use crate::spell::Spell;
use crate::words::{self, Dictionary};

/// Bytes of a line that are laid out at once. Longer lines come in pieces, which always wrap.
const PIECE: usize = 2048;
/// Shows where a line may wrap, and takes no room.
const GAP: char = '\u{200b}';
/// Seconds that the caret is seen, and until it is seen again.
const BLINK: (f64, f64) = (0.56, 1.06);
/// Font size at first.
pub const SIZE: f32 = 14.0;
/// Room for the scroll bar.
const BAR: f32 = 14.0;

/// A piece of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Part {
    line: usize,
    piece: usize,
}

fn pieces(line: &str) -> usize {
    if line.len() <= 2 * PIECE { 1 } else { line.len().div_ceil(PIECE) }
}

/// Where a piece begins.
fn cut(line: &str, piece: usize) -> usize {
    if piece == 0 {
        return 0;
    }
    if piece >= pieces(line) {
        return line.len();
    }
    let mut at = piece * PIECE;
    while !line.is_char_boundary(at) {
        at -= 1;
    }
    let whole = words::before(line, words::after(line, at));
    if at - whole < 64 { whole } else { at }
}

fn part_of(line: &str, p: Pos) -> Part {
    let mut piece = if pieces(line) == 1 { 0 } else { (p.at / PIECE).min(pieces(line) - 1) };
    // A cut may lie a little before its usual place.
    if piece + 1 < pieces(line) && cut(line, piece + 1) <= p.at {
        piece += 1;
    }
    Part { line: p.line, piece }
}

/// A piece of a line that is ready to be drawn.
struct Laid {
    layout: Arc<TextLayout>,
    gaps: Gaps,
}

/// The way between bytes of a line and those of a layout.
struct Gaps {
    /// Where the piece begins in its line.
    start: usize,
    /// Bytes in the piece that have a [`GAP`] before them.
    at: Rc<[usize]>,
}

impl Laid {
    fn shown(&self, at: usize) -> usize {
        self.gaps.shown(at)
    }

    fn real(&self, shown: usize) -> usize {
        self.gaps.real(shown)
    }

    fn height(&self) -> f32 {
        self.layout.size.y.max(1.0)
    }
}

impl Gaps {
    /// Byte in the layout for one in the line.
    fn shown(&self, at: usize) -> usize {
        let at = at.saturating_sub(self.start);
        at + GAP.len_utf8() * self.at.partition_point(|g| *g <= at)
    }

    /// Byte in the line for one in the layout.
    fn real(&self, shown: usize) -> usize {
        let before = self.at.iter().enumerate().take_while(|(i, g)| **g + i * GAP.len_utf8() < shown).count();
        // Right in front of a gap is the same place as right behind it.
        self.start + (shown - (GAP.len_utf8() * before).min(shown)).max(before.checked_sub(1).map_or(0, |i| self.at[i]))
    }
}

/// Draws dots below the letters between two bytes of a layout.
fn dots(painter: &mut Painter<'_>, layout: &TextLayout, (from, to): (usize, usize), at: Vec2, size: f32, color: Color) {
    let wide = (0.13 * size).max(1.6);
    for r in layout.selection(from, to) {
        // They hang from the line that the letters stand on.
        let row = layout.lines.iter().find(|l| l.rect.min.y == r.min.y);
        let Some(base) = row.and_then(|l| layout.glyphs[l.glyphs.clone()].first()).map(|g| g.position.y) else { continue };
        let y = at.y + (base + 0.14 * size).min(r.max.y - wide);
        let n = (r.width() / (1.9 * wide)).floor().max(1.0);
        let step = r.width() / n;
        for i in 0..n as usize {
            painter.fill(rect(at.x + r.min.x + step * (i as f32 + 0.5) - 0.5 * wide, y, wide, wide), Corners::Capsule, color);
        }
    }
}

/// What the pointer selects while it is held.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Holds {
    #[default]
    Letters,
    /// Whole words, beginning with this one.
    Words(Pos, Pos),
    Lines(usize),
    Bar(f32),
    /// The selected text, which was pressed, and whether it is dragged already.
    Text(bool),
}

/// How a text is shown, and what is seen of it.
pub struct View {
    pub size: f32,
    pub wrap: bool,
    pub numbers: bool,
    pub mono: bool,
    pub read_only: bool,
    /// Finds the words to mark as wrong.
    pub spell: Option<Spell>,
    top: Part,
    /// How much of the first part is above the area.
    off: f32,
    /// How far it is scrolled to the side.
    side: f32,
    /// Points that are still to be scrolled.
    way: f32,
    /// Where the caret wants to go in lines above and below.
    column: Option<f32>,
    reveal: bool,
    focus: bool,
    /// Takes what is pasted next, also without the focus.
    pub wants_paste: bool,
    active: f64,
    holds: Holds,
    /// Where the text that is dragged would go.
    drop: Option<Pos>,
    /// When and where a double click was.
    double: Option<(f64, Vec2)>,
    gaps: HashMap<Id, Rc<[usize]>>,
    /// The widest line so far, and for which text.
    widest: (f32, u64),
    /// How many parts there are, and for which text.
    parts: (usize, u64),
    /// All of it can be seen at once.
    fits: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            size: SIZE,
            wrap: true,
            numbers: false,
            mono: false,
            read_only: false,
            spell: None,
            top: Part::default(),
            off: 0.0,
            side: 0.0,
            way: 0.0,
            column: None,
            reveal: false,
            focus: false,
            wants_paste: false,
            active: 0.0,
            holds: Holds::Letters,
            drop: None,
            double: None,
            gaps: HashMap::new(),
            widest: (0.0, 0),
            parts: (1, u64::MAX),
            fits: true,
        }
    }
}

impl View {
    /// Shows where the caret is.
    pub fn show_caret(&mut self) {
        self.reveal = true;
    }

    /// Gives it the keyboard.
    pub fn take_focus(&mut self) {
        self.focus = true;
    }

    /// Back to the start, for another text.
    pub fn rewind(&mut self) {
        (self.top, self.off, self.side, self.way) = (Part::default(), 0.0, 0.0, 0.0);
        (self.column, self.parts.1, self.widest) = (None, u64::MAX, (0.0, 0));
    }

    fn style(&self) -> TextStyle {
        let style = TextStyle::new(self.size);
        if self.mono { style.monospace() } else { style }
    }

    fn lay(&mut self, ui: &mut Ui, b: &Buffer, p: Part, width: f32) -> Laid {
        let line = b.line(p.line);
        let (start, end) = (cut(line, p.piece), cut(line, p.piece + 1));
        let text = &line[start..end];
        let wraps = self.wrap || pieces(line) > 1;
        let gaps = if wraps && text.contains(words::is_thai) {
            if self.gaps.len() > 4000 {
                self.gaps.clear();
            }
            self.gaps.entry(Id::new(text)).or_insert_with(|| words::breaks(text, Dictionary::system()).into()).clone()
        } else {
            Rc::default()
        };
        let mut shown = String::with_capacity(text.len() + GAP.len_utf8() * gaps.len());
        let mut from = 0;
        for g in &*gaps {
            shown.push_str(&text[from..*g]);
            shown.push(GAP);
            from = *g;
        }
        shown.push_str(&text[from..]);
        let layout = ui.layout_text(&shown, &self.style(), wraps.then_some(width));
        if layout.size.x > self.widest.0 {
            self.widest.0 = layout.size.x;
        }
        Laid { layout, gaps: Gaps { start, at: gaps } }
    }

    fn next(b: &Buffer, p: Part) -> Option<Part> {
        if p.piece + 1 < pieces(b.line(p.line)) {
            Some(Part { piece: p.piece + 1, ..p })
        } else {
            (p.line + 1 < b.lines().len()).then_some(Part { line: p.line + 1, piece: 0 })
        }
    }

    fn previous(b: &Buffer, p: Part) -> Option<Part> {
        match p.piece.checked_sub(1) {
            Some(piece) => Some(Part { piece, ..p }),
            None => p.line.checked_sub(1).map(|line| Part { line, piece: pieces(b.line(line)) - 1 }),
        }
    }

    /// Scrolls by some points, and stops at both ends.
    fn scroll(&mut self, ui: &mut Ui, b: &Buffer, by: f32, inner: Rect) {
        let width = inner.width();
        self.off += by;
        while self.off < 0.0 {
            let Some(p) = Self::previous(b, self.top) else {
                (self.off, self.way) = (0.0, 0.0);
                break;
            };
            self.top = p;
            self.off += self.lay(ui, b, p, width).height();
        }
        loop {
            let height = self.lay(ui, b, self.top, width).height();
            match Self::next(b, self.top) {
                Some(p) if self.off >= height => (self.top, self.off) = (p, self.off - height),
                _ => break,
            }
        }
        // Nothing but the text itself is below its end.
        let (mut below, mut p) = (-self.off, Some(self.top));
        while let Some(this) = p.filter(|_| below < inner.height()) {
            below += self.lay(ui, b, this, width).height();
            p = Self::next(b, this);
        }
        if p.is_none() && below < inner.height() {
            let mut back = inner.height() - below;
            self.way = 0.0;
            while back > self.off {
                let Some(p) = Self::previous(b, self.top) else {
                    back = self.off;
                    break;
                };
                back -= self.off;
                self.top = p;
                self.off = self.lay(ui, b, p, width).height();
            }
            self.off -= back;
        }
    }

    /// Brings the caret into view, in the middle when it is far away.
    fn seek(&mut self, ui: &mut Ui, b: &Buffer, inner: Rect) {
        let (width, height) = (inner.width(), inner.height());
        let there = part_of(b.line(b.caret.line), b.caret);
        let laid = self.lay(ui, b, there, width);
        let caret = laid.layout.caret(laid.shown(b.caret.at));
        // How far it is below the top, or nothing when that is more than can be seen.
        let mut down = (there >= self.top).then_some(caret.min.y - self.off);
        let mut p = self.top;
        while let Some(y) = down.filter(|_| p < there) {
            down = Some(y + self.lay(ui, b, p, width).height()).filter(|y| *y < 2.0 * height);
            p = Self::next(b, p).unwrap_or(there);
        }
        let line = caret.height();
        match down {
            Some(y) if y < 0.0 => self.scroll(ui, b, y, inner),
            Some(y) if y + line > height => self.scroll(ui, b, y + line - height, inner),
            Some(_) => {}
            None => {
                // Up a little it only comes to the edge.
                let near = there < self.top && self.top.line - there.line < 4;
                (self.top, self.off) = (there, caret.min.y);
                self.scroll(ui, b, if near { 0.0 } else { -0.4 * height }, inner);
            }
        }
        if !self.wrap {
            let (x, room) = (caret.min.x, 0.1 * width);
            if x < self.side {
                self.side = (x - room).max(0.0);
            } else if x > self.side + width - 4.0 {
                self.side = x - width + room;
            }
        }
    }

    /// The place in the text under a point.
    fn at(&mut self, ui: &mut Ui, b: &Buffer, point: Vec2, inner: Rect) -> Pos {
        let (mut p, mut y) = (self.top, inner.min.y - self.off);
        loop {
            let laid = self.lay(ui, b, p, inner.width());
            let next = Self::next(b, p);
            if point.y < y + laid.height() || next.is_none() {
                let x = point.x - inner.min.x + self.side;
                return pos(p.line, laid.real(laid.layout.index_at(vec2(x, point.y - y))));
            }
            y += laid.height();
            p = next.unwrap_or(p);
        }
    }

    /// Moves the caret by rows as they are seen.
    fn move_rows(&mut self, ui: &mut Ui, b: &mut Buffer, by: i32, extend: bool, width: f32) {
        let mut p = part_of(b.line(b.caret.line), b.caret);
        let mut laid = self.lay(ui, b, p, width);
        let caret = laid.shown(b.caret.at);
        let mut row = laid.layout.line_of(caret);
        let x = *self.column.get_or_insert(laid.layout.caret(caret).min.x);
        for _ in 0..by.abs() {
            let more = if by > 0 { row + 1 < laid.layout.lines.len() } else { row > 0 };
            if more {
                row = if by > 0 { row + 1 } else { row - 1 };
                continue;
            }
            let Some(next) = (if by > 0 { Self::next(b, p) } else { Self::previous(b, p) }) else {
                let end = if by > 0 { b.end() } else { Pos::default() };
                b.go(end, extend);
                return;
            };
            p = next;
            laid = self.lay(ui, b, p, width);
            row = if by > 0 { 0 } else { laid.layout.lines.len() - 1 };
        }
        let mut shown = laid.layout.index_in_line(row, x);
        if laid.layout.line_of(shown) > row {
            // The end of a wrapped row is the start of the next one.
            shown = words::before(laid.layout.text(), shown);
        }
        b.go(pos(p.line, laid.real(shown)), extend);
    }

    /// Writes a tab, or moves the selected lines.
    pub fn tab(&mut self, b: &mut Buffer, back: bool) {
        if self.read_only {
            return;
        }
        let (from, to) = b.selection();
        if back || from.line != to.line {
            b.indent(back)
        } else {
            b.insert("\t")
        }
        self.reveal = true;
    }

    /// What the keyboard does. Returns whether it did something.
    fn keys(&mut self, ui: &mut Ui, b: &mut Buffer, inner: Rect) -> bool {
        let (m, now, words) = (ui.ctx.input.modifiers, (ui.ctx.time() * 1000.0) as u64, Dictionary::system);
        let step = if m.ctrl || m.alt { Step::Word } else { Step::Letter };
        let edits = !self.read_only;
        let page = ((inner.height() / (self.size * 1.3)) as i32 - 2).max(1);
        let mut any = false;
        let mut left = Vec::new();
        for key in ui.ctx.input.take_keys() {
            any = true;
            let column = self.column.take();
            let (from, to) = b.selection();
            match key {
                Key::Left if !m.shift && b.has_selection() => b.go(from, false),
                Key::Right if !m.shift && b.has_selection() => b.go(to, false),
                Key::Left => b.go(b.before(b.caret, step, words()), m.shift),
                Key::Right => b.go(b.after(b.caret, step, words()), m.shift),
                Key::Home if m.ctrl => b.go(Pos::default(), m.shift),
                Key::End if m.ctrl => b.go(b.end(), m.shift),
                Key::Home => b.go(b.before(b.caret, Step::Line, words()), m.shift),
                Key::End => b.go(b.after(b.caret, Step::Line, words()), m.shift),
                Key::Up | Key::Down if m.ctrl => {
                    self.way += if key == Key::Up { -3.0 } else { 3.0 } * self.size;
                    continue;
                }
                Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                    self.column = column;
                    let by = match key {
                        Key::Up => -1,
                        Key::Down => 1,
                        Key::PageUp => -page,
                        _ => page,
                    };
                    self.move_rows(ui, b, by, m.shift, inner.width());
                }
                Key::Backspace if edits => b.delete(false, step, words(), now),
                Key::Delete if edits => b.delete(true, step, words(), now),
                Key::Enter if edits => b.typed("\n", now),
                Key::Char(c) if m.command && !m.alt => match c {
                    'a' => {
                        b.select_all();
                        continue;
                    }
                    'z' if edits && m.shift => _ = b.redo(),
                    'z' if edits => _ = b.undo(),
                    'y' if edits => _ = b.redo(),
                    'c' => {
                        self.copy(ui, b);
                        continue;
                    }
                    'x' if edits => self.cut(ui, b),
                    _ => left.push(key),
                },
                // What they write comes as text.
                Key::Char(_) | Key::Space => {}
                _ => left.push(key),
            }
            self.reveal = true;
        }
        for key in left {
            ui.ctx.input.apply(&alovira::input::Event::Key(key), ui.ctx.time());
        }
        let typed: String = std::mem::take(&mut ui.ctx.input.text).chars().filter(|c| !c.is_control()).collect();
        if !typed.is_empty() && edits {
            b.typed(&typed, now);
            (self.reveal, self.column, any) = (true, None, true);
        }
        any
    }

    /// Puts what is selected on the clipboard.
    pub fn copy(&self, ui: &mut Ui, b: &Buffer) {
        if b.has_selection() {
            ui.ctx.copy_text(b.selected());
        }
    }

    pub fn cut(&mut self, ui: &mut Ui, b: &mut Buffer) {
        if b.has_selection() && !self.read_only {
            self.copy(ui, b);
            b.insert("");
            self.reveal = true;
        }
    }

    /// Puts the caret where the pointer is, or selects up to there.
    fn point(&mut self, ui: &mut Ui, b: &mut Buffer, r: &Response, area: Rect, inner: Rect) {
        let point = r.pointer.unwrap_or(inner.min);
        let at = self.at(ui, b, point, inner);
        let now = ui.ctx.time();
        if r.pressed {
            let third = self.double.take().is_some_and(|(t, p)| now - t < alovira::input::Input::DOUBLE_CLICK_TIME && p.distance(point) < 6.0);
            self.holds = match () {
                () if third || point.x < inner.min.x - 6.0 => Holds::Lines(at.line),
                () if r.double_clicked => {
                    self.double = Some((now, point));
                    b.select_word(at, Dictionary::system());
                    let (from, to) = b.selection();
                    Holds::Words(from, to)
                }
                () if !ui.ctx.input.modifiers.shift && b.selection().0 <= at && at < b.selection().1 => Holds::Text(false),
                () => Holds::Letters,
            };
            (self.active, self.column) = (now, None);
        } else if let Holds::Text(is_dragged) = &mut self.holds {
            if !*is_dragged && point.distance(ui.ctx.input.press_origin) > 6.0 {
                *is_dragged = true;
                ui.ctx.start_drag(r.id, drag::Text(b.selected()));
            }
            return;
        } else if point.y < area.min.y || point.y > area.max.y {
            // Going on past the edge keeps scrolling.
            let far = if point.y < area.min.y { point.y - area.min.y } else { point.y - area.max.y };
            self.way = 0.0;
            self.scroll(ui, b, (0.3 * far).clamp(-60.0, 60.0), inner);
            ui.ctx.request_repaint();
        } else if r.delta == Vec2::ZERO {
            return;
        }
        match self.holds {
            Holds::Letters => b.go(at, !r.pressed || ui.ctx.input.modifiers.shift),
            Holds::Lines(first) => {
                let (from, to) = (b.line_range(first.min(at.line)).0, b.line_range(first.max(at.line)).1);
                if at.line < first { b.select(to, from) } else { b.select(from, to) }
            }
            Holds::Words(from, to) if !r.pressed => {
                b.select_word(at, Dictionary::system());
                let (a, z) = b.selection();
                if a < from { b.select(to, a) } else { b.select(from, z.max(to)) }
            }
            _ => {}
        }
    }

    /// Takes text that is dragged here. What is from this text moves, unless Ctrl is held.
    fn receive(&mut self, ui: &mut Ui, b: &mut Buffer, r: &Response, area: Rect, inner: Rect) {
        self.drop = None;
        let Some(p) = ui.ctx.input.pointer.filter(|_| r.hovered && !self.read_only && ui.ctx.is_dragged_over::<drag::Text>(area)) else { return };
        let at = self.at(ui, b, p, inner);
        let moves = ui.ctx.drag_source() == Some(r.id) && !ui.ctx.input.modifiers.ctrl;
        match drag::take(ui.ctx, area, if moves { Effect::Move } else { Effect::Copy }) {
            Some(drag::Text(_)) if moves => b.move_selected(at),
            Some(drag::Text(text)) => b.insert_at(at, &text.replace("\r\n", "\n").replace('\r', "\n")),
            None => {
                self.drop = Some(at);
                // Text that is not seen comes nearer at the edges.
                let edge = 0.5 * self.size + 8.0;
                let by = if p.y < area.min.y + edge {
                    -4.0
                } else if p.y > area.max.y - edge {
                    4.0
                } else {
                    return;
                };
                self.scroll(ui, b, by, inner);
                ui.ctx.request_repaint();
                return;
            }
        }
        ui.ctx.set_focus(Some(r.id));
        self.active = ui.ctx.time();
        ui.ctx.request_repaint();
    }

    /// Shows the text in all the room that is left. `found` are places to mark, in order. The
    /// response has changed when the text did.
    pub fn show(&mut self, ui: &mut Ui, name: &str, b: &mut Buffer, found: &[(Pos, Pos)]) -> Response {
        let area = ui.available();
        let id = ui.name(("text", name));
        let version = b.version();
        let mut r = ui.interact(id, area, Sense::Drag);
        ui.focusable(&r);
        ui.advance_to(area.max, area.max);
        if self.widest.1 != version {
            self.widest = (if self.widest.1 == 0 { 0.0 } else { self.widest.0 }, version);
        }
        // Another text may be shorter.
        self.top.line = self.top.line.min(b.lines().len() - 1);
        self.top.piece = self.top.piece.min(pieces(b.line(self.top.line)) - 1);

        let small = TextStyle { size: (0.86 * self.size).max(9.0), ..TextStyle::new(1.0) }.monospace();
        let gutter = if self.numbers {
            let widest = "0".repeat(b.lines().len().to_string().len().max(2));
            ui.layout_text(&widest, &small, None).size.x + 30.0
        } else {
            14.0
        };
        let inner = area.inset(Insets { left: gutter, top: 8.0, right: BAR, bottom: 8.0 });
        let width = inner.width().max(20.0);
        let inner = Rect::from_min_size(inner.min, vec2(width, inner.height().max(10.0)));

        if r.pressed || r.secondary_clicked || std::mem::take(&mut self.focus) {
            ui.ctx.set_focus(Some(id));
            r.focused = true;
        }
        self.wheel(ui, id, area);
        self.bar(ui, id, b, area, inner);
        let on_bar = matches!(self.holds, Holds::Bar(_));
        if r.hovered && !on_bar {
            ui.ctx.set_cursor(if r.pointer.is_some_and(|p| p.x < inner.min.x - 6.0) { Cursor::Arrow } else { Cursor::Text });
        }
        if r.secondary_clicked {
            // The menu is for what is selected, or for the place that was clicked.
            let at = self.at(ui, b, r.pointer.unwrap_or(inner.min), inner);
            let (from, to) = b.selection();
            if at < from || at > to || from == to {
                b.go(at, false);
            }
        }
        if r.held && !on_bar {
            self.point(ui, b, &r, area, inner);
        }
        if let Holds::Text(is_dragged) = self.holds
            && !r.held
        {
            if r.released && !is_dragged {
                // It was only a click.
                let at = self.at(ui, b, r.pointer.unwrap_or(inner.min), inner);
                b.go(at, false);
            }
            self.holds = Holds::Letters;
        }
        self.receive(ui, b, &r, area, inner);
        if r.focused && self.keys(ui, b, inner) {
            self.active = ui.ctx.time();
        }
        if (r.focused || self.wants_paste)
            && let Some(text) = ui.ctx.input.paste.take()
        {
            self.wants_paste = false;
            if !self.read_only && !text.is_empty() {
                b.insert(&text.replace("\r\n", "\n").replace('\r', "\n"));
                self.reveal = true;
            }
        }
        if std::mem::take(&mut self.reveal) {
            self.way = 0.0;
            self.seek(ui, b, inner);
            self.active = ui.ctx.time();
        }
        self.glide(ui, b, inner);
        self.draw(ui, id, b, found, r.focused, (area, inner, &small));
        ui.describe(|| {
            let line = b.line(b.caret.line);
            AccessNode::new(id, Role::MultilineTextInput, area, name).value(if line.len() < 4000 { line } else { "" })
        });
        r.changed = b.version() != version;
        r
    }

    fn wheel(&mut self, ui: &mut Ui, id: Id, area: Rect) {
        let sideways = !self.wrap || ui.ctx.input.modifiers.shift;
        let d = ui.ctx.wheel(id, area.intersect(ui.clip()), sideways, true);
        if d == Vec2::ZERO {
            return;
        }
        if ui.ctx.input.modifiers.command {
            self.zoom(if d.y > 0.0 { 1.0 } else { -1.0 });
        } else if ui.ctx.input.modifiers.shift && d.x == 0.0 {
            self.side -= d.y;
        } else {
            self.way -= d.y;
            self.side -= d.x;
        }
        ui.ctx.request_repaint();
    }

    /// Makes the letters larger or smaller.
    pub fn zoom(&mut self, by: f32) {
        self.size = (self.size + by).clamp(8.0, 48.0);
        self.widest.0 = 0.0;
    }

    /// Goes a part of the way that is left, so that the eye can follow.
    fn glide(&mut self, ui: &mut Ui, b: &Buffer, inner: Rect) {
        if self.way != 0.0 {
            let part = if ui.ctx.theme.reduce_motion || self.way.abs() < 1.0 { 1.0 } else { 1.0 - (-18.0 * ui.ctx.dt()).exp() };
            let by = self.way * part;
            self.way -= by;
            self.scroll(ui, b, by, inner);
            if self.way != 0.0 {
                ui.ctx.request_repaint();
            }
        } else {
            // The window may have become higher, or the text shorter.
            self.scroll(ui, b, 0.0, inner);
        }
        let most = if self.wrap { 0.0 } else { (self.widest.0 + 40.0 - inner.width()).max(0.0) };
        self.side = self.side.clamp(0.0, most);
    }

    /// The bar at the right. It stands for lines, not for points.
    fn bar(&mut self, ui: &mut Ui, id: Id, b: &Buffer, area: Rect, inner: Rect) {
        if self.parts.1 != b.version() {
            self.parts = (b.lines().iter().map(|l| pieces(l)).sum(), b.version());
        }
        let all = self.parts.0;
        let seen = (inner.height() / (1.3 * self.size)).max(1.0);
        if self.fits {
            if matches!(self.holds, Holds::Bar(_)) {
                self.holds = Holds::Letters;
            }
            return;
        }
        // Lines before the first one that is seen. Those that are long count by their pieces.
        let before = if all == b.lines().len() { self.top.line } else { b.lines()[..self.top.line].iter().map(|l| pieces(l)).sum::<usize>() + self.top.piece };
        let track = area.height() - 12.0;
        let length = (track * seen / (all as f32 + seen)).clamp(28.0_f32.min(track), track);
        let last = (all as f32 - 1.0).max(1.0);
        let place = area.min.y + 6.0 + (track - length) * (before as f32 / last).min(1.0);
        let thumb = rect(area.max.x - 10.0, place, 7.0, length);
        let r = ui.interact(id.with("bar"), rect(area.max.x - BAR, area.min.y, BAR, area.height()), Sense::Drag);
        if r.pressed {
            let y = r.pointer.map_or(place, |p| p.y);
            self.holds = Holds::Bar(if (place..place + length).contains(&y) { y - place } else { 0.5 * length });
        } else if !r.held && matches!(self.holds, Holds::Bar(_)) {
            self.holds = Holds::Letters;
        }
        if let (Holds::Bar(grab), Some(p)) = (self.holds, r.pointer.filter(|_| r.held && (r.pressed || r.delta.y != 0.0))) {
            let t = ((p.y - grab - area.min.y - 6.0) / (track - length).max(1.0)).clamp(0.0, 1.0);
            let mut left = (t * last).round() as usize;
            let mut to = Part { line: b.lines().len() - 1, piece: 0 };
            for (line, l) in b.lines().iter().enumerate() {
                if left < pieces(l) {
                    to = Part { line, piece: left };
                    break;
                }
                left -= pieces(l);
            }
            (self.top, self.off, self.way) = (to, 0.0, 0.0);
            ui.ctx.request_repaint();
        }
        let on = ui.ctx.animate(id.with("bar on"), if r.hovered || r.held { 1.0 } else { 0.5 }, Motion::SMOOTH);
        let ink = Color::BLACK.alpha(0.38).lerp(Color::WHITE.alpha(0.45), ui.surface.darkness);
        ui.painter().fill(thumb, Corners::Capsule, ink.fade(on.clamp(0.0, 1.0)));
    }

    fn draw(&mut self, ui: &mut Ui, id: Id, b: &Buffer, found: &[(Pos, Pos)], focused: bool, (area, inner, small): (Rect, Rect, &TextStyle)) {
        let (accent, ink, faint, quiet) = (ui.ctx.theme.accent, ui.surface.text(), ui.surface.tertiary(), ui.surface.fill());
        let (marked, wrong) = (ui.ctx.theme.warning.alpha(0.38), ui.ctx.theme.danger);
        let now = (ui.ctx.time() * 1000.0) as u64;
        let (from, to) = b.selection();
        let text = rect(inner.min.x - 3.0, area.min.y, area.max.x - inner.min.x + 3.0 - BAR, area.height()).intersect(ui.clip());
        let origin = vec2(inner.min.x - self.side, inner.min.y - self.off);
        let (mut p, mut y) = (Some(self.top), origin.y);
        let mut caret = None;
        while let Some(this) = p.filter(|_| y < area.max.y) {
            let laid = self.lay(ui, b, this, inner.width());
            let line = b.line(this.line);
            let (start, end) = (laid.gaps.start, cut(line, this.piece + 1));
            let at = vec2(origin.x, y);
            let is_last = end == line.len();
            // Which bytes of this part lie between two places, and whether that goes on.
            let within = |from: Pos, to: Pos| {
                let a = if from.line < this.line { start } else { from.at.max(start) };
                let z = if to.line > this.line { end } else { to.at.min(end) };
                (from.line <= this.line && to.line >= this.line && a <= z).then_some((a, z, to.line > this.line && is_last))
            };
            if from == to && focused && !self.read_only && b.caret.line == this.line {
                ui.painter().fill(rect(area.min.x, y, area.width(), laid.height()), Corners::Sharp, quiet.fade(0.45));
            }
            let first = found.partition_point(|f| f.1 < pos(this.line, start));
            for f in found[first..].iter().take_while(|f| f.0 < pos(this.line, end)) {
                if let Some((a, z, _)) = within(f.0, f.1) {
                    for r in laid.layout.selection(laid.shown(a), laid.shown(z)) {
                        ui.painter().clipped(text).fill(r.translate(at).expand2(vec2(1.0, 0.0)), Corners::Round(3.0), marked);
                    }
                }
            }
            if from != to
                && let Some((a, z, goes_on)) = within(from, to)
            {
                let fill = accent.alpha(if focused { 0.32 } else { 0.18 });
                let mut painter = ui.painter().clipped(text);
                for r in laid.layout.selection(laid.shown(a), laid.shown(z)) {
                    painter.fill(r.translate(at), Corners::Round(2.0), fill);
                }
                if goes_on {
                    // The end of the line is selected too.
                    let end = laid.layout.caret(laid.shown(z)).translate(at);
                    painter.fill(rect(end.min.x, end.min.y, 0.5 * self.size, end.height()), Corners::Round(2.0), fill);
                }
            }
            if self.numbers && this.piece == 0 {
                let number = ui.layout_text(&(this.line + 1).to_string(), small, None);
                let base = laid.layout.lines.first().map_or(0.0, |l| l.rect.height());
                let ink = if b.caret.line == this.line { ui.surface.secondary() } else { faint };
                ui.painter().text(vec2(inner.min.x - 16.0 - number.size.x, y + 0.5 * (base - number.size.y)), &number, ink);
            }
            if let Some(spell) = &mut self.spell {
                // A word that is still being written is not wrong yet.
                let writes = (b.caret.line == this.line && b.is_typing(now)).then_some(b.caret.at);
                for (a, z) in spell.wrong(line, start, end).into_iter().filter(|w| Some(w.1) != writes) {
                    let (a, z) = (laid.shown(a.max(start)), laid.shown(z.min(end)));
                    dots(&mut ui.painter().clipped(text), &laid.layout, (a, z), at, self.size, wrong);
                }
            }
            ui.painter().clipped(text).text(at, &laid.layout, ink);
            if let Some(d) = self.drop.filter(|d| part_of(b.line(d.line), *d) == this) {
                let place = laid.layout.caret(laid.shown(d.at)).translate(at);
                ui.painter().clipped(text).fill(rect(place.min.x - 1.0, place.min.y, 2.0, place.height()), Corners::Round(1.0), accent);
            }
            if part_of(b.line(b.caret.line), b.caret) == this {
                caret = Some(laid.layout.caret(laid.shown(b.caret.at)).translate(at));
            }
            y += laid.height();
            p = Self::next(b, this);
        }
        let fits = self.top == Part::default() && self.off <= 0.0 && p.is_none() && y <= inner.max.y + 1.0;
        if fits != self.fits {
            self.fits = fits;
            ui.ctx.request_repaint();
        }
        let Some(caret) = caret.filter(|_| focused && ui.ctx.input.focused && ui.ctx.focus() == Some(id)) else { return };
        let t = (ui.ctx.time() - self.active).rem_euclid(BLINK.1);
        if t < BLINK.0 {
            ui.painter().clipped(text).fill(rect(caret.min.x - 1.0, caret.min.y, 2.0, caret.height()), Corners::Round(1.0), accent);
        }
        let next = if t < BLINK.0 { BLINK.0 - t } else { BLINK.1 - t };
        ui.ctx.request_repaint_after(Duration::from_secs_f64(next.max(0.001)));
        ui.ctx.set_text_caret(rect(caret.min.x, caret.min.y, 1.0, caret.height()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_come_in_whole_pieces() {
        let line = "ที่นี่".repeat(1000);
        let cuts: Vec<usize> = (0..=pieces(&line)).map(|i| cut(&line, i)).collect();
        assert_eq!((cuts[0], cuts[cuts.len() - 1]), (0, line.len()));
        assert!(cuts.windows(2).all(|w| w[0] < w[1] && w[1] - w[0] < PIECE + 64));
        // No letter loses its marks.
        assert!(cuts.iter().all(|c| !line[*c..].starts_with(words::is_mark)));
        for (piece, c) in cuts[..cuts.len() - 1].iter().enumerate() {
            assert_eq!(part_of(&line, pos(0, *c)).piece, piece);
        }
        assert_eq!(part_of(&line, pos(0, line.len())).piece, pieces(&line) - 1);
        assert_eq!((pieces("short"), cut("short", 1)), (1, 5));
    }

    #[test]
    fn gaps_do_not_move_places() {
        let laid = Gaps { start: 10, at: [2, 4].into() };
        for i in 0..="abcdef".len() {
            assert_eq!(laid.real(laid.shown(10 + i)), 10 + i);
        }
        assert_eq!([laid.shown(12), laid.shown(13), laid.shown(14)], [5, 6, 10]);
        // Right before a gap.
        assert_eq!((laid.real(2), laid.real(3), laid.real(5)), (12, 12, 12));
        assert_eq!(laid.real(7), 14);
    }
}
