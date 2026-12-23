//! The files of a folder as a list or as a grid. Any number of them can be chosen, with the pointer,
//! a frame or the keys, and dragged somewhere else.

use std::collections::HashSet;

use alovira::context::Order;
use alovira::input::Event;
use alovira::prelude::*;
use alovira::{Key, files, icons, program_icon};

use crate::folder::{Choice, Entry, KIND, NAME, SIZE, TIME, by_letters};
use crate::look::{Looks, SMALL, Seen, fit};
use crate::names;

/// Paths that are dragged.
#[derive(Clone)]
pub struct Carried(pub Vec<String>);

/// What the user did.
pub enum Did {
    Open(usize),
    /// In another tab.
    OpenTab(usize),
    /// Asks for the menu, of what is chosen or of the folder.
    Menu(Vec2, bool),
    /// Lets files go over a folder, or over the one that is shown.
    Drop(Vec<String>, Option<usize>),
    Renamed(String, String),
    Sort(Sort),
    /// Wants to look into the chosen one.
    Look,
}

/// A name that is being written.
pub struct Rename {
    pub path: String,
    pub text: String,
    pub is_dir: bool,
    age: u32,
}

impl Rename {
    pub fn new(e: &Entry) -> Self {
        Self { path: e.path.clone(), text: e.name.clone(), is_dir: e.is_dir, age: 0 }
    }
}

#[derive(Default)]
enum Press {
    #[default]
    None,
    /// On an entry, which can be dragged. Whether it was chosen before.
    Entry(usize, bool),
    /// On nothing: a frame begins here, and adds to what was chosen.
    Frame(Vec2, HashSet<String>),
}

/// What the view remembers.
#[derive(Default)]
pub struct View {
    press: Press,
    typed: (String, f64),
    pub rename: Option<Rename>,
    /// Comes into view with the next frame.
    pub reveal: bool,
    /// The middle button went down.
    pub middle: bool,
    /// Gets the keyboard with the next frame.
    pub focus: bool,
    /// The widget with the keyboard.
    pub id: Option<Id>,
}

pub struct Shown<'a> {
    pub entries: &'a [Entry],
    /// The folder or the search, so that each keeps its place.
    pub key: (u64, &'a str),
    pub grid: bool,
    pub sort: Sort,
    pub cut: &'a HashSet<String>,
    /// Title of the last column, and what is in it. Otherwise it is the kind.
    pub last: Option<(&'a str, &'a dyn Fn(&Entry) -> String)>,
    /// What the column with the time is called.
    pub time: &'a str,
    /// No menu or question is in the way of the keys.
    pub has_keys: bool,
}

/// Where the entries are, from the start of the content.
#[derive(Clone, Copy, Debug)]
struct Plan {
    columns: usize,
    cell: Vec2,
    count: usize,
}

const PAD: f32 = 8.0;
const HEAD: f32 = 30.0;

impl Plan {
    fn new(width: f32, count: usize, grid: bool, text: f32) -> Self {
        let width = (width - 2.0 * PAD).max(40.0);
        if !grid {
            return Self { columns: 1, cell: vec2(width, (text * 2.5).round()), count };
        }
        let columns = (width / (text * 9.0)).floor().max(1.0);
        Self { columns: columns as usize, cell: vec2((width / columns).floor(), (84.0 + text * 3.2).round()), count }
    }

    fn rows(&self) -> usize {
        self.count.div_ceil(self.columns)
    }

    fn place(&self, i: usize) -> Rect {
        rect(PAD + (i % self.columns) as f32 * self.cell.x, (i / self.columns) as f32 * self.cell.y, self.cell.x, self.cell.y)
    }

    fn at(&self, p: Vec2) -> Option<usize> {
        let (x, y) = ((p.x - PAD) / self.cell.x, p.y / self.cell.y);
        let i = y.max(0.0) as usize * self.columns + x.max(0.0) as usize;
        (x >= 0.0 && y >= 0.0 && (x as usize) < self.columns && i < self.count).then_some(i)
    }

    /// The entries that a frame touches.
    fn within(&self, frame: Rect) -> impl Iterator<Item = usize> + '_ {
        let first = (frame.min.y / self.cell.y).max(0.0) as usize * self.columns;
        let last = ((frame.max.y / self.cell.y).max(0.0) as usize + 1).saturating_mul(self.columns).min(self.count);
        // A little space around the entries of a grid does not count.
        let inset = if self.columns == 1 { 0.0 } else { 6.0 };
        (first..last).filter(move |i| frame.max.y >= 0.0 && self.place(*i).shrink(inset).intersects(frame))
    }

    /// Where an arrow key goes from an entry.
    fn step(&self, at: Option<usize>, key: Key, page: usize) -> Option<usize> {
        let last = self.count.checked_sub(1)?;
        let Some(at) = at else { return Some(if key == Key::End { last } else { 0 }) };
        let n = self.columns;
        Some(match key {
            Key::Up => at.checked_sub(n).unwrap_or(at),
            // From the row before the last one, which may be shorter.
            Key::Down if at + n <= last || at / n < last / n => (at + n).min(last),
            Key::Left if n > 1 => at.saturating_sub(1),
            Key::Right if n > 1 => (at + 1).min(last),
            Key::PageUp => at.checked_sub(page * n).unwrap_or(at % n),
            Key::PageDown => (at + page * n).min(last),
            Key::Home => 0,
            Key::End => last,
            _ => at,
        })
    }
}

/// The columns of the list: which one, and from where to where.
fn columns(width: f32, text: f32) -> Vec<(usize, f32, f32)> {
    let k = text / 13.0;
    let mut wanted = vec![(TIME, 128.0 * k), (SIZE, 84.0 * k)];
    if width >= 620.0 * k {
        wanted.push((KIND, 0.24 * width));
    } else if width < 430.0 * k {
        wanted.remove(0);
    }
    let mut x = width - wanted.iter().map(|c| c.1).sum::<f32>();
    let mut out = vec![(NAME, 0.0, x)];
    for (c, w) in wanted {
        out.push((c, x, x + w));
        x += w;
    }
    out
}

impl View {
    /// A view that gets the keyboard at once.
    pub fn with_keyboard() -> Self {
        Self { focus: true, ..Self::default() }
    }

    pub fn show(&mut self, ui: &mut Ui, s: &Shown, choice: &mut Choice, looks: &mut Looks) -> Vec<Did> {
        let all = ui.area();
        let id = ui.id().with(("view", s.key));
        ui.at(id, all, |ui| self.show_in(ui, id, s, choice, looks)).inner
    }

    fn show_in(&mut self, ui: &mut Ui, id: Id, s: &Shown, choice: &mut Choice, looks: &mut Looks) -> Vec<Did> {
        let mut did = Vec::new();
        ui.spacing = 0.0;
        let all = ui.area();
        let text = ui.ctx.theme.body_size;
        let head = if s.grid { 0.0 } else { HEAD };
        if !s.grid && !s.entries.is_empty() {
            titles(ui, id, rect(all.min.x + PAD, all.min.y, all.width() - 2.0 * PAD, HEAD), s, &mut did);
        }
        let body = Rect::from_min_max(vec2(all.min.x, all.min.y + head), all.max);
        let plan = Plan::new(body.width(), s.entries.len(), s.grid, text);
        // The bar for what is chosen floats over the end.
        let scroll = Scroll::vertical().id("entries").width(body.width()).height(body.height()).insets(4.0, 80.0);
        let r = ui.interact(id, body, ui.ctx.drag_sense());
        ui.focusable(&r);
        self.id = Some(id);
        if r.pressed || r.secondary_clicked || std::mem::take(&mut self.focus) {
            ui.ctx.set_focus(Some(id));
        }

        let before = choice.at;
        if s.has_keys && self.rename.is_none() && ui.ctx.has_keyboard() && ui.ctx.focus().is_none_or(|f| f == id) {
            self.keys(ui, s, choice, &plan, ((body.height() / plan.cell.y) as usize).max(1), &mut did);
        }
        if std::mem::take(&mut self.reveal) || choice.at != before {
            reveal(ui, &scroll, &plan, choice.at, body.height());
        }
        let drags = ui.ctx.dragged::<Carried>().is_some();
        if matches!(self.press, Press::Frame(..)) || drags {
            glide(ui, &scroll, body, plan.rows() as f32 * plan.cell.y + 84.0);
        }

        let start = vec2(body.min.x, body.min.y + 4.0 - scroll.offset(ui).y);
        if let Some(i) = ui.ctx.input.pointer.filter(|p| std::mem::take(&mut self.middle) && body.contains(*p)).and_then(|p| plan.at(p - start)) {
            did.push(Did::OpenTab(i));
        }
        ui.advance_to(body.min, body.min);
        scroll.show_rows(ui, plan.cell.y, plan.rows(), |ui, visible| {
            let origin = vec2(body.min.x, ui.cursor().y - visible.start as f32 * plan.cell.y);
            self.pointer(ui, &r, s, choice, &plan, origin, &mut did);
            let over = ui.ctx.input.pointer.filter(|p| body.contains(*p)).and_then(|p| plan.at(p - origin));
            let first = visible.start * plan.columns;
            for i in first..(visible.end * plan.columns).min(plan.count) {
                let place = plan.place(i).translate(origin);
                let target = drags && over == Some(i) && self.takes(ui, &s.entries[i]);
                let look =
                    Look { marked: choice.has(&s.entries[i]), at: choice.at == Some(i) && ui.ctx.shows_focus(id), over: r.hovered && over == Some(i), target };
                self.entry(ui, id, (i, place), s, &look, looks, &mut did);
            }
            if let Press::Frame(from, _) = &self.press
                && r.held
                && let Some(p) = r.pointer
            {
                let accent = ui.ctx.theme.accent;
                let frame = between(*from + origin, p);
                ui.painter().fill(frame, Corners::Round(4.0), accent.alpha(0.12));
                ui.painter().stroke(frame, Corners::Round(4.0), 1.0, accent.alpha(0.7));
            }
            if plan.count > 0 {
                let end = ui.layout_text(&names::count(plan.count), &ui.ctx.theme.caption(), None);
                let line = rect(body.min.x, origin.y + plan.rows() as f32 * plan.cell.y + 8.0, body.width(), end.size.y);
                let ink = ui.surface.tertiary();
                ui.painter().text_centered(line, &end, ink, 1.0);
            }
        });
        ui.focus_ring(id, body.shrink(2.0), 8.0);
        did
    }

    /// Whether what is dragged can go into this one.
    fn takes(&self, ui: &Ui, e: &Entry) -> bool {
        e.is_dir && e.trashed.is_none() && ui.ctx.dragged::<Carried>().is_some_and(|c| !c.0.iter().any(|p| names::is_in(&e.path, p)))
    }

    #[allow(clippy::too_many_arguments)]
    fn pointer(&mut self, ui: &mut Ui, r: &Response, s: &Shown, choice: &mut Choice, plan: &Plan, origin: Vec2, did: &mut Vec<Did>) {
        let m = ui.ctx.input.modifiers;
        let Some(p) = r.pointer.map(|p| p - origin) else { return };
        let on = plan.at(p);
        if r.pressed {
            // Empty space in a row of the list does not belong to the file, so a frame can begin there.
            let held = on.filter(|i| s.grid || p.x < PAD + self.name_end(ui, plan, &s.entries[*i]));
            self.press = match held {
                Some(i) => {
                    let had = choice.has(&s.entries[i]);
                    if !had || m.command || m.shift {
                        choice.go(s.entries, i, m.command, m.shift);
                    }
                    if r.double_clicked && !m.command && !m.shift {
                        did.push(Did::Open(i));
                    }
                    Press::Entry(i, had)
                }
                None => {
                    if r.double_clicked
                        && let Some(i) = on
                    {
                        did.push(Did::Open(i));
                    }
                    let kept = if m.command || m.shift { choice.marked.clone() } else { HashSet::new() };
                    Press::Frame(p, kept)
                }
            };
        }
        let far = r.pointer.is_some_and(|p| p.distance(ui.ctx.input.press_origin) > 6.0);
        match &self.press {
            Press::Entry(i, had) => {
                if r.held && far && ui.ctx.may_lift() && ui.ctx.drag_source().is_none() {
                    let carried = choice.of(s.entries).iter().map(|e| e.path.clone()).collect();
                    ui.ctx.start_drag(r.id, Carried(carried));
                } else if r.released && !far && *had && !m.command && !m.shift {
                    // One of several was clicked and not dragged.
                    choice.only(s.entries, *i);
                }
            }
            Press::Frame(from, kept) if r.held && far => {
                let frame = between(*from, p);
                choice.marked = kept.iter().cloned().chain(plan.within(frame).map(|i| s.entries[i].path.clone())).collect();
                ui.ctx.request_repaint();
            }
            Press::Frame(..) if r.released && !far => match on {
                Some(i) => choice.go(s.entries, i, m.command, m.shift),
                None if !m.command && !m.shift => choice.clear(),
                None => {}
            },
            _ => {}
        }
        if r.secondary_clicked {
            if let Some(i) = on.filter(|i| !choice.has(&s.entries[*i])) {
                choice.only(s.entries, i);
            } else if on.is_none() {
                choice.clear();
            }
            did.push(Did::Menu(p + origin, on.is_some()));
        }
        let onto = on.filter(|i| self.takes(ui, &s.entries[*i]));
        if r.rect.contains(p + origin)
            && let Some(c) = ui.ctx.take_drop::<Carried>(r.rect)
        {
            // Let go over one of the files themselves, it was no more than a slip.
            if !on.is_some_and(|i| c.0.contains(&s.entries[i].path)) {
                did.push(Did::Drop(c.0, onto));
            }
        }
        if r.released || (!r.held && !r.pressed) {
            self.press = Press::None;
        }
    }

    /// How far the name of an entry of the list goes.
    fn name_end(&self, ui: &mut Ui, plan: &Plan, e: &Entry) -> f32 {
        let end = columns(plan.cell.x, ui.ctx.theme.body_size)[0].2;
        let wide = ui.layout_text(&e.name, &ui.ctx.theme.body().max_lines(1), Some((end - 46.0).max(8.0))).size.x;
        46.0 + wide
    }

    fn keys(&mut self, ui: &mut Ui, s: &Shown, choice: &mut Choice, plan: &Plan, page: usize, did: &mut Vec<Did>) {
        let (m, now) = (ui.ctx.input.modifiers, ui.ctx.time());
        if ui.ctx.dragged::<Carried>().is_some() {
            if ui.ctx.input.take_key(Key::Escape) {
                ui.ctx.cancel_drag();
                self.press = Press::None;
            }
            return;
        }
        if !choice.marked.is_empty() && ui.ctx.take_escape() {
            choice.clear();
        }
        for key in [Key::Up, Key::Down, Key::Left, Key::Right, Key::PageUp, Key::PageDown, Key::Home, Key::End] {
            while !m.alt && ui.ctx.input.take_key(key) {
                if let Some(i) = plan.step(choice.at, key, page) {
                    choice.go(s.entries, i, false, m.shift);
                }
            }
        }
        if ui.ctx.input.take_key(Key::Enter)
            && let Some(i) = choice.at.filter(|i| s.entries.get(*i).is_some_and(|e| choice.has(e))).or_else(|| s.entries.iter().position(|e| choice.has(e)))
        {
            did.push(if m.command { Did::OpenTab(i) } else { Did::Open(i) });
        }
        if m.command || m.alt || ui.ctx.input.text.is_empty() {
            return;
        }
        let typed = std::mem::take(&mut ui.ctx.input.text);
        if now - self.typed.1 > 1.0 {
            self.typed.0.clear();
        }
        if typed == " " && self.typed.0.is_empty() {
            ui.ctx.input.take_key(Key::Space);
            did.push(Did::Look);
            return;
        }
        self.typed.0.push_str(&typed);
        self.typed.1 = now;
        if let Some(i) = by_letters(s.entries, &self.typed.0, choice.at) {
            choice.only(s.entries, i);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn entry(&mut self, ui: &mut Ui, id: Id, (i, place): (usize, Rect), s: &Shown, look: &Look, looks: &mut Looks, did: &mut Vec<Did>) {
        let e = &s.entries[i];
        let accent = ui.ctx.theme.accent;
        let ground = place.shrink(if s.grid { 3.0 } else { 1.0 });
        let corners = ui.ctx.theme.corners(8.0, ground.size());
        let fill = if look.target {
            accent.alpha(0.34)
        } else if look.marked {
            accent.alpha(0.22)
        } else if look.over {
            ui.surface.fill().fade(0.6)
        } else {
            Color::TRANSPARENT
        };
        ui.painter().fill(ground, corners, fill);
        if look.at || look.target {
            ui.painter().stroke(ground, corners, 1.5, accent);
        }
        ui.describe(|| alovira::access::AccessNode::new(id.with(&e.path), alovira::access::Role::ListItem, place, e.name.as_str()).selected(look.marked));
        let faint = if s.cut.contains(&e.path) { 0.45 } else { 1.0 };
        let writes = self.rename.as_ref().is_some_and(|n| n.path == e.path);
        if s.grid {
            let picture = rect(place.min.x + 8.0, place.min.y + 9.0, place.width() - 16.0, 66.0);
            ui.faded(faint, |ui| draw_picture(ui, e, picture, 48.0, looks));
            let under = rect(place.min.x + 6.0, picture.max.y + 5.0, place.width() - 12.0, place.max.y - picture.max.y - 8.0);
            if writes {
                return self.name_field(ui, id, under, did);
            }
            let ink = ui.surface.text().fade(faint);
            return centered_name(ui, &e.name, under, ink);
        }
        let icon = rect(place.min.x + 12.0, place.center().y - 10.0, 20.0, 20.0);
        ui.faded(faint, |ui| draw_picture(ui, e, icon, 20.0, looks));
        let style = ui.ctx.theme.body().max_lines(1);
        for (n, (column, from, to)) in columns(place.width(), ui.ctx.theme.body_size).into_iter().enumerate() {
            let from = if n == 0 { 40.0 } else { from + 8.0 };
            let cell = rect(place.min.x + from, place.min.y, (to - from - 8.0).max(8.0), place.height());
            let words = match column {
                NAME if writes => {
                    self.name_field(ui, id, cell.expand2(vec2(6.0, -1.0)), did);
                    continue;
                }
                NAME => e.name.clone(),
                TIME => names::time(e.time, &ui.ctx.theme.words.calendar),
                SIZE if e.is_dir => String::new(),
                SIZE => files::size(e.size),
                _ => s.last.map_or_else(|| names::kind(&e.name, e.is_dir), |l| l.1(e)),
            };
            let ink = if column == NAME { ui.surface.text() } else { ui.surface.secondary() };
            let words = ui.layout_text(&words, &style, Some(cell.width()));
            let x = if column == SIZE { cell.max.x - words.size.x } else { cell.min.x };
            ui.painter().text(vec2(x, (cell.center().y - 0.5 * words.size.y).round()), &words, ink.fade(faint));
        }
    }

    /// The field for a new name. Enter and a click elsewhere keep it, Escape does not.
    fn name_field(&mut self, ui: &mut Ui, id: Id, place: Rect, did: &mut Vec<Did>) {
        let Some(n) = &mut self.rename else { return };
        if ui.ctx.input.take_key(Key::Escape) {
            self.rename = None;
            ui.ctx.set_focus(Some(id));
            return;
        }
        let (time, shift) = (ui.ctx.time(), ui.ctx.input.modifiers.shift);
        // Chooses the name without its ending, as a hand would: to the end, back over the ending, and
        // to the start with Shift.
        if n.age == 1 {
            ui.ctx.input.apply(&Event::Key(Key::End), time);
            let ending = if n.is_dir { 0 } else { n.text[names::stem_len(&n.text)..].chars().count() };
            (0..ending).for_each(|_| ui.ctx.input.apply(&Event::Key(Key::Left), time));
        } else if n.age == 2 {
            ui.ctx.input.modifiers.shift = true;
            ui.ctx.input.apply(&Event::Key(Key::Home), time);
        }
        let height = place.height().min(ui.ctx.theme.body_size * 2.3);
        let usual = std::mem::replace(&mut ui.ctx.theme.control_height, height);
        let place = rect(place.min.x, place.min.y, place.width(), height);
        let r = ui.at(id.with("rename"), place, |ui| ui.add(TextField::new(tr("New name"), &mut n.text).width(place.width()))).inner;
        ui.ctx.theme.control_height = usual;
        ui.ctx.input.modifiers.shift = shift;
        if n.age == 0 {
            ui.ctx.set_focus(Some(r.id));
        }
        n.age += u32::from(n.age < 3 && !ui.ctx.is_hidden());
        if n.age < 3 {
            ui.ctx.request_repaint();
            return;
        }
        let entered = r.submitted(ui);
        if entered || ui.ctx.focus() != Some(r.id) {
            if entered {
                ui.ctx.set_focus(Some(id));
            }
            let n = self.rename.take().map(|n| Did::Renamed(n.path, n.text));
            did.extend(n);
        }
    }
}

struct Look {
    marked: bool,
    /// The keys go on from here.
    at: bool,
    over: bool,
    /// What is dragged would go in here.
    target: bool,
}

/// A name in up to two lines, each in the middle.
fn centered_name(ui: &mut Ui, name: &str, under: Rect, ink: Color) {
    let style = ui.ctx.theme.body();
    let all = ui.layout_text(name, &style, Some(under.width()));
    let Some(first) = all.lines.first().filter(|_| all.lines.len() > 1) else {
        ui.painter().text(vec2((under.center().x - 0.5 * all.size.x).round(), under.min.y), &all, ink);
        return;
    };
    let (one, rest) = name.split_at(first.end.min(name.len()));
    let mut y = under.min.y;
    for part in [one, rest] {
        let words = ui.layout_text(part.trim(), &style.clone().max_lines(1), Some(under.width()));
        ui.painter().text(vec2((under.center().x - 0.5 * words.size.x).round(), y), &words, ink);
        y += words.size.y;
    }
}

fn between(a: Vec2, b: Vec2) -> Rect {
    Rect::from_min_max(a.min(b), a.max(b))
}

/// The picture of a picture, or the icon for the kind of file.
pub fn draw_picture(ui: &mut Ui, e: &Entry, place: Rect, icon: f32, looks: &mut Looks) {
    if !e.is_dir && files::kind(&e.name) == Some("image") {
        if let Some(Seen::Picture(id, size, _)) = looks.get(ui.ctx, e, SMALL) {
            ui.painter().image(fit(size, place), if icon > 24.0 { 6.0 } else { 3.0 }, id);
            return;
        }
    }
    let name = if e.is_dir { "folder" } else { files::icon_of(&e.path) };
    if let Some(i) = program_icon(ui.ctx, name, icon) {
        ui.painter().image(Rect::from_center_size(place.center(), Vec2::splat(icon)), 0.0, i);
    }
}

/// The titles of the columns, which sort by them.
fn titles(ui: &mut Ui, id: Id, line: Rect, s: &Shown, did: &mut Vec<Did>) {
    let style = ui.ctx.theme.caption().weight(Weight::Semibold).max_lines(1);
    for (column, from, to) in columns(line.width(), ui.ctx.theme.body_size) {
        let sorts = column != KIND || s.last.is_none();
        let place = rect(line.min.x + from, line.min.y, to - from, line.height());
        let r = ui.interact(id.with(("title", column)), place, if sorts { Sense::Click } else { Sense::Hover });
        let on = s.sort.column == column && sorts;
        if sorts {
            ui.focusable(&r);
            if r.hovered {
                ui.ctx.set_cursor(Cursor::Hand);
            }
            if r.clicked {
                // The latest and the largest are what one looks for.
                let descending = if on { !s.sort.descending } else { matches!(column, TIME | SIZE) };
                did.push(Did::Sort(Sort { column, descending }));
            }
        }
        let title = match column {
            NAME => tr("Name"),
            TIME => s.time,
            SIZE => tr("Size"),
            _ => s.last.map_or(tr("Kind"), |l| l.0),
        };
        let inner = rect(place.min.x + if column == NAME { 12.0 } else { 8.0 }, place.min.y, place.width() - 16.0, place.height());
        let words = ui.layout_text(title, &style, Some((inner.width() - 16.0).max(8.0)));
        let x = if column == SIZE { inner.max.x - words.size.x } else { inner.min.x };
        let ink = if on || r.hovered { ui.surface.text() } else { ui.surface.secondary() };
        ui.painter().text(vec2(x, (inner.center().y - 0.5 * words.size.y).round()), &words, ink);
        if on {
            let x = if column == SIZE { x - 9.0 } else { x + words.size.x + 9.0 };
            ui.painter().icon(vec2(x, inner.center().y), 12.0, if s.sort.descending { icons::ARROW_DOWN } else { icons::ARROW_UP }, ink);
        }
        ui.focus_ring(r.id, place.shrink(3.0), 5.0);
    }
    let ink = ui.surface.separator();
    ui.painter().fill(rect(line.min.x, line.max.y - 1.0, line.width(), 1.0), Corners::Sharp, ink);
}

/// Scrolls just enough to show an entry.
fn reveal(ui: &mut Ui, scroll: &Scroll, plan: &Plan, at: Option<usize>, height: f32) {
    let Some(i) = at.filter(|i| *i < plan.count) else { return };
    let (place, now) = (plan.place(i), scroll.offset(ui).y);
    // Above the bar that floats at the end.
    let to = now.min(place.min.y).max(place.max.y + 76.0 - height).max(0.0);
    if to != now {
        scroll.scroll_to(ui, vec2(0.0, to));
    }
}

/// Scrolls while something is dragged to the upper or lower end.
fn glide(ui: &mut Ui, scroll: &Scroll, body: Rect, content: f32) {
    let Some(p) = ui.ctx.input.pointer.filter(|p| p.x > body.min.x && p.x < body.max.x) else { return };
    let by = (p.y - (body.max.y - 28.0)).max(0.0) - ((body.min.y + 28.0) - p.y).max(0.0);
    let (now, most) = (scroll.offset(ui).y, (content - body.height()).max(0.0));
    let to = (now + by.clamp(-60.0, 60.0) * 10.0 * ui.ctx.dt()).clamp(0.0, most);
    if by != 0.0 && to != now {
        scroll.scroll_to(ui, vec2(0.0, to));
    }
}

/// What is dragged, next to the pointer. `copies` tells that the originals stay.
pub fn ghost(ui: &mut Ui, copies: bool) {
    let Some(Carried(paths)) = ui.ctx.dragged::<Carried>().cloned() else { return };
    let Some(p) = ui.ctx.input.pointer else { return };
    let words = match paths.as_slice() {
        [one] => names::name_of(one).to_owned(),
        all => names::count(all.len()),
    };
    let words = format!("{} {words}", tr(if copies { "Copy" } else { "Move" }));
    let id = ui.id().with("ghost");
    let (accent, screen) = (ui.ctx.theme.accent, ui.ctx.screen());
    let surface = ui.surface;
    ui.layer(Order::Tooltip, id, screen, surface, |ui| {
        let style = ui.ctx.theme.body().weight(Weight::Semibold).max_lines(1);
        let words = ui.layout_text(&words, &style, Some(220.0));
        let size = words.size + vec2(24.0, 12.0);
        let at = (p + vec2(14.0, 16.0)).min(screen.max - size - vec2(4.0, 4.0));
        let place = Rect::from_min_size(at, size);
        ui.painter().shadow(place, Corners::Capsule, 10.0, Color::BLACK.alpha(0.3));
        ui.painter().fill(place, Corners::Capsule, accent);
        ui.painter().text_centered(place, &words, accent.contrasting(), 1.0);
    });
    ui.ctx.set_cursor(Cursor::Grab);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(count: usize) -> Plan {
        Plan { columns: 4, cell: vec2(100.0, 100.0), count }
    }

    #[test]
    fn every_place_is_found_again() {
        for plan in [grid(10), Plan::new(500.0, 10, false, 13.0), Plan::new(500.0, 10, true, 13.0), Plan::new(1.0, 10, true, 26.0)] {
            assert!((0..10).all(|i| plan.at(plan.place(i).center()) == Some(i)), "{plan:?}");
            assert_eq!(plan.at(vec2(PAD - 1.0, 5.0)), None);
            assert_eq!(plan.at(vec2(20.0, 1e6)), None);
        }
        assert_eq!(grid(10).at(vec2(PAD + 250.0, 250.0)), None, "the last row is not full");
    }

    #[test]
    fn arrows_stay_within_the_grid() {
        let p = grid(10);
        let go = |at, key| p.step(Some(at), key, 2).unwrap();
        assert_eq!([go(1, Key::Down), go(6, Key::Down), go(9, Key::Down), go(1, Key::Up), go(9, Key::Up)], [5, 9, 9, 1, 5]);
        assert_eq!([go(0, Key::Left), go(9, Key::Right), go(1, Key::PageDown), go(9, Key::PageUp), go(5, Key::Home), go(5, Key::End)], [0, 9, 9, 1, 0, 9]);
        assert_eq!((p.step(None, Key::Down, 1), p.step(None, Key::End, 1), grid(0).step(None, Key::Down, 1)), (Some(0), Some(9), None));
    }

    #[test]
    fn a_frame_takes_what_it_touches() {
        let p = grid(10);
        let within = |a: (f32, f32), b: (f32, f32)| p.within(between(a.into(), b.into())).collect::<Vec<_>>();
        assert_eq!(within((150.0, 50.0), (260.0, 150.0)), [1, 2, 5, 6]);
        assert_eq!(within((-50.0, 120.0), (900.0, 900.0)), [4, 5, 6, 7, 8, 9]);
        assert!(within((0.0, -90.0), (900.0, -10.0)).is_empty());
        assert!(grid(0).within(between((0.0, 0.0).into(), (9.0, 9.0).into())).next().is_none());
    }

    #[test]
    fn columns_fill_the_row() {
        for width in [200.0, 400.0, 500.0, 1500.0] {
            let c = columns(width, 13.0);
            assert!(c[0].2 > 80.0 && c.last().unwrap().2 - width < 0.01, "{width}: {c:?}");
            assert!(c.windows(2).all(|w| w[0].2 == w[1].1));
        }
    }
}
