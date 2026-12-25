//! One terminal of the window: its session, the line that is typed, and how it is drawn.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use abi::{key, mods};
use alovira::drag::{self, Effect};
use alovira::prelude::*;
use alovira::{icons, kit};

use crate::complete::{self, Choices};
use crate::edit::{Far, Line};
use crate::lang::quote;
use crate::prompt::{self, Band, Size};
use crate::screen::{Cell, Kind, Place, Row, Screen, width};
use crate::shell::{Keys, Session, lock};
use crate::view::{Rows, draw_caret, draw_cells, draw_mark, draw_menu, menu_rows};

/// Around the text.
const EDGE: Vec2 = Vec2 { x: 14.0, y: 8.0 };
/// Places that a search marks.
const MOST_FOUND: usize = 2000;

pub struct Tab {
    pub id: u64,
    pub session: Arc<Session>,
    pub line: Line,
    choices: Option<Choices>,
    /// Which of the earlier lines is shown, and what was typed before.
    earlier: Option<(usize, String)>,
    selection: Option<(Place, Place)>,
    /// What the user drags: a selection of the output or of the line.
    drag: Option<Drag>,
    /// When and where the last clicks were, to know three of them.
    clicks: (f64, Place, u32),
    /// How far it is scrolled up, in points.
    back: f32,
    /// Where to scroll with the next frame, which knows how high a row is.
    go: Option<Go>,
    /// All rows ever, when it was drawn last.
    rows_before: u64,
    epoch: u64,
    /// The context menu is shown, and has the arrow keys.
    pub menu_open: bool,
    pub found: Found,
}

#[derive(Clone, Copy, PartialEq)]
enum Go {
    /// Up by so many windows.
    Pages(f32),
    /// To a row, which then is in the middle.
    Row(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    Output,
    Line,
    Bar,
    /// The selected text was pressed, at this place if it is in the line.
    Text(Option<usize>),
    /// It is dragged.
    Carried,
}

/// What Ctrl+F found.
#[derive(Default)]
pub struct Found {
    pub all: Vec<(Place, Place)>,
    pub at: usize,
    key: (String, u64, u64),
}

/// What a click in the terminal asks the window for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wish {
    NewTab,
    Find,
}

/// The rows of what is typed, and the place of each byte.
struct Typed {
    rows: Vec<Row<Band>>,
    places: Vec<(usize, usize, usize)>,
}

/// Lays out a line that begins in a column. `lead` cells of it belong to the prompt.
fn lay(text: &str, from: usize, cols: usize, lead: usize) -> Typed {
    let row = |joined, kind| Row { cells: Vec::new(), joined, kind };
    let mut rows = vec![row(false, if lead > 0 { Kind::Command(lead) } else { Kind::Text })];
    let mut places = Vec::with_capacity(text.len() + 1);
    let mut x = from.min(cols);
    for (i, c) in text.char_indices() {
        let w = width(c);
        if w > 0 && x + w > cols {
            rows.push(row(true, Kind::Text));
            x = 0;
        }
        let r = rows.len() - 1;
        places.push((i, r, if w == 0 { x.saturating_sub(1) } else { x }));
        let cells = &mut rows[r].cells;
        if w == 0 {
            if let Some(free) = cells.last_mut().and_then(|c| c.marks.iter_mut().find(|m| **m == '\0')) {
                *free = c;
            }
            continue;
        }
        cells.resize(cells.len().max(x), Cell::of(' '));
        cells.push(Cell::of(c));
        if w == 2 {
            cells.push(Cell::of(Cell::TAIL));
        }
        x += w;
    }
    if x >= cols {
        rows.push(row(true, Kind::Text));
        x = 0;
    }
    places.push((text.len(), rows.len() - 1, x));
    Typed { rows, places }
}

impl Typed {
    fn of(&self, byte: usize) -> (usize, usize) {
        self.places.iter().rev().find(|p| p.0 <= byte).map_or((0, 0), |p| (p.1, p.2))
    }

    /// The byte nearest to a place.
    fn at(&self, row: usize, col: usize) -> usize {
        let row = row.min(self.rows.len() - 1);
        let mut best = None;
        for p in self.places.iter().filter(|p| p.1 == row) {
            if p.2 <= col && best.is_none_or(|b: (usize, usize, usize)| b.2 < p.2) || best.is_none() {
                best = Some(*p);
            }
        }
        best.map_or(0, |p| p.0)
    }
}

/// The line to draw, how many rows it takes, and what stands before it.
struct Typing {
    typed: Typed,
    /// The row that it begins in, of all rows.
    first: usize,
    from: usize,
    lead: usize,
    is_prompt: bool,
}

impl Tab {
    pub fn new(id: u64, folder: &str, history: Arc<std::sync::Mutex<Vec<String>>>) -> Self {
        let session = Session::new(folder, history);
        Self {
            id,
            session,
            line: Line::default(),
            choices: None,
            earlier: None,
            selection: None,
            drag: None,
            clicks: (0.0, (0, 0), 0),
            back: 0.0,
            go: None,
            rows_before: 0,
            epoch: 0,
            menu_open: false,
            found: Found::default(),
        }
    }

    /// The name of the folder that it is in.
    pub fn label(&self) -> String {
        let shell = lock(&self.session.shell);
        match shell.folder.as_str() {
            "/home" => tr("Home").to_owned(),
            "/" => "/".into(),
            f => f.rsplit('/').next().unwrap_or(f).to_owned(),
        }
    }

    // ---- Keys ----

    /// Takes a key. Returns what the window has to do.
    pub fn key(&mut self, ctx: &mut Context, e: &abi::Event) -> Option<Wish> {
        let held = |m: u16| e.mods & m != 0;
        let (ctrl, shift, alt) = (held(mods::CTRL), held(mods::SHIFT), held(mods::ALT));
        let is = |c: u8| ctrl && !alt && e.code == key::letter(c);
        let copies = is(b'c') && (shift || self.selection.is_some()) || ctrl && e.code == key::INSERT;
        if copies {
            self.copy(ctx);
            return None;
        }
        if is(b'v') || shift && e.code == key::INSERT {
            self.paste(&rt::win::clip_get());
            return None;
        }
        if shift && matches!(e.code, key::PAGEUP | key::PAGEDOWN) {
            self.go = Some(Go::Pages(if e.code == key::PAGEUP { 1.0 } else { -1.0 }));
            return None;
        }
        // Keys that change nothing leave everything as it is.
        if matches!(e.code, key::LCTRL | key::LSHIFT | key::LALT | key::LGUI | key::RCTRL | key::RSHIFT | key::RALT | key::RGUI | key::CAPSLOCK) {
            return None;
        }
        let keys = self.session.keys();
        self.hand_over(keys);
        if keys == Keys::Raw {
            let arrows = lock(&self.session.screen).arrows;
            let b = crate::keys::bytes(e, arrows);
            if !b.is_empty() {
                self.selection = None;
                self.back = 0.0;
                self.session.send(&b);
            }
            return None;
        }
        if keys == Keys::Prompt {
            self.take_left();
        }
        self.typed_key(ctx, e, keys)
    }

    /// What was typed here while the program took lines goes first when it begins to take every key,
    /// as a shell does at its prompt after the program before it.
    fn hand_over(&mut self, keys: Keys) {
        if keys == Keys::Raw && !self.line.text.is_empty() {
            self.choices = None;
            self.session.send(self.line.take().as_bytes());
        }
    }

    /// What the last program did not read stands before what was typed since then.
    fn take_left(&mut self) {
        let left = self.session.left();
        if !left.is_empty() {
            let text = left + &self.line.text;
            self.line.set(&text);
        }
    }

    fn typed_key(&mut self, ctx: &mut Context, e: &abi::Event, keys: Keys) -> Option<Wish> {
        let held = |m: u16| e.mods & m != 0;
        let (ctrl, shift, alt) = (held(mods::CTRL), held(mods::SHIFT), held(mods::ALT));
        let far = if ctrl { Far::Word } else { Far::Sign };
        let at_prompt = keys == Keys::Prompt;
        let letter = (ctrl && !alt && (key::A..=key::Z).contains(&e.code)).then(|| (e.code - key::A) as u8 + b'a');
        if e.code != key::TAB {
            let chosen = self.choices.take().is_some_and(|c| c.at.is_some());
            // The first Enter or Escape is for the list.
            if chosen && e.code == key::ESCAPE {
                return None;
            }
        }
        if !matches!(e.code, key::UP | key::DOWN) {
            self.earlier = None;
        }
        match (e.code, letter) {
            (_, Some(b'c')) => self.interrupt(),
            (_, Some(b'd')) => {
                if at_prompt {
                    if self.line.text.is_empty() {
                        self.session.exit.store(true, Relaxed);
                    } else {
                        self.line.delete(false, Far::Sign);
                    }
                } else {
                    // What was typed goes first.
                    let mut b = self.line.take().into_bytes();
                    b.push(4);
                    self.session.send(&b);
                }
            }
            (_, Some(b'l')) => {
                lock(&self.session.screen).clear();
                self.selection = None;
            }
            (_, Some(b'f')) => return Some(Wish::Find),
            (_, Some(b't')) => return Some(Wish::NewTab),
            (_, Some(b'a')) => self.line.select_all(),
            (_, Some(b'x')) => {
                if let Some((a, b)) = self.line.selection() {
                    ctx.copy_text(&self.line.text[a..b]);
                    self.line.delete(true, Far::Sign);
                }
            }
            (_, Some(b'u')) => self.line.delete(true, Far::All),
            (_, Some(b'k')) => self.line.delete(false, Far::All),
            (_, Some(b'w')) => self.line.delete(true, Far::Word),
            (_, Some(b'z')) => self.line.undo(!shift),
            (_, Some(b'y')) => self.line.undo(false),
            (_, Some(_)) => {}
            (key::ENTER | key::KP_ENTER, _) => {
                self.back = 0.0;
                self.selection = None;
                let line = self.line.take();
                self.session.enter(line);
            }
            (key::TAB, _) if at_prompt => self.complete(shift),
            (key::BACKSPACE, _) => self.line.delete(true, far),
            (key::DELETE, _) => self.line.delete(false, far),
            (key::LEFT, _) => self.line.go(true, far, shift),
            (key::RIGHT, _) => self.line.go(false, far, shift),
            (key::HOME, _) => self.line.go(true, Far::All, shift),
            (key::END, _) => self.line.go(false, Far::All, shift),
            (key::UP | key::DOWN, _) if at_prompt => self.walk_history(e.code == key::UP),
            (key::PAGEUP, _) => self.go = Some(Go::Pages(1.0)),
            (key::PAGEDOWN, _) => self.go = Some(Go::Pages(-1.0)),
            (key::ESCAPE, _) => {
                if self.selection.take().is_none() {
                    self.line.anchor = None;
                }
            }
            _ => {
                if let Some(c) = char::from_u32(e.ch).filter(|c| !c.is_control() && !ctrl && !alt && !held(mods::GUI)) {
                    self.selection = None;
                    self.back = 0.0;
                    self.line.insert(c.encode_utf8(&mut [0; 4]));
                }
            }
        }
        None
    }

    fn interrupt(&mut self) {
        let text = self.line.take();
        self.choices = None;
        if self.session.is_running() {
            self.session.interrupt();
            return;
        }
        // The line stays to be read, but does not run.
        let shell = lock(&self.session.shell).clone();
        lock(&self.session.screen).command(Band::of(&shell), &prompt::sign(&self.session.user), &format!("{text}^C"));
    }

    fn complete(&mut self, back: bool) {
        if let Some(c) = &mut self.choices {
            c.step(&mut self.line, back);
            return;
        }
        let shell = lock(&self.session.shell).clone();
        self.choices = complete::complete(&mut self.line, &shell);
    }

    fn walk_history(&mut self, back: bool) {
        let all = lock(&self.session.history).clone();
        complete::walk(&mut self.line, &mut self.earlier, &all, back);
    }

    pub fn paste(&mut self, text: &str) {
        self.back = 0.0;
        let keys = self.session.keys();
        self.hand_over(keys);
        if keys == Keys::Raw {
            let b: String = text.replace("\r\n", "\r").replace('\n', "\r").chars().filter(|c| !c.is_control() || matches!(c, '\r' | '\t')).collect();
            self.session.send(b.as_bytes());
        } else {
            // Nothing runs before the user saw it.
            self.line.insert(&text.replace("\r\n", " ").replace(['\n', '\t'], " "));
        }
    }

    pub fn copy(&mut self, ctx: &mut Context) {
        if let Some((a, b)) = self.selection {
            ctx.copy_text(lock(&self.session.screen).text(a, b));
            self.selection = None;
        } else if let Some((a, b)) = self.line.selection() {
            ctx.copy_text(&self.line.text[a..b]);
        }
    }

    fn select_all(&mut self) {
        let end = lock(&self.session.screen).end();
        let first = lock(&self.session.screen).first();
        self.selection = Some(((first, 0), end)).filter(|(a, b)| a != b);
    }

    // ---- Finding ----

    /// Looks for a text again if it or the output changed.
    pub fn find(&mut self, what: &str) {
        let s = lock(&self.session.screen);
        let key = (what.to_owned(), s.version, s.epoch);
        if self.found.key == key {
            return;
        }
        let other = self.found.key.0 != what;
        self.found.all = s.find(what, MOST_FOUND);
        self.found.key = key;
        drop(s);
        if other || self.found.at >= self.found.all.len() {
            self.found.at = self.found.all.len().saturating_sub(1);
            self.show_found();
        }
    }

    pub fn find_next(&mut self, back: bool) {
        let n = self.found.all.len();
        if n > 0 {
            self.found.at = (self.found.at + if back { n - 1 } else { 1 }) % n;
            self.show_found();
        }
    }

    fn show_found(&mut self) {
        if let Some((at, _)) = self.found.all.get(self.found.at) {
            self.go = Some(Go::Row(at.0));
        }
    }

    pub fn end_finding(&mut self) {
        self.found = Found::default();
    }

    // ---- Drawing ----

    /// Draws the terminal. `keys_here` tells whether it has the keyboard.
    pub fn ui(&mut self, ui: &mut Ui, text: f32, keys_here: bool) -> Option<Wish> {
        let area = ui.area();
        let id = ui.id().with(("terminal", self.id));
        let style = TextStyle::new(text).monospace();
        let cell = vec2(ui.layout_text(&"0".repeat(40), &style, None).size.x / 40.0, (text * 1.42).round());
        let inner = rect(area.min.x + EDGE.x, area.min.y + EDGE.y, (area.width() - 2.0 * EDGE.x).max(1.0), (area.height() - 2.0 * EDGE.y).max(1.0));
        let (cols, lines) = (((inner.width() / cell.x) as usize).max(2), ((inner.height() / cell.y) as usize).max(1));
        self.session.set_size(cols, lines);
        let size = Size { text, cell };
        let keys = self.session.keys();
        self.hand_over(keys);
        if keys == Keys::Prompt {
            self.take_left();
        }
        let user = self.session.user.clone();

        let session = self.session.clone();
        let screen = lock(&session.screen);
        if screen.epoch != self.epoch {
            self.epoch = screen.epoch;
            self.selection = None;
        }
        let typing = self.typing(&screen, keys, cols, &user);
        let rows = match &typing {
            Some(t) => t.first + t.typed.rows.len(),
            None => screen.len(),
        };
        let menu = self.choices.as_ref().map(|c| menu_rows(c, cols));
        let mut rows = rows + menu.as_ref().map_or(0, Vec::len);
        if keys != Keys::Prompt {
            rows = rows.max(screen.top() + lines);
        }
        // What is new does not move what one looks at.
        let ever = screen.first() + rows as u64;
        if self.back > 0.0 {
            self.back += ever.saturating_sub(self.rows_before) as f32 * cell.y;
        }
        self.rows_before = ever;
        let high = rows as f32 * cell.y;
        let most = (high - inner.height()).max(0.0);
        match self.go.take() {
            Some(Go::Pages(n)) => self.back += n * (lines.max(2) - 1) as f32 * cell.y,
            Some(Go::Row(n)) => self.back = (rows as f32 - n.saturating_sub(screen.first()) as f32 - 0.5 * lines as f32) * cell.y,
            None => {}
        }

        let r = ui.interact(id, area, Sense::Drag);
        let wheel = ui.ctx.wheel(id.with("wheel"), area, false, true).y;
        if wheel != 0.0 && screen.is_full() {
            // There is nothing to scroll: the program gets arrows instead.
            let arrow: &[u8] = if wheel > 0.0 { b"\x1b[A" } else { b"\x1b[B" };
            let n = ((wheel.abs() / 18.0) as usize).clamp(1, 10);
            if keys == Keys::Raw {
                session.send(&arrow.repeat(n));
            }
        } else {
            self.back += wheel;
        }
        self.back = if screen.is_full() { 0.0 } else { self.back.clamp(0.0, most) };
        let back = ui.ctx.animate(id.with("scroll"), self.back, Motion::new(0.16, 1.0)).clamp(0.0, most);
        let top = if most > 0.0 { inner.max.y - high + back } else { inner.min.y };
        let place = Rows { left: inner.min.x, top: top.round(), cell };

        self.point(ui, &r, &screen, typing.as_ref(), place, inner);
        let seen = (((inner.min.y - place.top) / cell.y).floor().max(0.0) as usize)..(((area.max.y - place.top) / cell.y).ceil().max(0.0) as usize).min(rows);
        self.draw_rows(ui, &screen, seen.clone(), place, size, &user);
        if let Some(t) = &typing {
            self.draw_line(ui, t, place, size, &user, keys_here);
            if let Some(m) = &menu {
                draw_menu(ui, m, place, t.first + t.typed.rows.len(), size);
            }
        } else if screen.caret_shown {
            let (y, x) = screen.caret();
            draw_caret(ui, place, y, x.min(cols - 1), keys_here);
        }
        drop(screen);
        self.bar(ui, id, area, inner.height(), high, most);
        // The names of files stay whole words, and nothing runs before the user saw it.
        if let Some(drag::Files(paths)) = drag::take(ui.ctx, area, Effect::Take) {
            self.paste(&(paths.iter().map(|p| quote(p)).collect::<Vec<_>>().join(" ") + " "));
        } else if let Some(drag::Text(text)) = drag::take(ui.ctx, area, Effect::Copy) {
            self.paste(&text);
        }
        self.menu(ui, &r)
    }

    /// The line that is typed, at the prompt or into a program.
    fn typing(&self, screen: &Screen<Band>, keys: Keys, cols: usize, user: &str) -> Option<Typing> {
        match keys {
            Keys::Raw => None,
            Keys::Prompt => {
                let sign = prompt::sign(user);
                let lead = crate::screen::columns(&sign).min(cols - 1);
                Some(Typing { typed: lay(&self.line.text, lead, cols, lead), first: screen.len() + 2, from: lead, lead, is_prompt: true })
            }
            Keys::Lines { shown } => {
                if screen.is_full() {
                    return None;
                }
                let (y, x) = screen.caret();
                // A password is never shown, not even how it is written.
                let text = if shown { self.line.text.clone() } else { "•".repeat(self.line.text.chars().count()) };
                Some(Typing { typed: lay(&text, x, cols, 0), first: y, from: x, lead: 0, is_prompt: false })
            }
        }
    }

    fn draw_line(&self, ui: &mut Ui, t: &Typing, place: Rows, size: Size, user: &str, keys_here: bool) {
        if t.is_prompt {
            let shell = lock(&self.session.shell).clone();
            let at = vec2(place.left, place.y(t.first - 2));
            let wide = ui.area().max.x - EDGE.x - place.left;
            prompt::band(ui, at, wide, &Band::of(&shell), size);
            prompt::draw_sign(ui, vec2(place.left, place.y(t.first)), user, size);
        }
        let hidden = !t.is_prompt && matches!(self.session.keys(), Keys::Lines { shown: false });
        if let Some((a, b)) = self.line.selection().filter(|_| !hidden) {
            let (a, b) = (t.typed.of(a), t.typed.of(b));
            for row in a.0..=b.0 {
                let from = if row == a.0 { a.1 } else { 0 };
                let to = if row == b.0 { b.1 } else { t.typed.rows[row].cells.len() };
                draw_mark(ui, place, t.first + row, from, to, ui.ctx.theme.accent.alpha(0.35));
            }
        }
        for (i, row) in t.typed.rows.iter().enumerate() {
            draw_cells(ui, vec2(place.left, place.y(t.first + i)), row, if i == 0 { t.from.max(t.lead) } else { 0 }, size);
        }
        let caret = if hidden { t.typed.places.last().map_or((0, 0), |p| (p.1, p.2)) } else { t.typed.of(self.line.caret) };
        draw_caret(ui, place, t.first + caret.0, caret.1, keys_here);
    }

    fn draw_rows(&self, ui: &mut Ui, screen: &Screen<Band>, seen: std::ops::Range<usize>, place: Rows, size: Size, user: &str) {
        let first = screen.first();
        let accent = ui.ctx.theme.accent;
        let selected = self.selection.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        // The band also shows when only its lower half does.
        for i in seen.start.saturating_sub(1)..seen.end {
            let Some(row) = screen.row(i) else { break };
            let at = vec2(place.left, place.y(i));
            let n = first + i as u64;
            match &row.kind {
                Kind::Band(b) => {
                    let wide = ui.area().max.x - EDGE.x - place.left;
                    prompt::band(ui, at, wide, b, size);
                    continue;
                }
                Kind::Foot => continue,
                Kind::Command(_) => prompt::draw_sign(ui, at, user, size),
                Kind::Text => {}
            }
            if let Some((a, b)) = selected.filter(|(a, b)| (a.0..=b.0).contains(&n)) {
                let from = if n == a.0 { a.1 } else { 0 }.max(row.lead());
                // A row that is selected to its end shows that.
                let to = if n == b.0 { b.1.min(row.cells.len()) } else { row.cells.len() + 1 };
                draw_mark(ui, place, i, from, to, accent.alpha(0.35));
            }
            for (k, (a, b)) in self.found.all.iter().enumerate().skip(self.found.all.partition_point(|f| f.1.0 < n)).take_while(|(_, f)| f.0.0 <= n) {
                let from = if n == a.0 { a.1 } else { 0 };
                let to = if n == b.0 { b.1 } else { row.cells.len() };
                let strong = if k == self.found.at { 0.75 } else { 0.3 };
                draw_mark(ui, place, i, from, to, Color::hex(0xe8a020).alpha(strong));
            }
            draw_cells(ui, at, row, row.lead(), size);
        }
    }

    /// The place under the pointer, and whether it is in the line that is typed.
    fn point(&mut self, ui: &mut Ui, r: &Response, screen: &Screen<Band>, typing: Option<&Typing>, place: Rows, inner: Rect) {
        if r.hovered {
            ui.ctx.set_cursor(Cursor::Text);
        }
        if r.released || !ui.ctx.input.down {
            // It was only a click.
            match self.drag {
                Some(Drag::Text(Some(at))) if r.released => self.line.go_to(at, false),
                Some(Drag::Text(None)) if r.released => self.selection = None,
                _ => {}
            }
            self.drag = None;
        }
        let Some(p) = r.pointer.filter(|_| r.pressed || self.drag.is_some() && r.held) else { return };
        if let Some(Drag::Text(_) | Drag::Carried) = self.drag.filter(|_| !r.pressed) {
            if self.drag != Some(Drag::Carried) && p.distance(ui.ctx.input.press_origin) > 6.0 {
                self.drag = Some(Drag::Carried);
                let text = match (self.selection, self.line.selection()) {
                    (Some((a, b)), _) => screen.text(a, b),
                    (_, Some((a, b))) => self.line.text[a..b].to_owned(),
                    _ => return,
                };
                ui.ctx.start_drag(r.id, drag::Text(text));
            }
            return;
        }
        let y = ((p.y - place.top) / place.cell.y).floor().max(0.0) as usize;
        let x = ((p.x - place.left) / place.cell.x).max(0.0);
        let shift = ui.ctx.input.modifiers.shift;
        let here = |t: &&Typing| if r.pressed { (t.first..t.first + t.typed.rows.len()).contains(&y) } else { self.drag == Some(Drag::Line) };
        if let Some(t) = typing.filter(|t| t.is_prompt).filter(here) {
            let at = t.typed.at(y.saturating_sub(t.first), x.round() as usize);
            if r.pressed && !r.double_clicked && !shift && self.line.selection().is_some_and(|(a, b)| (a..b).contains(&at)) {
                self.drag = Some(Drag::Text(Some(at)));
                return;
            }
            if r.pressed {
                (self.drag, self.selection) = (Some(Drag::Line), None);
                self.line.go_to(at, shift);
                if r.double_clicked {
                    self.line.go(true, Far::Word, false);
                    self.line.go(false, Far::Word, true);
                }
            } else {
                self.line.go_to(at, true);
            }
            self.choices = None;
            return;
        }
        // The nearest row that is there.
        let row = y.min(screen.len().saturating_sub(1));
        let len = screen.row(row).map_or(0, |r| r.cells.len());
        let below = y >= screen.len();
        let near = (screen.first() + row as u64, if below { len } else { (x.round() as usize).min(len) });
        if r.pressed {
            let now = ui.ctx.time();
            let again = now - self.clicks.0 < 0.4 && self.clicks.1.0 == near.0;
            self.clicks = (now, near, if again { self.clicks.2 % 3 + 1 } else { 1 });
            let chosen = self.selection.map(|(a, b)| (a.min(b), a.max(b)));
            if self.clicks.2 == 1 && !shift && !below && chosen.is_some_and(|(a, b)| a <= near && near < b) {
                self.drag = Some(Drag::Text(None));
                return;
            }
            self.drag = Some(Drag::Output);
            self.selection = match self.clicks.2 {
                2 => Some(screen.around((near.0, (x as usize).min(len)), false)),
                3 => Some(screen.around(near, true)),
                _ if shift && self.selection.is_some() => self.selection.map(|(a, _)| (a, near)),
                _ => Some((near, near)),
            };
        } else if self.clicks.2 == 1 && self.drag == Some(Drag::Output) {
            if let Some((_, end)) = &mut self.selection {
                *end = near;
            }
            // Beyond the edge it goes on by itself.
            let over = if p.y < inner.min.y { inner.min.y - p.y } else { inner.max.y.min(p.y) - p.y };
            if over != 0.0 {
                self.back += (over * 0.3).clamp(-place.cell.y, place.cell.y);
                ui.ctx.request_repaint();
            }
        }
        if self.drag.is_none() || r.released {
            self.selection = self.selection.filter(|(a, b)| a != b);
        }
    }

    /// The bar at the side, if there is more than fits.
    fn bar(&mut self, ui: &mut Ui, id: Id, area: Rect, seen: f32, high: f32, most: f32) {
        if self.drag.is_none() {
            self.selection = self.selection.filter(|(a, b)| a != b);
        }
        if most <= 0.0 {
            return;
        }
        let track = rect(area.max.x - 10.0, area.min.y + 4.0, 10.0, (area.height() - 8.0).max(1.0));
        let length = (track.height() * seen / high).max(28.0).min(track.height());
        let way = (track.height() - length).max(1.0);
        let r = ui.interact(id.with("bar"), track, Sense::Drag);
        if r.pressed {
            self.drag = Some(Drag::Bar);
            let y = r.pointer.map_or(0.0, |p| p.y) - track.min.y;
            let from = way * (1.0 - self.back / most);
            if !(from..from + length).contains(&y) {
                self.back = (1.0 - ((y - 0.5 * length) / way).clamp(0.0, 1.0)) * most;
            }
        } else if r.held {
            self.back = (self.back - r.delta.y / way * most).clamp(0.0, most);
        }
        let strong = r.hovered || r.held;
        let ink = if strong { ui.surface.secondary() } else { ui.surface.tertiary() };
        let from = track.min.y + way * (1.0 - self.back / most);
        let wide = if strong { 6.0 } else { 4.0 };
        ui.painter().fill(rect(track.max.x - wide - 2.0, from, wide, length), Corners::Capsule, ink);
    }

    /// The context menu, and the shelf for what is selected.
    fn menu(&mut self, ui: &mut Ui, r: &Response) -> Option<Wish> {
        let mut wish = None;
        let chosen = self.selection.is_some() || self.line.selection().is_some();
        let shown = r.context_menu(ui, |ui| {
            if chosen && ui.add(MenuItem::new(tr("Copy")).icon(icons::COPY).shortcut("Ctrl+C")).clicked {
                self.copy(ui.ctx);
            }
            if ui.add(MenuItem::new(tr("Paste")).icon(icons::PASTE).shortcut("Ctrl+V")).clicked {
                self.paste(&rt::win::clip_get());
            }
            if ui.add(MenuItem::new(tr("Select all")).icon(icons::TEXT_CURSOR)).clicked {
                self.select_all();
            }
            if ui.add(MenuItem::new(tr("Clear")).icon(icons::ERASER).shortcut("Ctrl+L")).clicked {
                lock(&self.session.screen).clear();
                self.selection = None;
            }
            ui.separator();
            if ui.add(MenuItem::new(tr("Find")).icon(icons::SEARCH).shortcut("Ctrl+F")).clicked {
                wish = Some(Wish::Find);
            }
            if ui.add(MenuItem::new(tr("New tab")).icon(icons::PLUS).shortcut("Ctrl+T")).clicked {
                wish = Some(Wish::NewTab);
            }
        });
        self.menu_open = shown.is_some();
        let resting = self.selection.is_some() && self.drag.is_none();
        kit::shelf(ui, resting, |ui| {
            if ui.add(Button::new(tr("Copy")).icon(icons::COPY).clear()).clicked {
                self.copy(ui.ctx);
            }
            if ui.add(Button::new(tr("Type it")).icon(icons::TERMINAL).clear()).tooltip(ui, tr("Put it into the line")).clicked
                && let Some((a, b)) = self.selection.take()
            {
                let text = lock(&self.session.screen).text(a, b);
                self.paste(&text);
            }
        });
        wish
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &Typed) -> Vec<String> {
        let row = |r: &Row<Band>| r.cells.iter().fold(String::new(), |mut s, c| (c.push_to(&mut s), s).1);
        t.rows.iter().map(row).collect()
    }

    #[test]
    fn a_line_goes_on_in_the_next_row() {
        let t = lay("echo hello", 4, 8, 4);
        assert_eq!(text(&t), ["    echo", " hello"]);
        assert_eq!((t.of(0), t.of(4), t.of(10)), ((0, 4), (1, 0), (1, 6)));
        assert_eq!((t.at(0, 0), t.at(0, 6), t.at(1, 3), t.at(1, 99), t.at(9, 0)), (0, 2, 7, 10, 4));
        let t = lay("abcd", 4, 8, 4);
        assert_eq!((t.rows.len(), t.of(4)), (2, (1, 0)), "the caret needs a place as well");
        assert_eq!(lay("", 3, 8, 3).of(0), (0, 3));
    }

    #[test]
    fn marks_belong_to_their_sign() {
        let t = lay("ที่x日", 0, 9, 0);
        assert_eq!(text(&t), ["ที่x日"]);
        assert_eq!((t.of(0), t.of("ที่".len()), t.of("ที่x日".len())), ((0, 0), (0, 1), (0, 4)));
        assert_eq!(t.at(0, 1), "ที่".len());
    }
}
